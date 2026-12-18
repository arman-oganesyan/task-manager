//! "What is this process doing": open files, growing downloads, network peers
//! with traffic and, for local model servers, which models are loaded.
//!
//! Read on demand while a process card is open, never in the sampling loop:
//! one `lsof -p` and one `nettop -p` cost about 0.05 s each. Rates need two
//! readings, so the first call of a card takes a short baseline.

use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A baseline older than this would average a burst over minutes.
const STALE: Duration = Duration::from_secs(15);
const PRIME: Duration = Duration::from_millis(700);
const MAX_FILES: usize = 80;
const MAX_REMOTES: usize = 40;
/// Reverse lookups can hang for seconds: a few at a time, in the background.
const MAX_LOOKUPS: usize = 8;
const HTTP_TIMEOUT: Duration = Duration::from_millis(900);
/// Ports probed for an OpenAI-compatible API on an unknown listener.
const MAX_PROBES: usize = 3;

/// Never paused or ended from a card: the session freezes or logs out.
const VITAL: &[&str] = &["launchd", "kernel_task", "loginwindow", "WindowServer"];

#[derive(Default)]
pub struct Inspector {
    last: Mutex<Option<Sample>>,
    hosts: Arc<Mutex<HashMap<IpAddr, Option<String>>>>,
    lookups: Arc<AtomicUsize>,
    /// (pid, port) -> answered as an OpenAI-compatible server.
    probes: Mutex<HashMap<(u32, u16), bool>>,
    /// pid -> where its model API lives, for unloading.
    servers: Mutex<HashMap<u32, (ServerKind, String)>>,
    counters: Mutex<HashMap<u32, (Instant, u64, u64)>>,
    models: crate::model_info::ModelCache,
}

struct Sample {
    pid: u32,
    start: u64,
    at: Instant,
    sizes: HashMap<String, u64>,
    traffic: HashMap<String, (u64, u64)>,
}

#[derive(Serialize)]
pub struct Activity {
    pub alive: bool,
    /// False for other users' processes: macOS hides their files and sockets.
    pub own: bool,
    pub stopped: bool,
    pub has_tty: bool,
    /// Pause, quit and force quit are refused for it (system-critical or this app).
    pub protected: bool,
    pub cwd: Option<String>,
    pub files: Vec<OpenFile>,
    /// Libraries, fonts, program files and other system files left out.
    pub hidden_files: usize,
    pub remotes: Vec<Remote>,
    pub listening: Vec<String>,
    pub rx_rate: f64,
    pub tx_rate: f64,
    /// Rates are known (a previous reading of the same process exists).
    pub measured: bool,
    pub server: Option<ModelServer>,
    /// Models whose weights the process holds open or was started with.
    pub models: Vec<crate::model_info::LoadedModel>,
    /// The browser this process works for (a tab, GPU or network helper).
    pub browser: Option<Browser>,
    pub notes: Vec<String>,
    /// Another user's process whose files only the admin helper could show,
    /// and the helper is not installed or not running.
    pub needs_helper: bool,
}

#[derive(Clone, Copy)]
struct Seen {
    own: bool,
}

#[derive(Serialize, Clone)]
pub struct Browser {
    pub name: String,
    pub bundle_id: &'static str,
}

/// Browsers whose tabs can be read over Apple events: (bundle folder, name,
/// bundle id, Safari-style dictionary).
const BROWSERS: &[(&str, &str, &str, bool)] = &[
    (
        "Google Chrome.app",
        "Google Chrome",
        "com.google.Chrome",
        false,
    ),
    (
        "Google Chrome Beta.app",
        "Google Chrome Beta",
        "com.google.Chrome.beta",
        false,
    ),
    (
        "Google Chrome Canary.app",
        "Google Chrome Canary",
        "com.google.Chrome.canary",
        false,
    ),
    ("Chromium.app", "Chromium", "org.chromium.Chromium", false),
    ("Brave Browser.app", "Brave", "com.brave.Browser", false),
    (
        "Microsoft Edge.app",
        "Microsoft Edge",
        "com.microsoft.edgemac",
        false,
    ),
    ("Vivaldi.app", "Vivaldi", "com.vivaldi.Vivaldi", false),
    (
        "Yandex.app",
        "Yandex Browser",
        "ru.yandex.desktop.yandex-browser",
        false,
    ),
    ("Safari.app", "Safari", "com.apple.Safari", true),
    (
        "Safari Technology Preview.app",
        "Safari Technology Preview",
        "com.apple.SafariTechnologyPreview",
        true,
    ),
];

#[cfg(target_os = "macos")]
extern "C" {
    /// libSystem: the app macOS holds responsible for a helper (what Activity
    /// Monitor groups by). Safari's tab processes are launchd children, so
    /// the parent chain alone never reaches Safari.
    fn responsibility_get_pid_responsible_for_pid(pid: libc::pid_t) -> libc::pid_t;
}

fn responsible_pid(pid: u32) -> Option<u32> {
    #[cfg(target_os = "macos")]
    {
        let owner = unsafe { responsibility_get_pid_responsible_for_pid(pid as libc::pid_t) };
        (owner > 0).then_some(owner as u32)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        None
    }
}

fn browser_of(sys: &sysinfo::System, pid: u32) -> Option<Browser> {
    let owner = responsible_pid(pid).unwrap_or(pid);
    [owner, pid].into_iter().find_map(|candidate| {
        let exe = sys.process(sysinfo::Pid::from(candidate as usize))?.exe()?;
        browser_for_path(&exe.to_string_lossy())
    })
}

/// The outermost `.app` of an executable path, if it is a known browser.
fn browser_for_path(path: &str) -> Option<Browser> {
    let bundle = path.split('/').find(|part| part.ends_with(".app"))?;
    BROWSERS
        .iter()
        .find(|(folder, ..)| *folder == bundle)
        .map(|(_, name, bundle_id, _)| Browser {
            name: browser_name(name),
            bundle_id,
        })
}

/// BROWSERS keeps the English brand; only Yandex has a localized name.
fn browser_name(name: &str) -> String {
    if name == "Yandex Browser" {
        crate::tr!("Яндекс Браузер")
    } else {
        name.to_string()
    }
}

#[derive(Serialize)]
pub struct Tab {
    /// Chromium's stable tab id, for measuring it; Safari has none.
    pub id: Option<i64>,
    pub window: u32,
    pub active: bool,
    pub title: String,
    pub url: String,
}

/// JXA, so one script serves every browser: AppleScript needs the target's
/// dictionary at compile time. Bulk getters fetch a window's tabs at once.
const TABS_SCRIPT: &str = r#"function run(argv) {
  const app = Application(argv[0]);
  const safari = argv[1] === "safari";
  const out = [];
  const windows = app.windows();
  for (let w = 0; w < windows.length; w++) {
    const win = windows[w];
    let titles, urls, active, ids;
    try {
      titles = safari ? win.tabs.name() : win.tabs.title();
      urls = win.tabs.url();
      active = safari ? win.currentTab.index() : win.activeTabIndex();
      ids = safari ? [] : win.tabs.id();
    } catch (e) {
      continue;
    }
    for (let i = 0; i < titles.length; i++) {
      // Chrome hands ids over as strings ("968520409").
      const id = ids[i] == null ? null : Number(ids[i]);
      out.push([Number.isFinite(id) ? id : null, w + 1, i + 1 === active, titles[i] || "", urls[i] || ""]);
    }
  }
  return JSON.stringify(out);
}"#;

/// Clicks the browser's own task manager in its menu bar (System Events, so
/// it needs Accessibility). Only the Window menu is searched first: walking
/// every menu item costs one Apple event each.
const TASK_MANAGER_SCRIPT: &str = r#"function run(argv) {
  // Menu titles of the browser in Russian, English or Chinese.
  const pattern = /диспетчер задач|диспетчер браузера|task manager|任务管理器/i; // i18n-ignore
  Application(argv[0]).activate();
  delay(0.4);
  const se = Application("System Events");
  const proc = se.applicationProcesses.whose({ bundleIdentifier: argv[0] })[0];
  const bars = proc.menuBars[0].menuBarItems();
  const ordered = bars
    .filter((b) => /окно|window|窗口/i.test(b.name() || "")) // i18n-ignore
    .concat(bars.filter((b) => !/окно|window|窗口/i.test(b.name() || ""))); // i18n-ignore
  for (const bar of ordered) {
    let names, items;
    try {
      items = bar.menus[0].menuItems;
      names = items.name();
    } catch (e) {
      continue;
    }
    for (let i = 0; i < names.length; i++) {
      if (names[i] && pattern.test(names[i])) {
        items[i].click();
        return names[i];
      }
    }
  }
  throw new Error("NO_MENU_ITEM");
}"#;

/// Runs inside one tab. Synchronous and read-only: what the page holds in
/// JavaScript memory and whether it plays media right now. Media inside
/// cross-site frames (an embedded player) is not visible from the page.
const TAB_PROBE: &str = "(function(){var m=performance.memory;\
var media=[].slice.call(document.querySelectorAll('video,audio'));\
var on=media.filter(function(e){return !e.paused&&!e.ended&&e.readyState>2;});\
return JSON.stringify({heap:m?m.usedJSHeapSize:null,\
video:on.some(function(e){return e.tagName==='VIDEO';}),\
audio:on.some(function(e){return !e.muted&&e.volume>0;}),\
hidden:document.hidden,frames:window.frames.length});})()";

