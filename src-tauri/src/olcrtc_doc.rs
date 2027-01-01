//! Чтение актуальной ссылки на комнату olcRTC из публичного Яндекс.Документа
//! (.docx или обычный текст) и применение её исключительно к профилям olcRTC.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use flate2::read::DeflateDecoder;
use futures_util::future::join_all;
use serde_json::Value;
use tracing::{info, warn};

use crate::api::ProxyConfig;
use crate::configs::save_configs_to_file;
use crate::state::AppState;

const YANDEX_PUBLIC_DOWNLOAD_API: &str =
    "https://cloud-api.yandex.net/v1/disk/public/resources/download";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(6);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_DOC_BYTES: usize = 2 * 1024 * 1024;
const HYPERLINK_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";

/// Проверяет, что основной протокол sing-box конфига — именно `olcrtc`.
pub(crate) fn is_olcrtc_config(config: &Value) -> bool {
    let mut nodes: Vec<&Value> = Vec::new();
    if let Some(endpoints) = config.get("endpoints").and_then(Value::as_array) {
        nodes.extend(endpoints.iter());
    }
    if let Some(outbounds) = config.get("outbounds").and_then(Value::as_array) {
        nodes.extend(outbounds.iter());
    }
    let final_tag = config
        .get("route")
        .and_then(|r| r.get("final"))
        .and_then(Value::as_str);
    let is_boilerplate = |t: &str| matches!(t, "direct" | "block" | "dns");

    let primary = nodes
        .iter()
        .copied()
        .find(|n| n.get("tag").and_then(Value::as_str) == Some("proxy"))
        .or_else(|| {
            final_tag.and_then(|tag| {
                nodes
                    .iter()
                    .copied()
                    .find(|n| n.get("tag").and_then(Value::as_str) == Some(tag))
            })
        })
        .or_else(|| {
            nodes.iter().copied().find(|n| {
                n.get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|t| !is_boilerplate(t))
            })
        });

    primary
        .and_then(|n| n.get("type"))
        .and_then(Value::as_str)
        == Some("olcrtc")
}

/// Для провайдера `mtslink` автоматически добавляет `?ice=udp` (или `&ice=udp`),
/// если в ссылке комнаты ещё не указан параметр `ice=...`.
/// Для всех остальных провайдеров возвращает ссылку без изменений.
pub(crate) fn normalize_room_for_provider(room: &str, provider: Option<&str>) -> String {
    let trimmed = room.trim();
    let is_mtslink = provider
        .map(str::trim)
        .is_some_and(|p| p.eq_ignore_ascii_case("mtslink"));
    if trimmed.is_empty() || !is_mtslink {
        return trimmed.to_string();
    }
    let (base, fragment) = match trimmed.find('#') {
        Some(idx) => (&trimmed[..idx], &trimmed[idx..]),
        None => (trimmed, ""),
    };
    if let Some(q_idx) = base.find('?') {
        let query = &base[q_idx + 1..];
        let has_ice = query.split('&').any(|param| {
            param.len() >= 4 && param[..4].eq_ignore_ascii_case("ice=")
        });
        if has_ice {
            return trimmed.to_string();
        }
        let sep = if base.ends_with('?') || base.ends_with('&') {
            ""
        } else {
            "&"
        };
        return format!("{base}{sep}ice=udp{fragment}");
    }
    format!("{base}?ice=udp{fragment}")
}

/// Подставляет `room` только в outbound типа `olcrtc` и только если основной протокол профиля — `olcrtc`.
/// Для `mtslink` автоматически добавляет `?ice=udp`, если параметр `ice=` отсутствует.
/// Возвращает `Some(changed)` для `olcrtc` и `None` для всех остальных протоколов или невалидной комнаты.
pub(crate) fn apply_room_if_olcrtc(config: &mut Value, room: &str) -> Option<bool> {
    let room = room.trim();
    if room.is_empty() || room.chars().any(char::is_whitespace) {
        return None;
    }
    if !is_olcrtc_config(config) {
        return None;
    }
    let outbounds = config.get_mut("outbounds")?.as_array_mut()?;
    let mut matched = false;
    let mut changed = false;
    for outbound in outbounds.iter_mut() {
        let Some(obj) = outbound.as_object_mut() else {
            continue;
        };
        if obj.get("type").and_then(Value::as_str) == Some("olcrtc") {
            matched = true;
            let provider = obj.get("provider").and_then(Value::as_str);
            let normalized = normalize_room_for_provider(room, provider);
            if obj.get("room").and_then(Value::as_str) != Some(normalized.as_str()) {
                obj.insert("room".to_string(), Value::String(normalized));
                changed = true;
            }
        }
    }
    if matched {
        Some(changed)
    } else {
        None
    }
}

