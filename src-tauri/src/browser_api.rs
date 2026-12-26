use crate::settings::SplitRoutingSettings;
use crate::singbox::routing::DEFAULT_SOCKS5_PORT;
use crate::state::APP_HANDLE;
use crate::state::AppState;
use axum::Json;
use axum::Router;
use axum::extract::Query;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::Method;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use tauri::Emitter;
use tower_http::cors::AllowOrigin;
use tower_http::cors::CorsLayer;
use tracing::error;
use tracing::info;
use tracing::warn;

const BROWSER_API_BIND: &str = "127.0.0.1:18491";
const BROWSER_API_TOKEN: &str = "ultunnel-local-secret";

#[derive(Clone)]
pub struct BrowserApiState {
    pub app_state: Arc<AppState>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ApiResponse<T: Serialize> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<T>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProfileProxyInfo {
    profile: String,
    port: u16,
    active: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BrowserStateResponse {
    running: bool,
    site_enabled: bool,
    tunnel_all: bool,
    domain: String,
    socks5_enabled: bool,
    selected_profile: Option<String>,
    site_profile: Option<String>,
    site_port: Option<u16>,
    default_socks_port: u16,
    profiles: Vec<String>,
    profile_proxies: Vec<ProfileProxyInfo>,
    domain_profiles: BTreeMap<String, String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BrowserProfilesResponse {
    selected_profile: Option<String>,
    default_socks_port: u16,
    profiles: Vec<String>,
    profile_proxies: Vec<ProfileProxyInfo>,
    domain_profiles: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct ToggleDomainRequest {
    pub domain: String,
    pub domains: Option<Vec<String>>,
    pub enabled: bool,
    /// Опциональное имя профиля (для обратной совместимости с `/domain/toggle`).
    #[serde(default)]
    pub profile: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SetDomainProfileRequest {
    pub domain: String,
    pub domains: Option<Vec<String>>,
    /// Если `false` — убирает домен(ы) из проксирования. По умолчанию `true`.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Имя профиля для сайта (`null` или `""` — использовать активный профиль VPN).
    #[serde(default)]
    pub profile: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub struct TunnelAllRequest {
    pub enabled: bool,
}

#[derive(Debug, Deserialize)]
pub struct StateQuery {
    pub domain: String,
}

fn ok<T: Serialize>(data: T) -> Response {
    (
        StatusCode::OK,
        Json(ApiResponse {
            ok: true,
            error: None::<String>,
            data: Some(data),
        }),
    )
        .into_response()
}

fn ok_empty() -> Response {
    (
        StatusCode::OK,
        Json(ApiResponse::<serde_json::Value> {
            ok: true,
            error: None,
            data: None,
        }),
    )
        .into_response()
}

fn err(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(ApiResponse::<serde_json::Value> {
            ok: false,
            error: Some(message.into()),
            data: None,
        }),
    )
        .into_response()
}

fn is_authorized(headers: &HeaderMap) -> bool {
    let Some(value) = headers.get("authorization") else {
        return false;
    };

    let Ok(value) = value.to_str() else {
        return false;
    };

    value == format!("Bearer {}", BROWSER_API_TOKEN)
}

fn normalize_domain(domain: &str) -> String {
    let d = domain.trim().trim_matches('.').to_ascii_lowercase();
    if let Some(stripped) = d.strip_prefix("www.") {
        stripped.to_string()
    } else {
        d
    }
}

fn normalize_domains(domains: &[String]) -> Vec<String> {
    let mut result: Vec<String> = domains
        .iter()
        .map(|d| normalize_domain(d))
        .filter(|d| !d.is_empty())
        .collect();

    result.sort();
    result.dedup();
    result
}

fn is_core_running(state: &AppState) -> bool {
    #[cfg(target_os = "windows")]
    {
        crate::singbox::process::is_singbox_running_windows()
    }
    #[cfg(not(target_os = "windows"))]
    {
        state.running.load(std::sync::atomic::Ordering::Relaxed)
    }
}

fn split_contains_domain(split: &SplitRoutingSettings, domain: &str) -> bool {
    let domain = normalize_domain(domain);
    if split.domain_profiles.keys().any(|k| normalize_domain(k) == domain) {
        return true;
    }
    split
        .proxy_domains
        .iter()
        .map(|d| normalize_domain(d))
        .any(|d| d == domain)
}

fn domain_assigned_profile(split: &SplitRoutingSettings, domain: &str) -> Option<String> {
    let target = normalize_domain(domain);
    split
        .domain_profiles
        .iter()
        .find(|(k, _)| normalize_domain(k) == target)
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn add_domains_to_proxy_list(split: &mut SplitRoutingSettings, domains: &[String]) {
    let domains = normalize_domains(domains);

    split.proxy_domains = split
        .proxy_domains
        .iter()
        .map(|d| normalize_domain(d))
        .filter(|d| !d.is_empty())
        .collect();

    split.bypass_domains = split
        .bypass_domains
        .iter()
        .map(|d| normalize_domain(d))
        .filter(|d| !d.is_empty() && !domains.iter().any(|x| x == d))
        .collect();

    for domain in domains {
        if !split.proxy_domains.iter().any(|d| d == &domain) {
            split.proxy_domains.push(domain);
        }
    }

    split.proxy_domains.sort();
    split.proxy_domains.dedup();
    split.bypass_domains.sort();
    split.bypass_domains.dedup();
}

fn remove_domains_from_proxy_list(split: &mut SplitRoutingSettings, domains: &[String]) {
    let domains = normalize_domains(domains);

    split.proxy_domains = split
        .proxy_domains
        .iter()
        .map(|d| normalize_domain(d))
        .filter(|d| !d.is_empty() && !domains.iter().any(|x| x == d))
        .collect();

    split
        .domain_profiles
        .retain(|k, _| !domains.iter().any(|x| x == &normalize_domain(k)));

    split.proxy_domains.sort();
    split.proxy_domains.dedup();
}

fn set_domains_profile_binding(
    split: &mut SplitRoutingSettings,
    domains: &[String],
    profile: Option<&str>,
) {
    let domains = normalize_domains(domains);
    let clean_profile = profile.map(str::trim).filter(|p| !p.is_empty());

    // Удаляем старые записи (в том числе в другом регистре/с www.)
    split
        .domain_profiles
        .retain(|k, _| !domains.iter().any(|x| x == &normalize_domain(k)));

    if let Some(p) = clean_profile {
        for d in domains {
            split.domain_profiles.insert(d, p.to_string());
        }
    }
}

fn build_profile_proxies(
    state: &AppState,
    selected_profile: Option<&str>,
) -> Vec<ProfileProxyInfo> {
    let ports = state.profile_socks_ports_snapshot();
    let mut list: Vec<ProfileProxyInfo> = ports
        .into_iter()
        .map(|(profile, port)| ProfileProxyInfo {
            active: selected_profile.is_some_and(|s| s == profile),
            profile,
            port,
        })
        .collect();
    // Активный профиль (порт 5613) всегда первым, затем остальные по порту.
    list.sort_by(|a, b| b.active.cmp(&a.active).then_with(|| a.port.cmp(&b.port)));
    list
}

fn available_profile_names(state: &AppState) -> Vec<String> {
    state
        .configs
        .lock()
        .unwrap()
        .iter()
        .map(|c| c.name.clone())
        .collect()
}

fn emit_split_routing_changed(split: &SplitRoutingSettings) {
    if let Some(app) = APP_HANDLE.get() {
        let _ = app.emit("split-routing-changed", split.clone());
    }
}

async fn get_state_handler(
    State(api): State<BrowserApiState>,
    headers: HeaderMap,
    Query(query): Query<StateQuery>,
) -> Response {
    if !is_authorized(&headers) {
        warn!("Browser API: /state — неавторизованный запрос");
        return err(StatusCode::UNAUTHORIZED, "unauthorized");
    }

    let domain = normalize_domain(&query.domain);
    if domain.is_empty() {
        return err(StatusCode::BAD_REQUEST, "domain is required");
    }

    let settings = api.app_state.settings.lock().unwrap().clone();
    let running = is_core_running(&api.app_state);
    let site_enabled = split_contains_domain(&settings.split_routing, &domain);
    let site_profile = domain_assigned_profile(&settings.split_routing, &domain);
    let profiles = available_profile_names(&api.app_state);
    let profile_proxies = build_profile_proxies(&api.app_state, settings.selected_config.as_deref());
    let site_port = if !site_enabled || !settings.socks5_inbound {
        None
    } else if let Some(ref prof) = site_profile {
        profile_proxies
            .iter()
            .find(|p| &p.profile == prof)
            .map(|p| p.port)
            .or(Some(DEFAULT_SOCKS5_PORT))
    } else {
        Some(DEFAULT_SOCKS5_PORT)
    };

    let resp = BrowserStateResponse {
        running,
        site_enabled,
        tunnel_all: !settings.split_routing.enabled,
        domain,
        socks5_enabled: settings.socks5_inbound,
        selected_profile: settings.selected_config,
        site_profile,
        site_port,
        default_socks_port: DEFAULT_SOCKS5_PORT,
        profiles,
        profile_proxies,
        domain_profiles: settings.split_routing.domain_profiles,
    };

    ok(resp)
}

async fn get_profiles_handler(
    State(api): State<BrowserApiState>,
    headers: HeaderMap,
) -> Response {
    if !is_authorized(&headers) {
        warn!("Browser API: /profiles — неавторизованный запрос");
        return err(StatusCode::UNAUTHORIZED, "unauthorized");
    }

    let settings = api.app_state.settings.lock().unwrap().clone();
    let profiles = available_profile_names(&api.app_state);
    let profile_proxies = build_profile_proxies(&api.app_state, settings.selected_config.as_deref());

    ok(BrowserProfilesResponse {
        selected_profile: settings.selected_config,
        default_socks_port: DEFAULT_SOCKS5_PORT,
        profiles,
        profile_proxies,
        domain_profiles: settings.split_routing.domain_profiles,
    })
}

async fn apply_domain_update(
    api: &BrowserApiState,
    raw_domain: &str,
    extra_domains: Option<Vec<String>>,
    enabled: bool,
    raw_profile: Option<String>,
) -> Response {
    let domain = normalize_domain(raw_domain);
    if domain.is_empty() {
        warn!("Browser API: пустой domain");
        return err(StatusCode::BAD_REQUEST, "domain is required");
    }

    let mut domains = extra_domains.unwrap_or_default();
    domains.push(domain.clone());
    let domains = normalize_domains(&domains);

    if domains.is_empty() {
        warn!("Browser API: список доменов пуст");
        return err(StatusCode::BAD_REQUEST, "domains are required");
    }

    let requested_profile = raw_profile
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if enabled {
        if let Some(ref prof) = requested_profile {
            let exists = api
                .app_state
                .configs
                .lock()
                .unwrap()
                .iter()
                .any(|c| &c.name == prof);
            if !exists {
                return err(
                    StatusCode::BAD_REQUEST,
                    format!("profile not found: {prof}"),
                );
            }
        }
    }

    let (needs_restart, effective_profile, updated_split) = {
        let mut settings = api.app_state.settings.lock().unwrap();
        let prev_socks5 = settings.socks5_inbound;
        let active_profile = settings.selected_config.clone();

        settings.socks5_inbound = true;
        settings.split_routing.enabled = true;

        let effective_profile = match (&requested_profile, &active_profile) {
            (Some(req), Some(active)) if req == active => None,
            (Some(req), _) => Some(req.clone()),
            (None, _) => None,
        };

        if enabled {
            add_domains_to_proxy_list(&mut settings.split_routing, &domains);
            set_domains_profile_binding(
                &mut settings.split_routing,
                &domains,
                effective_profile.as_deref(),
            );
        } else {
            remove_domains_from_proxy_list(&mut settings.split_routing, &domains);
        }

        if let Err(e) = settings.save(&api.app_state.settings_path) {
            error!("Ошибка сохранения config.json: {}", e);
            return err(StatusCode::INTERNAL_SERVER_ERROR, e);
        }

        let current_ports = api.app_state.profile_socks_ports_snapshot();
        let missing_port = if enabled {
            match &effective_profile {
                Some(prof) => !current_ports.contains_key(prof),
                None => !prev_socks5,
            }
        } else {
            false
        };

        (
            is_core_running(&api.app_state) && (!prev_socks5 || missing_port),
            effective_profile,
            settings.split_routing.clone(),
        )
    };

    emit_split_routing_changed(&updated_split);

    let mut restarted = false;
    if needs_restart {
        if let Some(app) = APP_HANDLE.get() {
            info!(
                "Browser API: перезапуск sing-box для активации SOCKS5-прокси профиля {:?}",
                effective_profile
            );
            if let Err(e) = crate::vpn::restart(app).await {
                error!("Browser API: не удалось перезапустить VPN: {}", e);
                return err(StatusCode::INTERNAL_SERVER_ERROR, e);
            }
            restarted = true;
        }
    }

    let selected_profile = api
        .app_state
        .settings
        .lock()
        .unwrap()
        .selected_config
        .clone();
    let profile_proxies = build_profile_proxies(&api.app_state, selected_profile.as_deref());
    let port = if !enabled {
        None
    } else if let Some(ref prof) = effective_profile {
        profile_proxies
            .iter()
            .find(|p| &p.profile == prof)
            .map(|p| p.port)
            .or(Some(DEFAULT_SOCKS5_PORT))
    } else {
        Some(DEFAULT_SOCKS5_PORT)
    };

    info!(
        "Browser API: домены {:?} -> enabled={}, profile={:?}, port={:?}, restarted={}",
        domains, enabled, effective_profile, port, restarted
    );

    ok(serde_json::json!({
        "domains": domains,
        "count": domains.len(),
        "enabled": enabled,
        "profile": effective_profile,
        "port": port,
        "restarted": restarted,
        "profileProxies": profile_proxies,
    }))
}

async fn toggle_domain_handler(
    State(api): State<BrowserApiState>,
    headers: HeaderMap,
    Json(body): Json<ToggleDomainRequest>,
) -> Response {
    if !is_authorized(&headers) {
        warn!("Browser API: /domain/toggle — неавторизованный запрос");
        return err(StatusCode::UNAUTHORIZED, "unauthorized");
    }

    apply_domain_update(&api, &body.domain, body.domains, body.enabled, body.profile).await
}

async fn set_domain_profile_handler(
    State(api): State<BrowserApiState>,
    headers: HeaderMap,
    Json(body): Json<SetDomainProfileRequest>,
) -> Response {
    if !is_authorized(&headers) {
        warn!("Browser API: /domain/profile — неавторизованный запрос");
        return err(StatusCode::UNAUTHORIZED, "unauthorized");
    }

    apply_domain_update(&api, &body.domain, body.domains, body.enabled, body.profile).await
}

async fn tunnel_all_handler(
    State(api): State<BrowserApiState>,
    headers: HeaderMap,
    Json(body): Json<TunnelAllRequest>,
) -> Response {
    if !is_authorized(&headers) {
        warn!("Browser API: /tunnel-all — неавторизованный запрос");
        return err(StatusCode::UNAUTHORIZED, "unauthorized");
    }

    info!("Browser API: туннелирование всего трафика = {}", body.enabled);
    {
        let mut settings = api.app_state.settings.lock().unwrap();

        settings.socks5_inbound = true;
        settings.split_routing.enabled = !body.enabled;

        if let Err(e) = settings.save(&api.app_state.settings_path) {
            error!("Ошибка сохранения config.json: {}", e);
            return err(StatusCode::INTERNAL_SERVER_ERROR, e);
        }
    }

    ok_empty()
}

async fn health_handler() -> Response {
    ok(serde_json::json!({ "status": "ok" }))
}

fn is_allowed_browser_origin(origin: &str) -> bool {
    let o = origin.trim().to_ascii_lowercase();
    o.starts_with("chrome-extension://")
        || o.starts_with("moz-extension://")
        || o.starts_with("safari-web-extension://")
        || o.starts_with("extension://")
        || o == "tauri://localhost"
        || o == "https://tauri.localhost"
        || o == "http://localhost"
        || o.starts_with("http://localhost:")
        || o == "http://127.0.0.1"
        || o.starts_with("http://127.0.0.1:")
}

pub fn spawn_browser_api(app_state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        let state = BrowserApiState { app_state };

        let cors = CorsLayer::new()
            .allow_origin(AllowOrigin::predicate(|origin, _| {
                origin
                    .to_str()
                    .map(is_allowed_browser_origin)
                    .unwrap_or(false)
            }))
            .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
            .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]);

        let app = Router::new()
            .route("/health", get(health_handler))
            .route("/state", get(get_state_handler))
            .route("/profiles", get(get_profiles_handler))
            .route("/domain/toggle", post(toggle_domain_handler))
            .route("/domain/profile", post(set_domain_profile_handler))
            .route("/tunnel-all", post(tunnel_all_handler))
            .layer(cors)
            .with_state(state);

        let addr: SocketAddr = match BROWSER_API_BIND.parse() {
            Ok(v) => v,
            Err(e) => {
                error!("Некорректный адрес Browser API: {}", e);
                return;
            }
        };

        let listener = match tokio::net::TcpListener::bind(addr).await {
            Ok(v) => v,
            Err(e) => {
                error!(
                    "Не удалось поднять Browser API на {}: {}",
                    BROWSER_API_BIND, e
                );
                return;
            }
        };

        info!("Browser API слушает http://{}", BROWSER_API_BIND);

        if let Err(e) = axum::serve(listener, app).await {
            error!("Browser API завершился с ошибкой: {}", e);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_api_cors_blocks_web_origins_and_allows_extensions() {
        assert!(is_allowed_browser_origin("chrome-extension://abcdefghijklmnop"));
        assert!(is_allowed_browser_origin("moz-extension://1234-5678"));
        assert!(is_allowed_browser_origin("safari-web-extension://uuid"));
        assert!(is_allowed_browser_origin("tauri://localhost"));
        assert!(is_allowed_browser_origin("http://127.0.0.1:1420"));

        assert!(!is_allowed_browser_origin("https://evil.example"));
        assert!(!is_allowed_browser_origin("http://evil.com"));
        assert!(!is_allowed_browser_origin("https://localhost.evil.com"));
        assert!(!is_allowed_browser_origin("null"));
    }

    #[test]
    fn domain_profile_binding_add_update_remove() {
        let mut split = SplitRoutingSettings::default();
        let domains = vec!["www.YouTube.com".to_string(), "ytimg.com".to_string()];

        add_domains_to_proxy_list(&mut split, &domains);
        set_domains_profile_binding(&mut split, &domains, Some("DE WireGuard"));

        assert!(split_contains_domain(&split, "youtube.com"));
        assert_eq!(
            domain_assigned_profile(&split, "www.youtube.com").as_deref(),
            Some("DE WireGuard")
        );
        assert_eq!(
            domain_assigned_profile(&split, "ytimg.com").as_deref(),
            Some("DE WireGuard")
        );

        // Сброс на активный профиль убирает запись из domain_profiles, оставляя домен в proxy_domains
        set_domains_profile_binding(&mut split, &domains, None);
        assert!(split_contains_domain(&split, "youtube.com"));
        assert_eq!(domain_assigned_profile(&split, "youtube.com"), None);

        // Удаление домена убирает и proxy_domains, и domain_profiles
        set_domains_profile_binding(&mut split, &domains, Some("NL VLESS"));
        remove_domains_from_proxy_list(&mut split, &domains);
        assert!(!split_contains_domain(&split, "youtube.com"));
        assert!(split.domain_profiles.is_empty());
    }
}
