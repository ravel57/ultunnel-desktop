//! Подключение и отключение VPN поверх запуска ядра: автопереподключение, автовыбор
//! лучшего сервера, проверка здоровья соединения, уведомления, подключение при запуске
//! и фоновое обновление подписки.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use serde::Serialize;
use tauri::AppHandle;
use tauri::Emitter;
use tauri::Manager;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use tauri_plugin_notification::NotificationExt;
use tracing::error;
use tracing::info;
use tracing::warn;

use crate::api::ProxyConfig;
use crate::configs::refresh_configs;
use crate::configs::select_profile_internal;
use crate::settings::AppOptions;
use crate::settings::LocalSettings;
use crate::singbox::clash_api_secret;
use crate::singbox::clash_api_url;
use crate::singbox::diagnostics::first_line;
use crate::singbox::diagnostics::singbox_pids;
use crate::singbox::process::singbox_start_platform;
use crate::singbox::process::singbox_stop_platform;
use crate::singbox::process::start_with_recovery_probe;
use crate::singbox::profile_check::PROFILE_CHECKING;
use crate::singbox::speed_test;
use crate::state::APP_HANDLE;
use crate::state::AppState;
use crate::state::EXITING;
use crate::state::SharedState;

/// Пользователь хочет, чтобы VPN был включён: только тогда работает автопереподключение.
pub(crate) static USER_WANTS_RUNNING: AtomicBool = AtomicBool::new(false);
/// Идёт цикл автопереподключения.
pub(crate) static RECONNECTING: AtomicBool = AtomicBool::new(false);
/// Запланировано или выполняется автоподключение при старте приложения.
static LAUNCH_CONNECTING: AtomicBool = AtomicBool::new(false);

/// Теги (proxy, direct) текущего конфига для проверки здоровья соединения.
static HEALTH_TAGS: Mutex<(Option<String>, Option<String>)> = Mutex::new((None, None));

const MAX_CONNECT_CANDIDATES: usize = 3;
const RECONNECT_DELAYS_SECS: [u64; 6] = [2, 5, 10, 20, 30, 60];
const HEALTH_URL: &str = "https://www.gstatic.com/generate_204";

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn set_health_tags(proxy: Option<String>, direct: Option<String>) {
    *HEALTH_TAGS.lock().unwrap() = (proxy, direct);
}

fn app_state(app: &AppHandle) -> Arc<AppState> {
    app.state::<Arc<AppState>>().inner().clone()
}

// ---------------------------------------------------------------------------
// Статус и уведомления
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VpnStatus {
    pub running: bool,
    pub connected_since_ms: Option<u64>,
    pub reconnecting: bool,
    pub starting: bool,
    pub profile: Option<String>,
    /// Ошибка или пояснение (например, причина переподключения).
    pub message: Option<String>,
}

pub(crate) fn current_status(state: &AppState, message: Option<String>) -> VpnStatus {
    let (running, connected_since_ms) = state.connection_state();
    let starting = !running
        && (state.singbox_starting.load(Ordering::SeqCst)
            || LAUNCH_CONNECTING.load(Ordering::SeqCst));
    VpnStatus {
        running,
        connected_since_ms,
        reconnecting: RECONNECTING.load(Ordering::SeqCst),
        starting,
        profile: state.settings.lock().unwrap().selected_config.clone(),
        message,
    }
}

/// Сообщает UI и трею текущее состояние VPN.
pub(crate) fn emit_status(app: &AppHandle, message: Option<String>) {
    let status = current_status(&app_state(app), message);
    let _ = app.emit("vpn-status", status);
    crate::tray::refresh_tray();
}

fn window_in_focus(app: &AppHandle) -> bool {
    app.get_webview_window("main")
        .map(|w| w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false))
        .unwrap_or(false)
}

/// Системное уведомление (если включены в настройках).
pub(crate) fn notify(app: &AppHandle, title: &str, body: &str) {
    if !app_state(app).settings.lock().unwrap().notifications_enabled {
        return;
    }
    if let Err(e) = app.notification().builder().title(title).body(body).show() {
        warn!("Не удалось показать уведомление {:?}: {}", title, e);
    }
}

