//! Per-group resource limits.
//!
//! macOS has no cgroups, so a CPU ceiling is enforced the way `cpulimit` does it:
//! every 100 ms each over-limit group runs for a fraction of the period (its
//! "duty") and is held with SIGSTOP for the rest. Memory and GPU cannot be
//! capped per process on macOS at all; for those the limiter only warns.
//!
//! What is never stopped:
//! - processes with a controlling terminal (stopping a terminal's foreground
//!   job makes the shell take the terminal back and the job then dies on I/O);
//! - macOS binaries (/System, /usr/libexec, /usr/sbin, /sbin, /Library/Apple),
//!   other users' processes, this app and its parents;
//! - processes started with NEOHTOP_NO_THROTTLE=1 in their environment;
//! - groups seen pausing their own processes (SIGSTOP from someone else) for
//!   the next 10 minutes. Signals carry no owner: a foreign SIGSTOP that lands
//!   while we hold a process is undone by our SIGCONT, so such groups are left
//!   alone instead of fought over.
//!
//! Everything we stopped is resumed at the end of every period, when limits
//! change or are switched off, when readings stop (stale plan), on exit, on
//! panic and on fatal signals. A watcher process resumes them if this app is
//! killed outright (SIGKILL), using the recovery file.

use crate::monitoring::{GroupMember, ProcessGroup};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

const PERIOD: Duration = Duration::from_millis(100);
const MIN_STALE: Duration = Duration::from_secs(10);
const MIN_DUTY: f32 = 0.05;
/// Below this the hold is worth the signals; above it the group runs free.
const THROTTLE_BELOW: f32 = 0.95;
const FOREIGN_PAUSE_BACKOFF: Duration = Duration::from_secs(600);
const NOTIFY_EVERY: Duration = Duration::from_secs(600);
/// A recovery list older than this at startup is not trusted: the watcher
/// already handled a crash, and anything still stopped is someone else's.
const RECOVERY_MAX_AGE: Duration = Duration::from_secs(120);
const CONFIG_FILE: &str = "limits.json";
const RECOVERY_FILE: &str = "throttled.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LimitRule {
    /// Percent of the whole Mac (all cores).
    pub cpu_pct: Option<f32>,
    /// Percent of physical memory.
    pub mem_pct: Option<f32>,
    /// Percent of GPU time.
    pub gpu_pct: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LimitsConfig {
    pub enabled: bool,
    pub default: LimitRule,
    /// Per-group overrides; a field left empty falls back to `default`.
    pub groups: BTreeMap<String, LimitRule>,
    /// Group keys that are never limited.
    pub exceptions: Vec<String>,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            default: LimitRule {
                cpu_pct: Some(90.0),
                mem_pct: Some(90.0),
                gpu_pct: Some(90.0),
            },
            groups: BTreeMap::new(),
            // The Claude app and this monitor are where a bad limit gets undone;
            // terminal apps host interactive sessions.
            exceptions: [
                "app:Claude",
                "app:Task Manager",
                "app:NeoHtop",
                "app:Terminal",
                "app:iTerm",
                "app:iTerm2",
                "app:Ghostty",
                "app:Warp",
            ]
            .map(String::from)
            .to_vec(),
        }
    }
}