/// Применяет нормализацию `?ice=udp` к уже записанной комнате `olcrtc` (только для `mtslink`).
pub(crate) fn ensure_ice_hint_if_olcrtc(config: &mut Value) -> bool {
    if !is_olcrtc_config(config) {
        return false;
    }
    let Some(outbounds) = config.get_mut("outbounds").and_then(Value::as_array_mut) else {
        return false;
    };
    let mut changed = false;
    for outbound in outbounds.iter_mut() {
        let Some(obj) = outbound.as_object_mut() else {
            continue;
        };
        if obj.get("type").and_then(Value::as_str) == Some("olcrtc") {
            let current = obj
                .get("room")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.chars().any(char::is_whitespace))
                .map(str::to_string);
            if let Some(current_room) = current {
                let provider = obj.get("provider").and_then(Value::as_str);
                let normalized = normalize_room_for_provider(&current_room, provider);
                if obj.get("room").and_then(Value::as_str) != Some(normalized.as_str()) {
                    obj.insert("room".to_string(), Value::String(normalized));
                    changed = true;
                }
            }
        }
    }
    changed
}

pub(crate) fn extract_olcrtc_room(config: &Value) -> Option<String> {
    if !is_olcrtc_config(config) {
        return None;
    }
    let outbounds = config.get("outbounds")?.as_array()?;
    for outbound in outbounds {
        if outbound.get("type").and_then(Value::as_str) == Some("olcrtc") {
            if let Some(room) = outbound
                .get("room")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.chars().any(char::is_whitespace))
            {
                return Some(room.to_string());
            }
        }
    }
    None
}

/// Если сервер скрыл `room`, а Яндекс.Документ временно недоступен при обновлении профилей,
/// сохраняет ранее кэшированную комнату из локального профиля (с нормализацией `?ice=udp`).
pub(crate) fn preserve_rooms_if_missing(incoming: &mut [ProxyConfig], existing: &[ProxyConfig]) {
    let existing_rooms: HashMap<&str, String> = existing
        .iter()
        .filter_map(|cfg| extract_olcrtc_room(&cfg.config).map(|room| (cfg.name.as_str(), room)))
        .collect();
    for cfg in incoming.iter_mut() {
        ensure_ice_hint_if_olcrtc(&mut cfg.config);
        if !is_olcrtc_config(&cfg.config) || extract_olcrtc_room(&cfg.config).is_some() {
            continue;
        }
        if let Some(previous_room) = existing_rooms.get(cfg.name.as_str()) {
            apply_room_if_olcrtc(&mut cfg.config, previous_room);
        }
    }
}

