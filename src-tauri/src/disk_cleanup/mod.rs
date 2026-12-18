//! Disk space explorer behind the storage card: largest and stale files,
//! folder sizes, installed apps with their leftovers, rebuildable caches,
//! and moving any of them to the Trash or deleting them for good.
//!
//! The scan of the home folder is saved to the app's cache folder. On the
//! next request only the folders macOS's FSEvents journal reports as changed
//! since then are re-read; a full walk happens on the first run, when the
//! journal cannot answer, or on request.
//!
//! Every path the UI sends back is checked by `check_deletable`: the frontend
//! can only pick things inside the home folder (below its top-level folders)
//! or app bundles in the Applications folders, never system locations.
mod fsevents;
mod tree;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, RwLock,
    },
    time::{Duration, SystemTime},
};
use tauri::{AppHandle, Emitter, Manager};
use tree::{allocated, unix, Tree, Walker};

/// I/O-bound walk: a few threads saturate the SSD without eating the CPU budget.
const SCAN_THREADS: usize = 6;
/// Folders smaller than this are folded into "small files and folders".
const MIN_LISTED: u64 = 1024 * 1024;
/// Past this many changed folders a fresh walk is about as fast.
const MAX_TARGETS: usize = 300_000;
const TREE_FILE: &str = "disk-tree.bin";
const APPS_FILE: &str = "app-sizes.json";

/// Home subfolders that are not walked: other apps' sandboxed data (reading it
/// raises a macOS privacy prompt per app), cloud placeholders (deleting there
/// deletes in the cloud) and the Trash (sized separately).
const SKIPPED: [&str; 5] = [
    "Library/Containers",
    "Library/Group Containers",
    "Library/Mobile Documents",
    "Library/CloudStorage",
    ".Trash",
];