const TAB_SCRIPT: &str = r#"function run(argv) {
  const app = Application(argv[0]);
  const windows = app.windows();
  for (let w = 0; w < windows.length; w++) {
    // Compared as text: Chrome reports ids as strings, whose() as numbers misses.
    const ids = windows[w].tabs.id().map(String);
    const k = ids.indexOf(argv[1]);
    if (k >= 0) {
      const reply = windows[w].tabs[k].execute({ javascript: argv[2] });
      return reply === undefined || reply === null ? "" : String(reply);
    }
  }
  throw new Error("NO_TAB");
}"#;

fn browser_entry(bundle_id: &str) -> Result<(String, &'static str, bool), String> {
    BROWSERS
        .iter()
        .find(|(_, _, id, _)| *id == bundle_id)
        .map(|&(_, name, id, safari)| (browser_name(name), id, safari))
        .ok_or_else(|| crate::tr!("Этот браузер не поддерживается."))
}

/// Application(...) would launch a browser that is not running.
fn ensure_running(app: &tauri::AppHandle, bundle_id: &str, name: &str) -> Result<(), String> {
    use tauri::Manager;
    let state = app.state::<crate::state::AppState>();
    let sys = state.sys.lock().map_err(|e| e.to_string())?;
    let running = sys.processes().values().any(|p| {
        p.exe()
            .and_then(|exe| browser_for_path(&exe.to_string_lossy()))
            .is_some_and(|b| b.bundle_id == bundle_id)
    });
    if running {
        Ok(())
    } else {
        Err(crate::tr!("{name} не запущен.", name = name))
    }
}

enum JxaError {
    Timeout,
    Failed(String),
}

/// osascript with a deadline: a permission prompt, or a tab whose page does
/// not answer, blocks the script until it is answered.
fn run_jxa(script: &str, args: &[&str], limit: Duration) -> Result<String, JxaError> {
    let mut child = Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-e", script])
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| JxaError::Failed(e.to_string()))?;
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(JxaError::Timeout);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(JxaError::Failed(e.to_string())),
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|e| JxaError::Failed(e.to_string()))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        Err(JxaError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ))
    }
}

fn automation_denied(err: &str) -> bool {
    err.contains("-1743") || err.contains("Not authorized")
}