/// Загружает комнату olcRTC из публичного документа Яндекс.Диска.
pub(crate) async fn fetch_room(doc_url: &str) -> Result<String, String> {
    let doc_url = doc_url.trim();
    if !doc_url.starts_with("https://") && !doc_url.starts_with("http://") {
        return Err("Invalid Yandex document URL".into());
    }
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .no_proxy()
        .user_agent("ultunnel-desktop")
        .build()
        .map_err(|e| e.to_string())?;

    let api_url = reqwest::Url::parse_with_params(
        YANDEX_PUBLIC_DOWNLOAD_API,
        &[("public_key", doc_url)],
    )
    .map_err(|e| e.to_string())?;

    let meta_resp = client
        .get(api_url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| e.without_url().to_string())?;
    if !meta_resp.status().is_success() {
        return Err(format!("Yandex Disk API HTTP {}", meta_resp.status().as_u16()));
    }
    let meta: Value = meta_resp
        .json()
        .await
        .map_err(|e| e.without_url().to_string())?;
    let href = meta
        .get("href")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if !href.starts_with("https://") && !href.starts_with("http://") {
        return Err("Yandex Disk API returned no download URL".into());
    }

    let file_resp = client
        .get(href)
        .send()
        .await
        .map_err(|e| e.without_url().to_string())?;
    if !file_resp.status().is_success() {
        return Err(format!("Yandex download HTTP {}", file_resp.status().as_u16()));
    }
    if let Some(len) = file_resp.content_length() {
        if len > MAX_DOC_BYTES as u64 {
            return Err("Yandex document exceeds size limit".into());
        }
    }
    let bytes = file_resp
        .bytes()
        .await
        .map_err(|e| e.without_url().to_string())?;
    if bytes.len() > MAX_DOC_BYTES {
        return Err("Yandex document exceeds size limit".into());
    }
    extract_room(&bytes).ok_or_else(|| "Yandex document contains no valid olcRTC room".into())
}

/// Параллельно загружает комнаты по уникальным ссылкам на документы; ошибки по отдельным ссылкам логируются.
pub(crate) async fn fetch_rooms_by_url(doc_urls: &[String]) -> HashMap<String, String> {
    let mut seen = HashSet::new();
    let unique: Vec<String> = doc_urls
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && seen.insert(s.clone()))
        .collect();
    if unique.is_empty() {
        return HashMap::new();
    }

    let tasks = unique.into_iter().map(|url| async move {
        match fetch_room(&url).await {
            Ok(room) => Some((url, room)),
            Err(err) => {
                warn!("Не удалось прочитать Яндекс.Документ для olcRTC ({url}): {err}");
                None
            }
        }
    });

    join_all(tasks).await.into_iter().flatten().collect()
}

/// Обогащает комнатой из Яндекс.Документа ТОЛЬКО `olcrtc`-профили в списке.
/// Остальные протоколы не затрагиваются. Возвращает (прочитанных документов, изменённых профилей).
pub(crate) async fn enrich_configs(configs: &mut [ProxyConfig]) -> (usize, usize) {
    let urls: Vec<String> = configs
        .iter()
        .filter(|c| is_olcrtc_config(&c.config))
        .filter_map(|c| c.olcrtc_doc_url.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if urls.is_empty() {
        return (0, 0);
    }

    let rooms_by_url = fetch_rooms_by_url(&urls).await;
    if rooms_by_url.is_empty() {
        return (0, 0);
    }

    let changed = apply_rooms_to_configs(configs, &rooms_by_url);
    (rooms_by_url.len(), changed)
}

pub(crate) fn apply_rooms_to_configs(
    configs: &mut [ProxyConfig],
    rooms_by_url: &HashMap<String, String>,
) -> usize {
    let mut changed = 0;
    for cfg in configs.iter_mut() {
        let Some(url) = cfg
            .olcrtc_doc_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(room) = rooms_by_url.get(url) else {
            continue;
        };
        if apply_room_if_olcrtc(&mut cfg.config, room) == Some(true) {
            changed += 1;
        }
    }
    changed
}

/// Обновляет из Яндекс.Документа только выбранные (или все) локальные `olcrtc`-профили в `AppState`
/// и при изменении сохраняет обновлённый `configs.json` на диск.
/// Также гарантирует `?ice=udp` для провайдера `mtslink`.
/// Работает независимо от обновления профилей с сервера.
pub(crate) async fn refresh_profiles_in_state(
    state: &Arc<AppState>,
    only_names: Option<&[String]>,
) -> (usize, usize) {
    let (has_olcrtc, urls): (bool, Vec<String>) = {
        let configs = state.configs.lock().unwrap();
        let mut has_olcrtc = false;
        let mut urls = Vec::new();
        for c in configs.iter() {
            if let Some(names) = only_names {
                if !names.iter().any(|n| n == &c.name) {
                    continue;
                }
            }
            if !is_olcrtc_config(&c.config) {
                continue;
            }
            has_olcrtc = true;
            if let Some(url) = c
                .olcrtc_doc_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                urls.push(url.to_string());
            }
        }
        (has_olcrtc, urls)
    };
    if !has_olcrtc {
        return (0, 0);
    }

    let rooms_by_url = if urls.is_empty() {
        HashMap::new()
    } else {
        fetch_rooms_by_url(&urls).await
    };

    let (changed, snapshot) = {
        let mut configs = state.configs.lock().unwrap();
        let mut changed = 0;
        for cfg in configs.iter_mut() {
            if let Some(names) = only_names {
                if !names.iter().any(|n| n == &cfg.name) {
                    continue;
                }
            }
            if !is_olcrtc_config(&cfg.config) {
                continue;
            }
            let room = cfg
                .olcrtc_doc_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|url| rooms_by_url.get(url));
            let updated = if let Some(room) = room {
                apply_room_if_olcrtc(&mut cfg.config, room) == Some(true)
            } else {
                ensure_ice_hint_if_olcrtc(&mut cfg.config)
            };
            if updated {
                changed += 1;
            }
        }
        (changed, if changed > 0 { Some(configs.clone()) } else { None })
    };

    if let Some(updated_configs) = snapshot {
        info!("Обновлена ссылка комнаты olcRTC из Яндекс.Документа (профилей={changed})");
        if let Err(err) = save_configs_to_file(&state.configs_path, &updated_configs) {
            warn!("Не удалось сохранить configs.json после обновления olcRTC из документа: {err}");
        }
    }

    (rooms_by_url.len(), changed)
}

