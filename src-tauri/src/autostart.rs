//! Автозапуск приложения при старте системы (macOS, Windows, Linux).

use std::path::PathBuf;

use serde_json::Value;
use serde_json::json;
use tauri::AppHandle;
use tauri_plugin_autostart::ManagerExt;
use tracing::error;
use tracing::info;
use tracing::warn;

use crate::state::SharedState;

#[cfg(target_os = "macos")]
const LEGACY_MACOS_LABEL: &str = "ru.ravel.ultunnel";

#[cfg(target_os = "macos")]
fn legacy_macos_plist_path() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    if home.is_empty() {
        return None;
    }
    Some(
        PathBuf::from(home)
            .join("Library/LaunchAgents")
            .join(format!("{LEGACY_MACOS_LABEL}.plist")),
    )
}

#[cfg(target_os = "macos")]
fn cleanup_legacy_macos_autostart() {
    let Some(plist) = legacy_macos_plist_path() else {
        return;
    };
    if !plist.exists() {
        return;
    }
    let uid = macos_get_uid();
    let _ = std::process::Command::new("/bin/launchctl")
        .args(["bootout", &format!("gui/{uid}/{LEGACY_MACOS_LABEL}")])
        .output();
    if let Err(e) = std::fs::remove_file(&plist) {
        warn!("Не удалось удалить устаревший LaunchAgent {}: {}", plist.display(), e);
    } else {
        info!("Удалён устаревший LaunchAgent {}", plist.display());
    }
}

#[cfg(target_os = "linux")]
fn linux_user_autostart_file() -> Option<PathBuf> {
    let config_dir = if let Ok(xdg) = std::env::var("ULTUNNEL_ORIG_XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            PathBuf::from(xdg)
        } else {
            return None;
        }
    } else if let Ok(home) = std::env::var("ULTUNNEL_ORIG_HOME") {
        if !home.trim().is_empty() {
            PathBuf::from(home).join(".config")
        } else {
            return None;
        }
    } else {
        return None;
    };
    Some(config_dir.join("autostart/ultunnel-desktop.desktop"))
}

#[cfg(target_os = "linux")]
fn linux_set_user_autostart(path: &std::path::Path, enabled: bool) -> Result<(), String> {
    if enabled {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let content = format!(
            "[Desktop Entry]\nType=Application\nName=ULtunnel\nExec=\"{}\"\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        );
        std::fs::write(path, content).map_err(|e| e.to_string())?;
    } else if path.exists() {
        std::fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn is_system_autostart_enabled(app: &AppHandle) -> Result<bool, String> {
    #[cfg(target_os = "linux")]
    if let Some(path) = linux_user_autostart_file() {
        return Ok(path.exists());
    }

    let plugin_enabled = app.autolaunch().is_enabled().map_err(|e| e.to_string())?;

    #[cfg(target_os = "macos")]
    {
        let legacy_enabled = legacy_macos_plist_path().map(|p| p.exists()).unwrap_or(false);
        return Ok(plugin_enabled || legacy_enabled);
    }

    #[cfg(not(target_os = "macos"))]
    Ok(plugin_enabled)
}

#[tauri::command]
pub fn get_autostart_status(state: SharedState, app: AppHandle) -> Result<Value, String> {
    let desired = state.settings.lock().unwrap().autostart_enabled;
    let enabled = is_system_autostart_enabled(&app)?;
    Ok(json!({
        "desired": desired,
        "enabled": enabled
    }))
}

#[tauri::command]
pub fn set_autostart_enabled(state: SharedState, app: AppHandle, enabled: bool) -> Result<(), String> {
    info!(
        "Автозапуск: запрошено состояние {}",
        if enabled { "включён" } else { "выключен" }
    );

    #[cfg(target_os = "macos")]
    cleanup_legacy_macos_autostart();

    #[cfg(target_os = "linux")]
    if let Some(path) = linux_user_autostart_file() {
        linux_set_user_autostart(&path, enabled).map_err(|e| {
            error!("Автозапуск (Linux): не удалось применить настройку: {}", e);
            e
        })?;
        let mut s = state.settings.lock().unwrap();
        s.autostart_enabled = enabled;
        return s.save(&state.settings_path);
    }

    let autolaunch = app.autolaunch();
    if enabled {
        autolaunch.enable().map_err(|e| {
            error!("Автозапуск: не удалось включить: {}", e);
            e.to_string()
        })?;
    } else if autolaunch.is_enabled().unwrap_or(true) {
        autolaunch.disable().map_err(|e| {
            error!("Автозапуск: не удалось выключить: {}", e);
            e.to_string()
        })?;
    }

    info!(
        "Автозапуск {} через системный механизм",
        if enabled { "включён" } else { "выключен" }
    );

    let mut s = state.settings.lock().unwrap();
    s.autostart_enabled = enabled;
    s.save(&state.settings_path)
}

/// При старте на Windows актуализирует путь автозапуска на текущий `current_exe()`:
/// важно при переходе со старой portable-сборки на NSIS-установку, чтобы Windows
/// запускала новую установленную копию, а не старый portable-файл.
pub(crate) fn sync_autostart_on_startup(app: &AppHandle, desired_enabled: bool) {
    #[cfg(target_os = "windows")]
    {
        if !desired_enabled {
            return;
        }
        if let Err(e) = app.autolaunch().enable() {
            warn!("Не удалось актуализировать путь автозапуска при старте: {}", e);
        } else {
            info!("Путь автозапуска актуализирован на текущий исполняемый файл");
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, desired_enabled);
    }
}

#[cfg(target_os = "macos")]
#[allow(dead_code)]
pub(crate) fn macos_find_app_bundle() -> Result<PathBuf, String> {
    let mut p = std::env::current_exe().map_err(|e| e.to_string())?;
    loop {
        if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
            if name.ends_with(".app") {
                return Ok(p);
            }
        }
        if !p.pop() {
            break;
        }
    }
    Err(crate::i18n::tr(
        "Не удалось определить путь к .app из current_exe()",
        "Failed to locate .app bundle path from current_exe()",
    )
    .to_string())
}

#[cfg(target_os = "macos")]
pub(crate) fn macos_get_uid() -> i32 {
    unsafe { libc::getuid() as i32 }
}