#[derive(Debug, Clone, Serialize)]
pub struct FileItem {
    pub path: String,
    pub name: String,
    pub size: u64,
    /// Latest of last access and last change, unix seconds.
    pub used: Option<i64>,
    pub modified: Option<i64>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct ScanProgress {
    pub running: bool,
    /// "load" | "changes" | "update" | "full" while running.
    pub phase: String,
    pub files: u64,
    pub bytes: u64,
    pub current: String,
    /// Folders re-read by an update.
    pub changed: u64,
    pub finished_at: Option<i64>,
    pub total: Option<u64>,
    pub folders: Option<u64>,
    pub errors: Option<u64>,
    /// How the last finished pass went: "loaded" | "updated" | "full".
    pub last: Option<String>,
    pub home: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Leftover {
    pub path: String,
    pub size: Option<u64>,
    /// Matched by bundle id (safe to preselect) rather than by display name.
    pub exact: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppItem {
    pub path: String,
    pub name: String,
    pub bundle_id: Option<String>,
    pub version: Option<String>,
    pub size: u64,
    pub last_used: Option<i64>,
    pub running: bool,
    pub system: bool,
    pub leftovers: Vec<Leftover>,
}

#[derive(Debug, Clone, Serialize)]
pub struct JunkItem {
    pub category: String,
    pub note: String,
    pub path: String,
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FolderView {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub parent: Option<String>,
    pub folders: Vec<FolderEntry>,
    pub files: Vec<FileItem>,
    /// Bytes in this folder not shown as a listed child.
    pub other: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FolderEntry {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub has_children: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RemoveOutcome {
    pub path: String,
    pub ok: bool,
    pub error: Option<String>,
    pub freed: u64,
}

/// Bundle size keyed by a stamp of its Info.plist, so unchanged apps are
/// never walked again.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct AppSize {
    stamp: u64,
    size: u64,
}

#[derive(Default)]
pub struct CleanupState {
    tree: RwLock<Option<Tree>>,
    load_tried: AtomicBool,
    progress: Mutex<ScanProgress>,
    running: AtomicBool,
    cancel: AtomicBool,
    apps: Mutex<Vec<AppItem>>,
    app_sizes: Mutex<Option<HashMap<String, AppSize>>>,
}

fn home() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| crate::tr!("Не удалось определить домашнюю папку"))
}

fn now() -> i64 {
    unix(Ok(SystemTime::now())).unwrap_or(0)
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn skip_set(root: &Path) -> HashSet<PathBuf> {
    SKIPPED.iter().map(|s| root.join(s)).collect()
}

fn cache_file(app: &AppHandle, name: &str) -> Option<PathBuf> {
    let dir = app.path().app_cache_dir().ok()?;
    fs::create_dir_all(&dir).ok()?;
    Some(dir.join(name))
}

fn pool() -> Result<rayon::ThreadPool, String> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(SCAN_THREADS)
        .thread_name(|i| format!("disk-scan-{i}"))
        .build()
        .map_err(|e| e.to_string())
}

/// Fill the progress fields that describe the tree as it now stands.
fn describe(progress: &mut ScanProgress, tree: &Tree) {
    progress.finished_at = Some(tree.finished_at);
    progress.total = tree.nodes.first().map(|n| n.total);
    progress.folders = Some(tree.live_nodes() as u64);
}

/// Read the saved tree once per launch, if there is one for this home folder.
fn ensure_loaded(app: &AppHandle) -> bool {
    let state = app.state::<CleanupState>();
    if state.load_tried.swap(true, Ordering::SeqCst) {
        return false;
    }
    let (Ok(root), Some(file)) = (home(), cache_file(app, TREE_FILE)) else {
        return false;
    };
    let Ok(tree) = Tree::load(&file) else {
        return false;
    };
    if tree.root != root {
        return false;
    }
    if let Ok(mut p) = state.progress.lock() {
        describe(&mut p, &tree);
        p.last = Some("loaded".into());
    }
    let Ok(mut guard) = state.tree.write() else {
        return false;
    };
    if guard.is_none() {
        *guard = Some(tree);
    }
    true
}

fn emit_progress(app: &AppHandle, event: &str) {
    let state = app.state::<CleanupState>();
    let progress = state.progress.lock().map(|p| p.clone()).unwrap_or_default();
    let _ = app.emit_to("main", event, progress);
}

fn set_phase(app: &AppHandle, phase: &str, changed: u64) {
    if let Ok(mut p) = app.state::<CleanupState>().progress.lock() {
        p.phase = phase.into();
        p.changed = changed;
    }
    emit_progress(app, "disk-scan-progress");
}

/// Bring the tree up to date: load the saved one, then re-read what FSEvents
/// says changed since it was taken, or walk everything when that is not possible.
fn run_scan(app: &AppHandle, full: bool) -> Result<(), String> {
    let state = app.state::<CleanupState>();
    let root = home()?;
    let skip = skip_set(&root);
    if !full {
        set_phase(app, "load", 0);
        if ensure_loaded(app) {
            emit_progress(app, "disk-scan-updated");
        }
    }
    let walker = Walker::new(&root, &skip, &state.cancel).map_err(|e| e.to_string())?;
    let pool = pool()?;
    let journal = fsevents::journal(&root);
    // Taken before reading anything: changes during the walk show up next time.
    let event_id = fsevents::current_id();
    let since = if full {
        None
    } else {
        state
            .tree
            .read()
            .map_err(|e| e.to_string())?
            .as_ref()
            .filter(|t| t.event_id != 0 && t.journal.is_some() && t.journal == journal)
            .map(|t| t.event_id)
    };
    let done = AtomicBool::new(false);
    let outcome: Result<&str, String> = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(300));
                if let Ok(mut p) = state.progress.lock() {
                    p.files = walker.files.load(Ordering::Relaxed);
                    p.bytes = walker.bytes.load(Ordering::Relaxed);
                    p.current = walker.current.lock().map(|c| c.clone()).unwrap_or_default();
                }
                emit_progress(app, "disk-scan-progress");
            }
        });
        let result = (|| {
            if let Some(since) = since {
                set_phase(app, "changes", 0);
                let changes = fsevents::changes_since(&root, since, Duration::from_secs(90));
                if !changes.full {
                    let work: Vec<(u32, bool, PathBuf, Vec<Box<str>>)> = {
                        let guard = state.tree.read().map_err(|e| e.to_string())?;
                        let tree = guard
                            .as_ref()
                            .ok_or_else(|| crate::tr!("Сохранённый анализ пропал"))?;
                        tree::targets(tree, &changes.dirs, &skip)
                            .into_iter()
                            .map(|(node, recursive)| {
                                let names = tree.nodes[node as usize]
                                    .children
                                    .iter()
                                    .map(|&c| tree.nodes[c as usize].name.clone())
                                    .collect();
                                (node, recursive, tree.path_of(node), names)
                            })
                            .collect()
                    };
                    if work.len() <= MAX_TARGETS {
                        set_phase(app, "update", work.len() as u64);
                        let patches = pool.install(|| {
                            work.par_iter()
                                .map(|(node, recursive, path, names)| {
                                    tree::read_patch(&walker, path, *node, *recursive, names)
                                })
                                .collect()
                        });
                        if state.cancel.load(Ordering::Relaxed) {
                            return Err(crate::tr!("Обновление остановлено"));
                        }
                        let mut guard = state.tree.write().map_err(|e| e.to_string())?;
                        let tree = guard
                            .as_mut()
                            .ok_or_else(|| crate::tr!("Сохранённый анализ пропал"))?;
                        tree.apply(patches);
                        tree.event_id = event_id;
                        tree.journal = journal;
                        tree.finished_at = now();
                        return Ok("updated");
                    }
                }
            }
            set_phase(app, "full", 0);
            let scanned = pool.install(|| walker.walk(&root, "".into(), 0));
            if state.cancel.load(Ordering::Relaxed) {
                return Err(crate::tr!("Сканирование остановлено"));
            }
            let tree = Tree::from_scan(root.clone(), scanned, event_id, journal, now());
            *state.tree.write().map_err(|e| e.to_string())? = Some(tree);
            Ok("full")
        })();
        done.store(true, Ordering::Relaxed);
        result
    });
    let last = outcome?;
    let guard = state.tree.read().map_err(|e| e.to_string())?;
    if let Some(tree) = guard.as_ref() {
        if let Ok(mut p) = state.progress.lock() {
            describe(&mut p, tree);
            p.errors = Some(walker.errors.load(Ordering::Relaxed));
            p.last = Some(last.into());
        }
        if let Some(file) = cache_file(app, TREE_FILE) {
            let _ = tree.save(&file);
        }
    }
    drop(guard);
    emit_progress(app, "disk-scan-updated");
    Ok(())
}

