//! Linux: привилегированный системный сервис `ultunnel.service` (systemd) для режима TUN
//! и fallback через `pkexec` для систем без systemd.
//!
//! По умолчанию на Linux приложение работает в режиме прокси (`connection_mode = "proxy"`),
//! который вообще не требует `sudo`/root. При выборе режима TUN приложение однократно
//! устанавливает `ultunnel.service` (копируя `sing-box` и `libcronet.so` из AppImage/каталога
//! приложения в `/usr/local/lib/ultunnel/`, что также устраняет ограничение FUSE-маунта
//! AppImage `/tmp/.mount_*`, недоступного для root), после чего запуск, остановка и
//! переподключение TUN работают полностью без `sudo` и без повторных запросов пароля.

#![cfg(any(target_os = "linux", all(unix, test)))]

use std::fs;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Read;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;
use tracing::error;
use tracing::info;
use tracing::warn;

pub(crate) const SERVICE_NAME: &str = "ultunnel.service";
pub(crate) const SERVICE_SCRIPT_VERSION: &str = "1";
pub(crate) const INSTALL_DIR: &str = "/usr/local/lib/ultunnel";
pub(crate) const SOCKET_PATH: &str = "/run/ultunnel/service.sock";

const SERVICE_SCRIPT: &str = include_str!("../linux/ultunnel-service.py");

static PKEXEC_CHILD: Mutex<Option<std::process::Child>> = Mutex::new(None);

#[allow(dead_code)]
pub(crate) fn is_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

// ---------------------------------------------------------------------------
// IPC-протокол Unix-сокета (JSON-строка с завершающим '\n', аналогично windows_service.rs)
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Response {
    pub(crate) ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) running: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) service_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) singbox_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
}

#[derive(Debug)]
#[allow(dead_code)]
pub(crate) enum ServiceError {
    /// Сервис не установлен или не запущен.
    Unavailable(String),
    /// Сервис ответил, но операция завершилась ошибкой.
    Failed(String),
}

fn send_request_to(socket_path: &Path, req: &Request) -> Result<Response, ServiceError> {
    let mut stream = UnixStream::connect(socket_path).map_err(|e| {
        ServiceError::Unavailable(format!(
            "Сервис {} недоступен ({}): {}",
            SERVICE_NAME,
            socket_path.display(),
            e
        ))
    })?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut payload =
        serde_json::to_string(req).map_err(|e| ServiceError::Failed(e.to_string()))?;
    payload.push('\n');
    stream
        .write_all(payload.as_bytes())
        .map_err(|e| ServiceError::Failed(format!("Ошибка записи в сокет сервиса: {e}")))?;
    stream
        .flush()
        .map_err(|e| ServiceError::Failed(format!("Ошибка flush сокета сервиса: {e}")))?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|e| ServiceError::Failed(format!("Ошибка чтения ответа сервиса: {e}")))?;
    if line.trim().is_empty() {
        return Err(ServiceError::Failed(
            "Сервис закрыл соединение без ответа".to_string(),
        ));
    }
    serde_json::from_str::<Response>(line.trim())
        .map_err(|e| ServiceError::Failed(format!("Некорректный ответ сервиса: {e}")))
}

#[allow(dead_code)]
pub(crate) fn service_ping() -> Result<Response, ServiceError> {
    send_request_to(Path::new(SOCKET_PATH), &Request::Ping)
}

#[allow(dead_code)]
pub(crate) fn service_start_singbox(
    config_path: &str,
    extra_args: &[String],
) -> Result<u32, ServiceError> {
    let resp = send_request_to(
        Path::new(SOCKET_PATH),
        &Request::Start {
            config_path: config_path.to_string(),
            extra_args: extra_args.to_vec(),
        },
    )?;
    if resp.ok {
        Ok(resp.pid.unwrap_or(0))
    } else {
        Err(ServiceError::Failed(
            resp.error
                .unwrap_or_else(|| "Сервис не смог запустить sing-box".to_string()),
        ))
    }
}