/// Откуда пришла команда подключения: от окна приложения уведомлять не нужно.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    Ui,
    Tray,
    Launch,
}

fn notify_user_action(app: &AppHandle, origin: Origin, title: &str, body: &str) {
    if origin != Origin::Ui && !window_in_focus(app) {
        notify(app, title, body);
    }
}

// ---------------------------------------------------------------------------
// Выбор сервера
// ---------------------------------------------------------------------------

/// Профили, которые пробуем при подключении, по порядку. Без автовыбора — только
/// выбранный; с автовыбором — лучшие по последней проверке, затем выбранный.
pub(crate) fn connect_candidates(settings: &LocalSettings, configs: &[ProxyConfig]) -> Vec<String> {
    let names: HashSet<&str> = configs.iter().map(|c| c.name.as_str()).collect();
    if !settings.auto_best_server {
        return settings.selected_config.iter().cloned().collect();
    }
    let mut out: Vec<String> = Vec::new();
    let mut push = |n: &str| {
        if names.contains(n) && !out.iter().any(|x| x == n) {
            out.push(n.to_string());
        }
    };
    for n in &settings.profile_ranking {
        push(n);
    }
    if let Some(sel) = &settings.selected_config {
        push(sel);
    }
    if out.is_empty() {
        if let Some(first) = configs.first() {
            out.push(first.name.clone());
        }
    }
    out
}

/// Следующий профиль: сначала рейтинг, затем остальные сохранённые профили.
pub(crate) fn next_ranked(settings: &LocalSettings, configs: &[ProxyConfig], tried: &[String]) -> Option<String> {
    let names: HashSet<&str> = configs.iter().map(|c| c.name.as_str()).collect();
    settings
        .profile_ranking
        .iter()
        .chain(configs.iter().map(|config| &config.name))
        .find(|name| names.contains(name.as_str()) && !tried.contains(name))
        .cloned()
}

fn snapshot(state: &AppState) -> (LocalSettings, Vec<ProxyConfig>) {
    let s = state.settings.lock().unwrap().clone();
    let c = state.configs.lock().unwrap().clone();
    (s, c)
}

async fn stop_core_if_alive(app: &AppHandle) {
    let state = app_state(app);
    if state.running.load(Ordering::Relaxed) || !singbox_pids().is_empty() {
        if let Err(e) = singbox_stop_platform(app.clone(), app.state()).await {
            warn!("Не удалось остановить ядро перед повторным запуском: {}", e);
        }
    }
}

// ---------------------------------------------------------------------------
// Подключение / отключение
// ---------------------------------------------------------------------------

