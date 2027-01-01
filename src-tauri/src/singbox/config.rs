//! Сборка итогового конфига sing-box из профиля и настроек, платформенные патчи.

use std::collections::BTreeMap;
use std::fs;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use serde_json::Value;
use serde_json::json;
use tauri::AppHandle;
use tracing::error;
use tracing::info;
use tracing::warn;

use crate::api::ProxyConfig;
use crate::settings::LocalSettings;
#[cfg(target_os = "windows")]
use crate::settings::SplitRoutingSettings;
#[cfg(windows)]
use crate::singbox::CREATE_NO_WINDOW;
use crate::singbox::diagnostics::prepare_singbox_log_file;
use crate::singbox::dns::apply_dns_servers;
use crate::singbox::profile_check::strip_ansi_escape_codes;
use crate::singbox::routing::DEFAULT_SOCKS5_PORT;
use crate::singbox::routing::apply_direct_domains;
use crate::singbox::routing::apply_direct_private_ips;
use crate::singbox::routing::apply_direct_server_ips;
use crate::singbox::routing::apply_extra_profile_routes;
use crate::singbox::routing::apply_proxy_mode;
use crate::singbox::routing::apply_recovery_probe;
use crate::singbox::routing::build_extra_profile_routes;
use crate::singbox::routing::health_check_tags;
use crate::singbox::routing::{blocks_ipv6, preserve_ipv6_block};
use crate::singbox::routing::apply_socks5_inbound;
use crate::singbox::routing::apply_split_routing;
#[cfg(target_os = "macos")]
use crate::singbox::routing::patch_config_for_macos_process_rules;
use crate::singbox::singbox_exe_path;

pub(crate) fn normalize_primary_outbound_tag(cfg: &mut Value) {
    let root = match cfg.as_object_mut() {
        Some(v) => v,
        None => return,
    };

    // WireGuard/AmneziaWG profiles carry their real proxy as an "endpoints" entry already
    // tagged "proxy" (WireGuard stopped being an outbound in sing-box 1.11.0, removed in
    // 1.13.0); "outbounds" there holds only the boilerplate direct/block entries. Renaming
    // outbounds[0] to "proxy" here would duplicate that tag and sing-box refuses to start
    // the whole config ("duplicate outbound/endpoint tag: proxy").
    let has_endpoints = root
        .get("endpoints")
        .and_then(|v| v.as_array())
        .map(|a| !a.is_empty())
        .unwrap_or(false);
    if has_endpoints {
        return;
    }

    let outbounds = match root.get_mut("outbounds").and_then(|v| v.as_array_mut()) {
        Some(v) => v,
        None => return,
    };

    if outbounds.is_empty() {
        return;
    }

    let first = match outbounds.get_mut(0).and_then(|v| v.as_object_mut()) {
        Some(v) => v,
        None => return,
    };

    let current_tag = first.get("tag").and_then(|v| v.as_str()).unwrap_or("");

    if current_tag != "proxy" {
        info!("Основной outbound переименован: {:?} -> \"proxy\"", current_tag);
        first.insert("tag".to_string(), Value::String("proxy".to_string()));
    }

    let outbound_type = first.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if outbound_type == "wireguard" {
        if first.get("server_port").is_none() {
            info!("У wireguard outbound нет server_port, подставлен 51820");
            first.insert("server_port".to_string(), Value::Number(51820.into()));
        }
    }
}

pub(crate) fn ensure_clash_api(cfg: &mut Value) {
    let root = match cfg.as_object_mut() {
        Some(v) => v,
        None => return,
    };

    let experimental = root
        .entry("experimental".to_string())
        .or_insert_with(|| json!({}));

    let experimental_obj = match experimental.as_object_mut() {
        Some(v) => v,
        None => return,
    };

    let port = crate::singbox::pick_clash_api_port();
    experimental_obj.insert(
        "clash_api".to_string(),
        json!({
            "external_controller": format!("127.0.0.1:{port}"),
            "secret": crate::singbox::clash_api_secret()
        }),
    );
}