/// Starts an update (or with `full`, a fresh walk) in the background.
#[tauri::command]
pub fn disk_scan_start(app: AppHandle, full: Option<bool>) -> Result<ScanProgress, String> {
    let state = app.state::<CleanupState>();
    if state.running.swap(true, Ordering::SeqCst) {
        return disk_scan_status(app.clone());
    }
    state.cancel.store(false, Ordering::SeqCst);
    let progress = {
        let mut p = state.progress.lock().map_err(|e| e.to_string())?;
        p.running = true;
        p.phase = "load".into();
        p.files = 0;
        p.bytes = 0;
        p.current.clear();
        p.changed = 0;
        p.home = home()?.to_string_lossy().into_owned();
        p.clone()
    };
    let handle = app.clone();
    std::thread::Builder::new()
        .name("disk-scan".into())
        .spawn(move || {
            let result = run_scan(&handle, full.unwrap_or(false));
            let state = handle.state::<CleanupState>();
            let progress = state
                .progress
                .lock()
                .map(|mut p| {
                    p.running = false;
                    p.phase.clear();
                    p.clone()
                })
                .unwrap_or_default();
            state.running.store(false, Ordering::SeqCst);
            let _ = handle.emit_to(
                "main",
                "disk-scan-done",
                serde_json::json!({ "progress": progress, "error": result.err() }),
            );
        })
        .map_err(|e| {
            state.running.store(false, Ordering::SeqCst);
            e.to_string()
        })?;
    Ok(progress)
}

#[tauri::command]
pub fn disk_scan_status(app: AppHandle) -> Result<ScanProgress, String> {
    let state = app.state::<CleanupState>();
    let mut p = state.progress.lock().map_err(|e| e.to_string())?.clone();
    p.running = state.running.load(Ordering::SeqCst);
    if p.home.is_empty() {
        p.home = home()?.to_string_lossy().into_owned();
    }
    Ok(p)
}

/// The window closed: the tree (hundreds of MB for a large home folder) stays
/// on disk only and is read back in well under a second on the next request.
#[tauri::command]
pub fn disk_release(app: AppHandle) {
    let state = app.state::<CleanupState>();
    if state.running.load(Ordering::SeqCst) {
        return;
    }
    if let Ok(mut guard) = state.tree.write() {
        *guard = None;
        state.load_tried.store(false, Ordering::SeqCst);
    };
}

#[tauri::command]
pub fn disk_scan_cancel(app: AppHandle) {
    app.state::<CleanupState>()
        .cancel
        .store(true, Ordering::SeqCst);
}

fn with_tree<T>(app: &AppHandle, f: impl FnOnce(&Tree) -> T) -> Result<T, String> {
    ensure_loaded(app);
    let state = app.state::<CleanupState>();
    let guard = state.tree.read().map_err(|e| e.to_string())?;
    guard
        .as_ref()
        .map(f)
        .ok_or_else(|| crate::tr!("Диск ещё не просканирован"))
}

fn file_item(path: PathBuf, file: &tree::BigFile) -> FileItem {
    FileItem {
        name: file.name.to_string(),
        path: path.to_string_lossy().into_owned(),
        size: file.size,
        used: file.used,
        modified: file.modified,
    }
}

/// Large files, biggest first, optionally only those idle since `cutoff`.
fn big_files(tree: &Tree, cutoff: Option<i64>, limit: usize) -> Vec<FileItem> {
    let mut list: Vec<(u32, &tree::BigFile)> = tree
        .big
        .iter()
        .filter(|(&dir, _)| tree.alive(dir))
        .flat_map(|(&dir, files)| files.iter().map(move |f| (dir, f)))
        .filter(|(_, f)| cutoff.is_none_or(|c| f.used.is_some_and(|u| u < c)))
        .collect();
    list.sort_unstable_by(|a, b| b.1.size.cmp(&a.1.size));
    list.into_iter()
        .take(limit)
        .map(|(dir, f)| file_item(tree.path_of(dir).join(&*f.name), f))
        .collect()
}

#[tauri::command]
pub async fn disk_largest_files(app: AppHandle, limit: usize) -> Result<Vec<FileItem>, String> {
    with_tree(&app, |t| big_files(t, None, limit.min(5000)))
}

#[tauri::command]
pub async fn disk_stale_files(
    app: AppHandle,
    days: u32,
    limit: usize,
) -> Result<Vec<FileItem>, String> {
    let cutoff = now() - i64::from(days) * 86_400;
    with_tree(&app, |t| big_files(t, Some(cutoff), limit.min(5000)))
}

#[tauri::command]
pub async fn disk_folder(app: AppHandle, path: Option<String>) -> Result<FolderView, String> {
    with_tree(&app, |tree| {
        let dir = path.map(PathBuf::from).unwrap_or_else(|| tree.root.clone());
        let index = tree
            .find(&dir)
            .ok_or_else(|| crate::tr!("Папка не найдена в анализе"))?;
        let node = &tree.nodes[index as usize];
        let mut folders: Vec<FolderEntry> = node
            .children
            .iter()
            .map(|&c| &tree.nodes[c as usize])
            .filter(|child| child.total >= MIN_LISTED)
            .map(|child| FolderEntry {
                path: dir.join(&*child.name).to_string_lossy().into_owned(),
                name: child.name.to_string(),
                size: child.total,
                has_children: !child.children.is_empty(),
            })
            .collect();
        folders.sort_unstable_by(|a, b| b.size.cmp(&a.size));
        folders.truncate(300);
        let mut files: Vec<FileItem> = tree
            .big
            .get(&index)
            .into_iter()
            .flatten()
            .map(|f| file_item(dir.join(&*f.name), f))
            .collect();
        files.sort_unstable_by(|a, b| b.size.cmp(&a.size));
        let listed: u64 =
            folders.iter().map(|f| f.size).sum::<u64>() + files.iter().map(|f| f.size).sum::<u64>();
        Ok(FolderView {
            path: dir.to_string_lossy().into_owned(),
            name: if index == 0 {
                crate::tr!("Домашняя папка")
            } else {
                name_of(&dir)
            },
            size: node.total,
            parent: (index != 0)
                .then(|| dir.parent().map(|p| p.to_string_lossy().into_owned()))
                .flatten(),
            folders,
            files,
            other: node.total.saturating_sub(listed),
        })
    })?
}

