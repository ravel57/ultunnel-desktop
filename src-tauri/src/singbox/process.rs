//! Запуск и остановка процесса sing-box на каждой платформе, ожидание Clash API.

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(target_os = "macos")]
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
#[cfg(target_os = "windows")]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use serde::Deserialize;
use tauri::AppHandle;
use tauri::Manager;
use tracing::error;
use tracing::info;
use tracing::warn;

#[cfg(target_os = "macos")]
use crate::helper::HELPER_LABEL;
#[cfg(target_os = "macos")]
use crate::helper::install_helper_if_needed;
#[cfg(target_os = "macos")]
use crate::helper::install_privileged_helper;
#[cfg(target_os = "macos")]
use crate::macos_smjobbless;
use crate::singbox::clash_api_addr;
use crate::singbox::clash_api_client;
use crate::singbox::clash_api_secret;
use crate::singbox::clash_api_url;
#[cfg(windows)]
use crate::singbox::CREATE_NO_WINDOW;
use crate::singbox::config::write_singbox_config;
use crate::singbox::diagnostics::begin_singbox_run;
use crate::singbox::diagnostics::describe_singbox_failure;
#[cfg(target_os = "macos")]
use crate::singbox::diagnostics::first_line;
use crate::singbox::diagnostics::singbox_extra_args;
use crate::singbox::singbox_exe_path;
use crate::state::AppState;
use crate::state::SharedState;

#[tauri::command]
pub fn get_state(state: SharedState) -> bool {
    #[cfg(target_os = "windows")]
    {
        return is_singbox_running_windows();
    }
    #[cfg(not(target_os = "windows"))]
    {
        state.running.load(Ordering::Relaxed)
    }
}

// #[tauri::command]
pub async fn singbox_start_root(
    config_path: String,
    args: Option<Vec<String>>,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        install_privileged_helper().map_err(|e| {
            error!("Запуск sing-box невозможен: helper недоступен: {}", e);
            e.to_string()
        })?;
        // 2) вычисляем путь до sing-box рядом с текущим exe
        // /Applications/ultunnel-desktop.app/Contents/MacOS/ultunnel-desktop
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let macos_dir = exe.parent().ok_or("Cannot get Contents/MacOS dir")?;
        let singbox_path = macos_dir.join("sing-box");

        if !singbox_path.exists() {
            let msg = format!("sing-box not found at: {}", singbox_path.display());
            error!("{}", msg);
            return Err(msg);
        }

        let cfg = PathBuf::from(config_path);
        if !cfg.exists() {
            let msg = format!("config not found at: {}", cfg.display());
            error!("{}", msg);
            return Err(msg);
        }

        let args_vec = args.unwrap_or_default();

        info!(
            "Запуск sing-box через привилегированный helper: bin={}, config={}, extra_args={:?}",
            singbox_path.display(),
            cfg.display(),
            args_vec
        );
        let started = Instant::now();
        macos_smjobbless::helper_start_singbox(HELPER_LABEL, &singbox_path, &cfg, &args_vec)
            .map_err(|e| {
                error!("Helper не смог запустить sing-box: {}", e);
                e
            })?;
        info!(
            "Helper принял запуск sing-box за {} мс",
            started.elapsed().as_millis()
        );
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("not supported on non-macOS".to_string())
    }
}

