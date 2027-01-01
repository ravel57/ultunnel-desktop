use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

/// Раздельная маршрутизация (split tunneling).
/// Важно: фактическая поддержка `process_name` зависит от платформы/ядра sing-box.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitRoutingSettings {
    #[serde(default)]
    pub enabled: bool,

    #[serde(default)]
    pub bypass_apps: Vec<String>,
    #[serde(default)]
    pub proxy_apps: Vec<String>,

    #[serde(default)]
    pub bypass_domains: Vec<String>,
    #[serde(default)]
    pub proxy_domains: Vec<String>,

    /// Привязка конкретного домена к имени профиля (например, `"youtube.com" -> "NL VLESS"`).
    /// Если домена нет в карте, используется активный профиль (`proxy_outbound`).
    #[serde(default)]
    pub domain_profiles: BTreeMap<String, String>,

    // теги outbound-ов в конфиге sing-box
    #[serde(default = "default_proxy_outbound")]
    pub proxy_outbound: String,
    #[serde(default = "default_direct_outbound")]
    pub direct_outbound: String,
}

fn default_dns_servers() -> Vec<String> { vec!["1.1.1.1".into()] }
fn default_proxy_outbound() -> String { "proxy".into() }
fn default_direct_outbound() -> String { "direct".into() }

impl Default for SplitRoutingSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            bypass_apps: vec![],
            proxy_apps: vec![],
            bypass_domains: vec![],
            proxy_domains: vec![],
            domain_profiles: BTreeMap::new(),
            proxy_outbound: default_proxy_outbound(),
            direct_outbound: default_direct_outbound(),
        }
    }
}

/// Локальные настройки приложения, хранящиеся в config.json внутри app_data_dir()
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalSettings {
    #[serde(default)]
    pub access_key: String,

    #[serde(default)]
    pub selected_config: Option<String>,

    // новые настройки (важно: default, чтобы старый config.json не ломался)
    #[serde(default)]
    pub split_routing: SplitRoutingSettings,

    #[serde(default)]
    pub socks5_inbound: bool,

    #[serde(default)]
    pub macos_process_tunnel_enabled: bool,

    #[serde(default)]
    pub macos_tunneled_processes: Vec<String>,

	#[serde(default)]
	pub autostart_enabled: bool,

	/// Пользовательские DNS-серверы; первый — основной. Пусто = DNS из профиля.
	/// По умолчанию (первый запуск / поля нет в config.json) — 1.1.1.1; явно
	/// очищенный пользователем список сохраняется как [] и остаётся пустым.
	#[serde(default = "default_dns_servers")]
	pub dns_servers: Vec<String>,

    /// Переподключаться автоматически, если ядро упало или сервер перестал отвечать.
    #[serde(default = "default_true")]
    pub auto_reconnect: bool,

    /// Подключаться к лучшему серверу по результатам последней проверки и
    /// переключаться на следующий, если текущий перестал работать.
    #[serde(default)]
    pub auto_best_server: bool,

    /// Подключаться к последнему серверу сразу после запуска приложения.
    #[serde(default)]
    pub connect_on_launch: bool,

    #[serde(default = "default_true")]
    pub notifications_enabled: bool,

    /// Фоновое обновление подписки (списка профилей).
    #[serde(default = "default_true")]
    pub subscription_auto_update: bool,

    #[serde(default = "default_subscription_update_hours")]
    pub subscription_update_hours: u32,

    /// Unix-время (с) последнего успешного обновления подписки.
    #[serde(default)]
    pub subscription_updated_at: u64,

    #[serde(default)]
    pub license_profiles_migrated: bool,

    /// Локальная сеть (192.168/16, 10/8, 172.16/12 и т.п.) всегда напрямую, мимо VPN.
    #[serde(default = "default_true")]
    pub bypass_lan: bool,

    /// Профили с результатом проверки, от лучшего к худшему (присылает UI).
    #[serde(default)]
    pub profile_ranking: Vec<String>,

    /// Скачивать и устанавливать обновления приложения без вопросов.
    #[serde(default = "default_true")]
    pub auto_update: bool,

    /// VPN был включён перед установкой обновления — подключиться после перезапуска.
    #[serde(default)]
    pub resume_vpn_after_update: bool,

    /// Версия, установку которой уже пробовали при запуске (защита от цикла
    /// «установка → перезапуск → установка», если обновление не встаёт).
    #[serde(default)]
    pub update_attempted_version: Option<String>,

    /// Версия приложения при прошлом запуске — чтобы сообщить об успешном обновлении.
    #[serde(default)]
    pub last_run_version: Option<String>,

    /// Язык интерфейса: "system" (автоопределение), "ru" или "en".
    #[serde(default = "default_language")]
    pub language: String,

    /// Режим подключения: "tun" (системный VPN, нужны права администратора)
    /// или "proxy" (локальный HTTP/SOCKS5-прокси без прав администратора).
    #[serde(default = "default_connection_mode")]
    pub connection_mode: String,

    /// Локальный порт HTTP/SOCKS5-прокси в режиме "proxy".
    #[serde(default = "default_proxy_port")]
    pub proxy_port: u16,

    /// В режиме "proxy" автоматически настраивать системный прокси текущего пользователя.
    #[serde(default = "default_system_proxy")]
    pub system_proxy: bool,
}

