//! Per-process GPU time on Apple Silicon, without root.
//!
//! Each AGXDeviceUserClient in IORegistry carries `AppUsage` with cumulative
//! GPU time per command queue (`accumulatedGPUTime`, ns) and its creator pid.
//! The keys are undocumented (Activity Monitor reads the same ones), so a
//! missing key simply yields no reading. Only sampled while a GPU limit is on:
//! one `ioreg` call costs a few tens of milliseconds.

use std::collections::HashMap;
use std::time::Instant;

#[derive(Debug, Default)]
pub struct GpuClients {
    /// client id -> (pid, summed GPU ns)
    previous: HashMap<String, (u32, u64)>,
    at: Option<Instant>,
}

impl GpuClients {
    /// GPU busy percent per pid since the previous call. Empty on first call.
    pub fn sample(&mut self) -> HashMap<u32, f32> {
        let now = Instant::now();
        let Some(current) = read_clients() else {
            return HashMap::new();
        };
        let mut usage = HashMap::new();
        if let Some(at) = self.at {
            let wall = now.duration_since(at).as_nanos().max(1) as f64;
            for (id, (pid, total)) in &current {
                let before = self.previous.get(id).map(|(_, t)| *t).unwrap_or(*total);
                let busy = total.saturating_sub(before) as f64;
                *usage.entry(*pid).or_insert(0.0) += (busy / wall * 100.0) as f32;
            }
        }
        self.previous = current;
        self.at = Some(now);
        usage
    }
}

fn read_clients() -> Option<HashMap<String, (u32, u64)>> {
    use std::io::Read;
    let mut child = std::process::Command::new("/usr/sbin/ioreg")
        .args(["-r", "-l", "-d", "2", "-w", "0", "-c", "IOAccelerator"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    // A hung ioreg must not stall sampling: give up after two seconds.
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut raw = String::new();
        let _ = stdout.read_to_string(&mut raw);
        raw
    });
    let deadline = Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    Some(parse(&reader.join().ok()?))
}

fn parse(raw: &str) -> HashMap<String, (u32, u64)> {
    const MARK: &str = "+-o AGXDeviceUserClient";
    let mut clients = HashMap::new();
    for block in raw.split(MARK).skip(1) {
        let Some(id) = block
            .split("id ")
            .nth(1)
            .and_then(|s| s.split([',', '>']).next())
        else {
            continue;
        };
        let Some(pid) = block
            .split("\"IOUserClientCreator\" = \"pid ")
            .nth(1)
            .and_then(|s| s.split(',').next())
            .and_then(|s| s.trim().parse::<u32>().ok())
        else {
            continue;
        };
        let total = block
            .split("\"accumulatedGPUTime\"=")
            .skip(1)
            .filter_map(|s| {
                s.split(|c: char| !c.is_ascii_digit())
                    .next()
                    .and_then(|n| n.parse::<u64>().ok())
            })
            .sum();
        clients.insert(id.to_string(), (pid, total));
    }
    clients
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_clients_and_sums_queues() {
        let raw = r#"
+-o AGXDeviceUserClient  <class AGXDeviceUserClient, id 0x100001, !registered>
    {
      "IOUserClientCreator" = "pid 411, WindowServer"
      "AppUsage" = ({"accumulatedGPUTime"=100,"lastSubmittedTime"=5},{"accumulatedGPUTime"=50,"lastSubmittedTime"=6})
    }
+-o AGXDeviceUserClient  <class AGXDeviceUserClient, id 0x100002, !registered>
    {
      "IOUserClientCreator" = "pid 7, idle"
    }
"#;
        let clients = parse(raw);
        assert_eq!(clients["0x100001"], (411, 150));
        assert_eq!(clients["0x100002"], (7, 0));
    }
}