#[allow(dead_code)]
pub(crate) fn service_stop_singbox() -> Result<(), ServiceError> {
    let resp = send_request_to(Path::new(SOCKET_PATH), &Request::Stop)?;
    if resp.ok {
        Ok(())
    } else {
        Err(ServiceError::Failed(
            resp.error
                .unwrap_or_else(|| "Сервис не смог остановить sing-box".to_string()),
        ))
    }
}

// ---------------------------------------------------------------------------
// Одноразовая установка / обновление systemd-сервиса `ultunnel.service`
// ---------------------------------------------------------------------------

pub(crate) fn file_sha256(path: &Path) -> Result<String, String> {
    let mut f = fs::File::open(path)
        .map_err(|e| format!("Не удалось открыть {}: {}", path.display(), e))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| format!("Ошибка чтения {}: {}", path.display(), e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

pub(crate) fn render_systemd_unit(python3_path: &str) -> String {
    format!(
        "[Unit]\n\
Description=ULtunnel Privileged VPN Service\n\
After=network-online.target\n\
Wants=network-online.target\n\
\n\
[Service]\n\
Type=simple\n\
ExecStart={python3_path} {INSTALL_DIR}/ultunnel-service.py\n\
RuntimeDirectory=ultunnel\n\
RuntimeDirectoryMode=0755\n\
StateDirectory=ultunnel\n\
StateDirectoryMode=0750\n\
WorkingDirectory=/var/lib/ultunnel\n\
Restart=on-failure\n\
RestartSec=2\n\
KillMode=control-group\n\
\n\
[Install]\n\
WantedBy=multi-user.target\n"
    )
}

pub(crate) fn render_install_script() -> String {
    format!(
        "#!/bin/sh\n\
set -eu\n\
STAGE_DIR=\"$1\"\n\
INSTALL_DIR=\"{INSTALL_DIR}\"\n\
UNIT_PATH=\"/etc/systemd/system/{SERVICE_NAME}\"\n\
\n\
systemctl stop {SERVICE_NAME} 2>/dev/null || true\n\
mkdir -p \"$INSTALL_DIR\"\n\
chown root:root \"$INSTALL_DIR\"\n\
chmod 0755 \"$INSTALL_DIR\"\n\
\n\
install -m 0755 -o root -g root \"$STAGE_DIR/sing-box\" \"$INSTALL_DIR/sing-box\"\n\
if [ -f \"$STAGE_DIR/libcronet.so\" ]; then\n\
  install -m 0644 -o root -g root \"$STAGE_DIR/libcronet.so\" \"$INSTALL_DIR/libcronet.so\"\n\
fi\n\
install -m 0755 -o root -g root \"$STAGE_DIR/ultunnel-service.py\" \"$INSTALL_DIR/ultunnel-service.py\"\n\
install -m 0644 -o root -g root \"$STAGE_DIR/ultunnel.service\" \"$UNIT_PATH\"\n\
\n\
systemctl daemon-reload\n\
systemctl enable {SERVICE_NAME}\n\
systemctl restart {SERVICE_NAME}\n"
    )
}

fn find_python3_path() -> Option<String> {
    for candidate in ["/usr/bin/python3", "/bin/python3", "/usr/local/bin/python3"] {
        if Path::new(candidate).is_file() {
            return Some(candidate.to_string());
        }
    }
    let out = Command::new("sh")
        .args(["-c", "command -v python3"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let found = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if found.starts_with('/') && Path::new(&found).is_file() {
        Some(found)
    } else {
        None
    }
}

fn has_systemd() -> bool {
    if !Path::new("/run/systemd/system").is_dir() {
        return false;
    }
    Command::new("systemctl")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Проверяет, находится ли путь внутри FUSE-маунта AppImage (`/tmp/.mount_*` или `$APPDIR`),
/// к которому `root` без `allow_other` получает `EACCES`.
pub(crate) fn is_appimage_fuse_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    if s.contains("/.mount_") {
        return true;
    }
    if let Ok(appdir) = std::env::var("APPDIR") {
        if !appdir.is_empty() && path.starts_with(&appdir) {
            return true;
        }
    }
    false
}

/// RAII-обёртка над временным каталогом установки в `/tmp`, чтобы удалить его после `pkexec`.
struct TempStagingDir(PathBuf);

impl Drop for TempStagingDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Копирует `sing-box`, `libcronet.so` (если есть рядом), скрипт сервиса, unit-файл и `install.sh`
/// в обычный каталог `/tmp/...` с правами 0755/0644, чтобы `root` под `pkexec` мог прочитать файлы
/// даже при запуске из AppImage (FUSE).
fn prepare_install_staging(bin: &Path, python3_path: &str) -> Result<TempStagingDir, String> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "ultunnel-svc-install-{}-{}",
        std::process::id(),
        ts
    ));
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Не удалось создать временный каталог {}: {}", dir.display(), e))?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("chmod {}: {}", dir.display(), e))?;
    let guard = TempStagingDir(dir.clone());

    let dst_bin = dir.join("sing-box");
    fs::copy(bin, &dst_bin)
        .map_err(|e| format!("Не удалось скопировать sing-box в {}: {}", dst_bin.display(), e))?;
    fs::set_permissions(&dst_bin, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("chmod {}: {}", dst_bin.display(), e))?;

    if let Some(parent) = bin.parent() {
        let src_cronet = parent.join("libcronet.so");
        if src_cronet.is_file() {
            let dst_cronet = dir.join("libcronet.so");
            fs::copy(&src_cronet, &dst_cronet).map_err(|e| {
                format!(
                    "Не удалось скопировать libcronet.so в {}: {}",
                    dst_cronet.display(),
                    e
                )
            })?;
            fs::set_permissions(&dst_cronet, fs::Permissions::from_mode(0o644))
                .map_err(|e| format!("chmod {}: {}", dst_cronet.display(), e))?;
        }
    }

    let dst_script = dir.join("ultunnel-service.py");
    fs::write(&dst_script, SERVICE_SCRIPT)
        .map_err(|e| format!("Не удалось записать {}: {}", dst_script.display(), e))?;
    fs::set_permissions(&dst_script, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("chmod {}: {}", dst_script.display(), e))?;

    let dst_unit = dir.join("ultunnel.service");
    fs::write(&dst_unit, render_systemd_unit(python3_path))
        .map_err(|e| format!("Не удалось записать {}: {}", dst_unit.display(), e))?;
    fs::set_permissions(&dst_unit, fs::Permissions::from_mode(0o644))
        .map_err(|e| format!("chmod {}: {}", dst_unit.display(), e))?;

    let dst_install = dir.join("install.sh");
    fs::write(&dst_install, render_install_script())
        .map_err(|e| format!("Не удалось записать {}: {}", dst_install.display(), e))?;
    fs::set_permissions(&dst_install, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("chmod {}: {}", dst_install.display(), e))?;

    Ok(guard)
}

fn ping_matches_current(resp: &Response, expected_sha256: &str) -> bool {
    resp.ok
        && resp.service_version.as_deref() == Some(SERVICE_SCRIPT_VERSION)
        && resp.singbox_sha256.as_deref() == Some(expected_sha256)
}

/// Гарантирует, что системный сервис `ultunnel.service` установлен, запущен и содержит
/// актуальную версию `sing-box` и скрипта сервиса.
///
/// Возвращает:
/// - `Ok(true)` — сервис готов, можно запускать TUN через `service_start_singbox()` без `sudo`/`pkexec`.
/// - `Ok(false)` — на системе нет `systemd` или `python3` (нужен fallback через `pkexec`).
/// - `Err(msg)` — одноразовая установка через `pkexec` отменена пользователем или завершилась ошибкой.
#[allow(dead_code)]
pub(crate) fn ensure_service_installed(bin: &Path) -> Result<bool, String> {
    let expected_sha = file_sha256(bin)?;

    // Быстрый путь: сервис уже запущен и актуален — никаких запросов пароля.
    if let Ok(resp) = service_ping() {
        if ping_matches_current(&resp, &expected_sha) {
            return Ok(true);
        }
        info!(
            "Системный сервис {} требует обновления (версия {:?} -> {}, sing-box sha256 изменился)",
            SERVICE_NAME, resp.service_version, SERVICE_SCRIPT_VERSION
        );
    }

    if !has_systemd() {
        info!("systemd недоступен — используем fallback через pkexec для TUN");
        return Ok(false);
    }
    let Some(python3_path) = find_python3_path() else {
        info!("python3 не найден — используем fallback через pkexec для TUN");
        return Ok(false);
    };

    info!(
        "Одноразовая установка/обновление системного сервиса {} через pkexec",
        SERVICE_NAME
    );
    let staging = prepare_install_staging(bin, &python3_path)?;
    let install_sh = staging.0.join("install.sh");

    let output = Command::new("pkexec")
        .arg("/bin/sh")
        .arg(&install_sh)
        .arg(&staging.0)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            error!("Не удалось запустить pkexec для установки {}: {}", SERVICE_NAME, e);
            format!(
                "Не удалось запустить pkexec для установки сервиса {SERVICE_NAME}: {e}. \
                 Вы можете использовать режим «Прокси» без прав администратора."
            )
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            format!("код выхода {:?}", output.status.code())
        } else {
            stderr
        };
        warn!("Установка {} через pkexec не выполнена: {}", SERVICE_NAME, detail);
        return Err(format!(
            "Установка системного сервиса {SERVICE_NAME} отменена или не удалась ({detail}). \
             Для работы без прав администратора переключитесь на режим «Прокси»."
        ));
    }

    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if let Ok(resp) = service_ping() {
            if ping_matches_current(&resp, &expected_sha) {
                info!("Системный сервис {} установлен и готов к работе", SERVICE_NAME);
                return Ok(true);
            }
        }
        std::thread::sleep(Duration::from_millis(120));
    }

    Err(format!(
        "Сервис {SERVICE_NAME} установлен, но сокет {SOCKET_PATH} не ответил вовремя"
    ))
}

