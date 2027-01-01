use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ProxyConfig {
    pub name: String,
    #[serde(default, rename = "subscriptionUrl")]
    pub subscription_url: Option<String>,
    #[serde(default, rename = "speedtestBaseUrl")]
    pub speedtest_base_url: Option<String>,
    #[serde(default, rename = "olcrtcDocUrl")]
    pub olcrtc_doc_url: Option<String>,
    pub config: Value, // sing-box JSON
}

pub(crate) enum FetchConfigsError {
    License(String),
    Transport(String),
}

impl FetchConfigsError {
    pub(crate) fn into_message(self) -> String {
        match self {
            Self::License(msg) | Self::Transport(msg) => msg,
        }
    }
}

const LICENSE_API: &str = "https://admin.ultunnel.ru/api/v1/license";
pub(crate) const API_HOST: &str = "admin.ultunnel.ru";

pub(crate) async fn fetch_raw_configs(secret_key: &str) -> Result<Value, FetchConfigsError> {
    let platform = match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        _ => "linux",
    };
    license_request_typed(
        reqwest::Method::POST,
        &format!("profiles?platform={platform}&format=desktop"),
        secret_key,
    )
    .await
}

pub async fn license_status(secret_key: &str, revoke: Option<String>) -> Result<Value, String> {
    if let Some(id) = revoke {
        if id.len() != 36 || !id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') {
            return Err("Invalid activation ID".to_string());
        }
        license_request(reqwest::Method::DELETE, &format!("activations/{id}"), secret_key).await
    } else {
        license_request(reqwest::Method::GET, "status", secret_key).await
    }
}

async fn license_request(method: reqwest::Method, path: &str, secret_key: &str) -> Result<Value, String> {
    license_request_typed(method, path, secret_key)
        .await
        .map_err(FetchConfigsError::into_message)
}

async fn license_request_typed(
    method: reqwest::Method,
    path: &str,
    secret_key: &str,
) -> Result<Value, FetchConfigsError> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(90))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| FetchConfigsError::Transport(error.to_string()))?;
    let device_key = crate::device_license::credential().map_err(FetchConfigsError::Transport)?;
    let response = client
        .request(method, format!("{LICENSE_API}/{path}"))
        .header("X-Access-Key", secret_key.trim())
        .header("X-Device-Key", device_key)
        .send()
        .await
        .map_err(|error| FetchConfigsError::Transport(error.without_url().to_string()))?;
    match response.status().as_u16() {
        200 => response
            .json()
            .await
            .map_err(|error| FetchConfigsError::Transport(error.without_url().to_string())),
        401 => Err(FetchConfigsError::License("HTTP 401".into())),
        403 if path.starts_with("profiles?") => Err(FetchConfigsError::License(
            crate::i18n::tr("Подписка отключена.", "Subscription is disabled.").into(),
        )),
        403 => Err(FetchConfigsError::License("HTTP 403".into())),
        409 if path.starts_with("profiles?") => Err(FetchConfigsError::License(
            crate::i18n::tr("Все 5 активаций заняты.", "All 5 activation slots are in use.").into(),
        )),
        409 => Err(FetchConfigsError::License("HTTP 409".into())),
        410 if path.starts_with("profiles?") => Err(FetchConfigsError::License(
            crate::i18n::tr(
                "Доступ к VPN для этого устройства отозван.",
                "VPN access for this device has been revoked.",
            )
            .into(),
        )),
        410 => Err(FetchConfigsError::License("HTTP 410".into())),
        code => Err(FetchConfigsError::Transport(format!("HTTP {code}"))),
    }
}

fn parse_config_value(v: &Value) -> Option<Value> {
    match v {
        Value::String(s) => serde_json::from_str::<Value>(s).ok(),
        Value::Object(_) | Value::Array(_) => Some(v.clone()),
        _ => None,
    }
}

fn looks_like_singbox_config(v: &Value) -> bool {
    v.get("inbounds").is_some() && v.get("outbounds").is_some()
}

