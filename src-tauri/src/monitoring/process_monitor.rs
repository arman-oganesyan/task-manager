//! Process monitoring functionality
//!
//! This module handles monitoring and managing system processes, including
//! collecting process information and managing process lifecycle.

use super::{ProcessData, ProcessInfo, ProcessStaticInfo};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt::Debug;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use sysinfo::ProcessStatus;

fn os_string_vec_to_string_vec(v: &[OsString]) -> Vec<String> {
    v.iter()
        .map(|c| c.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
}

/// Keys of the "apple" strings dyld places after argv/envp. A process that
/// rewrites its title (Python's setproctitle) blanks argv, and the reader then
/// runs on into these: they are loader internals, not the command line.
const LOADER_KEYS: &[&str] = &[
    "ptr_munge",
    "main_stack",
    "executable_file",
    "dyld_file",
    "executable_cdhash",
    "executable_boothash",
    "th_port",
    "arm64e_abi",
    "stack_guard",
    "malloc_entropy",
    "executable_path",
];

fn clean_command(args: Vec<String>) -> Vec<String> {
    args.into_iter()
        .filter(|arg| {
            !arg.is_empty()
                && !arg
                    .split_once('=')
                    .is_some_and(|(key, _)| LOADER_KEYS.contains(&key))
        })
        .collect()
}

/// Monitors and manages system processes
#[derive(Debug)]
pub struct ProcessMonitor {
    /// Cache for static process information to avoid redundant allocations
    process_cache: HashMap<u32, ProcessStaticInfo>,
    /// Last CPU time the admin helper reported: pid -> (start, ns, when).
    helper_cpu: HashMap<u32, (u64, u64, Instant)>,
}

/// One process as the read-only admin helper sees it (`usage` request).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HelperUsage {
    pub uid: u32,
    pub status: u32,
    pub start: u64,
    pub cpu_ns: u64,
    pub resident: u64,
    pub virtual_size: u64,
    pub threads: u32,
    pub read: u64,
    pub written: u64,
}

pub(crate) fn parse_helper_usage(text: &str) -> HashMap<u32, HelperUsage> {
    text.lines()
        .filter_map(|line| {
            let v: Vec<u64> = line
                .split(' ')
                .map(|f| f.parse().ok())
                .collect::<Option<_>>()?;
            let [pid, uid, status, start, cpu_ns, resident, virtual_size, threads, read, written] =
                v[..]
            else {
                return None;
            };
            Some((
                pid as u32,
                HelperUsage {
                    uid: uid as u32,
                    status: status as u32,
                    start,
                    cpu_ns,
                    resident,
                    virtual_size,
                    threads: threads as u32,
                    read,
                    written,
                },
            ))
        })
        .collect()
}

impl ProcessMonitor {
    /// Creates a new process monitor instance
    pub fn new() -> Self {
        Self {
            process_cache: HashMap::new(),
            helper_cpu: HashMap::new(),
        }
    }

    /// Collects information about all running processes
    ///
    /// # Arguments
    ///
    /// * `sys` - System information provider
    ///
    /// # Returns
    ///
    /// A vector of process information, or an error string if collection failed
    pub fn collect_processes(&mut self, sys: &sysinfo::System) -> Result<Vec<ProcessInfo>, String> {
        let current_time = Self::get_current_time()?;
        let processes_data = self.collect_process_data(sys, current_time);
        let mut processes = self.build_process_info(processes_data);
        // macOS hides other users' CPU and memory (WindowServer, root
        // services); the admin helper, when installed, reads them.
        if processes.iter().any(|p| p.memory_usage == 0) {
            if let Some(out) = crate::helper::ask("usage") {
                let usage = parse_helper_usage(&String::from_utf8_lossy(&out));
                self.fill_from_helper(&mut processes, &usage, Instant::now());
            }
        }
        Ok(processes)
    }

