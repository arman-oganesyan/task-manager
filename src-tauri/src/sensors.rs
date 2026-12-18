//! Temperature sensors from the System Management Controller (AppleSMC).
//! Readable without administrator rights; keys starting with "T" are
//! temperatures, their names differ between Mac models.

use serde::Serialize;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Sensor {
    /// SMC key, e.g. "Tp01".
    pub key: String,
    pub celsius: f64,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct SensorGroup {
    /// "cpu" | "gpu" | "memory" | "ssd" | "battery" | "power" | "wireless" | "case" | "other"
    pub kind: String,
    pub label: String,
    pub max: f64,
    pub average: f64,
    pub sensors: Vec<Sensor>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Temperatures {
    pub groups: Vec<SensorGroup>,
    /// Why nothing could be read, if so.
    pub note: Option<String>,
}

/// What a key measures. Apple does not document SMC keys; these prefixes are
/// the ones Apple Silicon Macs use (as read by tools such as Stats and macmon).
fn kind_of(key: &str) -> (&'static str, String) {
    let k = key.as_bytes();
    match (k.get(1).copied(), k.get(2).copied()) {
        (Some(b'p'), _) | (Some(b'e'), _) | (Some(b'C'), _) | (Some(b'c'), _) => {
            ("cpu", crate::tr!("Процессор"))
        }
        (Some(b'g'), _) => ("gpu", crate::tr!("Видеокарта")),
        (Some(b'm'), _) | (Some(b'M'), _) => ("memory", crate::tr!("Память")),
        (Some(b'H'), _) | (Some(b'N'), _) => ("ssd", crate::tr!("Накопитель (SSD)")),
        // "TG0B…" read the same as the battery ("TB0T"): the gas gauge.
        (Some(b'B'), _) | (Some(b'G'), _) => ("battery", crate::tr!("Аккумулятор")),
        (Some(b'W'), _) => ("wireless", crate::tr!("Wi-Fi и Bluetooth")),
        (Some(b'P'), _) | (Some(b'V'), _) | (Some(b'D'), _) => {
            ("power", crate::tr!("Питание и зарядка"))
        }
        (Some(b'a'), _) | (Some(b'A'), _) | (Some(b's'), _) | (Some(b'S'), _) | (Some(b'h'), _) => {
            ("case", crate::tr!("Корпус и воздух"))
        }
        _ => (
            "other",
            crate::tr!("Прочие датчики (Apple не раскрывает, что они меряют)"),
        ),
    }
}

const ORDER: &[&str] = &[
    "cpu", "gpu", "memory", "ssd", "battery", "power", "wireless", "case", "other",
];

/// Plausible readings only: unplugged sensors report 0, -127 or garbage.
fn plausible(c: f64) -> bool {
    c.is_finite() && (5.0..=130.0).contains(&c)
}

pub fn group(sensors: Vec<Sensor>) -> Vec<SensorGroup> {
    let mut groups: Vec<SensorGroup> = Vec::new();
    for s in sensors.into_iter().filter(|s| plausible(s.celsius)) {
        let (kind, label) = kind_of(&s.key);
        match groups.iter_mut().find(|g| g.kind == kind) {
            Some(g) => g.sensors.push(s),
            None => groups.push(SensorGroup {
                kind: kind.into(),
                label,
                sensors: vec![s],
                ..Default::default()
            }),
        }
    }
    for g in &mut groups {
        g.sensors.sort_by(|a, b| a.key.cmp(&b.key));
        g.max = g.sensors.iter().map(|s| s.celsius).fold(f64::MIN, f64::max);
        g.average = g.sensors.iter().map(|s| s.celsius).sum::<f64>() / g.sensors.len() as f64;
    }
    groups.sort_by_key(|g| {
        ORDER
            .iter()
            .position(|k| *k == g.kind)
            .unwrap_or(ORDER.len())
    });
    groups
}

#[cfg(target_os = "macos")]
mod smc {
    use super::Sensor;
    use std::ffi::c_char;
    use std::sync::Mutex;

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOServiceMatching(name: *const c_char) -> core_foundation::dictionary::CFDictionaryRef;
        fn IOServiceGetMatchingService(
            main_port: u32,
            matching: core_foundation::dictionary::CFDictionaryRef,
        ) -> u32;
        fn IOServiceOpen(service: u32, owning_task: u32, kind: u32, connect: *mut u32) -> i32;
        fn IOServiceClose(connect: u32) -> i32;
        fn IOObjectRelease(object: u32) -> i32;
        fn IOConnectCallStructMethod(
            connection: u32,
            selector: u32,
            input: *const std::ffi::c_void,
            input_size: usize,
            output: *mut std::ffi::c_void,
            output_size: *mut usize,
        ) -> i32;
    }
    extern "C" {
        static mach_task_self_: u32;
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    pub struct Version {
        major: u8,
        minor: u8,
        build: u8,
        reserved: u8,
        release: u16,
    }
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    pub struct PLimit {
        version: u16,
        length: u16,
        cpu: u32,
        gpu: u32,
        mem: u32,
    }
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    pub struct KeyInfo {
        size: u32,
        kind: u32,
        attributes: u8,
    }
    /// The kernel's SMCParamStruct: 80 bytes.
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    pub struct Param {
        key: u32,
        version: Version,
        limit: PLimit,
        info: KeyInfo,
        result: u8,
        status: u8,
        command: u8,
        index: u32,
        bytes: [u8; 32],
    }

    const HANDLE_EVENT: u32 = 2;
    const READ_BYTES: u8 = 5;
    const KEY_AT_INDEX: u8 = 8;
    const READ_INFO: u8 = 9;

    fn code(text: &[u8]) -> u32 {
        u32::from_be_bytes([text[0], text[1], text[2], text[3]])
    }
    fn text(code: u32) -> String {
        String::from_utf8_lossy(&code.to_be_bytes()).into_owned()
    }

    pub struct Smc {
        conn: u32,
        /// Temperature keys and their types, found once (listing ~2000 keys
        /// takes a while).
        keys: Option<Vec<(u32, u32, u32)>>,
    }

    // The connection is a plain Mach port name, used under a mutex.
    unsafe impl Send for Smc {}

    impl Drop for Smc {
        fn drop(&mut self) {
            unsafe { IOServiceClose(self.conn) };
        }
    }

    impl Smc {
        pub fn open() -> Option<Smc> {
            unsafe {
                let service =
                    IOServiceGetMatchingService(0, IOServiceMatching(c"AppleSMC".as_ptr()));
                if service == 0 {
                    return None;
                }
                let mut conn = 0;
                let status = IOServiceOpen(service, mach_task_self_, 0, &mut conn);
                IOObjectRelease(service);
                (status == 0).then_some(Smc { conn, keys: None })
            }
        }

        fn call(&self, input: &Param) -> Option<Param> {
            let mut output = Param::default();
            let mut size = std::mem::size_of::<Param>();
            let status = unsafe {
                IOConnectCallStructMethod(
                    self.conn,
                    HANDLE_EVENT,
                    input as *const Param as *const _,
                    std::mem::size_of::<Param>(),
                    &mut output as *mut Param as *mut _,
                    &mut size,
                )
            };
            (status == 0 && output.result == 0).then_some(output)
        }

        fn info(&self, key: u32) -> Option<KeyInfo> {
            let input = Param {
                key,
                command: READ_INFO,
                ..Default::default()
            };
            self.call(&input).map(|o| o.info)
        }

        fn read(&self, key: u32, info: KeyInfo) -> Option<[u8; 32]> {
            let input = Param {
                key,
                info,
                command: READ_BYTES,
                ..Default::default()
            };
            self.call(&input).map(|o| o.bytes)
        }

        fn key_count(&self) -> u32 {
            let key = code(b"#KEY");
            self.info(key)
                .and_then(|i| self.read(key, i))
                .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
                .unwrap_or(0)
        }

        fn temperature_keys(&mut self) -> &[(u32, u32, u32)] {
            if self.keys.is_none() {
                let mut keys = Vec::new();
                for index in 0..self.key_count().min(10_000) {
                    let input = Param {
                        command: KEY_AT_INDEX,
                        index,
                        ..Default::default()
                    };
                    let Some(out) = self.call(&input) else {
                        continue;
                    };
                    if out.key.to_be_bytes()[0] != b'T' {
                        continue;
                    }
                    if let Some(info) = self.info(out.key) {
                        let kind = text(info.kind);
                        if matches!(kind.as_str(), "flt " | "sp78" | "ioft") {
                            keys.push((out.key, info.kind, info.size));
                        }
                    }
                }
                self.keys = Some(keys);
            }
            self.keys.as_deref().unwrap_or(&[])
        }

        pub fn temperatures(&mut self, only: Option<&str>) -> Vec<Sensor> {
            let keys: Vec<(u32, u32, u32)> = self
                .temperature_keys()
                .iter()
                .copied()
                .filter(|(key, ..)| only.is_none_or(|kind| super::kind_of(&text(*key)).0 == kind))
                .collect();
            keys.into_iter()
                .filter_map(|(key, kind, size)| {
                    let info = KeyInfo {
                        size,
                        kind,
                        attributes: 0,
                    };
                    let b = self.read(key, info)?;
                    let celsius = match &kind.to_be_bytes() {
                        b"flt " => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
                        b"sp78" => i16::from_be_bytes([b[0], b[1]]) as f64 / 256.0,
                        b"ioft" => {
                            u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
                                as f64
                                / 65536.0
                        }
                        _ => return None,
                    };
                    Some(Sensor {
                        key: text(key),
                        celsius,
                    })
                })
                .collect()
        }
    }

    pub static SMC: Mutex<Option<Smc>> = Mutex::new(None);
}

/// Every temperature sensor the SMC reports, grouped by part of the Mac.
pub fn read() -> Temperatures {
    #[cfg(target_os = "macos")]
    {
        let Ok(mut guard) = smc::SMC.lock() else {
            return Temperatures::default();
        };
        if guard.is_none() {
            *guard = smc::Smc::open();
        }
        let Some(smc) = guard.as_mut() else {
            return Temperatures {
                groups: Vec::new(),
                note: Some(crate::tr!("Контроллер датчиков (SMC) не открылся.")),
            };
        };
        let groups = group(smc.temperatures(None));
        let note = groups
            .is_empty()
            .then(|| crate::tr!("Этот Mac не отдаёт температуры через SMC."));
        Temperatures { groups, note }
    }
    #[cfg(not(target_os = "macos"))]
    {
        Temperatures {
            groups: Vec::new(),
            note: Some(crate::tr!("Температуры пока читаются только на macOS.")),
        }
    }
}

/// The hottest plausible reading of one part ("gpu", "cpu"…), if the Mac has it.
pub fn hottest(kind: &str) -> Option<f64> {
    #[cfg(target_os = "macos")]
    {
        let mut guard = smc::SMC.lock().ok()?;
        if guard.is_none() {
            *guard = smc::Smc::open();
        }
        let readings = guard.as_mut()?.temperatures(Some(kind));
        group(readings)
            .into_iter()
            .find(|g| g.kind == kind)
            .map(|g| g.max)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = kind;
        None
    }
}

#[tauri::command]
pub async fn temperatures() -> Result<Temperatures, String> {
    tauri::async_runtime::spawn_blocking(read)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_keys_and_drops_impossible_readings() {
        let s = |key: &str, celsius: f64| Sensor {
            key: key.into(),
            celsius,
        };
        let groups = group(vec![
            s("Tp01", 50.0),
            s("Tp05", 60.0),
            s("Tg0f", 40.0),
            s("TB0T", 30.0),
            s("TG0B", 31.0),
            s("Tp09", 0.0),
            s("TH0x", -127.0),
        ]);
        let kinds: Vec<&str> = groups.iter().map(|g| g.kind.as_str()).collect();
        assert_eq!(kinds, ["cpu", "gpu", "battery"]);
        assert_eq!(groups[0].max, 60.0);
        assert_eq!(groups[0].average, 55.0);
        assert_eq!(groups[0].sensors.len(), 2);
        assert_eq!(groups[2].sensors.len(), 2);
    }

    #[test]
    fn param_struct_matches_the_kernel_layout() {
        #[cfg(target_os = "macos")]
        assert_eq!(std::mem::size_of::<smc::Param>(), 80);
    }

    /// `cargo test live_temperatures -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_temperatures() {
        let t = read();
        println!("note {:?} gpu hottest {:?}", t.note, hottest("gpu"));
        for g in &t.groups {
            println!(
                "{} ({}): max {:.1} avg {:.1}",
                g.label,
                g.sensors.len(),
                g.max,
                g.average
            );
            for s in &g.sensors {
                print!("{}={:.1} ", s.key, s.celsius);
            }
            println!();
        }
    }
}
