//! Volets roulants : configuration matérielle, génération des commandes,
//! interprétation des retours d'état et logique de confirmation.
//!
//! Deux transports : MQTT (topics et payloads configurés) ou HTTP pour les
//! modules Shelly de 1re génération ([`super::shelly_http`]).
//!
//! Aucun topic ni payload n'est supposé : tant que la configuration n'est
//! pas renseignée, les commandes sont refusées avec un message explicite.
//! L'état affiché est toujours le dernier état **rapporté** par l'équipement,
//! jamais la dernière commande envoyée.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::shelly_http::{self, ShellyHttpConfig};
use crate::{
    error::FieldError,
    mqtt::topic::{validate_filter, validate_topic_name},
    sensors::decoder::{lookup_path, parse_plain_number},
};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ShutterCapabilities {
    pub open: bool,
    pub close: bool,
    pub stop: bool,
    /// Positionnement intermédiaire (0–100 %) : uniquement si le matériel le permet.
    pub position: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CommandPayloads {
    pub open: Option<String>,
    pub close: Option<String>,
    pub stop: Option<String>,
    /// Modèle contenant `{{position}}` (entier 0–100).
    pub position: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct StateValues {
    pub open: Vec<String>,
    pub closed: Vec<String>,
    pub opening: Vec<String>,
    pub closing: Vec<String>,
    pub stopped: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StateFormat {
    Text,
    #[default]
    Json,
}

/// Moyen de commande du volet.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ShutterTransport {
    /// Topics et payloads MQTT configurés.
    #[default]
    Mqtt,
    /// API HTTP d'un module Shelly de 1re génération (Shelly 2.5).
    ShellyHttp,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ShutterConfig {
    pub transport: ShutterTransport,
    /// Module Shelly piloté en HTTP (`transport` = `shelly_http`).
    pub shelly: ShellyHttpConfig,
    pub command_topic: Option<String>,
    pub payloads: CommandPayloads,
    pub state_topic: Option<String>,
    pub state_format: StateFormat,
    pub state_path: Option<String>,
    pub position_path: Option<String>,
    pub state_values: StateValues,
    /// Inverse l'échelle de position (certains matériels : 0 = ouvert).
    pub invert_position: bool,
    pub confirmation_timeout_seconds: u32,
    pub min_command_interval_ms: u64,
    pub qos: u8,
    pub retain: bool,
}

impl Default for ShutterConfig {
    fn default() -> Self {
        Self {
            transport: ShutterTransport::Mqtt,
            shelly: ShellyHttpConfig::default(),
            command_topic: None,
            payloads: CommandPayloads::default(),
            state_topic: None,
            state_format: StateFormat::Json,
            state_path: None,
            position_path: None,
            state_values: StateValues::default(),
            invert_position: false,
            confirmation_timeout_seconds: 60,
            min_command_interval_ms: 1500,
            qos: 1,
            retain: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ShutterCommand {
    Open,
    Close,
    Stop,
    SetPosition,
}

impl ShutterCommand {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Close => "close",
            Self::Stop => "stop",
            Self::SetPosition => "set_position",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "ouvrir",
            Self::Close => "fermer",
            Self::Stop => "arrêter",
            Self::SetPosition => "positionner",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PhysicalState {
    Open,
    Closed,
    Opening,
    Closing,
    Stopped,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ShutterReport {
    pub state: Option<PhysicalState>,
    pub position: Option<f64>,
}

impl ShutterConfig {
    /// Module Shelly piloté en HTTP, si c'est le transport choisi.
    pub fn shelly_http(&self) -> Option<&ShellyHttpConfig> {
        (self.transport == ShutterTransport::ShellyHttp).then_some(&self.shelly)
    }
}

/// Un retour d'état permet-il de confirmer les commandes ?
pub fn has_feedback(cfg: &ShutterConfig) -> bool {
    match cfg.transport {
        ShutterTransport::ShellyHttp => true,
        ShutterTransport::Mqtt => cfg.state_topic.as_deref().is_some_and(|t| !t.is_empty()),
    }
}

/// Éléments de configuration manquants. Le retour d'état MQTT, facultatif,
/// figure en dernier (« topic de retour d'état… »).
pub fn missing(cfg: &ShutterConfig, caps: &ShutterCapabilities) -> Vec<String> {
    let mut missing = Vec::new();
    match cfg.transport {
        ShutterTransport::ShellyHttp => missing.extend(shelly_http::missing(&cfg.shelly)),
        ShutterTransport::Mqtt => {
            if cfg.command_topic.as_deref().is_none_or(str::is_empty) {
                missing.push("topic de commande".to_string());
            }
        }
    }
    if !(caps.open || caps.close || caps.stop || caps.position) {
        missing.push("capacités".to_string());
    }
    if cfg.transport == ShutterTransport::Mqtt {
        for (enabled, payload, label) in [
            (caps.open, &cfg.payloads.open, "payload d'ouverture"),
            (caps.close, &cfg.payloads.close, "payload de fermeture"),
            (caps.stop, &cfg.payloads.stop, "payload d'arrêt"),
            (caps.position, &cfg.payloads.position, "modèle de position"),
        ] {
            if enabled && payload.as_deref().is_none_or(str::is_empty) {
                missing.push(label.to_string());
            }
        }
        if !has_feedback(cfg) {
            missing.push("topic de retour d'état (confirmation)".to_string());
        }
    }
    missing
}

/// Le volet a-t-il de quoi recevoir des commandes (topic, ou module HTTP) ?
pub fn has_command_target(cfg: &ShutterConfig) -> bool {
    match cfg.transport {
        ShutterTransport::ShellyHttp => shelly_http::missing(&cfg.shelly).is_empty(),
        ShutterTransport::Mqtt => cfg.command_topic.as_deref().is_some_and(|t| !t.is_empty()),
    }
}

pub fn validate(cfg: &ShutterConfig) -> Vec<FieldError> {
    let mut errors = shelly_http::validate(&cfg.shelly);
    if let Some(t) = cfg.command_topic.as_deref().filter(|t| !t.is_empty()) {
        if let Err(e) = validate_topic_name(t) {
            errors.push(FieldError::new("config.command_topic", e));
        }
    }
    if let Some(t) = cfg.state_topic.as_deref().filter(|t| !t.is_empty()) {
        if let Err(e) = validate_filter(t) {
            errors.push(FieldError::new("config.state_topic", e));
        }
    }
    for (name, payload) in [
        ("open", &cfg.payloads.open),
        ("close", &cfg.payloads.close),
        ("stop", &cfg.payloads.stop),
        ("position", &cfg.payloads.position),
    ] {
        if payload.as_ref().is_some_and(|p| p.len() > 1024) {
            errors.push(FieldError::new(
                format!("config.payloads.{name}"),
                "1024 caractères maximum",
            ));
        }
    }
    if cfg
        .payloads
        .position
        .as_ref()
        .is_some_and(|p| !p.is_empty() && !p.contains("{{position}}"))
    {
        errors.push(FieldError::new(
            "config.payloads.position",
            "le modèle doit contenir {{position}}",
        ));
    }
    if !(5..=600).contains(&cfg.confirmation_timeout_seconds) {
        errors.push(FieldError::new(
            "config.confirmation_timeout_seconds",
            "entre 5 et 600 secondes",
        ));
    }
    if !(200..=60_000).contains(&cfg.min_command_interval_ms) {
        errors.push(FieldError::new(
            "config.min_command_interval_ms",
            "entre 200 et 60000 ms",
        ));
    }
    if cfg.qos > 1 {
        errors.push(FieldError::new("config.qos", "QoS 0 ou 1"));
    }
    errors
}

/// Topic et payload d'une commande, ou raison du refus.
pub fn command_payload(
    cfg: &ShutterConfig,
    caps: &ShutterCapabilities,
    cmd: ShutterCommand,
    value: Option<f64>,
) -> Result<(String, String), String> {
    let topic = cfg
        .command_topic
        .clone()
        .filter(|t| !t.is_empty())
        .ok_or("topic de commande non configuré pour cet équipement")?;
    let (supported, payload) = match cmd {
        ShutterCommand::Open => (caps.open, &cfg.payloads.open),
        ShutterCommand::Close => (caps.close, &cfg.payloads.close),
        ShutterCommand::Stop => (caps.stop, &cfg.payloads.stop),
        ShutterCommand::SetPosition => (caps.position, &cfg.payloads.position),
    };
    if !supported {
        return Err(format!("l'équipement ne déclare pas la capacité « {} »", cmd.label()));
    }
    let payload = payload
        .clone()
        .filter(|p| !p.is_empty())
        .ok_or_else(|| format!("payload « {} » non configuré", cmd.label()))?;
    if cmd == ShutterCommand::SetPosition {
        let target = value.ok_or("position cible manquante")?;
        if !(0.0..=100.0).contains(&target) || !target.is_finite() {
            return Err("la position doit être comprise entre 0 et 100".into());
        }
        let device_value = if cfg.invert_position { 100.0 - target } else { target };
        return Ok((
            topic,
            payload.replace("{{position}}", &format!("{}", device_value.round() as i64)),
        ));
    }
    Ok((topic, payload))
}

pub(super) fn map_state(values: &StateValues, raw: &str) -> Option<PhysicalState> {
    let raw = raw.trim();
    let check = |list: &Vec<String>| list.iter().any(|v| v.eq_ignore_ascii_case(raw));
    if check(&values.open) {
        Some(PhysicalState::Open)
    } else if check(&values.closed) {
        Some(PhysicalState::Closed)
    } else if check(&values.opening) {
        Some(PhysicalState::Opening)
    } else if check(&values.closing) {
        Some(PhysicalState::Closing)
    } else if check(&values.stopped) {
        Some(PhysicalState::Stopped)
    } else {
        None
    }
}

/// Interprète un message de retour d'état selon la configuration.
pub fn parse_state(cfg: &ShutterConfig, payload: &[u8]) -> Result<ShutterReport, String> {
    let text = std::str::from_utf8(payload)
        .map_err(|_| "payload non UTF-8".to_string())?
        .trim();
    let invert = |p: f64| if cfg.invert_position { 100.0 - p } else { p };
    let report = match cfg.state_format {
        StateFormat::Text => match parse_plain_number(text) {
            Some(p) => ShutterReport {
                state: None,
                position: Some(invert(p)),
            },
            None => ShutterReport {
                state: map_state(&cfg.state_values, text),
                position: None,
            },
        },
        StateFormat::Json => {
            let json: Value = serde_json::from_str(text).map_err(|e| format!("JSON invalide : {e}"))?;
            let state = cfg
                .state_path
                .as_deref()
                .and_then(|p| lookup_path(&json, p))
                .and_then(|v| match v {
                    Value::String(s) => map_state(&cfg.state_values, s),
                    other => map_state(&cfg.state_values, &other.to_string()),
                });
            let position = cfg
                .position_path
                .as_deref()
                .and_then(|p| lookup_path(&json, p))
                .and_then(Value::as_f64)
                .map(invert);
            ShutterReport { state, position }
        }
    };
    if let Some(p) = report.position {
        if !(0.0..=100.0).contains(&p) {
            return Err(format!("position {p} hors de l'intervalle 0–100"));
        }
    }
    if report.state.is_none() && report.position.is_none() {
        return Err("aucun état ni position reconnus (vérifiez les valeurs d'état configurées)".into());
    }
    Ok(report)
}

/// Le retour d'état confirme-t-il la commande ?
pub fn confirms(cmd: ShutterCommand, target: Option<f64>, report: &ShutterReport) -> bool {
    use PhysicalState::*;
    match cmd {
        ShutterCommand::Open => {
            matches!(report.state, Some(Opening | Open)) || report.position.is_some_and(|p| p >= 99.0)
        }
        ShutterCommand::Close => {
            matches!(report.state, Some(Closing | Closed)) || report.position.is_some_and(|p| p <= 1.0)
        }
        ShutterCommand::Stop => matches!(report.state, Some(Stopped | Open | Closed)),
        // Position atteinte et volet arrêté : pendant une course, un Shelly de
        // 1re génération rapporte déjà la position visée.
        ShutterCommand::SetPosition => match (target, report.position) {
            (Some(t), Some(p)) => (t - p).abs() <= 2.0 && !matches!(report.state, Some(Opening | Closing)),
            _ => false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn configured() -> (ShutterConfig, ShutterCapabilities) {
        let cfg = ShutterConfig {
            command_topic: Some("volets/salon/set".into()),
            payloads: CommandPayloads {
                open: Some("OPEN".into()),
                close: Some("CLOSE".into()),
                stop: Some("STOP".into()),
                position: Some(r#"{"pos":{{position}}}"#.into()),
            },
            state_topic: Some("volets/salon/state".into()),
            state_format: StateFormat::Json,
            state_path: Some("state".into()),
            position_path: Some("current_pos".into()),
            state_values: StateValues {
                open: vec!["open".into()],
                closed: vec!["closed".into()],
                opening: vec!["opening".into()],
                closing: vec!["closing".into()],
                stopped: vec!["stopped".into()],
            },
            ..ShutterConfig::default()
        };
        let caps = ShutterCapabilities {
            open: true,
            close: true,
            stop: true,
            position: false,
        };
        (cfg, caps)
    }

    #[test]
    fn unconfigured_shutter_refuses_commands() {
        let err = command_payload(
            &ShutterConfig::default(),
            &ShutterCapabilities::default(),
            ShutterCommand::Open,
            None,
        )
        .unwrap_err();
        assert!(err.contains("topic de commande"));
    }

    #[test]
    fn position_requires_capability() {
        let (cfg, caps) = configured();
        let err = command_payload(&cfg, &caps, ShutterCommand::SetPosition, Some(50.0)).unwrap_err();
        assert!(err.contains("capacité"));
    }

    #[test]
    fn builds_payloads() {
        let (cfg, mut caps) = configured();
        assert_eq!(
            command_payload(&cfg, &caps, ShutterCommand::Open, None).unwrap(),
            ("volets/salon/set".into(), "OPEN".into())
        );
        caps.position = true;
        assert_eq!(
            command_payload(&cfg, &caps, ShutterCommand::SetPosition, Some(42.4))
                .unwrap()
                .1,
            r#"{"pos":42}"#
        );
        assert!(command_payload(&cfg, &caps, ShutterCommand::SetPosition, Some(150.0)).is_err());
        let inverted = ShutterConfig {
            invert_position: true,
            ..cfg
        };
        assert_eq!(
            command_payload(&inverted, &caps, ShutterCommand::SetPosition, Some(30.0))
                .unwrap()
                .1,
            r#"{"pos":70}"#
        );
    }

    #[test]
    fn parses_json_state_reports() {
        let (cfg, _) = configured();
        let r = parse_state(&cfg, br#"{"state":"Closing","current_pos":40}"#).unwrap();
        assert_eq!(r.state, Some(PhysicalState::Closing));
        assert_eq!(r.position, Some(40.0));
        assert!(parse_state(&cfg, br#"{"state":"weird"}"#).is_err());
        assert!(parse_state(&cfg, br#"{"current_pos":140}"#).is_err());
    }

    #[test]
    fn unconfigured_state_values_are_never_guessed() {
        let cfg = ShutterConfig {
            state_format: StateFormat::Text,
            ..ShutterConfig::default()
        };
        assert!(parse_state(&cfg, b"open").is_err());
        assert_eq!(parse_state(&cfg, b"55").unwrap().position, Some(55.0));
    }

    #[test]
    fn confirmation_logic() {
        let report = |state, position| ShutterReport { state, position };
        assert!(confirms(
            ShutterCommand::Open,
            None,
            &report(Some(PhysicalState::Opening), None)
        ));
        assert!(!confirms(
            ShutterCommand::Open,
            None,
            &report(Some(PhysicalState::Closing), None)
        ));
        assert!(confirms(ShutterCommand::Close, None, &report(None, Some(0.0))));
        assert!(confirms(
            ShutterCommand::Stop,
            None,
            &report(Some(PhysicalState::Stopped), Some(35.0))
        ));
        assert!(!confirms(
            ShutterCommand::Stop,
            None,
            &report(Some(PhysicalState::Opening), None)
        ));
        assert!(confirms(
            ShutterCommand::SetPosition,
            Some(50.0),
            &report(None, Some(51.5))
        ));
        assert!(!confirms(
            ShutterCommand::SetPosition,
            Some(50.0),
            &report(Some(PhysicalState::Opening), Some(20.0))
        ));
        assert!(
            !confirms(
                ShutterCommand::SetPosition,
                Some(50.0),
                &report(Some(PhysicalState::Closing), Some(50.0))
            ),
            "position visée annoncée pendant la course"
        );
        assert!(confirms(
            ShutterCommand::SetPosition,
            Some(50.0),
            &report(Some(PhysicalState::Stopped), Some(50.0))
        ));
    }

    #[test]
    fn config_validation() {
        let cfg = ShutterConfig {
            command_topic: Some("volets/+/set".into()),
            payloads: CommandPayloads {
                position: Some("pos=50".into()),
                ..Default::default()
            },
            confirmation_timeout_seconds: 1,
            qos: 2,
            ..ShutterConfig::default()
        };
        assert_eq!(validate(&cfg).len(), 4);
        assert!(validate(&configured().0).is_empty());
    }

    #[test]
    fn shelly_http_transport_needs_address_and_mac() {
        let caps = ShutterCapabilities {
            open: true,
            close: true,
            stop: true,
            position: false,
        };
        let mut cfg: ShutterConfig = serde_json::from_value(serde_json::json!({"transport": "shelly_http"})).unwrap();
        assert!(has_feedback(&cfg), "l'état est relevé sur le module");
        assert_eq!(missing(&cfg, &caps), ["adresse du module", "adresse MAC du module"]);
        assert!(!has_command_target(&cfg));
        cfg.shelly.host = Some("192.168.1.22".into());
        cfg.shelly.mac = Some("8CAAB5617FA0".into());
        assert!(missing(&cfg, &caps).is_empty(), "ni topic ni payload requis");
        assert!(has_command_target(&cfg));
        assert!(cfg.shelly_http().is_some());

        // Configuration antérieure (sans transport) : MQTT.
        let (mqtt, mqtt_caps) = configured();
        let stored: ShutterConfig =
            serde_json::from_value(serde_json::json!({"command_topic": "volets/salon/set"})).unwrap();
        assert_eq!(stored.transport, ShutterTransport::Mqtt);
        assert!(mqtt.shelly_http().is_none());
        assert!(missing(&mqtt, &mqtt_caps).is_empty());
        assert_eq!(
            missing(&ShutterConfig::default(), &mqtt_caps)
                .last()
                .map(String::as_str),
            Some("topic de retour d'état (confirmation)")
        );
    }
}
