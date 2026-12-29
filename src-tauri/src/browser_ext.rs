//! Обнаружение установленных Chromium-браузеров и установка расширения ULtunnel
//! из Chrome Web Store через официальный механизм External Extensions (macOS/Windows)
//! с резервным открытием страницы Chrome Web Store (в выбранном браузере или по умолчанию).

use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;

use serde::Serialize;
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;
use tracing::info;
use tracing::warn;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use crate::singbox::CREATE_NO_WINDOW;

pub(crate) const CHROME_EXTENSION_ID: &str = "lgembalilghgmlfhalgmgonhfejfmcga";
pub(crate) const CHROME_EXTENSION_UPDATE_URL: &str =
    "https://clients2.google.com/service/update2/crx";
pub(crate) const CHROME_EXTENSION_STORE_URL: &str =
    "https://chromewebstore.google.com/detail/ultunnel-browser-plugin/lgembalilghgmlfhalgmgonhfejfmcga";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedBrowser {
    pub id: String,
    pub name: String,
    /// Можно ли прописать External Extension напрямую без прав администратора.
    pub supports_direct_install: bool,
    /// Расширение уже установлено в профиле Default или зарегистрировано как External Extension.
    pub already_registered: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallExtensionResult {
    /// `"external"` — записан External Extension (нужен перезапуск браузера),
    /// `"store_opened"` — открыта страница Chrome Web Store.
    pub method: String,
    pub browser_name: String,
}

#[derive(Debug, Clone)]
struct BrowserSpec {
    id: &'static str,
    name: &'static str,
    /// Путь к External Extensions JSON (macOS / Linux).
    external_ext_dir: Option<PathBuf>,
    /// Ветка реестра HKCU для Windows (без `\Extensions\<id>`).
    #[cfg(target_os = "windows")]
    win_reg_extensions_root: Option<&'static str>,
    /// Корневой каталог профилей (для проверки уже установленного расширения в Default/Extensions/<id>).
    user_data_dir: Option<PathBuf>,
    /// Исполняемый файл или `.app`-бандл для прямого открытия ссылки в выбранном браузере.
    launch_target: Option<PathBuf>,
    supports_direct_install: bool,
}

fn external_extension_json() -> String {
    format!(
        "{{\n  \"external_update_url\": \"{}\"\n}}\n",
        CHROME_EXTENSION_UPDATE_URL
    )
}

#[cfg(target_os = "macos")]
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

#[cfg(target_os = "macos")]
fn detect_specs() -> Vec<BrowserSpec> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    let app_support = home.join("Library/Application Support");

    struct MacDef {
        id: &'static str,
        name: &'static str,
        app_bundle: &'static str,
        data_rel: &'static str,
        ext_rel: &'static str,
    }

    const DEFS: &[MacDef] = &[
        MacDef {
            id: "chrome",
            name: "Google Chrome",
            app_bundle: "Google Chrome.app",
            data_rel: "Google/Chrome",
            ext_rel: "Google/Chrome/External Extensions",
        },
        MacDef {
            id: "edge",
            name: "Microsoft Edge",
            app_bundle: "Microsoft Edge.app",
            data_rel: "Microsoft Edge",
            ext_rel: "Microsoft Edge/External Extensions",
        },
        MacDef {
            id: "brave",
            name: "Brave",
            app_bundle: "Brave Browser.app",
            data_rel: "BraveSoftware/Brave-Browser",
            ext_rel: "BraveSoftware/Brave-Browser/External Extensions",
        },
        MacDef {
            id: "yandex",
            name: "Yandex Browser",
            app_bundle: "Yandex.app",
            data_rel: "Yandex/YandexBrowser",
            ext_rel: "Yandex/YandexBrowser/External Extensions",
        },
        MacDef {
            id: "vivaldi",
            name: "Vivaldi",
            app_bundle: "Vivaldi.app",
            data_rel: "Vivaldi",
            ext_rel: "Vivaldi/External Extensions",
        },
        MacDef {
            id: "opera",
            name: "Opera",
            app_bundle: "Opera.app",
            data_rel: "com.operasoftware.Opera",
            ext_rel: "com.operasoftware.Opera/External Extensions",
        },
        MacDef {
            id: "arc",
            name: "Arc",
            app_bundle: "Arc.app",
            data_rel: "Arc/User Data",
            ext_rel: "Arc/User Data/External Extensions",
        },
        MacDef {
            id: "chromium",
            name: "Chromium",
            app_bundle: "Chromium.app",
            data_rel: "Chromium",
            ext_rel: "Chromium/External Extensions",
        },
    ];

    let mut out = Vec::new();
    for def in DEFS {
        let sys_app = PathBuf::from("/Applications").join(def.app_bundle);
        let user_app = home.join("Applications").join(def.app_bundle);
        let data_dir = app_support.join(def.data_rel);

        let bundle = if sys_app.exists() {
            Some(sys_app)
        } else if user_app.exists() {
            Some(user_app)
        } else {
            None
        };

        if bundle.is_none() && !data_dir.is_dir() {
            continue;
        }

        out.push(BrowserSpec {
            id: def.id,
            name: def.name,
            external_ext_dir: Some(app_support.join(def.ext_rel)),
            user_data_dir: Some(data_dir),
            launch_target: bundle,
            supports_direct_install: true,
        });
    }
    out
}

