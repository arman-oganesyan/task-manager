//! Task Manager's read-only helper. Installed as a LaunchDaemon it runs as
//! root, so it can list the open files of other users' processes, which
//! macOS hides from a normal user (WindowServer, system services).
//!
//! It is deliberately tiny and can only read:
//! - one request per connection, a single short line;
//! - only the user who installed it (and root) may ask (getpeereid);
//! - fixed commands, lsof run without a shell:
//!   `fds <pid>`  -> lsof -nP -w -p <pid> -F fatsnT
//!   `loopback`   -> lsof of established loopback TCP connections
//!   `usage`      -> CPU time, memory, threads and disk counters of every
//!                   process (proc_pidinfo), which macOS hides for other users
//!   `version`    -> the protocol version
//! - each command has a time limit and an output cap.
//! Nothing it does pauses, ends or changes any process or file.

use std::io::{Read, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const VERSION: &str = "2";
const DEFAULT_SOCKET: &str = "/var/run/com.neohtop.dev.helper.sock";
const MAX_CLIENTS: usize = 8;
const TOOL_LIMIT: Duration = Duration::from_secs(5);
const OUTPUT_CAP: usize = 32 * 1024 * 1024;
const REQUEST_LIMIT: Duration = Duration::from_secs(2);
const REPLY_LIMIT: Duration = Duration::from_secs(20);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let Some(uid) = value("--uid").and_then(|v| v.parse::<u32>().ok()) else {
        eprintln!("usage: tm-helper --uid <allowed uid> [--socket <path>]");
        std::process::exit(2);
    };
    let socket = value("--socket").unwrap_or_else(|| DEFAULT_SOCKET.to_string());

    // A stale socket from a previous run would make bind fail.
    if let Ok(meta) = std::fs::symlink_metadata(&socket) {
        use std::os::unix::fs::FileTypeExt;
        if meta.file_type().is_socket() {
            let _ = std::fs::remove_file(&socket);
        } else {
            eprintln!("{socket} exists and is not a socket");
            std::process::exit(1);
        }
    }
    // Anyone may connect; who is answered is decided by the peer's uid. The
    // mode comes from bind itself, so no later chmod can follow a link.
    let old_mask = unsafe { libc::umask(0) };
    let bound = UnixListener::bind(&socket);
    unsafe { libc::umask(old_mask) };
    let listener = match bound {
        Ok(l) => l,
        Err(e) => {
            eprintln!("bind {socket}: {e}");
            std::process::exit(1);
        }
    };

    let busy = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        // Strangers are turned away before they can take a slot.
        if !allowed(&stream, uid) {
            let _ = stream.set_write_timeout(Some(Duration::from_millis(100)));
            let _ = stream.write_all(b"ERR denied\n");
            continue;
        }
        if busy.fetch_add(1, Ordering::SeqCst) >= MAX_CLIENTS {
            busy.fetch_sub(1, Ordering::SeqCst);
            let _ = stream.set_write_timeout(Some(Duration::from_millis(100)));
            let _ = stream.write_all(b"ERR busy\n");
            continue;
        }
        let slot = Slot(busy.clone());
        std::thread::spawn(move || {
            let _slot = slot;
            serve(stream, uid);
        });
    }
}

/// Frees its client slot even if serving panics.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn allowed(stream: &UnixStream, uid: u32) -> bool {
    matches!(peer_uid(stream), Some(peer) if peer == uid || peer == 0)
}

fn peer_uid(stream: &UnixStream) -> Option<u32> {
    let mut uid: libc::uid_t = 0;
    let mut gid: libc::gid_t = 0;
    let ok = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } == 0;
    ok.then_some(uid)
}

