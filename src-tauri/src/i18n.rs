//! Interface language for strings built in Rust.
//!
//! Source strings are Russian (the app's original language) and double as
//! dictionary keys; English and Chinese come from the JSON files the frontend
//! uses too, so one checker covers both sides. A missing translation falls
//! back to English, then to the Russian source, never to an empty string.
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Ru = 0,
    En = 1,
    Zh = 2,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Ru => "ru",
            Lang::En => "en",
            Lang::Zh => "zh",
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(Lang::Ru as u8);

pub fn current() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        1 => Lang::En,
        2 => Lang::Zh,
        _ => Lang::Ru,
    }
}

/// Backend dictionaries. Every file listed here is also loaded by the
/// frontend (src/lib/i18n) through import.meta.glob.
const SOURCES: &[&str] = &[
    include_str!("../../src/lib/i18n/locales/backend-inspect.json"),
    include_str!("../../src/lib/i18n/locales/backend-disk.json"),
    include_str!("../../src/lib/i18n/locales/backend-misc.json"),
    include_str!("../../src/lib/i18n/locales/settings-language.json"),
];

fn dictionary() -> &'static HashMap<String, [Option<String>; 2]> {
    static DICT: OnceLock<HashMap<String, [Option<String>; 2]>> = OnceLock::new();
    DICT.get_or_init(|| {
        let mut map = HashMap::new();
        for source in SOURCES {
            let Ok(Value::Object(entries)) = serde_json::from_str::<Value>(source) else {
                continue;
            };
            for (key, value) in entries {
                let pick = |lang: &str| value[lang].as_str().map(str::to_owned);
                map.insert(key, [pick("en"), pick("zh")]);
            }
        }
        map
    })
}

/// A `##context` suffix tells apart equal Russian words with different
/// translations ("Повторить##redo"); it is never shown.
fn lookup(ru: &str, lang: Lang) -> String {
    let entry = dictionary().get(ru);
    let source = || ru.split("##").next().unwrap_or(ru).to_owned();
    match lang {
        Lang::Ru => source(),
        Lang::En => entry.and_then(|e| e[0].clone()).unwrap_or_else(source),
        Lang::Zh => entry
            .and_then(|e| e[1].clone().or_else(|| e[0].clone()))
            .unwrap_or_else(source),
    }
}

/// Translates a Russian source string into the current language.
pub fn tr(ru: &str) -> String {
    lookup(ru, current())
}

/// Translates a template and fills `{name}` placeholders.
pub fn trf(ru: &str, args: &[(&str, String)]) -> String {
    let mut text = tr(ru);
    for (name, value) in args {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

/// Plural forms, written "one|few|many" in Russian and "one|other" in
/// English; Chinese has a single form. `{n}` is replaced by the count.
pub fn trn(n: u64, forms: &str, args: &[(&str, String)]) -> String {
    let text = tr(forms);
    let parts: Vec<&str> = text.split('|').collect();
    let index = match current() {
        Lang::Ru => {
            let (n10, n100) = (n % 10, n % 100);
            if n10 == 1 && n100 != 11 {
                0
            } else if (2..=4).contains(&n10) && !(12..=14).contains(&n100) {
                1
            } else {
                2
            }
        }
        Lang::En => usize::from(n != 1),
        Lang::Zh => 0,
    };
    let mut out = parts
        .get(index)
        .or(parts.last())
        .copied()
        .unwrap_or_default()
        .replace("{n}", &n.to_string());
    for (name, value) in args {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

/// `tr!("Текст")` or `tr!("Не удалось: {e}", e = error)`.
#[macro_export]
macro_rules! tr {
    ($s:literal) => {
        $crate::i18n::tr($s)
    };
    ($s:literal, $($k:ident = $v:expr),+ $(,)?) => {
        $crate::i18n::trf($s, &[$((stringify!($k), ($v).to_string())),+])
    };
}

/// First supported language in the macOS preference list, else English.
fn system_language() -> Lang {
    let listed = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_else(|| std::env::var("LANG").unwrap_or_default());
    pick_language(listed.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_')))
}

fn pick_language<'a>(tags: impl Iterator<Item = &'a str>) -> Lang {
    for tag in tags {
        let tag = tag.to_ascii_lowercase();
        if tag.starts_with("ru") {
            return Lang::Ru;
        }
        if tag.starts_with("zh") {
            return Lang::Zh;
        }
        if tag.starts_with("en") {
            return Lang::En;
        }
    }
    Lang::En
}

pub fn resolve(setting: &str) -> Lang {
    match setting {
        "ru" => Lang::Ru,
        "en" => Lang::En,
        "zh" => Lang::Zh,
        _ => system_language(),
    }
}

/// Applies the `behavior.language` setting; windows reload when it changes.
pub fn apply(app: &AppHandle, setting: &str) {
    let lang = resolve(setting);
    let previous = LANG.swap(lang as u8, Ordering::Relaxed);
    if previous != lang as u8 {
        let _ = app.emit("language-changed", lang.code());
        crate::companion::refresh_language(app);
        crate::desktop::refresh_menu(app);
        retitle(app);
    }
}

/// Window titles come from tauri.conf.json in Russian; set them per language.
fn retitle(app: &AppHandle) {
    for (label, title) in [
        ("overview", crate::tr!("Task Manager: обзор")),
        ("settings", crate::tr!("Настройки")),
        ("about", crate::tr!("О Task Manager")),
    ] {
        if let Some(window) = app.get_webview_window(label) {
            let _ = window.set_title(&title);
        }
    }
}

/// Reads the saved setting before any window asks for it.
pub fn init(app: &AppHandle) {
    let setting = app
        .path()
        .app_config_dir()
        .ok()
        .and_then(|dir| std::fs::read(dir.join("settings.json")).ok())
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|config| config["behavior"]["language"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "system".into());
    LANG.store(resolve(&setting) as u8, Ordering::Relaxed);
    retitle(app);
}

#[tauri::command]
pub fn current_language() -> &'static str {
    current().code()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_first_supported_language() {
        assert_eq!(pick_language(["de-DE", "ru-RU"].into_iter()), Lang::Ru);
        assert_eq!(pick_language(["zh-Hans-CN"].into_iter()), Lang::Zh);
        assert_eq!(pick_language(["fr"].into_iter()), Lang::En);
    }

    #[test]
    fn russian_plural_forms() {
        LANG.store(Lang::Ru as u8, Ordering::Relaxed);
        let forms = "{n} файл|{n} файла|{n} файлов";
        assert_eq!(trn(1, forms, &[]), "1 файл");
        assert_eq!(trn(3, forms, &[]), "3 файла");
        assert_eq!(trn(11, forms, &[]), "11 файлов");
        assert_eq!(trn(21, forms, &[]), "21 файл");
    }
}