#[cfg(target_os = "windows")]
fn detect_specs() -> Vec<BrowserSpec> {
    let pf = std::env::var_os("ProgramFiles").map(PathBuf::from);
    let pf86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from);
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let app_data = std::env::var_os("APPDATA").map(PathBuf::from);

    struct WinDef {
        id: &'static str,
        name: &'static str,
        exe_rels: &'static [(&'static str, &'static str)], // (env_kind, rel_path)
        data_rel: (&'static str, &'static str),
        reg_root: Option<&'static str>,
    }

    const DEFS: &[WinDef] = &[
        WinDef {
            id: "chrome",
            name: "Google Chrome",
            exe_rels: &[
                ("pf", r"Google\Chrome\Application\chrome.exe"),
                ("pf86", r"Google\Chrome\Application\chrome.exe"),
                ("local", r"Google\Chrome\Application\chrome.exe"),
            ],
            data_rel: ("local", r"Google\Chrome\User Data"),
            reg_root: Some(r"HKCU\Software\Google\Chrome\Extensions"),
        },
        WinDef {
            id: "edge",
            name: "Microsoft Edge",
            exe_rels: &[
                ("pf86", r"Microsoft\Edge\Application\msedge.exe"),
                ("pf", r"Microsoft\Edge\Application\msedge.exe"),
                ("local", r"Microsoft\Edge\Application\msedge.exe"),
            ],
            data_rel: ("local", r"Microsoft\Edge\User Data"),
            reg_root: Some(r"HKCU\Software\Microsoft\Edge\Extensions"),
        },
        WinDef {
            id: "brave",
            name: "Brave",
            exe_rels: &[
                ("pf", r"BraveSoftware\Brave-Browser\Application\brave.exe"),
                ("pf86", r"BraveSoftware\Brave-Browser\Application\brave.exe"),
                ("local", r"BraveSoftware\Brave-Browser\Application\brave.exe"),
            ],
            data_rel: ("local", r"BraveSoftware\Brave-Browser\User Data"),
            reg_root: Some(r"HKCU\Software\BraveSoftware\Brave-Browser\Extensions"),
        },
        WinDef {
            id: "yandex",
            name: "Yandex Browser",
            exe_rels: &[
                ("local", r"Yandex\YandexBrowser\Application\browser.exe"),
                ("pf86", r"Yandex\YandexBrowser\Application\browser.exe"),
                ("pf", r"Yandex\YandexBrowser\Application\browser.exe"),
            ],
            data_rel: ("local", r"Yandex\YandexBrowser\User Data"),
            reg_root: Some(r"HKCU\Software\Yandex\YandexBrowser\Extensions"),
        },
        WinDef {
            id: "vivaldi",
            name: "Vivaldi",
            exe_rels: &[
                ("local", r"Vivaldi\Application\vivaldi.exe"),
                ("pf", r"Vivaldi\Application\vivaldi.exe"),
            ],
            data_rel: ("local", r"Vivaldi\User Data"),
            reg_root: Some(r"HKCU\Software\Vivaldi\Extensions"),
        },
        WinDef {
            id: "opera",
            name: "Opera",
            exe_rels: &[
                ("local", r"Programs\Opera\opera.exe"),
                ("pf", r"Opera\opera.exe"),
            ],
            data_rel: ("roaming", r"Opera Software\Opera Stable"),
            reg_root: Some(r"HKCU\Software\Opera Software\Extensions"),
        },
        WinDef {
            id: "chromium",
            name: "Chromium",
            exe_rels: &[
                ("local", r"Chromium\Application\chrome.exe"),
                ("pf", r"Chromium\Application\chrome.exe"),
            ],
            data_rel: ("local", r"Chromium\User Data"),
            reg_root: Some(r"HKCU\Software\Chromium\Extensions"),
        },
    ];

    let resolve = |kind: &str, rel: &str| -> Option<PathBuf> {
        let base = match kind {
            "pf" => pf.as_ref()?,
            "pf86" => pf86.as_ref()?,
            "local" => local_app_data.as_ref()?,
            "roaming" => app_data.as_ref()?,
            _ => return None,
        };
        Some(base.join(rel))
    };

    let mut out = Vec::new();
    for def in DEFS {
        let exe = def
            .exe_rels
            .iter()
            .filter_map(|(k, r)| resolve(k, r))
            .find(|p| p.is_file());
        let data_dir = resolve(def.data_rel.0, def.data_rel.1);
        let has_data = data_dir.as_ref().is_some_and(|p| p.is_dir());

        if exe.is_none() && !has_data {
            continue;
        }

        out.push(BrowserSpec {
            id: def.id,
            name: def.name,
            external_ext_dir: None,
            win_reg_extensions_root: def.reg_root,
            user_data_dir: data_dir,
            launch_target: exe,
            supports_direct_install: def.reg_root.is_some(),
        });
    }
    out
}