pub(crate) async fn connect(app: &AppHandle, origin: Origin) -> Result<String, String> {
    let state = app_state(app);
    if PROFILE_CHECKING.load(Ordering::SeqCst) {
        return Err(crate::i18n::tr("Идёт проверка серверов, подождите", "Server check is in progress, please wait").into());
    }
    if state.singbox_starting.load(Ordering::SeqCst) {
        return Err(crate::i18n::tr("Запуск VPN уже выполняется, подождите", "VPN is already starting, please wait").into());
    }

    let (settings, configs) = snapshot(&state);
    let candidates = connect_candidates(&settings, &configs);
    if candidates.is_empty() {
        return Err(crate::i18n::tr("Не выбран профиль", "No profile selected").into());
    }
    USER_WANTS_RUNNING.store(true, Ordering::SeqCst);
    info!(
        "Подключение VPN ({:?}): кандидаты {:?}, автовыбор={}",
        origin, candidates, settings.auto_best_server
    );

    let mut last_err = String::new();
    for (i, name) in candidates.iter().take(MAX_CONNECT_CANDIDATES).enumerate() {
        if !USER_WANTS_RUNNING.load(Ordering::SeqCst) {
            return Err(crate::i18n::tr("Подключение отменено", "Connection cancelled").into());
        }
        if settings.auto_best_server {
            select_profile_internal(&state, name);
        }
        if i > 0 {
            stop_core_if_alive(app).await;
        }
        match singbox_start_platform(app.clone(), app.state()).await {
            Ok(()) => {
                if !USER_WANTS_RUNNING.load(Ordering::SeqCst) {
                    // пользователь нажал «Отключить», пока шёл запуск
                    stop_core_if_alive(app).await;
                    emit_status(app, None);
                    return Err(crate::i18n::tr("Подключение отменено", "Connection cancelled").into());
                }
                emit_status(app, None);
                if i > 0 {
                    notify(
                        app,
                        crate::i18n::tr("Выбран другой сервер", "Switched server"),
                        &if crate::i18n::is_ru() {
                            format!("Подключено к «{name}»: предыдущие серверы не ответили")
                        } else {
                            format!("Connected to \"{name}\": previous servers did not respond")
                        },
                    );
                } else {
                    notify_user_action(
                        app,
                        origin,
                        crate::i18n::tr("VPN подключён", "VPN connected"),
                        &if crate::i18n::is_ru() {
                            format!("Сервер: {name}")
                        } else {
                            format!("Server: {name}")
                        },
                    );
                }
                return Ok(name.clone());
            }
            Err(e) => {
                warn!("Подключение к профилю {:?} не удалось: {}", name, first_line(&e));
                last_err = e;
                if !settings.auto_best_server {
                    break;
                }
            }
        }
    }

    USER_WANTS_RUNNING.store(false, Ordering::SeqCst);
    emit_status(app, Some(last_err.clone()));
    notify_user_action(app, origin, crate::i18n::tr("Не удалось подключиться", "Failed to connect"), first_line(&last_err));
    Err(last_err)
}

pub(crate) async fn disconnect(app: &AppHandle, origin: Origin) -> Result<(), String> {
    USER_WANTS_RUNNING.store(false, Ordering::SeqCst);
    let r = singbox_stop_platform(app.clone(), app.state()).await;
    emit_status(app, r.as_ref().err().cloned());
    if r.is_ok() {
        notify_user_action(app, origin, crate::i18n::tr("VPN отключён", "VPN disconnected"), crate::i18n::tr("Трафик идёт напрямую", "Traffic goes direct"));
    }
    r
}

/// Перезапуск ядра с тем же профилем — чтобы применить изменённые настройки.
pub(crate) async fn restart(app: &AppHandle) -> Result<(), String> {
    let state = app_state(app);
    if !state.running.load(Ordering::Relaxed) {
        return Ok(());
    }
    let _ = singbox_stop_platform(app.clone(), app.state()).await;
    let r = singbox_start_platform(app.clone(), app.state()).await;
    if r.is_err() {
        USER_WANTS_RUNNING.store(false, Ordering::SeqCst);
    }
    emit_status(app, r.as_ref().err().cloned());
    r
}

#[tauri::command]
pub async fn vpn_connect(app: AppHandle) -> Result<String, String> {
    connect(&app, Origin::Ui).await
}

#[tauri::command]
pub async fn vpn_disconnect(app: AppHandle) -> Result<(), String> {
    disconnect(&app, Origin::Ui).await
}

#[tauri::command]
pub async fn vpn_restart(app: AppHandle) -> Result<(), String> {
    restart(&app).await
}