/// Направляет системный DNS macOS в TUN на время работы VPN. Без этого DNS часто
/// остаётся на роутере (192.168.x.x): запросы к нему идут мимо TUN по маршруту
/// локальной сети, и блокировки роутера/провайдера (NXDOMAIN) ломают сайты при
/// работающем туннеле. Прежний DNS helper сохраняет и возвращает при остановке
/// sing-box (stopSingBox) или при своём старте после сбоя. Ошибка не мешает VPN.
#[cfg(target_os = "macos")]
fn set_system_dns_to_tun(cfg_path: &std::path::Path) {
    let cfg: serde_json::Value = match std::fs::read_to_string(cfg_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
    {
        Some(v) => v,
        None => {
            warn!("Системный DNS не изменён: не удалось прочитать конфиг {}", cfg_path.display());
            return;
        }
    };
    let Some(dns) = crate::singbox::routing::tun_dns_address(&cfg) else {
        info!("Системный DNS не изменён: в конфиге нет TUN с IPv4-адресом");
        return;
    };
    match macos_smjobbless::helper_set_system_dns(HELPER_LABEL, &[dns.clone()]) {
        Ok(()) => info!("Системный DNS направлен в TUN: {}", dns),
        Err(e) => warn!("Не удалось направить системный DNS в TUN ({}): {}", dns, e),
    }
}

// #[tauri::command]
pub(crate) async fn singbox_stop_root(app: AppHandle) -> Result<(), String> {
    #[cfg(not(target_os = "macos"))]
    {
        return Err("macOS only".into());
    }

    #[cfg(target_os = "macos")]
    {
        info!("Остановка sing-box через привилегированный helper");
        install_helper_if_needed().map_err(|e| {
            error!("Остановка sing-box: helper недоступен: {}", e);
            e
        })?;
        let _ = install_helper_if_needed();
        macos_smjobbless::helper_stop_singbox(HELPER_LABEL).map_err(|e| {
            error!("Helper не смог остановить sing-box: {}", e);
            e
        })?;
        info!("Helper остановил sing-box, добиваем возможные оставшиеся процессы (pkill/killall)");
        let _ = Command::new("/usr/bin/pkill")
            .args(["-x", "sing-box"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = Command::new("/usr/bin/killall")
            .args(["sing-box"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = Command::new("/usr/bin/pkill")
            .args(["-f", "sing-box"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        // pkill выше работает от пользователя и не может завершить sing-box, запущенный от root
        // прежним helper'ом; добиваем такой процесс через helper.
        stop_stale_singbox_macos().await
    }
}

#[tauri::command]
pub fn singbox_start_admin(app: AppHandle, cfg_path: String) -> Result<(), String> {
    #[cfg(not(target_os = "windows"))]
    {
        return Err("Windows only".into());
    }

    #[cfg(target_os = "windows")]
    {
        let exe_dir = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .parent()
            .ok_or("no exe dir".to_string())?
            .to_path_buf();
        let singbox = exe_dir.join("sing-box.exe");
        if !singbox.exists() {
            let msg = format!("sing-box not found: {}", singbox.display());
            error!("{}", msg);
            return Err(msg);
        }
        info!(
            "Запуск sing-box с правами администратора: bin={}, config={}",
            singbox.display(),
            cfg_path
        );
        let status = runas::Command::new(singbox)
            .arg("run")
            .arg("-c")
            .arg(&cfg_path)
            .args(&singbox_extra_args(&app))
            .show(false)
            .status()
            .map_err(|e| {
                error!("Не удалось запустить sing-box через runas: {}", e);
                e.to_string()
            })?;
        info!("runas для sing-box завершился: {}", status);
        Ok(())
    }
}

#[tauri::command]
pub fn singbox_stop_admin(app: AppHandle) -> Result<(), String> {
    #[cfg(not(target_os = "windows"))]
    {
        return Err("Windows only".into());
    }
    #[cfg(target_os = "windows")]
    {
        info!("Остановка sing-box (taskkill /F)");
        let status = runas::Command::new("taskkill")
            .arg("/IM")
            .arg("sing-box.exe")
            .arg("/F")
            .show(false)
            .status()
            .map_err(|e| {
                error!("taskkill для sing-box не выполнился: {}", e);
                e.to_string()
            })?;
        info!("taskkill для sing-box завершился: {}", status);
        Ok(())
    }
}

/// Запуск sing-box от имени текущего пользователя (без прав администратора):
/// используется в режиме прокси на macOS/Windows/Linux, при проверке профилей,
/// а также на Linux при работе под root.
pub(crate) async fn singbox_start_unprivileged(
    app: &AppHandle,
    state: &Arc<AppState>,
    cfg_path: &str,
) -> Result<(), String> {
    // Если прежний дочерний процесс ещё жив — останавливаем перед новым запуском.
    if state.has_unprivileged_child() {
        singbox_stop_unprivileged(state);
    }

    let bin = singbox_exe_path(app).ok_or_else(|| {
        let msg = "Бинарник sing-box не найден".to_string();
        error!("{}", msg);
        msg
    })?;

    info!(
        "Запуск sing-box без прав администратора: bin={}, config={}",
        bin.display(),
        cfg_path
    );
    let mut cmd = Command::new(&bin);
    cmd.arg("run")
        .arg("-c")
        .arg(cfg_path)
        .args(singbox_extra_args(app))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let child = cmd.spawn().map_err(|e| {
        let msg = format!("Не удалось запустить sing-box: {e}");
        error!("{}", msg);
        msg
    })?;
    info!("sing-box (без прав администратора) запущен, pid={}", child.id());
    *state.singbox_child.lock().unwrap() = Some(child);

    if !wait_for_clash_api_with_child(5000, state).await {
        error!("sing-box запущен, но Clash API на {} не ответил", clash_api_addr());
        singbox_stop_unprivileged(state);
        return Err(format!(
            "sing-box запустился, но Clash API на {} не ответил",
            clash_api_addr()
        ));
    }

    Ok(())
}

/// Остановка дочернего sing-box, запущенного без прав администратора.
pub(crate) fn singbox_stop_unprivileged(state: &Arc<AppState>) {
    if let Some(mut child) = state.singbox_child.lock().unwrap().take() {
        let pid = child.id();
        #[cfg(unix)]
        {
            unsafe {
                libc::kill(pid as i32, libc::SIGTERM);
            }
            let deadline = Instant::now() + Duration::from_millis(1500);
            let mut exited = false;
            while Instant::now() < deadline {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    exited = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            if !exited {
                let _ = child.kill();
                let _ = child.wait();
            }
            info!("Процесс sing-box (pid={}) завершён", pid);
        }
        #[cfg(windows)]
        {
            if let Err(e) = child.kill() {
                warn!("Не удалось завершить sing-box (pid={}): {}", pid, e);
            }
            let _ = child.wait();
            info!("Процесс sing-box (pid={}) завершён", pid);
        }
    } else {
        #[cfg(target_os = "windows")]
        if is_singbox_running_windows() {
            // Завершаем оставшийся непривилегированный sing-box.exe без UAC.
            let _ = Command::new("taskkill")
                .creation_flags(CREATE_NO_WINDOW)
                .args(["/IM", "sing-box.exe", "/F"])
                .output();
        }
    }
    state.set_running(false);
}

fn unprivileged_child_exited(state: &Arc<AppState>) -> bool {
    let mut guard = state.singbox_child.lock().unwrap();
    let Some(child) = guard.as_mut() else {
        return false;
    };
    match child.try_wait() {
        Ok(Some(status)) => {
            warn!("Процесс sing-box завершился сразу после запуска: {}", status);
            *guard = None;
            true
        }
        _ => false,
    }
}

pub(crate) fn stop_singbox_before_exit(app: &tauri::AppHandle) {
    crate::system_proxy::disable(app);

    let (mode, has_child) = if let Some(state) = app.try_state::<Arc<AppState>>() {
        state.set_running(false);
        (state.take_running_mode(), state.has_unprivileged_child())
    } else {
        (None, false)
    };

    // Если ядро работало без прав администратора (режим прокси) — останавливаем напрямую,
    // не вызывая helper/UAC/pkexec при выходе из приложения.
    if has_child || mode.as_deref() == Some("proxy") {
        if let Some(state) = app.try_state::<Arc<AppState>>() {
            singbox_stop_unprivileged(&state);
        }
        return;
    }

    // Если TUN не запускался — при выходе не запрашиваем права администратора зря.
    if mode.as_deref() != Some("tun") {
        return;
    }

    #[cfg(target_os = "macos")]
    {
        if let Err(e) = tauri::async_runtime::block_on(singbox_stop_root(app.clone())) {
            error!("Не удалось остановить sing-box при выходе: {}", e);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if is_singbox_running_windows() {
            if let Err(e) = singbox_stop_admin(app.clone()) {
                error!("Не удалось остановить sing-box при выходе: {}", e);
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if crate::linux::is_root() {
            if let Some(state) = app.try_state::<Arc<AppState>>() {
                singbox_stop_unprivileged(&state);
            }
        } else if let Err(e) = crate::linux::stop_singbox_tun_pkexec() {
            error!("Не удалось остановить sing-box при выходе: {}", e);
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn is_singbox_running_windows() -> bool {
    let mut cmd = Command::new("tasklist");
    cmd.creation_flags(CREATE_NO_WINDOW)
        .args(["/FI", "IMAGENAME eq sing-box.exe"]);
    let out = cmd.output();
    match out {
        Ok(o) if o.status.success() => {
            let s = String::from_utf8_lossy(&o.stdout).to_ascii_lowercase();
            // tasklist выводит имя процесса, если он найден
            s.contains("sing-box.exe")
        }
        _ => false,
    }
}

#[cfg(target_os = "windows")]
pub(crate) async fn wait_singbox_running_windows(
    timeout_ms: u64,
    runas_finished: &AtomicBool,
) -> bool {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        if is_singbox_running_windows() {
            return true;
        }
        // Если runas уже завершился (пользователь отклонил UAC или ядро сразу упало),
        // нет смысла ждать до конца таймаута.
        if runas_finished.load(Ordering::SeqCst) {
            return is_singbox_running_windows();
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
    false
}

/// RAII-guard: снимает флаг "запуск выполняется" при выходе из функции
/// через любой return (успех, ошибка, ранний выход).
struct StartGuard<'a>(&'a std::sync::atomic::AtomicBool);

impl Drop for StartGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[tauri::command]
pub async fn singbox_start_platform(app: AppHandle, state: SharedState<'_>) -> Result<(), String> {
    start_with_recovery_probe(app, state, None).await
}

pub(crate) async fn start_with_recovery_probe(app: AppHandle, state: SharedState<'_>, recovery_probe_port: Option<u16>) -> Result<(), String> {
    // Защита от параллельного запуска: если singbox_start_platform уже выполняется
    // (например, из-за повторного клика до ответа первого вызова), второй вызов не
    // должен поднимать ещё один процесс sing-box — иначе оба runas-запуска дерутся
    // за один и тот же TUN-адаптер и оба падают.
    if state
        .singbox_starting
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        warn!("Запуск VPN пропущен: запуск уже выполняется (повторный вызов)");
        return Err("Запуск VPN уже выполняется, подождите".into());
    }
    let _start_guard = StartGuard(&state.singbox_starting);

    // уже запущено — считаем успехом
    #[cfg(target_os = "windows")]
    {
        if is_singbox_running_windows() {
            info!("Запуск VPN пропущен: sing-box уже запущен");
            state.set_running(true);
            return Ok(());
        }
    }

    // выбрать профиль
    let selected = state
        .settings
        .lock()
        .unwrap()
        .selected_config
        .clone()
        .ok_or_else(|| {
            warn!("Запуск VPN невозможен: профиль не выбран");
            "Не выбран конфиг"
        })?;

    // найти конфиг
    let (cfg, all_configs) = {
        let list = state.configs.lock().unwrap();
        let found = list
            .iter()
            .find(|c| c.name == selected)
            .cloned()
            .ok_or_else(|| {
                warn!("Запуск VPN невозможен: выбранный профиль {:?} не найден в списке", selected);
                "Выбранный конфиг не найден (обновите список)"
            })?;
        (found, list.clone())
    };

    info!("Запуск VPN: профиль {:?}", selected);
    let started = Instant::now();
    let state_arc = state.inner().clone();
    let settings = { state.settings.lock().unwrap().clone() };
    let (cfg_path, profile_socks_ports) = write_singbox_config(
        &app,
        &cfg.config,
        &settings,
        &all_configs,
        recovery_probe_port,
    )
    .map_err(|e| {
        error!("Запуск VPN не удался: не удалось подготовить конфиг профиля {:?}: {}", selected, e);
        e
    })?;
    state.set_profile_socks_ports(profile_socks_ports);
    let cfg_path_str = cfg_path.to_string_lossy().to_string();
    if let Err(e) = begin_singbox_run(&app, &state_arc, &cfg_path) {
        state.clear_profile_socks_ports();
        state.set_running(false);
        error!("Запуск VPN отменён: конфиг профиля {:?} не прошёл sing-box check: {}", selected, e);
        return Err(e);
    }

    if settings.is_proxy_mode() {
        let r = singbox_start_unprivileged(&app, &state_arc, &cfg_path_str).await;
        match r {
            Ok(()) => {
                state.set_running_mode(Some("proxy"));
                state.set_running(true);
                if settings.system_proxy && recovery_probe_port.is_none() {
                    if let Err(e) = crate::system_proxy::enable(
                        &app,
                        settings.effective_proxy_port(),
                        settings.bypass_lan,
                    ) {
                        warn!(
                            "Не удалось включить системный прокси (локальный прокси 127.0.0.1:{} работает): {}",
                            settings.effective_proxy_port(),
                            e
                        );
                    }
                }
                info!(
                    "VPN запущен в режиме прокси (профиль {:?}, порт {}) за {} мс",
                    selected,
                    settings.effective_proxy_port(),
                    started.elapsed().as_millis()
                );
                return Ok(());
            }
            Err(e) => {
                state.set_running_mode(None);
                state.set_running(false);
                error!("Запуск sing-box в режиме прокси не удался: {}", e);
                return Err(describe_singbox_failure(&app, &state_arc, &e));
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        // Иначе на 9090 ответит старый процесс, и запуск «удастся» со старым ядром.
        if let Err(e) = install_helper_if_needed() {
            warn!("Проверка оставшегося sing-box пропущена: helper недоступен: {}", e);
        } else if let Err(e) = stop_stale_singbox_macos().await {
            state.set_running(false);
            return Err(e);
        }

        let r = singbox_start_root(cfg_path_str, Some(singbox_extra_args(&app))).await;
        if let Err(e) = r {
            state.set_running(false);
            error!("Запуск sing-box не удался: {}", e);
            return Err(describe_singbox_failure(&app, &state_arc, &format!("Не удалось запустить sing-box ({})", first_line(&e))));
        }

        if !wait_for_clash_api(5000).await {
            state.set_running(false);
            return Err(describe_singbox_failure(
                &app,
                &state_arc,
                &format!("sing-box запустился, но Clash API на {} не ответил", clash_api_addr()),
            ));
        }

        state.set_running_mode(Some("tun"));
        state.set_running(true);
        set_system_dns_to_tun(&cfg_path);
        info!("VPN запущен (профиль {:?}) за {} мс", selected, started.elapsed().as_millis());
        return Ok(());
    }

    #[cfg(target_os = "windows")]
    {
        // runas::Command::status() вызывает ShellExecuteExW и затем
        // WaitForSingleObject(hProcess, INFINITE) — то есть блокируется до тех пор,
        // пока сам sing-box.exe не завершится, а это происходит только при отключении
        // VPN. Если ждать этот вызов прямо здесь, singbox_start_platform не вернёт
        // ответ фронтенду, пока пользователь не нажмёт "Отключиться" — поэтому
        // запускаем его в отдельном потоке и сами проверяем результат через
        // tasklist/Clash API ниже.
        let app_for_runas = app.clone();
        let cfg_path_for_runas = cfg_path_str.clone();
        let runas_finished = Arc::new(AtomicBool::new(false));
        let runas_finished_bg = runas_finished.clone();
        std::thread::spawn(move || {
            if let Err(e) = singbox_start_admin(app_for_runas, cfg_path_for_runas) {
                error!("Запуск sing-box через runas завершился с ошибкой: {}", e);
            }
            runas_finished_bg.store(true, Ordering::SeqCst);
        });

        // 15 с на подтверждение UAC пользователем; при отказе UAC завершается сразу.
        if !wait_singbox_running_windows(15_000, &runas_finished).await {
            state.set_running(false);
            return Err(describe_singbox_failure(
                &app,
                &state_arc,
                "sing-box не запустился (process not found)",
            ));
        }

        if !wait_for_clash_api(5000).await {
            state.set_running(false);
            return Err(describe_singbox_failure(
                &app,
                &state_arc,
                &format!("sing-box запустился, но Clash API на {} не ответил", clash_api_addr()),
            ));
        }

        state.set_running_mode(Some("tun"));
        state.set_running(true);
        info!("VPN запущен (профиль {:?}) за {} мс", selected, started.elapsed().as_millis());
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        if crate::linux::is_root() {
            let r = singbox_start_unprivileged(&app, &state_arc, &cfg_path_str).await;
            match &r {
                Ok(()) => {
                    state.set_running_mode(Some("tun"));
                    state.set_running(true);
                    info!("VPN запущен (профиль {:?}) за {} мс", selected, started.elapsed().as_millis());
                }
                Err(e) => {
                    error!("Запуск sing-box не удался: {}", e);
                    return Err(describe_singbox_failure(&app, &state_arc, e));
                }
            }
            return r;
        }
        let bin = singbox_exe_path(&app).ok_or("Бинарник sing-box не найден")?;
        crate::linux::start_singbox_tun_pkexec(&bin, &cfg_path_str, &singbox_extra_args(&app))?;
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if !crate::singbox::diagnostics::singbox_pids().is_empty() {
                break;
            }
            if crate::linux::pkexec_child_exited() {
                state.set_running(false);
                return Err(describe_singbox_failure(
                    &app,
                    &state_arc,
                    "sing-box не запустился через pkexec (отмена или ошибка авторизации)",
                ));
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        if !wait_for_clash_api(5000).await {
            state.set_running(false);
            return Err(describe_singbox_failure(
                &app,
                &state_arc,
                &format!("sing-box запустился, но Clash API на {} не ответил", clash_api_addr()),
            ));
        }
        state.set_running_mode(Some("tun"));
        state.set_running(true);
        info!("VPN запущен (профиль {:?}) за {} мс", selected, started.elapsed().as_millis());
        return Ok(());
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows"), not(target_os = "linux")))]
    {
        let r = singbox_start_unprivileged(&app, &state_arc, &cfg_path_str).await;
        match &r {
            Ok(()) => {
                state.set_running_mode(Some("tun"));
                state.set_running(true);
                info!("VPN запущен (профиль {:?}) за {} мс", selected, started.elapsed().as_millis());
            }
            Err(e) => {
                error!("Запуск sing-box не удался: {}", e);
                return Err(describe_singbox_failure(&app, &state_arc, e));
            }
        }
        return r;
    }
}

#[tauri::command]
pub async fn singbox_stop_platform(
    app: tauri::AppHandle,
    state: SharedState<'_>,
) -> Result<(), String> {
    info!("Остановка VPN по запросу пользователя");
    crate::system_proxy::disable(&app);

    let active_mode = state.take_running_mode();
    let has_child = state.has_unprivileged_child();

    let r = if has_child || active_mode.as_deref() == Some("proxy") {
        singbox_stop_unprivileged(state.inner());
        Ok(())
    } else {
        #[cfg(target_os = "macos")]
        {
            singbox_stop_root(app).await
        }
        #[cfg(target_os = "windows")]
        {
            if is_singbox_running_windows() {
                singbox_stop_admin(app)
            } else {
                Ok(())
            }
        }
        #[cfg(target_os = "linux")]
        {
            if crate::linux::is_root() {
                singbox_stop_unprivileged(state.inner());
                Ok(())
            } else {
                crate::linux::stop_singbox_tun_pkexec()
            }
        }
        #[cfg(all(not(target_os = "macos"), not(target_os = "windows"), not(target_os = "linux")))]
        {
            singbox_stop_unprivileged(state.inner());
            Ok(())
        }
    };

    state.clear_profile_socks_ports();
    state.set_running(false);
    match &r {
        Ok(()) => info!("VPN остановлен"),
        Err(e) => error!("Остановка VPN завершилась с ошибкой: {}", e),
    }
    r
}

#[derive(Debug, Deserialize)]
pub(crate) struct VersionResponse {
    pub(crate) version: Option<String>,
}

/// Отвечает ли сейчас кто-нибудь на Clash API (127.0.0.1:9090). Возвращает версию ядра, если да.
#[cfg(target_os = "macos")]
async fn clash_api_running_version() -> Option<String> {
    let r = clash_api_client()
        .get(clash_api_url("/version"))
        .bearer_auth(clash_api_secret())
        .timeout(Duration::from_millis(400))
        .send()
        .await
        .ok()?;
    if !r.status().is_success() {
        return None;
    }
    r.json::<VersionResponse>().await.ok()?.version
}

/// Останавливает sing-box, оставшийся от прошлого запуска (например, после переустановки
/// приложения: новый helper не знает процесс, запущенный старым). Пока такой процесс жив,
/// новое ядро не может занять TUN и порт 9090 и сразу падает, а wait_for_clash_api
/// получает ответ от старого процесса — приложение считает VPN запущенным со старым ядром.
///
/// Helper (до исправления в macos/helper) при устаревшем pid-файле убивает только pid из
/// файла и не доходит до `pkill -x sing-box`; повторный вызов, уже без pid-файла, доходит —
/// поэтому stop вызывается несколько раз.
#[cfg(target_os = "macos")]
pub(crate) async fn stop_stale_singbox_macos() -> Result<(), String> {
    let Some(version) = clash_api_running_version().await else {
        return Ok(());
    };
    warn!(
        "Clash API уже отвечает (версия ядра: {}) — работает оставшийся процесс sing-box, останавливаем его",
        version
    );
    for attempt in 1..=3 {
        if let Err(e) = macos_smjobbless::helper_stop_singbox(HELPER_LABEL) {
            warn!("Остановка оставшегося sing-box (попытка {}): {}", attempt, e);
        }
        for _ in 0..15 {
            if clash_api_running_version().await.is_none() {
                info!("Оставшийся процесс sing-box остановлен (попытка {})", attempt);
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    error!("Не удалось остановить оставшийся процесс sing-box: Clash API всё ещё отвечает");
    Err("Не удалось остановить ранее запущенный sing-box (порт 9090 занят). Перезапустите компьютер или завершите процесс sing-box вручную".into())
}

pub(crate) async fn wait_for_clash_api(timeout_ms: u64) -> bool {
    wait_for_clash_api_inner(timeout_ms, None).await
}

async fn wait_for_clash_api_with_child(timeout_ms: u64, state: &Arc<AppState>) -> bool {
    wait_for_clash_api_inner(timeout_ms, Some(state)).await
}

async fn wait_for_clash_api_inner(timeout_ms: u64, watch_child: Option<&Arc<AppState>>) -> bool {
    let client = clash_api_client();
    let url = clash_api_url("/version");
    let started = Instant::now();
    let deadline = started + Duration::from_millis(timeout_ms);
    let mut attempts = 0u32;
    let mut last_problem = String::from("нет попыток");

    while Instant::now() < deadline {
        if let Some(st) = watch_child {
            if unprivileged_child_exited(st) {
                last_problem = "процесс sing-box завершился до ответа Clash API".to_string();
                break;
            }
        }
        attempts += 1;
        match client
            .get(&url)
            .bearer_auth(clash_api_secret())
            .timeout(Duration::from_millis(800))
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => {
                match r.json::<VersionResponse>().await.ok().and_then(|v| v.version) {
                    Some(version) => {
                        info!(
                            "Clash API ({}) ответил через {} мс (попыток: {}), версия ядра: {}",
                            clash_api_addr(),
                            started.elapsed().as_millis(),
                            attempts,
                            version
                        );
                        return true;
                    }
                    None => {
                        last_problem = format!(
                            "на {} ответил HTTP 200, но не JSON Clash API (порт занят другим процессом?)",
                            clash_api_addr()
                        );
                    }
                }
            }
            Ok(r) => last_problem = format!("HTTP {}", r.status()),
            Err(e) => last_problem = e.to_string(),
        }

        tokio::time::sleep(Duration::from_millis(150)).await;
    }

    error!(
        "Clash API ({}) не ответил за {} мс (попыток: {}), последняя ошибка: {}",
        clash_api_addr(),
        timeout_ms,
        attempts,
        last_problem
    );
    false
}
