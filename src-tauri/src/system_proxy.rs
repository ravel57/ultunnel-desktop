//! Управление системным прокси текущего пользователя для режима прокси (без прав администратора).
//!
//! Перед включением исходные системные настройки сохраняются в `system-proxy-backup.json`
//! внутри `app_data_dir`: при отключении VPN, выходе из приложения или при следующем запуске
//! после аварийного завершения исходные настройки автоматически восстанавливаются.

use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use serde::Deserialize;
use serde::Serialize;
use tauri::AppHandle;
use tracing::info;
use tracing::warn;

const BACKUP_FILE_NAME: &str = "system-proxy-backup.json";

static SYSTEM_PROXY_ACTIVE: AtomicBool = AtomicBool::new(false);

fn backup_path(app: &AppHandle) -> Option<PathBuf> {
    crate::paths::app_data_dir(app)
        .ok()
        .map(|d| d.join(BACKUP_FILE_NAME))
}

fn direct_hosts() -> Vec<&'static str> {
    let mut hosts = vec![crate::api::API_HOST];
    if let Some(u) = crate::updater::UPDATE_HOST {
        hosts.push(u);
    }
    hosts
}

/// Включает системный прокси на `127.0.0.1:<port>` с сохранением предыдущего состояния.
pub(crate) fn enable(app: &AppHandle, port: u16, bypass_lan: bool) -> Result<(), String> {
    let path = backup_path(app).ok_or("Не удалось определить папку данных приложения")?;
    platform::enable(&path, port, bypass_lan)?;
    SYSTEM_PROXY_ACTIVE.store(true, Ordering::SeqCst);
    info!("Системный прокси включён: 127.0.0.1:{}", port);
    Ok(())
}

/// Отключает системный прокси и восстанавливает исходные настройки, если они были сохранены.
pub(crate) fn disable(app: &AppHandle) {
    let Some(path) = backup_path(app) else {
        SYSTEM_PROXY_ACTIVE.store(false, Ordering::SeqCst);
        return;
    };
    let had_backup = path.exists();
    if !had_backup && !SYSTEM_PROXY_ACTIVE.load(Ordering::SeqCst) {
        return;
    }
    if let Err(e) = platform::disable(&path) {
        warn!("Не удалось восстановить системный прокси: {}", e);
    } else if had_backup {
        info!("Системный прокси отключён (восстановлены прежние настройки)");
    }
    let _ = fs::remove_file(&path);
    SYSTEM_PROXY_ACTIVE.store(false, Ordering::SeqCst);
}

/// Вызывается при старте приложения, если VPN не запущен: убирает системный прокси,
/// оставшийся после аварийного завершения предыдущего сеанса.
pub(crate) fn restore_stale_if_needed(app: &AppHandle) {
    let Some(path) = backup_path(app) else {
        return;
    };
    if !path.exists() {
        return;
    }
    warn!("Найден файл резервной копии системного прокси после прошлого запуска — восстанавливаем настройки");
    disable(app);
}

fn save_backup_if_missing<T: Serialize>(path: &Path, backup: &T) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(backup).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| e.to_string())
}

fn load_backup<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}

// ---------------------------------------------------------------------------
// Windows (HKCU — без прав администратора)
// ---------------------------------------------------------------------------
#[cfg(target_os = "windows")]
mod platform {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    use crate::singbox::CREATE_NO_WINDOW;

    const REG_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";
    const INTERNET_OPTION_REFRESH: u32 = 37;
    const INTERNET_OPTION_SETTINGS_CHANGED: u32 = 39;

    #[link(name = "wininet")]
    extern "system" {
        fn InternetSetOptionW(
            h_internet: *mut c_void,
            dw_option: u32,
            lp_buffer: *mut c_void,
            dw_buffer_length: u32,
        ) -> i32;
    }

    #[derive(Debug, Serialize, Deserialize)]
    struct WinProxyBackup {
        proxy_enable: Option<u32>,
        proxy_server: Option<String>,
        proxy_override: Option<String>,
    }

    fn notify_wininet() {
        unsafe {
            let _ = InternetSetOptionW(
                std::ptr::null_mut(),
                INTERNET_OPTION_SETTINGS_CHANGED,
                std::ptr::null_mut(),
                0,
            );
            let _ = InternetSetOptionW(
                std::ptr::null_mut(),
                INTERNET_OPTION_REFRESH,
                std::ptr::null_mut(),
                0,
            );
        }
    }