#[tauri::command]
pub async fn vpn_select_profile(app: AppHandle, profile: String) -> Result<bool, String> {
    static SELECTING_PROFILE: AtomicBool = AtomicBool::new(false);
    if SELECTING_PROFILE.swap(true, Ordering::SeqCst) {
        return Ok(false);
    }
    let _selecting = ResetOnDrop(&SELECTING_PROFILE);
    let state = app_state(&app);
    let busy = || {
        RECONNECTING.load(Ordering::SeqCst)
            || PROFILE_CHECKING.load(Ordering::SeqCst)
            || state.singbox_starting.load(Ordering::SeqCst)
    };
    if busy() {
        return Err(crate::i18n::tr("Дождитесь окончания подключения или проверки профилей", "Wait for connection or profile check to finish").into());
    }
    if state.settings.lock().unwrap().selected_config.as_deref() == Some(profile.as_str()) {
        return Ok(true);
    }
    if state.running.load(Ordering::Relaxed) {
        let dialog = app
            .dialog()
            .message(if crate::i18n::is_ru() {
                format!("VPN переподключится с профилем «{profile}».")
            } else {
                format!("VPN will reconnect with profile \"{profile}\".")
            })
            .title(crate::i18n::tr("Сменить профиль VPN?", "Switch VPN profile?"))
            .buttons(MessageDialogButtons::YesNo);
        let confirmed = tauri::async_runtime::spawn_blocking(move || dialog.blocking_show())
            .await
            .map_err(|error| error.to_string())?;
        if !confirmed {
            return Ok(false);
        }
    }
    if busy() {
        return Err(crate::i18n::tr("Дождитесь окончания подключения или проверки профилей", "Wait for connection or profile check to finish").into());
    }
    if !state.configs.lock().unwrap().iter().any(|config| config.name == profile) {
        return Err(crate::i18n::tr("Профиль больше недоступен", "Profile is no longer available").into());
    }
    let auto_best = state.settings.lock().unwrap().auto_best_server;
    if auto_best {
        set_auto_best_internal(&state, false);
    }
    select_profile_internal(&state, &profile);
    restart(&app).await?;
    Ok(true)
}

#[tauri::command]
pub fn get_vpn_status(state: SharedState) -> VpnStatus {
    current_status(&state, None)
}

#[tauri::command]
pub fn get_app_options(state: SharedState) -> AppOptions {
    state.settings.lock().unwrap().app_options()
}

#[tauri::command]
pub fn set_app_options(state: SharedState, options: AppOptions) -> Result<(), String> {
    {
        let mut s = state.settings.lock().unwrap();
        s.apply_app_options(&options);
        crate::i18n::set_language(&s.language);
        info!("Изменены настройки приложения: {:?}", s.app_options());
        s.save(&state.settings_path)?;
    }
    crate::tray::refresh_tray();
    Ok(())
}

/// Включает/выключает автовыбор сервера из бэкенда (трей) и сообщает об этом UI.
pub(crate) fn set_auto_best_internal(state: &AppState, enabled: bool) {
    let options = {
        let mut s = state.settings.lock().unwrap();
        s.auto_best_server = enabled;
        if let Err(e) = s.save(&state.settings_path) {
            error!("Не удалось сохранить настройку автовыбора сервера: {}", e);
        }
        s.app_options()
    };
    info!("Автовыбор сервера: {}", enabled);
    if let Some(app) = APP_HANDLE.get() {
        let _ = app.emit("app-options-changed", options);
    }
    crate::tray::refresh_tray();
}

/// UI присылает профили с результатом проверки, от лучшего к худшему.
#[tauri::command]
pub fn set_profile_ranking(state: SharedState, names: Vec<String>) -> Result<(), String> {
    let mut s = state.settings.lock().unwrap();
    if s.profile_ranking == names {
        return Ok(());
    }
    s.profile_ranking = names;
    s.save(&state.settings_path)
}

// ---------------------------------------------------------------------------
// Автопереподключение
// ---------------------------------------------------------------------------