/// Rebuildable data: caches, logs, build products and package stores.
#[tauri::command]
pub async fn disk_junk(app: AppHandle) -> Result<Vec<JunkItem>, String> {
    with_tree(&app, junk)
}

fn junk(tree: &Tree) -> Vec<JunkItem> {
    let root = &tree.root;
    let mut out = Vec::new();
    let mut push = |category: &str, note: &str, path: &Path| {
        if let Some(index) = tree.find(path) {
            let size = tree.nodes[index as usize].total;
            if size >= MIN_LISTED {
                out.push(JunkItem {
                    category: category.into(),
                    note: note.into(),
                    path: path.to_string_lossy().into_owned(),
                    name: name_of(path),
                    size,
                });
            }
        }
    };
    let children = |path: &Path| -> Vec<PathBuf> {
        tree.find(path)
            .map(|i| {
                tree.nodes[i as usize]
                    .children
                    .iter()
                    .map(|&c| path.join(&*tree.nodes[c as usize].name))
                    .collect()
            })
            .unwrap_or_default()
    };
    for child in children(&root.join("Library/Caches")) {
        push(
            &crate::tr!("Кэш программ"),
            &crate::tr!(
                "Программа заново создаст кэш при необходимости. Перед удалением лучше закрыть её."
            ),
            &child,
        );
    }
    for child in children(&root.join("Library/Logs")) {
        push(
            &crate::tr!("Журналы"),
            &crate::tr!("Старые журналы работы программ."),
            &child,
        );
    }
    let dev: [(&str, String); 12] = [
        (
            "Library/Developer/Xcode/DerivedData",
            crate::tr!("Промежуточные файлы сборки Xcode, пересоздаются при сборке."),
        ),
        (
            "Library/Developer/Xcode/Archives",
            crate::tr!("Архивы сборок Xcode для публикации. Удаляйте, если они не нужны."),
        ),
        (
            "Library/Developer/Xcode/iOS DeviceSupport",
            crate::tr!("Символы отладки для подключавшихся iPhone, загрузятся снова."),
        ),
        (
            "Library/Developer/Xcode/watchOS DeviceSupport",
            crate::tr!("Символы отладки для часов, загрузятся снова."),
        ),
        (
            "Library/Developer/CoreSimulator/Caches",
            crate::tr!("Кэш симуляторов Xcode."),
        ),
        (
            ".npm/_cacache",
            crate::tr!("Кэш пакетов npm, загрузится снова."),
        ),
        (
            "Library/pnpm/store",
            crate::tr!("Хранилище пакетов pnpm, загрузится снова."),
        ),
        (".bun/install/cache", crate::tr!("Кэш пакетов Bun.")),
        (".gradle/caches", crate::tr!("Кэш Gradle.")),
        (
            ".cargo/registry",
            crate::tr!("Исходники пакетов Rust, загрузятся снова."),
        ),
        ("go/pkg/mod", crate::tr!("Модули Go, загрузятся снова.")),
        (
            ".m2/repository",
            crate::tr!("Пакеты Maven, загрузятся снова."),
        ),
    ];
    let development = crate::tr!("Разработка");
    for (rel, note) in dev {
        push(&development, &note, &root.join(rel));
    }
    for child in children(&root.join(".cache")) {
        push(
            &crate::tr!("Папка .cache"),
            &crate::tr!("Кэши инструментов командной строки. Здесь бывают скачанные модели: проверьте, прежде чем удалять."),
            &child,
        );
    }
    // Build products: only outermost ones, and only with their project beside them.
    let library = tree.find(&root.join("Library"));
    let mut builds: Vec<(PathBuf, u64)> = Vec::new();
    for (i, node) in tree.nodes.iter().enumerate() {
        let name = &*node.name;
        if node.parent >= u32::MAX - 1
            || node.total < 20 * 1024 * 1024
            || !matches!(name, "node_modules" | "target" | ".venv" | "venv")
        {
            continue;
        }
        let mut ancestors = Vec::new();
        let mut p = node.parent;
        while p < u32::MAX - 1 {
            ancestors.push(p);
            p = tree.nodes[p as usize].parent;
        }
        if library.is_some_and(|l| ancestors.contains(&l))
            || ancestors
                .iter()
                .any(|&a| &*tree.nodes[a as usize].name == "node_modules")
        {
            continue;
        }
        let path = tree.path_of(i as u32);
        let keep = match name {
            "node_modules" => true,
            "target" => path.with_file_name("Cargo.toml").is_file(),
            _ => path.join("pyvenv.cfg").is_file(),
        };
        if keep {
            builds.push((path, node.total));
        }
    }
    builds.sort_unstable_by(|a, b| b.1.cmp(&a.1));
    for (path, size) in builds {
        let name = name_of(&path);
        let note = match name.as_str() {
            "node_modules" => {
                crate::tr!("Зависимости проекта JavaScript, вернутся после npm install.")
            }
            "target" => crate::tr!("Сборка проекта Rust, вернётся после cargo build."),
            _ => crate::tr!("Виртуальное окружение Python, его можно создать заново."),
        };
        let project = path.parent().map(name_of).unwrap_or_default();
        out.push(JunkItem {
            category: crate::tr!("Папки сборки проектов"),
            note,
            path: path.to_string_lossy().into_owned(),
            name: format!("{project}/{name}"),
            size,
        });
    }
    out
}