#[cfg(target_os = "linux")]
fn find_in_path(candidates: &[&str]) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for cand in candidates {
        if cand.starts_with('/') {
            let p = PathBuf::from(cand);
            if p.is_file() {
                return Some(p);
            }
            continue;
        }
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join(cand);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn detect_specs() -> Vec<BrowserSpec> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|h| h.join(".config")));
    let is_root = crate::linux::is_root();

    struct LinuxDef {
        id: &'static str,
        name: &'static str,
        bins: &'static [&'static str],
        config_rel: &'static str,
        sys_ext_dir: &'static str,
    }

    const DEFS: &[LinuxDef] = &[
        LinuxDef {
            id: "chrome",
            name: "Google Chrome",
            bins: &["google-chrome-stable", "google-chrome", "/opt/google/chrome/google-chrome"],
            config_rel: "google-chrome",
            sys_ext_dir: "/usr/share/google-chrome/extensions",
        },
        LinuxDef {
            id: "chromium",
            name: "Chromium",
            bins: &["chromium", "chromium-browser"],
            config_rel: "chromium",
            sys_ext_dir: "/usr/share/chromium/extensions",
        },
        LinuxDef {
            id: "yandex",
            name: "Yandex Browser",
            bins: &["yandex-browser-stable", "yandex-browser", "/opt/yandex/browser/yandex-browser"],
            config_rel: "yandex-browser",
            sys_ext_dir: "/opt/yandex/browser/extensions",
        },
        LinuxDef {
            id: "edge",
            name: "Microsoft Edge",
            bins: &["microsoft-edge-stable", "microsoft-edge", "/opt/microsoft/msedge/microsoft-edge"],
            config_rel: "microsoft-edge",
            sys_ext_dir: "/usr/share/microsoft-edge/extensions",
        },
        LinuxDef {
            id: "brave",
            name: "Brave",
            bins: &["brave-browser", "brave", "/opt/brave.com/brave/brave"],
            config_rel: "BraveSoftware/Brave-Browser",
            sys_ext_dir: "/opt/brave.com/brave/extensions",
        },
        LinuxDef {
            id: "vivaldi",
            name: "Vivaldi",
            bins: &["vivaldi-stable", "vivaldi", "/opt/vivaldi/vivaldi"],
            config_rel: "vivaldi",
            sys_ext_dir: "/opt/vivaldi/extensions",
        },
        LinuxDef {
            id: "opera",
            name: "Opera",
            bins: &["opera"],
            config_rel: "opera",
            sys_ext_dir: "/usr/share/opera/extensions",
        },
    ];

    let mut out = Vec::new();
    for def in DEFS {
        let bin = find_in_path(def.bins);
        let data_dir = config_home.as_ref().map(|c| c.join(def.config_rel));
        let has_data = data_dir.as_ref().is_some_and(|p| p.is_dir());

        if bin.is_none() && !has_data {
            continue;
        }

        let sys_dir = PathBuf::from(def.sys_ext_dir);
        let can_write_sys = is_root;
        out.push(BrowserSpec {
            id: def.id,
            name: def.name,
            external_ext_dir: Some(sys_dir),
            user_data_dir: data_dir,
            launch_target: bin,
            supports_direct_install: can_write_sys,
        });
    }
    out
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows"), not(target_os = "linux")))]
fn detect_specs() -> Vec<BrowserSpec> {
    Vec::new()
}