    /// Fills the processes sysinfo could not read (no memory) from the
    /// helper's figures; CPU % comes from the change since the last sample.
    pub(crate) fn fill_from_helper(
        &mut self,
        processes: &mut [ProcessInfo],
        usage: &HashMap<u32, HelperUsage>,
        now: Instant,
    ) {
        let mut seen = HashMap::new();
        for process in processes.iter_mut().filter(|p| p.memory_usage == 0) {
            let Some(u) = usage.get(&process.pid) else {
                continue;
            };
            // A reused pid is another program.
            if process.start_time != 0 && u.start != process.start_time {
                continue;
            }
            process.memory_usage = u.resident;
            process.virtual_memory = u.virtual_size;
            process.threads = Some(u.threads);
            process.disk_usage = (u.read, u.written);
            process.status = match u.status {
                1 => "Idle",
                2 => "Running",
                3 => "Sleeping",
                _ => "Unknown",
            }
            .to_string();
            if process.user == "-" {
                process.user = u.uid.to_string();
            }
            process.cpu_usage = match self.helper_cpu.get(&process.pid) {
                Some(&(start, ns, at)) if start == u.start && u.cpu_ns >= ns => {
                    let wall = now.duration_since(at).as_nanos() as f64;
                    if wall > 0.0 {
                        ((u.cpu_ns - ns) as f64 / wall * 100.0) as f32
                    } else {
                        0.0
                    }
                }
                _ => 0.0,
            };
            seen.insert(process.pid, (u.start, u.cpu_ns, now));
        }
        self.helper_cpu = seen;
    }

    /// Attempts to kill a process
    ///
    /// # Arguments
    ///
    /// * `sys` - System information provider
    /// * `pid` - Process ID to kill
    ///
    /// # Returns
    ///
    /// Boolean indicating whether the process was successfully killed
    pub fn kill_process(sys: &sysinfo::System, pid: u32) -> bool {
        sys.process(sysinfo::Pid::from(pid as usize))
            .map(|process| process.kill())
            .unwrap_or(false)
    }

    /// Gets the current system time in seconds since UNIX epoch
    fn get_current_time() -> Result<u64, String> {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .map_err(|e| crate::tr!("Не удалось получить системное время: {e}", e = e))
    }

    /// Collects raw process data from the system
    fn collect_process_data(&self, sys: &sysinfo::System, current_time: u64) -> Vec<ProcessData> {
        sys.processes()
            .iter()
            .map(|(pid, process)| {
                let start_time = process.start_time();
                ProcessData {
                    pid: pid.as_u32(),
                    name: process.name().to_string_lossy().into_owned(),
                    cmd: clean_command(os_string_vec_to_string_vec(&process.cmd())),
                    user_id: process.user_id().map(|uid| uid.to_string()),
                    cpu_usage: process.cpu_usage(),
                    memory: process.memory(),
                    status: process.status(),
                    ppid: process.parent().map(|p| p.as_u32()),
                    environ: os_string_vec_to_string_vec(&process.environ()),
                    root: process
                        .root()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    virtual_memory: process.virtual_memory(),
                    start_time,
                    run_time: if start_time > 0 {
                        current_time.saturating_sub(start_time)
                    } else {
                        0
                    },
                    disk_usage: process.disk_usage(),
                    session_id: process.session_id().map(|id| id.as_u32()),
                }
            })
            .collect()
    }

