//! Статистика для дашборда из Clash API.

use std::sync::Mutex;
#[cfg(not(target_os = "macos"))]
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicI64;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use futures_util::StreamExt;
use serde::Deserialize;
use serde::Serialize;
#[cfg(not(target_os = "macos"))]
use sysinfo::ProcessRefreshKind;
#[cfg(not(target_os = "macos"))]
use sysinfo::ProcessesToUpdate;
#[cfg(not(target_os = "macos"))]
use sysinfo::System;
use tauri::AppHandle;
use tracing::info;
use tracing::warn;

use crate::singbox::clash_api_client;
use crate::singbox::clash_api_secret;
use crate::singbox::clash_api_url;
use crate::singbox::clash_stream_client;
use crate::singbox::process::VersionResponse;
use crate::state::EXITING;

/// Если UI не запрашивал статистику дольше 10 с, фоновый стрим /traffic закрывается.
const TRAFFIC_IDLE_TIMEOUT_MS: u64 = 10_000;

// Дашборд опрашивается часто: логируем только смену состояния «доступен/недоступен»,
// иначе при остановленном ядре лог забьётся одинаковыми ошибками.
pub(crate) static DASHBOARD_FAILING: AtomicBool = AtomicBool::new(false);

static TRAFFIC_TASK_RUNNING: AtomicBool = AtomicBool::new(false);
static LAST_POLL_MS: AtomicU64 = AtomicU64::new(0);
static LAST_UP_BPS: AtomicI64 = AtomicI64::new(0);
static LAST_DOWN_BPS: AtomicI64 = AtomicI64::new(0);
static CACHED_VERSION: Mutex<Option<String>> = Mutex::new(None);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DashboardStats {
    up_bps: i64,
    down_bps: i64,
    upload_total: u64,
    download_total: u64,
    active_connections: usize,
    memory_mb: u64,
    core_version: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TrafficResponse {
    up: i64,
    down: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConnectionsResponse {
    connections: Option<Vec<serde_json::Value>>,
    upload_total: Option<u64>,
    download_total: Option<u64>,
}

/// Поддерживает одно долгоживущее соединение к `/traffic` вместо переоткрытия
/// нового TCP-сокета на каждую секунду (убирает накопление `TIME_WAIT`).
fn ensure_traffic_stream() {
    if TRAFFIC_TASK_RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    tauri::async_runtime::spawn(async {
        let client = clash_stream_client();
        loop {
            if EXITING.load(Ordering::SeqCst)
                || now_ms().saturating_sub(LAST_POLL_MS.load(Ordering::Relaxed))
                    > TRAFFIC_IDLE_TIMEOUT_MS
            {
                break;
            }

            let resp = match client
                .get(clash_api_url("/traffic"))
                .bearer_auth(clash_api_secret())
                .send()
                .await
            {
                Ok(r) if r.status().is_success() => r,
                _ => {
                    LAST_UP_BPS.store(0, Ordering::Relaxed);
                    LAST_DOWN_BPS.store(0, Ordering::Relaxed);
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    continue;
                }
            };

            let mut stream = resp.bytes_stream();
            let mut buffer = String::new();
            loop {
                if EXITING.load(Ordering::SeqCst)
                    || now_ms().saturating_sub(LAST_POLL_MS.load(Ordering::Relaxed))
                        > TRAFFIC_IDLE_TIMEOUT_MS
                {
                    break;
                }
                match tokio::time::timeout(Duration::from_secs(3), stream.next()).await {
                    Ok(Some(Ok(chunk))) => {
                        buffer.push_str(&String::from_utf8_lossy(&chunk));
                        while let Some(pos) = buffer.find('\n') {
                            let line = buffer[..pos].trim();
                            if !line.is_empty() {
                                if let Ok(t) = serde_json::from_str::<TrafficResponse>(line) {
                                    LAST_UP_BPS.store(t.up, Ordering::Relaxed);
                                    LAST_DOWN_BPS.store(t.down, Ordering::Relaxed);
                                }
                            }
                            buffer.drain(..=pos);
                        }
                        if buffer.len() > 16 * 1024 {
                            buffer.clear();
                        }
                    }
                    _ => break,
                }
            }

            LAST_UP_BPS.store(0, Ordering::Relaxed);
            LAST_DOWN_BPS.store(0, Ordering::Relaxed);
            if !EXITING.load(Ordering::SeqCst)
                && now_ms().saturating_sub(LAST_POLL_MS.load(Ordering::Relaxed))
                    <= TRAFFIC_IDLE_TIMEOUT_MS
            {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }

        LAST_UP_BPS.store(0, Ordering::Relaxed);
        LAST_DOWN_BPS.store(0, Ordering::Relaxed);
        TRAFFIC_TASK_RUNNING.store(false, Ordering::SeqCst);
    });
}

#[tauri::command]
pub async fn get_dashboard_stats(_app: AppHandle) -> Result<DashboardStats, String> {
    LAST_POLL_MS.store(now_ms(), Ordering::Relaxed);
    let client = clash_api_client();

    let connections_resp = match client
        .get(clash_api_url("/connections"))
        .bearer_auth(clash_api_secret())
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            if let Ok(mut v) = CACHED_VERSION.lock() {
                *v = None;
            }
            if !DASHBOARD_FAILING.swap(true, Ordering::Relaxed) {
                warn!(
                    "Статистика недоступна: Clash API (/connections) ответил HTTP {}",
                    r.status()
                );
            }
            return Err(format!("connections request failed: HTTP {}", r.status()));
        }
        Err(e) => {
            if let Ok(mut v) = CACHED_VERSION.lock() {
                *v = None;
            }
            if !DASHBOARD_FAILING.swap(true, Ordering::Relaxed) {
                warn!(
                    "Статистика недоступна: запрос к Clash API (/connections) не удался: {}",
                    e
                );
            }
            return Err(format!("connections request failed: {}", e));
        }
    };

    let connections = match connections_resp.json::<ConnectionsResponse>().await {
        Ok(c) => c,
        Err(e) => {
            if let Ok(mut v) = CACHED_VERSION.lock() {
                *v = None;
            }
            if !DASHBOARD_FAILING.swap(true, Ordering::Relaxed) {
                warn!(
                    "Статистика недоступна: Clash API ({}) вернул некорректный JSON: {}",
                    clash_api_url("/connections"),
                    e
                );
            }
            return Err(format!("connections parse failed: {}", e));
        }
    };

    if DASHBOARD_FAILING.swap(false, Ordering::Relaxed) {
        info!("Статистика снова доступна: Clash API отвечает");
    }

    ensure_traffic_stream();

    let cached_version = CACHED_VERSION.lock().ok().and_then(|v| v.clone());
    let version = match cached_version {
        Some(v) => Some(v),
        None => match client
            .get(clash_api_url("/version"))
            .bearer_auth(clash_api_secret())
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => match resp.json::<VersionResponse>().await {
                Ok(v) => {
                    if let Ok(mut cache) = CACHED_VERSION.lock() {
                        *cache = v.version.clone();
                    }
                    v.version
                }
                Err(_) => None,
            },
            _ => None,
        },
    };

    let memory_mb = current_singbox_memory_mb();

    Ok(DashboardStats {
        up_bps: LAST_UP_BPS.load(Ordering::Relaxed),
        down_bps: LAST_DOWN_BPS.load(Ordering::Relaxed),
        upload_total: connections.upload_total.unwrap_or_default(),
        download_total: connections.download_total.unwrap_or_default(),
        active_connections: connections.connections.unwrap_or_default().len(),
        memory_mb,
        core_version: version,
    })
}

pub(crate) fn current_singbox_memory_mb() -> u64 {
    #[cfg(target_os = "macos")]
    {
        return 0;
    }

    #[cfg(not(target_os = "macos"))]
    {
        static SYS: OnceLock<Mutex<System>> = OnceLock::new();
        let mutex = SYS.get_or_init(|| Mutex::new(System::new()));
        let Ok(mut sys) = mutex.lock() else {
            return 0;
        };
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_memory(),
        );

        let total_bytes: u64 = sys
            .processes()
            .values()
            .filter(|p| {
                let name = p.name().to_string_lossy().to_ascii_lowercase();
                name == "sing-box" || name == "sing-box.exe"
            })
            .map(|p| p.memory())
            .sum();

        total_bytes / 1024 / 1024
    }
}
