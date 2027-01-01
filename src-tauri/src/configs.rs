//! Ключ доступа, список профилей и их загрузка с сервера.

use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use tauri::State;
use tracing::error;
use tracing::info;
use tracing::warn;

use crate::api::ProxyConfig;
use crate::api::fetch_raw_configs;
use crate::api::normalize_configs;
use crate::state::AppState;
use crate::state::SharedState;

static PROFILE_REFRESH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tauri::command]
pub fn get_access_key(state: SharedState) -> String {
    state.settings.lock().unwrap().access_key.clone()
}

#[tauri::command]
pub fn set_access_key(state: SharedState, key: String) -> Result<(), String> {
    let mut s = state.settings.lock().unwrap();
    // сам ключ в лог не пишем
    if key.is_empty() {
        info!("Ключ доступа удалён");
    } else {
        info!("Ключ доступа обновлён (длина={})", key.len());
    }
    if s.access_key != key {
        s.license_profiles_migrated = false;
    }
    s.access_key = key;
    s.save(&state.settings_path).map_err(|e| {
        error!("Не удалось сохранить настройки после смены ключа доступа: {}", e);
        e
    })
}

#[tauri::command]
pub fn get_selected_profile(state: SharedState) -> Option<String> {
    state.settings.lock().unwrap().selected_config.clone()
}

#[tauri::command]
pub fn set_selected_profile(state: State<'_, Arc<AppState>>, profile: String) -> Result<(), String> {
    let mut s = state.settings.lock().unwrap();
    s.selected_config = if profile.is_empty() {
        None
    } else {
        Some(profile)
    };
    info!("Выбран профиль: {:?}", s.selected_config);
    let r = s.save(&state.settings_path).map_err(|e| {
        error!("Не удалось сохранить выбранный профиль: {}", e);
        e
    });
    drop(s);
    crate::tray::refresh_tray();
    r
}

/// Выбирает профиль из бэкенда (трей, автовыбор сервера) и сообщает об этом UI.
pub(crate) fn select_profile_internal(state: &Arc<AppState>, name: &str) {
    {
        let mut s = state.settings.lock().unwrap();
        if s.selected_config.as_deref() == Some(name) {
            return;
        }
        s.selected_config = Some(name.to_string());
        info!("Выбран профиль (из приложения): {:?}", name);
        if let Err(e) = s.save(&state.settings_path) {
            error!("Не удалось сохранить выбранный профиль: {}", e);
        }
    }
    if let Some(app) = crate::state::APP_HANDLE.get() {
        use tauri::Emitter;
        let _ = app.emit("profile-selected", name.to_string());
    }
    crate::tray::refresh_tray();
}

#[tauri::command]
pub fn get_profiles(state: State<'_, Arc<AppState>>) -> Vec<String> {
    state
        .configs
        .lock()
        .unwrap()
        .iter()
        .map(|c| c.name.clone())
        .collect()
}

#[tauri::command]
pub async fn load_configs(state: State<'_, Arc<AppState>>) -> Result<Vec<String>, String> {
    refresh_configs(state.inner()).await
}

#[tauri::command]
pub async fn get_license(state: State<'_, Arc<AppState>>, revoke: Option<String>) -> Result<serde_json::Value, String> {
    let key = state.settings.lock().unwrap().access_key.clone();
    if key.is_empty() {
        return Err("Access key is required".into());
    }
    crate::api::license_status(&key, revoke).await
}

/// Загружает профили по ключу доступа, сохраняет их в configs.json и обновляет трей.
/// При ошибке остаётся прежний (сохранённый) список.
pub(crate) async fn refresh_configs(state: &Arc<AppState>) -> Result<Vec<String>, String> {
    let _refresh = PROFILE_REFRESH.lock().await;
    let access_key = {
        let s = state.settings.lock().unwrap();
        s.access_key.clone()
    };
    if access_key.is_empty() {
        warn!("Попытка загрузить конфиги без access_key");
        return Err("accessKey не задан".into());
    }

    info!("Начата загрузка конфигов");

    let raw = match fetch_raw_configs(&access_key).await {
        Ok(v) => {
            info!("Сырые конфиги успешно загружены");
            v
        }
        Err(crate::api::FetchConfigsError::License(e)) => {
            error!("Ошибка лицензии при загрузке конфигов: {}", e);
            return Err(e);
        }
        Err(crate::api::FetchConfigsError::Transport(e)) => {
            let (docs_read, changed) = crate::olcrtc_doc::refresh_profiles_in_state(state, None).await;
            if docs_read > 0 {
                warn!(
                    "Сервер недоступен ({}); локальные olcRTC-профили обновлены из Яндекс.Документа (документов={}, изменено={})",
                    e, docs_read, changed
                );
                let names: Vec<String> = state
                    .configs
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|c| c.name.clone())
                    .collect();
                crate::tray::refresh_tray();
                return Ok(names);
            }
            error!("Ошибка загрузки конфигов: {}", e);
            return Err(e);
        }
    };

    let mut configs = match normalize_configs(raw) {
        Ok(v) => {
            info!("Конфиги успешно нормализованы, count={}", v.len());
            v
        }
        Err(e) => {
            error!("Ошибка нормализации конфигов: {}", e);
            return Err(e);
        }
    };

    if configs.is_empty() {
        return Err("No VPN profiles were returned".into());
    }
    // Только olcRTC дополнительно подтягивает актуальную комнату из Яндекс.Документа.
    crate::olcrtc_doc::enrich_configs(&mut configs).await;
    {
        let existing = state.configs.lock().unwrap().clone();
        crate::olcrtc_doc::preserve_rooms_if_missing(&mut configs, &existing);
    }
    {
        let mut settings = state.settings.lock().unwrap();
        if settings.access_key != access_key {
            return Err("The access key changed during the refresh".into());
        }
        save_configs_to_file(&state.configs_path, &configs).map_err(|error| {
            error!("Ошибка сохранения configs.json: {error}");
            error
        })?;
        settings.subscription_updated_at = crate::vpn::unix_now();
        settings.license_profiles_migrated = true;
        if let Err(error) = settings.save(&state.settings_path) {
            warn!("Не удалось сохранить время обновления подписки: {error}");
        }
    }
    *state.configs.lock().unwrap() = configs.clone();

    let names: Vec<String> = configs.into_iter().map(|c| c.name).collect();
    info!("Список конфигов обновлён");
    crate::tray::refresh_tray();
    Ok(names)
}

pub(crate) fn configs_path_from_settings(settings_path: &Path) -> PathBuf {
    settings_path.with_file_name("configs.json")
}

pub(crate) fn load_configs_from_file(path: &Path) -> Vec<ProxyConfig> {
    let Ok(data) = fs::read(path) else { return Vec::new() };
    let sealed = crate::device_license::is_sealed(&data);
    let data = if sealed {
        match crate::device_license::open(&data, b"profiles") {
            Ok(data) => data,
            Err(error) => {
                warn!("{error}");
                return Vec::new();
            }
        }
    } else {
        data
    };
    let Ok(configs) = serde_json::from_slice::<Vec<ProxyConfig>>(&data) else {
        return Vec::new();
    };
    if !sealed {
        if let Err(error) = save_configs_to_file(path, &configs) {
            warn!("Could not migrate the local profile cache: {error}");
            return Vec::new();
        }
    }
    configs
}

pub(crate) fn save_configs_to_file(path: &Path, configs: &[ProxyConfig]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_vec(configs).map_err(|e| e.to_string())?;
    let sealed = crate::device_license::seal(&json, b"profiles")?;
    crate::device_license::write_atomic(path, &sealed)
}
