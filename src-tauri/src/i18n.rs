//! Localization helper for desktop backend (tray, notifications, dialogs, UI errors).

use std::sync::OnceLock;
use std::sync::atomic::AtomicU8;
use std::sync::atomic::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En = 0,
    Ru = 1,
}

static ACTIVE_LANG: AtomicU8 = AtomicU8::new(Lang::En as u8);
static SYSTEM_LANG: OnceLock<Lang> = OnceLock::new();

fn is_russian_tag(tag: &str) -> bool {
    let trimmed = tag.trim().trim_matches('"').trim_matches('\'').to_ascii_lowercase();
    trimmed == "ru" || trimmed.starts_with("ru-") || trimmed.starts_with("ru_")
}

fn detect_env_lang() -> Option<Lang> {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
        if let Ok(val) = std::env::var(key) {
            let first = val.split(':').next().unwrap_or("").trim();
            if first.is_empty() || first.eq_ignore_ascii_case("C") || first.eq_ignore_ascii_case("POSIX") {
                continue;
            }
            return Some(if is_russian_tag(first) { Lang::Ru } else { Lang::En });
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn detect_os_lang() -> Option<Lang> {
    let out = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let trimmed = line.trim().trim_end_matches(',').trim();
        if trimmed.is_empty() || trimmed == "(" || trimmed == ")" {
            continue;
        }
        return Some(if is_russian_tag(trimmed) { Lang::Ru } else { Lang::En });
    }
    None
}

#[cfg(target_os = "windows")]
fn detect_os_lang() -> Option<Lang> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    let lang_id = unsafe { GetUserDefaultUILanguage() };
    let primary = lang_id & 0x03FF;
    Some(if primary == 0x19 { Lang::Ru } else { Lang::En })
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn detect_os_lang() -> Option<Lang> {
    None
}

pub fn system_lang() -> Lang {
    *SYSTEM_LANG.get_or_init(|| {
        detect_os_lang()
            .or_else(detect_env_lang)
            .unwrap_or(Lang::En)
    })
}

pub fn normalize_language_pref(pref: &str) -> String {
    match pref.trim().to_ascii_lowercase().as_str() {
        "ru" => "ru".to_string(),
        "en" => "en".to_string(),
        _ => "system".to_string(),
    }
}

pub fn resolve_lang(pref: &str) -> Lang {
    match pref.trim().to_ascii_lowercase().as_str() {
        "ru" => Lang::Ru,
        "en" => Lang::En,
        _ => system_lang(),
    }
}

pub fn set_language(pref: &str) {
    let resolved = resolve_lang(pref);
    ACTIVE_LANG.store(resolved as u8, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    if ACTIVE_LANG.load(Ordering::Relaxed) == Lang::Ru as u8 {
        Lang::Ru
    } else {
        Lang::En
    }
}

pub fn is_ru() -> bool {
    lang() == Lang::Ru
}

pub fn tr<'a>(ru: &'a str, en: &'a str) -> &'a str {
    if is_ru() { ru } else { en }
}

#[tauri::command]
pub fn get_system_language() -> String {
    match system_lang() {
        Lang::Ru => "ru".to_string(),
        Lang::En => "en".to_string(),
    }
}