struct ResetOnDrop(&'static AtomicBool);

impl Drop for ResetOnDrop {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Ядро упало само (watchdog не видит процесса).
pub(crate) fn on_core_crashed(message: String) {
    let Some(app) = APP_HANDLE.get() else {
        return;
    };
    let auto = app_state(app).settings.lock().unwrap().auto_reconnect;
    if auto && USER_WANTS_RUNNING.load(Ordering::SeqCst) {
        trigger_reconnect(crate::i18n::tr("Ядро VPN неожиданно остановилось", "VPN core stopped unexpectedly").into(), false);
    } else {
        crate::system_proxy::disable(app);
        app_state(app).set_running_mode(None);
        USER_WANTS_RUNNING.store(false, Ordering::SeqCst);
        emit_status(app, Some(message.clone()));
        notify(app, crate::i18n::tr("VPN отключён", "VPN disconnected"), first_line(&message));
    }
}

/// Запускает цикл переподключения (если он ещё не идёт). `switch_server` — текущий
/// сервер признан нерабочим: при автовыборе сразу берём следующий по рейтингу.
pub(crate) fn trigger_reconnect(reason: String, switch_server: bool) {
    if RECONNECTING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let Some(app) = APP_HANDLE.get().cloned() else {
        RECONNECTING.store(false, Ordering::SeqCst);
        return;
    };
    tauri::async_runtime::spawn(async move {
        reconnect_loop(app, reason, switch_server).await;
    });
}

async fn reconnect_loop(app: AppHandle, reason: String, switch_server: bool) {
    let _guard = ResetOnDrop(&RECONNECTING);
    let state = app_state(&app);
    warn!("Автопереподключение: {}", reason);
    emit_status(&app, Some(if crate::i18n::is_ru() {
        format!("{reason}. Переподключение…")
    } else {
        format!("{reason}. Reconnecting…")
    }));
    notify(
        &app,
        crate::i18n::tr("Соединение потеряно", "Connection lost"),
        &if crate::i18n::is_ru() {
            format!("{reason}. Переподключаемся…")
        } else {
            format!("{reason}. Reconnecting…")
        },
    );

    let original = state.settings.lock().unwrap().selected_config.clone();
    let mut tried: Vec<String> = original.iter().cloned().collect();
    let mut last_err = reason.clone();

    for (attempt, delay) in RECONNECT_DELAYS_SECS.iter().enumerate() {
        tokio::time::sleep(Duration::from_secs(*delay)).await;
        if EXITING.load(Ordering::SeqCst) {
            return;
        }
        if !USER_WANTS_RUNNING.load(Ordering::SeqCst) {
            info!("Автопереподключение прекращено: VPN отключён пользователем");
            drop(_guard);
            emit_status(&app, None);
            return;
        }
        if state.singbox_starting.load(Ordering::SeqCst) {
            continue;
        }

        let (settings, configs) = snapshot(&state);
        let selecting_replacement = settings.auto_best_server && (switch_server || attempt >= 1);
        if selecting_replacement {
            let next = next_ranked(&settings, &configs, &tried).or_else(|| {
                // все серверы из рейтинга уже пробовали — начинаем круг заново
                tried.clear();
                next_ranked(&settings, &configs, &tried)
            });
            if let Some(next) = next {
                info!("Автопереподключение: переключаемся на сервер {:?}", next);
                tried.push(next.clone());
                select_profile_internal(&state, &next);
            }
        }

        stop_core_if_alive(&app).await;
        info!("Автопереподключение: попытка {}/{}", attempt + 1, RECONNECT_DELAYS_SECS.len());
        let selected = state.settings.lock().unwrap().selected_config.clone();
        let replacement = selected.as_ref().filter(|name| selecting_replacement || Some(*name) != original.as_ref())
            .and_then(|name| configs.iter().find(|config| &config.name == name));
        match try_reconnect_profile(&app, replacement).await {
            Ok(()) => {
                if !USER_WANTS_RUNNING.load(Ordering::SeqCst) {
                    stop_core_if_alive(&app).await;
                    drop(_guard);
                    emit_status(&app, None);
                    return;
                }
                let profile = state.settings.lock().unwrap().selected_config.clone().unwrap_or_default();
                info!("Автопереподключение удалось (профиль {:?})", profile);
                drop(_guard);
                emit_status(&app, None);
                notify(
                    &app,
                    crate::i18n::tr("Соединение восстановлено", "Connection restored"),
                    &if crate::i18n::is_ru() {
                        format!("Сервер: {profile}")
                    } else {
                        format!("Server: {profile}")
                    },
                );
                return;
            }
            Err(e) => {
                stop_core_if_alive(&app).await;
                warn!("Автопереподключение: попытка {} не удалась: {}", attempt + 1, first_line(&e));
                last_err = e;
            }
        }
    }

    USER_WANTS_RUNNING.store(false, Ordering::SeqCst);
    crate::system_proxy::disable(&app);
    state.set_running_mode(None);
    drop(_guard);
    let msg = if crate::i18n::is_ru() {
        format!("Не удалось переподключиться: {}", first_line(&last_err))
    } else {
        format!("Failed to reconnect: {}", first_line(&last_err))
    };
    error!("{}", msg);
    emit_status(&app, Some(msg.clone()));
    notify(&app, crate::i18n::tr("VPN отключён", "VPN disconnected"), &msg);
}

async fn try_reconnect_profile(app: &AppHandle, replacement: Option<&ProxyConfig>) -> Result<(), String> {
    let Some(profile) = replacement else {
        return singbox_start_platform(app.clone(), app.state()).await;
    };
    let sni = speed_test::profile_sni(&profile.config).or_else(|| {
        let state = app_state(app);
        let configs = state.configs.lock().unwrap();
        speed_test::sibling_snis(configs.iter().map(|config| (config.name.as_str(), speed_test::profile_sni(&config.config))))
            .remove(&speed_test::server_key(&profile.name))
    });
    let endpoint = speed_test::resolve_profile_session_endpoint(
        profile.speedtest_base_url.as_deref(), profile.subscription_url.as_deref(), sni.as_deref(),
    )?;
    let port = {
        let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).map_err(|error| error.to_string())?;
        listener.local_addr().map_err(|error| error.to_string())?.port()
    };
    start_with_recovery_probe(app.clone(), app.state(), Some(port)).await?;
    let speed = tauri::async_runtime::spawn_blocking(move || {
        speed_test::recovery_download(port, &endpoint, || !USER_WANTS_RUNNING.load(Ordering::SeqCst))
    }).await.map_err(|error| error.to_string()).and_then(|result| result);
    // Убираем временный входящий порт и при успехе, и при отказе.
    stop_core_if_alive(app).await;
    let speed = speed?;
    info!("Автопереподключение: скорость загрузки {speed:.2} Мбит/с");
    if speed < 1.0 {
        return Err(if crate::i18n::is_ru() {
            format!("Скорость загрузки {speed:.2} Мбит/с ниже 1 Мбит/с")
        } else {
            format!("Download speed {speed:.2} Mbps is below 1 Mbps")
        });
    }
    if !USER_WANTS_RUNNING.load(Ordering::SeqCst) {
        return Err(crate::i18n::tr("Переподключение отменено", "Reconnection cancelled").into());
    }
    singbox_start_platform(app.clone(), app.state()).await
}

// ---------------------------------------------------------------------------
// Проверка здоровья соединения (вызывается из watchdog-потока)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Health {
    Ok,
    /// Сервер не отвечает, а напрямую сеть есть.
    ProxyDown,
    /// Нет сети вообще — переподключение не поможет.
    Offline,
    /// Проверить нельзя (нет тега, API недоступно).
    Unknown,
}

