//! "What is loading this resource": the processes behind each resource card.
//!
//! CPU and memory come from the shared capture. GPU time (IORegistry) and
//! network bytes (`nettop`) are cumulative counters, so they are sampled only
//! while a details sheet asks for them and turned into rates between two calls.

use crate::monitoring::ProcessInfo;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// Rows sent to the sheet; the rest is noise at the bottom of the list.
const LIMIT: usize = 30;
/// A baseline older than this would average a burst over minutes: take a fresh one.
const STALE: Duration = Duration::from_secs(15);
/// Wait between the two samples of a fresh baseline.
const PRIME: Duration = Duration::from_millis(1000);

#[derive(Debug, Default)]
pub struct Consumers {
    gpu: crate::monitoring::GpuClients,
    gpu_at: Option<Instant>,
    net: Option<NetSample>,
    net_at: Option<Instant>,
}

#[derive(Serialize)]
pub struct Consumer {
    pub pid: u32,
    pub start_time: u64,
    pub name: String,
    pub command: String,
    pub user: String,
    /// The app, agent session or script the process belongs to.
    pub owner: String,
    /// "agent" | "script" | "app" | "system" | "" when the process is gone.
    pub owner_kind: &'static str,
    /// CPU: % of one core; memory: bytes; GPU: % busy; network: bytes/s received.
    pub value: f64,
    /// Network only: bytes/s sent.
    pub secondary: Option<f64>,
    /// Network only: a VPN or local proxy. Its traffic is other programs'
    /// traffic passing through, already counted in their rows.
    pub transit: bool,
}

#[derive(Serialize)]
pub struct ConsumersReply {
    pub captured_at: u64,
    pub items: Vec<Consumer>,
    /// Shown instead of an empty list when the counters cannot be read.
    pub note: Option<String>,
}