impl LimitsConfig {
    fn rule_for(&self, key: &str) -> LimitRule {
        let own = self.groups.get(key).cloned().unwrap_or_default();
        LimitRule {
            cpu_pct: own.cpu_pct.or(self.default.cpu_pct),
            mem_pct: own.mem_pct.or(self.default.mem_pct),
            gpu_pct: own.gpu_pct.or(self.default.gpu_pct),
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        let rules = std::iter::once(&self.default).chain(self.groups.values());
        for rule in rules {
            for value in [rule.cpu_pct, rule.mem_pct, rule.gpu_pct]
                .into_iter()
                .flatten()
            {
                if !value.is_finite() || !(1.0..=100.0).contains(&value) {
                    return Err(crate::tr!("Лимит должен быть от 1 до 100%"));
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct GroupLimitStatus {
    pub excepted: bool,
    /// macOS itself: never limited, whatever the settings say.
    pub protected: bool,
    pub cpu_limit_cores: Option<f32>,
    pub mem_limit_bytes: Option<u64>,
    pub gpu_limit_pct: Option<f32>,
    /// Share of each period the group may run (1.0 = not held back).
    pub duty: f32,
    pub throttled: bool,
    /// CPU the limiter cannot hold back (terminal jobs, system binaries, ...)
    /// already exceeds the limit, or the group is pausing its own processes.
    pub unreachable: bool,
    /// The group stops its own processes; left alone for a while.
    pub self_pausing: bool,
    pub mem_over: bool,
    pub gpu_over: bool,
    pub gpu_pct: Option<f32>,
}

#[derive(Default)]
struct GroupState {
    duty: f32,
    foreign_pause_at: Option<Instant>,
    notified: HashMap<&'static str, Instant>,
}

#[derive(Default, Clone)]
struct Plan {
    at: Option<Instant>,
    stale_after: Duration,
    /// (duty, members as (pid, start time)).
    groups: Vec<(f32, Vec<(u32, u64)>)>,
}

pub struct Limiter {
    pub config: LimitsConfig,
    dir: Option<PathBuf>,
    state: HashMap<String, GroupState>,
    plan: Arc<Mutex<Plan>>,
    last_recovery: Vec<(u32, u64)>,
}

impl std::fmt::Debug for Limiter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Limiter")
            .field("config", &self.config)
            .finish()
    }
}

impl Default for Limiter {
    fn default() -> Self {
        Self {
            config: LimitsConfig::default(),
            dir: None,
            state: HashMap::new(),
            plan: Arc::new(Mutex::new(Plan::default())),
            last_recovery: vec![],
        }
    }
}

impl Limiter {
    /// Loads settings, repairs a crash of the previous run, starts the watcher
    /// and the throttling thread. Called once from app setup.
    pub fn start(&mut self, dir: PathBuf) {
        let recovery = dir.join(RECOVERY_FILE);
        if file_age(&recovery).is_some_and(|age| age <= RECOVERY_MAX_AGE) {
            recover(&recovery);
        }
        let _ = std::fs::remove_file(&recovery);
        let _ = RECOVERY_PATH.set(recovery.clone());
        spawn_guardian(&recovery);
        // A hand-edited file with a 0% limit would hold every group at 5%.
        self.config = std::fs::read_to_string(dir.join(CONFIG_FILE))
            .ok()
            .and_then(|text| serde_json::from_str::<LimitsConfig>(&text).ok())
            .filter(|c| c.validate().is_ok())
            .unwrap_or_default();
        self.dir = Some(dir);
        install_safety_hooks();
        let plan = self.plan.clone();
        std::thread::Builder::new()
            .name("neohtop-limiter".into())
            .spawn(move || throttle_loop(plan))
            .ok();
    }

    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    pub fn set_config(&mut self, config: LimitsConfig) -> Result<(), String> {
        config.validate()?;
        if let Some(dir) = &self.dir {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let text = serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?;
            write_atomic(&dir.join(CONFIG_FILE), &text)?;
        }
        self.config = config;
        // Exceptions and new limits take effect now, not at the next reading:
        // release everything and let the next sample plan from scratch.
        for state in self.state.values_mut() {
            state.duty = 1.0;
        }
        self.publish(vec![], MIN_STALE);
        Ok(())
    }

    pub fn wants_gpu(&self) -> bool {
        self.config.enabled
            && (self.config.default.gpu_pct.is_some()
                || self.config.groups.values().any(|r| r.gpu_pct.is_some()))
    }

    /// One control step per sample. Group CPU is what each group actually got
    /// during the last interval, i.e. already reduced by throttling.
    pub fn update(
        &mut self,
        groups: &[ProcessGroup],
        total_cores: f32,
        memory_total: u64,
        gpu_by_pid: &HashMap<u32, f32>,
        protected_pids: &HashSet<u32>,
        interval: Duration,
    ) -> BTreeMap<String, GroupLimitStatus> {
        let mut statuses = BTreeMap::new();
        let mut plan = vec![];
        let mut seen = HashSet::new();
        for group in groups {
            let excepted = self.config.exceptions.iter().any(|k| k == &group.key);
            let protected = group.kind == "system";
            let rule = self.config.rule_for(&group.key);
            let gpu_pct = (!gpu_by_pid.is_empty()).then(|| {
                group
                    .members
                    .iter()
                    .filter_map(|m| gpu_by_pid.get(&m.pid))
                    .sum::<f32>()
                    .min(100.0)
            });
            let mut status = GroupLimitStatus {
                excepted,
                protected,
                cpu_limit_cores: rule.cpu_pct.map(|p| p / 100.0 * total_cores),
                mem_limit_bytes: rule
                    .mem_pct
                    .map(|p| (p as f64 / 100.0 * memory_total as f64) as u64),
                gpu_limit_pct: rule.gpu_pct,
                duty: 1.0,
                gpu_pct,
                ..Default::default()
            };
            if !self.config.enabled || excepted || protected {
                statuses.insert(group.key.clone(), status);
                continue;
            }
            seen.insert(group.key.clone());
            let state = self.state.entry(group.key.clone()).or_insert(GroupState {
                duty: 1.0,
                ..Default::default()
            });

            // Split members into those we may hold back and the rest.
            let mut managed = vec![];
            let mut managed_cpu = 0.0;
            let mut unmanaged_cpu = 0.0;
            for m in &group.members {
                match stoppable(m, protected_pids) {
                    Eligibility::Yes => {
                        managed.push((m.pid, m.start));
                        managed_cpu += m.cpu;
                    }
                    Eligibility::ForeignStopped => {
                        state.foreign_pause_at = Some(Instant::now());
                        unmanaged_cpu += m.cpu;
                    }
                    Eligibility::No => unmanaged_cpu += m.cpu,
                }
            }
            status.self_pausing = state
                .foreign_pause_at
                .is_some_and(|t| t.elapsed() < FOREIGN_PAUSE_BACKOFF);

            match status.cpu_limit_cores {
                Some(limit) if !status.self_pausing => {
                    let room = limit - unmanaged_cpu;
                    if room <= 0.0 {
                        // Holding back the rest could not reach the limit and
                        // would only freeze the session's own processes.
                        state.duty = 1.0;
                        status.unreachable = group.cpu_cores > limit;
                    } else {
                        state.duty = next_duty(state.duty, managed_cpu, room);
                        status.unreachable =
                            state.duty <= MIN_DUTY + f32::EPSILON && managed_cpu > room * 1.05;
                    }
                }
                Some(limit) => {
                    state.duty = 1.0;
                    status.unreachable = group.cpu_cores > limit;
                }
                None => state.duty = 1.0,
            }
            status.duty = state.duty;
            status.throttled = state.duty < THROTTLE_BELOW && !managed.is_empty();
            if status.throttled {
                plan.push((state.duty, managed));
            }

            status.mem_over = status.mem_limit_bytes.is_some_and(|l| group.memory > l);
            status.gpu_over = matches!((gpu_pct, rule.gpu_pct), (Some(g), Some(l)) if g > l);
            if status.mem_over {
                notify_once(
                    state,
                    "mem",
                    &group.label,
                    &crate::tr!("превысила лимит памяти"),
                );
            }
            if status.gpu_over {
                notify_once(
                    state,
                    "gpu",
                    &group.label,
                    &crate::tr!("превысила лимит видеокарты"),
                );
            }
            statuses.insert(group.key.clone(), status);
        }
        self.state.retain(|key, _| seen.contains(key));
        // Several missed readings in a row mean we are flying blind.
        self.publish(plan, MIN_STALE.max(interval * 3));
        statuses
    }

    fn publish(&mut self, groups: Vec<(f32, Vec<(u32, u64)>)>, stale_after: Duration) {
        let recovery: Vec<(u32, u64)> =
            groups.iter().flat_map(|(_, m)| m.iter().copied()).collect();
        if recovery != self.last_recovery {
            if let Some(path) = RECOVERY_PATH.get() {
                let _ = write_atomic(path, &serde_json::to_string(&recovery).unwrap_or_default());
            }
            self.last_recovery = recovery;
        }
        let mut plan = self.plan.lock().unwrap_or_else(|e| e.into_inner());
        plan.at = Some(Instant::now());
        plan.stale_after = stale_after;
        plan.groups = groups;
    }
}

/// Multiplicative control towards the limit; opens up quickly once a group
/// calms down, so an idle session is not held back by an old spike.
fn next_duty(duty: f32, measured: f32, limit: f32) -> f32 {
    if limit <= 0.0 {
        return 1.0;
    }
    let next = if measured > limit * 1.02 {
        duty * limit / measured
    } else if measured < limit * 0.9 {
        duty * (limit / measured.max(0.01)).min(1.5)
    } else {
        duty
    };
    next.clamp(MIN_DUTY, 1.0)
}

enum Eligibility {
    Yes,
    No,
    /// Stopped, and not by us.
    ForeignStopped,
}

fn stoppable(m: &GroupMember, protected_pids: &HashSet<u32>) -> Eligibility {
    if !m.stoppable || m.pid <= 1 || protected_pids.contains(&m.pid) {
        return Eligibility::No;
    }
    match process_state(m.pid) {
        Some(s) if s.start != m.start || !s.own || s.has_tty => Eligibility::No,
        Some(s) if s.stopped && !is_ours(m.pid) => Eligibility::ForeignStopped,
        Some(_) => Eligibility::Yes,
        None => Eligibility::No,
    }
}

fn notify_once(state: &mut GroupState, what: &'static str, label: &str, text: &str) {
    if state
        .notified
        .get(what)
        .is_some_and(|t| t.elapsed() < NOTIFY_EVERY)
    {
        return;
    }
    state.notified.insert(what, Instant::now());
    // osascript keeps this dependency-free; the strings are passed as argv,
    // not spliced into the script, so labels cannot inject AppleScript.
    let child = std::process::Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "on run argv\ndisplay notification (item 2 of argv) with title (item 1 of argv)\nend run",
            "Task Manager",
            &format!("{label}: {text}"),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Ok(mut child) = child {
        std::thread::spawn(move || {
            let _ = child.wait(); // reap, no zombies
        });
    }
}

// ---- enforcement -----------------------------------------------------------

/// Processes we have stopped and must resume. Fixed slots of atomics so the
/// signal handler can resume them without taking a lock.
const SLOTS: usize = 4096;
static STOPPED: [AtomicU32; SLOTS] = [const { AtomicU32::new(0) }; SLOTS];
/// Set before any final release; afterwards nothing new may be stopped.
static SHUTDOWN: AtomicBool = AtomicBool::new(false);
static RECOVERY_PATH: OnceLock<PathBuf> = OnceLock::new();

fn remember(pid: u32) -> bool {
    STOPPED.iter().any(|slot| {
        slot.compare_exchange(0, pid, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    })
}

fn is_ours(pid: u32) -> bool {
    STOPPED
        .iter()
        .any(|slot| slot.load(Ordering::Acquire) == pid)
}

/// Resumes everything we stopped. Async-signal-safe: atomics and kill(2) only.
pub fn release_all() {
    for slot in STOPPED.iter() {
        let pid = slot.swap(0, Ordering::AcqRel);
        if pid > 1 {
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGCONT);
            }
        }
    }
}

/// Final release: no further stops, resume everything, drop the recovery list
/// so the watcher has nothing left to act on.
pub fn shutdown() {
    SHUTDOWN.store(true, Ordering::SeqCst);
    release_all();
    if let Some(path) = RECOVERY_PATH.get() {
        let _ = std::fs::remove_file(path);
    }
}

fn throttle_loop(plan: Arc<Mutex<Plan>>) {
    #[cfg(target_os = "macos")]
    unsafe {
        // Resuming on time matters more than anything else this thread does;
        // keep it off App Nap's timer coalescing and slow cores.
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
    }
    while !SHUTDOWN.load(Ordering::SeqCst) {
        let current = {
            let plan = plan.lock().unwrap_or_else(|e| e.into_inner());
            if plan.at.is_some_and(|t| t.elapsed() < plan.stale_after) {
                plan.groups.clone()
            } else {
                vec![]
            }
        };
        if current.is_empty() {
            release_all();
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }
        let mut order = current;
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let cycle = Instant::now();
        for (duty, members) in &order {
            sleep_until(cycle + PERIOD.mul_f32(*duty));
            for &(pid, start) in members {
                stop(pid, start);
            }
        }
        sleep_until(cycle + PERIOD);
        release_all();
    }
    release_all();
}

fn sleep_until(deadline: Instant) {
    let now = Instant::now();
    if deadline > now {
        std::thread::sleep(deadline - now);
    }
}

fn stop(pid: u32, start: u64) {
    if SHUTDOWN.load(Ordering::SeqCst) {
        return;
    }
    // Same process we measured (not a reused pid), ours, no terminal, running:
    // a process already stopped by someone else stays theirs to resume.
    if !matches!(process_state(pid), Some(s) if s.start == start && s.own && !s.stopped && !s.has_tty)
    {
        return;
    }
    if !remember(pid) {
        return; // no slot to track it, so do not stop it
    }
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGSTOP);
    }
    // Shutdown may have released everything between our check and the kill.
    if SHUTDOWN.load(Ordering::SeqCst) {
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGCONT);
        }
    }
}