/// Some(true/false) — ответ outbound'а; None — проверка невозможна (тег не найден и т.п.).
fn outbound_delay_ok(client: &reqwest::blocking::Client, tag: &str) -> Option<bool> {
    let mut url = reqwest::Url::parse(&clash_api_url("/proxies")).ok()?;
    url.path_segments_mut().ok()?.push(tag).push("delay");
    url.query_pairs_mut()
        .append_pair("timeout", "5000")
        .append_pair("url", HEALTH_URL);
    match client.get(url).bearer_auth(clash_api_secret()).send() {
        Ok(r) if r.status().is_success() => Some(true),
        Ok(r) if r.status() == reqwest::StatusCode::NOT_FOUND => None,
        Ok(_) => Some(false),
        Err(_) => None,
    }
}

pub(crate) fn check_health(client: &reqwest::blocking::Client) -> Health {
    let (proxy, direct) = HEALTH_TAGS.lock().unwrap().clone();
    let Some(proxy) = proxy else {
        return Health::Unknown;
    };
    match outbound_delay_ok(client, &proxy) {
        None => Health::Unknown,
        Some(true) => Health::Ok,
        Some(false) => match direct.map(|d| outbound_delay_ok(client, &d)) {
            Some(Some(false)) => Health::Offline,
            Some(Some(true)) | None => Health::ProxyDown,
            // Запрос к Clash API на проверку direct не удался — не запускаем ложный реконнект
            Some(None) => Health::Unknown,
        },
    }
}

