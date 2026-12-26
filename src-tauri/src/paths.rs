//! Централизованные пути данных и кэша приложения.
//!
//! На macOS `CFBundleIdentifier` остаётся `ru.ravel.ultunnel-macos` ради совместимости
//! с подписью и SMJobBless privileged helper (`SMAuthorizedClients`), однако папки
//! данных и кэша на всех десктопных платформах приводятся к единому имени
//! `ru.ravel.ultunnel` без суффикса `-macos`.
//!
//! При первом запуске после обновления выполняется безопасная однократная миграция
//! настроек, профилей и секрета из старой папки `ru.ravel.ultunnel-macos`.

use std::fs;
use std::path::Path;
use std::path::PathBuf;

use tauri::AppHandle;
use tauri::Manager;

pub(crate) const APP_DIR_NAME: &str = "ru.ravel.ultunnel";
pub(crate) const LEGACY_APP_DIR_NAME: &str = "ru.ravel.ultunnel-macos";

const SKIP_MIGRATION_ENTRIES: &[&str] = &[
    "singbox.json",
    "singbox-preflight.json",
    "singbox-profile-check.json",
    "EBWebView",
];

/// Убирает суффикс `-macos` из имени папки приложения (`ru.ravel.ultunnel-macos` → `ru.ravel.ultunnel`).
pub(crate) fn normalize_app_dir(path: PathBuf) -> PathBuf {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return path;
    };
    if let Some(stripped) = name.strip_suffix("-macos") {
        if !stripped.is_empty() {
            return path.with_file_name(stripped);
        }
    }
    path
}

/// Возвращает путь к старой папке с суффиксом `-macos` рядом с новой папкой данных.
pub(crate) fn legacy_app_data_dir(new_dir: &Path) -> Option<PathBuf> {
    let name = new_dir.file_name()?.to_str()?;
    if name == APP_DIR_NAME {
        Some(new_dir.with_file_name(LEGACY_APP_DIR_NAME))
    } else {
        None
    }
}

/// Папка пользовательских данных приложения (`ru.ravel.ultunnel`).
pub(crate) fn app_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let raw = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(normalize_app_dir(raw))
}

/// Папка кэша приложения (`ru.ravel.ultunnel`).
pub(crate) fn app_cache_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let raw = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    Ok(normalize_app_dir(raw))
}

/// Однократно копирует пользовательские данные из `ru.ravel.ultunnel-macos` в `ru.ravel.ultunnel`,
/// если в новой папке ещё нет `config.json`. Возвращает текст для записи в лог после его инициализации.
pub(crate) fn migrate_legacy_app_data_dir(app: &AppHandle) -> Option<String> {
    let new_dir = app_data_dir(app).ok()?;
    let legacy_dir = legacy_app_data_dir(&new_dir)?;
    migrate_dir_if_needed(&legacy_dir, &new_dir)
}

fn migrate_dir_if_needed(legacy_dir: &Path, new_dir: &Path) -> Option<String> {
    if legacy_dir == new_dir || !legacy_dir.is_dir() {
        return None;
    }
    if new_dir.join("config.json").exists() {
        return None;
    }

    if let Err(e) = fs::create_dir_all(new_dir) {
        return Some(format!(
            "Миграция данных из {} в {} не удалась (mkdir): {}",
            legacy_dir.display(),
            new_dir.display(),
            e
        ));
    }

    let mut copied_files = 0usize;
    let mut errors = Vec::new();
    copy_dir_missing(legacy_dir, new_dir, true, &mut copied_files, &mut errors);

    if copied_files == 0 && errors.is_empty() {
        return None;
    }

    if errors.is_empty() {
        Some(format!(
            "Данные приложения перенесены из {} в {} (файлов: {})",
            legacy_dir.display(),
            new_dir.display(),
            copied_files
        ))
    } else {
        Some(format!(
            "Данные приложения частично перенесены из {} в {} (файлов: {}, ошибок: {}): {}",
            legacy_dir.display(),
            new_dir.display(),
            copied_files,
            errors.len(),
            errors.join("; ")
        ))
    }
}