fn serve(mut stream: UnixStream, uid: u32) {
    if !allowed(&stream, uid) {
        let _ = stream.write_all(b"ERR denied\n");
        return;
    }
    let Some(request) = read_line(&mut stream, Instant::now() + REQUEST_LIMIT) else {
        let _ = stream.write_all(b"ERR bad request\n");
        return;
    };
    let reply = match parse(&request) {
        Some(Request::Version) => Ok(VERSION.as_bytes().to_vec()),
        Some(Request::Usage) => Ok(usage()),
        Some(Request::Fds(pid)) => run(
            "/usr/sbin/lsof",
            &["-nP", "-w", "-p", &pid.to_string(), "-F", "fatsnT"],
        ),
        Some(Request::Loopback) => run(
            "/usr/sbin/lsof",
            &[
                "-nP",
                "-w",
                "-iTCP@127.0.0.1",
                "-iTCP@[::1]",
                "-sTCP:ESTABLISHED",
                "-F",
                "pn",
            ],
        ),
        None => Err("unknown request"),
    };
    match reply {
        Ok(out) => {
            let _ = send(&mut stream, b"OK\n", Instant::now() + REPLY_LIMIT)
                .and_then(|deadline| send(&mut stream, &out, deadline));
        }
        Err(e) => {
            let _ = stream.write_all(format!("ERR {e}\n").as_bytes());
        }
    }
}

#[derive(Debug, PartialEq)]
enum Request {
    Version,
    Fds(u32),
    Loopback,
    Usage,
}

fn parse(line: &str) -> Option<Request> {
    let mut parts = line.split(' ');
    let request = match (parts.next()?, parts.next()) {
        ("version", None) => Request::Version,
        ("loopback", None) => Request::Loopback,
        ("usage", None) => Request::Usage,
        ("fds", Some(pid)) => {
            // Digits only: no signs, spaces or options reach lsof.
            if pid.is_empty() || pid.len() > 10 || !pid.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Request::Fds(pid.parse().ok().filter(|p| *p > 0)?)
        }
        _ => return None,
    };
    parts.next().is_none().then_some(request)
}

/// Writes everything before the deadline, or gives up: a client that reads
/// slowly cannot hold its slot for long.
fn send(stream: &mut UnixStream, mut data: &[u8], deadline: Instant) -> Option<Instant> {
    while !data.is_empty() {
        let left = deadline.checked_duration_since(Instant::now())?;
        stream
            .set_write_timeout(Some(left.max(Duration::from_millis(1))))
            .ok()?;
        let n = stream.write(&data[..data.len().min(64 * 1024)]).ok()?;
        if n == 0 {
            return None;
        }
        data = &data[n..];
    }
    Some(deadline)
}

/// One line of at most 64 bytes, without the newline, before the deadline.
fn read_line(stream: &mut UnixStream, deadline: Instant) -> Option<String> {
    let mut buf = Vec::with_capacity(64);
    let mut byte = [0u8; 1];
    while buf.len() <= 64 {
        let left = deadline.checked_duration_since(Instant::now())?;
        stream
            .set_read_timeout(Some(left.max(Duration::from_millis(1))))
            .ok()?;
        match stream.read(&mut byte) {
            Ok(1) if byte[0] == b'\n' => return String::from_utf8(buf).ok(),
            Ok(1) => buf.push(byte[0]),
            _ => return None,
        }
    }
    None
}