pub(crate) struct ProcState {
    pub start: u64,
    pub own: bool,
    pub stopped: bool,
    pub has_tty: bool,
}

#[cfg(target_os = "macos")]
pub(crate) fn process_state(pid: u32) -> Option<ProcState> {
    const SSTOP: u32 = 4;
    const PROC_FLAG_CONTROLT: u32 = 0x2;
    const NODEV: u32 = u32::MAX;
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let read = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDTBSDINFO,
            0,
            &mut info as *mut _ as *mut libc::c_void,
            size,
        )
    };
    (read == size).then(|| ProcState {
        start: info.pbi_start_tvsec,
        own: info.pbi_uid == unsafe { libc::getuid() },
        stopped: info.pbi_status == SSTOP,
        has_tty: info.pbi_flags & PROC_FLAG_CONTROLT != 0 || info.e_tdev != NODEV,
    })
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn process_state(_pid: u32) -> Option<ProcState> {
    None // enforcement is macOS-only; elsewhere nothing is ever stopped
}

/// Resume listed processes that are still the same process and still stopped.
fn recover(file: &Path) {
    let Ok(text) = std::fs::read_to_string(file) else {
        return;
    };
    let pids: Vec<(u32, u64)> = serde_json::from_str(&text).unwrap_or_default();
    for (pid, start) in pids {
        if pid > 1
            && matches!(process_state(pid), Some(s) if s.start == start && s.own && s.stopped)
        {
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGCONT);
            }
        }
    }
}