// ---------------------------------------------------------------------------
// Fallback через pkexec (только для систем без systemd / python3)
// ---------------------------------------------------------------------------

/// Копирует `sing-box` и `libcronet.so` из FUSE-маунта AppImage в `/tmp/ultunnel-singbox-<uid>/`,
/// чтобы `root` под `pkexec` мог их запустить без `EACCES`.
fn stage_binary_for_pkexec(bin: &Path) -> Result<(PathBuf, Option<PathBuf>), String> {
    if !is_appimage_fuse_path(bin) {
        return Ok((bin.to_path_buf(), bin.parent().map(Path::to_path_buf)));
    }
    let uid = unsafe { libc::geteuid() };
    let dir = std::env::temp_dir().join(format!("ultunnel-singbox-{uid}"));
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Не удалось создать {}: {}", dir.display(), e))?;
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o755));

    let dst_bin = dir.join("sing-box");
    fs::copy(bin, &dst_bin)
        .map_err(|e| format!("Не удалось скопировать sing-box из AppImage: {e}"))?;
    let _ = fs::set_permissions(&dst_bin, fs::Permissions::from_mode(0o755));

    if let Some(parent) = bin.parent() {
        let src_cronet = parent.join("libcronet.so");
        if src_cronet.is_file() {
            let dst_cronet = dir.join("libcronet.so");
            let _ = fs::copy(&src_cronet, &dst_cronet);
            let _ = fs::set_permissions(&dst_cronet, fs::Permissions::from_mode(0o644));
        }
    }
    Ok((dst_bin, Some(dir)))
}

