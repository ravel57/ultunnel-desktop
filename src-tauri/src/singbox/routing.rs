//! Раздельная маршрутизация, SOCKS5 inbound, список процессов для туннелирования.

use std::collections::BTreeMap;
use std::collections::HashSet;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(target_os = "windows")]
use std::process::Command;

use serde::Serialize;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;
use sysinfo::ProcessesToUpdate;
use sysinfo::System;
use tracing::error;
use tracing::info;
use tracing::warn;

use crate::api::ProxyConfig;
use crate::settings::LocalSettings;
use crate::settings::SplitRoutingSettings;
#[cfg(windows)]
use crate::singbox::CREATE_NO_WINDOW;
use crate::singbox::profile_check::extract_profile_outbound;
use crate::state::SharedState;

pub(crate) const DEFAULT_SOCKS5_PORT: u16 = 5613;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningApp {
    pub pid: u32,
    pub name: String,          // например: chrome.exe или Google Chrome.app
    pub path: Option<String>,  // C:\Program Files\...\chrome.exe или /Applications/Google Chrome.app
    pub title: Option<String>, // заголовок окна (если есть)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_app_bundle: Option<bool>,
}

#[tauri::command]
pub fn get_split_routing(state: SharedState) -> SplitRoutingSettings {
    state.settings.lock().unwrap().split_routing.clone()
}

#[tauri::command]
pub fn set_split_routing(state: SharedState, split: SplitRoutingSettings) -> Result<(), String> {
    let mut s = state.settings.lock().unwrap();
    info!(
        "Изменены настройки раздельной маршрутизации: enabled={}, bypass_apps={}, proxy_apps={}, bypass_domains={}, proxy_domains={}, domain_profiles={}, proxy_outbound={:?}, direct_outbound={:?}",
        split.enabled,
        split.bypass_apps.len(),
        split.proxy_apps.len(),
        split.bypass_domains.len(),
        split.proxy_domains.len(),
        split.domain_profiles.len(),
        split.proxy_outbound,
        split.direct_outbound
    );
    s.split_routing = split;
    s.save(&state.settings_path).map_err(|e| {
        error!("Не удалось сохранить настройки раздельной маршрутизации: {}", e);
        e
    })
}

#[tauri::command]
pub fn get_profile_socks_ports(state: SharedState) -> BTreeMap<String, u16> {
    state.profile_socks_ports_snapshot()
}

pub(crate) fn normalize_domain_token(domain: &str) -> String {
    let d = domain.trim().trim_matches('.').to_ascii_lowercase();
    if let Some(stripped) = d.strip_prefix("www.") {
        stripped.to_string()
    } else {
        d
    }
}

/// Дополнительный профиль, подключаемый к основному конфигу sing-box для
/// маршрутизации отдельных доменов и/или выделенного SOCKS5-прокси браузерного плагина.
#[derive(Debug, Clone)]
pub(crate) struct ExtraProfileRoute {
    pub(crate) profile_name: String,
    pub(crate) outbound_tag: String,
    pub(crate) socks_inbound_tag: String,
    pub(crate) socks_port: Option<u16>,
    pub(crate) outbounds: Vec<Value>,
    pub(crate) endpoints: Vec<Value>,
    pub(crate) domains: Vec<String>,
}

/// Вычисляет дополнительные профили, которые нужны для `domain_profiles`
/// (кроме активного профиля — он уже идёт через `"proxy"` и порт 5613).
/// Невалидные/удалённые профили пропускаются с предупреждением в лог, чтобы
/// одна битая запись не ломала запуск VPN.
pub(crate) fn build_extra_profile_routes(
    settings: &LocalSettings,
    all_configs: &[ProxyConfig],
    active_profile: Option<&str>,
    allocate_socks_ports: bool,
) -> Vec<ExtraProfileRoute> {
    let bypass_set: HashSet<String> = settings
        .split_routing
        .bypass_domains
        .iter()
        .map(|d| normalize_domain_token(d))
        .filter(|d| !d.is_empty())
        .collect();

    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (raw_domain, raw_profile) in &settings.split_routing.domain_profiles {
        let domain = normalize_domain_token(raw_domain);
        let profile = raw_profile.trim();
        if domain.is_empty() || profile.is_empty() {
            continue;
        }
        if bypass_set.contains(&domain) {
            continue;
        }
        if active_profile.is_some_and(|active| active == profile) {
            continue;
        }
        grouped.entry(profile.to_string()).or_default().push(domain);
    }

    if grouped.is_empty() {
        return Vec::new();
    }

    let mut reserved_ports: HashSet<u16> = HashSet::from([DEFAULT_SOCKS5_PORT]);
    if settings.is_proxy_mode() {
        reserved_ports.insert(settings.effective_proxy_port());
    }
    let mut next_port: u16 = DEFAULT_SOCKS5_PORT + 1;

    let mut routes = Vec::new();
    for (profile_name, mut domains) in grouped {
        domains.sort();
        domains.dedup();

        let Some(cfg) = all_configs.iter().find(|c| c.name == profile_name) else {
            warn!(
                "Дополнительный профиль {:?} для доменов {:?} не найден среди загруженных — пропуск",
                profile_name, domains
            );
            continue;
        };

        let idx = routes.len();
        let outbound_tag = format!("site-profile-{idx}");
        let extracted = match extract_profile_outbound(cfg, &outbound_tag) {
            Ok(v) => v,
            Err(e) => {
                warn!(
                    "Дополнительный профиль {:?} пропущен (ошибка разбора): {}",
                    profile_name, e
                );
                continue;
            }
        };

        let socks_port = if allocate_socks_ports {
            while reserved_ports.contains(&next_port) && next_port < u16::MAX {
                next_port += 1;
            }
            if next_port < u16::MAX {
                let p = next_port;
                reserved_ports.insert(p);
                next_port = next_port.saturating_add(1);
                Some(p)
            } else {
                None
            }
        } else {
            None
        };

        routes.push(ExtraProfileRoute {
            profile_name,
            outbound_tag,
            socks_inbound_tag: format!("socks-profile-{idx}"),
            socks_port,
            outbounds: extracted.outbounds,
            endpoints: extracted.endpoints,
            domains,
        });
    }

    routes
}

/// Встраивает в конфиг sing-box outbound/endpoint дополнительных профилей,
/// правила маршрутизации по их доменам (если включён split routing) и
/// выделенные локальные SOCKS5-inbound'ы для браузерного плагина.
pub(crate) fn apply_extra_profile_routes(
    cfg: &mut Value,
    routes: &[ExtraProfileRoute],
    split_enabled: bool,
    default_proxy_outbound: &str,
) {
    if routes.is_empty() {
        return;
    }
    let Some(root) = cfg.as_object_mut() else {
        return;
    };

    // 1) Добавляем outbounds и endpoints
    for route in routes {
        if !route.outbounds.is_empty() {
            let outbounds = root
                .entry("outbounds".to_string())
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Some(arr) = outbounds.as_array_mut() {
                arr.extend(route.outbounds.iter().cloned());
            }
        }
        if !route.endpoints.is_empty() {
            let endpoints = root
                .entry("endpoints".to_string())
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Some(arr) = endpoints.as_array_mut() {
                arr.extend(route.endpoints.iter().cloned());
            }
        }
    }

    // 2) Добавляем выделенные SOCKS5 inbounds для каждого доп. профиля
    for route in routes {
        let Some(port) = route.socks_port else {
            continue;
        };
        let inbounds = root
            .entry("inbounds".to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Some(arr) = inbounds.as_array_mut() {
            arr.retain(|ib| {
                ib.get("tag").and_then(Value::as_str) != Some(route.socks_inbound_tag.as_str())
            });
            arr.push(json!({
                "type": "socks",
                "tag": route.socks_inbound_tag,
                "listen": "127.0.0.1",
                "listen_port": port,
            }));
        }
    }

    // 3) Правила маршрутизации
    let rules = route_rules_mut(root);

    // 3a) Для split routing: правила domain_suffix -> site-profile-N ставим ПЕРЕД общим правилом proxy_domains -> proxy
    if split_enabled {
        let proxy_out = if default_proxy_outbound.trim().is_empty() {
            "proxy"
        } else {
            default_proxy_outbound
        };
        let insert_pos = rules
            .iter()
            .position(|r| {
                r.get("domain_suffix").is_some()
                    && r.get("outbound").and_then(Value::as_str) == Some(proxy_out)
            })
            .unwrap_or(rules.len());

        let mut offset = 0usize;
        for route in routes {
            if route.domains.is_empty() {
                continue;
            }
            rules.insert(
                insert_pos + offset,
                json!({
                    "inbound": ["tun-in"],
                    "domain_suffix": route.domains,
                    "outbound": route.outbound_tag,
                }),
            );
            offset += 1;
        }
    }

    // 3b) Для SOCKS5-прокси: sniff + безусловный маршрут inbound -> site-profile-N
    //     сразу после существующих sniff/hijack-dns правил (как у socks-in).
    let mut socks_insert_at = 0usize;
    for (i, r) in rules.iter().enumerate() {
        let action = r
            .as_object()
            .and_then(|o| o.get("action"))
            .and_then(Value::as_str);
        if action == Some("sniff") || action == Some("hijack-dns") {
            socks_insert_at = i + 1;
        }
    }
    for route in routes {
        if route.socks_port.is_none() {
            continue;
        }
        rules.insert(
            socks_insert_at,
            json!({
                "inbound": [route.socks_inbound_tag],
                "action": "sniff",
            }),
        );
        socks_insert_at += 1;
        rules.insert(
            socks_insert_at,
            json!({
                "inbound": [route.socks_inbound_tag],
                "outbound": route.outbound_tag,
            }),
        );
        socks_insert_at += 1;
    }
}

pub(crate) fn push_process_name_variants(names: &mut Vec<String>, name: &str) {
    let name = name.trim();
    if name.is_empty() {
        return;
    }

    names.push(name.to_string());

    #[cfg(target_os = "windows")]
    {
        let low = name.to_ascii_lowercase();
        if low != name {
            names.push(low.clone());
        }

        if low.ends_with(".exe") {
            let without_exe = low.trim_end_matches(".exe").to_string();
            if !without_exe.is_empty() {
                names.push(without_exe);
            }
        } else if !low.contains('.') {
            names.push(format!("{low}.exe"));
        }
    }
}

/// Находит внешний (корневой) `.app`-бандл по пути исполняемого файла на macOS.
/// Вложенные хелперы вроде `.../Google Chrome.app/Contents/Frameworks/.../Google Chrome Helper.app/...`
/// сворачиваются к родительскому бандлу `("/Applications/Google Chrome.app", "Google Chrome.app")`.
pub(crate) fn extract_macos_app_bundle(path: &str) -> Option<(String, String)> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let end_idx = if let Some(pos) = lower.find(".app/") {
        pos + 4
    } else if lower.ends_with(".app") {
        trimmed.len()
    } else {
        return None;
    };
    let bundle_path = trimmed[..end_idx].trim_end_matches('/').to_string();
    let bundle_name = bundle_path.rsplit('/').next()?.trim().to_string();
    if bundle_name.is_empty() || bundle_name.eq_ignore_ascii_case(".app") {
        return None;
    }
    Some((bundle_path, bundle_name))
}

