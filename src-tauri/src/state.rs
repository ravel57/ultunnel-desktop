//! Общее состояние приложения и глобальные флаги.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Child;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU16;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::AppHandle;
use tauri::State;
use tracing_appender::non_blocking::WorkerGuard;

use crate::api::ProxyConfig;
use crate::settings::LocalSettings;

pub(crate) static APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();

pub(crate) static EXITING: AtomicBool = AtomicBool::new(false);

pub struct AppState {
    pub settings_path: PathBuf,
    pub configs_path: PathBuf,
    pub settings: Mutex<LocalSettings>,
    pub configs: Mutex<Vec<ProxyConfig>>,
    pub running: AtomicBool,
    pub(crate) connected_since_ms: Mutex<Option<u64>>,
    /// Дочерний процесс sing-box, запущенный без повышения прав (режим прокси,
    /// проверка профилей или Linux при запуске от root).
    pub singbox_child: Mutex<Option<Child>>,
    /// Windows Job Object с `KILL_ON_JOB_CLOSE`: гарантирует завершение непривилегированного
    /// `sing-box.exe` ядром ОС даже при аварийном падении или снятии задачи в Диспетчере задач.
    #[cfg(target_os = "windows")]
    pub singbox_job: Mutex<Option<crate::singbox::process::WinJobObject>>,
    /// Режим, в котором запущено текущее ядро ("proxy" или "tun"), чтобы при
    /// остановке/переключении режима корректно завершать процесс нужным способом.
    pub running_mode: Mutex<Option<String>>,
    pub log_guard: Mutex<Option<WorkerGuard>>,
    /// Размер sing-box.log на момент последнего запуска ядра: всё, что дописано
    /// после этой позиции, относится к текущему запуску (нужно для разбора причин сбоя).
    pub singbox_log_offset: AtomicU64,
    /// Защита от параллельного запуска sing-box: true, пока singbox_start_platform
    /// выполняется, чтобы повторный вызов (например двойной клик) не поднял второй процесс.
    pub singbox_starting: AtomicBool,
    /// Активные локальные SOCKS5-порты по имени профиля (`profile -> port`) для браузерного плагина.
    pub profile_socks_ports: Mutex<BTreeMap<String, u16>>,
    /// Локальный порт mixed-инбаунда (127.0.0.1:port), направляющего трафик в активный VPN-туннель
    /// поверх direct-правил (используется для резервной загрузки обновлений через VPN).
    pub tunnel_proxy_port: AtomicU16,
}

impl AppState {
    pub(crate) fn set_running(&self, running: bool) {
        let mut connected_since = self.connected_since_ms.lock().unwrap();
        if running {
            connected_since.get_or_insert_with(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64
            });
        } else {
            *connected_since = None;
            self.tunnel_proxy_port.store(0, Ordering::Relaxed);
        }
        self.running.store(running, Ordering::Relaxed);
    }

    pub(crate) fn set_tunnel_proxy_port(&self, port: Option<u16>) {
        self.tunnel_proxy_port
            .store(port.unwrap_or(0), Ordering::Relaxed);
    }

    pub(crate) fn tunnel_proxy_port(&self) -> Option<u16> {
        if !self.running.load(Ordering::Relaxed) {
            return None;
        }
        let port = self.tunnel_proxy_port.load(Ordering::Relaxed);
        (port != 0).then_some(port)
    }

    pub(crate) fn connection_state(&self) -> (bool, Option<u64>) {
        let connected_since = self.connected_since_ms.lock().unwrap();
        (self.running.load(Ordering::Relaxed), *connected_since)
    }

    pub(crate) fn set_running_mode(&self, mode: Option<&str>) {
        *self.running_mode.lock().unwrap() = mode.map(str::to_string);
    }

    pub(crate) fn take_running_mode(&self) -> Option<String> {
        self.running_mode.lock().unwrap().take()
    }

    pub(crate) fn has_unprivileged_child(&self) -> bool {
        self.singbox_child.lock().unwrap().is_some()
    }

    pub(crate) fn set_profile_socks_ports(&self, ports: BTreeMap<String, u16>) {
        *self.profile_socks_ports.lock().unwrap() = ports;
    }

    pub(crate) fn clear_profile_socks_ports(&self) {
        self.profile_socks_ports.lock().unwrap().clear();
    }

    pub(crate) fn profile_socks_ports_snapshot(&self) -> BTreeMap<String, u16> {
        self.profile_socks_ports.lock().unwrap().clone()
    }
}

pub(crate) type SharedState<'a> = State<'a, Arc<AppState>>;
