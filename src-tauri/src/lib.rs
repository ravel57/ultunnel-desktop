mod api;
mod autostart;
mod browser_api;
mod browser_ext;
mod configs;
mod device_license;
mod helper;
mod i18n;
#[cfg(any(target_os = "linux", all(unix, test)))]
mod linux;
mod logging;
#[cfg(target_os = "macos")]
mod macos_smjobbless;
mod olcrtc_doc;
mod paths;
mod settings;
#[cfg(target_os = "windows")]
mod single_instance_win;
#[cfg(target_os = "windows")]
mod windows_service;
mod singbox;
mod state;
mod system_proxy;
mod tray;
mod updater;
mod vpn;

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use tauri::Manager;
use tauri::WindowEvent;
#[cfg(not(target_os = "windows"))]
use tauri_plugin_single_instance::init as single_instance_init;
use tracing::info;

use crate::configs::configs_path_from_settings;
use crate::configs::load_configs_from_file;
use crate::logging::init_file_logger;
use crate::logging::log_startup_info;
use crate::settings::LocalSettings;
use crate::singbox::diagnostics::spawn_singbox_watchdog;
use crate::singbox::process::stop_singbox_before_exit;
use crate::singbox::process::stop_singbox_sync_fallback;
use crate::state::APP_HANDLE;
use crate::state::AppState;
use crate::state::EXITING;