fn is_installed_in_profile(user_data_dir: Option<&Path>) -> bool {
    let Some(root) = user_data_dir else {
        return false;
    };
    if root
        .join("Default")
        .join("Extensions")
        .join(CHROME_EXTENSION_ID)
        .is_dir()
    {
        return true;
    }
    if root.join("Extensions").join(CHROME_EXTENSION_ID).is_dir() {
        return true;
    }
    false
}

#[cfg(target_os = "windows")]
fn is_registered_in_registry(reg_root: &str) -> bool {
    let key = format!(r"{reg_root}\{CHROME_EXTENSION_ID}");
    Command::new("reg.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["query", &key, "/v", "update_url"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn is_extension_registered(spec: &BrowserSpec) -> bool {
    if is_installed_in_profile(spec.user_data_dir.as_deref()) {
        return true;
    }
    if let Some(dir) = &spec.external_ext_dir {
        if dir.join(format!("{CHROME_EXTENSION_ID}.json")).is_file() {
            return true;
        }
    }
    #[cfg(target_os = "windows")]
    if let Some(reg_root) = spec.win_reg_extensions_root {
        if is_registered_in_registry(reg_root) {
            return true;
        }
    }
    false
}

fn write_external_extension_file(dir: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(dir)
        .map_err(|e| format!("Не удалось создать каталог {}: {}", dir.display(), e))?;
    let file = dir.join(format!("{CHROME_EXTENSION_ID}.json"));
    fs::write(&file, external_extension_json())
        .map_err(|e| format!("Не удалось записать {}: {}", file.display(), e))?;
    Ok(file)
}

#[cfg(target_os = "windows")]
fn write_windows_external_extension(reg_root: &str) -> Result<(), String> {
    let key = format!(r"{reg_root}\{CHROME_EXTENSION_ID}");
    let out = Command::new("reg.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "add",
            &key,
            "/v",
            "update_url",
            "/t",
            "REG_SZ",
            "/d",
            CHROME_EXTENSION_UPDATE_URL,
            "/f",
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Не удалось запустить reg.exe: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("reg.exe вернул ошибку для {key}: {stderr}"));
    }
    Ok(())
}

