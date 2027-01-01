//! Windows: привилегированная служба `UltunnelService` и определение прав администратора.
//!
//! Когда приложение установлено с правами администратора (`AllUsers` / Program Files),
//! NSIS-установщик регистрирует службу `UltunnelService`, запускающую этот же бинарник
//! с флагом `--service` от имени `LocalSystem`. Служба слушает локальный Named Pipe
//! `\\.\pipe\ru.ravel.ultunnel.service` и запускает/останавливает `sing-box.exe` без
//! повторных запросов UAC.
//!
//! Если служба недоступна (например, portable-сборка или запуск из IDE), но сам процесс
//! уже запущен с правами администратора, `is_process_elevated()` позволяет запускать
//! `sing-box.exe` напрямую без `runas`/UAC.

#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicIsize;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::Deserialize;
use serde::Serialize;

use crate::singbox::CREATE_NO_WINDOW;

pub(crate) const SERVICE_NAME: &str = "UltunnelService";
const PIPE_NAME: &str = r"\\.\pipe\ru.ravel.ultunnel.service";

const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;

// Token elevation
const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_ELEVATION_CLASS: u32 = 20;

// Service Control Manager
const SERVICE_WIN32_OWN_PROCESS: u32 = 0x0000_0010;
const SERVICE_STOPPED: u32 = 0x0000_0001;
const SERVICE_START_PENDING: u32 = 0x0000_0002;
const SERVICE_STOP_PENDING: u32 = 0x0000_0003;
const SERVICE_RUNNING: u32 = 0x0000_0004;
const SERVICE_ACCEPT_STOP: u32 = 0x0000_0001;
const SERVICE_ACCEPT_SHUTDOWN: u32 = 0x0000_0004;
const SERVICE_CONTROL_STOP: u32 = 0x0000_0001;
const SERVICE_CONTROL_INTERROGATE: u32 = 0x0000_0004;
const SERVICE_CONTROL_SHUTDOWN: u32 = 0x0000_0005;
const NO_ERROR: u32 = 0;
const ERROR_CALL_NOT_IMPLEMENTED: u32 = 120;

// Named pipe
const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
const PIPE_WAIT: u32 = 0x0000_0000;
const ERROR_PIPE_BUSY: i32 = 231;
const ERROR_PIPE_CONNECTED: u32 = 535;
const SDDL_REVISION_1: u32 = 1;

// Full access for LocalSystem (SY) and Builtin Administrators (BA), Read+Write for Authenticated Users (AU).
const PIPE_SDDL: &str = "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;AU)";

#[repr(C)]
struct SecurityAttributes {
    n_length: u32,
    lp_security_descriptor: *mut c_void,
    b_inherit_handle: i32,
}

#[repr(C)]
struct TokenElevation {
    token_is_elevated: u32,
}

#[repr(C)]
struct ServiceTableEntryW {
    lp_service_name: *const u16,
    lp_service_proc: Option<unsafe extern "system" fn(u32, *mut *mut u16)>,
}

#[repr(C)]
struct ServiceStatus {
    dw_service_type: u32,
    dw_current_state: u32,
    dw_controls_accepted: u32,
    dw_win32_exit_code: u32,
    dw_service_specific_exit_code: u32,
    dw_check_point: u32,
    dw_wait_hint: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn CloseHandle(h_object: *mut c_void) -> i32;
    fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
    fn GetLastError() -> u32;
    fn CreateNamedPipeW(
        lp_name: *const u16,
        dw_open_mode: u32,
        dw_pipe_mode: u32,
        n_max_instances: u32,
        n_out_buffer_size: u32,
        n_in_buffer_size: u32,
        n_default_time_out: u32,
        lp_security_attributes: *const SecurityAttributes,
    ) -> *mut c_void;
    fn ConnectNamedPipe(h_named_pipe: *mut c_void, lp_overlapped: *mut c_void) -> i32;
    fn DisconnectNamedPipe(h_named_pipe: *mut c_void) -> i32;
    fn WaitNamedPipeW(lp_named_pipe_name: *const u16, n_time_out: u32) -> i32;
    fn ReadFile(
        h_file: *mut c_void,
        lp_buffer: *mut u8,
        n_number_of_bytes_to_read: u32,
        lp_number_of_bytes_read: *mut u32,
        lp_overlapped: *mut c_void,
    ) -> i32;
    fn WriteFile(
        h_file: *mut c_void,
        lp_buffer: *const u8,
        n_number_of_bytes_to_write: u32,
        lp_number_of_bytes_written: *mut u32,
        lp_overlapped: *mut c_void,
    ) -> i32;
    fn FlushFileBuffers(h_file: *mut c_void) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(
        process_handle: *mut c_void,
        desired_access: u32,
        token_handle: *mut *mut c_void,
    ) -> i32;
    fn GetTokenInformation(
        token_handle: *mut c_void,
        token_information_class: u32,
        token_information: *mut c_void,
        token_information_length: u32,
        return_length: *mut u32,
    ) -> i32;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        string_security_descriptor: *const u16,
        string_sd_revision: u32,
        security_descriptor: *mut *mut c_void,
        security_descriptor_size: *mut u32,
    ) -> i32;
    fn StartServiceCtrlDispatcherW(lp_service_start_table: *const ServiceTableEntryW) -> i32;
    fn RegisterServiceCtrlHandlerExW(
        lp_service_name: *const u16,
        lp_handler_proc: unsafe extern "system" fn(u32, u32, *mut c_void, *mut c_void) -> u32,
        lp_context: *mut c_void,
    ) -> *mut c_void;
    fn SetServiceStatus(
        h_service_status: *mut c_void,
        lp_service_status: *const ServiceStatus,
    ) -> i32;
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// Возвращает `true`, если текущий процесс уже запущен с правами администратора (elevated).
pub(crate) fn is_process_elevated() -> bool {
    unsafe {
        let mut token: *mut c_void = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TokenElevation { token_is_elevated: 0 };
        let mut ret_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TOKEN_ELEVATION_CLASS,
            (&mut elevation as *mut TokenElevation).cast::<c_void>(),
            std::mem::size_of::<TokenElevation>() as u32,
            &mut ret_len,
        );
        let _ = CloseHandle(token);
        ok != 0 && elevation.token_is_elevated != 0
    }
}

