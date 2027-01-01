//! Запуск и остановка процесса sing-box на каждой платформе, ожидание Clash API.

#[cfg(windows)]
use std::os::windows::io::AsRawHandle;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(target_os = "macos")]
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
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
use crate::singbox::diagnostics::first_line;
use crate::singbox::diagnostics::singbox_extra_args;
use crate::singbox::diagnostics::singbox_pids;
use crate::singbox::singbox_exe_path;
use crate::state::AppState;
use crate::state::SharedState;

/// Защита от повторного запуска остановки sing-box между `ExitRequested` и `Exit`.
static SHUTDOWN_COMPLETED: AtomicBool = AtomicBool::new(false);

/// Windows Job Object с флагом `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
/// Пока хэндл хранится в `AppState`, привязанному процессу `sing-box.exe` разрешено работать;
/// при его закрытии (явном сбросе или смерти процесса `ultunnel-desktop.exe`) ядро Windows
/// мгновенно и гарантированно завершает дочерний `sing-box.exe`.
#[cfg(target_os = "windows")]
pub(crate) struct WinJobObject(usize);

#[cfg(target_os = "windows")]
impl Drop for WinJobObject {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                win_job::CloseHandle(self.0 as *mut core::ffi::c_void);
            }
            self.0 = 0;
        }
    }
}