/// Сервер долго не отвечает при живом ядре.
pub(crate) fn on_proxy_down() {
    let Some(app) = APP_HANDLE.get() else {
        return;
    };
    if !USER_WANTS_RUNNING.load(Ordering::SeqCst) || RECONNECTING.load(Ordering::SeqCst) {
        return;
    }
    let auto = app_state(app).settings.lock().unwrap().auto_reconnect;
    if auto {
        trigger_reconnect(crate::i18n::tr("Сервер перестал отвечать", "Server stopped responding").into(), true);
    } else {
        notify(
            app,
            crate::i18n::tr("Сервер не отвечает", "Server not responding"),
            crate::i18n::tr("Проверьте соединение или выберите другой сервер", "Check your connection or select another server"),
        );
    }
}

// ---------------------------------------------------------------------------
// Фоновые задачи
// ---------------------------------------------------------------------------

pub(crate) fn spawn_background_tasks(app: AppHandle, state: Arc<AppState>) {
    // Windows: после перезапуска приложения ядро могло остаться запущенным.
    #[cfg(target_os = "windows")]
    {
        if crate::singbox::process::is_singbox_running_windows() {
            info!("sing-box уже запущен при старте приложения — считаем VPN включённым");
            state.set_running(true);
            USER_WANTS_RUNNING.store(true, Ordering::SeqCst);
            let mut detected_mode = "tun";
            if let Ok(dir) = crate::paths::app_data_dir(&app) {
                let current = std::fs::read(dir.join("singbox-state.bin")).ok()
                    .and_then(|bytes| crate::device_license::open(&bytes, b"running-profile").ok());
                let legacy_path = dir.join("singbox.json");
                let data = current.or_else(|| std::fs::read(&legacy_path).ok());
                if let Some(data) = data {
                    if let Ok(sealed) = crate::device_license::seal(&data, b"running-profile") {
                        if std::fs::write(dir.join("singbox-state.bin"), sealed).is_ok() {
                            let _ = std::fs::remove_file(legacy_path);
                        }
                    }
                    if let Ok(cfg) = serde_json::from_slice::<serde_json::Value>(&data) {
                        if let Some(port) = crate::singbox::parse_clash_api_port_from_config(&cfg) {
                            crate::singbox::set_clash_api_port(port);
                        }
                        let has_tun = cfg
                            .get("inbounds")
                            .and_then(|v| v.as_array())
                            .map(|a| a.iter().any(|ib| ib.get("type").and_then(|t| t.as_str()) == Some("tun")))
                            .unwrap_or(false);
                        if !has_tun {
                            detected_mode = "proxy";
                        }
                        let (proxy_tag, direct_tag) = crate::singbox::routing::health_check_tags(&cfg);
                        set_health_tags(proxy_tag, direct_tag);
                    }
                }
            }
            state.set_running_mode(Some(detected_mode));
        } else if let Ok(dir) = crate::paths::app_data_dir(&app) {
            let _ = std::fs::remove_file(dir.join("singbox.json"));
        }
    }

    // Если ядро сейчас не запущено, восстанавливаем системный прокси,
    // если он остался включённым после аварийного завершения прошлого сеанса.
    if !state.running.load(Ordering::Relaxed) {
        crate::system_proxy::restore_stale_if_needed(&app);
    }

    // скачанное в прошлый раз обновление ставим до подключения VPN
    if crate::updater::on_startup(&app, &state) {
        return;
    }

    // после установки обновления возвращаем VPN, если он был включён
    let (connect_on_launch, resume) = {
        let mut s = state.settings.lock().unwrap();
        let resume = std::mem::take(&mut s.resume_vpn_after_update);
        if resume {
            let _ = s.save(&state.settings_path);
        }
        (s.connect_on_launch, resume)
    };
    if connect_on_launch || resume {
        let (s, c) = snapshot(&state);
        if !state.running.load(Ordering::Relaxed) && !connect_candidates(&s, &c).is_empty() {
            LAUNCH_CONNECTING.store(true, Ordering::SeqCst);
            emit_status(&app, None);
            let app = app.clone();
            let state = state.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                if !state.running.load(Ordering::Relaxed) {
                    info!("Подключение при запуске приложения (после обновления: {})", resume);
                    if let Err(e) = connect(&app, Origin::Launch).await {
                        warn!("Подключение при запуске не удалось: {}", first_line(&e));
                    }
                }
                LAUNCH_CONNECTING.store(false, Ordering::SeqCst);
                emit_status(&app, None);
            });
        }
    }

    spawn_subscription_updater(app, state);
}