/// Экранирует спецсимволы регулярных выражений (RE2/Go regexp, используемый в sing-box).
fn escape_go_regex(literal: &str) -> String {
    let mut out = String::with_capacity(literal.len() + 8);
    for ch in literal.chars() {
        if matches!(
            ch,
            '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Строит регулярное выражение `process_path_regex` для `.app`-бандла macOS, чтобы правило
/// охватывало все процессы и хелперы внутри `<app_name>.app/` (Renderer, Network, GPU и т.д.).
pub(crate) fn macos_app_bundle_regex(token: &str) -> Option<String> {
    let clean = token.trim().trim_end_matches('/');
    if clean.is_empty() || !clean.to_ascii_lowercase().ends_with(".app") {
        return None;
    }
    if clean.eq_ignore_ascii_case(".app") {
        return None;
    }
    if clean.contains('/') {
        Some(format!("^{}/", escape_go_regex(clean)))
    } else {
        Some(format!("(^|/){}/", escape_go_regex(clean)))
    }
}

/// Группирует список запущенных процессов macOS:
/// - все процессы, находящиеся внутри одного `<app_name>.app`, объединяются в одну запись
///   с именем `<app_name>.app`, путём к `.app`-бандлу и счётчиком `process_count`;
/// - остальные (не `.app`) процессы дедуплицируются по `(name, path)`;
/// - `.app`-приложения выводятся сверху списка в алфавитном порядке, затем прочие процессы.
pub(crate) fn group_macos_running_apps(raw: Vec<RunningApp>) -> Vec<RunningApp> {
    let mut grouped: BTreeMap<String, RunningApp> = BTreeMap::new();

    for app in raw {
        if let Some(ref p) = app.path {
            if let Some((bundle_path, bundle_name)) = extract_macos_app_bundle(p) {
                let key = format!("0:{}", bundle_path.to_ascii_lowercase());
                grouped
                    .entry(key)
                    .and_modify(|existing| {
                        let c = existing.process_count.unwrap_or(1) + 1;
                        existing.process_count = Some(c);
                    })
                    .or_insert_with(|| RunningApp {
                        pid: app.pid,
                        name: bundle_name,
                        path: Some(bundle_path),
                        title: None,
                        process_count: Some(1),
                        is_app_bundle: Some(true),
                    });
                continue;
            }
        }

        let path_key = app.path.as_deref().unwrap_or("").to_ascii_lowercase();
        let name_key = app.name.to_ascii_lowercase();
        let key = format!("1:{name_key}:{path_key}");
        grouped
            .entry(key)
            .and_modify(|existing| {
                let c = existing.process_count.unwrap_or(1) + 1;
                existing.process_count = Some(c);
            })
            .or_insert_with(|| RunningApp {
                pid: app.pid,
                name: app.name,
                path: app.path,
                title: app.title,
                process_count: Some(1),
                is_app_bundle: Some(false),
            });
    }

    let mut out: Vec<RunningApp> = grouped.into_values().collect();
    out.sort_by(|a, b| {
        let a_bundle = a.is_app_bundle.unwrap_or(false);
        let b_bundle = b.is_app_bundle.unwrap_or(false);
        b_bundle
            .cmp(&a_bundle)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.path.cmp(&b.path))
    });
    out
}

pub(crate) struct ProcessTokens {
    pub(crate) names: Vec<String>,
    pub(crate) paths: Vec<String>,
    pub(crate) path_regexes: Vec<String>,
}

pub(crate) fn split_process_tokens(list: &[String]) -> ProcessTokens {
    let mut names: Vec<String> = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    let mut path_regexes: Vec<String> = Vec::new();

    for s in list {
        let token = s.trim();
        if token.is_empty() {
            continue;
        }

        if let Some(regex) = macos_app_bundle_regex(token) {
            path_regexes.push(regex);
            continue;
        }

        if token.contains('/') || token.contains('\\') {
            paths.push(token.to_string());

            #[cfg(target_os = "windows")]
            {
                let low = token.to_ascii_lowercase();
                if low != token {
                    paths.push(low);
                }
            }
        } else {
            push_process_name_variants(&mut names, token);
        }
    }

    names.sort_unstable();
    names.dedup();
    paths.sort_unstable();
    paths.dedup();
    path_regexes.sort_unstable();
    path_regexes.dedup();

    ProcessTokens {
        names,
        paths,
        path_regexes,
    }
}

pub(crate) fn apply_split_routing(cfg: &mut serde_json::Value, split: &SplitRoutingSettings) {
    if !split.enabled {
        return;
    }

    let root = match cfg.as_object_mut() {
        Some(v) => v,
        None => return,
    };

    if !root.contains_key("route") || !root.get("route").unwrap().is_object() {
        root.insert("route".into(), Value::Object(Map::new()));
    }

    let route = root
        .get_mut("route")
        .and_then(|v| v.as_object_mut())
        .unwrap();

    route.insert(
        "final".to_string(),
        Value::String(split.direct_outbound.clone()),
    );

    route.insert("auto_detect_interface".to_string(), Value::Bool(true));

    let has_process_rules = split.bypass_apps.iter().any(|s| !s.trim().is_empty())
        || split.proxy_apps.iter().any(|s| !s.trim().is_empty());

    if has_process_rules {
        route.insert("find_process".to_string(), Value::Bool(true));
    }

    let mut rules: Vec<Value> = vec![
        json!({ "inbound": ["tun-in"], "action": "sniff" }),
        json!({ "protocol": ["dns"], "action": "hijack-dns" }),
    ];

    let bypass = split_process_tokens(&split.bypass_apps);
    if !bypass.path_regexes.is_empty() {
        rules.push(json!({
            "inbound": ["tun-in"],
            "process_path_regex": bypass.path_regexes,
            "outbound": split.direct_outbound
        }));
    }
    if !bypass.paths.is_empty() {
        rules.push(json!({
            "inbound": ["tun-in"],
            "process_path": bypass.paths,
            "outbound": split.direct_outbound
        }));
    }
    if !bypass.names.is_empty() {
        rules.push(json!({
            "inbound": ["tun-in"],
            "process_name": bypass.names,
            "outbound": split.direct_outbound
        }));
    }

    let bypass_domains: Vec<String> = split
        .bypass_domains
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    if !bypass_domains.is_empty() {
        rules.push(json!({
            "inbound": ["tun-in"],
            "domain_suffix": bypass_domains,
            "outbound": split.direct_outbound
        }));
    }

    let proxy = split_process_tokens(&split.proxy_apps);
    if !proxy.path_regexes.is_empty() {
        rules.push(json!({
            "inbound": ["tun-in"],
            "process_path_regex": proxy.path_regexes,
            "outbound": split.proxy_outbound
        }));
    }
    if !proxy.paths.is_empty() {
        rules.push(json!({
            "inbound": ["tun-in"],
            "process_path": proxy.paths,
            "outbound": split.proxy_outbound
        }));
    }
    if !proxy.names.is_empty() {
        rules.push(json!({
            "inbound": ["tun-in"],
            "process_name": proxy.names,
            "outbound": split.proxy_outbound
        }));
    }

    let proxy_domains: Vec<String> = split
        .proxy_domains
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if !proxy_domains.is_empty() {
        rules.push(json!({
            "inbound": ["tun-in"],
            "domain_suffix": proxy_domains,
            "outbound": split.proxy_outbound
        }));
    }

    route.insert("rules".to_string(), Value::Array(rules));
}

#[tauri::command]
pub fn list_running_apps() -> Result<Vec<RunningApp>, String> {
    #[cfg(target_os = "windows")]
    {
        return list_running_apps_windows();
    }

    #[cfg(target_os = "macos")]
    {
        let mut sys = System::new_all();
        sys.refresh_processes(ProcessesToUpdate::All, false);
        let raw: Vec<RunningApp> = sys
            .processes()
            .iter()
            .map(|(pid, proc_)| RunningApp {
                pid: pid.to_string().parse::<u32>().unwrap_or(0),
                name: proc_.name().to_string_lossy().into_owned(),
                path: proc_.exe().map(|p| p.display().to_string()),
                title: None,
                process_count: None,
                is_app_bundle: None,
            })
            .collect();
        Ok(group_macos_running_apps(raw))
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let mut sys = System::new_all();
        sys.refresh_processes(ProcessesToUpdate::All, false);

        let mut out: Vec<RunningApp> = sys
            .processes()
            .iter()
            .map(|(pid, proc_)| RunningApp {
                pid: pid.to_string().parse::<u32>().unwrap_or(0),
                name: proc_.name().to_os_string().into_string().unwrap_or_default(),
                path: proc_.exe().map(|p| p.display().to_string()),
                title: None,
                process_count: None,
                is_app_bundle: None,
            })
            .collect();

        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        out.dedup_by(|a, b| a.pid == b.pid);

        Ok(out)
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn list_running_apps_windows() -> Result<Vec<RunningApp>, String> {
    let ps = r#"
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$OutputEncoding = [System.Text.UTF8Encoding]::new($false)

Get-Process |
  Where-Object { $_.MainWindowHandle -ne 0 -and $_.Path -and $_.Path -ne "" } |
  Select-Object Id,ProcessName,Path,MainWindowTitle |
  Sort-Object ProcessName |
  ConvertTo-Json -Depth 3 -Compress
"#;

    let mut cmd = Command::new("powershell.exe");
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            ps,
        ])
        .output()
        .map_err(|e| e.to_string())?;

    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).to_string());
    }

    let stdout = String::from_utf8(out.stdout)
        .map_err(|e| format!("PowerShell вернул не UTF-8: {e}"))?
        .trim()
        .trim_start_matches('\u{feff}')
        .to_string();

    if stdout.is_empty() || stdout == "null" {
        return Ok(vec![]);
    }

    let v: Value = serde_json::from_str(&stdout)
        .map_err(|e| format!("Не удалось разобрать JSON процессов: {e}; stdout={stdout}"))?;

    let arr = match v {
        Value::Array(a) => a,
        Value::Object(_) => vec![v],
        _ => vec![],
    };

    let mut res = Vec::new();
    for item in arr {
        let pid = item.get("Id").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
        let pname = item
            .get("ProcessName")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let path = item
            .get("Path")
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let title = item
            .get("MainWindowTitle")
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        if pname.is_empty() {
            continue;
        }

        let name = if pname.to_ascii_lowercase().ends_with(".exe") {
            pname
        } else {
            format!("{pname}.exe")
        };

        res.push(RunningApp {
            pid,
            name,
            path,
            title,
            process_count: None,
            is_app_bundle: None,
        });
    }

    Ok(res)
}

