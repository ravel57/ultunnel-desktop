//! Windows: гарантированный единственный экземпляр приложения.
//!
//! Почему не только `tauri-plugin-single-instance`:
//! 1. Плагин не выходит из процесса, если `CreateMutexW` вернул `ERROR_ACCESS_DENIED`
//!    (например, один экземпляр запущен с правами администратора, а второй — обычным пользователем).
//! 2. Плагин не выходит, если `FindWindowW` вернул NULL (гонка на старте или скрытое окно).
//! 3. `WM_COPYDATA` блокируется UIPI между процессами с разным уровнем привилегий.
//!
//! Здесь мьютекс и событие создаются в пространстве `Local\` с открытым DACL в рамках
//! текущей пользовательской сессии ещё до инициализации Tauri/WebView2: второй экземпляр
//! гарантированно будит первый и сразу завершается.

#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicIsize;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tauri::AppHandle;
use tracing::info;
use tracing::warn;

use crate::state::EXITING;

const MUTEX_NAME: &str = "Local\\ru.ravel.ultunnel-desktop.single-instance.mutex";
const ACTIVATE_EVENT_NAME: &str = "Local\\ru.ravel.ultunnel-desktop.single-instance.activate";

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_ALREADY_EXISTS: u32 = 183;
const EVENT_MODIFY_STATE: u32 = 0x0002;
const INFINITE: u32 = 0xFFFF_FFFF;
const WAIT_OBJECT_0: u32 = 0;
const ASFW_ANY: u32 = 0xFFFF_FFFF;
const SECURITY_DESCRIPTOR_REVISION: u32 = 1;

#[repr(C)]
struct SecurityAttributes {
    n_length: u32,
    lp_security_descriptor: *mut c_void,
    b_inherit_handle: i32,
}

#[repr(C)]
struct SecurityDescriptor {
    // 64 bytes is larger than SECURITY_DESCRIPTOR on both 32-bit (20B) and 64-bit (40B) Windows.
    _opaque: [u64; 8],
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(
        lp_mutex_attributes: *const SecurityAttributes,
        b_initial_owner: i32,
        lp_name: *const u16,
    ) -> *mut c_void;
    fn ReleaseMutex(h_mutex: *mut c_void) -> i32;
    fn CreateEventW(
        lp_event_attributes: *const SecurityAttributes,
        b_manual_reset: i32,
        b_initial_state: i32,
        lp_name: *const u16,
    ) -> *mut c_void;
    fn OpenEventW(dw_desired_access: u32, b_inherit_handle: i32, lp_name: *const u16) -> *mut c_void;
    fn SetEvent(h_event: *mut c_void) -> i32;
    fn WaitForSingleObject(h_handle: *mut c_void, dw_milliseconds: u32) -> u32;
    fn CloseHandle(h_object: *mut c_void) -> i32;
    fn GetLastError() -> u32;
}