fn file_age(path: &Path) -> Option<Duration> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    SystemTime::now().duration_since(modified).ok()
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

pub const GUARDIAN_ARG: &str = "--limiter-guardian";

/// SIGKILL and hard crashes skip every hook in this process. A small watcher
/// (this same binary, started with `--limiter-guardian`) outlives us and
/// resumes what the recovery file lists the moment we are gone.
fn spawn_guardian(file: &Path) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let child = std::process::Command::new(exe)
        .arg(GUARDIAN_ARG)
        .arg(std::process::id().to_string())
        .arg(file)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Ok(mut child) = child {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// Entry point of the watcher process; never returns.
pub fn run_guardian(args: &[String]) -> ! {
    let parent: libc::pid_t = args.first().and_then(|a| a.parse().ok()).unwrap_or(0);
    if parent > 1 {
        // kill(pid, 0) probes existence without sending anything.
        while unsafe { libc::kill(parent, 0) } == 0 {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    // After a clean exit the file is gone. After a crash it lists the last
    // plan; only processes still stopped with the recorded start time resume.
    if let Some(file) = args.get(1).map(PathBuf::from) {
        recover(&file);
        let _ = std::fs::remove_file(&file);
    }
    std::process::exit(0);
}

extern "C" fn on_signal(signal: libc::c_int) {
    SHUTDOWN.store(true, Ordering::SeqCst);
    release_all();
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

fn install_safety_hooks() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        SHUTDOWN.store(true, Ordering::SeqCst);
        release_all();
        previous(info);
    }));
    let handler = on_signal as extern "C" fn(libc::c_int) as *const () as libc::sighandler_t;
    for signal in [
        libc::SIGTERM,
        libc::SIGINT,
        libc::SIGHUP,
        libc::SIGQUIT,
        libc::SIGABRT,
        libc::SIGSEGV,
        libc::SIGBUS,
        libc::SIGILL,
        libc::SIGFPE,
    ] {
        unsafe {
            libc::signal(signal, handler);
        }
    }
}