fn copy_dir_missing(
    src: &Path,
    dst: &Path,
    is_root: bool,
    copied_files: &mut usize,
    errors: &mut Vec<String>,
) {
    let entries = match fs::read_dir(src) {
        Ok(e) => e,
        Err(e) => {
            errors.push(format!("{}: {}", src.display(), e));
            return;
        }
    };

    for entry in entries.flatten() {
        let name = entry.file_name();
        if is_root {
            if let Some(s) = name.to_str() {
                if SKIP_MIGRATION_ENTRIES.contains(&s) {
                    continue;
                }
            }
        }

        let src_path = entry.path();
        let dst_path = dst.join(&name);

        let Ok(meta) = entry.file_type() else {
            continue;
        };

        if meta.is_dir() {
            if let Err(e) = fs::create_dir_all(&dst_path) {
                errors.push(format!("{}: {}", dst_path.display(), e));
                continue;
            }
            copy_dir_missing(&src_path, &dst_path, false, copied_files, errors);
        } else if meta.is_file() {
            if dst_path.exists() {
                continue;
            }
            match fs::copy(&src_path, &dst_path) {
                Ok(_) => *copied_files += 1,
                Err(e) => errors.push(format!("{}: {}", src_path.display(), e)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ultunnel-paths-{tag}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn normalize_app_dir_strips_macos_suffix() {
        assert_eq!(
            normalize_app_dir(PathBuf::from("/Users/test/Library/Application Support/ru.ravel.ultunnel-macos")),
            PathBuf::from("/Users/test/Library/Application Support/ru.ravel.ultunnel")
        );
        assert_eq!(
            normalize_app_dir(PathBuf::from("/Users/test/Library/Application Support/ru.ravel.ultunnel")),
            PathBuf::from("/Users/test/Library/Application Support/ru.ravel.ultunnel")
        );
    }

    #[test]
    fn legacy_app_data_dir_resolves_only_for_clean_name() {
        let clean = Path::new("/tmp/ru.ravel.ultunnel");
        assert_eq!(
            legacy_app_data_dir(clean),
            Some(PathBuf::from("/tmp/ru.ravel.ultunnel-macos"))
        );
        assert_eq!(legacy_app_data_dir(Path::new("/tmp/other")), None);
    }

    #[test]
    fn migrates_persistent_files_once_and_skips_transient() {
        let root = temp_test_dir("migrate");
        let legacy = root.join(LEGACY_APP_DIR_NAME);
        let new_dir = root.join(APP_DIR_NAME);

        fs::create_dir_all(legacy.join("logs")).unwrap();
        fs::write(legacy.join("config.json"), r#"{"access_key":"abc"}"#).unwrap();
        fs::write(legacy.join("configs.json"), r#"[]"#).unwrap();
        fs::write(legacy.join("clash-secret"), "secret-123").unwrap();
        fs::write(legacy.join("singbox.json"), r#"{"temp":true}"#).unwrap();
        fs::write(legacy.join("logs").join("app.log"), "hello").unwrap();

        let msg = migrate_dir_if_needed(&legacy, &new_dir);
        assert!(msg.is_some());
        assert_eq!(
            fs::read_to_string(new_dir.join("config.json")).unwrap(),
            r#"{"access_key":"abc"}"#
        );
        assert_eq!(fs::read_to_string(new_dir.join("clash-secret")).unwrap(), "secret-123");
        assert_eq!(fs::read_to_string(new_dir.join("logs").join("app.log")).unwrap(), "hello");
        assert!(!new_dir.join("singbox.json").exists());

        // Повторный вызов не перезаписывает новые настройки
        fs::write(new_dir.join("config.json"), r#"{"access_key":"updated"}"#).unwrap();
        assert!(migrate_dir_if_needed(&legacy, &new_dir).is_none());
        assert_eq!(
            fs::read_to_string(new_dir.join("config.json")).unwrap(),
            r#"{"access_key":"updated"}"#
        );

        let _ = fs::remove_dir_all(&root);
    }
}