#[tauri::command]
pub async fn resource_consumers(
    kind: String,
    app: tauri::AppHandle,
) -> Result<ConsumersReply, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let state = app.state::<crate::state::AppState>();
        let frame = {
            let mut hub = state.hub.lock().map_err(|e| e.to_string())?;
            hub.read(&state)?.frame
        };
        let processes = &frame.processes;
        let mut note = None;
        let mut transit: HashSet<u32> = HashSet::new();
        // pid -> (value, secondary)
        let values: HashMap<u32, (f64, Option<f64>)> = match kind.as_str() {
            "cpu" => processes
                .iter()
                .map(|p| (p.pid, (p.cpu_usage as f64, None)))
                .collect(),
            "memory" => processes
                .iter()
                .map(|p| (p.pid, (p.memory_usage as f64, None)))
                .collect(),
            "gpu" => {
                let mut consumers = state.consumers.lock().map_err(|e| e.to_string())?;
                let usage = consumers.gpu_usage();
                if usage.is_none() {
                    note = Some(crate::tr!(
                        "Видеокарта не сообщает время по процессам на этом компьютере."
                    ));
                }
                usage
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(pid, v)| (pid, (v as f64, None)))
                    .collect()
            }
            "network" => {
                let mut consumers = state.consumers.lock().map_err(|e| e.to_string())?;
                // VPN and proxy programs carry other programs' traffic. Any
                // local server with internet access looks the same from
                // outside (an editor's language server, a model server), so
                // only programs known to relay are treated as relays.
                let relays: HashSet<u32> = processes
                    .iter()
                    .filter(|p| is_relay_program(&p.name, &p.command))
                    .map(|p| p.pid)
                    .collect();
                match consumers.network_rates(&relays) {
                    Some(rates) => {
                        transit = rates.transit;
                        rates
                            .rates
                            .into_iter()
                            .map(|(pid, (rx, tx))| (pid, (rx, Some(tx))))
                            .collect()
                    }
                    None => {
                        note = Some(crate::tr!(
                            "Не удалось прочитать трафик по процессам (nettop)."
                        ));
                        HashMap::new()
                    }
                }
            }
            other => return Err(crate::tr!("Неизвестный ресурс: {other}", other = other)),
        };

        let mut ranked: Vec<(u32, f64, Option<f64>)> = values
            .into_iter()
            .map(|(pid, (v, s))| (pid, v, s))
            .filter(|(_, v, s)| *v + s.unwrap_or(0.0) > 0.0)
            .collect();
        ranked.sort_by(|a, b| {
            (b.1 + b.2.unwrap_or(0.0))
                .total_cmp(&(a.1 + a.2.unwrap_or(0.0)))
                .then(a.0.cmp(&b.0))
        });
        ranked.truncate(LIMIT);

        let by_pid: HashMap<u32, &ProcessInfo> = processes.iter().map(|p| (p.pid, p)).collect();
        let pids: Vec<u32> = ranked.iter().map(|r| r.0).collect();
        let owners = {
            let sys = state.sys.lock().map_err(|e| e.to_string())?;
            crate::monitoring::owners_of(&sys, processes, &pids)
        };
        let items = ranked
            .into_iter()
            .map(|(pid, value, secondary)| {
                let process = by_pid.get(&pid);
                let (owner, owner_kind) = owners.get(&pid).cloned().unwrap_or_default();
                Consumer {
                    pid,
                    start_time: process.map(|p| p.start_time).unwrap_or(0),
                    name: process
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| format!("PID {pid}")),
                    command: process.map(|p| p.command.clone()).unwrap_or_default(),
                    user: process.map(|p| p.user.clone()).unwrap_or_default(),
                    owner,
                    owner_kind,
                    value,
                    secondary,
                    transit: transit.contains(&pid),
                }
            })
            .collect();
        Ok(ConsumersReply {
            captured_at: crate::sampling::now_ms(),
            items,
            note,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

impl Consumers {
    /// GPU busy % per pid, or None where IORegistry has no per-process time.
    fn gpu_usage(&mut self) -> Option<HashMap<u32, f32>> {
        if !cfg!(target_os = "macos") {
            return None;
        }
        if self.gpu_at.is_none_or(|at| at.elapsed() > STALE) {
            self.gpu.sample();
            std::thread::sleep(PRIME);
        }
        self.gpu_at = Some(Instant::now());
        Some(self.gpu.sample())
    }

    /// (received, sent) bytes per second per pid since the previous call,
    /// counting only traffic that really crosses the network.
    fn network_rates(&mut self, relays: &HashSet<u32>) -> Option<NetRates> {
        if self.net_at.is_none_or(|at| at.elapsed() > STALE) {
            self.net = Some(read_nettop()?);
            self.net_at = Some(Instant::now());
            std::thread::sleep(PRIME);
        }
        let current = read_nettop()?;
        let now = Instant::now();
        let seconds = self
            .net_at
            .map(|at| now.duration_since(at).as_secs_f64())
            .unwrap_or(0.0);
        let rates = self
            .net
            .as_ref()
            .map(|previous| network_deltas(previous, &current, seconds, relays))
            .unwrap_or_default();
        self.net = Some(current);
        self.net_at = Some(now);
        Some(rates)
    }
}

/// VPN app and system extensions (Happ, WireGuard, ProxyBridge…) and local
/// proxy cores.
fn is_relay_program(name: &str, command: &str) -> bool {
    let lower = command.to_lowercase();
    if let Some(end) = lower
        .find(".appex/")
        .or_else(|| lower.find(".systemextension/"))
    {
        let bundle = &lower[..end];
        let bundle = bundle.rsplit('/').next().unwrap_or(bundle);
        return ["tunnel", "vpn", "proxy", "wireguard", "packet"]
            .iter()
            .any(|word| bundle.contains(word));
    }
    let program = name.to_lowercase();
    let program = program.as_str();
    [
        "clash",
        "mihomo",
        "v2ray",
        "xray",
        "sing-box",
        "hysteria",
        "tuic",
        "ss-local",
        "sslocal",
        "shadowsocks",
        "trojan",
        "naive",
        "tor",
        "privoxy",
        "proxychains",
        "gost",
        "brook",
        "openvpn",
        "wireguard-go",
        "tun2socks",
        "hiddify",
        "nekoray",
        "nekobox",
        "surge",
        "shadowrocket",
    ]
    .iter()
    .any(|name| {
        program == *name
            || program.starts_with(&format!("{name}-"))
            || program.starts_with(&format!("{name}_"))
    })
}

/// One `nettop` reading: lifetime totals per process plus the sockets open now.
#[derive(Debug, Default)]
struct NetSample {
    totals: HashMap<u32, (u64, u64)>,
    connections: Vec<NetConnection>,
}

#[derive(Debug)]
struct NetConnection {
    pid: u32,
    key: String,
    local: (IpAddr, u16),
    /// None while the socket only listens.
    remote: Option<(IpAddr, u16)>,
    rx: u64,
    tx: u64,
}

#[derive(Debug, Default)]
struct NetRates {
    rates: HashMap<u32, (f64, f64)>,
    /// Local proxies: they listen on loopback for other programs and reach
    /// the internet on their behalf.
    transit: HashSet<u32>,
}

/// Rates from two readings. The process total is exact (closed sockets
/// included), so loopback traffic is subtracted from it rather than the
/// network traffic summed: a loopback byte is not network use, except on
/// the way to a local proxy, where it is the program's real traffic.
fn network_deltas(
    previous: &NetSample,
    current: &NetSample,
    seconds: f64,
    relays: &HashSet<u32>,
) -> NetRates {
    if seconds <= 0.0 {
        return NetRates::default();
    }
    // Loopback listeners: port -> pid.
    let mut listeners: HashMap<u16, u32> = HashMap::new();
    for c in &current.connections {
        if c.remote.is_none() && (c.local.0.is_loopback() || c.local.0.is_unspecified()) {
            listeners.insert(c.local.1, c.pid);
        }
    }
    let external: HashSet<u32> = current
        .connections
        .iter()
        .filter(|c| c.remote.is_some_and(|(ip, _)| !ip.is_loopback()))
        .map(|c| c.pid)
        .collect();
    // A relay that carries traffic: a tun VPN on its own sockets, a proxy
    // also on loopback for its clients.
    let transit: HashSet<u32> = relays
        .iter()
        .copied()
        .filter(|pid| external.contains(pid))
        .collect();

    let before: HashMap<(u32, &str), (u64, u64)> = previous
        .connections
        .iter()
        .map(|c| ((c.pid, c.key.as_str()), (c.rx, c.tx)))
        .collect();
    let mut local: HashMap<u32, (u64, u64)> = HashMap::new();
    for c in &current.connections {
        let Some((ip, port)) = c.remote else { continue };
        if !ip.is_loopback() {
            continue;
        }
        let to_proxy = listeners
            .get(&port)
            .is_some_and(|server| *server != c.pid && transit.contains(server));
        if to_proxy {
            continue;
        }
        // A socket opened since the last reading moved all of its bytes in between.
        let (rx0, tx0) = before
            .get(&(c.pid, c.key.as_str()))
            .copied()
            .unwrap_or((0, 0));
        let entry = local.entry(c.pid).or_default();
        entry.0 += c.rx.saturating_sub(rx0);
        entry.1 += c.tx.saturating_sub(tx0);
    }

    let rates = current
        .totals
        .iter()
        .filter_map(|(pid, (rx, tx))| {
            let (prx, ptx) = previous.totals.get(pid)?;
            // A recycled pid starts its counters again: no rate rather than a wrong one.
            let rx = rx.checked_sub(*prx)?;
            let tx = tx.checked_sub(*ptx)?;
            let (lrx, ltx) = local.get(pid).copied().unwrap_or((0, 0));
            Some((
                *pid,
                (
                    rx.saturating_sub(lrx) as f64 / seconds,
                    tx.saturating_sub(ltx) as f64 / seconds,
                ),
            ))
        })
        .collect();
    NetRates { rates, transit }
}

/// `-n` skips address lookups, which otherwise make one call take five
/// seconds instead of about a tenth of one.
fn read_nettop() -> Option<NetSample> {
    let output = std::process::Command::new("/usr/bin/nettop")
        .args(["-n", "-x", "-L", "1", "-J", "bytes_in,bytes_out"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| parse_nettop(&String::from_utf8_lossy(&output.stdout)))
}

/// Process lines (`Google Chrome H.812,1500,20,`) each followed by their
/// sockets (`tcp4 192.0.2.10:51615<->203.0.113.50:443,5730,822,`; IPv6
/// addresses end in `.port`; listeners have `*:*` as the remote end).
fn parse_nettop(raw: &str) -> NetSample {
    let mut sample = NetSample::default();
    let mut pid: Option<u32> = None;
    for line in raw.lines() {
        let mut fields = line.split(',');
        let Some(head) = fields.next() else { continue };
        let rx = fields.next().and_then(|v| v.trim().parse::<u64>().ok());
        let tx = fields.next().and_then(|v| v.trim().parse::<u64>().ok());
        if let Some((proto, pair)) = head
            .split_once(' ')
            .filter(|(p, _)| matches!(*p, "tcp4" | "tcp6" | "udp4" | "udp6"))
        {
            let (Some(owner), Some((local, remote))) = (pid, pair.split_once("<->")) else {
                continue;
            };
            let v6 = proto.ends_with('6');
            let Some(local) = endpoint(local, v6) else {
                continue;
            };
            sample.connections.push(NetConnection {
                pid: owner,
                key: head.to_string(),
                local,
                remote: endpoint(remote, v6),
                rx: rx.unwrap_or(0),
                tx: tx.unwrap_or(0),
            });
            continue;
        }
        // "Google Chrome H.1234": the name may itself contain dots.
        pid = head
            .rsplit_once('.')
            .and_then(|(_, pid)| pid.parse::<u32>().ok());
        if let (Some(pid), Some(rx), Some(tx)) = (pid, rx, tx) {
            let entry = sample.totals.entry(pid).or_default();
            entry.0 = entry.0.saturating_add(rx);
            entry.1 = entry.1.saturating_add(tx);
        }
    }
    sample
}

fn endpoint(raw: &str, v6: bool) -> Option<(IpAddr, u16)> {
    let (host, port) = if v6 {
        raw.rsplit_once('.')?
    } else {
        raw.rsplit_once(':')?
    };
    let host = host.split('%').next()?;
    let host = if host == "*" {
        if v6 {
            "::"
        } else {
            "0.0.0.0"
        }
    } else {
        host
    };
    Some((host.parse().ok()?, port.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEFORE: &str = ",bytes_in,bytes_out,\n\
        Tunnel.87,1000,1000,\n\
        tcp4 127.0.0.1:10809<->*:*,,,\n\
        tcp4 192.0.2.10:5000<->1.2.3.4:443,500,100,\n\
        tcp4 127.0.0.1:10809<->127.0.0.1:6000,100,500,\n\
        curl.5,500,100,\n\
        tcp4 127.0.0.1:6000<->127.0.0.1:10809,500,100,\n\
        oMLX.9,0,0,\n\
        tcp4 127.0.0.1:8000<->*:*,,,\n\
        client.7,0,0,\n\
        tcp4 127.0.0.1:7000<->127.0.0.1:8000,0,0,\n\
        broken line\n";

    // One second later: the proxy fetched 1000 bytes for curl and handed them
    // over loopback; a local client talked 300 bytes to the model server.
    const AFTER: &str = ",bytes_in,bytes_out,\n\
        Tunnel.87,2000,2000,\n\
        tcp4 127.0.0.1:10809<->*:*,,,\n\
        tcp4 192.0.2.10:5000<->1.2.3.4:443,1500,100,\n\
        tcp4 127.0.0.1:10809<->127.0.0.1:6000,100,1500,\n\
        curl.5,1500,100,\n\
        tcp4 127.0.0.1:6000<->127.0.0.1:10809,1500,100,\n\
        oMLX.9,300,0,\n\
        tcp4 127.0.0.1:8000<->*:*,,,\n\
        tcp4 127.0.0.1:8000<->127.0.0.1:7000,300,0,\n\
        client.7,0,300,\n\
        tcp4 127.0.0.1:7000<->127.0.0.1:8000,0,300,\n";

    #[test]
    fn parses_nettop_per_connection() {
        let s = parse_nettop(AFTER);
        assert_eq!(s.totals[&87], (2000, 2000));
        assert_eq!(s.totals.len(), 4);
        let listener = s
            .connections
            .iter()
            .find(|c| c.pid == 87 && c.remote.is_none())
            .unwrap();
        assert_eq!(listener.local.1, 10809);
        assert_eq!(s.connections.iter().filter(|c| c.pid == 9).count(), 2);
        assert_eq!(endpoint("fe80::1%en0.51105", true).unwrap().1, 51105);
    }

    #[test]
    fn proxy_and_local_traffic_are_not_counted_twice() {
        let relays = HashSet::from([87]);
        let rates = network_deltas(&parse_nettop(BEFORE), &parse_nettop(AFTER), 1.0, &relays);
        // curl's bytes through the proxy are curl's real traffic.
        assert_eq!(rates.rates[&5], (1000.0, 0.0));
        // The proxy keeps only what it exchanged with the internet.
        assert_eq!(rates.rates[&87], (1000.0, 0.0));
        assert!(rates.transit.contains(&87));
        // Talking to a local model server is not network use.
        assert_eq!(rates.rates[&9], (0.0, 0.0));
        assert_eq!(rates.rates[&7], (0.0, 0.0));
        assert!(!rates.transit.contains(&9));
        assert!(
            network_deltas(&parse_nettop(BEFORE), &parse_nettop(AFTER), 0.0, &relays)
                .rates
                .is_empty()
        );
        // A local server with internet access that is not a known relay
        // keeps its own row, and its clients' loopback bytes are not network.
        let rates = network_deltas(
            &parse_nettop(BEFORE),
            &parse_nettop(AFTER),
            1.0,
            &HashSet::new(),
        );
        assert!(rates.transit.is_empty());
        assert_eq!(rates.rates[&5], (0.0, 0.0));
    }

    #[test]
    fn relay_programs_are_recognised() {
        assert!(is_relay_program("Tunnel", "/Applications/Happ.app/Contents/PlugIns/Tunnel.appex/Contents/MacOS/Tunnel -AppleLanguages"));
        assert!(is_relay_program(
            "sing-box",
            "/opt/homebrew/bin/sing-box run -c config.json"
        ));
        assert!(is_relay_program("mihomo", "/usr/local/bin/mihomo -d ."));
        assert!(is_relay_program(
            "com.interceptsuite.ProxyBridge.extension",
            "/Library/SystemExtensions/F35D/com.interceptsuite.ProxyBridge.extension.systemextension/Contents/MacOS/com.interceptsuite.ProxyBridge.extension"
        ));
        // An app's own extension that is not a network one.
        assert!(!is_relay_program(
            "Share",
            "/Applications/Mail.app/Contents/PlugIns/Share.appex/Contents/MacOS/Share"
        ));
        assert!(!is_relay_program(
            "Telegram",
            "/Applications/Telegram.app/Contents/MacOS/Telegram"
        ));
        assert!(!is_relay_program(
            "language_server",
            "/Applications/Antigravity.app/Contents/Resources/bin/language_server --port 1"
        ));
        assert!(!is_relay_program(
            "torrent-client",
            "/usr/bin/torrent-client"
        ));
    }

    /// Prints live per-process network and GPU rates on this machine:
    /// `cargo test live_consumers -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_consumers() {
        let mut consumers = Consumers::default();
        let mut sys = sysinfo::System::new();
        sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::All,
            true,
            sysinfo::ProcessRefreshKind::everything(),
        );
        let relays: HashSet<u32> = sys
            .processes()
            .iter()
            .filter(|(_, p)| {
                let cmd: Vec<String> = p
                    .cmd()
                    .iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect();
                is_relay_program(&p.name().to_string_lossy(), &cmd.join(" "))
            })
            .map(|(pid, _)| pid.as_u32())
            .collect();
        let rates = consumers.network_rates(&relays).expect("nettop");
        println!("transit: {:?}", rates.transit);
        let mut net: Vec<_> = rates.rates.into_iter().collect();
        net.sort_by(|a, b| (b.1 .0 + b.1 .1).total_cmp(&(a.1 .0 + a.1 .1)));
        for (pid, (rx, tx)) in net.iter().take(6) {
            println!(
                "net pid {pid:>6}  in {:>8.1} KB/s  out {:>8.1} KB/s",
                rx / 1024.0,
                tx / 1024.0
            );
        }
        let mut gpu: Vec<_> = consumers
            .gpu_usage()
            .unwrap_or_default()
            .into_iter()
            .collect();
        gpu.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (pid, busy) in gpu.iter().take(6) {
            println!("gpu pid {pid:>6}  {busy:.1}%");
        }
    }
}