#[allow(dead_code)]
pub(crate) fn start_singbox_tun_pkexec(
    bin: &Path,
    cfg_path: &str,
    extra_args: &[String],
) -> Result<(), String> {
    let (exec_bin, lib_dir) = stage_binary_for_pkexec(bin)?;
    info!(
        "Запуск sing-box в режиме TUN через pkexec (fallback): bin={}, config={}",
        exec_bin.display(),
        cfg_path
    );
    let mut cmd = Command::new("pkexec");
    if let Some(dir) = lib_dir {
        cmd.arg("env")
            .arg(format!("LD_LIBRARY_PATH={}", dir.display()));
    }
    let child = cmd
        .arg(&exec_bin)
        .arg("run")
        .arg("-c")
        .arg(cfg_path)
        .args(extra_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            error!("Не удалось запустить sing-box через pkexec: {}", e);
            format!("Не удалось запустить sing-box через pkexec: {e}")
        })?;
    *PKEXEC_CHILD.lock().unwrap() = Some(child);
    Ok(())
}

#[allow(dead_code)]
pub(crate) fn pkexec_child_exited() -> bool {
    let mut guard = PKEXEC_CHILD.lock().unwrap();
    let Some(child) = guard.as_mut() else {
        return false;
    };
    match child.try_wait() {
        Ok(Some(_)) => {
            *guard = None;
            true
        }
        _ => false,
    }
}