fn open_store_in_browser(app: &AppHandle, spec: Option<&BrowserSpec>) -> Result<(), String> {
    if let Some(spec) = spec {
        if let Some(target) = &spec.launch_target {
            #[cfg(target_os = "macos")]
            {
                let status = Command::new("/usr/bin/open")
                    .arg("-a")
                    .arg(target)
                    .arg(CHROME_EXTENSION_STORE_URL)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                if matches!(status, Ok(s) if s.success()) {
                    return Ok(());
                }
                warn!(
                    "Не удалось открыть Chrome Web Store в {} через open -a, используем браузер по умолчанию",
                    spec.name
                );
            }
            #[cfg(target_os = "windows")]
            {
                let spawned = Command::new(target)
                    .arg(CHROME_EXTENSION_STORE_URL)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                if spawned.is_ok() {
                    return Ok(());
                }
                warn!(
                    "Не удалось запустить {} напрямую, используем браузер по умолчанию",
                    spec.name
                );
            }
            #[cfg(target_os = "linux")]
            {
                let spawned = Command::new(target)
                    .arg(CHROME_EXTENSION_STORE_URL)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                if spawned.is_ok() {
                    return Ok(());
                }
                warn!(
                    "Не удалось запустить {} напрямую, используем браузер по умолчанию",
                    spec.name
                );
            }
        }
    }

    app.opener()
        .open_url(CHROME_EXTENSION_STORE_URL, None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_chromium_browsers() -> Vec<DetectedBrowser> {
    detect_specs()
        .into_iter()
        .map(|spec| DetectedBrowser {
            already_registered: is_extension_registered(&spec),
            id: spec.id.to_string(),
            name: spec.name.to_string(),
            supports_direct_install: spec.supports_direct_install,
        })
        .collect()
}

#[tauri::command]
pub fn install_chrome_extension(
    app: AppHandle,
    browser_id: Option<String>,
) -> Result<InstallExtensionResult, String> {
    let specs = detect_specs();
    let spec = match browser_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => specs.into_iter().find(|s| s.id == id),
        None => specs.into_iter().next(),
    };

    let Some(spec) = spec else {
        info!("Установленные Chromium-браузеры не найдены — открываем Chrome Web Store");
        open_store_in_browser(&app, None)?;
        return Ok(InstallExtensionResult {
            method: "store_opened".to_string(),
            browser_name: "Chrome Web Store".to_string(),
        });
    };

    if spec.supports_direct_install {
        #[cfg(target_os = "windows")]
        if let Some(reg_root) = spec.win_reg_extensions_root {
            info!(
                "Регистрация External Extension ({}) для {} в {}",
                CHROME_EXTENSION_ID, spec.name, reg_root
            );
            write_windows_external_extension(reg_root)?;
            return Ok(InstallExtensionResult {
                method: "external".to_string(),
                browser_name: spec.name.to_string(),
            });
        }

        #[cfg(not(target_os = "windows"))]
        if let Some(dir) = &spec.external_ext_dir {
            let written = write_external_extension_file(dir)?;
            info!(
                "Записан файл External Extension для {}: {}",
                spec.name,
                written.display()
            );
            return Ok(InstallExtensionResult {
                method: "external".to_string(),
                browser_name: spec.name.to_string(),
            });
        }
    }

    info!(
        "Прямая регистрация External Extension недоступна для {} — открываем Chrome Web Store",
        spec.name
    );
    open_store_in_browser(&app, Some(&spec))?;
    Ok(InstallExtensionResult {
        method: "store_opened".to_string(),
        browser_name: spec.name.to_string(),
    })
}

#[tauri::command]
pub fn open_chrome_extension(
    app: AppHandle,
    browser_id: Option<String>,
) -> Result<(), String> {
    let specs = detect_specs();
    let spec = browser_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|id| specs.into_iter().find(|s| s.id == id));
    info!(
        "Открытие страницы расширения Chrome Web Store (browser={:?})",
        spec.as_ref().map(|s| s.name)
    );
    open_store_in_browser(&app, spec.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_valid_external_extension_json() {
        let dir = std::env::temp_dir().join(format!("ultunnel-ext-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let file = write_external_extension_file(&dir).unwrap();
        assert_eq!(
            file.file_name().and_then(|n| n.to_str()),
            Some("lgembalilghgmlfhalgmgonhfejfmcga.json")
        );
        let raw = fs::read_to_string(&file).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            parsed["external_update_url"],
            serde_json::json!("https://clients2.google.com/service/update2/crx")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn detects_profile_extension_installation() {
        let dir =
            std::env::temp_dir().join(format!("ultunnel-ext-prof-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert!(!is_installed_in_profile(Some(&dir)));

        let ext_dir = dir.join("Default").join("Extensions").join(CHROME_EXTENSION_ID);
        fs::create_dir_all(&ext_dir).unwrap();
        assert!(is_installed_in_profile(Some(&dir)));

        let _ = fs::remove_dir_all(&dir);
    }
}