pub const DEFAULT_PROXY_PORT: u16 = 10808;

fn default_true() -> bool { true }
fn default_subscription_update_hours() -> u32 { 6 }
fn default_language() -> String { "system".to_string() }
fn default_connection_mode() -> String {
    // На Linux (в т.ч. AppImage) по умолчанию запускаемся в режиме прокси без sudo/root;
    // режим TUN доступен в настройках с одноразовой установкой ultunnel.service.
    if cfg!(target_os = "linux") {
        "proxy".to_string()
    } else {
        "tun".to_string()
    }
}
fn default_proxy_port() -> u16 { DEFAULT_PROXY_PORT }
fn default_system_proxy() -> bool {
    // На Windows (HKCU) и Linux (GNOME/KDE) системный прокси пользователя не требует прав администратора.
    // На macOS networksetup может запрашивать права администратора — оставляем opt-in.
    !cfg!(target_os = "macos")
}

pub fn normalize_connection_mode(mode: &str) -> String {
    if mode.trim().eq_ignore_ascii_case("proxy") {
        "proxy".to_string()
    } else {
        "tun".to_string()
    }
}

pub fn normalize_proxy_port(port: u16) -> u16 {
    if port < 1024 {
        DEFAULT_PROXY_PORT
    } else {
        port
    }
}

/// Настройки приложения, которые UI меняет одним объектом.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppOptions {
    pub auto_reconnect: bool,
    pub auto_best_server: bool,
    pub connect_on_launch: bool,
    pub notifications_enabled: bool,
    pub subscription_auto_update: bool,
    pub subscription_update_hours: u32,
    pub bypass_lan: bool,
    #[serde(default = "default_true")]
    pub auto_update: bool,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_connection_mode")]
    pub connection_mode: String,
    #[serde(default = "default_proxy_port")]
    pub proxy_port: u16,
    #[serde(default = "default_system_proxy")]
    pub system_proxy: bool,
}

impl LocalSettings {
    pub fn is_proxy_mode(&self) -> bool {
        normalize_connection_mode(&self.connection_mode) == "proxy"
    }

    pub fn effective_proxy_port(&self) -> u16 {
        normalize_proxy_port(self.proxy_port)
    }

    pub fn app_options(&self) -> AppOptions {
        AppOptions {
            auto_reconnect: self.auto_reconnect,
            auto_best_server: self.auto_best_server,
            connect_on_launch: self.connect_on_launch,
            notifications_enabled: self.notifications_enabled,
            subscription_auto_update: self.subscription_auto_update,
            subscription_update_hours: self.subscription_update_hours,
            bypass_lan: self.bypass_lan,
            auto_update: self.auto_update,
            language: crate::i18n::normalize_language_pref(&self.language),
            connection_mode: normalize_connection_mode(&self.connection_mode),
            proxy_port: self.effective_proxy_port(),
            system_proxy: self.system_proxy,
        }
    }

    pub fn apply_app_options(&mut self, o: &AppOptions) {
        self.auto_reconnect = o.auto_reconnect;
        self.auto_best_server = o.auto_best_server;
        self.connect_on_launch = o.connect_on_launch;
        self.notifications_enabled = o.notifications_enabled;
        self.subscription_auto_update = o.subscription_auto_update;
        self.subscription_update_hours = o.subscription_update_hours.clamp(1, 168);
        self.bypass_lan = o.bypass_lan;
        self.auto_update = o.auto_update;
        self.language = crate::i18n::normalize_language_pref(&o.language);
        self.connection_mode = normalize_connection_mode(&o.connection_mode);
        self.proxy_port = normalize_proxy_port(o.proxy_port);
        self.system_proxy = o.system_proxy;
    }
}