fn quick_size(path: &Path) -> Option<u64> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_dir() {
        return Some(allocated(&meta));
    }
    let mut total = 0;
    for entry in fs::read_dir(path).ok()?.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            total += quick_size(&entry.path()).unwrap_or(0);
        } else if let Ok(meta) = entry.metadata() {
            total += allocated(&meta);
        }
    }
    Some(total)
}

/// `None` when macOS denies reading the Trash (no Full Disk Access).
#[tauri::command]
pub async fn trash_size() -> Result<Option<u64>, String> {
    let trash = home()?.join(".Trash");
    tauri::async_runtime::spawn_blocking(move || {
        fs::read_dir(&trash).ok()?;
        quick_size(&trash)
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn empty_trash() -> Result<(), String> {
    let output = tauri::async_runtime::spawn_blocking(|| {
        std::process::Command::new("/usr/bin/osascript")
            .args(["-e", "tell application \"Finder\" to empty trash"])
            .output()
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        let text = String::from_utf8_lossy(&output.stderr);
        Err(if text.contains("-1743") {
            crate::tr!("Разрешите Task Manager управлять Finder: Системные настройки → Конфиденциальность и безопасность → Автоматизация.")
        } else {
            crate::tr!("Finder не очистил корзину: {text}", text = text.trim())
        })
    }
}

// --- Applications -----------------------------------------------------------

fn app_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from("/Applications")];
    if let Ok(home) = home() {
        dirs.push(home.join("Applications"));
    }
    dirs
}

fn find_apps() -> Vec<PathBuf> {
    let mut apps = Vec::new();
    for dir in app_dirs() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_dir() {
                continue;
            }
            if path.extension().is_some_and(|e| e == "app") {
                apps.push(path);
            } else if let Ok(inner) = fs::read_dir(&path) {
                // One level of grouping folders, like Utilities or vendor suites.
                apps.extend(
                    inner
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.extension().is_some_and(|e| e == "app") && p.is_dir()),
                );
            }
        }
    }
    apps.sort();
    apps
}

/// One mdls call per attribute for all apps: values come back NUL-separated in
/// argument order, "(null)" for missing ones.
fn mdls(attribute: &str, apps: &[PathBuf]) -> Vec<Option<String>> {
    let output = std::process::Command::new("/usr/bin/mdls")
        .args(["-name", attribute, "-raw"])
        .args(apps)
        .output();
    let mut values: Vec<Option<String>> = output
        .ok()
        .filter(|o| o.status.success() || !o.stdout.is_empty())
        .map(|o| {
            o.stdout
                .split(|&b| b == 0)
                .map(|v| {
                    let v = String::from_utf8_lossy(v).trim().to_string();
                    (!v.is_empty() && v != "(null)").then_some(v)
                })
                .collect()
        })
        .unwrap_or_default();
    values.resize(apps.len(), None);
    values
}

/// "2026-12-02 16:39:52 +0000" → unix seconds (always UTC from mdls).
fn parse_mdls_date(value: &str) -> Option<i64> {
    let mut parts = value.split([' ', '-', ':']);
    let mut next = || parts.next()?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (next()?, next()?, next()?, next()?, next()?, next()?);
    // Days from civil, Howard Hinnant's algorithm.
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss)
}

fn leftovers(bundle_id: Option<&str>, name: &str, tree: Option<&Tree>) -> Vec<Leftover> {
    let Ok(home) = home() else { return Vec::new() };
    let lib = home.join("Library");
    let mut candidates: Vec<(PathBuf, bool)> = Vec::new();
    if let Some(id) = bundle_id {
        for rel in [
            "Application Support",
            "Caches",
            "HTTPStorages",
            "WebKit",
            "Logs",
            "Application Scripts",
        ] {
            candidates.push((lib.join(rel).join(id), true));
        }
        candidates.push((lib.join("Preferences").join(format!("{id}.plist")), true));
        candidates.push((
            lib.join("Saved Application State")
                .join(format!("{id}.savedState")),
            true,
        ));
        candidates.push((
            lib.join("Cookies").join(format!("{id}.binarycookies")),
            true,
        ));
        candidates.push((lib.join("Containers").join(id), true));
    }
    for rel in ["Application Support", "Caches", "Logs"] {
        candidates.push((lib.join(rel).join(name), false));
    }
    let mut seen = HashSet::new();
    candidates
        .into_iter()
        .filter(|(p, _)| fs::symlink_metadata(p).is_ok() && seen.insert(p.clone()))
        .map(|(path, exact)| Leftover {
            // Reading inside another app's container triggers a privacy prompt.
            size: (!path.starts_with(lib.join("Containers")))
                .then(|| {
                    // The saved scan already knows folder sizes under Library.
                    tree.and_then(|t| t.find(&path))
                        .map(|i| tree.map_or(0, |t| t.nodes[i as usize].total))
                        .or_else(|| quick_size(&path))
                })
                .flatten(),
            path: path.to_string_lossy().into_owned(),
            exact,
        })
        .collect()
}