// ---------------------------------------------------------------------------
// IPC-протокол (JSON-строка с завершающим '\n')
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Ping,
    Start {
        config_path: String,
        #[serde(default)]
        extra_args: Vec<String>,
    },
    Stop,
}

#[derive(Debug, Serialize, Deserialize)]
struct Response {
    ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl Response {
    fn ok() -> Self {
        Self { ok: true, pid: None, error: None }
    }

    fn ok_pid(pid: u32) -> Self {
        Self { ok: true, pid: Some(pid), error: None }
    }

    fn err(msg: impl Into<String>) -> Self {
        Self { ok: false, pid: None, error: Some(msg.into()) }
    }
}

// ---------------------------------------------------------------------------
// Клиентская часть (вызывается из GUI-процесса)
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub(crate) enum ServiceError {
    /// Служба не установлена или не запущена (можно пробовать fallback).
    Unavailable(String),
    /// Служба ответила, но операция завершилась ошибкой.
    Failed(String),
}

fn send_request(req: &Request) -> Result<Response, ServiceError> {
    let pipe_wide = to_wide(PIPE_NAME);
    let mut file = None;
    let mut last_err = None;

    for _ in 0..10 {
        match OpenOptions::new().read(true).write(true).open(PIPE_NAME) {
            Ok(f) => {
                file = Some(f);
                break;
            }
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                unsafe {
                    let _ = WaitNamedPipeW(pipe_wide.as_ptr(), 1500);
                }
                last_err = Some(e);
            }
            Err(e) => {
                last_err = Some(e);
                break;
            }
        }
    }

    let mut file = file.ok_or_else(|| {
        ServiceError::Unavailable(format!(
            "Служба {} недоступна: {}",
            SERVICE_NAME,
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "не удалось открыть pipe".to_string())
        ))
    })?;

    let mut payload = serde_json::to_string(req)
        .map_err(|e| ServiceError::Failed(e.to_string()))?;
    payload.push('\n');
    file.write_all(payload.as_bytes())
        .map_err(|e| ServiceError::Failed(format!("Ошибка записи в pipe службы: {e}")))?;
    file.flush()
        .map_err(|e| ServiceError::Failed(format!("Ошибка flush pipe службы: {e}")))?;

    let mut reader = BufReader::new(file);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|e| ServiceError::Failed(format!("Ошибка чтения ответа службы: {e}")))?;
    if line.trim().is_empty() {
        return Err(ServiceError::Failed("Служба закрыла соединение без ответа".to_string()));
    }
    serde_json::from_str::<Response>(line.trim())
        .map_err(|e| ServiceError::Failed(format!("Некорректный ответ службы: {e}")))
}

/// Запускает `sing-box.exe` через службу `UltunnelService` (без UAC).
pub(crate) fn service_start_singbox(
    config_path: &str,
    extra_args: &[String],
) -> Result<u32, ServiceError> {
    let resp = send_request(&Request::Start {
        config_path: config_path.to_string(),
        extra_args: extra_args.to_vec(),
    })?;
    if resp.ok {
        Ok(resp.pid.unwrap_or(0))
    } else {
        Err(ServiceError::Failed(
            resp.error
                .unwrap_or_else(|| "Служба не смогла запустить sing-box".to_string()),
        ))
    }
}