/// Open tabs of a running browser. The first call makes macOS ask once
/// whether Task Manager may control that browser.
#[tauri::command]
pub async fn browser_tabs(bundle_id: String, app: tauri::AppHandle) -> Result<Vec<Tab>, String> {
    let (name, bundle_id, safari) = browser_entry(&bundle_id)?;
    ensure_running(&app, bundle_id, &name)?;
    tauri::async_runtime::spawn_blocking(move || {
        let kind = if safari { "safari" } else { "chrome" };
        match run_jxa(TABS_SCRIPT, &[bundle_id, kind], Duration::from_secs(90)) {
            Ok(raw) => parse_tabs(&raw),
            Err(JxaError::Timeout) => Err(crate::tr!("macOS не ответил на запрос разрешения.")),
            Err(JxaError::Failed(err)) if automation_denied(&err) => Err(crate::tr!(
                "Нет разрешения читать вкладки {name}. Включите его: Системные настройки → Конфиденциальность и безопасность → Автоматизация → Task Manager → {name}.",
                name = name
            )),
            Err(JxaError::Failed(err)) => Err(crate::tr!(
                "{name} не отдал список вкладок: {err}",
                name = name,
                err = err
            )),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

fn parse_tabs(raw: &str) -> Result<Vec<Tab>, String> {
    let rows: Vec<(Option<i64>, u32, bool, String, String)> = serde_json::from_str(raw.trim())
        .map_err(|e| crate::tr!("Непонятный ответ браузера: {e}", e = e))?;
    Ok(rows
        .into_iter()
        .map(|(id, window, active, title, url)| Tab {
            id,
            window,
            active,
            title,
            url,
        })
        .collect())
}

/// Opens where per-tab load is exact: the browser's own task manager, or
/// Activity Monitor for Safari (it names Safari's tab processes by site).
#[tauri::command]
pub async fn browser_task_manager(
    bundle_id: String,
    app: tauri::AppHandle,
) -> Result<String, String> {
    let (name, bundle_id, safari) = browser_entry(&bundle_id)?;
    if safari {
        Command::new("/usr/bin/open")
            .args(["-b", "com.apple.ActivityMonitor"])
            .status()
            .map_err(|e| e.to_string())?;
        return Ok(crate::tr!(
            "Открыт «Мониторинг системы»: процессы вкладок Safari подписаны адресами сайтов."
        ));
    }
    ensure_running(&app, bundle_id, &name)?;
    tauri::async_runtime::spawn_blocking(move || {
        match run_jxa(TASK_MANAGER_SCRIPT, &[bundle_id], Duration::from_secs(90)) {
            Ok(item) => Ok(crate::tr!("Открыт «{item}» в {name}.", item = item, name = name)),
            Err(JxaError::Timeout) => Err(crate::tr!("macOS не ответил на запрос разрешения.")),
            Err(JxaError::Failed(err))
                if err.contains("-1719") || err.contains("assistive") || err.contains("-25211") =>
            {
                Err(crate::tr!(
                "Чтобы открыть диспетчер задач {name}, Task Manager нужен «Универсальный доступ»: Системные настройки → Конфиденциальность и безопасность → Универсальный доступ → включите Task Manager и нажмите кнопку ещё раз.",
                name = name
            ))
            }
            Err(JxaError::Failed(err)) if automation_denied(&err) => Err(crate::tr!(
                "Нет разрешения управлять «System Events» или {name}: Системные настройки → Конфиденциальность и безопасность → Автоматизация → Task Manager.",
                name = name
            )),
            Err(JxaError::Failed(err)) if err.contains("NO_MENU_ITEM") => {
                Err(crate::tr!("В меню {name} не нашёлся пункт «Диспетчер задач».", name = name))
            }
            Err(JxaError::Failed(err)) => {
                Err(crate::tr!("Не удалось открыть диспетчер задач: {err}", err = err))
            }
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize, Default, Debug, PartialEq)]
pub struct TabMetrics {
    pub id: i64,
    /// JavaScript heap of the page, bytes (not images, video or GPU memory).
    pub heap: Option<u64>,
    pub video: bool,
    pub audio: bool,
    /// Not visible on screen (another tab of its window is shown, or minimized).
    pub hidden: bool,
    /// The page did not answer: asleep (memory saver), a browser page, or busy.
    pub silent: bool,
}

#[derive(Serialize)]
pub struct TabMetricsReply {
    pub tabs: Vec<TabMetrics>,
    /// Set when the browser refuses JavaScript from Apple events altogether.
    pub blocked: Option<String>,
}

/// Measures tabs one script each, a few at a time: a tab that hangs costs
/// only its own answer, not the whole list.
#[tauri::command]
pub async fn browser_tab_metrics(
    bundle_id: String,
    ids: Vec<i64>,
    app: tauri::AppHandle,
) -> Result<TabMetricsReply, String> {
    let (name, bundle_id, safari) = browser_entry(&bundle_id)?;
    if safari {
        return Err(crate::tr!(
            "Safari замеряет вкладки сам: откройте «Мониторинг системы»."
        ));
    }
    ensure_running(&app, bundle_id, &name)?;
    let ids: Vec<i64> = ids.into_iter().take(100).collect();
    tauri::async_runtime::spawn_blocking(move || {
        let blocked: Mutex<Option<String>> = Mutex::new(None);
        let results: Mutex<Vec<TabMetrics>> = Mutex::new(Vec::new());
        for chunk in ids.chunks(3) {
            if blocked.lock().map(|b| b.is_some()).unwrap_or(true) {
                break;
            }
            std::thread::scope(|scope| {
                for id in chunk {
                    let blocked = &blocked;
                    let results = &results;
                    let name = &name;
                    scope.spawn(move || {
                        let id_text = id.to_string();
                        let reply = run_jxa(TAB_SCRIPT, &[bundle_id, &id_text, TAB_PROBE], Duration::from_secs(4));
                        let metrics = match reply {
                            Ok(raw) => parse_tab_metrics(*id, &raw),
                            Err(JxaError::Failed(err)) if err.contains("JavaScript") || err.contains("Apple Events") || err.contains("Apple-событ") /* i18n-ignore: macOS error text */ => {
                                if let Ok(mut b) = blocked.lock() {
                                    *b = Some(crate::tr!(
                                        "{name} пока не разрешает читать страницы. Сделайте {name} активным окном и в строке меню вверху экрана выберите «Вид» → «Разработчикам» → «Разрешить JavaScript из событий Apple» (в английском интерфейсе: View → Developer → Allow JavaScript from Apple Events). Затем снова нажмите «Замерить вкладки».",
                                        name = name
                                    ));
                                }
                                return;
                            }
                            Err(JxaError::Failed(err)) if automation_denied(&err) => {
                                if let Ok(mut b) = blocked.lock() {
                                    *b = Some(crate::tr!("Нет разрешения управлять {name}.", name = name));
                                }
                                return;
                            }
                            Err(_) => TabMetrics {
                                id: *id,
                                silent: true,
                                ..Default::default()
                            },
                        };
                        if let Ok(mut r) = results.lock() {
                            r.push(metrics);
                        }
                    });
                }
            });
        }
        let blocked = blocked.into_inner().unwrap_or(None);
        let tabs = results.into_inner().unwrap_or_default();
        Ok(TabMetricsReply { tabs, blocked })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn parse_tab_metrics(id: i64, raw: &str) -> TabMetrics {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return TabMetrics {
            id,
            silent: true,
            ..Default::default()
        };
    };
    TabMetrics {
        id,
        heap: value.get("heap").and_then(|v| v.as_u64()),
        video: value
            .get("video")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        audio: value
            .get("audio")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        hidden: value
            .get("hidden")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        silent: false,
    }
}

#[derive(Serialize, Debug, PartialEq)]
pub struct OpenFile {
    pub path: String,
    /// "download" | "model" | "document" | "data" | "temp"
    pub kind: &'static str,
    /// "read" | "write" | "both"
    pub access: &'static str,
    pub size: Option<u64>,
    /// Bytes per second the file grew since the previous reading.
    pub growth: Option<f64>,
}

#[derive(Serialize)]
pub struct Remote {
    /// Host name when reverse DNS knows one, otherwise the address.
    pub host: String,
    pub address: String,
    pub service: Option<String>,
    pub connections: u32,
    pub rx_rate: f64,
    pub tx_rate: f64,
    pub rx_total: u64,
    pub tx_total: u64,
    /// The local process at the other end of a loopback connection.
    pub peer: Option<Peer>,
    /// The connection came in to a port this process listens on.
    pub incoming: bool,
    pub note: Option<String>,
}

#[derive(Serialize, Clone)]
pub struct Peer {
    pub pid: u32,
    pub name: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ServerKind {
    Omlx,
    Ollama,
    LmStudio,
    OpenAi,
}

/// Serialized as the label the card shows, in the interface language.
impl Serialize for ServerKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            ServerKind::Omlx => serializer.serialize_str("oMLX"),
            ServerKind::Ollama => serializer.serialize_str("Ollama"),
            ServerKind::LmStudio => serializer.serialize_str("LM Studio"),
            ServerKind::OpenAi => {
                serializer.serialize_str(&crate::tr!("OpenAI-совместимый сервер"))
            }
        }
    }
}

#[derive(Serialize)]
pub struct ModelServer {
    pub kind: ServerKind,
    pub address: String,
    pub version: Option<String>,
    pub models: Vec<ModelEntry>,
    pub memory_used: Option<u64>,
    pub memory_limit: Option<u64>,
    pub active: Option<u64>,
    pub waiting: Option<u64>,
    pub requests_per_min: Option<f64>,
    pub tokens_per_sec: Option<f64>,
    pub total_requests: Option<u64>,
    pub can_unload: bool,
    pub note: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct ModelEntry {
    pub id: String,
    /// None when the server does not say (plain OpenAI-compatible APIs).
    pub loaded: Option<bool>,
    pub size: Option<u64>,
    pub kind: Option<String>,
    pub detail: Option<String>,
}

/// What the blocking part learned; the HTTP part runs after it, async.
struct Local {
    activity: Activity,
    listen_ports: Vec<(String, u16)>,
    /// Every open weight file, before the file list is cut short.
    model_paths: Vec<String>,
}

#[tauri::command]
pub async fn process_activity(
    pid: u32,
    start_time: u64,
    app: tauri::AppHandle,
) -> Result<Activity, String> {
    use tauri::Manager;
    let (name, command, names, seen, browser, environ) = {
        let state = app.state::<crate::state::AppState>();
        let sys = state.sys.lock().map_err(|e| e.to_string())?;
        let process = sys.process(sysinfo::Pid::from(pid as usize));
        // proc_pidinfo refuses other users' processes (WindowServer, root
        // services), so whether it still runs comes from the shared snapshot.
        let seen = process
            .filter(|p| p.start_time() == start_time)
            .map(|p| Seen {
                own: p
                    .user_id()
                    .is_some_and(|uid| **uid == unsafe { libc::getuid() }),
            });
        let browser = seen.as_ref().and_then(|_| browser_of(&sys, pid));
        let name = process
            .map(|p| p.name().to_string_lossy().into_owned())
            .unwrap_or_default();
        let command = process
            .map(|p| {
                p.cmd()
                    .iter()
                    .map(|s| s.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        // Only the user's own processes reveal their environment.
        let environ: Vec<String> = process
            .filter(|_| seen.is_some_and(|s| s.own))
            .map(|p| {
                p.environ()
                    .iter()
                    .map(|e| e.to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        let names: HashMap<u32, String> = sys
            .processes()
            .iter()
            .map(|(pid, p)| (pid.as_u32(), p.name().to_string_lossy().into_owned()))
            .collect();
        (name, command, names, seen, browser, environ)
    };
    let handle = app.clone();
    let command_for_models = command.clone();
    let local = tauri::async_runtime::spawn_blocking(move || {
        let inspector = handle.state::<Inspector>();
        let mut local = inspector.read_local(pid, start_time, seen, &name, &names)?;
        if local.activity.alive {
            let hints = crate::model_info::Hints {
                pid,
                start: start_time,
                command: &command_for_models,
                environ: &environ,
                cwd: local.activity.cwd.as_deref(),
            };
            local.activity.models =
                crate::model_info::describe(&local.model_paths, &hints, &inspector.models);
        }
        Ok::<Local, String>(local)
    })
    .await
    .map_err(|e| e.to_string())??;

    let Local {
        mut activity,
        listen_ports,
        ..
    } = local;
    activity.browser = browser;
    if activity.alive && !listen_ports.is_empty() {
        let inspector = app.state::<Inspector>();
        activity.server = inspector
            .model_server(pid, &names_of(&app, pid), &command, &listen_ports)
            .await;
    }
    Ok(activity)
}

fn names_of(app: &tauri::AppHandle, pid: u32) -> String {
    use tauri::Manager;
    let state = app.state::<crate::state::AppState>();
    let Ok(sys) = state.sys.lock() else {
        return String::new();
    };
    // The process and its parent: oMLX runs its server as a bare python.
    let mut out = String::new();
    let mut current = sys.process(sysinfo::Pid::from(pid as usize));
    for _ in 0..2 {
        let Some(p) = current else { break };
        out.push_str(&p.name().to_string_lossy());
        out.push(' ');
        if let Some(exe) = p.exe() {
            out.push_str(&exe.to_string_lossy());
            out.push(' ');
        }
        current = p.parent().and_then(|parent| sys.process(parent));
    }
    out
}

impl Inspector {
    fn read_local(
        &self,
        pid: u32,
        start: u64,
        seen: Option<Seen>,
        name: &str,
        names: &HashMap<u32, String>,
    ) -> Result<Local, String> {
        let state = crate::limiter::process_state(pid).filter(|s| s.start == start);
        let mut activity = Activity {
            alive: seen.is_some() || state.is_some(),
            own: seen
                .map(|s| s.own)
                .unwrap_or_else(|| state.as_ref().is_some_and(|s| s.own)),
            stopped: state.as_ref().is_some_and(|s| s.stopped),
            has_tty: state.as_ref().is_some_and(|s| s.has_tty),
            protected: is_protected(pid, name),
            cwd: None,
            files: Vec::new(),
            hidden_files: 0,
            remotes: Vec::new(),
            listening: Vec::new(),
            rx_rate: 0.0,
            tx_rate: 0.0,
            measured: false,
            server: None,
            models: Vec::new(),
            browser: None,
            notes: Vec::new(),
            needs_helper: false,
        };
        if !activity.alive {
            return Ok(Local {
                activity,
                listen_ports: Vec::new(),
                model_paths: Vec::new(),
            });
        }

        let mut last = self.last.lock().map_err(|e| e.to_string())?;
        let fresh = last
            .as_ref()
            .is_some_and(|s| s.pid == pid && s.start == start && s.at.elapsed() < STALE);
        if !fresh {
            *last = Some(Sample {
                pid,
                start,
                at: Instant::now(),
                sizes: file_sizes(&read_fds_of(pid, activity.own)),
                traffic: read_traffic(pid)
                    .into_iter()
                    .map(|c| (c.key.clone(), (c.rx, c.tx)))
                    .collect(),
            });
            std::thread::sleep(PRIME);
        }
        let fds = read_fds_of(pid, activity.own);
        let connections = read_traffic(pid);
        let now = Instant::now();
        let previous = last.as_ref().expect("baseline set above");
        let seconds = now.duration_since(previous.at).as_secs_f64().max(0.001);
        activity.measured = true;

        if fds.is_empty() && !activity.own {
            activity.needs_helper = !crate::helper::running();
            activity.notes.push(if activity.needs_helper {
                crate::tr!(
                    "Это процесс другого пользователя или системная служба: macOS не даёт читать его файлы без прав администратора."
                )
            } else {
                crate::tr!(
                    "Помощник с правами администратора не смог прочитать файлы этого процесса."
                )
            });
        }

        // Files: one row per path, access merged across descriptors.
        let home = std::env::var("HOME").unwrap_or_default();
        let mut by_path: HashMap<&str, (char, Option<u64>)> = HashMap::new();
        let mut hidden: HashSet<&str> = HashSet::new();
        let mut listen_ports = Vec::new();
        for fd in &fds {
            match fd.kind.as_str() {
                "DIR" if fd.fd == "cwd" => activity.cwd = Some(fd.name.clone()),
                "REG" => {
                    if classify(&fd.name, &home).is_none() {
                        hidden.insert(&fd.name);
                        continue;
                    }
                    let entry = by_path.entry(&fd.name).or_insert((' ', fd.size));
                    entry.0 = merge_access(entry.0, fd.access);
                    entry.1 = entry.1.max(fd.size);
                }
                "IPv4" | "IPv6" if fd.state.as_deref() == Some("LISTEN") => {
                    if let Some((host, port)) = fd.name.rsplit_once(':') {
                        if let Ok(port) = port.parse::<u16>() {
                            if !listen_ports.iter().any(|(_, p)| *p == port) {
                                listen_ports.push((host.to_string(), port));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        activity.hidden_files = hidden.len();
        let model_paths: Vec<String> = by_path
            .keys()
            .filter(|path| classify(path, &home) == Some("model"))
            .map(|path| path.to_string())
            .collect();
        let mut files: Vec<OpenFile> = by_path
            .into_iter()
            .filter_map(|(path, (access, size))| {
                let kind = classify(path, &home)?;
                let access = match access {
                    'w' => "write",
                    'u' => "both",
                    _ => "read",
                };
                // Temporary files matter only while something is written to them.
                if kind == "temp" && access == "read" {
                    return None;
                }
                let growth = match (size, previous.sizes.get(path)) {
                    (Some(now), Some(before)) if now > *before => {
                        Some((now - before) as f64 / seconds)
                    }
                    _ => None,
                };
                Some(OpenFile {
                    path: path.to_string(),
                    kind,
                    access,
                    size,
                    growth,
                })
            })
            .collect();
        files.sort_by(|a, b| {
            b.growth
                .unwrap_or(0.0)
                .total_cmp(&a.growth.unwrap_or(0.0))
                .then(kind_rank(a.kind).cmp(&kind_rank(b.kind)))
                .then(b.size.unwrap_or(0).cmp(&a.size.unwrap_or(0)))
        });
        files.truncate(MAX_FILES);
        activity.files = files;
        activity.listening = listen_ports
            .iter()
            .map(|(host, port)| format!("{host}:{port}"))
            .collect();

        // Network: one row per remote host (or per local peer process).
        let listening: HashSet<u16> = listen_ports.iter().map(|(_, p)| *p).collect();
        let peers = if connections.iter().any(|c| c.remote.0.is_loopback()) {
            loopback_owners()
        } else {
            HashMap::new()
        };
        let mut groups: HashMap<String, Remote> = HashMap::new();
        let mut ports: HashMap<String, HashSet<u16>> = HashMap::new();
        for c in &connections {
            let (rx_rate, tx_rate) = match previous.traffic.get(&c.key) {
                Some((rx, tx)) => (
                    c.rx.saturating_sub(*rx) as f64 / seconds,
                    c.tx.saturating_sub(*tx) as f64 / seconds,
                ),
                None => (0.0, 0.0),
            };
            activity.rx_rate += rx_rate;
            activity.tx_rate += tx_rate;
            let incoming = listening.contains(&c.local.1);
            let peer = c.remote.0.is_loopback().then(|| {
                let key = format!("{}->{}", lsof_endpoint(c.remote), lsof_endpoint(c.local));
                peers.get(&key).map(|pid| Peer {
                    pid: *pid,
                    name: names
                        .get(pid)
                        .cloned()
                        .unwrap_or_else(|| format!("PID {pid}")),
                })
            });
            let peer = peer.flatten();
            let group = match (&peer, c.remote.0.is_loopback()) {
                (Some(p), _) => format!("pid:{}:{}", p.pid, incoming),
                (None, true) => format!("local:{}", c.remote.1),
                (None, false) => c.remote.0.to_string(),
            };
            ports.entry(group.clone()).or_default().insert(c.remote.1);
            let row = groups.entry(group).or_insert_with(|| Remote {
                host: self.host_name(c.remote.0),
                address: c.remote.0.to_string(),
                service: if incoming { None } else { service(c.remote.1) },
                connections: 0,
                rx_rate: 0.0,
                tx_rate: 0.0,
                rx_total: 0,
                tx_total: 0,
                peer: peer.clone(),
                incoming,
                note: address_note(c.remote.0),
            });
            row.connections += 1;
            row.rx_rate += rx_rate;
            row.tx_rate += tx_rate;
            row.rx_total += c.rx;
            row.tx_total += c.tx;
        }
        let mut remotes: Vec<Remote> = groups
            .into_iter()
            .map(|(group, mut row)| {
                if let Some(set) = ports.get(&group).filter(|s| s.len() == 1) {
                    let port = set.iter().next().copied().unwrap_or(0);
                    row.address = match row.address.parse::<IpAddr>() {
                        Ok(IpAddr::V6(_)) => format!("[{}]:{port}", row.address),
                        _ => format!("{}:{port}", row.address),
                    };
                }
                row
            })
            .collect();
        remotes.sort_by(|a, b| {
            (b.rx_rate + b.tx_rate)
                .total_cmp(&(a.rx_rate + a.tx_rate))
                .then((b.rx_total + b.tx_total).cmp(&(a.rx_total + a.tx_total)))
        });
        remotes.truncate(MAX_REMOTES);
        activity.remotes = remotes;

        *last = Some(Sample {
            pid,
            start,
            at: now,
            sizes: file_sizes(&fds),
            traffic: connections
                .into_iter()
                .map(|c| (c.key, (c.rx, c.tx)))
                .collect(),
        });
        Ok(Local {
            activity,
            listen_ports,
            model_paths,
        })
    }

    fn host_name(&self, ip: IpAddr) -> String {
        if !wants_lookup(ip) {
            return ip.to_string();
        }
        let Ok(mut hosts) = self.hosts.lock() else {
            return ip.to_string();
        };
        if let Some(known) = hosts.get(&ip) {
            return known.clone().unwrap_or_else(|| ip.to_string());
        }
        if self.lookups.load(Ordering::Acquire) >= MAX_LOOKUPS {
            return ip.to_string(); // asked again on the next reading
        }
        hosts.insert(ip, None);
        self.lookups.fetch_add(1, Ordering::AcqRel);
        let cache = Arc::clone(&self.hosts);
        let lookups = Arc::clone(&self.lookups);
        std::thread::spawn(move || {
            let name = reverse_dns(ip);
            if let Ok(mut hosts) = cache.lock() {
                hosts.insert(ip, name);
            }
            lookups.fetch_sub(1, Ordering::AcqRel);
        });
        ip.to_string()
    }

    async fn model_server(
        &self,
        pid: u32,
        names: &str,
        command: &str,
        listen: &[(String, u16)],
    ) -> Option<ModelServer> {
        let hint = format!("{names} {command}").to_lowercase();
        let kind = if hint.contains("omlx") {
            Some(ServerKind::Omlx)
        } else if hint.contains("ollama") && !hint.contains("runner") {
            Some(ServerKind::Ollama)
        } else if hint.contains("lm studio")
            || hint.contains("lmstudio")
            || hint.contains("llmster")
        {
            Some(ServerKind::LmStudio)
        } else {
            None
        };
        let client = client()?;
        let bases: Vec<(u16, String)> = listen
            .iter()
            .map(|(host, port)| {
                let host = match host.as_str() {
                    "*" | "0.0.0.0" | "127.0.0.1" | "localhost" => "127.0.0.1".to_string(),
                    "[::]" | "[::1]" => "[::1]".to_string(),
                    other => other.to_string(),
                };
                (*port, format!("http://{host}:{port}"))
            })
            .collect();

        let found = match kind {
            Some(ServerKind::Omlx) => {
                let mut out = None;
                for (_, base) in &bases {
                    if let Some(server) = self.omlx(&client, pid, base).await {
                        out = Some(server);
                        break;
                    }
                }
                out
            }
            Some(ServerKind::Ollama) => {
                let mut out = None;
                for (_, base) in &bases {
                    if let Some(server) = ollama(&client, base).await {
                        out = Some(server);
                        break;
                    }
                }
                out
            }
            Some(ServerKind::LmStudio) | None => {
                let mut out = None;
                for (port, base) in bases.iter().take(MAX_PROBES) {
                    if kind.is_none()
                        && self
                            .probes
                            .lock()
                            .ok()
                            .is_some_and(|p| p.get(&(pid, *port)) == Some(&false))
                    {
                        continue;
                    }
                    let server = match lm_studio(&client, base).await {
                        Some(s) => Some(s),
                        None => openai(&client, base).await,
                    };
                    if let Ok(mut probes) = self.probes.lock() {
                        probes.insert((pid, *port), server.is_some());
                    }
                    if server.is_some() {
                        out = server;
                        break;
                    }
                }
                out
            }
            Some(ServerKind::OpenAi) => None,
        };
        if let (Some(server), Ok(mut servers)) = (&found, self.servers.lock()) {
            servers.insert(pid, (server.kind, server.address.clone()));
        }
        found
    }

    async fn omlx(&self, client: &reqwest::Client, pid: u32, base: &str) -> Option<ModelServer> {
        let key = omlx_key();
        let mut request = client.get(format!("{base}/api/status"));
        if let Some(key) = &key {
            request = request.bearer_auth(key);
        }
        let status: Option<serde_json::Value> = match request.send().await {
            Ok(r) if r.status().is_success() => r.json().await.ok(),
            _ => None,
        };
        let catalog: Vec<serde_json::Value> = get_json(client, &format!("{base}/v1/models"))
            .await
            .and_then(|v| v.get("data").and_then(|d| d.as_array()).cloned())
            .unwrap_or_default();

        let Some(status) = status else {
            // Without the key only the health summary is open.
            let health = get_json(client, &format!("{base}/health")).await?;
            let pool = health.get("engine_pool")?;
            return Some(ModelServer {
                kind: ServerKind::Omlx,
                address: base.to_string(),
                version: None,
                models: catalog_entries(&catalog, None),
                memory_used: pool.get("current_model_memory").and_then(|v| v.as_u64()),
                memory_limit: pool.get("final_ceiling").and_then(|v| v.as_u64()),
                active: None,
                waiting: None,
                requests_per_min: None,
                tokens_per_sec: None,
                total_requests: None,
                can_unload: false,
                note: Some(crate::tr!(
                    "Загружено моделей: {count}. Какие именно, oMLX сообщает только с API-ключом из его настроек (~/.omlx/settings.json), а его прочитать не удалось.",
                    count = pool.get("loaded_count").and_then(|v| v.as_u64()).unwrap_or(0)
                )),
            });
        };
        let loaded: HashSet<String> = status
            .get("loaded_models")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|m| m.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let total_requests = status.get("total_requests").and_then(|v| v.as_u64());
        let completion = status
            .get("total_completion_tokens")
            .and_then(|v| v.as_u64());
        let (requests_per_min, tokens_per_sec) = match (total_requests, completion) {
            (Some(requests), Some(tokens)) => self.rates(pid, requests, tokens),
            _ => (None, None),
        };
        let mut models = catalog_entries(&catalog, Some(&loaded));
        for id in &loaded {
            if !models.iter().any(|m| &m.id == id) {
                models.push(ModelEntry {
                    id: id.clone(),
                    loaded: Some(true),
                    size: None,
                    kind: None,
                    detail: None,
                });
            }
        }
        sort_models(&mut models);
        Some(ModelServer {
            kind: ServerKind::Omlx,
            address: base.to_string(),
            version: status
                .get("version")
                .and_then(|v| v.as_str())
                .map(String::from),
            models,
            memory_used: status.get("model_memory_used").and_then(|v| v.as_u64()),
            memory_limit: status.get("model_memory_max").and_then(|v| v.as_u64()),
            active: status.get("active_requests").and_then(|v| v.as_u64()),
            waiting: status.get("waiting_requests").and_then(|v| v.as_u64()),
            requests_per_min,
            tokens_per_sec,
            total_requests,
            can_unload: key.is_some(),
            note: None,
        })
    }

    /// Requests per minute and generated tokens per second since the last reading.
    fn rates(&self, pid: u32, requests: u64, tokens: u64) -> (Option<f64>, Option<f64>) {
        let Ok(mut counters) = self.counters.lock() else {
            return (None, None);
        };
        let now = Instant::now();
        let out = match counters.get(&pid) {
            Some((at, r, t)) if at.elapsed() < Duration::from_secs(120) && requests >= *r => {
                let seconds = now.duration_since(*at).as_secs_f64().max(0.001);
                (
                    Some((requests - r) as f64 * 60.0 / seconds),
                    Some(tokens.saturating_sub(*t) as f64 / seconds),
                )
            }
            _ => (None, None),
        };
        counters.insert(pid, (now, requests, tokens));
        out
    }
}

fn catalog_entries(
    catalog: &[serde_json::Value],
    loaded: Option<&HashSet<String>>,
) -> Vec<ModelEntry> {
    catalog
        .iter()
        .filter_map(|m| {
            let id = m.get("id")?.as_str()?.to_string();
            let context = m.get("max_model_len").and_then(|v| v.as_u64());
            Some(ModelEntry {
                loaded: loaded.map(|set| set.contains(&id)),
                id,
                size: None,
                kind: m.get("model_type").and_then(|v| v.as_str()).map(model_kind),
                detail: context
                    .map(|c| crate::tr!("контекст до {count} тыс. токенов", count = c / 1024)),
            })
        })
        .collect()
}

fn model_kind(raw: &str) -> String {
    match raw {
        "llm" => crate::tr!("текст"),
        "vlm" => crate::tr!("текст и изображения"),
        "audio_stt" => crate::tr!("распознавание речи"),
        "audio_tts" => crate::tr!("синтез речи"),
        "embedding" | "embeddings" => crate::tr!("эмбеддинги"),
        "reranker" => crate::tr!("ранжирование"),
        other => other.to_string(),
    }
}

fn sort_models(models: &mut [ModelEntry]) {
    models.sort_by(|a, b| {
        b.loaded
            .unwrap_or(false)
            .cmp(&a.loaded.unwrap_or(false))
            .then(a.id.to_lowercase().cmp(&b.id.to_lowercase()))
    });
}

async fn ollama(client: &reqwest::Client, base: &str) -> Option<ModelServer> {
    let running = get_json(client, &format!("{base}/api/ps")).await?;
    let version = get_json(client, &format!("{base}/api/version"))
        .await
        .and_then(|v| v.get("version").and_then(|s| s.as_str()).map(String::from));
    let installed = get_json(client, &format!("{base}/api/tags")).await;
    let mut models: Vec<ModelEntry> = running
        .get("models")
        .and_then(|m| m.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|m| {
                    let details = m.get("details");
                    let detail = [
                        details
                            .and_then(|d| d.get("parameter_size"))
                            .and_then(|v| v.as_str()),
                        details
                            .and_then(|d| d.get("quantization_level"))
                            .and_then(|v| v.as_str()),
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ");
                    Some(ModelEntry {
                        id: m.get("name")?.as_str()?.to_string(),
                        loaded: Some(true),
                        size: m.get("size").and_then(|v| v.as_u64()),
                        kind: None,
                        detail: (!detail.is_empty()).then_some(detail),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let memory_used = models.iter().filter_map(|m| m.size).sum::<u64>();
    if let Some(list) = installed
        .as_ref()
        .and_then(|v| v.get("models"))
        .and_then(|m| m.as_array())
    {
        for m in list {
            let Some(id) = m.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            if !models.iter().any(|x| x.id == id) {
                models.push(ModelEntry {
                    id: id.to_string(),
                    loaded: Some(false),
                    size: m.get("size").and_then(|v| v.as_u64()),
                    kind: None,
                    detail: None,
                });
            }
        }
    }
    sort_models(&mut models);
    Some(ModelServer {
        kind: ServerKind::Ollama,
        address: base.to_string(),
        version,
        models,
        memory_used: Some(memory_used),
        memory_limit: None,
        active: None,
        waiting: None,
        requests_per_min: None,
        tokens_per_sec: None,
        total_requests: None,
        can_unload: true,
        note: None,
    })
}

async fn lm_studio(client: &reqwest::Client, base: &str) -> Option<ModelServer> {
    let list = get_json(client, &format!("{base}/api/v0/models")).await?;
    let data = list.get("data")?.as_array()?;
    // Only LM Studio's own API reports a load state per model.
    if !data.iter().any(|m| m.get("state").is_some()) {
        return None;
    }
    let mut models: Vec<ModelEntry> = data
        .iter()
        .filter_map(|m| {
            Some(ModelEntry {
                id: m.get("id")?.as_str()?.to_string(),
                loaded: Some(m.get("state").and_then(|s| s.as_str()) == Some("loaded")),
                size: None,
                kind: m.get("type").and_then(|v| v.as_str()).map(model_kind),
                detail: m
                    .get("quantization")
                    .and_then(|v| v.as_str())
                    .map(String::from),
            })
        })
        .collect();
    sort_models(&mut models);
    Some(ModelServer {
        kind: ServerKind::LmStudio,
        address: base.to_string(),
        version: None,
        models,
        memory_used: None,
        memory_limit: None,
        active: None,
        waiting: None,
        requests_per_min: None,
        tokens_per_sec: None,
        total_requests: None,
        can_unload: false,
        note: None,
    })
}

async fn openai(client: &reqwest::Client, base: &str) -> Option<ModelServer> {
    let list = get_json(client, &format!("{base}/v1/models")).await?;
    let data = list.get("data")?.as_array()?;
    let models: Vec<ModelEntry> = data
        .iter()
        .filter_map(|m| {
            Some(ModelEntry {
                id: m.get("id")?.as_str()?.to_string(),
                loaded: None,
                size: None,
                kind: None,
                detail: None,
            })
        })
        .collect();
    if models.is_empty() {
        return None;
    }
    Some(ModelServer {
        kind: ServerKind::OpenAi,
        address: base.to_string(),
        version: None,
        models,
        memory_used: None,
        memory_limit: None,
        active: None,
        waiting: None,
        requests_per_min: None,
        tokens_per_sec: None,
        total_requests: None,
        can_unload: false,
        note: None,
    })
}

async fn get_json(client: &reqwest::Client, url: &str) -> Option<serde_json::Value> {
    let response = client.get(url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.json().await.ok()
}

fn client() -> Option<reqwest::Client> {
    // The system proxy (a VPN app, say) must not see requests to local servers.
    reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .no_proxy()
        .build()
        .ok()
}

/// oMLX keeps its API key in its own settings file in the user's home.
fn omlx_key() -> Option<String> {
    let path = std::path::Path::new(&std::env::var("HOME").ok()?).join(".omlx/settings.json");
    let settings: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    settings
        .get("auth")?
        .get("api_key")?
        .as_str()
        .filter(|k| !k.is_empty())
        .map(String::from)
}

#[tauri::command]
pub async fn model_unload(
    pid: u32,
    start_time: u64,
    model: String,
    app: tauri::AppHandle,
) -> Result<String, String> {
    use tauri::Manager;
    if !alive(&app, pid, start_time) {
        return Err(crate::tr!("Процесс уже завершился."));
    }
    let (kind, base) = app
        .state::<Inspector>()
        .servers
        .lock()
        .map_err(|e| e.to_string())?
        .get(&pid)
        .cloned()
        .ok_or_else(|| crate::tr!("Сервер моделей ещё не опрошен."))?;
    let client = client().ok_or_else(|| crate::tr!("Не удалось создать HTTP-клиент."))?;
    let response = match kind {
        ServerKind::Omlx => {
            let key = omlx_key().ok_or_else(|| crate::tr!("Нет API-ключа oMLX."))?;
            client
                .post(format!("{base}/v1/models/{}/unload", path_segment(&model)))
                .bearer_auth(key)
                .send()
                .await
        }
        ServerKind::Ollama => {
            client
                .post(format!("{base}/api/generate"))
                .json(&serde_json::json!({ "model": model, "keep_alive": 0 }))
                .send()
                .await
        }
        _ => {
            return Err(crate::tr!(
                "Этот сервер не умеет выгружать модели по запросу."
            ))
        }
    }
    .map_err(|e| crate::tr!("Сервер не ответил: {e}", e = e))?;
    let status = response.status();
    if status.as_u16() == 202 {
        return Ok(crate::tr!(
            "{model} выгрузится, как только закончатся текущие запросы.",
            model = model
        ));
    }
    if status.is_success() {
        return Ok(crate::tr!("{model} выгружена из памяти.", model = model));
    }
    let body = response.text().await.unwrap_or_default();
    Err(crate::tr!(
        "Сервер ответил {status}: {body}",
        status = status,
        body = body.chars().take(200).collect::<String>()
    ))
}

fn path_segment(raw: &str) -> String {
    raw.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

// ---- process control --------------------------------------------------------

fn alive(app: &tauri::AppHandle, pid: u32, start_time: u64) -> bool {
    use tauri::Manager;
    let state = app.state::<crate::state::AppState>();
    let Ok(sys) = state.sys.lock() else {
        return false;
    };
    sys.process(sysinfo::Pid::from(pid as usize))
        .is_some_and(|p| p.start_time() == start_time)
}

fn is_protected(pid: u32, name: &str) -> bool {
    pid <= 1 || pid == std::process::id() || VITAL.contains(&name)
}

/// Pause, resume, quit or force quit one process. Pause and resume also cover
/// its descendants: a browser's or model server's work runs in helpers.
#[tauri::command]
pub async fn process_control(
    pid: u32,
    start_time: u64,
    action: String,
    app: tauri::AppHandle,
) -> Result<String, String> {
    use tauri::Manager;
    let state = app.state::<crate::state::AppState>();
    let (name, parents) = {
        let sys = state.sys.lock().map_err(|e| e.to_string())?;
        let name = sys
            .process(sysinfo::Pid::from(pid as usize))
            .map(|p| p.name().to_string_lossy().into_owned())
            .unwrap_or_default();
        let parents: Vec<(u32, u32)> = sys
            .processes()
            .iter()
            .map(|(pid, p)| (pid.as_u32(), p.parent().map(|x| x.as_u32()).unwrap_or(0)))
            .collect();
        (name, parents)
    };
    let family = descendants(pid, &parents);
    if !alive(&app, pid, start_time) {
        return Err(crate::tr!("Процесс уже завершился."));
    }
    if is_protected(pid, &name) {
        return Err(crate::tr!(
            "Этот процесс нужен macOS или самому Task Manager: его нельзя останавливать отсюда."
        ));
    }
    // Unreadable means another user's process: proc_pidinfo refuses those.
    let current = crate::limiter::process_state(pid)
        .filter(|s| s.start == start_time && s.own)
        .ok_or_else(|| {
            crate::tr!(
                "Процесс другого пользователя или системная служба: для этого нужны права администратора."
            )
        })?;
    let (signal, tree) = match action.as_str() {
        "pause" => {
            if current.has_tty {
                return Err(crate::tr!(
                    "Процесс запущен в терминале: пауза отсюда сломает терминал. Нажмите там Ctrl+Z."
                ));
            }
            (libc::SIGSTOP, true)
        }
        "resume" => (libc::SIGCONT, true),
        "quit" => (libc::SIGTERM, false),
        "kill" => (libc::SIGKILL, false),
        other => return Err(crate::tr!("Неизвестное действие: {other}", other = other)),
    };
    let mut targets = vec![pid];
    if tree {
        let protected = ancestors_of_self(&parents);
        targets.extend(family.into_iter().filter(|child| {
            !protected.contains(child)
                && crate::limiter::process_state(*child).is_some_and(|s| s.own && !s.has_tty)
        }));
    }
    let mut done = 0;
    for target in &targets {
        if unsafe { libc::kill(*target as libc::pid_t, signal) } == 0 {
            done += 1;
        }
    }
    if done == 0 {
        return Err(crate::tr!(
            "macOS не дал отправить сигнал: {e}",
            e = std::io::Error::last_os_error()
        ));
    }
    let extra = if targets.len() > 1 {
        crate::tr!(" вместе с дочерними процессами ({count})", count = done - 1)
    } else {
        String::new()
    };
    Ok(match action.as_str() {
        "pause" => crate::tr!("{name} на паузе{extra}.", name = name, extra = extra),
        "resume" => crate::tr!(
            "{name} продолжает работу{extra}.",
            name = name,
            extra = extra
        ),
        "quit" => crate::tr!("{name}: отправлен запрос на завершение.", name = name),
        _ => crate::tr!("{name} завершён принудительно.", name = name),
    })
}

/// This app and everything above it: pausing any of them would freeze the card.
fn ancestors_of_self(parents: &[(u32, u32)]) -> HashSet<u32> {
    let map: HashMap<u32, u32> = parents.iter().copied().collect();
    let mut out = HashSet::new();
    let mut pid = std::process::id();
    while pid > 1 && out.insert(pid) {
        pid = map.get(&pid).copied().unwrap_or(0);
    }
    out
}

fn descendants(root: u32, parents: &[(u32, u32)]) -> Vec<u32> {
    let mut out = Vec::new();
    let mut frontier = vec![root];
    while let Some(parent) = frontier.pop() {
        for (pid, ppid) in parents {
            if *ppid == parent && *pid != root && !out.contains(pid) {
                out.push(*pid);
                frontier.push(*pid);
            }
        }
    }
    out
}

// ---- readers ------------------------------------------------------------------

#[derive(Default, Debug, PartialEq)]
struct Fd {
    fd: String,
    access: char,
    kind: String,
    size: Option<u64>,
    name: String,
    state: Option<String>,
}

/// Output of a short system tool, or None if it fails or outlasts `limit`
/// (lsof can stall on a process the kernel is busy tearing down or paging).
fn run_tool(mut command: Command, limit: Duration) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    // Read on a thread: a full pipe would otherwise keep the tool from exiting.
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    reader.join().ok()
}

const TOOL_LIMIT: Duration = Duration::from_secs(5);

/// Another user's files come from the read-only root helper, when installed.
fn read_fds_of(pid: u32, own: bool) -> Vec<Fd> {
    if !own {
        if let Some(out) = crate::helper::ask(&format!("fds {pid}")) {
            return parse_lsof(&String::from_utf8_lossy(&out));
        }
    }
    read_fds(pid)
}

fn read_fds(pid: u32) -> Vec<Fd> {
    let mut command = Command::new("/usr/sbin/lsof");
    command.args(["-nP", "-w", "-p", &pid.to_string(), "-F", "fatsnT"]);
    let Some(stdout) = run_tool(command, TOOL_LIMIT) else {
        return Vec::new();
    };
    parse_lsof(&String::from_utf8_lossy(&stdout))
}

fn parse_lsof(raw: &str) -> Vec<Fd> {
    let mut out = Vec::new();
    let mut current: Option<Fd> = None;
    for line in raw.lines() {
        let Some(tag) = line.chars().next() else {
            continue;
        };
        let value = &line[tag.len_utf8()..];
        if tag == 'f' {
            out.extend(current.take());
            current = Some(Fd {
                fd: value.to_string(),
                access: ' ',
                ..Default::default()
            });
            continue;
        }
        let Some(fd) = current.as_mut() else { continue };
        match tag {
            'a' => fd.access = value.chars().next().unwrap_or(' '),
            't' => fd.kind = value.to_string(),
            's' => fd.size = value.parse().ok(),
            'n' => fd.name = value.to_string(),
            'T' => {
                if let Some(state) = value.strip_prefix("ST=") {
                    fd.state = Some(state.to_string());
                }
            }
            _ => {}
        }
    }
    out.extend(current);
    out
}

fn file_sizes(fds: &[Fd]) -> HashMap<String, u64> {
    fds.iter()
        .filter(|fd| fd.kind == "REG")
        .filter_map(|fd| Some((fd.name.clone(), fd.size?)))
        .collect()
}

fn merge_access(a: char, b: char) -> char {
    match (a, b) {
        ('u', _) | (_, 'u') | ('r', 'w') | ('w', 'r') => 'u',
        ('w', _) | (_, 'w') => 'w',
        ('r', _) | (_, 'r') => 'r',
        _ => ' ',
    }
}

const MODEL_EXTENSIONS: &[&str] = &[
    "safetensors",
    "gguf",
    "ggml",
    "npz",
    "mlmodel",
    "mlpackage",
    "onnx",
    "pt",
    "pth",
    "ckpt",
    "tflite",
];
const PARTIAL_EXTENSIONS: &[&str] = &["crdownload", "download", "part", "partial", "opdownload"];
const SYSTEM_PREFIXES: &[&str] = &[
    "/System/",
    "/usr/",
    "/bin/",
    "/sbin/",
    "/Library/Apple/",
    "/private/var/db/",
    "/dev/",
    "/Library/Preferences/",
    "/private/var/run/",
    "/Library/Fonts/",
    "/Library/Caches/com.apple.",
];

/// What kind of open file this is, or None for system and program files.
fn classify(path: &str, home: &str) -> Option<&'static str> {
    if SYSTEM_PREFIXES.iter().any(|p| path.starts_with(p))
        || path.contains(".app/Contents/")
        || path.contains(".framework/")
        || path.contains(".bundle/")
        // Per-user system caches (Metal shaders, code signing) under /var/folders/*/C.
        || (path.starts_with("/private/var/folders/") && path.contains("/C/com.apple."))
    {
        return None;
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(
        ext.as_str(),
        "dylib" | "so" | "car" | "nib" | "ttf" | "otf" | "ttc" | "dat" | "pyc"
    ) && !path.starts_with(&format!("{home}/Downloads/"))
    {
        return None;
    }
    // Ollama stores weights as extensionless blobs.
    if path.contains("/.ollama/models/blobs/sha256") {
        return Some("model");
    }
    if PARTIAL_EXTENSIONS.contains(&ext.as_str()) || path.contains(".download/") {
        return Some("download");
    }
    if MODEL_EXTENSIONS.contains(&ext.as_str()) {
        return Some(if is_model_cache(path, name) {
            "data"
        } else {
            "model"
        });
    }
    if path.starts_with("/private/var/folders/")
        || path.starts_with("/private/tmp/")
        || path.starts_with("/tmp/")
    {
        return Some("temp");
    }
    if let Some(rest) = path.strip_prefix(home).and_then(|r| r.strip_prefix('/')) {
        let hidden = rest
            .split('/')
            .next()
            .is_some_and(|first| first.starts_with('.'));
        if !rest.starts_with("Library/") && !hidden {
            return Some("document");
        }
    }
    Some("data")
}

/// Servers keep their context (KV) cache on disk in the weights' format:
/// oMLX under ~/.omlx/cache, named by hash. Those are not models.
fn is_model_cache(path: &str, name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    path.contains("/.omlx/cache/")
        || (stem.len() >= 32 && stem.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn kind_rank(kind: &str) -> u8 {
    match kind {
        "download" => 0,
        "model" => 1,
        "document" => 2,
        "data" => 3,
        _ => 4,
    }
}

#[derive(Debug, PartialEq)]
struct Connection {
    key: String,
    local: (IpAddr, u16),
    remote: (IpAddr, u16),
    rx: u64,
    tx: u64,
}

fn read_traffic(pid: u32) -> Vec<Connection> {
    let mut command = Command::new("/usr/bin/nettop");
    command.args([
        "-p",
        &pid.to_string(),
        "-n",
        "-x",
        "-L",
        "1",
        "-J",
        "bytes_in,bytes_out",
    ]);
    let Some(stdout) = run_tool(command, TOOL_LIMIT) else {
        return Vec::new();
    };
    parse_connections(&String::from_utf8_lossy(&stdout))
}

/// `tcp4 192.0.2.10:51615<->203.0.113.50:443,5730,822,` per connection;
/// IPv6 ends in `.port`. Listeners (`<->*:*`) are skipped: lsof reports them.
fn parse_connections(raw: &str) -> Vec<Connection> {
    raw.lines()
        .filter_map(|line| {
            let mut fields = line.split(',');
            let head = fields.next()?;
            let rx = fields
                .next()
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0);
            let tx = fields
                .next()
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0);
            let (proto, pair) = head.split_once(' ')?;
            let (local, remote) = pair.split_once("<->")?;
            let v6 = proto.ends_with('6');
            Some(Connection {
                key: head.to_string(),
                local: endpoint(local, v6)?,
                remote: endpoint(remote, v6)?,
                rx,
                tx,
            })
        })
        .collect()
}

fn endpoint(raw: &str, v6: bool) -> Option<(IpAddr, u16)> {
    let (host, port) = if v6 {
        raw.rsplit_once('.')?
    } else {
        raw.rsplit_once(':')?
    };
    let host = host.split('%').next()?;
    Some((host.parse().ok()?, port.parse().ok()?))
}

fn lsof_endpoint((ip, port): (IpAddr, u16)) -> String {
    match ip {
        IpAddr::V4(ip) => format!("{ip}:{port}"),
        IpAddr::V6(ip) => format!("[{ip}]:{port}"),
    }
}

/// "peer->us" socket names of every loopback TCP connection the user owns,
/// mapped to the process holding that end.
fn loopback_owners() -> HashMap<String, u32> {
    // The helper sees every user's sockets (root services' too).
    let stdout = crate::helper::ask("loopback").or_else(|| {
        let mut command = Command::new("/usr/sbin/lsof");
        command.args([
            "-nP",
            "-w",
            "-iTCP@127.0.0.1",
            "-iTCP@[::1]",
            "-sTCP:ESTABLISHED",
            "-F",
            "pn",
        ]);
        run_tool(command, TOOL_LIMIT)
    });
    let Some(stdout) = stdout else {
        return HashMap::new();
    };
    let mut out = HashMap::new();
    let mut pid = 0;
    for line in String::from_utf8_lossy(&stdout).lines() {
        if let Some(v) = line.strip_prefix('p') {
            pid = v.parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix('n') {
            if pid != 0 {
                out.insert(v.to_string(), pid);
            }
        }
    }
    out
}

fn service(port: u16) -> Option<String> {
    Some(match port {
        443 => "HTTPS".into(),
        80 | 8080 => "HTTP".into(),
        53 => "DNS".into(),
        853 => crate::tr!("DNS по TLS"),
        22 => "SSH".into(),
        993 | 143 => crate::tr!("почта (IMAP)"),
        465 | 587 | 25 => crate::tr!("почта (SMTP)"),
        5228 => crate::tr!("уведомления Google"),
        5223 => crate::tr!("уведомления Apple"),
        3478 | 19302..=19309 => crate::tr!("звонки"),
        _ => return None,
    })
}

fn address_note(ip: IpAddr) -> Option<String> {
    match ip {
        IpAddr::V4(v4) if v4.octets()[0] == 198 && (v4.octets()[1] & 0xfe) == 18 => {
            Some(crate::tr!("адрес выдан VPN: настоящее имя сайта скрыто"))
        }
        IpAddr::V4(v4) if v4.is_private() => Some(crate::tr!("локальная сеть")),
        IpAddr::V6(v6) if (v6.segments()[0] & 0xffc0) == 0xfe80 => {
            Some(crate::tr!("локальная сеть"))
        }
        _ => None,
    }
}

fn wants_lookup(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || (v4.octets()[0] == 198 && (v4.octets()[1] & 0xfe) == 18))
        }
        IpAddr::V6(v6) => {
            !(v6.is_loopback() || v6.is_unspecified() || (v6.segments()[0] & 0xffc0) == 0xfe80)
        }
    }
}

#[cfg(target_os = "macos")]
fn reverse_dns(ip: IpAddr) -> Option<String> {
    let mut host = [0 as libc::c_char; 1025];
    let rc = unsafe {
        match ip {
            IpAddr::V4(v4) => {
                let mut sa: libc::sockaddr_in = std::mem::zeroed();
                sa.sin_len = std::mem::size_of::<libc::sockaddr_in>() as u8;
                sa.sin_family = libc::AF_INET as u8;
                sa.sin_addr = libc::in_addr {
                    s_addr: u32::from_ne_bytes(v4.octets()),
                };
                libc::getnameinfo(
                    &sa as *const _ as *const libc::sockaddr,
                    std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
                    host.as_mut_ptr(),
                    host.len() as libc::socklen_t,
                    std::ptr::null_mut(),
                    0,
                    libc::NI_NAMEREQD,
                )
            }
            IpAddr::V6(v6) => {
                let mut sa: libc::sockaddr_in6 = std::mem::zeroed();
                sa.sin6_len = std::mem::size_of::<libc::sockaddr_in6>() as u8;
                sa.sin6_family = libc::AF_INET6 as u8;
                sa.sin6_addr = libc::in6_addr {
                    s6_addr: v6.octets(),
                };
                libc::getnameinfo(
                    &sa as *const _ as *const libc::sockaddr,
                    std::mem::size_of::<libc::sockaddr_in6>() as libc::socklen_t,
                    host.as_mut_ptr(),
                    host.len() as libc::socklen_t,
                    std::ptr::null_mut(),
                    0,
                    libc::NI_NAMEREQD,
                )
            }
        }
    };
    if rc != 0 {
        return None;
    }
    let name = unsafe { std::ffi::CStr::from_ptr(host.as_ptr()) }
        .to_string_lossy()
        .trim_end_matches('.')
        .to_string();
    (!name.is_empty()).then_some(name)
}

#[cfg(not(target_os = "macos"))]
fn reverse_dns(_ip: IpAddr) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lsof_fields() {
        let raw = "p42\nfcwd\na \ntDIR\ns704\nn/Users/me/project\nf12\nau\ntREG\ns2048\nn/Users/me/Downloads/big file.zip.crdownload\nf4\nau\ntIPv4\nn127.0.0.1:8000\nTST=LISTEN\nTQR=0\n";
        let fds = parse_lsof(raw);
        assert_eq!(fds.len(), 3);
        assert_eq!(fds[0].fd, "cwd");
        assert_eq!(fds[1].size, Some(2048));
        assert_eq!(fds[1].access, 'u');
        assert_eq!(fds[1].name, "/Users/me/Downloads/big file.zip.crdownload");
        assert_eq!(fds[2].state.as_deref(), Some("LISTEN"));
    }

    #[test]
    fn parses_nettop_connections() {
        let raw = ",bytes_in,bytes_out,\nTunnel.87097,241797969,154175828,\n\
            tcp4 127.0.0.1:51624<->127.0.0.1:8000,0,15081,\n\
            tcp4 192.0.2.10:51615<->203.0.113.50:443,5730,822,\n\
            tcp6 fe80::84a:8fd1:3a9f:2ba6%en0.51105<->fe80::10bd:ce3a:e3d0:11e4%en0.49682,1301,1874,\n\
            tcp4 *:5000<->*:*,,,\nudp4 *:*<->*:*,,,\n";
        let c = parse_connections(raw);
        assert_eq!(c.len(), 3);
        assert_eq!(c[0].remote, ("127.0.0.1".parse().unwrap(), 8000));
        assert_eq!((c[1].rx, c[1].tx), (5730, 822));
        assert_eq!(c[2].local.1, 51105);
        assert_eq!(lsof_endpoint(c[0].remote), "127.0.0.1:8000");
    }

    #[test]
    fn classifies_open_files() {
        let home = "/Users/me";
        assert_eq!(classify("/usr/lib/dyld", home), None);
        assert_eq!(
            classify("/Applications/X.app/Contents/Resources/a.json", home),
            None
        );
        assert_eq!(classify("/Users/me/Library/Fonts/a.ttf", home), None);
        assert_eq!(
            classify("/Users/me/Downloads/x.dmg.crdownload", home),
            Some("download")
        );
        assert_eq!(
            classify("/Users/me/.omlx/models/q/model.safetensors", home),
            Some("model")
        );
        // oMLX's on-disk context cache is not a model.
        assert_eq!(
            classify("/Users/me/.omlx/cache/0/004768c0c76e226eb2a418366c726f5f9cf6736ac9faf701a51eb74a537ca81b.safetensors", home),
            Some("data")
        );
        assert_eq!(
            classify("/Users/me/.omlx/cache/_boundary_snapshots/88954-bcc4/8d586d046d5b24a0edff9762f43cc33d263e5be3c96cae6037134c97b5b9300f.safetensors", home),
            Some("data")
        );
        assert_eq!(
            classify("/x/kv/0123456789abcdef0123456789abcdef.safetensors", home),
            Some("data")
        );
        assert_eq!(
            classify("/x/q/model-00001-of-00003.safetensors", home),
            Some("model")
        );
        assert_eq!(
            classify("/Users/me/Documents/report.pdf", home),
            Some("document")
        );
        assert_eq!(
            classify("/Users/me/Library/Application Support/x/db.sqlite", home),
            Some("data")
        );
        assert_eq!(classify("/Users/me/.cache/pip/x", home), Some("data"));
        assert_eq!(
            classify("/private/var/folders/ab/T/upload.tmp", home),
            Some("temp")
        );
        assert_eq!(
            classify(
                "/private/var/folders/ab/C/com.apple.metal/1/libraries.data",
                home
            ),
            None
        );
    }

    #[test]
    fn browsers_are_found_by_their_outer_bundle() {
        let chrome = browser_for_path(
            "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Versions/158/Helpers/Google Chrome Helper (GPU).app/Contents/MacOS/Google Chrome Helper (GPU)",
        )
        .expect("chrome");
        assert_eq!(chrome.bundle_id, "com.google.Chrome");
        assert_eq!(
            browser_for_path("/Applications/Safari.app/Contents/MacOS/Safari")
                .unwrap()
                .name,
            "Safari"
        );
        assert!(browser_for_path("/Applications/Telegram.app/Contents/MacOS/Telegram").is_none());
        let tabs =
            parse_tabs(r#"[[7,1,true,"Почта","https://mail.example/"],[null,2,false,"",""]]"#)
                .unwrap();
        assert_eq!(tabs[0].id, Some(7));
        assert_eq!(
            parse_tab_metrics(
                7,
                r#"{"heap":1048576,"video":true,"audio":false,"hidden":false,"frames":2}"#
            ),
            TabMetrics {
                id: 7,
                heap: Some(1048576),
                video: true,
                ..Default::default()
            }
        );
        assert!(parse_tab_metrics(7, "").silent);
        assert_eq!(tabs.len(), 2);
        assert!(tabs[0].active && tabs[0].title == "Почта");
        assert!(parse_tabs("oops").is_err());
    }

    #[test]
    fn access_merges_and_descendants_follow_parents() {
        assert_eq!(merge_access('r', 'w'), 'u');
        assert_eq!(merge_access(' ', 'r'), 'r');
        assert_eq!(merge_access('w', ' '), 'w');
        let parents = [(2, 1), (3, 2), (4, 3), (5, 1)];
        let mut d = descendants(2, &parents);
        d.sort();
        assert_eq!(d, vec![3, 4]);
        assert_eq!(path_segment("a b/c:1"), "a%20b%2Fc%3A1");
    }

    /// Live look at a running process: `PID=123 cargo test live_activity -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_activity() {
        let pid: u32 = std::env::var("PID").expect("PID").parse().unwrap();
        // Another user's process (WindowServer) is known only from sysinfo,
        // as in the app.
        let mut snapshot = sysinfo::System::new();
        snapshot.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        let found = snapshot
            .process(sysinfo::Pid::from(pid as usize))
            .expect("alive");
        let own = found
            .user_id()
            .is_some_and(|uid| **uid == unsafe { libc::getuid() });
        let start = found.start_time();
        let inspector = Inspector::default();
        let local = inspector
            .read_local(pid, start, Some(Seen { own }), "", &HashMap::new())
            .expect("read");
        println!(
            "own {own} files {} notes {:?} needs_helper {}",
            local.activity.files.len(),
            local.activity.notes,
            local.activity.needs_helper
        );
        let a = &local.activity;
        println!(
            "cwd {:?} hidden {} listening {:?}",
            a.cwd, a.hidden_files, a.listening
        );
        let mut sys = sysinfo::System::new();
        sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[sysinfo::Pid::from(pid as usize)]),
            true,
            sysinfo::ProcessRefreshKind::everything(),
        );
        let p = sys
            .process(sysinfo::Pid::from(pid as usize))
            .expect("process");
        let command: Vec<String> = p
            .cmd()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let command = command.join(" ");
        let environ: Vec<String> = p
            .environ()
            .iter()
            .map(|e| e.to_string_lossy().into_owned())
            .collect();
        let hints = crate::model_info::Hints {
            pid,
            start,
            command: &command,
            environ: &environ,
            cwd: a.cwd.as_deref(),
        };
        let models = crate::model_info::describe(&local.model_paths, &hints, &inspector.models);
        for m in &models {
            println!(
                "model {} | {:?} | {:?} | {:?} | open {}/{} | {} {:?} | {}",
                m.name,
                m.size_label,
                m.precision,
                m.task,
                m.files_open,
                m.files_total,
                m.source,
                m.source_detail,
                m.path
            );
        }
        for f in a.files.iter().take(15) {
            println!(
                "file {:8} {:5} {:>12?} {:?} {}",
                f.kind, f.access, f.size, f.growth, f.path
            );
        }
        for r in a.remotes.iter().take(15) {
            println!(
                "net {} {} x{} in {:.0} B/s out {:.0} B/s peer {:?}",
                r.host,
                r.address,
                r.connections,
                r.rx_rate,
                r.tx_rate,
                r.peer.as_ref().map(|p| &p.name)
            );
        }
        let rt = tokio_free_block_on(inspector.model_server(pid, "omlx", "", &local.listen_ports));
        if let Some(s) = rt {
            println!(
                "server {:?} {} loaded {:?}",
                s.kind,
                s.address,
                s.models
                    .iter()
                    .filter(|m| m.loaded == Some(true))
                    .map(|m| &m.id)
                    .collect::<Vec<_>>()
            );
        }
    }

    fn tokio_free_block_on<F: std::future::Future>(f: F) -> F::Output {
        tauri::async_runtime::block_on(f)
    }
}