/// Changes whenever the bundle is replaced or updated.
fn bundle_stamp(path: &Path) -> u64 {
    let plist = fs::metadata(path.join("Contents/Info.plist")).ok();
    let bundle = fs::symlink_metadata(path).ok();
    let mtime = plist
        .as_ref()
        .map(|m| (m.mtime() as u64).wrapping_mul(1_000_000_007) ^ m.mtime_nsec() as u64 ^ m.size())
        .unwrap_or(0);
    mtime ^ bundle.map(|m| m.ino().rotate_left(17)).unwrap_or(0)
}

fn app_sizes(app: &AppHandle) -> HashMap<String, AppSize> {
    let state = app.state::<CleanupState>();
    let mut guard = match state.app_sizes.lock() {
        Ok(guard) => guard,
        Err(_) => return HashMap::new(),
    };
    guard
        .get_or_insert_with(|| {
            cache_file(app, APPS_FILE)
                .and_then(|f| fs::read(f).ok())
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default()
        })
        .clone()
}

#[tauri::command]
pub async fn list_applications(app: AppHandle) -> Result<Vec<AppItem>, String> {
    let running: Vec<PathBuf> = {
        let state = app.state::<crate::state::AppState>();
        let sys = state.sys.lock().map_err(|e| e.to_string())?;
        sys.processes()
            .values()
            .filter_map(|p| p.exe().map(Path::to_path_buf))
            .collect()
    };
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        ensure_loaded(&handle);
        let paths = find_apps();
        let ids = mdls("kMDItemCFBundleIdentifier", &paths);
        let versions = mdls("kMDItemVersion", &paths);
        let used = mdls("kMDItemLastUsedDate", &paths);
        let cached = app_sizes(&handle);
        let state = handle.state::<CleanupState>();
        let guard = state.tree.read().map_err(|e| e.to_string())?;
        let tree = guard.as_ref();
        let (mut items, sizes): (Vec<AppItem>, Vec<(String, AppSize)>) = pool()?.install(|| {
            paths
                .par_iter()
                .enumerate()
                .map(|(i, path)| {
                    let name = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let key = path.to_string_lossy().into_owned();
                    let stamp = bundle_stamp(path);
                    let size = match cached.get(&key) {
                        Some(c) if c.stamp == stamp => c.size,
                        _ => quick_size(path).unwrap_or(0),
                    };
                    let bundle_id = ids[i].clone();
                    let item = AppItem {
                        path: key.clone(),
                        system: bundle_id
                            .as_deref()
                            .is_some_and(|id| id.starts_with("com.apple.")),
                        leftovers: leftovers(bundle_id.as_deref(), &name, tree),
                        bundle_id,
                        version: versions[i].clone(),
                        size,
                        last_used: used[i].as_deref().and_then(parse_mdls_date),
                        running: running.iter().any(|exe| exe.starts_with(path)),
                        name,
                    };
                    (item, (key, AppSize { stamp, size }))
                })
                .unzip()
        });
        drop(guard);
        items.sort_unstable_by(|a, b| b.size.cmp(&a.size));
        let sizes: HashMap<String, AppSize> = sizes.into_iter().collect();
        if let Some(file) = cache_file(&handle, APPS_FILE) {
            if let Ok(json) = serde_json::to_vec(&sizes) {
                let _ = fs::write(file, json);
            }
        }
        if let Ok(mut guard) = state.app_sizes.lock() {
            *guard = Some(sizes);
        }
        *state.apps.lock().map_err(|e| e.to_string())? = items.clone();
        Ok(items)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Debug, Serialize)]
pub struct AppIcon {
    pub path: String,
    pub icon: Option<String>,
}