impl Default for LocalSettings {
    fn default() -> Self {
        Self {
            access_key: String::new(),
            selected_config: None,
            split_routing: SplitRoutingSettings::default(),
            socks5_inbound: false,
            macos_process_tunnel_enabled: false,
            macos_tunneled_processes: vec![],
			autostart_enabled: false,
			dns_servers: default_dns_servers(),
            auto_reconnect: true,
            auto_best_server: false,
            connect_on_launch: false,
            notifications_enabled: true,
            subscription_auto_update: true,
            subscription_update_hours: default_subscription_update_hours(),
            subscription_updated_at: 0,
            license_profiles_migrated: false,
            bypass_lan: true,
            profile_ranking: vec![],
            auto_update: true,
            resume_vpn_after_update: false,
            update_attempted_version: None,
            last_run_version: None,
            language: default_language(),
            connection_mode: default_connection_mode(),
            proxy_port: default_proxy_port(),
            system_proxy: default_system_proxy(),
        }
    }
}

const INSTALL_DEFAULTS_FILE: &str = "install-defaults.json";

/// Настройки по умолчанию, записанные Windows-установщиком рядом с исполняемым файлом
/// (`install-defaults.json`): `tun` для установки в Program Files с правами админа,
/// `proxy` для установки в AppData без прав админа.
#[derive(Debug, Clone, Default, Deserialize)]
struct InstallDefaults {
    #[serde(default)]
    connection_mode: Option<String>,
    #[serde(default)]
    system_proxy: Option<bool>,
}

fn install_defaults_path() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(|dir| dir.join(INSTALL_DEFAULTS_FILE))
}

fn load_install_defaults(path: Option<&Path>) -> Option<InstallDefaults> {
    let path = path?;
    let raw = fs::read_to_string(path).ok()?;
    let trimmed = raw.trim().trim_start_matches('\u{feff}');
    match serde_json::from_str::<InstallDefaults>(trimmed) {
        Ok(d) => Some(d),
        Err(e) => {
            tracing::warn!("Не удалось разобрать {}: {}", path.display(), e);
            None
        }
    }
}

impl LocalSettings {
    pub fn load(path: &Path) -> Self {
        Self::load_with_defaults(path, install_defaults_path().as_deref())
    }