/// Извлекает комнату из байтов `.docx` (ZIP) или обычного UTF-8 текста.
pub(crate) fn extract_room(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    let lines = if is_zip(bytes) {
        extract_lines_from_docx(bytes)
    } else {
        String::from_utf8_lossy(bytes)
            .lines()
            .map(str::to_string)
            .collect()
    };
    extract_room_from_lines(&lines)
}

fn is_zip(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[0] == 0x50 && bytes[1] == 0x4B && bytes[2] == 0x03 && bytes[3] == 0x04
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Option<usize> {
    let b = bytes.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([b[0], b[1]]) as usize)
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Option<usize> {
    let b = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
}

fn read_zip_entries(bytes: &[u8], wanted: &[&str]) -> HashMap<String, Vec<u8>> {
    let mut out = HashMap::new();
    if bytes.len() < 22 {
        return out;
    }
    let min_eocd = bytes.len().saturating_sub(65_557);
    let mut eocd = None;
    for i in (min_eocd..=bytes.len() - 22).rev() {
        if read_u32_le(bytes, i) == Some(0x0605_4b50) {
            eocd = Some(i);
            break;
        }
    }
    let Some(eocd) = eocd else { return out };
    let Some(cd_size) = read_u32_le(bytes, eocd + 12) else {
        return out;
    };
    let Some(cd_offset) = read_u32_le(bytes, eocd + 16) else {
        return out;
    };
    let cd_end = cd_offset.saturating_add(cd_size).min(bytes.len());
    let mut pos = cd_offset;
    while pos + 46 <= cd_end {
        if read_u32_le(bytes, pos) != Some(0x0201_4b50) {
            break;
        }
        let Some(method) = read_u16_le(bytes, pos + 10) else {
            break;
        };
        let Some(comp_size) = read_u32_le(bytes, pos + 20) else {
            break;
        };
        let Some(uncomp_size) = read_u32_le(bytes, pos + 24) else {
            break;
        };
        let Some(name_len) = read_u16_le(bytes, pos + 28) else {
            break;
        };
        let Some(extra_len) = read_u16_le(bytes, pos + 30) else {
            break;
        };
        let Some(comment_len) = read_u16_le(bytes, pos + 32) else {
            break;
        };
        let Some(local_offset) = read_u32_le(bytes, pos + 42) else {
            break;
        };
        let Some(name_bytes) = bytes.get(pos + 46..pos + 46 + name_len) else {
            break;
        };
        let name = String::from_utf8_lossy(name_bytes).into_owned();
        pos += 46 + name_len + extra_len + comment_len;

        if !wanted.iter().any(|w| *w == name) || uncomp_size > MAX_DOC_BYTES {
            continue;
        }
        if read_u32_le(bytes, local_offset) != Some(0x0403_4b50) {
            continue;
        }
        let Some(local_name_len) = read_u16_le(bytes, local_offset + 26) else {
            continue;
        };
        let Some(local_extra_len) = read_u16_le(bytes, local_offset + 28) else {
            continue;
        };
        let data_start = local_offset + 30 + local_name_len + local_extra_len;
        let Some(comp_slice) = bytes.get(data_start..data_start.saturating_add(comp_size)) else {
            continue;
        };
        let decoded = match method {
            0 => Some(comp_slice.to_vec()),
            8 => {
                let mut decoder = DeflateDecoder::new(comp_slice).take((MAX_DOC_BYTES + 1) as u64);
                let mut buf = Vec::with_capacity(uncomp_size.min(64 * 1024));
                match decoder.read_to_end(&mut buf) {
                    Ok(_) if buf.len() <= MAX_DOC_BYTES => Some(buf),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(content) = decoded {
            out.insert(name, content);
        }
    }
    out
}

fn extract_lines_from_docx(bytes: &[u8]) -> Vec<String> {
    let entries = read_zip_entries(
        bytes,
        &["word/document.xml", "word/_rels/document.xml.rels"],
    );
    let Some(doc_bytes) = entries.get("word/document.xml") else {
        return Vec::new();
    };
    let doc_xml = String::from_utf8_lossy(doc_bytes);
    let hyperlinks = entries
        .get("word/_rels/document.xml.rels")
        .map(|b| parse_hyperlink_targets(&String::from_utf8_lossy(b)))
        .unwrap_or_default();
    parse_document_paragraphs(&doc_xml, &hyperlinks)
}

fn xml_unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '&' {
            out.push(ch);
            continue;
        }
        let mut entity = String::new();
        let mut closed = false;
        while let Some(&next) = chars.peek() {
            chars.next();
            if next == ';' {
                closed = true;
                break;
            }
            entity.push(next);
            if entity.len() > 16 {
                break;
            }
        }
        if !closed {
            out.push('&');
            out.push_str(&entity);
            continue;
        }
        match entity.as_str() {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            s if s.starts_with("#x") || s.starts_with("#X") => {
                if let Some(c) = u32::from_str_radix(&s[2..], 16).ok().and_then(char::from_u32) {
                    out.push(c);
                }
            }
            s if s.starts_with('#') => {
                if let Some(c) = s[1..].parse::<u32>().ok().and_then(char::from_u32) {
                    out.push(c);
                }
            }
            _ => {
                out.push('&');
                out.push_str(&entity);
                out.push(';');
            }
        }
    }
    out
}

fn local_tag_name(raw_name: &str) -> &str {
    raw_name.rsplit(':').next().unwrap_or(raw_name)
}

fn extract_attr(attrs: &str, wanted_local: &str) -> Option<String> {
    let bytes = attrs.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' && bytes[i] != b'/' {
            i += 1;
        }
        let name = &attrs[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            i += 1;
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let quote = bytes[i];
        if quote != b'"' && quote != b'\'' {
            continue;
        }
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != quote {
            i += 1;
        }
        let val = &attrs[val_start..i];
        if i < bytes.len() {
            i += 1;
        }
        if local_tag_name(name) == wanted_local {
            return Some(xml_unescape(val));
        }
    }
    None
}

fn parse_hyperlink_targets(rels_xml: &str) -> HashMap<String, String> {
    let mut targets = HashMap::new();
    let mut rest = rels_xml;
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        let Some(end) = rest.find('>') else { break };
        let tag = rest[..end].trim();
        rest = &rest[end + 1..];
        if tag.starts_with('/') || tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        let mut parts = tag.splitn(2, char::is_whitespace);
        let raw_name = parts.next().unwrap_or("").trim_end_matches('/');
        if local_tag_name(raw_name) != "Relationship" {
            continue;
        }
        let attrs = parts.next().unwrap_or("");
        if extract_attr(attrs, "Type").as_deref() != Some(HYPERLINK_REL_TYPE) {
            continue;
        }
        if let (Some(id), Some(target)) = (extract_attr(attrs, "Id"), extract_attr(attrs, "Target")) {
            let id = id.trim().to_string();
            let target = target.trim().to_string();
            if !id.is_empty() && !target.is_empty() {
                targets.insert(id, target);
            }
        }
    }
    targets
}