/// This app and every process above it: stopping any of them would freeze the
/// limiter itself or whatever launched it.
pub fn protected_pids(processes: &[crate::monitoring::ProcessInfo]) -> HashSet<u32> {
    let parents: HashMap<u32, u32> = processes.iter().map(|p| (p.pid, p.ppid)).collect();
    let mut out = HashSet::new();
    let mut pid = std::process::id();
    while pid > 1 && out.insert(pid) {
        pid = parents.get(&pid).copied().unwrap_or(0);
    }
    out
}

#[tauri::command]
pub async fn get_limits_config(
    state: tauri::State<'_, crate::state::AppState>,
) -> Result<LimitsConfig, String> {
    Ok(state
        .limiter
        .lock()
        .map_err(|e| e.to_string())?
        .config
        .clone())
}

#[tauri::command]
pub async fn set_limits_config(
    config: LimitsConfig,
    state: tauri::State<'_, crate::state::AppState>,
) -> Result<(), String> {
    state
        .limiter
        .lock()
        .map_err(|e| e.to_string())?
        .set_config(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duty_converges_to_the_limit() {
        // A group that would use 10 cores, limited to 4.
        let natural = 10.0;
        let mut duty = 1.0;
        for _ in 0..20 {
            duty = next_duty(duty, natural * duty, 4.0);
        }
        assert!((natural * duty - 4.0).abs() < 0.5, "got {}", natural * duty);
    }

    #[test]
    fn duty_opens_up_when_the_group_goes_idle() {
        let mut duty = 0.2;
        for _ in 0..10 {
            duty = next_duty(duty, 0.0, 4.0);
        }
        assert_eq!(duty, 1.0);
    }

    #[test]
    fn group_rule_falls_back_to_default_and_rejects_zero() {
        let mut config = LimitsConfig::default();
        config.groups.insert(
            "claude:x".into(),
            LimitRule {
                cpu_pct: Some(50.0),
                ..Default::default()
            },
        );
        let rule = config.rule_for("claude:x");
        assert_eq!(rule.cpu_pct, Some(50.0));
        assert_eq!(rule.mem_pct, Some(90.0));
        assert!(config.validate().is_ok());
        config.default.cpu_pct = Some(0.0);
        assert!(config.validate().is_err());
    }

    #[test]
    fn wrong_start_time_is_never_stopped() {
        let me = std::process::id();
        stop(me, 1);
        assert!(!is_ours(me));
    }

    #[test]
    fn unmanaged_load_above_the_limit_does_not_throttle() {
        let mut limiter = Limiter::default();
        limiter.config.enabled = true;
        limiter.config.exceptions.clear();
        limiter.config.default.cpu_pct = Some(10.0); // 1.8 of 18 cores
        let group = ProcessGroup {
            key: "script:x".into(),
            label: "x".into(),
            kind: "script",
            detail: String::new(),
            cpu_cores: 4.0,
            memory: 0,
            processes: 1,
            // Not stoppable (as a terminal job or system binary would be).
            members: vec![GroupMember {
                pid: std::process::id(),
                start: 0,
                cpu: 4.0,
                stoppable: false,
            }],
        };
        let status = limiter.update(
            &[group],
            18.0,
            1 << 30,
            &HashMap::new(),
            &HashSet::new(),
            Duration::from_secs(3),
        );
        let s = &status["script:x"];
        assert!(!s.throttled);
        assert!(s.unreachable);
        assert_eq!(s.duty, 1.0);
    }
}