#[link(name = "advapi32")]
extern "system" {
    fn InitializeSecurityDescriptor(
        p_security_descriptor: *mut c_void,
        dw_revision: u32,
    ) -> i32;
    fn SetSecurityDescriptorDacl(
        p_security_descriptor: *mut c_void,
        b_dacl_present: i32,
        p_dacl: *mut c_void,
        b_dacl_defaulted: i32,
    ) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn AllowSetForegroundWindow(dw_process_id: u32) -> i32;
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// Строит `SECURITY_ATTRIBUTES` с пустым (NULL) DACL для объектов в `Local\`:
/// позволяет экземплярам с разным уровнем UAC в той же пользовательской сессии
/// обнаруживать мьютекс и отправлять сигнал активации.
unsafe fn build_session_security_attrs(
    sd: &mut SecurityDescriptor,
) -> Option<SecurityAttributes> {
    let sd_ptr = (sd as *mut SecurityDescriptor).cast::<c_void>();
    if InitializeSecurityDescriptor(sd_ptr, SECURITY_DESCRIPTOR_REVISION) == 0 {
        return None;
    }
    if SetSecurityDescriptorDacl(sd_ptr, 1, ptr::null_mut(), 0) == 0 {
        return None;
    }
    Some(SecurityAttributes {
        n_length: std::mem::size_of::<SecurityAttributes>() as u32,
        lp_security_descriptor: sd_ptr,
        b_inherit_handle: 0,
    })
}

fn signal_existing_instance() {
    let event_name = to_wide(ACTIVATE_EVENT_NAME);
    unsafe {
        // Разрешаем уже запущенному процессу вывести своё окно на передний план.
        let _ = AllowSetForegroundWindow(ASFW_ANY);

        // Если первый экземпляр только стартует, его событие может появиться через несколько мс.
        for _ in 0..20 {
            let handle = OpenEventW(EVENT_MODIFY_STATE, 0, event_name.as_ptr());
            if !handle.is_null() {
                let _ = SetEvent(handle);
                let _ = CloseHandle(handle);
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

pub(crate) struct WindowsSingleInstance {
    mutex: AtomicIsize,
    event: AtomicIsize,
    listener_started: AtomicBool,
    closed: AtomicBool,
}

impl WindowsSingleInstance {
    /// Пытается стать единственным экземпляром приложения.
    /// Возвращает `None`, если другой экземпляр уже запущен (после отправки ему сигнала
    /// показать окно) — вызывающий код должен немедленно завершить процесс.
    pub(crate) fn acquire_or_activate() -> Option<Self> {
        let mutex_name = to_wide(MUTEX_NAME);
        let event_name = to_wide(ACTIVATE_EVENT_NAME);

        let mut sd = SecurityDescriptor { _opaque: [0; 8] };
        unsafe {
            let sa = build_session_security_attrs(&mut sd);
            let sa_ptr = sa.as_ref().map_or(ptr::null(), |s| s as *const SecurityAttributes);

            let hmutex = CreateMutexW(sa_ptr, 1, mutex_name.as_ptr());
            let err = GetLastError();

            if hmutex.is_null() {
                if err == ERROR_ACCESS_DENIED {
                    signal_existing_instance();
                    return None;
                }
                // Неожиданная системная ошибка — не блокируем запуск.
                eprintln!("Не удалось создать single-instance мьютекс (err={err})");
                return Some(Self {
                    mutex: AtomicIsize::new(0),
                    event: AtomicIsize::new(0),
                    listener_started: AtomicBool::new(false),
                    closed: AtomicBool::new(false),
                });
            }

            if err == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(hmutex);
                signal_existing_instance();
                return None;
            }

            let hevent = CreateEventW(sa_ptr, 0, 0, event_name.as_ptr());
            Some(Self {
                mutex: AtomicIsize::new(hmutex as isize),
                event: AtomicIsize::new(hevent as isize),
                listener_started: AtomicBool::new(false),
                closed: AtomicBool::new(false),
            })
        }
    }

    /// Запускает фоновый поток, который при повторном запуске приложения
    /// выводит главное окно текущего экземпляра на передний план.
    pub(crate) fn spawn_activation_listener(self: &Arc<Self>, app: AppHandle) {
        let event_raw = self.event.load(Ordering::SeqCst);
        if event_raw == 0 {
            return;
        }
        if self.listener_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let guard = Arc::clone(self);
        if let Err(e) = std::thread::Builder::new()
            .name("win-single-instance".to_string())
            .spawn(move || {
                loop {
                    let h = guard.event.load(Ordering::SeqCst);
                    if h == 0 || guard.closed.load(Ordering::SeqCst) || EXITING.load(Ordering::SeqCst) {
                        break;
                    }
                    let wait = unsafe { WaitForSingleObject(h as *mut c_void, INFINITE) };
                    if guard.closed.load(Ordering::SeqCst) || EXITING.load(Ordering::SeqCst) {
                        break;
                    }
                    if wait != WAIT_OBJECT_0 {
                        warn!("win-single-instance: WaitForSingleObject вернул {wait}");
                        break;
                    }
                    info!("Повторный запуск приложения (Windows) — показываем существующее окно");
                    let app_main = app.clone();
                    let _ = app.run_on_main_thread(move || {
                        crate::show_main_window(&app_main);
                    });
                }
                let hevent = guard.event.swap(0, Ordering::SeqCst);
                if hevent != 0 {
                    unsafe {
                        let _ = CloseHandle(hevent as *mut c_void);
                    }
                }
            })
        {
            self.listener_started.store(false, Ordering::SeqCst);
            warn!("Не удалось запустить поток single-instance на Windows: {}", e);
        }
    }

    pub(crate) fn shutdown(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        if self.listener_started.load(Ordering::SeqCst) {
            let hevent = self.event.load(Ordering::SeqCst);
            if hevent != 0 {
                unsafe {
                    let _ = SetEvent(hevent as *mut c_void);
                }
            }
        } else {
            let hevent = self.event.swap(0, Ordering::SeqCst);
            if hevent != 0 {
                unsafe {
                    let _ = CloseHandle(hevent as *mut c_void);
                }
            }
        }
        let hmutex = self.mutex.swap(0, Ordering::SeqCst);
        if hmutex != 0 {
            unsafe {
                let _ = ReleaseMutex(hmutex as *mut c_void);
                let _ = CloseHandle(hmutex as *mut c_void);
            }
        }
    }
}

impl Drop for WindowsSingleInstance {
    fn drop(&mut self) {
        self.shutdown();
    }
}