fn spawn_subscription_updater(app: AppHandle, state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        let already_migrated = state.settings.lock().unwrap().license_profiles_migrated;
        if already_migrated {
            tokio::time::sleep(Duration::from_secs(120)).await;
        }
        let mut retry_at = 0u64;
        loop {
            if EXITING.load(Ordering::SeqCst) {
                return;
            }
            let (enabled, hours, updated_at, has_key, migrated) = {
                let s = state.settings.lock().unwrap();
                (
                    s.subscription_auto_update,
                    s.subscription_update_hours.max(1) as u64,
                    s.subscription_updated_at,
                    !s.access_key.trim().is_empty(),
                    s.license_profiles_migrated,
                )
            };
            let now = unix_now();
            let due = enabled && now.saturating_sub(updated_at) >= hours * 3600;
            if has_key && now >= retry_at && (!migrated || due) {
                info!("Фоновое обновление подписки (интервал {} ч)", hours);
                match refresh_configs(&state).await {
                    Ok(names) => {
                        retry_at = 0;
                        let _ = app.emit("profiles-updated", names);
                    }
                    Err(e) => {
                        warn!("Фоновое обновление подписки не удалось, повтор через 30 мин: {}", e);
                        retry_at = now + 30 * 60;
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(5 * 60)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cfgs(names: &[&str]) -> Vec<ProxyConfig> {
        names
            .iter()
            .map(|n| ProxyConfig {
                name: n.to_string(),
                subscription_url: None,
                speedtest_base_url: None,
                olcrtc_doc_url: None,
                config: json!({}),
            })
            .collect()
    }

    #[test]
    fn manual_mode_uses_only_selected() {
        let mut s = LocalSettings::default();
        s.selected_config = Some("B".into());
        s.profile_ranking = vec!["A".into()];
        assert_eq!(connect_candidates(&s, &cfgs(&["A", "B"])), vec!["B".to_string()]);
        s.selected_config = None;
        assert!(connect_candidates(&s, &cfgs(&["A", "B"])).is_empty());
    }

    #[test]
    fn auto_mode_prefers_ranking_then_selected_and_skips_unknown() {
        let mut s = LocalSettings::default();
        s.auto_best_server = true;
        s.selected_config = Some("C".into());
        s.profile_ranking = vec!["gone".into(), "B".into(), "A".into(), "B".into()];
        assert_eq!(
            connect_candidates(&s, &cfgs(&["A", "B", "C"])),
            vec!["B".to_string(), "A".to_string(), "C".to_string()]
        );
        // без рейтинга и выбора — первый профиль
        s.selected_config = None;
        s.profile_ranking.clear();
        assert_eq!(connect_candidates(&s, &cfgs(&["X", "Y"])), vec!["X".to_string()]);
    }

    #[test]
    fn next_ranked_skips_tried() {
        let mut s = LocalSettings::default();
        s.profile_ranking = vec!["A".into(), "B".into(), "C".into()];
        let c = cfgs(&["A", "B", "C"]);
        assert_eq!(next_ranked(&s, &c, &["A".into()]), Some("B".into()));
        assert_eq!(next_ranked(&s, &c, &["A".into(), "B".into(), "C".into()]), None);
        let c = cfgs(&["D", "B"]);
        assert_eq!(next_ranked(&s, &c, &[]), Some("B".into()));
        assert_eq!(next_ranked(&s, &c, &["B".into()]), Some("D".into()));
    }
}