/// API отдаёт часть xhttp-серверов с `transport.type = "grpc"`, но с xhttp-полями (`path`, `mode`)
/// и без `service_name`. Ядро такой grpc не принимает (`unknown field "path"`/`"mode"`), а сервер
/// на деле xhttp. Такой транспорт переводим в `xhttp` (host берём из tls.server_name);
/// у остальных не-xhttp транспортов лишний `mode` просто убираем.
pub(crate) fn fix_transport_type_and_mode(cfg: &mut Value) {
    let Some(outbounds) = cfg.get_mut("outbounds").and_then(|v| v.as_array_mut()) else {
        return;
    };
    for outbound in outbounds {
        let tag = outbound
            .get("tag")
            .and_then(|v| v.as_str())
            .unwrap_or("?")
            .to_string();
        let sni = outbound
            .get("tls")
            .and_then(|t| t.get("server_name"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let Some(transport) = outbound.get_mut("transport").and_then(|v| v.as_object_mut()) else {
            continue;
        };
        let kind = transport.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if kind == "xhttp" {
            continue;
        }
        if kind == "grpc"
            && !transport.contains_key("service_name")
            && (transport.contains_key("path") || transport.contains_key("mode"))
        {
            transport.insert("type".to_string(), json!("xhttp"));
            if !transport.contains_key("host") {
                if let Some(sni) = sni {
                    transport.insert("host".to_string(), json!(sni));
                }
            }
            warn!("outbound {}: transport grpc с xhttp-полями приведён к xhttp", tag);
        } else if transport.remove("mode").is_some() {
            warn!("outbound {}: убрано неподдерживаемое поле transport.mode", tag);
        }
    }
}

/// Направляем вывод ядра в logs/sing-box.log. Без этого на macOS (ядро живёт под
/// привилегированным helper'ом) и Windows (runas) логи ядра нигде не видны,
/// и причину незапуска/падения узнать нельзя.
pub(crate) fn apply_singbox_logging(cfg: &mut Value, log_path: &Path) {
    let root = match cfg.as_object_mut() {
        Some(v) => v,
        None => return,
    };
    if !root.get("log").map(|v| v.is_object()).unwrap_or(false) {
        root.insert("log".to_string(), json!({}));
    }
    let log = root
        .get_mut("log")
        .and_then(|v| v.as_object_mut())
        .unwrap();
    log.insert("disabled".to_string(), Value::Bool(false));
    log.insert("level".to_string(), json!("info"));
    log.insert("timestamp".to_string(), Value::Bool(true));
    log.insert(
        "output".to_string(),
        Value::String(log_path.to_string_lossy().to_string()),
    );
}

/// Запускает `sing-box check` от имени пользователя до старта ядра. Ошибка конфига
/// (неизвестный тип outbound, неизвестное поле и т.п.) прерывает запуск сразу с текстом
/// самого ядра — иначе ядро под helper'ом падает молча, а приложение ещё 5 с ждёт Clash API.
/// Если саму проверку выполнить не удалось (нет бинарника, ошибка ввода-вывода), запуск
/// не блокируется: настоящий старт всё равно сообщит о сбое.
pub(crate) fn preflight_check_config(app: &AppHandle, cfg_path: &Path) -> Result<(), String> {
    let Some(bin) = singbox_exe_path(app) else {
        warn!("Проверка конфига пропущена: бинарник sing-box не найден");
        return Ok(());
    };

    // у копии убираем секцию log, чтобы check писал ошибки в stderr и не трогал sing-box.log
    let check_path = cfg_path.with_file_name("singbox-preflight.json");
    let prepared = fs::read_to_string(cfg_path)
        .map_err(|e| e.to_string())
        .and_then(|s| serde_json::from_str::<Value>(&s).map_err(|e| e.to_string()))
        .and_then(|mut v| {
            if let Some(o) = v.as_object_mut() {
                o.remove("log");
            }
            serde_json::to_string(&v).map_err(|e| e.to_string())
        })
        .and_then(|s| fs::write(&check_path, s).map_err(|e| e.to_string()));
    if let Err(e) = prepared {
        warn!("Проверка конфига пропущена: не удалось подготовить копию: {}", e);
        return Ok(());
    }

    let mut cmd = Command::new(&bin);
    cmd.arg("check").arg("-c").arg(&check_path);
    #[cfg(target_os = "linux")]
    if let Some(dir) = bin.parent() {
        let prev = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
        let ld = if prev.is_empty() {
            dir.display().to_string()
        } else {
            format!("{}:{prev}", dir.display())
        };
        cmd.env("LD_LIBRARY_PATH", ld);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let started = Instant::now();
    let result = match cmd.output() {
        Ok(out) if out.status.success() => {
            info!(
                "Проверка конфига (sing-box check) пройдена за {} мс",
                started.elapsed().as_millis()
            );
            Ok(())
        }
        Ok(out) => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            error!(
                "Конфиг не прошёл проверку sing-box check ({}): {}",
                out.status,
                text.trim()
            );
            Err(describe_check_failure(&text))
        }
        Err(e) => {
            warn!("Не удалось выполнить sing-box check ({}): {}", bin.display(), e);
            Ok(())
        }
    };
    let _ = fs::remove_file(&check_path);
    result
}

/// Сообщение для пользователя из вывода `sing-box check`: без ANSI-цветов, префикса
/// `FATAL[0000]` и пути к временному файлу, с подсказкой для неподдерживаемых протоколов.
pub(crate) fn describe_check_failure(output: &str) -> String {
    let clean = strip_ansi_escape_codes(output);
    let line = clean
        .lines()
        .map(str::trim)
        .find(|l| l.contains("FATAL") || l.contains("ERROR"))
        .or_else(|| clean.lines().map(str::trim).find(|l| !l.is_empty()))
        .unwrap_or("");
    // "FATAL[0000] decode config at /path/file.json: outbounds[0]: ..." -> "outbounds[0]: ..."
    let mut reason = line;
    if let Some(i) = reason.find(']') {
        if reason[..i].contains("FATAL") || reason[..i].contains("ERROR") {
            reason = reason[i + 1..].trim_start();
        }
    }
    if let Some(rest) = reason.strip_prefix("decode config at ") {
        if let Some(i) = rest.find(".json: ") {
            reason = &rest[i + ".json: ".len()..];
        }
    }
    let reason = if reason.is_empty() { "неизвестная ошибка" } else { reason };

    if reason.contains("naive outbound is not included in this build") {
        "В ядре sing-box нет поддержки Naive. Нужен бинарник с тегом with_naive_outbound".into()
    } else if reason.contains("unknown outbound type")
        || reason.contains("unknown endpoint type")
        || reason.contains("unknown field")
    {
        format!(
            "Профиль использует возможность, которой нет во встроенном ядре sing-box ({reason}). Обновите приложение"
        )
    } else {
        format!("Ядро sing-box отклонило настройки профиля: {reason}")
    }
}

/// Краткое описание конфига для лога. Намеренно без адресов, паролей и ключей —
/// только типы/теги inbound и outbound и параметры маршрутизации.
pub(crate) fn summarize_singbox_config(cfg: &Value) -> String {
    let list = |key: &str| -> String {
        cfg.get(key)
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|item| {
                        let ty = item.get("type").and_then(|v| v.as_str()).unwrap_or("?");
                        let tag = item.get("tag").and_then(|v| v.as_str()).unwrap_or("-");
                        format!("{ty}:{tag}")
                    })
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default()
    };
    let route = cfg.get("route");
    let final_outbound = route
        .and_then(|r| r.get("final"))
        .and_then(|v| v.as_str())
        .unwrap_or("-");
    let rules = route
        .and_then(|r| r.get("rules"))
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    format!(
        "inbounds=[{}] outbounds=[{}] route.final={} route.rules={}",
        list("inbounds"),
        list("outbounds"),
        final_outbound,
        rules
    )
}

pub(crate) fn write_singbox_config(
    app: &AppHandle,
    cfg: &Value,
    settings: &LocalSettings,
    all_configs: &[ProxyConfig],
    recovery_probe_port: Option<u16>,
    strict_probe: bool,
    path: &Path,
) -> Result<(BTreeMap<String, u16>, Option<u16>), String> {
    let mut v = cfg.clone();

    let proxy_mode = settings.is_proxy_mode();
    let proxy_port = settings.effective_proxy_port();

    normalize_primary_outbound_tag(&mut v);
    fix_transport_type_and_mode(&mut v);

    if !proxy_mode {
        #[cfg(target_os = "macos")]
        {
            patch_config_for_macos(&mut v);
            patch_config_for_macos_process_rules(&mut v, settings);
        }

        #[cfg(target_os = "windows")]
        {
            patch_config_for_windows(&mut v, &settings.split_routing);
        }

        ensure_auto_detect_interface(&mut v);
    }

    let socks5_active = settings.socks5_inbound && (!proxy_mode || proxy_port != DEFAULT_SOCKS5_PORT);
    let extra_routes = if settings.split_routing.enabled || settings.socks5_inbound {
        build_extra_profile_routes(
            settings,
            all_configs,
            settings.selected_config.as_deref(),
            settings.socks5_inbound,
        )
    } else {
        Vec::new()
    };

    apply_split_routing(&mut v, &settings.split_routing);
    apply_socks5_inbound(
        &mut v,
        socks5_active,
        &settings.split_routing.proxy_outbound,
    );
    apply_extra_profile_routes(
        &mut v,
        &extra_routes,
        settings.split_routing.enabled,
        &settings.split_routing.proxy_outbound,
    );

    let mut profile_socks_ports: BTreeMap<String, u16> = BTreeMap::new();
    if settings.socks5_inbound {
        if let Some(active) = settings.selected_config.as_ref() {
            let active_port = if proxy_mode && proxy_port == DEFAULT_SOCKS5_PORT {
                proxy_port
            } else {
                DEFAULT_SOCKS5_PORT
            };
            profile_socks_ports.insert(active.clone(), active_port);
        }
        for route in &extra_routes {
            if let Some(port) = route.socks_port {
                profile_socks_ports.insert(route.profile_name.clone(), port);
            }
        }
    }

    apply_dns_servers(&mut v, &settings.dns_servers);
    // последним: правило должно стоять выше пользовательских и серверных правил на proxy
    // панель и сервер обновлений — мимо VPN: работают, даже если сервер VPN недоступен
    let mut direct_hosts = vec![crate::api::API_HOST];
    direct_hosts.extend(crate::updater::UPDATE_HOST);
    apply_direct_domains(&mut v, &direct_hosts);
    info!("Домены {:?} направлены мимо VPN", direct_hosts);
    // защита от петли: трафик к самим прокси-серверам, попавший в TUN, идёт напрямую
    let (server_ips, server_domains) = apply_direct_server_ips(&mut v);
    info!(
        "IP прокси-серверов направлены мимо VPN: {} (доменных имён серверов пропущено: {})",
        server_ips, server_domains
    );
    if settings.bypass_lan {
        apply_direct_private_ips(&mut v);
        info!("Локальная сеть (частные диапазоны IP) направлена мимо VPN");
    }
    if blocks_ipv6(cfg) {
        preserve_ipv6_block(&mut v);
    }
    if proxy_mode {
        apply_proxy_mode(&mut v, proxy_port);
        info!("Режим прокси (без прав администратора): mixed inbound на 127.0.0.1:{}", proxy_port);
    }
    let (proxy_tag, direct_tag) = health_check_tags(&v);
    let mut active_tunnel_port = None;
    if let Some(port) = recovery_probe_port {
        if let Some(proxy) = proxy_tag.as_deref() {
            apply_recovery_probe(&mut v, port, proxy)?;
            active_tunnel_port = Some(port);
        } else if strict_probe {
            return Err("В профиле отсутствует прокси для проверки скорости".into());
        }
    }
    crate::vpn::set_health_tags(proxy_tag, direct_tag);
    ensure_clash_api(&mut v);
    if let Some(log_path) = prepare_singbox_log_file(app) {
        apply_singbox_logging(&mut v, &log_path);
    }

    info!(
        "Конфиг sing-box подготовлен: mode={}, proxy_port={}, split_routing={} (bypass_apps={}, proxy_apps={}, bypass_domains={}, proxy_domains={}, domain_profiles={}), extra_profiles={}, socks5_inbound={}, profile_socks_ports={:?}",
        if proxy_mode { "proxy" } else { "tun" },
        proxy_port,
        settings.split_routing.enabled,
        settings.split_routing.bypass_apps.len(),
        settings.split_routing.proxy_apps.len(),
        settings.split_routing.bypass_domains.len(),
        settings.split_routing.proxy_domains.len(),
        settings.split_routing.domain_profiles.len(),
        extra_routes.len(),
        settings.socks5_inbound,
        profile_socks_ports
    );
    info!("Итоговый конфиг: {}", summarize_singbox_config(&v));

    let json = serde_json::to_string_pretty(&v).map_err(|e| {
        error!("Не удалось сериализовать конфиг sing-box: {}", e);
        e.to_string()
    })?;
    #[cfg(target_os = "windows")]
    if let Ok(dir) = crate::paths::app_data_dir(app) {
        let sealed = crate::device_license::seal(json.as_bytes(), b"running-profile")?;
        fs::write(dir.join("singbox-state.bin"), sealed).map_err(|error| error.to_string())?;
    }
    fs::write(path, json).map_err(|e| {
        error!("Не удалось записать {}: {}", path.display(), e);
        e.to_string()
    })?;
    info!("Конфиг sing-box записан: {}", path.display());

    Ok((profile_socks_ports, active_tunnel_port))
}

/// Принудительно включает `route.auto_detect_interface = true` (перезаписывая даже
/// явное `false` из серверного шаблона). Без этого исходящие сокеты `direct` и прокси
/// не привязываются к физическому интерфейсу и зацикливаются обратно в TUN.
pub(crate) fn ensure_auto_detect_interface(cfg: &mut Value) {
    if let Some(root) = cfg.as_object_mut() {
        let route = root.entry("route").or_insert_with(|| json!({}));
        if let Some(route_obj) = route.as_object_mut() {
            route_obj.insert("auto_detect_interface".to_string(), Value::Bool(true));
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn patch_config_for_windows(cfg: &mut serde_json::Value, split: &SplitRoutingSettings) {
    /*    if !split.enabled {
        return;
    }*/

    // 1) Для корректного определения процесса на Windows нужен stack=system
    if let Some(inbounds) = cfg.get_mut("inbounds").and_then(|v| v.as_array_mut()) {
        for ib in inbounds.iter_mut() {
            if ib.get("type").and_then(|v| v.as_str()) == Some("tun") {
                if let Some(obj) = ib.as_object_mut() {
                    obj.insert(
                        "stack".to_string(),
                        serde_json::Value::String("system".to_string()),
                    );
                }
            }
        }
    }

    // 2) Избежать лупов (перезаписываем даже явное false из профиля)
    ensure_auto_detect_interface(cfg);

    if split.enabled {
        if let Some(root) = cfg.as_object_mut() {
            let route = root.entry("route").or_insert_with(|| serde_json::json!({}));
            if let Some(route_obj) = route.as_object_mut() {
                route_obj
                    .entry("find_process".to_string())
                    .or_insert(serde_json::Value::Bool(true));
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn patch_config_for_macos(cfg: &mut Value) {
    if let Some(inbounds) = cfg.get_mut("inbounds").and_then(|v| v.as_array_mut()) {
        for ib in inbounds.iter_mut() {
            if ib.get("type").and_then(|v| v.as_str()) == Some("tun") {
                if let Some(obj) = ib.as_object_mut() {
                    obj.remove("interface_name");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::describe_check_failure;

    #[test]
    fn check_failure_unknown_outbound_type() {
        let out = "\x1b[31mFATAL\x1b[0m[0000] decode config at /Users/x/singbox-preflight.json: outbounds[0]: unknown outbound type: masque\n";
        let msg = describe_check_failure(out);
        assert!(msg.contains("(outbounds[0]: unknown outbound type: masque)"), "{msg}");
        assert!(msg.contains("Обновите приложение"), "{msg}");
        assert!(!msg.contains("singbox-preflight"), "{msg}");
        assert!(!msg.contains('\x1b'), "{msg}");
    }

    #[test]
    fn check_failure_unknown_field() {
        let out = "FATAL[0000] decode config at C:\\Users\\x\\singbox-preflight.json: endpoints[0].content_padding_addition: json: unknown field \"content_padding_addition\"";
        let msg = describe_check_failure(out);
        assert!(msg.contains("встроенном ядре"), "{msg}");
        assert!(msg.starts_with("Профиль использует"), "{msg}");
        assert!(msg.contains("endpoints[0].content_padding_addition"), "{msg}");
    }

    #[test]
    fn check_failure_other_and_naive() {
        let msg = describe_check_failure("FATAL[0000] initialize outbound[0]: missing server address");
        assert_eq!(msg, "Ядро sing-box отклонило настройки профиля: initialize outbound[0]: missing server address");

        let msg = describe_check_failure("FATAL[0000] create outbound[0]: naive outbound is not included in this build, rebuild with -tags with_naive_outbound");
        assert!(msg.contains("with_naive_outbound") && msg.contains("Naive"), "{msg}");

        assert_eq!(describe_check_failure(""), "Ядро sing-box отклонило настройки профиля: неизвестная ошибка");
    }

    #[test]
    fn auto_detect_interface_overwrites_false() {
        let mut cfg = serde_json::json!({
            "route": { "auto_detect_interface": false, "final": "proxy" }
        });
        super::ensure_auto_detect_interface(&mut cfg);
        assert_eq!(cfg["route"]["auto_detect_interface"], serde_json::json!(true));
    }

    #[test]
    fn singbox_logging_overrides_debug_level() {
        let mut cfg = serde_json::json!({
            "log": { "level": "debug" }
        });
        super::apply_singbox_logging(&mut cfg, std::path::Path::new("/tmp/sing-box.log"));
        assert_eq!(cfg["log"]["level"], serde_json::json!("info"));
    }
}