    fn reg_query_value(value_name: &str) -> Option<String> {
        let out = Command::new("reg.exe")
            .args(["query", REG_KEY, "/v", value_name])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix(value_name) {
                let mut parts = rest.trim().splitn(2, char::is_whitespace);
                let _kind = parts.next()?;
                return Some(parts.next().unwrap_or("").trim().to_string());
            }
        }
        None
    }

    fn reg_query_dword(value_name: &str) -> Option<u32> {
        let raw = reg_query_value(value_name)?;
        if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
            u32::from_str_radix(hex, 16).ok()
        } else {
            raw.parse::<u32>().ok()
        }
    }

    fn reg_set_dword(value_name: &str, value: u32) -> Result<(), String> {
        let out = Command::new("reg.exe")
            .args([
                "add",
                REG_KEY,
                "/v",
                value_name,
                "/t",
                "REG_DWORD",
                "/d",
                &value.to_string(),
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("reg.exe: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    fn reg_set_sz(value_name: &str, value: &str) -> Result<(), String> {
        let out = Command::new("reg.exe")
            .args(["add", REG_KEY, "/v", value_name, "/t", "REG_SZ", "/d", value, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("reg.exe: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    fn reg_delete_value(value_name: &str) {
        let _ = Command::new("reg.exe")
            .args(["delete", REG_KEY, "/v", value_name, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }

    fn build_override(bypass_lan: bool) -> String {
        let mut entries: Vec<String> = vec![
            "localhost".into(),
            "127.*".into(),
            "[::1]".into(),
        ];
        if bypass_lan {
            entries.push("10.*".into());
            for second in 16..=31 {
                entries.push(format!("172.{second}.*"));
            }
            entries.push("192.168.*".into());
            entries.push("169.254.*".into());
        }
        for host in direct_hosts() {
            entries.push(host.into());
        }
        entries.push("<local>".into());
        entries.join(";")
    }

    pub(super) fn enable(backup_file: &Path, port: u16, bypass_lan: bool) -> Result<(), String> {
        let backup = WinProxyBackup {
            proxy_enable: reg_query_dword("ProxyEnable"),
            proxy_server: reg_query_value("ProxyServer"),
            proxy_override: reg_query_value("ProxyOverride"),
        };
        save_backup_if_missing(backup_file, &backup)?;

        reg_set_sz("ProxyServer", &format!("127.0.0.1:{port}"))?;
        reg_set_sz("ProxyOverride", &build_override(bypass_lan))?;
        reg_set_dword("ProxyEnable", 1)?;
        notify_wininet();
        Ok(())
    }

    pub(super) fn disable(backup_file: &Path) -> Result<(), String> {
        if let Some(backup) = load_backup::<WinProxyBackup>(backup_file) {
            match backup.proxy_enable {
                Some(v) => reg_set_dword("ProxyEnable", v)?,
                None => reg_set_dword("ProxyEnable", 0)?,
            }
            match backup.proxy_server {
                Some(v) if !v.is_empty() => reg_set_sz("ProxyServer", &v)?,
                _ => reg_delete_value("ProxyServer"),
            }
            match backup.proxy_override {
                Some(v) if !v.is_empty() => reg_set_sz("ProxyOverride", &v)?,
                _ => reg_delete_value("ProxyOverride"),
            }
        } else {
            reg_set_dword("ProxyEnable", 0)?;
        }
        notify_wininet();
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// macOS (networksetup без sudo — срабатывает только если у пользователя есть права)
// ---------------------------------------------------------------------------
#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::process::Command;

    #[derive(Debug, Serialize, Deserialize)]
    struct MacProxyEntry {
        enabled: bool,
        server: String,
        port: String,
    }

    #[derive(Debug, Serialize, Deserialize)]
    struct MacServiceBackup {
        service: String,
        web: MacProxyEntry,
        secure_web: MacProxyEntry,
        socks: MacProxyEntry,
        bypass: Vec<String>,
    }

    #[derive(Debug, Serialize, Deserialize)]
    struct MacProxyBackup {
        services: Vec<MacServiceBackup>,
    }

    fn run_networksetup(args: &[&str]) -> Result<String, String> {
        let out = Command::new("/usr/sbin/networksetup")
            .args(args)
            .output()
            .map_err(|e| format!("networksetup: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).to_string())
        } else {
            let err = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            Err(err.trim().to_string())
        }
    }

    fn list_active_services() -> Vec<String> {
        let Ok(out) = run_networksetup(&["-listallnetworkservices"]) else {
            return Vec::new();
        };
        out.lines()
            .skip(1)
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('*'))
            .map(str::to_string)
            .collect()
    }

    fn parse_proxy_entry(output: &str) -> MacProxyEntry {
        let mut enabled = false;
        let mut server = String::new();
        let mut port = String::new();
        for line in output.lines() {
            if let Some(v) = line.strip_prefix("Enabled:") {
                enabled = v.trim().eq_ignore_ascii_case("yes");
            } else if let Some(v) = line.strip_prefix("Server:") {
                server = v.trim().to_string();
            } else if let Some(v) = line.strip_prefix("Port:") {
                port = v.trim().to_string();
            }
        }
        MacProxyEntry { enabled, server, port }
    }

    fn read_bypass(service: &str) -> Vec<String> {
        let Ok(out) = run_networksetup(&["-getproxybypassdomains", service]) else {
            return Vec::new();
        };
        if out.contains("There aren't any bypass domains") {
            return Vec::new();
        }
        out.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    }

    fn build_bypass(bypass_lan: bool) -> Vec<String> {
        let mut list = vec!["127.0.0.1".into(), "localhost".into(), "::1".into(), "*.local".into()];
        if bypass_lan {
            list.extend([
                "10.0.0.0/8".into(),
                "172.16.0.0/12".into(),
                "192.168.0.0/16".into(),
                "169.254.0.0/16".into(),
            ]);
        }
        for host in direct_hosts() {
            list.push(host.into());
        }
        list
    }

    pub(super) fn enable(backup_file: &Path, port: u16, bypass_lan: bool) -> Result<(), String> {
        let services = list_active_services();
        if services.is_empty() {
            return Err("Не найдено активных сетевых служб macOS".into());
        }

        let mut backups = Vec::new();
        for service in &services {
            let web = parse_proxy_entry(&run_networksetup(&["-getwebproxy", service]).unwrap_or_default());
            let secure_web = parse_proxy_entry(&run_networksetup(&["-getsecurewebproxy", service]).unwrap_or_default());
            let socks = parse_proxy_entry(&run_networksetup(&["-getsocksfirewallproxy", service]).unwrap_or_default());
            let bypass = read_bypass(service);
            backups.push(MacServiceBackup {
                service: service.clone(),
                web,
                secure_web,
                socks,
                bypass,
            });
        }
        save_backup_if_missing(backup_file, &MacProxyBackup { services: backups })?;

        let port_str = port.to_string();
        let bypass = build_bypass(bypass_lan);
        let mut applied = 0usize;
        let mut last_err = String::new();
        for service in &services {
            let r1 = run_networksetup(&["-setwebproxy", service, "127.0.0.1", &port_str]);
            let r2 = run_networksetup(&["-setsecurewebproxy", service, "127.0.0.1", &port_str]);
            let r3 = run_networksetup(&["-setsocksfirewallproxy", service, "127.0.0.1", &port_str]);
            let mut bypass_args = vec!["-setproxybypassdomains", service];
            for item in &bypass {
                bypass_args.push(item.as_str());
            }
            let _ = run_networksetup(&bypass_args);
            match (r1, r2, r3) {
                (Ok(_), Ok(_), Ok(_)) => applied += 1,
                (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => last_err = e,
            }
        }
        if applied == 0 {
            let _ = fs::remove_file(backup_file);
            return Err(format!(
                "Не удалось изменить системный прокси macOS без прав администратора: {last_err}"
            ));
        }
        Ok(())
    }

    pub(super) fn disable(backup_file: &Path) -> Result<(), String> {
        let Some(backup) = load_backup::<MacProxyBackup>(backup_file) else {
            return Ok(());
        };
        for s in backup.services {
            if s.web.enabled && !s.web.server.is_empty() && !s.web.port.is_empty() {
                let _ = run_networksetup(&["-setwebproxy", &s.service, &s.web.server, &s.web.port]);
            } else {
                let _ = run_networksetup(&["-setwebproxystate", &s.service, "off"]);
            }
            if s.secure_web.enabled && !s.secure_web.server.is_empty() && !s.secure_web.port.is_empty() {
                let _ = run_networksetup(&[
                    "-setsecurewebproxy",
                    &s.service,
                    &s.secure_web.server,
                    &s.secure_web.port,
                ]);
            } else {
                let _ = run_networksetup(&["-setsecurewebproxystate", &s.service, "off"]);
            }
            if s.socks.enabled && !s.socks.server.is_empty() && !s.socks.port.is_empty() {
                let _ = run_networksetup(&[
                    "-setsocksfirewallproxy",
                    &s.service,
                    &s.socks.server,
                    &s.socks.port,
                ]);
            } else {
                let _ = run_networksetup(&["-setsocksfirewallproxystate", &s.service, "off"]);
            }
            if s.bypass.is_empty() {
                let _ = run_networksetup(&["-setproxybypassdomains", &s.service, "Empty"]);
            } else {
                let mut args = vec!["-setproxybypassdomains", &s.service];
                for item in &s.bypass {
                    args.push(item.as_str());
                }
                let _ = run_networksetup(&args);
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Linux (GNOME gsettings / KDE kioslaverc — без прав root)
// ---------------------------------------------------------------------------
#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::process::Command;

    #[derive(Debug, Serialize, Deserialize, Default)]
    struct GnomeBackup {
        mode: String,
        http_host: String,
        http_port: String,
        https_host: String,
        https_port: String,
        socks_host: String,
        socks_port: String,
        ignore_hosts: String,
    }

    #[derive(Debug, Serialize, Deserialize, Default)]
    struct KdeBackup {
        tool: String,
        proxy_type: String,
        http_proxy: String,
        https_proxy: String,
        socks_proxy: String,
        no_proxy_for: String,
    }

    #[derive(Debug, Serialize, Deserialize, Default)]
    struct LinuxProxyBackup {
        gnome: Option<GnomeBackup>,
        kde: Option<KdeBackup>,
    }

    fn gsettings_get(schema: &str, key: &str) -> Option<String> {
        let out = Command::new("gsettings")
            .args(["get", schema, key])
            .output()
            .ok()?;
        if out.status.success() {
            Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            None
        }
    }

    fn gsettings_set(schema: &str, key: &str, value: &str) -> bool {
        Command::new("gsettings")
            .args(["set", schema, key, value])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    fn kde_tools() -> Option<(&'static str, &'static str)> {
        for (read, write) in [
            ("kreadconfig6", "kwriteconfig6"),
            ("kreadconfig5", "kwriteconfig5"),
        ] {
            if Command::new(write).arg("--help").output().is_ok() {
                return Some((read, write));
            }
        }
        None
    }

    fn kde_read(tool: &str, key: &str) -> String {
        Command::new(tool)
            .args(["--file", "kioslaverc", "--group", "Proxy Settings", "--key", key])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    }

    fn kde_write(tool: &str, key: &str, value: &str) -> bool {
        Command::new(tool)
            .args(["--file", "kioslaverc", "--group", "Proxy Settings", "--key", key, value])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    fn ignore_hosts(bypass_lan: bool) -> Vec<String> {
        let mut hosts = vec!["localhost".into(), "127.0.0.0/8".into(), "::1".into()];
        if bypass_lan {
            hosts.extend([
                "10.0.0.0/8".into(),
                "172.16.0.0/12".into(),
                "192.168.0.0/16".into(),
                "169.254.0.0/16".into(),
            ]);
        }
        for host in direct_hosts() {
            hosts.push(host.into());
        }
        hosts
    }

    pub(super) fn enable(backup_file: &Path, port: u16, bypass_lan: bool) -> Result<(), String> {
        let mut backup = LinuxProxyBackup::default();
        let port_str = port.to_string();
        let bypass = ignore_hosts(bypass_lan);

        if let Some(mode) = gsettings_get("org.gnome.system.proxy", "mode") {
            backup.gnome = Some(GnomeBackup {
                mode,
                http_host: gsettings_get("org.gnome.system.proxy.http", "host").unwrap_or_default(),
                http_port: gsettings_get("org.gnome.system.proxy.http", "port").unwrap_or_default(),
                https_host: gsettings_get("org.gnome.system.proxy.https", "host").unwrap_or_default(),
                https_port: gsettings_get("org.gnome.system.proxy.https", "port").unwrap_or_default(),
                socks_host: gsettings_get("org.gnome.system.proxy.socks", "host").unwrap_or_default(),
                socks_port: gsettings_get("org.gnome.system.proxy.socks", "port").unwrap_or_default(),
                ignore_hosts: gsettings_get("org.gnome.system.proxy", "ignore-hosts").unwrap_or_default(),
            });
        }

        if let Some((read_tool, write_tool)) = kde_tools() {
            backup.kde = Some(KdeBackup {
                tool: write_tool.to_string(),
                proxy_type: kde_read(read_tool, "ProxyType"),
                http_proxy: kde_read(read_tool, "httpProxy"),
                https_proxy: kde_read(read_tool, "httpsProxy"),
                socks_proxy: kde_read(read_tool, "socksProxy"),
                no_proxy_for: kde_read(read_tool, "NoProxyFor"),
            });
        }

        if backup.gnome.is_none() && backup.kde.is_none() {
            info!("Системный прокси Linux: gsettings/kwriteconfig не найдены, используйте 127.0.0.1:{} вручную", port);
            return Ok(());
        }

        save_backup_if_missing(backup_file, &backup)?;

        if backup.gnome.is_some() {
            let gnome_ignore = format!(
                "[{}]",
                bypass.iter().map(|h| format!("'{h}'")).collect::<Vec<_>>().join(", ")
            );
            let _ = gsettings_set("org.gnome.system.proxy.http", "host", "'127.0.0.1'");
            let _ = gsettings_set("org.gnome.system.proxy.http", "port", &port_str);
            let _ = gsettings_set("org.gnome.system.proxy.https", "host", "'127.0.0.1'");
            let _ = gsettings_set("org.gnome.system.proxy.https", "port", &port_str);
            let _ = gsettings_set("org.gnome.system.proxy.socks", "host", "'127.0.0.1'");
            let _ = gsettings_set("org.gnome.system.proxy.socks", "port", &port_str);
            let _ = gsettings_set("org.gnome.system.proxy", "ignore-hosts", &gnome_ignore);
            let _ = gsettings_set("org.gnome.system.proxy", "mode", "'manual'");
        }

        if let Some(kde) = &backup.kde {
            let http = format!("http://127.0.0.1:{port}");
            let socks = format!("socks://127.0.0.1:{port}");
            let no_proxy = bypass.join(",");
            let _ = kde_write(&kde.tool, "ProxyType", "1");
            let _ = kde_write(&kde.tool, "httpProxy", &http);
            let _ = kde_write(&kde.tool, "httpsProxy", &http);
            let _ = kde_write(&kde.tool, "socksProxy", &socks);
            let _ = kde_write(&kde.tool, "NoProxyFor", &no_proxy);
        }

        Ok(())
    }

    pub(super) fn disable(backup_file: &Path) -> Result<(), String> {
        let Some(backup) = load_backup::<LinuxProxyBackup>(backup_file) else {
            return Ok(());
        };
        if let Some(g) = backup.gnome {
            if !g.mode.is_empty() {
                let _ = gsettings_set("org.gnome.system.proxy", "mode", &g.mode);
            }
            if !g.http_host.is_empty() {
                let _ = gsettings_set("org.gnome.system.proxy.http", "host", &g.http_host);
            }
            if !g.http_port.is_empty() {
                let _ = gsettings_set("org.gnome.system.proxy.http", "port", &g.http_port);
            }
            if !g.https_host.is_empty() {
                let _ = gsettings_set("org.gnome.system.proxy.https", "host", &g.https_host);
            }
            if !g.https_port.is_empty() {
                let _ = gsettings_set("org.gnome.system.proxy.https", "port", &g.https_port);
            }
            if !g.socks_host.is_empty() {
                let _ = gsettings_set("org.gnome.system.proxy.socks", "host", &g.socks_host);
            }
            if !g.socks_port.is_empty() {
                let _ = gsettings_set("org.gnome.system.proxy.socks", "port", &g.socks_port);
            }
            if !g.ignore_hosts.is_empty() {
                let _ = gsettings_set("org.gnome.system.proxy", "ignore-hosts", &g.ignore_hosts);
            }
        }
        if let Some(kde) = backup.kde {
            let pt = if kde.proxy_type.is_empty() { "0" } else { &kde.proxy_type };
            let _ = kde_write(&kde.tool, "ProxyType", pt);
            let _ = kde_write(&kde.tool, "httpProxy", &kde.http_proxy);
            let _ = kde_write(&kde.tool, "httpsProxy", &kde.https_proxy);
            let _ = kde_write(&kde.tool, "socksProxy", &kde.socks_proxy);
            let _ = kde_write(&kde.tool, "NoProxyFor", &kde.no_proxy_for);
        }
        Ok(())
    }
}
