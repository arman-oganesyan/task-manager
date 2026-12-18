//! "Who is eating the CPU" grouping.
//!
//! A flat process list on a busy Mac is hundreds of short-lived helpers. Here every
//! process is attributed to the thing a person recognises: a Claude Code session
//! (by its project folder), a Codex session, a script started from a terminal or
//! scheduler, an app bundle, or macOS itself. Attribution walks the parent chain,
//! so test runners, browsers and shells started by a session count toward it.

use super::ProcessInfo;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

#[derive(Clone, Debug, Serialize)]
pub struct ProcessGroup {
    pub key: String,
    pub label: String,
    /// "agent" | "script" | "app" | "system"
    pub kind: &'static str,
    /// Heaviest member, so a group can be traced back to a concrete process.
    pub detail: String,
    /// CPU in cores (1.0 = one fully busy core).
    pub cpu_cores: f32,
    pub memory: u64,
    pub processes: u32,
    /// Every member, for the limiter. Not sent to the UI.
    #[serde(skip)]
    pub members: Vec<GroupMember>,
}

/// One process of a group, as the limiter sees it.
#[derive(Clone, Copy, Debug)]
pub struct GroupMember {
    pub pid: u32,
    pub start: u64,
    /// CPU in cores.
    pub cpu: f32,
    /// False for macOS binaries and processes that opted out with
    /// NEOHTOP_NO_THROTTLE=1; the limiter adds its own live checks on top.
    pub stoppable: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct CpuLimits {
    /// Ceiling for the owner's own runs and agents together.
    pub max_cores: f32,
    /// Ceiling while other sessions are active.
    pub shared_cores: f32,
    pub total_cores: f32,
    /// Where `max_cores` came from: "owner-guard" or "default".
    pub source: &'static str,
}

const MAX_DEPTH: usize = 64;

/// Limits come from owner-guard when it is installed, so the line on the chart
/// matches what the agents are actually held to. Read once per app start.
pub fn cpu_limits(total_cores: usize) -> CpuLimits {
    static LIMITS: OnceLock<(Option<f32>, &'static str)> = OnceLock::new();
    let (configured, source) = *LIMITS.get_or_init(read_owner_guard_limit);
    let total = total_cores.max(1) as f32;
    CpuLimits {
        max_cores: configured.unwrap_or((total * 0.9).floor()),
        shared_cores: (total * 0.75).floor(),
        total_cores: total,
        source,
    }
}

fn read_owner_guard_limit() -> (Option<f32>, &'static str) {
    let Some(home) = std::env::var_os("HOME") else {
        return (None, "default");
    };
    let home = Path::new(&home);
    let files = [home.join(".config/owner-guard/config.json")];
    for file in files {
        let value = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|json| json["limits"]["cpu_cores_max"].as_f64());
        if let Some(cores) = value.filter(|c| *c > 0.0) {
            return (Some(cores as f32), "owner-guard");
        }
    }
    (None, "default")
}

enum Owner {
    Agent { key: String, label: String },
    Script { key: String, label: String },
    App(String),
    System,
}

pub fn group_processes(sys: &sysinfo::System, processes: &[ProcessInfo]) -> Vec<ProcessGroup> {
    let by_pid: HashMap<u32, &ProcessInfo> = processes.iter().map(|p| (p.pid, p)).collect();
    let mut groups: HashMap<String, (ProcessGroup, f32)> = HashMap::new();

    for process in processes {
        let (key, label, kind) = match owner(sys, &by_pid, process) {
            Owner::Agent { key, label } => (key, label, "agent"),
            Owner::Script { key, label } => (key, label, "script"),
            Owner::App(name) => (format!("app:{name}"), name, "app"),
            Owner::System => ("system".into(), crate::tr!("macOS (система)"), "system"),
        };
        let cores = process.cpu_usage.max(0.0) / 100.0;
        let entry = groups.entry(key.clone()).or_insert_with(|| {
            (
                ProcessGroup {
                    key,
                    label,
                    kind,
                    detail: String::new(),
                    cpu_cores: 0.0,
                    memory: 0,
                    processes: 0,
                    members: vec![],
                },
                -1.0,
            )
        });
        entry.0.cpu_cores += cores;
        entry.0.memory += process.memory_usage;
        entry.0.processes += 1;
        entry.0.members.push(GroupMember {
            pid: process.pid,
            start: process.start_time,
            cpu: cores,
            // Judged per process, not by group: a session may run macOS tools.
            stoppable: !is_system_path(&process.command)
                && !process.environ.iter().any(|e| e == "NEOHTOP_NO_THROTTLE=1"),
        });
        if cores > entry.1 {
            entry.1 = cores;
            entry.0.detail = format!("{} ({})", process.name, process.pid);
        }
    }

    let mut list: Vec<ProcessGroup> = groups.into_values().map(|(g, _)| g).collect();
    list.sort_by(|a, b| {
        b.cpu_cores
            .total_cmp(&a.cpu_cores)
            .then_with(|| b.memory.cmp(&a.memory))
            .then_with(|| a.key.cmp(&b.key))
    });
    list
}

/// Who a few processes belong to (label, kind), for the "what loads it" lists.
pub fn owners_of(
    sys: &sysinfo::System,
    processes: &[ProcessInfo],
    pids: &[u32],
) -> HashMap<u32, (String, &'static str)> {
    let by_pid: HashMap<u32, &ProcessInfo> = processes.iter().map(|p| (p.pid, p)).collect();
    pids.iter()
        .filter_map(|pid| {
            let owner = match owner(sys, &by_pid, by_pid.get(pid)?) {
                Owner::Agent { label, .. } => (label, "agent"),
                Owner::Script { label, .. } => (label, "script"),
                Owner::App(name) => (name, "app"),
                Owner::System => (crate::tr!("macOS (система)"), "system"),
            };
            Some((*pid, owner))
        })
        .collect()
}

fn owner(
    sys: &sysinfo::System,
    by_pid: &HashMap<u32, &ProcessInfo>,
    process: &ProcessInfo,
) -> Owner {
    if process.pid <= 1 {
        return Owner::System;
    }
    // Nearest agent session wins, so a browser started by a test inside a Claude
    // session belongs to that session and not to "Google Chrome".
    let mut top = process;
    let mut current = Some(process);
    let mut depth = 0;
    while let Some(p) = current {
        if is_claude_session(p) {
            let (folder_key, folder) = folder_label(sys, p.pid);
            return Owner::Agent {
                key: format!("claude:{folder_key}"),
                label: format!("Claude · {folder}"),
            };
        }
        if is_codex_session(p) {
            let (folder_key, folder) = folder_label(sys, p.pid);
            return Owner::Agent {
                key: format!("codex:{folder_key}"),
                label: format!("Codex · {folder}"),
            };
        }
        top = p;
        depth += 1;
        if p.ppid <= 1 || depth >= MAX_DEPTH {
            break;
        }
        current = by_pid.get(&p.ppid).copied();
    }

    let interpreter =
        top.command.contains(".framework/") && !top.command.starts_with("/Applications/");
    if let Some(app) = app_name(&top.command).filter(|_| !interpreter) {
        return if is_system_path(&top.command) {
            Owner::System
        } else {
            Owner::App(app)
        };
    }
    if is_system_path(&top.command) || is_service_account(&top.user) {
        return Owner::System;
    }
    // A detached run (reparented to launchd) is its own group, named after the
    // script it runs and the folder it runs in.
    let (folder_key, folder) = folder_label(sys, top.pid);
    Owner::Script {
        key: format!("script:{} · {folder_key}", script_name(top)),
        label: format!("{} · {folder}", script_name(top)),
    }
}

/// root and macOS's own service accounts (_windowserver is 88,
/// _coreaudiod 202); people's accounts start at 501.
fn is_service_account(user: &str) -> bool {
    user.parse::<u32>().is_ok_and(|uid| uid < 500)
}

fn is_claude_session(p: &ProcessInfo) -> bool {
    // The Claude Code CLI ships inside the desktop app's support folder; the
    // "disclaimer" wrapper in front of it is not the session itself.
    p.name == "claude" && p.command.contains("/claude-code/")
        || p.command
            .split_whitespace()
            .next()
            .is_some_and(|exe| exe.ends_with("/bin/claude") || exe == "claude")
}

fn is_codex_session(p: &ProcessInfo) -> bool {
    p.name == "codex"
        && !p.command.contains("/.codex/plugins/")
        && !p.command.contains("app-server")
}

/// Group keys are saved in limits.json, so the "no folder" part of a key
/// stays this Russian id in every language; only the label is translated.
const NO_FOLDER_KEY: &str = "без папки"; // i18n-ignore: id in saved limits

/// (part of the group key, part of the label) for the folder a process runs in.
fn folder_label(sys: &sysinfo::System, pid: u32) -> (String, String) {
    let cwd = sys
        .process(sysinfo::Pid::from_u32(pid))
        .and_then(|p| p.cwd())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    if cwd.is_empty() || cwd == "/" || cwd.contains("/scratch-workspaces/") {
        return (NO_FOLDER_KEY.into(), crate::tr!("без папки"));
    }
    let name = Path::new(&cwd)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or(cwd);
    (name.clone(), name)
}

/// Outermost `.app` bundle in the executable path: helpers deep inside
/// `Google Chrome.app/.../Helpers/X.app` still count as Google Chrome.
fn app_name(command: &str) -> Option<String> {
    let end = command.find(".app/").or_else(|| {
        command
            .split_whitespace()
            .next()
            .filter(|exe| exe.ends_with(".app"))
            .map(|exe| exe.len() - 4)
    })?;
    let start = command[..end].rfind('/').map(|i| i + 1).unwrap_or(0);
    let name = command[start..end].trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn is_system_path(command: &str) -> bool {
    [
        "/System/",
        "/usr/libexec/",
        "/usr/bin/",
        "/usr/sbin/",
        "/sbin/",
        "/Library/Apple/",
    ]
    .iter()
    .any(|prefix| command.starts_with(prefix))
}

fn script_name(p: &ProcessInfo) -> String {
    const SCRIPT: [&str; 7] = [".py", ".sh", ".js", ".mjs", ".ts", ".rb", ".pl"];
    let args: Vec<&str> = p.command.split_whitespace().collect();
    args.iter()
        .skip(1)
        .find(|a| !a.starts_with('-') && SCRIPT.iter().any(|ext| a.ends_with(ext)))
        .or_else(|| args.first())
        .map(|a| {
            Path::new(a)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| a.to_string())
        })
        .unwrap_or_else(|| p.name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_name_uses_outermost_bundle() {
        assert_eq!(
            app_name("/Applications/Google Chrome.app/Contents/Frameworks/X.framework/Helpers/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer) --type=renderer").as_deref(),
            Some("Google Chrome")
        );
        assert_eq!(app_name("/usr/bin/python3 sched.py"), None);
    }

    #[test]
    fn script_name_prefers_the_script_argument() {
        let p = ProcessInfo {
            gpu_usage: None,
            pid: 10,
            ppid: 1,
            name: "Python".into(),
            cpu_usage: 0.0,
            memory_usage: 0,
            status: "Running".into(),
            user: "501".into(),
            command: "/usr/bin/python3 -B /tmp/run/sched.py --fast".into(),
            threads: None,
            environ: vec![],
            root: String::new(),
            virtual_memory: 0,
            start_time: 0,
            run_time: 0,
            disk_usage: (0, 0),
            session_id: None,
            ports: vec![],
        };
        assert_eq!(script_name(&p), "sched.py");
    }

    #[test]
    fn macos_service_accounts_are_system() {
        assert!(is_service_account("0"));
        assert!(is_service_account("88"));
        assert!(!is_service_account("501"));
        assert!(!is_service_account("-"));
    }

    /// Prints the live grouping of this machine: `cargo test live_groups -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_groups() {
        let mut sys = sysinfo::System::new_all();
        for _ in 0..2 {
            std::thread::sleep(std::time::Duration::from_secs(2));
            sys.refresh_all();
        }
        let processes = super::super::ProcessMonitor::new()
            .collect_processes(&sys)
            .unwrap();
        let groups = group_processes(&sys, &processes);
        let total: f32 = groups.iter().map(|g| g.cpu_cores).sum();
        println!(
            "total {total:.1} cores, {} groups, limits {:?}",
            groups.len(),
            cpu_limits(sys.cpus().len())
        );
        for g in groups.iter().take(20) {
            println!(
                "{:6.2} {:>4} {:7} {:<45} {}",
                g.cpu_cores, g.processes, g.kind, g.label, g.detail
            );
        }
    }
}