#[tauri::command]
pub fn get_socks5_inbound(state: SharedState) -> bool {
    state.settings.lock().unwrap().socks5_inbound
}

#[tauri::command]
pub fn set_socks5_inbound(state: SharedState, enabled: bool) -> Result<(), String> {
    let mut s = state.settings.lock().unwrap();
    info!("SOCKS5 inbound: {}", if enabled { "включён" } else { "выключен" });
    s.socks5_inbound = enabled;
    s.save(&state.settings_path).map_err(|e| {
        error!("Не удалось сохранить настройку SOCKS5 inbound: {}", e);
        e
    })
}

pub(crate) fn apply_socks5_inbound(cfg: &mut serde_json::Value, enabled: bool, proxy_outbound: &str) {
    let root = match cfg.as_object_mut() {
        Some(v) => v,
        None => return,
    };

    // --- inbounds ---
    if !root.contains_key("inbounds") || !root.get("inbounds").unwrap().is_array() {
        root.insert("inbounds".into(), Value::Array(vec![]));
    }
    let inbounds = root
        .get_mut("inbounds")
        .and_then(|v| v.as_array_mut())
        .unwrap();

    // удалить старый socks-in (если был)
    inbounds.retain(|ib| ib.get("tag").and_then(|v| v.as_str()) != Some("socks-in"));

    if enabled {
        inbounds.push(json!({
            "type": "socks",
            "tag": "socks-in",
            "listen": "127.0.0.1",
            "listen_port": 5613,
        }));
    }

    // --- route.rules ---
    if !root.contains_key("route") || !root.get("route").unwrap().is_object() {
        root.insert("route".into(), Value::Object(Map::new()));
    }
    let route = root
        .get_mut("route")
        .and_then(|v| v.as_object_mut())
        .unwrap();

    if !route.contains_key("rules") || !route.get("rules").unwrap().is_array() {
        route.insert("rules".into(), Value::Array(vec![]));
    }
    let rules = route
        .get_mut("rules")
        .and_then(|v| v.as_array_mut())
        .unwrap();

    // удалить старые правила, относящиеся к socks-in:
    // 1) sniff action для socks-in
    // 2) простое правило socks-in -> outbound
    rules.retain(|r| {
        let o = match r.as_object() {
            Some(x) => x,
            None => return true,
        };

        let inbound_is_socks = match o.get("inbound").and_then(|v| v.as_array()) {
            Some(a) => a.iter().any(|x| x.as_str() == Some("socks-in")),
            None => false,
        };

        if !inbound_is_socks {
            return true;
        }

        let action = o.get("action").and_then(|v| v.as_str());
        if action == Some("sniff") {
            return false;
        }

        let outbound = o.get("outbound").and_then(|v| v.as_str());
        let has_action = o.contains_key("action");
        let has_other_conditions = o.contains_key("process_name")
            || o.contains_key("process_path")
            || o.contains_key("process_path_regex")
            || o.contains_key("domain_suffix")
            || o.contains_key("ip_cidr")
            || o.contains_key("port")
            || o.contains_key("network")
            || o.contains_key("protocol");

        if !has_action && !has_other_conditions && outbound.is_some() {
            return false;
        }

        true
    });

    if enabled {
        // вставить sniff и outbound-правило как можно выше
        // сразу после уже существующих sniff/hijack-dns правил
        let mut insert_at = 0usize;
        for (i, r) in rules.iter().enumerate() {
            let action = r
                .as_object()
                .and_then(|o| o.get("action"))
                .and_then(|a| a.as_str());
            if action == Some("sniff") || action == Some("hijack-dns") {
                insert_at = i + 1;
            }
        }

        rules.insert(
            insert_at,
            json!({
                "inbound": ["socks-in"],
                "action": "sniff"
            }),
        );
        insert_at += 1;

        let out = if proxy_outbound.trim().is_empty() {
            "proxy"
        } else {
            proxy_outbound
        };

        rules.insert(
            insert_at,
            json!({
                "inbound": ["socks-in"],
                "outbound": out
            }),
        );
    }
}

#[tauri::command]
pub fn list_running_processes() -> Result<Vec<RunningApp>, String> {
    #[cfg(target_os = "macos")]
    {
        let mut sys = System::new_all();
        sys.refresh_processes(ProcessesToUpdate::All, false);

        let mut out: Vec<RunningApp> = sys
            .processes()
            .iter()
            .map(|(pid, proc_)| {
                let pid_u32: u32 = pid.to_string().parse::<u32>().unwrap_or(0);
                RunningApp {
                    pid: pid_u32,
                    name: proc_.name().to_string_lossy().into_owned(),
                    path: proc_.exe().map(|p| p.display().to_string()),
                    title: None,
                    process_count: None,
                    is_app_bundle: None,
                }
            })
            .collect();

        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(out)
    }

    #[cfg(not(target_os = "macos"))]
    {
        Err("list_running_processes реализована только для macOS".to_string())
    }
}

/* TODO remove below */
#[tauri::command]
pub fn get_macos_tunneled_processes(state: SharedState) -> Vec<String> {
    state
        .settings
        .lock()
        .unwrap()
        .macos_tunneled_processes
        .clone()
}

#[tauri::command]
pub fn set_macos_tunneled_processes(state: SharedState, processes: Vec<String>) -> Result<(), String> {
    let mut s = state.settings.lock().unwrap();
    let mut p = processes;
    p.sort();
    p.dedup();
    info!("Список процессов macOS для туннеля обновлён: {} шт.", p.len());
    s.macos_tunneled_processes = p;
    s.save(&state.settings_path)
}

#[tauri::command]
pub fn set_macos_process_tunnel_enabled(state: SharedState, enabled: bool) -> Result<(), String> {
    let mut s = state.settings.lock().unwrap();
    info!("Туннелирование процессов macOS: {}", if enabled { "включено" } else { "выключено" });
    s.macos_process_tunnel_enabled = enabled;
    s.save(&state.settings_path)
}

/* TODO remove upper */

#[cfg(target_os = "macos")]
pub(crate) fn patch_config_for_macos_process_rules(cfg: &mut Value, settings: &LocalSettings) {
    if !settings.macos_process_tunnel_enabled {
        return;
    }

    let processes = settings
        .macos_tunneled_processes
        .iter()
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .collect::<Vec<_>>();
    if processes.is_empty() {
        return;
    }
    let route = cfg
        .as_object_mut()
        .and_then(|root| root.get_mut("route"))
        .and_then(|v| v.as_object_mut());
    if route.is_none() {
        // если route отсутствует — создаем
        if let Some(root) = cfg.as_object_mut() {
            root.insert("route".to_string(), serde_json::json!({}));
        }
    }
    let route = cfg
        .get_mut("route")
        .and_then(|v| v.as_object_mut())
        .unwrap();
    let rules = route
        .entry("rules".to_string())
        .or_insert_with(|| serde_json::json!([]));
    let rules_arr = rules.as_array_mut().unwrap();
    let rule = json!({
        "process_name": processes,
        "outbound": settings.split_routing.proxy_outbound
    });
    rules_arr.insert(0, rule);
}