    /// Builds process information from raw process data
    fn build_process_info(&mut self, processes: Vec<ProcessData>) -> Vec<ProcessInfo> {
        // Entries are keyed by pid; drop the ones whose process is gone or was
        // replaced, or a reused pid inherits another program's command line
        // (and with it the wrong group).
        let live: HashMap<u32, u64> = processes.iter().map(|p| (p.pid, p.start_time)).collect();
        self.process_cache
            .retain(|pid, info| live.get(pid) == Some(&info.start_time));
        processes
            .into_iter()
            .map(|data| {
                let cached_info =
                    self.process_cache
                        .entry(data.pid)
                        .or_insert_with(|| ProcessStaticInfo {
                            name: data.name.clone(),
                            command: data.cmd.join(" "),
                            user: data.user_id.unwrap_or_else(|| "-".to_string()),
                            start_time: data.start_time,
                        });

                ProcessInfo {
                    gpu_usage: None,
                    ports: vec![],
                    pid: data.pid,
                    ppid: data.ppid.unwrap_or(0),
                    name: cached_info.name.clone(),
                    cpu_usage: data.cpu_usage,
                    memory_usage: data.memory,
                    status: Self::format_status(data.status),
                    user: cached_info.user.clone(),
                    command: cached_info.command.clone(),
                    threads: None,
                    environ: data.environ,
                    root: data.root,
                    virtual_memory: data.virtual_memory,
                    start_time: data.start_time,
                    run_time: data.run_time,
                    disk_usage: (data.disk_usage.read_bytes, data.disk_usage.written_bytes),
                    session_id: data.session_id,
                }
            })
            .collect()
    }

    /// Formats process status into a human-readable string
    pub fn format_status(status: ProcessStatus) -> String {
        match status {
            ProcessStatus::Run => "Running",
            ProcessStatus::Sleep => "Sleeping",
            ProcessStatus::Idle => "Idle",
            _ => "Unknown",
        }
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sysinfo::System;

    #[test]
    fn loader_strings_are_not_part_of_the_command() {
        let raw = [
            "omlx-server",
            "",
            "ptr_munge=",
            "main_stack=",
            "executable_file=0x1a0,0x2",
            "--port=8000",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(clean_command(raw), vec!["omlx-server", "--port=8000"]);
    }

    #[test]
    fn helper_figures_fill_hidden_processes() {
        let usage = parse_helper_usage(
            "407 88 2 1000 1000000000 300 900 20 5 6\n408 0 3 2000 5 1 2 3 4 5\nbad line\n",
        );
        assert_eq!(usage.len(), 2);
        assert_eq!(usage[&407].uid, 88);
        let blank = |pid, start| ProcessInfo {
            gpu_usage: None,
            pid,
            ppid: 1,
            name: "WindowServer".into(),
            cpu_usage: 0.0,
            memory_usage: 0,
            status: "Unknown".into(),
            user: "-".into(),
            command: String::new(),
            threads: None,
            environ: vec![],
            root: String::new(),
            virtual_memory: 0,
            start_time: start,
            run_time: 0,
            disk_usage: (0, 0),
            session_id: None,
            ports: vec![],
        };
        let mut monitor = ProcessMonitor::new();
        let t0 = Instant::now();
        // 408 started at another time: a reused pid, left alone.
        let mut list = vec![blank(407, 1000), blank(408, 1999)];
        monitor.fill_from_helper(&mut list, &usage, t0);
        assert_eq!(list[0].memory_usage, 300);
        assert_eq!(list[0].status, "Running");
        assert_eq!(list[0].user, "88");
        assert_eq!(list[0].cpu_usage, 0.0);
        assert_eq!(list[1].memory_usage, 0);
        // Half a CPU second over one second: 50 %.
        let mut later = usage.clone();
        later.get_mut(&407).unwrap().cpu_ns += 500_000_000;
        let mut list = vec![blank(407, 1000)];
        monitor.fill_from_helper(&mut list, &later, t0 + std::time::Duration::from_secs(1));
        assert!(
            (list[0].cpu_usage - 50.0).abs() < 0.01,
            "{}",
            list[0].cpu_usage
        );
    }

    /// Tests creation of a new process monitor
    #[test]
    fn test_process_monitor_creation() {
        let monitor = ProcessMonitor::new();
        assert!(monitor.process_cache.is_empty());
    }

    /// Tests process collection functionality
    #[test]
    fn test_process_collection() {
        let mut monitor = ProcessMonitor::new();
        let mut sys = System::new();
        sys.refresh_all();

        let result = monitor.collect_processes(&sys);
        assert!(result.is_ok());
    }
}
