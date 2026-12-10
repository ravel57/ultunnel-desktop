//! Общее состояние приложения и глобальные флаги.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::AppHandle;
use tauri::State;
use tauri_plugin_shell::process::CommandChild;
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
    pub singbox: Mutex<Option<CommandChild>>,
    pub log_guard: Mutex<Option<WorkerGuard>>,
    /// Размер sing-box.log на момент последнего запуска ядра: всё, что дописано
    /// после этой позиции, относится к текущему запуску (нужно для разбора причин сбоя).
    pub singbox_log_offset: AtomicU64,
    /// Защита от параллельного запуска sing-box: true, пока singbox_start_platform
    /// выполняется, чтобы повторный вызов (например двойной клик) не поднял второй процесс.
    pub singbox_starting: AtomicBool,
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
        }
        self.running.store(running, Ordering::Relaxed);
    }

    pub(crate) fn connection_state(&self) -> (bool, Option<u64>) {
        let connected_since = self.connected_since_ms.lock().unwrap();
        (self.running.load(Ordering::Relaxed), *connected_since)
    }
}

pub(crate) type SharedState<'a> = State<'a, Arc<AppState>>;