    pub(crate) fn load_with_defaults(path: &Path, defaults_path: Option<&Path>) -> Self {
        let defaults = load_install_defaults(defaults_path);
        match fs::read_to_string(path) {
            Ok(s) => match serde_json::from_str::<serde_json::Value>(&s) {
                Ok(raw_val) => match serde_json::from_value::<Self>(raw_val.clone()) {
                    Ok(mut v) => {
                        if let Some(d) = defaults {
                            let obj = raw_val.as_object();
                            let has_mode = obj.is_some_and(|m| m.contains_key("connection_mode"));
                            let has_sys_proxy = obj.is_some_and(|m| m.contains_key("system_proxy"));
                            if !has_mode {
                                if let Some(mode) = d.connection_mode {
                                    v.connection_mode = normalize_connection_mode(&mode);
                                }
                            }
                            if !has_sys_proxy {
                                if let Some(sp) = d.system_proxy {
                                    v.system_proxy = sp;
                                }
                            }
                        }
                        if let Some(encoded) = raw_val.get("device_access_key").and_then(|v| v.as_array()) {
                            let sealed: Option<Vec<u8>> = encoded.iter()
                                .map(|n| n.as_u64().and_then(|n| u8::try_from(n).ok())).collect();
                            v.access_key = sealed.and_then(|data| crate::device_license::open(&data, b"access-key").ok())
                                .and_then(|data| String::from_utf8(data).ok()).unwrap_or_default();
                        } else if !v.access_key.is_empty() {
                            if let Err(error) = v.save(path) {
                                tracing::warn!("Could not migrate the local access key: {error}");
                            }
                        }
                        return v;
                    }
                    Err(e) => tracing::error!(
                        "Не удалось разобрать настройки {}: {} — используются настройки по умолчанию",
                        path.display(),
                        e
                    ),
                },
                Err(e) => tracing::error!(
                    "Не удалось разобрать настройки {}: {} — используются настройки по умолчанию",
                    path.display(),
                    e
                ),
            },
            Err(e) => tracing::info!(
                "Файл настроек {} не прочитан ({}), используются настройки по умолчанию",
                path.display(),
                e
            ),
        }

        let mut v = Self::default();
        if let Some(d) = defaults {
            if let Some(mode) = d.connection_mode {
                v.connection_mode = normalize_connection_mode(&mode);
            }
            if let Some(sp) = d.system_proxy {
                v.system_proxy = sp;
            }
        }
        v
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut settings = serde_json::to_value(self).map_err(|e| e.to_string())?;
        if let Some(object) = settings.as_object_mut() {
            object.remove("access_key");
            if !self.access_key.is_empty() {
                let sealed = crate::device_license::seal(self.access_key.as_bytes(), b"access-key")?;
                object.insert("device_access_key".into(), serde_json::json!(sealed));
            }
        }
        let json = serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?;
        crate::device_license::write_atomic(path, &json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dns_servers_roundtrip_through_config_json() {
        let path = std::env::temp_dir().join("ultunnel-settings-roundtrip.json");
        let mut s = LocalSettings::default();
        s.dns_servers = vec!["1.1.1.1".into(), "tls://dns.google".into()];
        s.save(&path).unwrap();

        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("\"dns_servers\""), "{raw}");
        assert_eq!(LocalSettings::load(&path).dns_servers, s.dns_servers);

        // первый запуск / старый config.json без поля: DNS по умолчанию 1.1.1.1
        fs::write(&path, r#"{"macos_process_tunnel_enabled":false,"macos_tunneled_processes":[]}"#).unwrap();
        assert_eq!(LocalSettings::load(&path).dns_servers, vec!["1.1.1.1".to_string()]);
        assert_eq!(LocalSettings::default().dns_servers, vec!["1.1.1.1".to_string()]);

        // пользователь удалил всё — пустой список сохраняется и не возвращается к умолчанию
        s.dns_servers = vec![];
        s.save(&path).unwrap();
        assert!(LocalSettings::load(&path).dns_servers.is_empty());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn proxy_mode_settings_normalize_and_default() {
        let mut s = LocalSettings::default();
        assert_eq!(s.is_proxy_mode(), cfg!(target_os = "linux"));
        assert_eq!(s.effective_proxy_port(), DEFAULT_PROXY_PORT);

        let mut opts = s.app_options();
        opts.connection_mode = "PROXY".into();
        opts.proxy_port = 80; // ниже 1024 -> дефолт
        opts.system_proxy = true;
        s.apply_app_options(&opts);
        assert!(s.is_proxy_mode());
        assert_eq!(s.connection_mode, "proxy");
        assert_eq!(s.effective_proxy_port(), DEFAULT_PROXY_PORT);
        assert!(s.system_proxy);

        opts.proxy_port = 10809;
        opts.connection_mode = "invalid".into();
        s.apply_app_options(&opts);
        assert!(!s.is_proxy_mode());
        assert_eq!(s.connection_mode, "tun");
        assert_eq!(s.effective_proxy_port(), 10809);
    }

    #[test]
    fn install_defaults_apply_on_first_run_and_legacy_config_only() {
        let dir = std::env::temp_dir().join("ultunnel-install-defaults-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let cfg_path = dir.join("config.json");
        let defaults_path = dir.join("install-defaults.json");

        // 1. Первая установка в AppData без прав админа -> proxy + system_proxy=true
        fs::write(&defaults_path, r#"{"connection_mode":"proxy","system_proxy":true}"#).unwrap();
        let fresh_proxy = LocalSettings::load_with_defaults(&cfg_path, Some(&defaults_path));
        assert!(fresh_proxy.is_proxy_mode());
        assert!(fresh_proxy.system_proxy);

        // 2. Первая установка в Program Files с правами админа -> tun
        fs::write(&defaults_path, r#"{"connection_mode":"tun"}"#).unwrap();
        let fresh_tun = LocalSettings::load_with_defaults(&cfg_path, Some(&defaults_path));
        assert!(!fresh_tun.is_proxy_mode());

        // 3. Обновление со старого config.json без connection_mode -> берёт режим из установщика,
        // сохраняя остальные пользовательские настройки (access_key и т.д.)
        fs::write(&defaults_path, r#"{"connection_mode":"proxy","system_proxy":true}"#).unwrap();
        fs::write(&cfg_path, r#"{"access_key":"secret-123"}"#).unwrap();
        let migrated = LocalSettings::load_with_defaults(&cfg_path, Some(&defaults_path));
        assert_eq!(migrated.access_key, "secret-123");
        assert!(migrated.is_proxy_mode());
        assert!(migrated.system_proxy);

        // 4. Явный выбор пользователя в config.json имеет приоритет над install-defaults.json
        fs::write(&cfg_path, r#"{"access_key":"secret-123","connection_mode":"tun","system_proxy":false}"#).unwrap();
        let explicit = LocalSettings::load_with_defaults(&cfg_path, Some(&defaults_path));
        assert!(!explicit.is_proxy_mode());
        assert!(!explicit.system_proxy);

        let _ = fs::remove_dir_all(&dir);
    }
}