/// Останавливает `sing-box.exe` через службу `UltunnelService` (без UAC).
pub(crate) fn service_stop_singbox() -> Result<(), ServiceError> {
    let resp = send_request(&Request::Stop)?;
    if resp.ok {
        Ok(())
    } else {
        Err(ServiceError::Failed(
            resp.error
                .unwrap_or_else(|| "Служба не смогла остановить sing-box".to_string()),
        ))
    }
}

// ---------------------------------------------------------------------------
// Серверная часть (режим `--service`, запускается Windows SCM)
// ---------------------------------------------------------------------------

static STATUS_HANDLE: AtomicIsize = AtomicIsize::new(0);
static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
static MANAGED_CHILD: Mutex<Option<Child>> = Mutex::new(None);

fn report_status(state: u32, exit_code: u32, wait_hint: u32) {
    let raw = STATUS_HANDLE.load(Ordering::SeqCst);
    if raw == 0 {
        return;
    }
    let controls = if state == SERVICE_RUNNING {
        SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
    } else {
        0
    };
    let status = ServiceStatus {
        dw_service_type: SERVICE_WIN32_OWN_PROCESS,
        dw_current_state: state,
        dw_controls_accepted: controls,
        dw_win32_exit_code: exit_code,
        dw_service_specific_exit_code: 0,
        dw_check_point: 0,
        dw_wait_hint: wait_hint,
    };
    unsafe {
        let _ = SetServiceStatus(raw as *mut c_void, &status);
    }
}

fn wake_pipe_server() {
    let _ = OpenOptions::new().read(true).write(true).open(PIPE_NAME);
}

unsafe extern "system" fn service_ctrl_handler(
    control: u32,
    _event_type: u32,
    _event_data: *mut c_void,
    _context: *mut c_void,
) -> u32 {
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            report_status(SERVICE_STOP_PENDING, NO_ERROR, 5000);
            STOP_REQUESTED.store(true, Ordering::SeqCst);
            wake_pipe_server();
            NO_ERROR
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR,
        _ => ERROR_CALL_NOT_IMPLEMENTED,
    }
}

fn validate_extra_args(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Ok(());
    }
    if args.len() == 2 && args[0] == "--crash-log" && !args[1].is_empty() {
        return Ok(());
    }
    Err("Недопустимые аргументы запуска sing-box".to_string())
}

fn singbox_binary_path() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let dir = exe
        .parent()
        .ok_or_else(|| "Не удалось определить папку службы".to_string())?;
    let bin = dir.join("sing-box.exe");
    if !bin.is_file() {
        return Err(format!("sing-box.exe не найден: {}", bin.display()));
    }
    Ok(bin)
}

