//! Talks to the read-only root helper (src/bin/tm-helper.rs) and installs or
//! removes it. Installing asks for the administrator password in macOS's own
//! dialog; Task Manager never sees the password.

use serde::Serialize;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

const LABEL: &str = "com.neohtop.dev.helper";
const SOCKET: &str = "/var/run/com.neohtop.dev.helper.sock";
const INSTALLED_BINARY: &str = "/Library/PrivilegedHelperTools/com.neohtop.dev.helper";
const PLIST: &str = "/Library/LaunchDaemons/com.neohtop.dev.helper.plist";
/// The protocol version this app speaks (tm-helper's VERSION).
const VERSION: &str = "2";

/// The helper's answer to one request, or None if it is not there or refused.
pub fn ask(request: &str) -> Option<Vec<u8>> {
    let mut stream = UnixStream::connect(SOCKET).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(7))).ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .ok()?;
    stream.write_all(format!("{request}\n").as_bytes()).ok()?;
    let mut out = Vec::new();
    stream.take(33 * 1024 * 1024).read_to_end(&mut out).ok()?;
    out.strip_prefix(b"OK\n").map(<[u8]>::to_vec)
}

/// The helper answers and speaks this app's protocol.
pub fn running() -> bool {
    ask("version").is_some_and(|v| v == VERSION.as_bytes())
}

#[derive(Serialize)]
pub struct HelperStatus {
    pub installed: bool,
    pub running: bool,
    /// Installed but from an older Task Manager: reinstall to update.
    pub outdated: bool,
}

#[tauri::command]
pub async fn helper_status() -> HelperStatus {
    tauri::async_runtime::spawn_blocking(|| {
        let installed = std::path::Path::new(PLIST).exists();
        let answer = ask("version");
        HelperStatus {
            installed,
            running: answer.as_deref() == Some(VERSION.as_bytes()),
            outdated: answer.is_some_and(|v| v != VERSION.as_bytes()),
        }
    })
    .await
    .unwrap_or(HelperStatus {
        installed: false,
        running: false,
        outdated: false,
    })
}

/// Single-quoted for /bin/sh.
fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Quoted as an AppleScript string literal.
fn applescript_quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Everything the installation does, as one shell script run as root. The
/// launchd job is written here rather than copied from a user-writable file,
/// so nothing else can slip a different program into it.
/// The copy is checked against `sha256` (taken when the user clicked) after
/// it is already in a root-only folder, so swapping the user-writable source
/// while the password dialog is open installs nothing.
fn install_script(source: &str, sha256: &str, uid: u32) -> String {
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array><string>{INSTALLED_BINARY}</string><string>--uid</string><string>{uid}</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ProcessType</key><string>Background</string>
  <key>LowPriorityIO</key><true/>
</dict>
</plist>
"#
    );
    [
        "set -e".to_string(),
        format!("launchctl bootout system/{LABEL} 2>/dev/null || true"),
        "mkdir -p /Library/PrivilegedHelperTools".into(),
        "tmp=$(mktemp /Library/PrivilegedHelperTools/.tm-helper.XXXXXX)".into(),
        format!("install -o root -g wheel -m 755 {} \"$tmp\"", sh_quote(source)),
        format!(
            "echo {} | shasum -a 256 -c -s || {{ rm -f \"$tmp\"; echo 'helper file changed during installation' >&2; exit 1; }}",
            sh_quote(&format!("{sha256}  $tmp")).replace("$tmp", "'\"$tmp\"'")
        ),
        format!("mv -f \"$tmp\" {}", sh_quote(INSTALLED_BINARY)),
        format!(
            "printf %s {} > {}",
            sh_quote(&plist),
            sh_quote(PLIST)
        ),
        format!("chown root:wheel {} && chmod 644 {}", sh_quote(PLIST), sh_quote(PLIST)),
        format!("launchctl bootstrap system {}", sh_quote(PLIST)),
    ]
    .join("\n")
}