fn parse_document_paragraphs(doc_xml: &str, hyperlinks: &HashMap<String, String>) -> Vec<String> {
    let mut paragraphs = Vec::new();
    let mut extra_targets = Vec::new();
    let mut current_p = String::new();
    let mut in_p = false;
    let mut in_t = false;

    let mut rest = doc_xml;
    while let Some(lt) = rest.find('<') {
        if in_p && in_t && lt > 0 {
            current_p.push_str(&xml_unescape(&rest[..lt]));
        }
        rest = &rest[lt + 1..];
        let Some(gt) = rest.find('>') else { break };
        let tag = rest[..gt].trim();
        rest = &rest[gt + 1..];

        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if let Some(closing) = tag.strip_prefix('/') {
            let name = local_tag_name(closing.trim());
            match name {
                "t" => in_t = false,
                "p" => {
                    let trimmed = current_p.trim();
                    if !trimmed.is_empty() {
                        paragraphs.push(trimmed.to_string());
                    }
                    current_p.clear();
                    in_p = false;
                    in_t = false;
                }
                _ => {}
            }
            continue;
        }

        let self_closing = tag.ends_with('/');
        let inner = tag.trim_end_matches('/').trim();
        let mut parts = inner.splitn(2, char::is_whitespace);
        let raw_name = parts.next().unwrap_or("");
        let attrs = parts.next().unwrap_or("");
        let name = local_tag_name(raw_name);

        match name {
            "p" => {
                if !self_closing {
                    current_p.clear();
                    in_p = true;
                }
            }
            "t" if in_p => {
                if !self_closing {
                    in_t = true;
                }
            }
            "br" if in_p => current_p.push('\n'),
            "tab" if in_p => current_p.push(' '),
            "hyperlink" if in_p => {
                if let Some(id) = extract_attr(attrs, "id") {
                    if let Some(target) = hyperlinks.get(id.trim()) {
                        extra_targets.push(target.clone());
                    }
                }
            }
            _ => {}
        }
    }

    for target in extra_targets {
        if !paragraphs.contains(&target) {
            paragraphs.push(target);
        }
    }
    paragraphs
}