pub fn normalize_configs(raw: Value) -> Result<Vec<ProxyConfig>, String> {
    // ------ Определяем основной массив ------
    let base = if raw.is_array() {
        raw
    } else if let Some(data) = raw.get("data") {
        if data.is_array() {
            data.clone()
        } else {
            tracing::error!("Ответ API конфигов: поле data не является массивом");
            return Err("Поле data не является массивом".into());
        }
    } else if looks_like_singbox_config(&raw) {
        let mut raw = raw;
        let olcrtc_doc_url = if crate::olcrtc_doc::is_olcrtc_config(&raw) {
            crate::olcrtc_doc::ensure_ice_hint_if_olcrtc(&mut raw);
            raw.get("olcrtcDocUrl")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        } else {
            None
        };
        return Ok(vec![ProxyConfig {
            name: "Default".into(),
            subscription_url: raw.get("subscriptionUrl").and_then(Value::as_str).map(str::to_string),
            speedtest_base_url: raw.get("speedtestBaseUrl").and_then(Value::as_str).map(str::to_string),
            olcrtc_doc_url,
            config: raw,
        }]);
    } else {
        tracing::error!("Неожиданный формат ответа API конфигов (нет ни массива, ни data, ни sing-box конфига)");
        return Err("Неожиданный формат ответа API".into());
    };

    let arr = base.as_array().ok_or("API вернул не массив")?;

    let mut out = Vec::<ProxyConfig>::new();

    for (idx, item) in arr.iter().enumerate() {
        if let Some(configs) = item.get("configs").and_then(|x| x.as_array()) {
            let server = item
                .get("server")
                .and_then(|x| x.as_str())
                .unwrap_or("null");
            for (j, c) in configs.iter().enumerate() {
                let Some(cfg_v) = parse_config_value(c) else {
                    tracing::warn!(
                        "Конфиг пропущен: сервер {:?} (элемент {}), конфиг #{} не является корректным JSON",
                        server, idx, j
                    );
                    continue;
                };
                // Протокол берём из первого реального outbound/endpoint, а не buквально
                // из outbounds[0]: WireGuard/AmneziaWG — это endpoint (не outbound) начиная
                // с sing-box 1.11.0, и тогда outbounds содержит только "direct"/"block".
                let is_boilerplate_type = |t: &str| matches!(t, "direct" | "block" | "dns");
                let type_of = |v: &serde_json::Value| {
                    let protocol = v.get("type").and_then(|x| x.as_str())?;
                    let amnezia = protocol == "wireguard" && [
                        "jc", "jmin", "jmax", "s1", "s2", "s3", "s4",
                        "h1", "h2", "h3", "h4", "i1", "i2", "i3", "i4", "i5",
                        "header_protection_key", "content_padding_addition", "rekey_after_time",
                        "rekey_timeout", "reject_after_time", "keepalive_timeout",
                        "max_handshake_attempts", "random_trailers", "disable_cookies",
                    ].iter().any(|key| v.get(*key).is_some_and(|value| match value {
                        Value::Null => false,
                        Value::Bool(value) => *value,
                        Value::Number(value) => value.as_f64().is_some_and(|value| value != 0.0),
                        Value::String(value) => !value.is_empty(),
                        _ => false,
                    }));
                    Some(if amnezia { "amnezia_wg" } else { protocol }.to_string())
                };
                let protocol = cfg_v
                    .get("endpoints")
                    .and_then(|x| x.as_array())
                    .and_then(|arr| arr.iter().find_map(type_of))
                    .or_else(|| {
                        cfg_v
                            .get("outbounds")
                            .and_then(|x| x.as_array())
                            .and_then(|arr| {
                                arr.iter()
                                    .find_map(|o| type_of(o).filter(|t| !is_boilerplate_type(t)))
                            })
                    })
                    .unwrap_or_else(|| "unknown".to_string());
                let name = format!("{}-{}", server, protocol);
                let olcrtc_doc_url = if protocol == "olcrtc" {
                    item.get("olcrtcDocUrl")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                } else {
                    None
                };
                let mut cfg_out = cfg_v.clone();
                if protocol == "olcrtc" {
                    crate::olcrtc_doc::ensure_ice_hint_if_olcrtc(&mut cfg_out);
                }
                out.push(ProxyConfig {
                    name,
                    subscription_url: item.get("subscriptionUrl").and_then(Value::as_str).map(str::to_string),
                    speedtest_base_url: item.get("speedtestBaseUrl").and_then(Value::as_str).map(str::to_string),
                    olcrtc_doc_url,
                    config: cfg_out,
                });
            }
            continue;
        }
        tracing::warn!("Элемент ответа API #{} пропущен: нет поля configs", idx);
    }

    if out.is_empty() {
        tracing::error!("API вернул пустой список конфигов (элементов в ответе: {})", arr.len());
        return Err("Сервер вернул пустой список профилей".into());
    }

    tracing::info!(
        "Конфиги разобраны: профилей={} (элементов в ответе: {})",
        out.len(),
        arr.len()
    );
    Ok(out)
}