/// Пускает трафик к `domains` мимо VPN: правило route → direct-outbound сразу после
/// sniff/hijack-dns и DNS-правило, резолвящее эти домены напрямую (без detour через прокси).
/// Вызывается последним при сборке конфига; повторный вызов не дублирует правила.
pub(crate) fn apply_direct_domains(cfg: &mut Value, domains: &[&str]) {
    let domains: Vec<Value> = domains
        .iter()
        .map(|d| d.trim())
        .filter(|d| !d.is_empty())
        .map(|d| Value::String(d.to_string()))
        .collect();
    if domains.is_empty() {
        return;
    }
    let Some(root) = cfg.as_object_mut() else {
        return;
    };

    let direct_tag = ensure_direct_outbound(root);
    let rules = route_rules_mut(root);
    let route_rule = json!({ "domain_suffix": domains, "outbound": direct_tag });
    // без sniff домен соединения из TUN неизвестен и domain_suffix не сработает
    insert_rule_after_sniff(rules, route_rule, true);

    // --- dns ---
    // Патчим только существующий список серверов: создание dns-секции с нуля
    // поменяло бы резолвер по умолчанию для всего трафика.
    let Some(dns) = root.get_mut("dns").and_then(|v| v.as_object_mut()) else {
        return;
    };
    let Some(servers) = dns.get_mut("servers").and_then(|v| v.as_array_mut()) else {
        return;
    };
    if servers.is_empty() {
        return;
    }
    let is_direct_server = |s: &Value, tag: &str| {
        s.get("tag").and_then(|t| t.as_str()) == Some(tag) && s.get("detour").is_none()
    };
    let dns_tag = if servers.iter().any(|s| is_direct_server(s, "bootstrap")) {
        "bootstrap".to_string()
    } else if servers.iter().any(|s| is_direct_server(s, "direct-dns")) {
        "direct-dns".to_string()
    } else {
        let bootstrap_taken = servers
            .iter()
            .any(|s| s.get("tag").and_then(|t| t.as_str()) == Some("bootstrap"));
        let tag = if bootstrap_taken { "direct-dns" } else { "bootstrap" }.to_string();
        servers.push(json!({ "type": "udp", "tag": tag, "server": "1.1.1.1" }));
        tag
    };

    if !dns.get("rules").map(|v| v.is_array()).unwrap_or(false) {
        dns.insert("rules".into(), Value::Array(vec![]));
    }
    let dns_rules = dns.get_mut("rules").and_then(|v| v.as_array_mut()).unwrap();
    let dns_rule = json!({ "domain_suffix": domains, "server": dns_tag });
    dns_rules.retain(|r| *r != dns_rule);
    dns_rules.insert(0, dns_rule);
}

/// Тег direct-outbound'а конфига; если его нет — добавляет `direct` (или `direct-bypass`,
/// если тег `direct` занят outbound'ом/endpoint'ом другого типа).
fn ensure_direct_outbound(root: &mut Map<String, Value>) -> String {
    let tag_taken = |root: &Map<String, Value>, tag: &str| {
        ["outbounds", "endpoints"].iter().any(|key| {
            root.get(*key)
                .and_then(|v| v.as_array())
                .map(|a| a.iter().any(|o| o.get("tag").and_then(|t| t.as_str()) == Some(tag)))
                .unwrap_or(false)
        })
    };
    let existing_direct = root
        .get("outbounds")
        .and_then(|v| v.as_array())
        .and_then(|a| {
            a.iter().find(|o| o.get("type").and_then(|t| t.as_str()) == Some("direct"))
        })
        .and_then(|o| o.get("tag").and_then(|t| t.as_str()))
        .map(|t| t.to_string());
    if let Some(tag) = existing_direct {
        return tag;
    }
    let tag = if tag_taken(root, "direct") { "direct-bypass" } else { "direct" }.to_string();
    if !root.get("outbounds").map(|v| v.is_array()).unwrap_or(false) {
        root.insert("outbounds".into(), Value::Array(vec![]));
    }
    root.get_mut("outbounds")
        .and_then(|v| v.as_array_mut())
        .unwrap()
        .push(json!({ "type": "direct", "tag": tag }));
    tag
}

/// `route.rules` конфига (создаёт `route` и `rules`, если их нет).
fn route_rules_mut(root: &mut Map<String, Value>) -> &mut Vec<Value> {
    if !root.get("route").map(|v| v.is_object()).unwrap_or(false) {
        root.insert("route".into(), Value::Object(Map::new()));
    }
    let route = root.get_mut("route").and_then(|v| v.as_object_mut()).unwrap();
    if !route.get("rules").map(|v| v.is_array()).unwrap_or(false) {
        route.insert("rules".into(), Value::Array(vec![]));
    }
    route.get_mut("rules").and_then(|v| v.as_array_mut()).unwrap()
}

/// Ставит `rule` сразу после последнего sniff/hijack-dns (выше всех правил на proxy),
/// убирая его прежнюю копию. `need_sniff` — добавить sniff в начало, если его нет.
fn insert_rule_after_sniff(rules: &mut Vec<Value>, rule: Value, need_sniff: bool) {
    rules.retain(|r| *r != rule);
    let action_of = |r: &Value| r.get("action").and_then(|a| a.as_str()).map(|s| s.to_string());
    if need_sniff && !rules.iter().any(|r| action_of(r).as_deref() == Some("sniff")) {
        rules.insert(0, json!({ "action": "sniff" }));
    }
    let insert_at = rules
        .iter()
        .rposition(|r| matches!(action_of(r).as_deref(), Some("sniff") | Some("hijack-dns")))
        .map(|i| i + 1)
        .unwrap_or(0);
    rules.insert(insert_at, rule);
}

/// Типы, у которых нет своего удалённого сервера.
const NON_SERVER_OUTBOUND_TYPES: &[&str] = &["direct", "block", "dns", "selector", "urltest"];

/// IP-литералы удалённых серверов профиля: `outbounds[].server` и
/// `endpoints[].peers[].address` (WireGuard/AmneziaWG). Возвращает (CIDR, число доменных имён).
fn collect_server_ip_cidrs(root: &Map<String, Value>) -> (Vec<String>, usize) {
    let mut cidrs: Vec<String> = Vec::new();
    let mut domains = 0usize;
    let mut push = |addr: &str| {
        let addr = addr.trim().trim_start_matches('[').trim_end_matches(']');
        if addr.is_empty() {
            return;
        }
        match addr.parse::<std::net::IpAddr>() {
            Ok(ip) => {
                let cidr = match ip {
                    std::net::IpAddr::V4(v4) => format!("{v4}/32"),
                    std::net::IpAddr::V6(v6) => format!("{v6}/128"),
                };
                if !cidrs.contains(&cidr) {
                    cidrs.push(cidr);
                }
            }
            Err(_) => domains += 1,
        }
    };

    let items = |key: &str| root.get(key).and_then(|v| v.as_array()).cloned().unwrap_or_default();
    for o in items("outbounds") {
        let ty = o.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if NON_SERVER_OUTBOUND_TYPES.contains(&ty) {
            continue;
        }
        if let Some(server) = o.get("server").and_then(|s| s.as_str()) {
            push(server);
        }
    }
    for e in items("endpoints") {
        if let Some(peers) = e.get("peers").and_then(|p| p.as_array()) {
            for peer in peers {
                if let Some(addr) = peer.get("address").and_then(|a| a.as_str()) {
                    push(addr);
                }
            }
        }
    }
    (cidrs, domains)
}

/// Пускает трафик к IP самих прокси-серверов профиля мимо VPN. Исходящие соединения ядра
/// к серверу должны идти через физический интерфейс (auto_detect_interface), но если какой-то
/// outbound не привязался к нему (замечено у shadowsocks+shadowtls и naive), соединение
/// попадает обратно в TUN и маршрутизируется в тот же proxy — петля из тысяч соединений,
/// пока не кончатся локальные порты. Правило направляет такой трафик в direct и рвёт петлю.
/// Доменные имена серверов не резолвим (это задержка и зависимость от DNS при сборке
/// конфига) — их только считаем. Возвращает (число IP, число пропущенных доменов).
/// Повторный вызов не дублирует правило.
pub(crate) fn apply_direct_server_ips(cfg: &mut Value) -> (usize, usize) {
    let Some(root) = cfg.as_object_mut() else {
        return (0, 0);
    };
    let (cidrs, domains) = collect_server_ip_cidrs(root);
    if cidrs.is_empty() {
        return (0, domains);
    }
    let count = cidrs.len();
    exclude_from_tun_routes(root, &cidrs);
    let direct_tag = ensure_direct_outbound(root);
    let rules = route_rules_mut(root);
    // правило по IP, sniff ему не нужен
    insert_rule_after_sniff(rules, json!({ "ip_cidr": cidrs, "outbound": direct_tag }), false);
    (count, domains)
}