/// One line per process:
/// `pid uid status start_sec cpu_ns resident virtual threads read written`.
/// Read-only kernel queries; processes that vanish meanwhile are skipped.
// libc's mach_timebase_info still works; mach2 is not worth a dependency.
#[allow(deprecated)]
fn usage() -> Vec<u8> {
    use std::fmt::Write as _;
    let mut timebase = libc::mach_timebase_info { numer: 0, denom: 0 };
    unsafe { libc::mach_timebase_info(&mut timebase) };
    let (numer, denom) = if timebase.denom == 0 {
        (1, 1)
    } else {
        (timebase.numer as u64, timebase.denom as u64)
    };
    let mut pids = vec![0 as libc::pid_t; 8192];
    let bytes = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    pids.truncate(count.max(0) as usize);
    let mut out = String::with_capacity(pids.len() * 64);
    for pid in pids.into_iter().filter(|p| *p > 0) {
        let mut info: libc::proc_taskallinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_taskallinfo>() as libc::c_int;
        let got = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTASKALLINFO,
                0,
                (&mut info as *mut libc::proc_taskallinfo).cast(),
                size,
            )
        };
        if got != size {
            continue;
        }
        let mut io: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
        let (read, written) = if unsafe {
            libc::proc_pid_rusage(
                pid,
                libc::RUSAGE_INFO_V2,
                (&mut io as *mut libc::rusage_info_v2).cast(),
            )
        } == 0
        {
            (io.ri_diskio_bytesread, io.ri_diskio_byteswritten)
        } else {
            (0, 0)
        };
        let task = &info.ptinfo;
        let ticks = task.pti_total_user + task.pti_total_system;
        let cpu_ns = (ticks as u128 * numer as u128 / denom as u128) as u64;
        let _ = writeln!(
            out,
            "{} {} {} {} {} {} {} {} {} {}",
            pid,
            info.pbsd.pbi_uid,
            info.pbsd.pbi_status,
            info.pbsd.pbi_start_tvsec,
            cpu_ns,
            task.pti_resident_size,
            task.pti_virtual_size,
            task.pti_threadnum,
            read,
            written
        );
    }
    out.into_bytes()
}

fn run(program: &str, args: &[&str]) -> Result<Vec<u8>, &'static str> {
    let mut child = Command::new(program)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "cannot start lsof")?;
    let mut stdout = child.stdout.take().ok_or("no output")?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut stdout)
            .take(OUTPUT_CAP as u64 + 1)
            .read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + TOOL_LIMIT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("timeout");
            }
        }
    }
    let out = reader.join().map_err(|_| "read failed")?;
    if out.len() > OUTPUT_CAP {
        return Err("output too large");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_the_known_requests() {
        assert_eq!(parse("version"), Some(Request::Version));
        assert_eq!(parse("loopback"), Some(Request::Loopback));
        assert_eq!(parse("fds 407"), Some(Request::Fds(407)));
        assert_eq!(parse("usage"), Some(Request::Usage));
        for bad in [
            "fds",
            "fds 0",
            "fds -1",
            "fds +5",
            "fds 4 5",
            "fds 1;rm",
            "fds 99999999999",
            "fds  4",
            "kill 4",
            "version x",
            "usage 1",
            "",
            "FDS 4",
            "fds 4\0",
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn answers_its_owner_and_reads_files() {
        let dir = std::env::temp_dir().join(format!("tm-helper-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let socket = dir.join("s.sock");
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).unwrap();
        let me = unsafe { libc::getuid() };
        let ask = |line: &str, allowed: u32| {
            let mut client = UnixStream::connect(&socket).unwrap();
            client.write_all(line.as_bytes()).unwrap();
            let (server, _) = listener.accept().unwrap();
            // Replies outgrow the socket buffer, so read while it writes.
            let serving = std::thread::spawn(move || serve(server, allowed));
            let mut out = Vec::new();
            client.read_to_end(&mut out).unwrap();
            serving.join().unwrap();
            String::from_utf8_lossy(&out).into_owned()
        };
        assert_eq!(ask("version\n", me), "OK\n2");
        let usage = ask("usage\n", me);
        let mine = format!("\n{} {} ", std::process::id(), me);
        assert!(
            usage.starts_with("OK\n") && usage.contains(&mine),
            "{usage:.300}"
        );
        let fds = ask(&format!("fds {}\n", std::process::id()), me);
        assert!(fds.starts_with("OK\n") && fds.contains("\nfcwd"), "{fds}");
        assert_eq!(ask("version\n", me + 1), "ERR denied\n");
        assert_eq!(ask("kill 1\n", me), "ERR unknown request\n");
        let _ = std::fs::remove_dir_all(dir);
    }
}