#[allow(dead_code)]
pub(crate) fn stop_singbox_tun_pkexec() -> Result<(), String> {
    let pids = crate::singbox::diagnostics::singbox_pids();
    if pids.is_empty() {
        if let Some(mut child) = PKEXEC_CHILD.lock().unwrap().take() {
            let _ = child.try_wait();
        }
        return Ok(());
    }
    info!(
        "Остановка sing-box (TUN, Linux) через pkexec kill (fallback), pids={:?}",
        pids
    );
    let mut cmd = Command::new("pkexec");
    cmd.arg("kill").arg("-TERM");
    for pid in &pids {
        cmd.arg(pid.to_string());
    }
    match cmd.status() {
        Ok(status) if status.success() => {}
        Ok(status) => warn!("pkexec kill завершился со статусом {}", status),
        Err(e) => return Err(format!("Не удалось остановить sing-box через pkexec: {e}")),
    }
    if let Some(mut child) = PKEXEC_CHILD.lock().unwrap().take() {
        let _ = child.wait();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_systemd_unit_and_install_script() {
        let unit = render_systemd_unit("/usr/bin/python3");
        assert!(unit.contains("ExecStart=/usr/bin/python3 /usr/local/lib/ultunnel/ultunnel-service.py"));
        assert!(unit.contains("RuntimeDirectory=ultunnel"));
        assert!(unit.contains("StateDirectory=ultunnel"));
        assert!(unit.contains("WantedBy=multi-user.target"));

        let script = render_install_script();
        assert!(script.contains("install -m 0755 -o root -g root \"$STAGE_DIR/sing-box\""));
        assert!(script.contains("systemctl enable ultunnel.service"));
        assert!(script.contains("systemctl restart ultunnel.service"));
    }

    #[test]
    fn detects_appimage_fuse_paths() {
        assert!(is_appimage_fuse_path(Path::new(
            "/tmp/.mount_ultunnAbCdEf/usr/bin/sing-box"
        )));
        assert!(!is_appimage_fuse_path(Path::new("/usr/bin/sing-box")));
        assert!(!is_appimage_fuse_path(Path::new(
            "/usr/local/lib/ultunnel/sing-box"
        )));
    }

    #[test]
    fn staging_copies_singbox_and_optional_libcronet_and_cleans_up_on_drop() {
        let src_dir = std::env::temp_dir().join(format!("ultunnel-stage-src-{}", std::process::id()));
        let _ = fs::remove_dir_all(&src_dir);
        fs::create_dir_all(&src_dir).unwrap();
        let src_bin = src_dir.join("sing-box");
        let src_cronet = src_dir.join("libcronet.so");
        fs::write(&src_bin, b"fake-sing-box").unwrap();
        fs::write(&src_cronet, b"fake-cronet").unwrap();

        let staged_path = {
            let staging = prepare_install_staging(&src_bin, "/usr/bin/python3").unwrap();
            assert!(staging.0.join("sing-box").is_file());
            assert!(staging.0.join("libcronet.so").is_file());
            assert!(staging.0.join("ultunnel-service.py").is_file());
            assert!(staging.0.join("ultunnel.service").is_file());
            assert!(staging.0.join("install.sh").is_file());
            staging.0.clone()
        };
        assert!(!staged_path.exists(), "staging dir should be removed on drop");
        let _ = fs::remove_dir_all(&src_dir);
    }

    #[test]
    fn unix_socket_ipc_roundtrip_with_python_service_daemon() {
        let Some(python3) = find_python3_path() else {
            return;
        };
        let work = std::env::temp_dir().join(format!("ultunnel-ipc-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(&work).unwrap();

        let script_path = work.join("ultunnel-service.py");
        fs::write(&script_path, SERVICE_SCRIPT).unwrap();

        let mock_singbox = work.join("sing-box");
        fs::write(&mock_singbox, "#!/bin/sh\nsleep 30\n").unwrap();
        fs::set_permissions(&mock_singbox, fs::Permissions::from_mode(0o755)).unwrap();
        let expected_sha = file_sha256(&mock_singbox).unwrap();

        let cfg_path = work.join("sing-box.json");
        fs::write(&cfg_path, "{}").unwrap();
        let log_path = work.join("sing-box.log");
        fs::write(&log_path, "").unwrap();

        let sock_path = work.join("service.sock");
        let mut daemon = Command::new(&python3)
            .arg(&script_path)
            .arg("--socket")
            .arg(&sock_path)
            .arg("--singbox")
            .arg(&mock_singbox)
            .arg("--lib-dir")
            .arg(&work)
            .arg("--work-dir")
            .arg(&work)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn python service daemon");

        // Ждём появления сокета
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut ping_resp = None;
        while Instant::now() < deadline {
            if let Ok(r) = send_request_to(&sock_path, &Request::Ping) {
                ping_resp = Some(r);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let ping_resp = ping_resp.expect("daemon did not answer ping");
        assert!(ping_matches_current(&ping_resp, &expected_sha));
        assert_eq!(ping_resp.running, Some(false));

        // 1) Некорректные запросы отклоняются
        let bad_ext = send_request_to(
            &sock_path,
            &Request::Start {
                config_path: log_path.to_string_lossy().to_string(),
                extra_args: vec![],
            },
        )
        .unwrap();
        assert!(!bad_ext.ok);

        let bad_args = send_request_to(
            &sock_path,
            &Request::Start {
                config_path: cfg_path.to_string_lossy().to_string(),
                extra_args: vec!["--evil".into()],
            },
        )
        .unwrap();
        assert!(!bad_args.ok);

        // 2) Валидный start запускает mock sing-box
        let start_resp = send_request_to(
            &sock_path,
            &Request::Start {
                config_path: cfg_path.to_string_lossy().to_string(),
                extra_args: vec!["--crash-log".into(), log_path.to_string_lossy().to_string()],
            },
        )
        .unwrap();
        assert!(start_resp.ok, "{start_resp:?}");
        let child_pid = start_resp.pid.expect("expected child pid");
        assert_eq!(unsafe { libc::kill(child_pid as i32, 0) }, 0);

        let ping_running = send_request_to(&sock_path, &Request::Ping).unwrap();
        assert_eq!(ping_running.running, Some(true));
        assert_eq!(ping_running.pid, Some(child_pid));

        // 3) Stop корректно завершает mock sing-box
        let stop_resp = send_request_to(&sock_path, &Request::Stop).unwrap();
        assert!(stop_resp.ok);
        assert_ne!(unsafe { libc::kill(child_pid as i32, 0) }, 0);

        let ping_stopped = send_request_to(&sock_path, &Request::Ping).unwrap();
        assert_eq!(ping_stopped.running, Some(false));

        // Завершаем демон по SIGTERM
        unsafe {
            libc::kill(daemon.id() as i32, libc::SIGTERM);
        }
        let _ = daemon.wait();
        let _ = fs::remove_dir_all(&work);
    }
}
