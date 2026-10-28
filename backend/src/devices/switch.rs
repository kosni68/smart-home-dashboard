//! Prises et interrupteurs commandés en MQTT (Shelly, Tasmota,
//! Zigbee2MQTT...) : configuration, génération des commandes, interprétation
//! des retours d'état et logique de confirmation.
//!
//! Comme pour les volets, aucun topic ni payload n'est supposé : l'interface
//! propose des préréglages que l'administrateur applique explicitement.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::shutter::StateFormat;
use crate::{
    error::FieldError,
    mqtt::topic::{validate_filter, validate_topic_name},
    sensors::decoder::lookup_path,
};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SwitchCommand {
    On,
    Off,
    /// Inverse le dernier état rapporté (refusée si l'état est inconnu).
    Toggle,
}

impl SwitchCommand {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
            Self::Toggle => "toggle",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::On => "allumer",
            Self::Off => "éteindre",
            Self::Toggle => "basculer",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SwitchConfig {
    pub command_topic: Option<String>,
    pub payload_on: Option<String>,
    pub payload_off: Option<String>,
    pub state_topic: Option<String>,
    pub state_format: StateFormat,
    /// Chemin de l'état dans un retour JSON (ex. : `output`, `state`).
    pub state_path: Option<String>,
    /// Valeurs rapportées signifiant « allumé » / « éteint » (casse ignorée).
    pub state_on: Vec<String>,
    pub state_off: Vec<String>,
    pub confirmation_timeout_seconds: u32,
    pub min_command_interval_ms: u64,
    pub qos: u8,
    pub retain: bool,
}

impl Default for SwitchConfig {
    fn default() -> Self {
        Self {
            command_topic: None,
            payload_on: None,
            payload_off: None,
            state_topic: None,
            state_format: StateFormat::Text,
            state_path: None,
            state_on: Vec::new(),
            state_off: Vec::new(),
            confirmation_timeout_seconds: 10,
            min_command_interval_ms: 500,
            qos: 1,
            retain: false,
        }
    }
}

pub fn validate(cfg: &SwitchConfig) -> Vec<FieldError> {
    let mut errors = Vec::new();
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
    for (name, payload) in [("payload_on", &cfg.payload_on), ("payload_off", &cfg.payload_off)] {
        if payload.as_ref().is_some_and(|p| p.len() > 1024) {
            errors.push(FieldError::new(format!("config.{name}"), "1024 caractères maximum"));
        }
    }
    let on_off_overlap = cfg
        .state_on
        .iter()
        .any(|v| cfg.state_off.iter().any(|o| o.eq_ignore_ascii_case(v)));
    if on_off_overlap {
        errors.push(FieldError::new(
            "config.state_off",
            "une même valeur ne peut pas signifier « allumé » et « éteint »",
        ));
    }
    if !(2..=600).contains(&cfg.confirmation_timeout_seconds) {
        errors.push(FieldError::new(
            "config.confirmation_timeout_seconds",
            "entre 2 et 600 secondes",
        ));
    }
    if !(100..=60_000).contains(&cfg.min_command_interval_ms) {
        errors.push(FieldError::new(
            "config.min_command_interval_ms",
            "entre 100 et 60000 ms",
        ));
    }
    if cfg.qos > 1 {
        errors.push(FieldError::new("config.qos", "QoS 0 ou 1"));
    }
    errors
}

/// Éléments de configuration manquants pour commander l'équipement.
pub fn missing(cfg: &SwitchConfig) -> Vec<String> {
    let mut missing = Vec::new();
    for (value, label) in [
        (&cfg.command_topic, "topic de commande"),
        (&cfg.payload_on, "payload « allumer »"),
        (&cfg.payload_off, "payload « éteindre »"),
    ] {
        if value.as_deref().is_none_or(str::is_empty) {
            missing.push(label.to_string());
        }
    }
    missing
}

/// Topic et payload d'une commande `on` ou `off` (la bascule est résolue avant).
pub fn command_payload(cfg: &SwitchConfig, cmd: SwitchCommand) -> Result<(String, String), String> {
    let topic = cfg
        .command_topic
        .clone()
        .filter(|t| !t.is_empty())
        .ok_or("topic de commande non configuré pour cet équipement")?;
    let payload = match cmd {
        SwitchCommand::On => &cfg.payload_on,
        SwitchCommand::Off => &cfg.payload_off,
        SwitchCommand::Toggle => return Err("bascule non résolue".into()),
    };
    let payload = payload
        .clone()
        .filter(|p| !p.is_empty())
        .ok_or_else(|| format!("payload « {} » non configuré", cmd.label()))?;
    Ok((topic, payload))
}

fn map_state(cfg: &SwitchConfig, raw: &str) -> Option<bool> {
    let raw = raw.trim();
    let check = |list: &Vec<String>| list.iter().any(|v| v.trim().eq_ignore_ascii_case(raw));
    if check(&cfg.state_on) {
        Some(true)
    } else if check(&cfg.state_off) {
        Some(false)
    } else {
        None
    }
}

/// Interprète un retour d'état : `true` pour allumé.
pub fn parse_state(cfg: &SwitchConfig, payload: &[u8]) -> Result<bool, String> {
    let text = std::str::from_utf8(payload)
        .map_err(|_| "payload non UTF-8".to_string())?
        .trim();
    let raw = match cfg.state_format {
        StateFormat::Text => text.to_string(),
        StateFormat::Json => {
            let json: Value = serde_json::from_str(text).map_err(|e| format!("JSON invalide : {e}"))?;
            let path = cfg
                .state_path
                .as_deref()
                .filter(|p| !p.is_empty())
                .ok_or("chemin de l'état JSON non configuré")?;
            match lookup_path(&json, path).ok_or_else(|| format!("champ « {path} » absent"))? {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            }
        }
    };
    map_state(cfg, &raw).ok_or_else(|| {
        format!("état « {raw} » non reconnu (vérifiez les valeurs « allumé » et « éteint » configurées)")
    })
}

/// Le retour d'état confirme-t-il la commande ?
pub fn confirms(cmd: SwitchCommand, on: bool) -> bool {
    match cmd {
        SwitchCommand::On => on,
        SwitchCommand::Off => !on,
        SwitchCommand::Toggle => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shelly_gen2() -> SwitchConfig {
        SwitchConfig {
            command_topic: Some("shellyplugs-salon/command/switch:0".into()),
            payload_on: Some("on".into()),
            payload_off: Some("off".into()),
            state_topic: Some("shellyplugs-salon/status/switch:0".into()),
            state_format: StateFormat::Json,
            state_path: Some("output".into()),
            state_on: vec!["true".into()],
            state_off: vec!["false".into()],
            ..SwitchConfig::default()
        }
    }

    #[test]
    fn unconfigured_switch_refuses_commands() {
        let err = command_payload(&SwitchConfig::default(), SwitchCommand::On).unwrap_err();
        assert!(err.contains("topic de commande"));
        assert_eq!(missing(&SwitchConfig::default()).len(), 3);
        assert!(missing(&shelly_gen2()).is_empty());
    }

    #[test]
    fn builds_payloads() {
        let cfg = shelly_gen2();
        assert_eq!(
            command_payload(&cfg, SwitchCommand::Off).unwrap(),
            ("shellyplugs-salon/command/switch:0".into(), "off".into())
        );
        assert!(command_payload(&cfg, SwitchCommand::Toggle).is_err());
    }

    #[test]
    fn parses_json_and_text_states() {
        let cfg = shelly_gen2();
        assert_eq!(parse_state(&cfg, br#"{"id":0,"output":true,"apower":12.5}"#), Ok(true));
        assert_eq!(parse_state(&cfg, br#"{"id":0,"output":false}"#), Ok(false));
        assert!(parse_state(&cfg, br#"{"id":0}"#).is_err());

        let tasmota = SwitchConfig {
            state_format: StateFormat::Text,
            state_on: vec!["ON".into()],
            state_off: vec!["OFF".into()],
            ..SwitchConfig::default()
        };
        assert_eq!(parse_state(&tasmota, b"on"), Ok(true));
        assert_eq!(parse_state(&tasmota, b" OFF "), Ok(false));
        assert!(
            parse_state(&SwitchConfig::default(), b"on").is_err(),
            "valeurs jamais présumées"
        );
    }

    #[test]
    fn confirmation_logic() {
        assert!(confirms(SwitchCommand::On, true));
        assert!(!confirms(SwitchCommand::On, false));
        assert!(confirms(SwitchCommand::Off, false));
    }

    #[test]
    fn config_validation() {
        assert!(validate(&shelly_gen2()).is_empty());
        let bad = SwitchConfig {
            command_topic: Some("prises/+/set".into()),
            state_on: vec!["1".into()],
            state_off: vec!["1".into()],
            confirmation_timeout_seconds: 1,
            qos: 2,
            ..SwitchConfig::default()
        };
        assert_eq!(validate(&bad).len(), 4);
    }

    #[test]
    fn commands_serialize_in_snake_case() {
        assert_eq!(serde_json::to_value(SwitchCommand::Toggle).unwrap(), "toggle");
    }
}