fn stop_managed_singbox() {
    if let Ok(mut guard) = MANAGED_CHILD.lock() {
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    // На случай если sing-box.exe остался от прошлого запуска службы.
    let _ = Command::new("taskkill")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["/IM", "sing-box.exe", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn start_managed_singbox(config_path: &str, extra_args: &[String]) -> Result<u32, String> {
    let cfg = Path::new(config_path);
    if !cfg.is_file() {
        return Err(format!("Файл конфигурации не найден: {}", cfg.display()));
    }
    let ext_ok = cfg
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("json"))
        .unwrap_or(false);
    if !ext_ok {
        return Err("Ожидается JSON-файл конфигурации sing-box".to_string());
    }
    validate_extra_args(extra_args)?;

    let bin = singbox_binary_path()?;
    stop_managed_singbox();

    let mut cmd = Command::new(&bin);
    cmd.arg("run")
        .arg("-c")
        .arg(cfg)
        .args(extra_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    if let Some(dir) = bin.parent() {
        cmd.current_dir(dir);
    }

    let child = cmd
        .spawn()
        .map_err(|e| format!("Не удалось запустить sing-box.exe: {e}"))?;
    let pid = child.id();
    if let Ok(mut guard) = MANAGED_CHILD.lock() {
        *guard = Some(child);
    }
    Ok(pid)
}

fn handle_request(req: Request) -> Response {
    match req {
        Request::Ping => Response::ok(),
        Request::Start {
            config_path,
            extra_args,
        } => match start_managed_singbox(&config_path, &extra_args) {
            Ok(pid) => Response::ok_pid(pid),
            Err(e) => Response::err(e),
        },
        Request::Stop => {
            stop_managed_singbox();
            Response::ok()
        }
    }
}

unsafe fn read_line_from_pipe(handle: *mut c_void) -> Option<String> {
    let mut data = Vec::with_capacity(512);
    let mut buf = [0u8; 512];
    while data.len() < 32 * 1024 {
        let mut read: u32 = 0;
        let ok = ReadFile(
            handle,
            buf.as_mut_ptr(),
            buf.len() as u32,
            &mut read,
            ptr::null_mut(),
        );
        if ok == 0 || read == 0 {
            break;
        }
        let chunk = &buf[..read as usize];
        if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
            data.extend_from_slice(&chunk[..pos]);
            break;
        }
        data.extend_from_slice(chunk);
    }
    if data.is_empty() {
        return None;
    }
    String::from_utf8(data).ok()
}

unsafe fn write_response_to_pipe(handle: *mut c_void, resp: &Response) {
    let Ok(mut json) = serde_json::to_string(resp) else {
        return;
    };
    json.push('\n');
    let bytes = json.as_bytes();
    let mut written: u32 = 0;
    let _ = WriteFile(
        handle,
        bytes.as_ptr(),
        bytes.len() as u32,
        &mut written,
        ptr::null_mut(),
    );
    let _ = FlushFileBuffers(handle);
}

unsafe fn create_pipe_instance() -> *mut c_void {
    let pipe_wide = to_wide(PIPE_NAME);
    let sddl_wide = to_wide(PIPE_SDDL);
    let mut sd: *mut c_void = ptr::null_mut();

    let sa = if ConvertStringSecurityDescriptorToSecurityDescriptorW(
        sddl_wide.as_ptr(),
        SDDL_REVISION_1,
        &mut sd,
        ptr::null_mut(),
    ) != 0
    {
        Some(SecurityAttributes {
            n_length: std::mem::size_of::<SecurityAttributes>() as u32,
            lp_security_descriptor: sd,
            b_inherit_handle: 0,
        })
    } else {
        None
    };

    let sa_ptr = sa
        .as_ref()
        .map_or(ptr::null(), |s| s as *const SecurityAttributes);

    let handle = CreateNamedPipeW(
        pipe_wide.as_ptr(),
        PIPE_ACCESS_DUPLEX,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
        4,
        16 * 1024,
        16 * 1024,
        0,
        sa_ptr,
    );

    if !sd.is_null() {
        let _ = LocalFree(sd);
    }

    handle
}

fn run_pipe_loop() {
    // Держим дескриптор Named Pipe открытым на всё время жизни службы:
    // между запросами делаем только DisconnectNamedPipe, чтобы у клиентов не возникало
    // окно с ERROR_FILE_NOT_FOUND при последовательных запросах.
    let mut handle: *mut c_void = INVALID_HANDLE_VALUE;

    while !STOP_REQUESTED.load(Ordering::SeqCst) {
        unsafe {
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                handle = create_pipe_instance();
                if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
            }

            let connected = ConnectNamedPipe(handle, ptr::null_mut()) != 0
                || GetLastError() == ERROR_PIPE_CONNECTED;

            if !connected {
                let _ = CloseHandle(handle);
                handle = INVALID_HANDLE_VALUE;
                continue;
            }

            if !STOP_REQUESTED.load(Ordering::SeqCst) {
                if let Some(line) = read_line_from_pipe(handle) {
                    let resp = match serde_json::from_str::<Request>(line.trim()) {
                        Ok(req) => handle_request(req),
                        Err(e) => Response::err(format!("Некорректный запрос: {e}")),
                    };
                    write_response_to_pipe(handle, &resp);
                }
            }

            let _ = DisconnectNamedPipe(handle);
        }
    }

    if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
        unsafe {
            let _ = CloseHandle(handle);
        }
    }
    stop_managed_singbox();
}

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) {
    let name_wide = to_wide(SERVICE_NAME);
    let handle = RegisterServiceCtrlHandlerExW(
        name_wide.as_ptr(),
        service_ctrl_handler,
        ptr::null_mut(),
    );
    if handle.is_null() {
        return;
    }
    STATUS_HANDLE.store(handle as isize, Ordering::SeqCst);
    report_status(SERVICE_START_PENDING, NO_ERROR, 3000);
    report_status(SERVICE_RUNNING, NO_ERROR, 0);

    run_pipe_loop();

    report_status(SERVICE_STOPPED, NO_ERROR, 0);
}

/// Точка входа службы Windows (`ultunnel-desktop.exe --service`).
pub(crate) fn run_service() {
    let name_wide = to_wide(SERVICE_NAME);
    let table = [
        ServiceTableEntryW {
            lp_service_name: name_wide.as_ptr(),
            lp_service_proc: Some(service_main),
        },
        ServiceTableEntryW {
            lp_service_name: ptr::null(),
            lp_service_proc: None,
        },
    ];
    unsafe {
        let _ = StartServiceCtrlDispatcherW(table.as_ptr());
    }
}