#[tauri::command]
fn get_platform() -> &'static str {
    std::env::consts::OS
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Windows: режим фоновой службы (`ultunnel-desktop.exe --service`), запускаемой SCM.
    // Должен перехватываться до single-instance мьютекса и инициализации Tauri/WebView2.
    #[cfg(target_os = "windows")]
    if std::env::args().any(|a| a == "--service") {
        windows_service::run_service();
        return;
    }

    // Windows: гарантированный единственный экземпляр до инициализации Tauri/WebView2.
    // Если приложение уже запущено, будим существующее окно и немедленно завершаемся.
    #[cfg(target_os = "windows")]
    let win_single_instance = match single_instance_win::WindowsSingleInstance::acquire_or_activate() {
        Some(guard) => Arc::new(guard),
        None => std::process::exit(0),
    };
    #[cfg(target_os = "windows")]
    let win_single_instance_setup = Arc::clone(&win_single_instance);

    let mut builder = tauri::Builder::default();
    // По требованиям Tauri single-instance плагин регистрируется первым.
    #[cfg(not(target_os = "windows"))]
    {
        builder = builder.plugin(single_instance_init(|app, _argv, _cwd| {
            info!("Повторный запуск приложения — показываем существующее окно");
            show_main_window(app);
        }));
    }
    builder = builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init());
    #[cfg(target_os = "macos")]
    {
        builder = builder.plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![]),
        ));
    }
    #[cfg(any(target_os ="windows", target_os = "linux"))]
    {
        builder = builder.plugin(tauri_plugin_autostart::init(
            Default::default(),
            Some(vec![]),
        ));
    }

    let app = builder
        .setup(move |app| {
            let handle = app.handle();
            // Однократный перенос настроек и профилей из старой папки `ru.ravel.ultunnel-macos`
            // до создания логгера и загрузки config.json.
            let migration_note = paths::migrate_legacy_app_data_dir(&handle);

            // Логгер поднимаем первым, чтобы в app.log попало всё, что происходит при старте
            // (в том числе загрузка настроек и конфигов).
            let log_guard = match init_file_logger(&handle) {
                Ok(guard) => {
                    info!("Логгер инициализирован");
                    if let Some(note) = migration_note {
                        info!("{}", note);
                    }
                    Some(guard)
                }
                Err(e) => {
                    eprintln!("Не удалось инициализировать app.log: {e}");
                    None
                }
            };
            let _ = APP_HANDLE.set(handle.clone());
            log_startup_info(&handle);

            #[cfg(target_os = "windows")]
            win_single_instance_setup.spawn_activation_listener(handle.clone());

            tray::create_tray(app)?;
            let app_data_dir = paths::app_data_dir(&handle)
                .expect("cannot get app data dir");
            singbox::init_clash_api_secret(&app_data_dir);
            let settings_path = app_data_dir.join("config.json");
            #[cfg(not(target_os = "windows"))]
            let _ = std::fs::remove_file(app_data_dir.join("singbox.json"));

            let settings = LocalSettings::load(&settings_path);
            i18n::set_language(&settings.language);
            autostart::sync_autostart_on_startup(&handle, settings.autostart_enabled);
            let configs_path = configs_path_from_settings(&settings_path);
            let configs = load_configs_from_file(&configs_path);
            info!(
                "Состояние загружено: профилей={}, выбран профиль={:?}, ключ доступа задан={}, режим={}, proxy_port={}, system_proxy={}, split_routing={}, socks5_inbound={}, автозапуск={}",
                configs.len(),
                settings.selected_config,
                !settings.access_key.is_empty(),
                settings.connection_mode,
                settings.effective_proxy_port(),
                settings.system_proxy,
                settings.split_routing.enabled,
                settings.socks5_inbound,
                settings.autostart_enabled
            );

            let state = Arc::new(AppState {
                settings_path,
                configs_path,
                settings: Mutex::new(settings),
                configs: Mutex::new(configs),
                running: AtomicBool::new(false),
                connected_since_ms: Mutex::new(None),
                singbox_child: Mutex::new(None),
                #[cfg(target_os = "windows")]
                singbox_job: Mutex::new(None),
                running_mode: Mutex::new(None),
                log_guard: Mutex::new(log_guard),
                singbox_log_offset: AtomicU64::new(0),
                singbox_starting: AtomicBool::new(false),
                profile_socks_ports: Mutex::new(std::collections::BTreeMap::new()),
                tunnel_proxy_port: std::sync::atomic::AtomicU16::new(0),
            });

            app.manage(state.clone());
            browser_api::spawn_browser_api(state.clone());
            spawn_singbox_watchdog(state.clone());
            vpn::spawn_background_tasks(handle.clone(), state.clone());
            updater::spawn_update_loop(handle.clone(), state.clone());
            #[cfg(unix)]
            spawn_unix_signal_handler(handle.clone());
            tray::refresh_tray();
            info!("Инициализация приложения завершена");
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if EXITING.load(Ordering::SeqCst) {
                    return;
                }
                info!("Закрытие окна перехвачено — окно скрыто, приложение работает в трее");
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_platform,
            browser_ext::list_chromium_browsers,
            browser_ext::install_chrome_extension,
            browser_ext::open_chrome_extension,
            configs::get_access_key,
            configs::get_license,
            i18n::get_system_language,
            configs::set_access_key,
            configs::get_selected_profile,
            configs::set_selected_profile,
            singbox::process::get_state,
            configs::get_profiles,
            configs::load_configs,
            singbox::process::singbox_start_platform,
            singbox::process::singbox_stop_platform,
            logging::open_logs,
            singbox::routing::get_split_routing,
            singbox::routing::set_split_routing,
            singbox::routing::list_running_apps,
            singbox::routing::get_socks5_inbound,
            singbox::routing::set_socks5_inbound,
            singbox::routing::get_profile_socks_ports,
            singbox::dns::get_dns_servers,
            singbox::dns::set_dns_servers,
            #[cfg(target_os = "macos")]
            helper::install_helper_if_needed,
            singbox::routing::list_running_processes,
            singbox::routing::get_macos_tunneled_processes,
            singbox::routing::set_macos_tunneled_processes,
            singbox::routing::set_macos_process_tunnel_enabled,
            autostart::get_autostart_status,
            autostart::set_autostart_enabled,
            singbox::stats::get_dashboard_stats,
            singbox::profile_check::check_profiles,
            singbox::profile_check::cancel_profile_measurement,
            singbox::connections::get_connections,
            singbox::connections::close_connection,
            singbox::routing_io::export_routing_settings,
            singbox::routing_io::import_routing_settings,
            vpn::vpn_connect,
            vpn::vpn_select_profile,
            vpn::vpn_disconnect,
            vpn::vpn_restart,
            vpn::get_vpn_status,
            vpn::get_app_options,
            vpn::set_app_options,
            vpn::set_profile_ranking,
            updater::get_update_state,
            updater::check_for_updates,
            updater::install_update,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application");
    app.run(move |app_handle, event| match event {
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } if !EXITING.load(Ordering::SeqCst) => {
            show_main_window(app_handle);
        }
        tauri::RunEvent::ExitRequested { api, .. } => {
            if EXITING.swap(true, Ordering::SeqCst) {
                return;
            }
            info!("Завершение приложения: останавливаем sing-box перед выходом");
            api.prevent_exit();
            let app = app_handle.clone();
            tauri::async_runtime::spawn(async move {
                stop_singbox_before_exit(&app).await;
                info!("Приложение завершает работу");
                app.exit(0);
            });
        }
        tauri::RunEvent::Exit => {
            // Страховка на случай, если выход миновал ExitRequested (например, системное
            // завершение сеанса или выход из updater): гарантированно гасим sing-box.
            stop_singbox_sync_fallback(app_handle);
            #[cfg(target_os = "windows")]
            win_single_instance.shutdown();
        }
        _ => {}
    });
}

pub(crate) fn show_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Перехватывает SIGTERM и SIGINT на macOS/Linux (выход из системы, остановка из терминала/IDE),
/// чтобы приложение завершилось штатно через `ExitRequested` и остановило `sing-box`.
#[cfg(unix)]
fn spawn_unix_signal_handler(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        let mut sigint = signal(SignalKind::interrupt()).ok();

        let wait_term = async {
            if let Some(ref mut s) = sigterm {
                s.recv().await;
            } else {
                std::future::pending::<()>().await;
            }
        };
        let wait_int = async {
            if let Some(ref mut s) = sigint {
                s.recv().await;
            } else {
                std::future::pending::<()>().await;
            }
        };

        tokio::select! {
            _ = wait_term => info!("Получен сигнал SIGTERM — штатное завершение приложения"),
            _ = wait_int => info!("Получен сигнал SIGINT — штатное завершение приложения"),
        }
        app.exit(0);
    });
}
