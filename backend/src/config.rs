//! Configuration chargée depuis les variables d'environnement.
//!
//! Les secrets (mot de passe MQTT, clé de chiffrement, URL de base de données)
//! sont encapsulés dans [`Secret`] dont l'implémentation `Debug` masque la
//! valeur : ils ne peuvent donc pas fuiter dans les logs par inadvertance.

use std::{fmt, net::SocketAddr, path::PathBuf, time::Duration};

use ipnet::IpNet;

/// Chaîne sensible : jamais affichée par `Debug` ou `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFormat {
    Pretty,
    Json,
}

#[derive(Debug, Clone)]
pub struct MqttEnvConfig {
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<Secret>,
    pub client_id: String,
    /// Broker intégré : nom du service sur le réseau Docker (port 1883).
    pub broker_host: String,
    /// Broker intégré : port publié aux modules du réseau local (affichage).
    pub broker_public_port: u16,
    /// Broker intégré : adresse de la machine Docker sur le réseau local, à
    /// saisir dans les modules (affichage). `None` : l'interface se rabat sur
    /// l'adresse ouverte dans le navigateur, sauf si c'est la boucle locale.
    pub broker_public_host: Option<String>,
    /// Broker intégré : volume partagé avec le conteneur Mosquitto, où sont
    /// écrits les comptes et le pont. `None` hors Docker : broker indisponible.
    pub broker_config_dir: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct MediaMtxConfig {
    pub enabled: bool,
    pub api_url: String,
    /// Serveur de relecture des enregistrements (réseau Docker interne).
    pub playback_url: String,
    /// Serveur RTSP interne : lecture des flux pour la détection de mouvement.
    pub rtsp_url: String,
    pub api_user: Option<String>,
    pub api_password: Option<Secret>,
    /// Adresse du backend vue depuis MediaMTX (crochet du pré-enregistrement).
    pub callback_url: String,
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub bind_addr: SocketAddr,
    pub database_url: Secret,
    pub db_max_connections: u32,
    pub secret_key: Secret,
    pub mqtt: MqttEnvConfig,
    pub mediamtx: MediaMtxConfig,
    pub allowed_networks: Vec<IpNet>,
    pub cookie_secure: bool,
    pub session_ttl: Duration,
    pub admin_username: String,
    pub admin_initial_password: Option<Secret>,
    pub cors_allowed_origins: Vec<String>,
    pub seed_file: Option<PathBuf>,
    pub trust_proxy_headers: bool,
    pub log_format: LogFormat,
    pub weather_api_base: String,
    pub air_quality_api_base: String,
    pub geocoding_api_base: String,
    /// Jeton partagé avec le pont Matter (routes `/api/bridge/*`).
    pub matter_bridge_token: Option<Secret>,
    /// Exécutable FFmpeg (détection de mouvement par analyse de l'image).
    pub ffmpeg_path: String,
    /// Copies des vidéos des favoris (volume persistant en production).
    pub saved_videos_dir: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("variable obligatoire manquante : {0}")]
    Missing(&'static str),
    #[error("valeur invalide pour {name} : {reason}")]
    Invalid { name: &'static str, reason: String },
}

/// Réseaux autorisés par défaut pour les destinations configurables
/// (caméras, broker MQTT) : réseaux privés domestiques classiques.
pub const DEFAULT_ALLOWED_NETWORKS: &str = "192.168.0.0/16,10.0.0.0/8";

impl AppConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Construit la configuration à partir d'une fonction de lecture,
    /// ce qui permet de la tester sans modifier l'environnement du processus.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let get = |key: &str| get(key).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());

        let bind_addr = parse_or(&get, "BIND_ADDR", "0.0.0.0:8080")?;
        let database_url = Secret::new(get("DATABASE_URL").ok_or(ConfigError::Missing("DATABASE_URL"))?);
        let secret_key = get("APP_SECRET_KEY").ok_or(ConfigError::Missing("APP_SECRET_KEY"))?;
        if secret_key.chars().count() < 32 {
            return Err(ConfigError::Invalid {
                name: "APP_SECRET_KEY",
                reason: "au moins 32 caractères sont requis (ex. : openssl rand -hex 32)".into(),
            });
        }

        let allowed_networks = get("ALLOWED_NETWORKS")
            .unwrap_or_else(|| DEFAULT_ALLOWED_NETWORKS.to_string())
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                s.parse::<IpNet>().map_err(|e| ConfigError::Invalid {
                    name: "ALLOWED_NETWORKS",
                    reason: format!("« {s} » : {e}"),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;

        let session_hours: u64 = parse_or(&get, "SESSION_TTL_HOURS", "720")?;
        if session_hours == 0 || session_hours > 24 * 365 {
            return Err(ConfigError::Invalid {
                name: "SESSION_TTL_HOURS",
                reason: "doit être compris entre 1 et 8760".into(),
            });
        }

        let admin_initial_password = get("ADMIN_INITIAL_PASSWORD").map(Secret::new);
        if let Some(pwd) = &admin_initial_password {
            if pwd.expose().chars().count() < 12 {
                return Err(ConfigError::Invalid {
                    name: "ADMIN_INITIAL_PASSWORD",
                    reason: "au moins 12 caractères sont requis".into(),
                });
            }
        }

        let matter_bridge_token = get("MATTER_BRIDGE_TOKEN").map(Secret::new);
        if matter_bridge_token
            .as_ref()
            .is_some_and(|t| t.expose().chars().count() < 32)
        {
            return Err(ConfigError::Invalid {
                name: "MATTER_BRIDGE_TOKEN",
                reason: "au moins 32 caractères sont requis (ex. : openssl rand -hex 32)".into(),
            });
        }

        let callback_url = get("MEDIAMTX_CALLBACK_URL").unwrap_or_else(|| "http://backend:8080".into());
        let callback_url = callback_url.trim_end_matches('/').to_string();
        // Insérée dans une commande shell exécutée par MediaMTX : caractères sûrs seulement.
        if !(callback_url.starts_with("http://") || callback_url.starts_with("https://"))
            || !callback_url
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ":/._-".contains(c))
        {
            return Err(ConfigError::Invalid {
                name: "MEDIAMTX_CALLBACK_URL",
                reason: "adresse http(s) sans espace ni caractère spécial attendue (ex. : http://backend:8080)".into(),
            });
        }

        let log_format = match get("LOG_FORMAT").as_deref() {
            None | Some("pretty") | Some("text") => LogFormat::Pretty,
            Some("json") => LogFormat::Json,
            Some(other) => {
                return Err(ConfigError::Invalid {
                    name: "LOG_FORMAT",
                    reason: format!("« {other} » (valeurs : pretty, json)"),
                });
            }
        };

        Ok(Self {
            bind_addr,
            database_url,
            db_max_connections: parse_or(&get, "DB_MAX_CONNECTIONS", "10")?,
            secret_key: Secret::new(secret_key),
            mqtt: MqttEnvConfig {
                host: get("MQTT_HOST").unwrap_or_default(),
                port: parse_or(&get, "MQTT_PORT", "1883")?,
                username: get("MQTT_USERNAME"),
                password: get("MQTT_PASSWORD").map(Secret::new),
                client_id: get("MQTT_CLIENT_ID").unwrap_or_else(|| "smart-home-dashboard".into()),
                broker_host: get("MQTT_BROKER_HOST").unwrap_or_else(|| "mosquitto".into()),
                broker_public_port: parse_or(&get, "MQTT_BROKER_PORT", "1883")?,
                broker_public_host: get("MQTT_BROKER_PUBLIC_HOST"),
                broker_config_dir: get("MQTT_BROKER_CONFIG_DIR").map(PathBuf::from),
            },
            mediamtx: MediaMtxConfig {
                enabled: parse_bool(&get, "MEDIAMTX_ENABLED", true)?,
                api_url: get("MEDIAMTX_API_URL").unwrap_or_else(|| "http://mediamtx:9997".into()),
                playback_url: get("MEDIAMTX_PLAYBACK_URL").unwrap_or_else(|| "http://mediamtx:9996".into()),
                rtsp_url: get("MEDIAMTX_RTSP_URL").unwrap_or_else(|| "rtsp://mediamtx:8554".into()),
                api_user: get("MEDIAMTX_API_USER"),
                api_password: get("MEDIAMTX_API_PASSWORD").map(Secret::new),
                callback_url,
            },
            allowed_networks,
            cookie_secure: parse_bool(&get, "COOKIE_SECURE", false)?,
            session_ttl: Duration::from_secs(session_hours * 3600),
            admin_username: get("ADMIN_USERNAME").unwrap_or_else(|| "admin".into()),
            admin_initial_password,
            cors_allowed_origins: get("CORS_ALLOWED_ORIGINS")
                .map(|v| {
                    v.split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
            seed_file: get("SEED_FILE").map(PathBuf::from),
            trust_proxy_headers: parse_bool(&get, "TRUST_PROXY_HEADERS", true)?,
            log_format,
            weather_api_base: get("WEATHER_API_BASE").unwrap_or_else(|| "https://api.open-meteo.com".into()),
            air_quality_api_base: get("AIR_QUALITY_API_BASE")
                .unwrap_or_else(|| "https://air-quality-api.open-meteo.com".into()),
            geocoding_api_base: get("GEOCODING_API_BASE")
                .unwrap_or_else(|| "https://geocoding-api.open-meteo.com".into()),
            matter_bridge_token,
            ffmpeg_path: get("FFMPEG_PATH").unwrap_or_else(|| "ffmpeg".into()),
            saved_videos_dir: get("SAVED_VIDEOS_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| std::env::temp_dir().join("smart-home-saved-videos")),
        })
    }
}

fn parse_or<T>(get: &impl Fn(&str) -> Option<String>, name: &'static str, default: &str) -> Result<T, ConfigError>
where
    T: std::str::FromStr,
    T::Err: fmt::Display,
{
    let raw = get(name).unwrap_or_else(|| default.to_string());
    raw.parse::<T>().map_err(|e| ConfigError::Invalid {
        name,
        reason: e.to_string(),
    })
}

fn parse_bool(get: &impl Fn(&str) -> Option<String>, name: &'static str, default: bool) -> Result<bool, ConfigError> {
    match get(name).map(|v| v.to_ascii_lowercase()).as_deref() {
        None => Ok(default),
        Some("1" | "true" | "yes" | "on") => Ok(true),
        Some("0" | "false" | "no" | "off") => Ok(false),
        Some(other) => Err(ConfigError::Invalid {
            name,
            reason: format!("booléen attendu, reçu « {other} »"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn config_from(pairs: &[(&str, &str)]) -> Result<AppConfig, ConfigError> {
        let map: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        AppConfig::from_lookup(|k| map.get(k).cloned())
    }

    const KEY: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn minimal_configuration_uses_defaults() {
        let cfg = config_from(&[("DATABASE_URL", "postgres://x"), ("APP_SECRET_KEY", KEY)]).unwrap();
        assert_eq!(cfg.bind_addr.port(), 8080);
        assert_eq!(cfg.mqtt.port, 1883);
        assert!(cfg.mqtt.password.is_none());
        assert_eq!(cfg.allowed_networks.len(), 2);
        assert!(!cfg.cookie_secure);
    }

    #[test]
    fn callback_url_must_be_shell_safe() {
        let base = [("DATABASE_URL", "postgres://x"), ("APP_SECRET_KEY", KEY)];
        assert_eq!(config_from(&base).unwrap().mediamtx.callback_url, "http://backend:8080");
        let custom = config_from(&[base[0], base[1], ("MEDIAMTX_CALLBACK_URL", "http://10.0.0.2:8080/")]).unwrap();
        assert_eq!(custom.mediamtx.callback_url, "http://10.0.0.2:8080");
        for bad in ["backend:8080", "http://backend:8080'; rm -rf /", "http://a b"] {
            assert!(
                config_from(&[base[0], base[1], ("MEDIAMTX_CALLBACK_URL", bad)]).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn missing_secret_key_is_rejected() {
        let err = config_from(&[("DATABASE_URL", "postgres://x")]).unwrap_err();
        assert!(matches!(err, ConfigError::Missing("APP_SECRET_KEY")));
    }

    #[test]
    fn short_secret_key_is_rejected() {
        let err = config_from(&[("DATABASE_URL", "postgres://x"), ("APP_SECRET_KEY", "court")]).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Invalid {
                name: "APP_SECRET_KEY",
                ..
            }
        ));
    }

    #[test]
    fn empty_password_is_treated_as_absent() {
        let cfg = config_from(&[
            ("DATABASE_URL", "postgres://x"),
            ("APP_SECRET_KEY", KEY),
            ("MQTT_PASSWORD", "  "),
        ])
        .unwrap();
        assert!(cfg.mqtt.password.is_none());
    }

    #[test]
    fn broker_public_host_is_optional() {
        let base = [("DATABASE_URL", "postgres://x"), ("APP_SECRET_KEY", KEY)];
        assert!(config_from(&base).unwrap().mqtt.broker_public_host.is_none());
        // Valeur vide (WEBRTC_PUBLIC_HOST absent du .env) : comme absente.
        let empty = config_from(&[base[0], base[1], ("MQTT_BROKER_PUBLIC_HOST", "")]).unwrap();
        assert!(empty.mqtt.broker_public_host.is_none());
        let set = config_from(&[base[0], base[1], ("MQTT_BROKER_PUBLIC_HOST", " 192.168.1.20 ")]).unwrap();
        assert_eq!(set.mqtt.broker_public_host.as_deref(), Some("192.168.1.20"));
    }

    #[test]
    fn secrets_are_masked_in_debug_output() {
        let cfg = config_from(&[
            ("DATABASE_URL", "postgres://user:hunter2@db/x"),
            ("APP_SECRET_KEY", KEY),
            ("MQTT_PASSWORD", "tres-secret"),
        ])
        .unwrap();
        let dump = format!("{cfg:?}");
        assert!(!dump.contains("hunter2"));
        assert!(!dump.contains("tres-secret"));
        assert!(!dump.contains(KEY));
    }

    #[test]
    fn matter_bridge_token_must_be_long_and_stays_masked() {
        let err = config_from(&[
            ("DATABASE_URL", "postgres://x"),
            ("APP_SECRET_KEY", KEY),
            ("MATTER_BRIDGE_TOKEN", "court"),
        ])
        .unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Invalid {
                name: "MATTER_BRIDGE_TOKEN",
                ..
            }
        ));
        let token = "jeton-du-pont-matter-0123456789abcdef";
        let cfg = config_from(&[
            ("DATABASE_URL", "postgres://x"),
            ("APP_SECRET_KEY", KEY),
            ("MATTER_BRIDGE_TOKEN", token),
        ])
        .unwrap();
        assert_eq!(cfg.matter_bridge_token.as_ref().map(Secret::expose), Some(token));
        assert!(!format!("{cfg:?}").contains(token));
    }

    #[test]
    fn invalid_network_is_reported() {
        let err = config_from(&[
            ("DATABASE_URL", "postgres://x"),
            ("APP_SECRET_KEY", KEY),
            ("ALLOWED_NETWORKS", "192.168.1.0/24,pas-un-reseau"),
        ])
        .unwrap_err();
        assert!(err.to_string().contains("pas-un-reseau"));
    }
}