/// Исключает адреса из маршрутов TUN (`route_exclude_address`): пакеты к ним идут по
/// системной таблице маршрутизации мимо TUN, независимо от привязки сокета к интерфейсу.
/// Одного правила `ip_cidr → direct` мало: на части машин (замечено на Intel Mac с
/// macOS 12) не привязывается и сам direct, его соединение снова попадает в TUN, и петля
/// продолжается до "too many open files". Существующие адреса профиля сохраняются.
fn exclude_from_tun_routes(root: &mut Map<String, Value>, cidrs: &[String]) {
    let Some(inbounds) = root.get_mut("inbounds").and_then(|v| v.as_array_mut()) else {
        return;
    };
    for ib in inbounds.iter_mut() {
        if ib.get("type").and_then(|t| t.as_str()) != Some("tun") {
            continue;
        }
        let Some(obj) = ib.as_object_mut() else { continue };
        let list = obj
            .entry("route_exclude_address".to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        if !list.is_array() {
            *list = Value::Array(Vec::new());
        }
        let arr = list.as_array_mut().unwrap();
        for c in cidrs {
            if !arr.iter().any(|v| v.as_str() == Some(c.as_str())) {
                arr.push(Value::String(c.clone()));
            }
        }
    }
}

/// Адрес DNS внутри TUN: следующий после адреса интерфейса в первой IPv4-подсети
/// tun-inbound'а (198.18.0.1/30 → 198.18.0.2). sing-box перехватывает DNS-пакеты,
/// пришедшие в TUN (hijack-dns), так что на этот адрес можно направить системный DNS.
pub(crate) fn tun_dns_address(cfg: &Value) -> Option<String> {
    let inbounds = cfg.get("inbounds")?.as_array()?;
    let tun = inbounds
        .iter()
        .find(|ib| ib.get("type").and_then(|t| t.as_str()) == Some("tun"))?;
    let mut candidates: Vec<&str> = Vec::new();
    for key in ["address", "inet4_address"] {
        match tun.get(key) {
            Some(Value::Array(a)) => candidates.extend(a.iter().filter_map(|v| v.as_str())),
            Some(Value::String(s)) => candidates.push(s),
            _ => {}
        }
    }
    candidates.into_iter().find_map(|c| {
        let ip: std::net::Ipv4Addr = c.split('/').next()?.trim().parse().ok()?;
        let next = u32::from(ip).checked_add(1)?;
        Some(std::net::Ipv4Addr::from(next).to_string())
    })
}

/// Частные диапазоны, которые при обходе локальной сети исключаются из маршрутов TUN.
/// Loopback не нужен: он в TUN не маршрутизируется. Собственная подсеть TUN (198.18.0.0/30,
/// у старых профилей 172.19.0.0/30, fdfe:dcba:9876::/126) остаётся рабочей: её connected-маршрут
/// уже, чем исключённый диапазон.
const PRIVATE_CIDRS: &[&str] = &[
    "10.0.0.0/8",
    "100.64.0.0/10",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "169.254.0.0/16",
    "fc00::/7",
    "fe80::/10",
];

/// Локальная сеть мимо VPN: адреса из частных диапазонов (192.168/16, 10/8, 172.16/12,
/// fc00::/7, link-local, loopback) идут в direct, чтобы работали принтеры, NAS и роутер.
/// Одного правила `ip_is_private → direct` мало: на Windows direct не всегда привязывается
/// к физическому интерфейсу, его соединение к LAN-адресу снова попадает в TUN, и возникает
/// петля (видели: SMB/QUIC к 192.168.1.x, тысячи соединений, сотни МБ/с «отдачи»). Поэтому
/// диапазоны ещё и исключаются из маршрутов TUN: такие пакеты в TUN вообще не попадают.
/// Повторный вызов не дублирует правило.
pub(crate) fn apply_direct_private_ips(cfg: &mut Value) {
    let Some(root) = cfg.as_object_mut() else {
        return;
    };
    let cidrs: Vec<String> = PRIVATE_CIDRS.iter().map(|s| s.to_string()).collect();
    exclude_from_tun_routes(root, &cidrs);
    let direct_tag = ensure_direct_outbound(root);
    let rules = route_rules_mut(root);
    insert_rule_after_sniff(rules, json!({ "ip_is_private": true, "outbound": direct_tag }), false);
}

fn is_ipv6_block(rule: &Value) -> bool {
    rule.as_object().is_some_and(|fields| {
        fields.len() == 2 && fields.get("ip_version").and_then(Value::as_u64) == Some(6)
            && fields.get("action").and_then(Value::as_str) == Some("reject")
    })
}

pub(crate) fn blocks_ipv6(config: &Value) -> bool {
    config.pointer("/route/rules").and_then(Value::as_array).is_some_and(|rules| rules.iter().any(is_ipv6_block))
}

/// Keep an explicit profile-wide IPv6 rejection ahead of any rules introduced by the app.
pub(crate) fn preserve_ipv6_block(config: &mut Value) {
    let Some(root) = config.as_object_mut() else { return };
    if let Some(inbounds) = root.get_mut("inbounds").and_then(Value::as_array_mut) {
        for inbound in inbounds.iter_mut().filter(|inbound| inbound.get("type").and_then(Value::as_str) == Some("tun")) {
            if let Some(exclusions) = inbound.get_mut("route_exclude_address").and_then(Value::as_array_mut) {
                exclusions.retain(|address| !address.as_str().is_some_and(|address| address.contains(':')));
            }
        }
    }
    let rules = route_rules_mut(root);
    rules.retain(|rule| !is_ipv6_block(rule));
    rules.insert(0, json!({"ip_version": 6, "action": "reject"}));
}

pub(crate) const PROXY_INBOUND_TAG: &str = "proxy-in";

/// Переводит собранный конфиг sing-box в режим локального прокси (без прав администратора):
/// - удаляет все `tun`-inbound'ы и добавляет `mixed` (HTTP + SOCKS5) на `127.0.0.1:<port>`;
/// - переводит WireGuard/AmneziaWG endpoints в userspace (`system: false`), чтобы не требовать root;
/// - перенаправляет правила `route.rules`, ссылавшиеся на удалённый TUN-тег, на `proxy-in`;
/// - гарантирует правило `sniff` для `proxy-in` (для доменных правил и bypass-доменов);
/// - убирает `route.auto_detect_interface` (без TUN петли невозможны, а сокет мониторинга не нужен);
/// - при совпадении порта с `socks-in` (5613) убирает дублирующий listener.
pub(crate) fn apply_proxy_mode(cfg: &mut Value, port: u16) {
    let Some(root) = cfg.as_object_mut() else {
        return;
    };

    let mut removed_tun_tags: Vec<String> = vec!["tun-in".to_string()];
    if !root.get("inbounds").map(|v| v.is_array()).unwrap_or(false) {
        root.insert("inbounds".into(), Value::Array(Vec::new()));
    }
    let inbounds = root
        .get_mut("inbounds")
        .and_then(|v| v.as_array_mut())
        .unwrap();

    inbounds.retain(|ib| {
        let ty = ib.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let tag = ib.get("tag").and_then(|v| v.as_str()).unwrap_or("");
        if ty == "tun" {
            if !tag.is_empty() && !removed_tun_tags.iter().any(|t| t == tag) {
                removed_tun_tags.push(tag.to_string());
            }
            return false;
        }
        if tag == PROXY_INBOUND_TAG {
            return false;
        }
        // Если пользователь выбрал порт 5613, избегаем конфликта с browser-proxy `socks-in`
        if tag == "socks-in"
            && ib.get("listen_port").and_then(|v| v.as_u64()) == Some(u64::from(port))
        {
            return false;
        }
        true
    });

    inbounds.insert(
        0,
        json!({
            "type": "mixed",
            "tag": PROXY_INBOUND_TAG,
            "listen": "127.0.0.1",
            "listen_port": port,
        }),
    );

    // WireGuard / AmneziaWG: userspace-режим (gVisor) работает без прав администратора.
    if let Some(endpoints) = root.get_mut("endpoints").and_then(|v| v.as_array_mut()) {
        for ep in endpoints.iter_mut() {
            if ep.get("type").and_then(|v| v.as_str()) == Some("wireguard") {
                if let Some(obj) = ep.as_object_mut() {
                    obj.insert("system".into(), json!(false));
                    obj.remove("name");
                    obj.insert("listen_port".into(), json!(0));
                }
            }
        }
    }

    // Переписываем ссылки на удалённый TUN-inbound в route.rules на `proxy-in`.
    let rules = route_rules_mut(root);
    for rule in rules.iter_mut() {
        let Some(obj) = rule.as_object_mut() else {
            continue;
        };
        match obj.get_mut("inbound") {
            Some(Value::String(s)) => {
                if removed_tun_tags.iter().any(|t| t == s) {
                    *s = PROXY_INBOUND_TAG.to_string();
                }
            }
            Some(Value::Array(arr)) => {
                let mut replaced = Vec::with_capacity(arr.len());
                for item in arr.iter() {
                    let mapped = match item.as_str() {
                        Some(s) if removed_tun_tags.iter().any(|t| t == s) => {
                            Value::String(PROXY_INBOUND_TAG.to_string())
                        }
                        _ => item.clone(),
                    };
                    if !replaced.contains(&mapped) {
                        replaced.push(mapped);
                    }
                }
                *arr = replaced;
            }
            _ => {}
        }
    }

    // Убеждаемся, что для proxy-in есть правило sniff (нужно для domain_suffix и bypass).
    let has_proxy_sniff = rules.iter().any(|r| {
        let Some(obj) = r.as_object() else { return false };
        if obj.get("action").and_then(|v| v.as_str()) != Some("sniff") {
            return false;
        }
        match obj.get("inbound") {
            None => true,
            Some(Value::String(s)) => s == PROXY_INBOUND_TAG,
            Some(Value::Array(a)) => a.iter().any(|v| v.as_str() == Some(PROXY_INBOUND_TAG)),
            _ => false,
        }
    });
    if !has_proxy_sniff {
        let insert_at = usize::from(rules.first().is_some_and(is_ipv6_block));
        rules.insert(
            insert_at,
            json!({ "inbound": [PROXY_INBOUND_TAG], "action": "sniff" }),
        );
    }

    if let Some(route) = root.get_mut("route").and_then(|v| v.as_object_mut()) {
        route.remove("auto_detect_interface");
    }
}

pub(crate) fn apply_recovery_probe(cfg: &mut Value, port: u16, proxy: &str) -> Result<(), String> {
    const TAG: &str = "ultunnel-recovery-probe";
    let root = cfg.as_object_mut().ok_or("Некорректная конфигурация для проверки скорости")?;
    let inbounds = root.entry("inbounds").or_insert_with(|| json!([]));
    let inbounds = inbounds.as_array_mut().ok_or("Некорректные inbounds для проверки скорости")?;
    if inbounds.iter().any(|inbound| inbound.get("tag").and_then(Value::as_str) == Some(TAG)) {
        return Err("В конфигурации уже используется тег проверки скорости".into());
    }
    inbounds.push(json!({"type": "mixed", "tag": TAG, "listen": "127.0.0.1", "listen_port": port}));
    let rules = route_rules_mut(root);
    let position = usize::from(rules.first().is_some_and(is_ipv6_block));
    rules.insert(position, json!({"inbound": [TAG], "action": "route", "outbound": proxy}));
    Ok(())
}

/// Теги outbound'ов, через которые проверяется здоровье соединения: (proxy, direct).
pub(crate) fn health_check_tags(cfg: &Value) -> (Option<String>, Option<String>) {
    let items = |key: &str| cfg.get(key).and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let all: Vec<Value> = items("outbounds").into_iter().chain(items("endpoints")).collect();
    let tag_of = |o: &Value| o.get("tag").and_then(|t| t.as_str()).map(|s| s.to_string());
    let proxy = all
        .iter()
        .filter_map(tag_of)
        .find(|t| t == "proxy");
    let direct = items("outbounds")
        .iter()
        .find(|o| o.get("type").and_then(|t| t.as_str()) == Some("direct"))
        .and_then(tag_of);
    (proxy, direct)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "admin.ultunnel.ru";

    #[test]
    fn recovery_probe_is_local_and_uses_the_profile_before_other_rules() {
        let mut config = server_profile();
        preserve_ipv6_block(&mut config);
        apply_recovery_probe(&mut config, 32123, "proxy").unwrap();
        let probe = &config["inbounds"][1];
        assert_eq!(probe["listen"], "127.0.0.1");
        assert_eq!(probe["listen_port"], 32123);
        let rule = &config["route"]["rules"][1];
        assert_eq!(rule["inbound"][0], probe["tag"]);
        assert_eq!(rule["outbound"], "proxy");
        assert!(apply_recovery_probe(&mut config, 32124, "proxy").is_err());
    }

    #[test]
    fn stock_ipv6_block_survives_split_routing_and_lan_bypass() {
        let mut config = server_profile();
        assert!(blocks_ipv6(&config));
        let split = SplitRoutingSettings { enabled: true, ..Default::default() };
        apply_split_routing(&mut config, &split);
        apply_direct_private_ips(&mut config);
        preserve_ipv6_block(&mut config);
        assert!(is_ipv6_block(&config["route"]["rules"][0]));
        let excludes = config["inbounds"][0]["route_exclude_address"].as_array().unwrap();
        assert!(excludes.iter().any(|address| address == "10.0.0.0/8"));
        assert!(excludes.iter().all(|address| !address.as_str().unwrap().contains(':')));
    }

    /// Форма профиля, приходящего с сервера.
    fn server_profile() -> Value {
        json!({
            "inbounds": [{ "type": "tun", "tag": "tun-in" }],
            "outbounds": [
                { "type": "vless", "tag": "proxy" },
                { "type": "direct", "tag": "direct" },
                { "type": "block", "tag": "block" }
            ],
            "route": {
                "final": "proxy",
                "rules": [
                    { "inbound": ["tun-in"], "action": "sniff" },
                    { "protocol": ["dns"], "action": "hijack-dns" },
                    { "ip_version": 6, "action": "reject" },
                    { "inbound": ["tun-in"], "outbound": "proxy" }
                ]
            },
            "dns": {
                "servers": [
                    { "type": "udp", "tag": "bootstrap", "server": "1.1.1.1" },
                    { "type": "https", "tag": "remote-dns", "server": "1.1.1.1", "detour": "proxy" }
                ],
                "final": "remote-dns"
            }
        })
    }

    fn rules(cfg: &Value) -> &Vec<Value> {
        cfg["route"]["rules"].as_array().unwrap()
    }

    fn bypass_index(cfg: &Value) -> usize {
        rules(cfg)
            .iter()
            .position(|r| r.get("domain_suffix") == Some(&json!([HOST])))
            .expect("bypass rule missing")
    }

    #[test]
    fn server_profile_rule_goes_after_hijack_dns_before_catch_all() {
        let mut cfg = server_profile();
        apply_direct_domains(&mut cfg, &[HOST]);

        let i = bypass_index(&cfg);
        assert_eq!(i, 2);
        assert_eq!(rules(&cfg)[i]["outbound"], "direct");
        assert_eq!(rules(&cfg)[i - 1]["action"], "hijack-dns");
        assert_eq!(rules(&cfg)[i + 1]["action"], "reject");
        assert_eq!(rules(&cfg).len(), 5);
        // direct-outbound уже был — новых не добавляем
        assert_eq!(cfg["outbounds"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn split_mode_rule_goes_after_socks_sniff_before_socks_proxy() {
        let mut cfg = server_profile();
        let split = SplitRoutingSettings {
            enabled: true,
            proxy_domains: vec!["google.com".into()],
            ..Default::default()
        };
        apply_split_routing(&mut cfg, &split);
        apply_socks5_inbound(&mut cfg, true, "proxy");
        apply_direct_domains(&mut cfg, &[HOST]);

        let i = bypass_index(&cfg);
        assert_eq!(rules(&cfg)[i - 1], json!({ "inbound": ["socks-in"], "action": "sniff" }));
        assert_eq!(rules(&cfg)[i + 1], json!({ "inbound": ["socks-in"], "outbound": "proxy" }));
    }

    #[test]
    fn adds_direct_outbound_and_sniff_when_missing() {
        let mut cfg = json!({
            "outbounds": [{ "type": "vless", "tag": "direct" }],
            "route": { "rules": [{ "inbound": ["tun-in"], "outbound": "direct" }] }
        });
        apply_direct_domains(&mut cfg, &[HOST]);

        let outbounds = cfg["outbounds"].as_array().unwrap();
        assert_eq!(outbounds[1], json!({ "type": "direct", "tag": "direct-bypass" }));
        assert_eq!(rules(&cfg)[0], json!({ "action": "sniff" }));
        assert_eq!(rules(&cfg)[1]["outbound"], "direct-bypass");
        // без dns-секции DNS не трогаем
        assert!(cfg.get("dns").is_none());
    }

    #[test]
    fn resolves_domain_via_direct_dns_server() {
        let mut cfg = server_profile();
        apply_direct_domains(&mut cfg, &[HOST]);
        assert_eq!(cfg["dns"]["rules"][0], json!({ "domain_suffix": [HOST], "server": "bootstrap" }));
        assert_eq!(cfg["dns"]["servers"].as_array().unwrap().len(), 2);
        assert_eq!(cfg["dns"]["final"], "remote-dns");

        // нет сервера без detour — добавляем свой, не меняя основной
        let mut cfg = server_profile();
        cfg["dns"]["servers"] = json!([
            { "type": "https", "tag": "remote-dns", "server": "1.1.1.1", "detour": "proxy" }
        ]);
        apply_direct_domains(&mut cfg, &[HOST]);
        let servers = cfg["dns"]["servers"].as_array().unwrap();
        assert_eq!(servers[0]["tag"], "remote-dns");
        assert_eq!(servers[1], json!({ "type": "udp", "tag": "bootstrap", "server": "1.1.1.1" }));
        assert_eq!(cfg["dns"]["rules"][0]["server"], "bootstrap");
    }

    #[test]
    fn is_idempotent() {
        let mut once = server_profile();
        apply_direct_domains(&mut once, &[HOST]);
        let mut twice = once.clone();
        apply_direct_domains(&mut twice, &[HOST]);
        assert_eq!(once, twice);
    }

    fn ip_rule(cfg: &Value) -> Option<(usize, &Value)> {
        rules(cfg).iter().enumerate().find(|(_, r)| r.get("ip_cidr").is_some())
    }

    #[test]
    fn server_ips_go_direct_after_hijack_dns() {
        let mut cfg = server_profile();
        cfg["outbounds"][0]["server"] = json!("84.201.147.52");
        cfg["outbounds"].as_array_mut().unwrap().push(
            json!({ "type": "shadowtls", "tag": "proxy-shadowtls", "server": "2001:db8::1" }),
        );
        assert_eq!(apply_direct_server_ips(&mut cfg), (2, 0));

        let (i, rule) = ip_rule(&cfg).expect("ip rule missing");
        assert_eq!(i, 2);
        assert_eq!(rules(&cfg)[i - 1]["action"], "hijack-dns");
        assert_eq!(rule["ip_cidr"], json!(["84.201.147.52/32", "2001:db8::1/128"]));
        assert_eq!(rule["outbound"], "direct");
        assert_eq!(cfg["outbounds"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn server_ips_are_excluded_from_tun_routes() {
        let mut cfg = json!({
            "inbounds": [
                { "type": "tun", "tag": "tun-in", "route_exclude_address": ["10.1.0.0/16", "84.201.147.52/32"] },
                { "type": "socks", "tag": "socks-in" }
            ],
            "outbounds": [{ "type": "naive", "tag": "proxy", "server": "84.201.147.52" },
                          { "type": "trojan", "tag": "p2", "server": "192.0.2.10" }]
        });
        apply_direct_server_ips(&mut cfg);
        apply_direct_server_ips(&mut cfg);
        assert_eq!(
            cfg["inbounds"][0]["route_exclude_address"],
            json!(["10.1.0.0/16", "84.201.147.52/32", "192.0.2.10/32"])
        );
        assert!(cfg["inbounds"][1].get("route_exclude_address").is_none());
    }

    #[test]
    fn tun_dns_address_is_next_ipv4() {
        let cfg = json!({ "inbounds": [
            { "type": "socks", "tag": "socks-in" },
            { "type": "tun", "address": ["fdfe:dcba:9876::1/126", "198.18.0.1/30"] }
        ]});
        assert_eq!(tun_dns_address(&cfg).as_deref(), Some("198.18.0.2"));
        let legacy = json!({ "inbounds": [{ "type": "tun", "inet4_address": "172.19.0.1/30" }] });
        assert_eq!(tun_dns_address(&legacy).as_deref(), Some("172.19.0.2"));
        assert_eq!(tun_dns_address(&json!({ "inbounds": [{ "type": "socks" }] })), None);
    }

    #[test]
    fn server_domains_are_skipped() {
        let mut cfg = server_profile();
        cfg["outbounds"][0]["server"] = json!("vpn.example.com");
        let before = cfg.clone();
        assert_eq!(apply_direct_server_ips(&mut cfg), (0, 1));
        assert_eq!(cfg, before);
    }

    #[test]
    fn wireguard_peer_addresses_and_duplicates() {
        let mut cfg = json!({
            "endpoints": [{
                "type": "wireguard", "tag": "proxy", "address": ["10.0.0.2/32"],
                "peers": [{ "address": "203.0.113.7", "port": 51820 }, { "address": "[2001:db8::2]" }]
            }],
            "outbounds": [
                { "type": "direct", "tag": "direct", "server": "198.51.100.1" },
                { "type": "vless", "tag": "other", "server": "203.0.113.7" }
            ]
        });
        assert_eq!(apply_direct_server_ips(&mut cfg), (2, 0));
        let (_, rule) = ip_rule(&cfg).unwrap();
        assert_eq!(rule["ip_cidr"], json!(["203.0.113.7/32", "2001:db8::2/128"]));
        // sniff для правила по IP не нужен
        assert!(rules(&cfg).iter().all(|r| r.get("action").is_none()));
    }

    #[test]
    fn server_ips_rule_is_idempotent_and_combines_with_domains() {
        let mut once = server_profile();
        once["outbounds"][0]["server"] = json!("84.201.147.52");
        apply_direct_domains(&mut once, &[HOST]);
        apply_direct_server_ips(&mut once);
        let mut twice = once.clone();
        apply_direct_server_ips(&mut twice);
        assert_eq!(once, twice);
        assert_eq!(rules(&once).len(), 6);
    }

    #[test]
    fn creates_direct_outbound_when_missing() {
        let mut cfg = json!({ "outbounds": [{ "type": "trojan", "tag": "proxy", "server": "192.0.2.10" }] });
        apply_direct_server_ips(&mut cfg);
        assert_eq!(cfg["outbounds"][1], json!({ "type": "direct", "tag": "direct" }));
        assert_eq!(rules(&cfg)[0], json!({ "ip_cidr": ["192.0.2.10/32"], "outbound": "direct" }));
    }

    #[test]
    fn private_ips_go_direct_once() {
        let mut cfg = server_profile();
        apply_direct_private_ips(&mut cfg);
        apply_direct_private_ips(&mut cfg);
        let r = rules(&cfg);
        let n = r.iter().filter(|x| x.get("ip_is_private") == Some(&json!(true))).count();
        assert_eq!(n, 1, "{r:?}");
        let (proxy, direct) = health_check_tags(&cfg);
        assert_eq!(direct.as_deref(), Some("direct"));
        let _ = proxy;
    }

    #[test]
    fn private_ips_are_excluded_from_tun_routes_once() {
        let mut cfg = server_profile();
        cfg["inbounds"][0]["route_exclude_address"] = json!(["84.201.147.52/32"]);
        apply_direct_private_ips(&mut cfg);
        apply_direct_private_ips(&mut cfg);
        let mut expected = vec!["84.201.147.52/32".to_string()];
        expected.extend(PRIVATE_CIDRS.iter().map(|s| s.to_string()));
        assert_eq!(cfg["inbounds"][0]["route_exclude_address"], json!(expected));
    }

    #[test]
    fn proxy_mode_replaces_tun_with_mixed_and_rewrites_rules() {
        let mut cfg = server_profile();
        cfg["route"]["auto_detect_interface"] = json!(true);
        cfg["endpoints"] = json!([{
            "type": "wireguard",
            "tag": "wg-ep",
            "system": true,
            "name": "utun9",
            "peers": [{ "address": "1.2.3.4", "port": 51820 }]
        }]);

        apply_proxy_mode(&mut cfg, 10808);
        // Идемпотентность
        apply_proxy_mode(&mut cfg, 10808);

        let inbounds = cfg["inbounds"].as_array().unwrap();
        assert_eq!(inbounds.len(), 1);
        assert_eq!(inbounds[0]["type"], "mixed");
        assert_eq!(inbounds[0]["tag"], PROXY_INBOUND_TAG);
        assert_eq!(inbounds[0]["listen"], "127.0.0.1");
        assert_eq!(inbounds[0]["listen_port"], 10808);

        // WireGuard переведён в userspace
        assert_eq!(cfg["endpoints"][0]["system"], json!(false));
        assert!(cfg["endpoints"][0].get("name").is_none());
        assert_eq!(cfg["endpoints"][0]["listen_port"], json!(0));

        // Правила переписаны с tun-in на proxy-in, auto_detect_interface убран
        let r = rules(&cfg);
        assert!(r.iter().all(|rule| !rule.to_string().contains("tun-in")), "{r:?}");
        assert!(r.iter().any(|rule| rule == &json!({"inbound": [PROXY_INBOUND_TAG], "action": "sniff"})));
        assert!(r.iter().any(|rule| rule == &json!({"inbound": [PROXY_INBOUND_TAG], "outbound": "proxy"})));
        assert!(cfg["route"].get("auto_detect_interface").is_none());
    }

    #[test]
    fn proxy_mode_works_with_split_routing_and_avoids_socks_port_collision() {
        let mut cfg = server_profile();
        let split = SplitRoutingSettings {
            enabled: true,
            proxy_domains: vec!["example.com".into()],
            ..Default::default()
        };
        apply_split_routing(&mut cfg, &split);
        apply_socks5_inbound(&mut cfg, true, "proxy");
        apply_proxy_mode(&mut cfg, 5613);

        let inbounds = cfg["inbounds"].as_array().unwrap();
        assert_eq!(inbounds.len(), 1);
        assert_eq!(inbounds[0]["tag"], PROXY_INBOUND_TAG);
        assert_eq!(inbounds[0]["listen_port"], 5613);
        let r = rules(&cfg);
        assert!(r.iter().any(|rule| {
            rule.get("domain_suffix") == Some(&json!(["example.com"]))
                && rule.get("inbound") == Some(&json!([PROXY_INBOUND_TAG]))
        }));
    }

    #[test]
    fn extra_profile_routes_build_isolated_outbounds_socks_ports_and_domain_rules() {
        let mut settings = LocalSettings::default();
        settings.selected_config = Some("NL VLESS".into());
        settings.socks5_inbound = true;
        settings.split_routing.enabled = true;
        settings.split_routing.proxy_domains = vec![
            "example.com".into(),
            "youtube.com".into(),
            "github.com".into(),
        ];
        settings
            .split_routing
            .domain_profiles
            .insert("www.YouTube.com".into(), "DE WireGuard".into());
        settings
            .split_routing
            .domain_profiles
            .insert("github.com".into(), "US Shadowsocks".into());
        // Активный профиль не должен дублироваться как extra-профиль
        settings
            .split_routing
            .domain_profiles
            .insert("example.com".into(), "NL VLESS".into());
        // Несуществующий профиль игнорируется без ошибки
        settings
            .split_routing
            .domain_profiles
            .insert("ghost.example".into(), "Removed Profile".into());

        let all_configs = vec![
            ProxyConfig {
                name: "NL VLESS".into(),
                config: server_profile(),
                speedtest_base_url: None,
                subscription_url: None,
                olcrtc_doc_url: None,
            },
            ProxyConfig {
                name: "DE WireGuard".into(),
                config: json!({
                    "endpoints": [{
                        "type": "wireguard",
                        "tag": "proxy",
                        "system": true,
                        "name": "utun3",
                        "peers": [{ "address": "198.51.100.10", "port": 51820 }]
                    }],
                    "outbounds": [{ "type": "direct", "tag": "direct" }]
                }),
                speedtest_base_url: None,
                subscription_url: None,
                olcrtc_doc_url: None,
            },
            ProxyConfig {
                name: "US Shadowsocks".into(),
                config: json!({
                    "outbounds": [
                        { "type": "shadowsocks", "tag": "proxy", "server": "203.0.113.20", "server_port": 443, "detour": "stls" },
                        { "type": "shadowtls", "tag": "stls", "server": "203.0.113.21", "server_port": 443 }
                    ]
                }),
                speedtest_base_url: None,
                subscription_url: None,
                olcrtc_doc_url: None,
            },
        ];

        // В proxy_mode порт 5614 занят основным прокси — должен выделиться 5615 и 5616
        settings.connection_mode = "proxy".into();
        settings.proxy_port = 5614;

        let routes = build_extra_profile_routes(
            &settings,
            &all_configs,
            settings.selected_config.as_deref(),
            true,
        );
        assert_eq!(routes.len(), 2);
        assert_eq!(routes[0].profile_name, "DE WireGuard");
        assert_eq!(routes[0].socks_port, Some(5615));
        assert_eq!(routes[0].domains, vec!["youtube.com"]);
        assert_eq!(routes[0].endpoints.len(), 1);
        assert_eq!(routes[0].endpoints[0]["system"], json!(false));

        assert_eq!(routes[1].profile_name, "US Shadowsocks");
        assert_eq!(routes[1].socks_port, Some(5616));
        assert_eq!(routes[1].domains, vec!["github.com"]);
        assert_eq!(routes[1].outbounds.len(), 2);

        let mut cfg = server_profile();
        apply_split_routing(&mut cfg, &settings.split_routing);
        apply_socks5_inbound(&mut cfg, true, "proxy");
        apply_extra_profile_routes(&mut cfg, &routes, true, "proxy");
        let (server_ips, _) = apply_direct_server_ips(&mut cfg);
        assert_eq!(server_ips, 3); // 198.51.100.10, 203.0.113.20, 203.0.113.21

        // Правила для youtube.com и github.com стоят ДО общего правила proxy_domains -> proxy
        let r = rules(&cfg);
        let yt_pos = r
            .iter()
            .position(|rule| rule.get("outbound") == Some(&json!("site-profile-0")) && rule.get("domain_suffix").is_some())
            .expect("youtube custom profile rule missing");
        let gh_pos = r
            .iter()
            .position(|rule| rule.get("outbound") == Some(&json!("site-profile-1")) && rule.get("domain_suffix").is_some())
            .expect("github custom profile rule missing");
        let default_pos = r
            .iter()
            .position(|rule| rule.get("outbound") == Some(&json!("proxy")) && rule.get("domain_suffix").is_some())
            .expect("default proxy_domains rule missing");
        assert!(yt_pos < default_pos);
        assert!(gh_pos < default_pos);

        // В proxy_mode правила переписываются на proxy-in, а socks-profile-* inbounds сохраняются
        apply_proxy_mode(&mut cfg, 5614);
        let inbounds = cfg["inbounds"].as_array().unwrap();
        assert!(inbounds.iter().any(|ib| ib["tag"] == "proxy-in" && ib["listen_port"] == 5614));
        assert!(inbounds.iter().any(|ib| ib["tag"] == "socks-in" && ib["listen_port"] == 5613));
        assert!(inbounds.iter().any(|ib| ib["tag"] == "socks-profile-0" && ib["listen_port"] == 5615));
        assert!(inbounds.iter().any(|ib| ib["tag"] == "socks-profile-1" && ib["listen_port"] == 5616));
    }

    #[test]
    fn extract_macos_app_bundle_handles_main_nested_bare_and_cli() {
        assert_eq!(
            extract_macos_app_bundle("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"),
            Some((
                "/Applications/Google Chrome.app".to_string(),
                "Google Chrome.app".to_string()
            ))
        );
        // Вложенный Helper.app сворачивается к родительскому Google Chrome.app
        assert_eq!(
            extract_macos_app_bundle(
                "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Versions/131.0/Helpers/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer)"
            ),
            Some((
                "/Applications/Google Chrome.app".to_string(),
                "Google Chrome.app".to_string()
            ))
        );
        assert_eq!(
            extract_macos_app_bundle("/Applications/Telegram.app"),
            Some((
                "/Applications/Telegram.app".to_string(),
                "Telegram.app".to_string()
            ))
        );
        assert_eq!(extract_macos_app_bundle("/usr/bin/curl"), None);
        assert_eq!(extract_macos_app_bundle("/Users/petr/my.apple/bin/tool"), None);
        assert_eq!(extract_macos_app_bundle("/Users/petr/.app"), None);
        assert_eq!(extract_macos_app_bundle("/Users/petr/.app/Contents/MacOS/x"), None);
    }

    #[test]
    fn group_macos_running_apps_collapses_app_bundles_and_sorts_them_first() {
        let raw = vec![
            RunningApp {
                pid: 10,
                name: "curl".into(),
                path: Some("/usr/bin/curl".into()),
                title: None,
                process_count: None,
                is_app_bundle: None,
            },
            RunningApp {
                pid: 11,
                name: "curl".into(),
                path: Some("/usr/bin/curl".into()),
                title: None,
                process_count: None,
                is_app_bundle: None,
            },
            RunningApp {
                pid: 100,
                name: "Google Chrome".into(),
                path: Some("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".into()),
                title: None,
                process_count: None,
                is_app_bundle: None,
            },
            RunningApp {
                pid: 101,
                name: "Google Chrome Helper (Renderer)".into(),
                path: Some(
                    "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Helpers/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer)".into(),
                ),
                title: None,
                process_count: None,
                is_app_bundle: None,
            },
            RunningApp {
                pid: 102,
                name: "Google Chrome Helper (GPU)".into(),
                path: Some(
                    "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Helpers/Google Chrome Helper (GPU).app/Contents/MacOS/Google Chrome Helper (GPU)".into(),
                ),
                title: None,
                process_count: None,
                is_app_bundle: None,
            },
            RunningApp {
                pid: 200,
                name: "Arc".into(),
                path: Some("/Applications/Arc.app/Contents/MacOS/Arc".into()),
                title: None,
                process_count: None,
                is_app_bundle: None,
            },
        ];

        let grouped = group_macos_running_apps(raw);
        assert_eq!(grouped.len(), 3);

        // .app-бандлы идут сверху в алфавитном порядке
        assert_eq!(grouped[0].name, "Arc.app");
        assert_eq!(grouped[0].path.as_deref(), Some("/Applications/Arc.app"));
        assert_eq!(grouped[0].process_count, Some(1));
        assert_eq!(grouped[0].is_app_bundle, Some(true));

        assert_eq!(grouped[1].name, "Google Chrome.app");
        assert_eq!(grouped[1].path.as_deref(), Some("/Applications/Google Chrome.app"));
        assert_eq!(grouped[1].process_count, Some(3));
        assert_eq!(grouped[1].is_app_bundle, Some(true));

        // Обычные процессы идут после .app-бандлов и тоже дедуплицируются
        assert_eq!(grouped[2].name, "curl");
        assert_eq!(grouped[2].path.as_deref(), Some("/usr/bin/curl"));
        assert_eq!(grouped[2].process_count, Some(2));
        assert_eq!(grouped[2].is_app_bundle, Some(false));
    }

    #[test]
    fn split_routing_uses_process_path_regex_for_macos_app_bundles() {
        let mut cfg = server_profile();
        let split = SplitRoutingSettings {
            enabled: true,
            proxy_apps: vec![
                "/Applications/Google Chrome.app".into(),
                "Telegram.app".into(),
                "/Applications/App (Beta)+1.app".into(),
                "/usr/bin/curl".into(),
                "ssh".into(),
            ],
            bypass_apps: vec!["/Applications/Slack.app".into()],
            ..Default::default()
        };

        apply_split_routing(&mut cfg, &split);

        assert_eq!(cfg["route"]["find_process"], json!(true));
        let r = rules(&cfg);

        // bypass_apps -> process_path_regex -> direct
        assert!(r.iter().any(|rule| {
            rule.get("outbound") == Some(&json!("direct"))
                && rule.get("process_path_regex") == Some(&json!(["^/Applications/Slack\\.app/"]))
        }), "{r:?}");

        // proxy_apps -> process_path_regex -> proxy (с экранированием спецсимволов)
        assert!(r.iter().any(|rule| {
            rule.get("outbound") == Some(&json!("proxy"))
                && rule.get("process_path_regex")
                    == Some(&json!([
                        "(^|/)Telegram\\.app/",
                        "^/Applications/App \\(Beta\\)\\+1\\.app/",
                        "^/Applications/Google Chrome\\.app/"
                    ]))
        }), "{r:?}");

        // Не-.app пути и имена остаются в process_path и process_name
        assert!(r.iter().any(|rule| {
            rule.get("outbound") == Some(&json!("proxy"))
                && rule.get("process_path") == Some(&json!(["/usr/bin/curl"]))
        }), "{r:?}");
        assert!(r.iter().any(|rule| {
            rule.get("outbound") == Some(&json!("proxy"))
                && rule.get("process_name") == Some(&json!(["ssh"]))
        }), "{r:?}");
    }
}
