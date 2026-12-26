//! Linux: запуск sing-box с правами root по требованию (только для режима TUN).
//! Приложение само запускается от обычного пользователя и в режиме прокси root не требует.

#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::Command;
use std::process::Stdio;
use std::sync::Mutex;

use tracing::error;
use tracing::info;
use tracing::warn;

static PKEXEC_CHILD: Mutex<Option<std::process::Child>> = Mutex::new(None);

pub(crate) fn is_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

pub(crate) fn start_singbox_tun_pkexec(
    bin: &Path,
    cfg_path: &str,
    extra_args: &[String],
) -> Result<(), String> {
    info!(
        "Запуск sing-box в режиме TUN через pkexec: bin={}, config={}",
        bin.display(),
        cfg_path
    );
    let child = Command::new("pkexec")
        .arg(bin)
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

pub(crate) fn stop_singbox_tun_pkexec() -> Result<(), String> {
    let pids = crate::singbox::diagnostics::singbox_pids();
    if pids.is_empty() {
        if let Some(mut child) = PKEXEC_CHILD.lock().unwrap().take() {
            let _ = child.try_wait();
        }
        return Ok(());
    }
    info!("Остановка sing-box (TUN, Linux) через pkexec kill, pids={:?}", pids);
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