/// Icons only for bundles this module listed itself.
#[tauri::command]
pub async fn get_app_icons(app: AppHandle, paths: Vec<String>) -> Result<Vec<AppIcon>, String> {
    let known: HashSet<String> = app
        .state::<CleanupState>()
        .apps
        .lock()
        .map_err(|e| e.to_string())?
        .iter()
        .map(|a| a.path.clone())
        .collect();
    let paths: Vec<String> = paths
        .into_iter()
        .filter(|p| known.contains(p))
        .take(crate::native_icons::MAX_BATCH)
        .collect();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<crate::state::AppState>();
        let mut icons = state.icons.lock().map_err(|e| e.to_string())?;
        Ok(paths
            .into_iter()
            .map(|path| AppIcon {
                icon: icons.resolve(Path::new(&path)),
                path,
            })
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

// --- Removal ----------------------------------------------------------------

/// Home folders whose removal would break the account, not free space.
const PROTECTED_HOME: [&str; 12] = [
    "Desktop",
    "Documents",
    "Downloads",
    "Library",
    "Movies",
    "Music",
    "Pictures",
    "Public",
    "Applications",
    ".Trash",
    ".ssh",
    ".config",
];

/// Returns the real location to act on: a symlinked parent folder must not
/// smuggle a system path past the home-folder checks.
pub fn check_deletable(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(crate::tr!("Недопустимый путь"));
    }
    fs::symlink_metadata(path).map_err(|_| crate::tr!("Файл уже не существует"))?;
    let (Some(parent), Some(file)) = (path.parent(), path.file_name()) else {
        return Err(crate::tr!("Недопустимый путь"));
    };
    let path = fs::canonicalize(parent)
        .map_err(|e| e.to_string())?
        .join(file);
    let path = path.as_path();
    // Never pick apart a bundle: a half-deleted app is worse than a whole one.
    if path
        .ancestors()
        .skip(1)
        .any(|a| a.extension().is_some_and(|e| e == "app"))
    {
        return Err(crate::tr!(
            "Это часть программы: удаляйте программу целиком"
        ));
    }
    let home = home()?;
    if let Ok(rel) = path.strip_prefix(&home) {
        let parts: Vec<_> = rel.components().collect();
        let top = parts
            .first()
            .map(|c| c.as_os_str().to_string_lossy().into_owned());
        if parts.is_empty() {
            return Err(crate::tr!("Домашнюю папку удалить нельзя"));
        }
        if parts.len() == 1 && top.as_deref().is_some_and(|t| PROTECTED_HOME.contains(&t)) {
            return Err(crate::tr!("Это системная папка пользователя"));
        }
        // ~/Library/<X> holds everyone's settings; only items inside them go.
        if top.as_deref() == Some("Library") && parts.len() < 3 {
            return Err(crate::tr!("Эту папку библиотеки удалять нельзя"));
        }
        if top.as_deref() == Some("Applications") && parts.len() == 1 {
            return Err(crate::tr!("Это системная папка пользователя"));
        }
        return Ok(path.to_path_buf());
    }
    let is_app = path.extension().is_some_and(|e| e == "app");
    let in_apps = app_dirs().iter().any(|dir| {
        path.strip_prefix(dir)
            .is_ok_and(|rel| (1..=2).contains(&rel.components().count()))
    });
    if is_app && in_apps {
        let id = mdls("kMDItemCFBundleIdentifier", &[path.to_path_buf()])
            .pop()
            .flatten();
        if id.is_some_and(|id| id.starts_with("com.apple.")) {
            return Err(crate::tr!("Программы Apple удалять нельзя"));
        }
        return Ok(path.to_path_buf());
    }
    Err(crate::tr!(
        "Удалять можно только файлы в домашней папке и программы"
    ))
}

#[cfg(target_os = "macos")]
fn move_to_trash(path: &Path) -> Result<(), String> {
    use objc2::{class, msg_send, runtime::AnyObject};
    use std::ffi::{CStr, CString};
    let c_path = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
    objc2::rc::autoreleasepool(|_| unsafe {
        let string: *mut AnyObject =
            msg_send![class!(NSString), stringWithUTF8String: c_path.as_ptr()];
        if string.is_null() {
            return Err(crate::tr!("Недопустимый путь"));
        }
        let url: *mut AnyObject = msg_send![class!(NSURL), fileURLWithPath: string];
        let manager: *mut AnyObject = msg_send![class!(NSFileManager), defaultManager];
        let mut error: *mut AnyObject = std::ptr::null_mut();
        let ok: bool = msg_send![
            manager,
            trashItemAtURL: url,
            resultingItemURL: std::ptr::null_mut::<*mut AnyObject>(),
            error: &mut error as *mut *mut AnyObject
        ];
        if ok {
            return Ok(());
        }
        if error.is_null() {
            return Err(crate::tr!("Не удалось переместить в корзину"));
        }
        let text: *mut AnyObject = msg_send![error, localizedDescription];
        let utf8: *const std::ffi::c_char = msg_send![text, UTF8String];
        Err(if utf8.is_null() {
            crate::tr!("Не удалось переместить в корзину")
        } else {
            CStr::from_ptr(utf8).to_string_lossy().into_owned()
        })
    })
}

#[cfg(not(target_os = "macos"))]
fn move_to_trash(_path: &Path) -> Result<(), String> {
    Err(crate::tr!("Корзина поддерживается только на macOS"))
}

fn delete_forever(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
    .map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => {
            crate::tr!("Нет прав. Попробуйте переместить в корзину через Finder")
        }
        _ => e.to_string(),
    })
}

/// Drop removed paths from the saved scan so the lists and folder sizes stay
/// true without rescanning.
fn forget(app: &AppHandle, removed: &[(PathBuf, u64)]) {
    let state = app.state::<CleanupState>();
    let Ok(mut guard) = state.tree.write() else {
        return;
    };
    let Some(tree) = guard.as_mut() else { return };
    for (path, size) in removed {
        if path.starts_with(&tree.root) {
            tree.forget(path, *size);
        }
    }
    if let Ok(mut p) = state.progress.lock() {
        describe(&mut p, tree);
    };
}