pub(crate) fn extract_room_from_lines(lines: &[String]) -> Option<String> {
    let cleaned: Vec<String> = lines
        .iter()
        .flat_map(|line| line.split(['\r', '\n']))
        .map(|s| s.trim().trim_start_matches('\u{feff}').to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if cleaned.is_empty() {
        return None;
    }

    if let Some(url) = cleaned.iter().find(|s| {
        (s.starts_with("https://") || s.starts_with("http://"))
            && !s.chars().any(char::is_whitespace)
    }) {
        return Some(url.clone());
    }

    for line in &cleaned {
        for scheme in ["https://", "http://"] {
            if let Some(idx) = line.find(scheme) {
                let tail = &line[idx..];
                let end = tail
                    .find(char::is_whitespace)
                    .unwrap_or(tail.len());
                let candidate = &tail[..end];
                if candidate.len() > scheme.len() {
                    return Some(candidate.to_string());
                }
            }
        }
    }

    cleaned
        .into_iter()
        .find(|s| !s.chars().any(char::is_whitespace))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use serde_json::json;
    use std::io::Write;

    fn olcrtc_config_with_provider(room: Option<&str>, provider: &str) -> Value {
        let mut outbound = serde_json::Map::new();
        outbound.insert("type".into(), json!("olcrtc"));
        outbound.insert("tag".into(), json!("proxy"));
        if let Some(r) = room {
            outbound.insert("room".into(), json!(r));
        }
        outbound.insert("provider".into(), json!(provider));
        outbound.insert("transport".into(), json!("vp8channel"));
        outbound.insert("key".into(), json!("a1".repeat(32)));
        outbound.insert("udp".into(), json!(false));
        json!({
            "inbounds": [{ "type": "tun", "tag": "tun-in" }],
            "outbounds": [
                Value::Object(outbound),
                { "type": "direct", "tag": "direct" }
            ],
            "route": { "final": "proxy" }
        })
    }

    fn olcrtc_config(room: &str) -> Value {
        olcrtc_config_with_provider(Some(room), "mtslink")
    }

    fn vless_config() -> Value {
        json!({
            "inbounds": [{ "type": "tun", "tag": "tun-in" }],
            "outbounds": [
                {
                    "type": "vless",
                    "tag": "proxy",
                    "server": "vpn.example.com",
                    "server_port": 443,
                    "uuid": "11111111-1111-1111-1111-111111111111"
                },
                { "type": "direct", "tag": "direct" }
            ],
            "route": { "final": "proxy" }
        })
    }

    fn build_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, content) in files {
            let local_offset = out.len() as u32;
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(content).unwrap();
            let comp = enc.finish().unwrap();

            // Local file header
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&8u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            out.extend_from_slice(&(content.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&comp);

            // Central directory header
            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&8u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            central.extend_from_slice(&(content.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&local_offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);

        // End of central directory
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn extracts_room_from_docx_with_split_runs_and_xml_entities() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:r><w:t>Комната:</w:t></w:r></w:p>
    <w:p>
      <w:r><w:t>https://my.mts-link.ru/j/</w:t></w:r>
      <w:r><w:t>198196543/30776853270?ice=udp&amp;a=1</w:t></w:r>
    </w:p>
  </w:body>
</w:document>"#;
        let docx = build_zip(&[("word/document.xml", xml.as_bytes())]);
        assert_eq!(
            extract_room(&docx).as_deref(),
            Some("https://my.mts-link.ru/j/198196543/30776853270?ice=udp&a=1")
        );
    }

    #[test]
    fn extracts_room_from_docx_hyperlink_rel() {
        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>
    <w:p><w:hyperlink r:id="rId7"><w:r><w:t>Открыть комнату</w:t></w:r></w:hyperlink></w:p>
  </w:body>
</w:document>"#;
        let rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId7"
    Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink"
    Target="https://my.mts-link.ru/j/999/888?ice=udp"
    TargetMode="External"/>
</Relationships>"#;
        let docx = build_zip(&[
            ("word/document.xml", doc_xml.as_bytes()),
            ("word/_rels/document.xml.rels", rels_xml.as_bytes()),
        ]);
        assert_eq!(
            extract_room(&docx).as_deref(),
            Some("https://my.mts-link.ru/j/999/888?ice=udp")
        );
    }

    #[test]
    fn apply_room_updates_only_olcrtc_and_rejects_other_protocols() {
        let mut olcrtc = olcrtc_config("https://old.example.org/room");
        assert_eq!(
            apply_room_if_olcrtc(&mut olcrtc, "https://my.mts-link.ru/j/198196543/30776853270?ice=udp"),
            Some(true)
        );
        assert_eq!(
            olcrtc["outbounds"][0]["room"].as_str(),
            Some("https://my.mts-link.ru/j/198196543/30776853270?ice=udp")
        );

        let mut vless = vless_config();
        let before = vless.clone();
        assert_eq!(
            apply_room_if_olcrtc(&mut vless, "https://my.mts-link.ru/j/198196543/30776853270?ice=udp"),
            None
        );
        assert_eq!(vless, before);
    }

    #[test]
    fn normalize_and_apply_rooms_isolate_non_olcrtc_on_same_server() {
        let doc_url = "https://disk.yandex.ru/i/m9KmGs_wSuy5kQ";
        let payload = json!({
            "data": [{
                "server": "NL-1",
                "olcrtcDocUrl": doc_url,
                "configs": [
                    vless_config().to_string(),
                    olcrtc_config("https://server.example.org/old-room").to_string()
                ]
            }]
        });

        let mut parsed = crate::api::normalize_configs(payload).unwrap();
        assert_eq!(parsed.len(), 2);
        let vless = parsed.iter().find(|c| c.name == "NL-1-vless").unwrap();
        let olcrtc = parsed.iter().find(|c| c.name == "NL-1-olcrtc").unwrap();
        assert_eq!(vless.olcrtc_doc_url, None);
        assert_eq!(olcrtc.olcrtc_doc_url.as_deref(), Some(doc_url));

        let vless_before = vless.config.clone();
        let mut rooms = HashMap::new();
        rooms.insert(
            doc_url.to_string(),
            "https://my.mts-link.ru/j/198196543/30776853270?ice=udp".to_string(),
        );
        let changed = apply_rooms_to_configs(&mut parsed, &rooms);
        assert_eq!(changed, 1);

        let vless_after = parsed.iter().find(|c| c.name == "NL-1-vless").unwrap();
        let olcrtc_after = parsed.iter().find(|c| c.name == "NL-1-olcrtc").unwrap();
        assert_eq!(vless_after.config, vless_before);
        assert_eq!(
            olcrtc_after.config["outbounds"][0]["room"].as_str(),
            Some("https://my.mts-link.ru/j/198196543/30776853270?ice=udp")
        );
    }

    #[test]
    fn appends_ice_udp_automatically_only_for_mtslink_when_missing() {
        assert_eq!(
            normalize_room_for_provider("https://my.mts-link.ru/j/198196543/30776853270", Some("mtslink")),
            "https://my.mts-link.ru/j/198196543/30776853270?ice=udp"
        );
        assert_eq!(
            normalize_room_for_provider("https://my.mts-link.ru/j/198196543/30776853270?x=1", Some("MTSLINK")),
            "https://my.mts-link.ru/j/198196543/30776853270?x=1&ice=udp"
        );
        assert_eq!(
            normalize_room_for_provider("https://my.mts-link.ru/j/198196543/30776853270?ice=tcp", Some("mtslink")),
            "https://my.mts-link.ru/j/198196543/30776853270?ice=tcp"
        );
        assert_eq!(
            normalize_room_for_provider("https://my.mts-link.ru/j/198196543/30776853270?ice=both", Some("mtslink")),
            "https://my.mts-link.ru/j/198196543/30776853270?ice=both"
        );
        assert_eq!(
            normalize_room_for_provider("https://meet.example.org/room-42", Some("jitsi")),
            "https://meet.example.org/room-42"
        );

        let mut mts_without_room = olcrtc_config_with_provider(None, "mtslink");
        assert_eq!(
            apply_room_if_olcrtc(&mut mts_without_room, "https://my.mts-link.ru/j/198196543/30776853270"),
            Some(true)
        );
        assert_eq!(
            mts_without_room["outbounds"][0]["room"].as_str(),
            Some("https://my.mts-link.ru/j/198196543/30776853270?ice=udp")
        );

        let mut jitsi_without_room = olcrtc_config_with_provider(None, "jitsi");
        assert_eq!(
            apply_room_if_olcrtc(&mut jitsi_without_room, "https://meet.example.org/room-42"),
            Some(true)
        );
        assert_eq!(
            jitsi_without_room["outbounds"][0]["room"].as_str(),
            Some("https://meet.example.org/room-42")
        );
    }

    #[test]
    fn preserves_cached_room_when_server_hides_room_and_doc_fetch_fails() {
        let mut incoming = vec![ProxyConfig {
            name: "NL-1-olcrtc".into(),
            subscription_url: None,
            speedtest_base_url: None,
            olcrtc_doc_url: Some("https://disk.yandex.ru/i/m9KmGs_wSuy5kQ".into()),
            config: olcrtc_config_with_provider(None, "mtslink"),
        }];
        let existing = vec![ProxyConfig {
            name: "NL-1-olcrtc".into(),
            subscription_url: None,
            speedtest_base_url: None,
            olcrtc_doc_url: Some("https://disk.yandex.ru/i/m9KmGs_wSuy5kQ".into()),
            config: olcrtc_config_with_provider(Some("https://my.mts-link.ru/j/198196543/30776853270"), "mtslink"),
        }];

        preserve_rooms_if_missing(&mut incoming, &existing);
        assert_eq!(
            incoming[0].config["outbounds"][0]["room"].as_str(),
            Some("https://my.mts-link.ru/j/198196543/30776853270?ice=udp")
        );
    }
}