fn uninstall_script() -> String {
    [
        format!("launchctl bootout system/{LABEL} 2>/dev/null || true"),
        format!(
            "rm -f {} {} {}",
            sh_quote(PLIST),
            sh_quote(INSTALLED_BINARY),
            sh_quote(SOCKET)
        ),
    ]
    .join("\n")
}

/// Runs a script as root after macOS asks the user for an administrator.
fn run_as_admin(script: &str, prompt: &str) -> Result<(), String> {
    let apple = format!(
        "do shell script {} with prompt {} with administrator privileges",
        applescript_quote(script),
        applescript_quote(prompt)
    );
    let output = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &apple])
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&output.stderr);
    if err.contains("-128") {
        Err(crate::tr!("Отменено: пароль администратора не введён."))
    } else {
        Err(crate::tr!("Не получилось: {err}", err = err.trim()))
    }
}

fn sha256_of(path: &std::path::Path) -> Option<String> {
    let out = std::process::Command::new("/usr/bin/shasum")
        .args(["-a", "256"])
        .arg(path)
        .output()
        .ok()?;
    let hash = String::from_utf8_lossy(&out.stdout)
        .split(' ')
        .next()?
        .to_string();
    (out.status.success() && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .then_some(hash)
}

#[tauri::command]
pub async fn install_helper() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let source = exe.with_file_name("tm-helper");
        if !source.is_file() {
            return Err(crate::tr!("В этой сборке нет помощника (tm-helper)."));
        }
        let uid = unsafe { libc::getuid() };
        let sha256 = sha256_of(&source).ok_or_else(|| crate::tr!("Не удалось прочитать файл помощника."))?;
        run_as_admin(
            &install_script(&source.to_string_lossy(), &sha256, uid),
            &crate::tr!("Task Manager устанавливает помощника только для чтения: он покажет файлы и сеть системных процессов. Он ничего не завершает и не меняет."),
        )?;
        // launchd may hold a restarted job back for up to 10 s.
        for _ in 0..150 {
            if running() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(crate::tr!("Помощник установлен, но не отвечает."))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn uninstall_helper() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        run_as_admin(
            &uninstall_script(),
            &crate::tr!("Task Manager удаляет своего помощника."),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_refuses_a_swapped_file() {
        // Runs the copy-and-check steps as this user, in a temp folder.
        let dir = std::env::temp_dir().join(format!("tm-install-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("tm-helper");
        std::fs::write(&source, b"real").unwrap();
        let hash = sha256_of(&source).unwrap();
        let check = |sha: &str| {
            let full = install_script(&source.to_string_lossy(), sha, 501);
            let start = full.find("tmp=$(").unwrap();
            let end = full.find("mv -f").unwrap();
            let steps = full[start..end]
                .replace(
                    "/Library/PrivilegedHelperTools/",
                    &format!("{}/", dir.display()),
                )
                .replace("install -o root -g wheel -m 755", "install -m 755");
            std::process::Command::new("/bin/sh")
                .args(["-e", "-c", &steps])
                .status()
                .unwrap()
                .success()
        };
        assert!(check(&hash));
        std::fs::write(&source, b"evil").unwrap();
        assert!(!check(&hash));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn scripts_quote_paths_and_write_a_fixed_job() {
        let script = install_script(
            "/Applications/Task Manager.app/Contents/MacOS/tm-helper",
            "ab12",
            501,
        );
        assert!(script.contains("install -o root -g wheel -m 755 '/Applications/Task Manager.app/Contents/MacOS/tm-helper' \"$tmp\""));
        assert!(script
            .contains("mv -f \"$tmp\" '/Library/PrivilegedHelperTools/com.neohtop.dev.helper'"));
        assert!(script.contains("<string>--uid</string><string>501</string>"));
        assert!(script.contains(
            "launchctl bootstrap system '/Library/LaunchDaemons/com.neohtop.dev.helper.plist'"
        ));
        assert_eq!(sh_quote("a'b"), r"'a'\''b'");
        assert_eq!(applescript_quote(r#"x"y\z"#), r#""x\"y\\z""#);
        // The plist has no single quote that could end the shell string early.
        assert!(!script.contains("PropertyList-1.0.dtd'\""));
    }
}