#[cfg(target_os = "windows")]
pub(super) mod win_job {
    use core::ffi::c_void;
    use super::WinJobObject;

    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: u32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(lp_job_attributes: *mut c_void, lp_name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(
            h_job: *mut c_void,
            job_object_info_class: u32,
            lp_job_object_info: *const c_void,
            cb_job_object_info_length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(h_job: *mut c_void, h_process: *mut c_void) -> i32;
        pub(super) fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    pub(in crate::singbox) fn attach_kill_on_close(process_handle: *mut c_void) -> Option<WinJobObject> {
        unsafe {
            let job = CreateJobObjectW(core::ptr::null_mut(), core::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut info = JobObjectExtendedLimitInformation::default();
            info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                (&info as *const JobObjectExtendedLimitInformation).cast::<c_void>(),
                core::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
            );
            if ok == 0 {
                CloseHandle(job);
                return None;
            }
            if AssignProcessToJobObject(job, process_handle) == 0 {
                CloseHandle(job);
                return None;
            }
            Some(WinJobObject(job as usize))
        }
    }
}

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
        let extra_args = singbox_extra_args(&app);
        match crate::windows_service::service_start_singbox(&cfg_path, &extra_args) {
            Ok(pid) => {
                info!(
                    "Служба {} запустила sing-box (pid={})",
                    crate::windows_service::SERVICE_NAME,
                    pid
                );
                return Ok(());
            }
            Err(crate::windows_service::ServiceError::Failed(e)) => {
                error!("Служба {} не смогла запустить sing-box: {}", crate::windows_service::SERVICE_NAME, e);
                return Err(e);
            }
            Err(crate::windows_service::ServiceError::Unavailable(_)) => {}
        }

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

        if crate::windows_service::is_process_elevated() {
            info!(
                "Запуск sing-box напрямую (процесс уже с правами администратора): bin={}, config={}",
                singbox.display(),
                cfg_path
            );
            let mut cmd = Command::new(&singbox);
            cmd.arg("run")
                .arg("-c")
                .arg(&cfg_path)
                .args(&extra_args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW);
            cmd.spawn().map_err(|e| {
                error!("Не удалось запустить sing-box напрямую: {}", e);
                e.to_string()
            })?;
            return Ok(());
        }

        info!(
            "Запуск sing-box с правами администратора (runas): bin={}, config={}",
            singbox.display(),
            cfg_path
        );
        let status = runas::Command::new(singbox)
            .arg("run")
            .arg("-c")
            .arg(&cfg_path)
            .args(&extra_args)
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
        match crate::windows_service::service_stop_singbox() {
            Ok(()) => {
                info!(
                    "sing-box остановлен через службу {}",
                    crate::windows_service::SERVICE_NAME
                );
                return Ok(());
            }
            Err(crate::windows_service::ServiceError::Failed(e)) => {
                warn!(
                    "Служба {} не смогла остановить sing-box ({}), проверяем состояние процесса",
                    crate::windows_service::SERVICE_NAME,
                    e
                );
                if !is_singbox_running_windows() {
                    return Ok(());
                }
            }
            Err(crate::windows_service::ServiceError::Unavailable(_)) => {}
        }

        if crate::windows_service::is_process_elevated() {
            info!("Остановка sing-box напрямую (taskkill /F, процесс уже с правами администратора)");
            let status = Command::new("taskkill")
                .creation_flags(CREATE_NO_WINDOW)
                .args(["/IM", "sing-box.exe", "/F"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map_err(|e| {
                    error!("taskkill для sing-box не выполнился: {}", e);
                    e.to_string()
                })?;
            info!("taskkill для sing-box завершился: {}", status);
            return Ok(());
        }

        info!("Остановка sing-box через runas (taskkill /F)");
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

/// Завершает конкретный дочерний процесс `Child` (сначала SIGTERM, затем SIGKILL на Unix).
fn terminate_child(mut child: Child) {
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
}

/// Завершает все процессы `sing-box`, принадлежащие текущему пользователю (без прав администратора).
/// Процессы, запущенные от root / администратора (TUN), остаются нетронутыми (`EPERM` / Access Denied).
pub(crate) fn kill_user_singbox_processes() {
    #[cfg(unix)]
    {
        let pids = singbox_pids();
        if pids.is_empty() {
            return;
        }
        let mut signalled: Vec<u32> = Vec::new();
        for pid in pids {
            let rc = unsafe { libc::kill(pid as i32, libc::SIGTERM) };
            if rc == 0 {
                signalled.push(pid);
            }
        }
        if signalled.is_empty() {
            return;
        }
        info!("Отправлен SIGTERM пользовательским процессам sing-box: {:?}", signalled);
        let deadline = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < deadline {
            let alive = singbox_pids();
            if signalled.iter().all(|p| !alive.contains(p)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let alive = singbox_pids();
        for pid in signalled {
            if alive.contains(&pid) {
                warn!("sing-box (pid={}) не завершился по SIGTERM — отправляем SIGKILL", pid);
                unsafe {
                    libc::kill(pid as i32, libc::SIGKILL);
                }
            }
        }
        // Небольшая пауза, чтобы ОС освободила сокеты (127.0.0.1:5613 и т.п.)
        let kill_deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < kill_deadline {
            if singbox_pids().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }
    #[cfg(target_os = "windows")]
    {
        if is_singbox_running_windows() {
            let _ = Command::new("taskkill")
                .creation_flags(CREATE_NO_WINDOW)
                .args(["/IM", "sing-box.exe", "/F"])
                .output();
            let deadline = Instant::now() + Duration::from_millis(1000);
            while Instant::now() < deadline && is_singbox_running_windows() {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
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
    // Если прежний дочерний процесс или осиротевший пользовательский sing-box ещё жив —
    // останавливаем перед новым запуском, чтобы не ловить `bind: address already in use`.
    if state.has_unprivileged_child() || !singbox_pids().is_empty() {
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
    #[cfg(target_os = "linux")]
    {
        if let Some(dir) = bin.parent() {
            let prev = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
            let ld = if prev.is_empty() {
                dir.display().to_string()
            } else {
                format!("{}:{prev}", dir.display())
            };
            cmd.env("LD_LIBRARY_PATH", ld);
        }
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                // Гарантируем, что при аварийном завершении (включая SIGKILL) родительского
                // приложения ядро Linux само отправит SIGTERM дочернему sing-box.
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
    }

    let child = cmd.spawn().map_err(|e| {
        let msg = format!("Не удалось запустить sing-box: {e}");
        error!("{}", msg);
        msg
    })?;
    info!("sing-box (без прав администратора) запущен, pid={}", child.id());

    #[cfg(target_os = "windows")]
    {
        let job = win_job::attach_kill_on_close(child.as_raw_handle());
        if job.is_none() {
            warn!("Не удалось привязать sing-box.exe к Windows Job Object (KILL_ON_JOB_CLOSE)");
        }
        *state.singbox_job.lock().unwrap() = job;
    }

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

/// Остановка дочернего sing-box, запущенного без прав администратора,
/// плюс зачистка возможных осиротевших пользовательских процессов sing-box.
pub(crate) fn singbox_stop_unprivileged(state: &Arc<AppState>) {
    if let Some(child) = state.singbox_child.lock().unwrap().take() {
        terminate_child(child);
    }
    #[cfg(target_os = "windows")]
    {
        // Сброс Job Object гарантированно добивает привязанный процесс, если он ещё жив.
        *state.singbox_job.lock().unwrap() = None;
    }
    if !singbox_pids().is_empty() {
        kill_user_singbox_processes();
    }
    state.clear_profile_socks_ports();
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

/// Асинхронная остановка `sing-box` и восстановление системного прокси перед выходом из приложения.
/// Работает на macOS, Windows и Linux без вызова `block_on` внутри Tokio runtime.
pub(crate) async fn stop_singbox_before_exit(app: &tauri::AppHandle) {
    crate::vpn::USER_WANTS_RUNNING.store(false, Ordering::SeqCst);
    crate::singbox::speed_test::CANCELLED.store(true, Ordering::Relaxed);
    crate::system_proxy::disable(app);

    let (mode, state_opt) = if let Some(state) = app.try_state::<Arc<AppState>>() {
        let state_arc = state.inner().clone();
        state_arc.clear_profile_socks_ports();
        state_arc.set_running(false);
        (state_arc.take_running_mode(), Some(state_arc))
    } else {
        (None, None)
    };

    // 1) Всегда сначала гасим дочерний и любые пользовательские процессы sing-box
    //    (режим прокси, проверка профилей, осиротевшие экземпляры) — без запроса прав админа.
    if let Some(state_arc) = state_opt {
        let _ = tokio::task::spawn_blocking(move || {
            singbox_stop_unprivileged(&state_arc);
        })
        .await;
    } else {
        let _ = tokio::task::spawn_blocking(kill_user_singbox_processes).await;
    }

    // 2) Если после пользовательской остановки всё ещё жив привилегированный sing-box (TUN),
    //    завершаем его платформенным способом.
    let still_running = !singbox_pids().is_empty();

    #[cfg(target_os = "macos")]
    {
        if mode.as_deref() == Some("tun") || still_running {
            if let Err(e) = singbox_stop_root(app.clone()).await {
                error!("Не удалось остановить sing-box при выходе: {}", e);
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        if still_running || is_singbox_running_windows() {
            let app_clone = app.clone();
            let is_tun = mode.as_deref() == Some("tun");
            let res = tokio::task::spawn_blocking(move || {
                // Через службу UltunnelService останавливаем всегда без UAC (даже если
                // sing-box.exe остался запущенным до старта текущего экземпляра UI).
                match crate::windows_service::service_stop_singbox() {
                    Ok(()) => {
                        info!(
                            "sing-box остановлен через службу {} при выходе",
                            crate::windows_service::SERVICE_NAME
                        );
                        return Ok(());
                    }
                    Err(crate::windows_service::ServiceError::Failed(e)) => {
                        warn!(
                            "Служба {} не смогла остановить sing-box при выходе: {}",
                            crate::windows_service::SERVICE_NAME,
                            e
                        );
                        if !is_singbox_running_windows() {
                            return Ok(());
                        }
                    }
                    Err(crate::windows_service::ServiceError::Unavailable(_)) => {}
                }
                if is_tun {
                    singbox_stop_admin(app_clone)
                } else {
                    Ok(())
                }
            })
            .await;
            if let Ok(Err(e)) = res {
                error!("Не удалось остановить sing-box при выходе: {}", e);
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if still_running || mode.as_deref() == Some("tun") {
            let is_tun = mode.as_deref() == Some("tun");
            let res = tokio::task::spawn_blocking(move || {
                if crate::linux::is_root() {
                    kill_user_singbox_processes();
                    return Ok(());
                }
                match crate::linux::service_stop_singbox() {
                    Ok(()) => {
                        info!(
                            "sing-box остановлен через сервис {} при выходе",
                            crate::linux::SERVICE_NAME
                        );
                        return Ok(());
                    }
                    Err(crate::linux::ServiceError::Failed(e)) => {
                        warn!(
                            "Сервис {} не смог остановить sing-box при выходе: {}",
                            crate::linux::SERVICE_NAME,
                            e
                        );
                        if singbox_pids().is_empty() {
                            return Ok(());
                        }
                    }
                    Err(crate::linux::ServiceError::Unavailable(_)) => {}
                }
                if is_tun && !singbox_pids().is_empty() {
                    crate::linux::stop_singbox_tun_pkexec()
                } else {
                    Ok(())
                }
            })
            .await;
            if let Ok(Err(e)) = res {
                error!("Не удалось остановить sing-box при выходе: {}", e);
            }
        }
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows"), not(target_os = "linux")))]
    {
        let _ = (mode, still_running);
    }

    SHUTDOWN_COMPLETED.store(true, Ordering::SeqCst);
}

/// Синхронная страховка в `RunEvent::Exit`: срабатывает только если выход миновал `ExitRequested`.
pub(crate) fn stop_singbox_sync_fallback(app: &tauri::AppHandle) {
    if SHUTDOWN_COMPLETED.swap(true, Ordering::SeqCst) {
        return;
    }
    info!("Аварийная очистка sing-box в RunEvent::Exit");
    crate::vpn::USER_WANTS_RUNNING.store(false, Ordering::SeqCst);
    crate::system_proxy::disable(app);

    let mode = if let Some(state) = app.try_state::<Arc<AppState>>() {
        let m = state.take_running_mode();
        singbox_stop_unprivileged(state.inner());
        m
    } else {
        kill_user_singbox_processes();
        None
    };

    #[cfg(target_os = "macos")]
    {
        if mode.as_deref() == Some("tun") || !singbox_pids().is_empty() {
            if let Err(e) = macos_smjobbless::helper_stop_singbox(HELPER_LABEL) {
                warn!("Helper stop в RunEvent::Exit завершился с ошибкой: {}", e);
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        if is_singbox_running_windows() {
            match crate::windows_service::service_stop_singbox() {
                Ok(()) => {}
                Err(_) if mode.as_deref() == Some("tun") => {
                    let _ = singbox_stop_admin(app.clone());
                }
                Err(_) => {}
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if !singbox_pids().is_empty() && !crate::linux::is_root() {
            match crate::linux::service_stop_singbox() {
                Ok(()) => {}
                Err(_) if mode.as_deref() == Some("tun") && !singbox_pids().is_empty() => {
                    let _ = crate::linux::stop_singbox_tun_pkexec();
                }
                Err(_) => {}
            }
        }
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows"), not(target_os = "linux")))]
    {
        let _ = mode;
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn is_singbox_running_windows() -> bool {
    !singbox_pids().is_empty()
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

    // уже запущено — считаем успехом только если само приложение считает VPN активным;
    // иначе это осиротевший sing-box.exe от прошлого запуска, его нужно остановить ниже.
    #[cfg(target_os = "windows")]
    {
        if state.running.load(Ordering::Relaxed) && is_singbox_running_windows() {
            info!("Запуск VPN пропущен: sing-box уже запущен");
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
            "Не выбран профиль"
        })?;

    let state_arc = state.inner().clone();
    // Только olcRTC дополнительно подтягивает актуальную комнату из Яндекс.Документа перед запуском,
    // не требуя общего обновления профилей с сервера.
    let selected_slice = [selected.clone()];
    crate::olcrtc_doc::refresh_profiles_in_state(&state_arc, Some(&selected_slice)).await;

    // найти конфиг
    let (cfg, all_configs) = {
        let list = state.configs.lock().unwrap();
        let found = list
            .iter()
            .find(|c| c.name == selected)
            .cloned()
            .ok_or_else(|| {
                warn!("Запуск VPN невозможен: выбранный профиль {:?} не найден в списке", selected);
                "Выбранный профиль не найден. Обновите список профилей."
            })?;
        (found, list.clone())
    };

    info!("Запуск VPN: профиль {:?}", selected);
    let started = Instant::now();
    let settings = { state.settings.lock().unwrap().clone() };
    let runtime_dir = crate::device_license::RuntimeDirectory::new()?;
    let cfg_path = runtime_dir.path().join("singbox.json");
    let effective_probe_port = recovery_probe_port.or_else(|| {
        std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .ok()
            .and_then(|l| l.local_addr().ok())
            .map(|a| a.port())
    });
    let (profile_socks_ports, active_tunnel_port) = write_singbox_config(
        &app,
        &cfg.config,
        &settings,
        &all_configs,
        effective_probe_port,
        recovery_probe_port.is_some(),
        &cfg_path,
    )
    .map_err(|e| {
        error!("Запуск VPN не удался: не удалось подготовить конфиг профиля {:?}: {}", selected, e);
        e
    })?;
    state.set_tunnel_proxy_port(active_tunnel_port);
    state.set_profile_socks_ports(profile_socks_ports);
    let cfg_path_str = cfg_path.to_string_lossy().to_string();
    if let Err(e) = begin_singbox_run(&app, &state_arc, &cfg_path) {
        state.clear_profile_socks_ports();
        state.set_running(false);
        error!("Запуск VPN отменён: конфиг профиля {:?} не прошёл sing-box check: {}", selected, e);
        return Err(e);
    }

    if settings.is_proxy_mode() {
        // Перед запуском в режиме прокси убираем осиротевший sing-box (в т.ч. от прошлого TUN-сеанса
        // на macOS, если helper уже установлен), чтобы порт 5613 / proxy_port не был занят.
        #[cfg(target_os = "macos")]
        if !singbox_pids().is_empty() {
            kill_user_singbox_processes();
            if !singbox_pids().is_empty() && install_helper_if_needed().is_ok() {
                if let Err(e) = stop_stale_singbox_macos().await {
                    warn!("Не удалось остановить прежний привилегированный sing-box перед запуском прокси: {}", e);
                }
            }
        }
        #[cfg(target_os = "linux")]
        if !singbox_pids().is_empty() {
            kill_user_singbox_processes();
            if !singbox_pids().is_empty() {
                if let Err(e) = crate::linux::service_stop_singbox() {
                    warn!(
                        "Не удалось остановить прежний sing-box через {} перед запуском прокси: {:?}",
                        crate::linux::SERVICE_NAME,
                        e
                    );
                }
            }
        }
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
        // 1) При установке с правами администратора (AllUsers) запущена служба UltunnelService:
        //    служба сама гасит возможный старый sing-box.exe и запускает новый без запроса UAC.
        let extra_args = singbox_extra_args(&app);
        match crate::windows_service::service_start_singbox(&cfg_path_str, &extra_args) {
            Ok(pid) => {
                info!(
                    "Служба {} запустила sing-box (pid={})",
                    crate::windows_service::SERVICE_NAME,
                    pid
                );
                if !wait_for_clash_api(5000).await {
                    state.set_running(false);
                    let _ = crate::windows_service::service_stop_singbox();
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
            Err(crate::windows_service::ServiceError::Failed(e)) => {
                state.set_running(false);
                error!("Служба {} не смогла запустить sing-box: {}", crate::windows_service::SERVICE_NAME, e);
                return Err(describe_singbox_failure(&app, &state_arc, &e));
            }
            Err(crate::windows_service::ServiceError::Unavailable(_)) => {}
        }

        // Если служба недоступна и от прошлого запуска остался sing-box.exe (например, в режиме
        // прокси или после сбоя), сначала гасим его без UAC, и только если остался — через admin.
        if is_singbox_running_windows() {
            warn!("Обнаружен оставшийся sing-box.exe перед запуском TUN — останавливаем его");
            kill_user_singbox_processes();
            if is_singbox_running_windows() {
                if let Err(e) = singbox_stop_admin(app.clone()) {
                    warn!("Не удалось остановить прежний sing-box.exe перед запуском TUN: {}", e);
                }
            }
        }

        // 2) Если сам процесс уже запущен с правами администратора — запускаем дочерний sing-box напрямую без UAC.
        if crate::windows_service::is_process_elevated() {
            info!("Запуск sing-box в режиме TUN напрямую (процесс уже с правами администратора)");
            let r = singbox_start_unprivileged(&app, &state_arc, &cfg_path_str).await;
            match r {
                Ok(()) => {
                    state.set_running_mode(Some("tun"));
                    state.set_running(true);
                    info!("VPN запущен (профиль {:?}) за {} мс", selected, started.elapsed().as_millis());
                    return Ok(());
                }
                Err(e) => {
                    state.set_running(false);
                    error!("Запуск sing-box не удался: {}", e);
                    return Err(describe_singbox_failure(&app, &state_arc, &e));
                }
            }
        }

        // 3) Fallback: установка без прав администратора, пользователь вручную включил TUN — запрашиваем UAC.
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
        let extra_args = singbox_extra_args(&app);

        // Останавливаем возможный пользовательский процесс (например, после режима прокси)
        if !singbox_pids().is_empty() {
            kill_user_singbox_processes();
        }

        // 1) Приоритетный путь: системный systemd-сервис `ultunnel.service` (одноразовая установка
        //    через pkexec при первом запуске TUN или обновлении sing-box; дальше — без sudo/пароля).
        let bin_for_install = bin.clone();
        let service_ready = tokio::task::spawn_blocking(move || {
            crate::linux::ensure_service_installed(&bin_for_install)
        })
        .await
        .map_err(|e| format!("Ошибка потока установки сервиса: {e}"))?;

        match service_ready {
            Ok(true) => {
                let cfg_for_svc = cfg_path_str.clone();
                let args_for_svc = extra_args.clone();
                let start_res = tokio::task::spawn_blocking(move || {
                    crate::linux::service_start_singbox(&cfg_for_svc, &args_for_svc)
                })
                .await
                .map_err(|e| format!("Ошибка потока запуска сервиса: {e}"))?;

                match start_res {
                    Ok(pid) => {
                        info!(
                            "Сервис {} запустил sing-box (pid={})",
                            crate::linux::SERVICE_NAME,
                            pid
                        );
                        if !wait_for_clash_api(5000).await {
                            state.set_running(false);
                            let _ = tokio::task::spawn_blocking(crate::linux::service_stop_singbox)
                                .await;
                            return Err(describe_singbox_failure(
                                &app,
                                &state_arc,
                                &format!(
                                    "sing-box запустился, но Clash API на {} не ответил",
                                    clash_api_addr()
                                ),
                            ));
                        }
                        state.set_running_mode(Some("tun"));
                        state.set_running(true);
                        info!(
                            "VPN запущен (профиль {:?}) за {} мс",
                            selected,
                            started.elapsed().as_millis()
                        );
                        return Ok(());
                    }
                    Err(crate::linux::ServiceError::Failed(e))
                    | Err(crate::linux::ServiceError::Unavailable(e)) => {
                        state.set_running(false);
                        error!(
                            "Сервис {} не смог запустить sing-box: {}",
                            crate::linux::SERVICE_NAME,
                            e
                        );
                        return Err(describe_singbox_failure(&app, &state_arc, &e));
                    }
                }
            }
            Err(e) => {
                state.set_running(false);
                error!("{}", e);
                return Err(e);
            }
            Ok(false) => {
                // 2) Fallback для систем без systemd / python3: запуск через pkexec
                //    (с копированием бинарника из AppImage FUSE в /tmp).
                if !singbox_pids().is_empty() {
                    warn!("Обнаружен оставшийся sing-box перед запуском TUN (Linux) — останавливаем его");
                    let _ = crate::linux::stop_singbox_tun_pkexec();
                }
                crate::linux::start_singbox_tun_pkexec(&bin, &cfg_path_str, &extra_args)?;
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
                        &format!(
                            "sing-box запустился, но Clash API на {} не ответил",
                            clash_api_addr()
                        ),
                    ));
                }
                state.set_running_mode(Some("tun"));
                state.set_running(true);
                info!(
                    "VPN запущен (профиль {:?}) за {} мс",
                    selected,
                    started.elapsed().as_millis()
                );
                return Ok(());
            }
        }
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
        #[cfg(target_os = "macos")]
        if !singbox_pids().is_empty() && install_helper_if_needed().is_ok() {
            let _ = stop_stale_singbox_macos().await;
        }
        Ok(())
    } else {
        #[cfg(target_os = "macos")]
        {
            singbox_stop_root(app).await
        }
        #[cfg(target_os = "windows")]
        {
            // Сначала пробуем завершить без UAC (на случай непривилегированного процесса),
            // и только если процесс остался жив (запущен под админом в TUN) — вызываем runas taskkill.
            kill_user_singbox_processes();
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
                kill_user_singbox_processes();
                if singbox_pids().is_empty() {
                    Ok(())
                } else {
                    match tokio::task::spawn_blocking(crate::linux::service_stop_singbox).await {
                        Ok(Ok(())) => Ok(()),
                        Ok(Err(crate::linux::ServiceError::Failed(e))) => {
                            if singbox_pids().is_empty() {
                                Ok(())
                            } else {
                                Err(e)
                            }
                        }
                        Ok(Err(crate::linux::ServiceError::Unavailable(_))) => {
                            if singbox_pids().is_empty() {
                                Ok(())
                            } else {
                                crate::linux::stop_singbox_tun_pkexec()
                            }
                        }
                        Err(e) => Err(format!("Ошибка потока остановки сервиса: {e}")),
                    }
                }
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
    // Проверяем РЕАЛЬНЫЕ процессы sing-box, а не только текущий порт Clash API:
    // при повторном запуске pick_clash_api_port() выбирает свободный порт (например 19091),
    // тогда как старый sing-box может держать 19090 и SOCKS5 5613.
    let stale_pids = singbox_pids();
    let stale_version = clash_api_running_version().await;
    if stale_pids.is_empty() && stale_version.is_none() {
        return Ok(());
    }
    warn!(
        "Обнаружен оставшийся процесс sing-box (pids={:?}, clash_api={:?}) — останавливаем его",
        stale_pids, stale_version
    );

    // 1) Сначала пробуем завершить пользовательские процессы напрямую (без helper).
    kill_user_singbox_processes();
    if singbox_pids().is_empty() && clash_api_running_version().await.is_none() {
        info!("Оставшийся пользовательский процесс sing-box остановлен");
        return Ok(());
    }

    // 2) Оставшиеся процессы запущены от root — останавливаем через helper.
    for attempt in 1..=3 {
        if let Err(e) = macos_smjobbless::helper_stop_singbox(HELPER_LABEL) {
            warn!("Остановка оставшегося sing-box (попытка {}): {}", attempt, e);
        }
        for _ in 0..15 {
            if singbox_pids().is_empty() && clash_api_running_version().await.is_none() {
                info!("Оставшийся процесс sing-box остановлен (попытка {})", attempt);
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    error!(
        "Не удалось остановить оставшийся процесс sing-box: pids={:?}",
        singbox_pids()
    );
    Err("Не удалось остановить ранее запущенный sing-box (порты заняты). Перезапустите компьютер или завершите процесс sing-box вручную".into())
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

#[cfg(test)]
mod tests {
    use super::terminate_child;
    use std::process::{Command, Stdio};

    #[cfg(unix)]
    #[test]
    fn terminate_child_stops_and_reaps_process() {
        let child = Command::new("/bin/sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleep");
        let pid = child.id() as i32;
        assert_eq!(unsafe { libc::kill(pid, 0) }, 0);

        terminate_child(child);

        // После terminate_child процесс завершён и убран через wait() (не зомби).
        assert_ne!(unsafe { libc::kill(pid, 0) }, 0);
    }
}
