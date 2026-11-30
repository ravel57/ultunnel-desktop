//! Всё, что связано с ядром sing-box: конфиг, DNS, маршрутизация, процесс, диагностика.

pub mod config;
pub mod connections;
pub mod diagnostics;
pub mod dns;
pub mod process;
pub mod profile_check;
pub mod routing;
pub mod routing_io;
pub mod stats;

use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::BuildHasher;
use std::hash::Hasher;
use std::net::TcpListener;
use std::path::Path;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU16;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use sha2::Digest;
use sha2::Sha256;
use tauri::AppHandle;
use tracing::info;
use tracing::warn;

#[cfg(target_os = "macos")]
use crate::helper::singbox_bin_path;

#[cfg(windows)]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x08000000;

/// Предпочтительный порт Clash API (вместо популярного 9090, часто занятого Docker/Prometheus/IT-Tools).
pub(crate) const DEFAULT_CLASH_API_PORT: u16 = 19090;

static CLASH_API_PORT: AtomicU16 = AtomicU16::new(DEFAULT_CLASH_API_PORT);

pub(crate) fn clash_api_port() -> u16 {
    CLASH_API_PORT.load(Ordering::Relaxed)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn set_clash_api_port(port: u16) {
    if port > 0 {
        CLASH_API_PORT.store(port, Ordering::Relaxed);
    }
}

/// Подбирает свободный локальный порт на 127.0.0.1 для Clash API:
/// сначала пробует 19090..=19110, затем любой свободный эфемерный порт ОС.
pub(crate) fn pick_clash_api_port() -> u16 {
    for port in DEFAULT_CLASH_API_PORT..=(DEFAULT_CLASH_API_PORT + 20) {
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            CLASH_API_PORT.store(port, Ordering::Relaxed);
            return port;
        }
    }
    if let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)) {
        if let Ok(addr) = listener.local_addr() {
            let port = addr.port();
            info!("Порты {}..={} заняты, для Clash API выбран порт {}", DEFAULT_CLASH_API_PORT, DEFAULT_CLASH_API_PORT + 20, port);
            CLASH_API_PORT.store(port, Ordering::Relaxed);
            return port;
        }
    }
    clash_api_port()
}

pub(crate) fn clash_api_addr() -> String {
    format!("127.0.0.1:{}", clash_api_port())
}

pub(crate) fn clash_api_url(path: &str) -> String {
    format!("http://127.0.0.1:{}{}", clash_api_port(), path)
}

/// Извлекает порт из `experimental.clash_api.external_controller` (например `"127.0.0.1:19090"`).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn parse_clash_api_port_from_config(cfg: &serde_json::Value) -> Option<u16> {
    let addr = cfg
        .pointer("/experimental/clash_api/external_controller")
        .and_then(|v| v.as_str())?;
    addr.rsplit(':').next()?.parse::<u16>().ok().filter(|&p| p > 0)
}

static CLASH_API_SECRET: OnceLock<String> = OnceLock::new();

fn generate_random_secret() -> String {
    let mut hasher = Sha256::new();
    for _ in 0..4 {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(std::process::id() as u64);
        hasher.update(h.finish().to_le_bytes());
    }
    if let Ok(d) = SystemTime::now().duration_since(UNIX_EPOCH) {
        hasher.update(d.as_nanos().to_le_bytes());
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Загружает или создаёт уникальный локальный секрет Clash API в `app_data_dir/clash-secret`
/// (вместо публичной захардкоженной константы). Персистентность файла позволяет после
/// перезапуска приложения на Windows снова подключиться к уже запущенному `sing-box.exe`.
pub(crate) fn init_clash_api_secret(app_data_dir: &Path) {
    let _ = CLASH_API_SECRET.get_or_init(|| {
        let path = app_data_dir.join("clash-secret");
        if let Ok(existing) = fs::read_to_string(&path) {
            let trimmed = existing.trim();
            if trimmed.len() >= 16 && trimmed.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                return trimmed.to_string();
            }
        }
        let secret = generate_random_secret();
        if let Err(e) = fs::create_dir_all(app_data_dir).and_then(|_| fs::write(&path, &secret)) {
            warn!("Не удалось сохранить clash-secret ({}): {}", path.display(), e);
        } else {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
            }
        }
        secret
    });
}

pub(crate) fn clash_api_secret() -> &'static str {
    CLASH_API_SECRET
        .get_or_init(generate_random_secret)
        .as_str()
}

/// Общий HTTP-клиент для коротких запросов к локальному Clash API (keep-alive + таймауты + no_proxy).
pub(crate) fn clash_api_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_millis(800))
            .timeout(Duration::from_secs(3))
            .pool_max_idle_per_host(2)
            .build()
            .expect("failed to build Clash API reqwest client")
    })
}

/// HTTP-клиент для долгоживущих стримов Clash API (/traffic): без общего request timeout,
/// таймаут чтения контролируется на стороне потребителя потока.
pub(crate) fn clash_stream_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_millis(800))
            .pool_max_idle_per_host(1)
            .build()
            .expect("failed to build Clash stream reqwest client")
    })
}

pub(crate) fn singbox_exe_path(app: &AppHandle) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let name = if cfg!(windows) { "sing-box.exe" } else { "sing-box" };
    let p = dir.join(name);
    if p.exists() {
        return Some(p);
    }
    #[cfg(target_os = "macos")]
    {
        return singbox_bin_path(app).ok();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        None
    }
}

pub mod speed_test;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_clash_api_port_from_config() {
        let cfg = json!({
            "experimental": { "clash_api": { "external_controller": "127.0.0.1:19095" } }
        });
        assert_eq!(parse_clash_api_port_from_config(&cfg), Some(19095));
        assert_eq!(parse_clash_api_port_from_config(&json!({})), None);
    }
}