#[tauri::command]
pub async fn remove_items(
    app: AppHandle,
    paths: Vec<String>,
    permanent: bool,
) -> Result<Vec<RemoveOutcome>, String> {
    if paths.len() > 5000 {
        return Err(crate::tr!("Слишком много объектов за раз"));
    }
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = handle.state::<CleanupState>();
        let mut removed = Vec::new();
        let outcomes: Vec<RemoveOutcome> = paths
            .into_iter()
            .map(|raw| {
                let path = PathBuf::from(&raw);
                let size = state
                    .tree
                    .read()
                    .ok()
                    .and_then(|guard| {
                        let tree = guard.as_ref()?;
                        if let Some(i) = tree.find(&path) {
                            return Some(tree.nodes[i as usize].total);
                        }
                        let dir = tree.find(path.parent()?)?;
                        let name = path.file_name()?.to_string_lossy();
                        tree.big
                            .get(&dir)?
                            .iter()
                            .find(|f| *f.name == *name)
                            .map(|f| f.size)
                    })
                    .or_else(|| quick_size(&path))
                    .unwrap_or(0);
                let result = check_deletable(&path).and_then(|real| {
                    if permanent {
                        delete_forever(&real)
                    } else {
                        move_to_trash(&real)
                    }
                });
                if result.is_ok() {
                    removed.push((path, size));
                }
                RemoveOutcome {
                    ok: result.is_ok(),
                    error: result.err(),
                    freed: size,
                    path: raw,
                }
            })
            .collect();
        forget(&handle, &removed);
        if let Ok(mut apps) = state.apps.lock() {
            apps.retain(|a| !removed.iter().any(|(p, _)| Path::new(&a.path) == p));
        }
        Ok(outcomes)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn reveal_in_finder(path: String) -> Result<(), String> {
    let path = PathBuf::from(path);
    if !path.is_absolute() || fs::symlink_metadata(&path).is_err() {
        return Err(crate::tr!("Файл не найден"));
    }
    std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(&path)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mdls_dates_are_utc() {
        assert_eq!(parse_mdls_date("1970-01-01 00:00:00 +0000"), Some(0));
        assert_eq!(
            parse_mdls_date("2026-12-02 16:39:52 +0000"),
            Some(1_796_229_592)
        );
        assert_eq!(parse_mdls_date("(null)"), None);
    }

    #[test]
    fn system_locations_are_never_deletable() {
        let home = home().unwrap();
        for path in [
            PathBuf::from("/"),
            PathBuf::from("/System"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/Applications"),
            home.clone(),
            home.join("Documents"),
            home.join("Library"),
            home.join("Library/Application Support"),
            home.join("Documents/../Library"),
            PathBuf::from("relative/path"),
        ] {
            assert!(check_deletable(&path).is_err(), "{path:?} must be refused");
        }
    }

    #[test]
    fn user_files_and_inner_library_items_are_deletable() {
        let dir = home()
            .unwrap()
            .join(format!(".task-manager-test-{}", std::process::id()));
        fs::create_dir_all(dir.join("inner")).unwrap();
        assert!(check_deletable(&dir).is_ok());
        assert!(check_deletable(&dir.join("inner")).is_ok());
        let bundle = dir.join("Fake.app/Contents");
        fs::create_dir_all(&bundle).unwrap();
        assert!(check_deletable(&bundle).is_err());
        fs::remove_dir_all(&dir).unwrap();
        assert!(check_deletable(&dir).is_err(), "missing paths are refused");
    }
}

#[cfg(test)]
mod live {
    use super::*;
    use std::time::Instant;

    /// Real run on this account's home folder: full walk, save, load, then an
    /// FSEvents update. `cargo test --release live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn full_scan_then_incremental_update() {
        let root = home().unwrap();
        let skip = skip_set(&root);
        let cancel = AtomicBool::new(false);
        let walker = Walker::new(&root, &skip, &cancel).unwrap();
        let pool = pool().unwrap();
        let event_id = fsevents::current_id();
        let journal = fsevents::journal(&root);
        let started = Instant::now();
        let scanned = pool.install(|| walker.walk(&root, "".into(), 0));
        let tree = Tree::from_scan(root.clone(), scanned, event_id, journal, now());
        println!(
            "full walk: {} files, {:.1} GB, {} folders in {:?}",
            walker.files.load(Ordering::Relaxed),
            tree.nodes[0].total as f64 / 1e9,
            tree.live_nodes(),
            started.elapsed()
        );
        let file = std::env::temp_dir().join("tm-live-tree.bin");
        let t = Instant::now();
        tree.save(&file).unwrap();
        println!(
            "saved {:.1} MB in {:?}",
            fs::metadata(&file).unwrap().len() as f64 / 1e6,
            t.elapsed()
        );
        let t = Instant::now();
        let mut tree = Tree::load(&file).unwrap();
        println!("loaded in {:?}", t.elapsed());
        for f in big_files(&tree, None, 3) {
            println!("{:>8.2} GB  {}", f.size as f64 / 1e9, f.path);
        }
        println!("junk items: {}", junk(&tree).len());

        let probe = root.join(format!(".tm-live-probe-{}", std::process::id()));
        fs::create_dir_all(&probe).unwrap();
        fs::write(probe.join("data"), vec![1u8; 3 * 1024 * 1024]).unwrap();
        std::thread::sleep(Duration::from_secs(2));
        let t = Instant::now();
        let changes = fsevents::changes_since(&root, tree.event_id, Duration::from_secs(60));
        let targets = tree::targets(&tree, &changes.dirs, &skip);
        let walker = Walker::new(&root, &skip, &cancel).unwrap();
        let patches = pool.install(|| {
            targets
                .par_iter()
                .map(|&(node, recursive)| {
                    let names: Vec<Box<str>> = tree.nodes[node as usize]
                        .children
                        .iter()
                        .map(|&c| tree.nodes[c as usize].name.clone())
                        .collect();
                    tree::read_patch(&walker, &tree.path_of(node), node, recursive, &names)
                })
                .collect()
        });
        tree.apply(patches);
        println!(
            "update: {} events, {} folders re-read, full={} in {:?}",
            changes.dirs.len(),
            targets.len(),
            changes.full,
            t.elapsed()
        );
        let found = tree.find(&probe).map(|i| tree.nodes[i as usize].total);
        fs::remove_dir_all(&probe).unwrap();
        fs::remove_file(&file).unwrap();
        assert!(!changes.full);
        assert!(found.unwrap_or(0) >= 3 * 1024 * 1024, "{found:?}");
    }
}
