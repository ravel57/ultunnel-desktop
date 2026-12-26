//! Автозапуск приложения при старте системы (macOS, Windows, Linux).
//!
//! На macOS 13+ внутри `.app`-бандла используется нативный `SMAppService.mainAppService`:
//! он не записывает файлы в `~/Library/LaunchAgents` (поэтому не зависит от владельца/прав
//! этой папки, в том числе если её ранее создал от `root` старый privileged helper),
//! не запрашивает права AppleScript/Automation и корректно отображает приложение в
//! «Системные настройки → Основные → Объекты входа».

use std::path::PathBuf;

use serde_json::Value;
use serde_json::json;
use tauri::AppHandle;
use tauri_plugin_autostart::ManagerExt;
use tracing::error;
use tracing::info;
use tracing::warn;

#[cfg(target_os = "macos")]
use crate::helper::HELPER_LABEL;
#[cfg(target_os = "macos")]
use crate::macos_smjobbless::{
    self, SmAppServiceApplyOutcome, SmAppServiceStatus,
};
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
    match std::fs::remove_file(&plist) {
        Ok(()) => info!("Удалён устаревший LaunchAgent {}", plist.display()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            warn!(
                "Нет прав на удаление устаревшего LaunchAgent {} ({}), пробуем через helper",
                plist.display(),
                e
            );
            if macos_smjobbless::helper_ping(HELPER_LABEL).is_ok() {
                if let Ok(bundle) = macos_find_app_bundle() {
                    let _ = macos_smjobbless::helper_set_autostart(
                        HELPER_LABEL,
                        false,
                        &bundle,
                        uid,
                    );
                }
            }
        }
        Err(e) => {
            warn!("Не удалось удалить устаревший LaunchAgent {}: {}", plist.display(), e);
        }
    }
}

#[cfg(target_os = "macos")]
fn cleanup_plugin_launch_agent(app: &AppHandle) {
    let autolaunch = app.autolaunch();
    if autolaunch.is_enabled().unwrap_or(false) {
        if let Err(e) = autolaunch.disable() {
            warn!("Не удалось удалить прежний LaunchAgent плагина: {}", e);
        }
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

    #[cfg(target_os = "macos")]
    {
        let sm_enabled =
            macos_smjobbless::smappservice_current_status() == SmAppServiceStatus::Enabled;
        let plugin_enabled = app.autolaunch().is_enabled().unwrap_or(false);
        let legacy_enabled = legacy_macos_plist_path().map(|p| p.exists()).unwrap_or(false);
        return Ok(sm_enabled || plugin_enabled || legacy_enabled);
    }

    #[cfg(not(target_os = "macos"))]
    {
        app.autolaunch().is_enabled().map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "macos")]
fn set_autostart_macos(app: &AppHandle, enabled: bool) -> Result<(), String> {
    cleanup_legacy_macos_autostart();

    // 1) На macOS 13+ внутри .app-бандла используем нативный SMAppService.mainAppService.
    if macos_smjobbless::smappservice_available() {
        // Убираем прежний LaunchAgent плагина, чтобы не запускать две копии при входе в систему.
        cleanup_plugin_launch_agent(app);

        match macos_smjobbless::smappservice_set_autostart(enabled) {
            Ok(SmAppServiceApplyOutcome::Applied) => return Ok(()),
            Ok(SmAppServiceApplyOutcome::RequiresApproval) => {
                return Err(crate::i18n::tr(
                    "Разрешите автозапуск ULtunnel в «Системные настройки → Основные → Объекты входа»",
                    "Allow ULtunnel at login in System Settings → General → Login Items",
                )
                .to_string());
            }
            Err(e) => {
                warn!(
                    "SMAppService недоступен для текущей сборки ({}), пробуем резервный LaunchAgent",
                    e
                );
            }
        }
    }

    // 2) Резервный вариант (macOS < 13, неподписанная локальная сборка или `tauri dev`):
    //    LaunchAgent через tauri-plugin-autostart.
    let autolaunch = app.autolaunch();
    if enabled {
        match autolaunch.enable() {
            Ok(()) => Ok(()),
            Err(e) => {
                let err_str = e.to_string();
                // Если ~/Library/LaunchAgents принадлежит root (последствие старого helper'а),
                // пробуем выставить через helper (который заодно исправит права папки).
                if err_str.contains("Permission denied") || err_str.contains("os error 13") {
                    if let Ok(bundle) = macos_find_app_bundle() {
                        if macos_smjobbless::helper_ping(HELPER_LABEL).is_ok() {
                            info!("~/Library/LaunchAgents недоступна пользователю — применяем автозапуск через helper");
                            return macos_smjobbless::helper_set_autostart(
                                HELPER_LABEL,
                                true,
                                &bundle,
                                macos_get_uid(),
                            );
                        }
                    }
                }
                error!("Автозапуск: не удалось включить: {}", err_str);
                Err(err_str)
            }
        }
    } else {
        if autolaunch.is_enabled().unwrap_or(false) {
            autolaunch.disable().map_err(|e| {
                error!("Автозапуск: не удалось выключить: {}", e);
                e.to_string()
            })?;
        }
        Ok(())
    }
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
    {
        set_autostart_macos(&app, enabled)?;
        info!(
            "Автозапуск {} (macOS)",
            if enabled { "включён" } else { "выключен" }
        );
        let mut s = state.settings.lock().unwrap();
        s.autostart_enabled = enabled;
        return s.save(&state.settings_path);
    }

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

    #[cfg(not(target_os = "macos"))]
    {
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
}

/// При старте актуализирует автозапуск:
/// - Windows: обновляет путь на текущий `current_exe()` (при переходе с portable на NSIS).
/// - macOS: при включённом автозапуске мягко переводит старый LaunchAgent на `SMAppService`.
#[allow(dead_code)]
pub(crate) fn sync_autostart_on_startup(app: &AppHandle, desired_enabled: bool) {
    if !desired_enabled {
        return;
    }

    #[cfg(target_os = "windows")]
    {
        if let Err(e) = app.autolaunch().enable() {
            warn!("Не удалось актуализировать путь автозапуска при старте: {}", e);
        } else {
            info!("Путь автозапуска актуализирован на текущий исполняемый файл");
        }
    }

    #[cfg(target_os = "macos")]
    {
        if macos_smjobbless::smappservice_available()
            && macos_smjobbless::smappservice_current_status() != SmAppServiceStatus::Enabled
        {
            let has_old_agent = app.autolaunch().is_enabled().unwrap_or(false)
                || legacy_macos_plist_path().map(|p| p.exists()).unwrap_or(false);
            if has_old_agent {
                if let Err(e) = set_autostart_macos(app, true) {
                    warn!("Не удалось перенести автозапуск macOS на SMAppService: {}", e);
                } else {
                    info!("Автозапуск macOS перенесён со старого LaunchAgent на SMAppService");
                }
            }
        }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let _ = app;
    }
}

#[cfg(target_os = "macos")]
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

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn smappservice_reports_unavailable_outside_app_bundle() {
        // Тестовый бинарник cargo test запускается вне .app-бандла.
        assert!(!macos_smjobbless::smappservice_available());
        assert_eq!(
            macos_smjobbless::smappservice_current_status(),
            SmAppServiceStatus::Unavailable
        );
    }
}
