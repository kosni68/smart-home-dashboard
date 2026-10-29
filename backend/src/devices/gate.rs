//! Portes de garage et portails motorisés : configuration matérielle,
//! génération des commandes, interprétation des retours d'état et logique de
//! confirmation.
//!
//! Deux modes de commande :
//! - **impulsion** : un contact sec sur l'entrée « pas à pas » de la
//!   motorisation, dont l'effet (ouvrir, arrêter, fermer) dépend du cycle de
//!   la carte. « Ouvrir » n'envoie l'impulsion que si l'équipement est
//!   rapporté fermé, « fermer » que s'il est rapporté ouvert : une commande
//!   ne peut pas produire le mouvement inverse de celui demandé ;
//! - **commandes séparées** : ouvrir, fermer et arrêter ont chacun leur payload.
//!
//! Comme pour les volets, aucun topic ni payload n'est supposé.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::shutter::{PhysicalState, StateFormat, StateValues, map_state};
use crate::{
    error::FieldError,
    mqtt::topic::{validate_filter, validate_topic_name},
    sensors::decoder::lookup_path,
};

/// Types d'équipements pilotés par ce module.
pub const KINDS: [&str; 2] = ["garage_door", "gate"];

pub fn is_gate_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ControlMode {
    /// Contact sec : une impulsion par commande.
    #[default]
    Pulse,
    /// Payloads distincts pour ouvrir, fermer et arrêter.
    Separate,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct GatePayloads {
    pub pulse: Option<String>,
    pub open: Option<String>,
    pub close: Option<String>,
    pub stop: Option<String>,
    /// Ouverture piéton (portail), publiée sur `pedestrian_topic` s'il est renseigné.
    pub pedestrian: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GateConfig {
    pub control: ControlMode,
    pub command_topic: Option<String>,
    pub payloads: GatePayloads,
    /// Topic de l'ouverture piéton (à défaut : topic de commande).
    pub pedestrian_topic: Option<String>,
    pub state_topic: Option<String>,
    pub state_format: StateFormat,
    pub state_path: Option<String>,
    pub state_values: StateValues,
    pub confirmation_timeout_seconds: u32,
    pub min_command_interval_ms: u64,
    pub qos: u8,
    pub retain: bool,
}

impl Default for GateConfig {
    fn default() -> Self {
        Self {
            control: ControlMode::Pulse,
            command_topic: None,
            payloads: GatePayloads::default(),
            pedestrian_topic: None,
            state_topic: None,
            state_format: StateFormat::Json,
            state_path: None,
            state_values: StateValues::default(),
            confirmation_timeout_seconds: 60,
            // Deux impulsions rapprochées arrêtent la motorisation.
            min_command_interval_ms: 2000,
            qos: 1,
            retain: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GateCommand {
    Open,
    Close,
    Stop,
    /// Impulsion : effet selon le cycle de la motorisation.
    Pulse,
    /// Ouverture piéton (portail).
    Pedestrian,
}

impl GateCommand {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Close => "close",
            Self::Stop => "stop",
            Self::Pulse => "pulse",
            Self::Pedestrian => "pedestrian",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "ouvrir",
            Self::Close => "fermer",
            Self::Stop => "arrêter",
            Self::Pulse => "actionner",
            Self::Pedestrian => "ouverture piéton",
        }
    }
}

pub fn validate(cfg: &GateConfig) -> Vec<FieldError> {
    let mut errors = Vec::new();
    for (name, topic) in [
        ("command_topic", &cfg.command_topic),
        ("pedestrian_topic", &cfg.pedestrian_topic),
    ] {
        if let Some(t) = topic.as_deref().filter(|t| !t.is_empty()) {
            if let Err(e) = validate_topic_name(t) {
                errors.push(FieldError::new(format!("config.{name}"), e));
            }
        }
    }
    if let Some(t) = cfg.state_topic.as_deref().filter(|t| !t.is_empty()) {
        if let Err(e) = validate_filter(t) {
            errors.push(FieldError::new("config.state_topic", e));
        }
    }
    for (name, payload) in [
        ("pulse", &cfg.payloads.pulse),
        ("open", &cfg.payloads.open),
        ("close", &cfg.payloads.close),
        ("stop", &cfg.payloads.stop),
        ("pedestrian", &cfg.payloads.pedestrian),
    ] {
        if payload.as_ref().is_some_and(|p| p.len() > 1024) {
            errors.push(FieldError::new(
                format!("config.payloads.{name}"),
                "1024 caractères maximum",
            ));
        }
    }
    let values = &cfg.state_values;
    let overlap = values
        .open
        .iter()
        .any(|v| values.closed.iter().any(|c| c.trim().eq_ignore_ascii_case(v.trim())));
    if overlap {
        errors.push(FieldError::new(
            "config.state_values.closed",
            "une même valeur ne peut pas signifier « ouvert » et « fermé »",
        ));
    }
    if !(5..=600).contains(&cfg.confirmation_timeout_seconds) {
        errors.push(FieldError::new(
            "config.confirmation_timeout_seconds",
            "entre 5 et 600 secondes",
        ));
    }
    if !(500..=60_000).contains(&cfg.min_command_interval_ms) {
        errors.push(FieldError::new(
            "config.min_command_interval_ms",
            "entre 500 et 60000 ms",
        ));
    }
    if cfg.qos > 1 {
        errors.push(FieldError::new("config.qos", "QoS 0 ou 1"));
    }
    errors
}

fn filled(value: &Option<String>) -> Option<String> {
    value.clone().filter(|v| !v.is_empty())
}

/// Éléments de configuration manquants pour commander l'équipement.
pub fn missing(cfg: &GateConfig) -> Vec<String> {
    let mut required = vec![(&cfg.command_topic, "topic de commande")];
    match cfg.control {
        ControlMode::Pulse => required.push((&cfg.payloads.pulse, "payload « impulsion »")),
        ControlMode::Separate => {
            required.push((&cfg.payloads.open, "payload « ouvrir »"));
            required.push((&cfg.payloads.close, "payload « fermer »"));
        }
    }
    required
        .into_iter()
        .filter(|(value, _)| filled(value).is_none())
        .map(|(_, label)| label.to_string())
        .collect()
}

/// L'arrêt est-il disponible (commandes séparées avec payload d'arrêt) ?
pub fn can_stop(cfg: &GateConfig) -> bool {
    cfg.control == ControlMode::Separate && filled(&cfg.payloads.stop).is_some()
}

pub fn has_pedestrian(cfg: &GateConfig) -> bool {
    filled(&cfg.payloads.pedestrian).is_some()
}

/// Topic et payload d'une commande, ou raison du refus. `state` est le
/// dernier état rapporté : en mode impulsion, il décide si « ouvrir » ou
/// « fermer » peut être envoyé sans risque de mouvement inverse.
pub fn command_payload(
    cfg: &GateConfig,
    cmd: GateCommand,
    state: Option<PhysicalState>,
) -> Result<(String, String), String> {
    let topic = filled(&cfg.command_topic).ok_or("topic de commande non configuré pour cet équipement")?;
    let payload =
        |value: &Option<String>, label: &str| filled(value).ok_or_else(|| format!("payload « {label} » non configuré"));
    match (cfg.control, cmd) {
        (_, GateCommand::Pedestrian) => Ok((
            filled(&cfg.pedestrian_topic).unwrap_or(topic),
            payload(&cfg.payloads.pedestrian, "ouverture piéton")?,
        )),
        (ControlMode::Pulse, GateCommand::Pulse) => Ok((topic, payload(&cfg.payloads.pulse, "impulsion")?)),
        (ControlMode::Pulse, GateCommand::Open | GateCommand::Close) => {
            let (from, done) = if cmd == GateCommand::Open {
                (PhysicalState::Closed, "déjà ouvert")
            } else {
                (PhysicalState::Open, "déjà fermé")
            };
            match state {
                Some(s) if s == from => Ok((topic, payload(&cfg.payloads.pulse, "impulsion")?)),
                Some(PhysicalState::Open | PhysicalState::Closed) => Err(format!(
                    "{done} d'après le dernier état rapporté : aucune impulsion envoyée"
                )),
                Some(PhysicalState::Opening | PhysicalState::Closing) => {
                    Err("mouvement en cours : utilisez « Actionner » pour l'arrêter".into())
                }
                Some(PhysicalState::Stopped) | None => {
                    Err("état inconnu : le sens de l'impulsion est incertain, utilisez « Actionner »".into())
                }
            }
        }
        (ControlMode::Pulse, GateCommand::Stop) => {
            Err("arrêt indisponible en mode impulsion : utilisez « Actionner »".into())
        }
        (ControlMode::Separate, GateCommand::Pulse) => {
            Err("impulsion indisponible : l'équipement utilise des commandes séparées".into())
        }
        (ControlMode::Separate, GateCommand::Open) => Ok((topic, payload(&cfg.payloads.open, "ouvrir")?)),
        (ControlMode::Separate, GateCommand::Close) => Ok((topic, payload(&cfg.payloads.close, "fermer")?)),
        (ControlMode::Separate, GateCommand::Stop) => Ok((topic, payload(&cfg.payloads.stop, "arrêter")?)),
    }
}

/// Interprète un message de retour d'état (contact d'ouverture ou état de la
/// motorisation) selon la configuration.
pub fn parse_state(cfg: &GateConfig, payload: &[u8]) -> Result<PhysicalState, String> {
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
    map_state(&cfg.state_values, &raw)
        .ok_or_else(|| format!("état « {raw} » non reconnu (vérifiez les valeurs d'état configurées)"))
}

/// Le retour d'état confirme-t-il la commande ? `baseline` est l'état
/// rapporté au moment de l'envoi : une impulsion est confirmée par tout
/// changement d'état.
pub fn confirms(cmd: GateCommand, baseline: Option<PhysicalState>, state: PhysicalState) -> bool {
    use PhysicalState::*;
    match cmd {
        GateCommand::Open | GateCommand::Pedestrian => matches!(state, Opening | Open),
        GateCommand::Close => matches!(state, Closing | Closed),
        GateCommand::Stop => matches!(state, Stopped | Open | Closed),
        GateCommand::Pulse => baseline != Some(state),
    }
}

/// État au participe passé, accordé selon le type (« porte » ou « portail »).
pub fn state_text(kind: &str, state: PhysicalState) -> &'static str {
    let feminine = kind == "garage_door";
    match (state, feminine) {
        (PhysicalState::Open, true) => "ouverte",
        (PhysicalState::Open, false) => "ouvert",
        (PhysicalState::Closed, true) => "fermée",
        (PhysicalState::Closed, false) => "fermé",
        (PhysicalState::Opening, _) => "en ouverture",
        (PhysicalState::Closing, _) => "en fermeture",
        (PhysicalState::Stopped, true) => "arrêtée",
        (PhysicalState::Stopped, false) => "arrêté",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Relais Shelly sur l'entrée « pas à pas », contact d'ouverture sur l'entrée du module.
    fn pulse() -> GateConfig {
        GateConfig {
            command_topic: Some("garage/rpc".into()),
            payloads: GatePayloads {
                pulse: Some(r#"{"method":"Switch.Set","params":{"id":0,"on":true,"toggle_after":1}}"#.into()),
                ..Default::default()
            },
            state_topic: Some("garage/status/input:0".into()),
            state_path: Some("state".into()),
            state_values: StateValues {
                closed: vec!["true".into()],
                open: vec!["false".into()],
                ..Default::default()
            },
            ..GateConfig::default()
        }
    }

    fn separate() -> GateConfig {
        GateConfig {
            control: ControlMode::Separate,
            command_topic: Some("portail/command/cover:0".into()),
            payloads: GatePayloads {
                open: Some("open".into()),
                close: Some("close".into()),
                stop: Some("stop".into()),
                pedestrian: Some("on".into()),
                ..Default::default()
            },
            pedestrian_topic: Some("portail-pieton/command/switch:0".into()),
            ..GateConfig::default()
        }
    }

    #[test]
    fn unconfigured_gate_refuses_commands() {
        let err = command_payload(&GateConfig::default(), GateCommand::Pulse, None).unwrap_err();
        assert!(err.contains("topic de commande"));
        assert_eq!(missing(&GateConfig::default()).len(), 2);
        assert!(missing(&pulse()).is_empty());
        assert!(missing(&separate()).is_empty());
        let incomplete = GateConfig {
            payloads: GatePayloads::default(),
            ..separate()
        };
        assert_eq!(missing(&incomplete), ["payload « ouvrir »", "payload « fermer »"]);
    }

    #[test]
    fn pulse_mode_never_sends_the_opposite_movement() {
        let cfg = pulse();
        let impulse = cfg.payloads.pulse.clone().unwrap();
        assert_eq!(
            command_payload(&cfg, GateCommand::Open, Some(PhysicalState::Closed)).unwrap(),
            ("garage/rpc".into(), impulse.clone())
        );
        assert_eq!(
            command_payload(&cfg, GateCommand::Close, Some(PhysicalState::Open))
                .unwrap()
                .1,
            impulse
        );
        assert!(
            command_payload(&cfg, GateCommand::Open, Some(PhysicalState::Open))
                .unwrap_err()
                .contains("déjà ouvert")
        );
        assert!(
            command_payload(&cfg, GateCommand::Close, Some(PhysicalState::Closed))
                .unwrap_err()
                .contains("déjà fermé")
        );
        for state in [
            None,
            Some(PhysicalState::Stopped),
            Some(PhysicalState::Opening),
            Some(PhysicalState::Closing),
        ] {
            assert!(command_payload(&cfg, GateCommand::Open, state).is_err(), "{state:?}");
            assert!(command_payload(&cfg, GateCommand::Close, state).is_err(), "{state:?}");
            assert!(command_payload(&cfg, GateCommand::Pulse, state).is_ok(), "{state:?}");
        }
        assert!(command_payload(&cfg, GateCommand::Stop, Some(PhysicalState::Opening)).is_err());
        assert!(command_payload(&cfg, GateCommand::Pedestrian, None).is_err());
        assert!(!can_stop(&cfg));
    }

    #[test]
    fn separate_mode_uses_dedicated_payloads() {
        let cfg = separate();
        assert_eq!(
            command_payload(&cfg, GateCommand::Close, None).unwrap(),
            ("portail/command/cover:0".into(), "close".into())
        );
        assert_eq!(
            command_payload(&cfg, GateCommand::Stop, Some(PhysicalState::Opening))
                .unwrap()
                .1,
            "stop"
        );
        assert_eq!(
            command_payload(&cfg, GateCommand::Pedestrian, None).unwrap(),
            ("portail-pieton/command/switch:0".into(), "on".into())
        );
        assert!(command_payload(&cfg, GateCommand::Pulse, None).is_err());
        assert!(can_stop(&cfg));
        assert!(has_pedestrian(&cfg));
        let same_topic = GateConfig {
            pedestrian_topic: None,
            ..cfg
        };
        assert_eq!(
            command_payload(&same_topic, GateCommand::Pedestrian, None).unwrap().0,
            "portail/command/cover:0"
        );
    }

    #[test]
    fn parses_contact_and_motor_states() {
        let cfg = pulse();
        assert_eq!(
            parse_state(&cfg, br#"{"id":0,"state":true}"#),
            Ok(PhysicalState::Closed)
        );
        assert_eq!(parse_state(&cfg, br#"{"id":0,"state":false}"#), Ok(PhysicalState::Open));
        assert!(parse_state(&cfg, br#"{"id":0}"#).is_err());
        assert!(parse_state(&cfg, br#"{"id":0,"state":null}"#).is_err());

        let gen1 = GateConfig {
            state_format: StateFormat::Text,
            state_values: StateValues {
                closed: vec!["1".into()],
                open: vec!["0".into()],
                ..Default::default()
            },
            ..GateConfig::default()
        };
        assert_eq!(parse_state(&gen1, b" 0 "), Ok(PhysicalState::Open));

        let motor = GateConfig {
            state_path: Some("state".into()),
            state_values: StateValues {
                open: vec!["open".into()],
                closed: vec!["closed".into()],
                opening: vec!["opening".into()],
                closing: vec!["closing".into()],
                stopped: vec!["stopped".into()],
            },
            ..GateConfig::default()
        };
        assert_eq!(
            parse_state(&motor, br#"{"state":"Closing","current_pos":40}"#),
            Ok(PhysicalState::Closing)
        );
        assert!(
            parse_state(&GateConfig::default(), b"open").is_err(),
            "valeurs jamais présumées"
        );
    }

    #[test]
    fn confirmation_logic() {
        use PhysicalState::*;
        assert!(confirms(GateCommand::Open, Some(Closed), Open));
        assert!(confirms(GateCommand::Close, Some(Open), Closing));
        assert!(!confirms(GateCommand::Close, Some(Open), Open));
        assert!(confirms(GateCommand::Pedestrian, Some(Closed), Open));
        assert!(confirms(GateCommand::Stop, Some(Opening), Stopped));
        assert!(confirms(GateCommand::Pulse, Some(Closed), Open));
        assert!(confirms(GateCommand::Pulse, Some(Open), Closed));
        assert!(!confirms(GateCommand::Pulse, Some(Open), Open), "aucun changement");
        assert!(confirms(GateCommand::Pulse, None, Closed));
    }

    #[test]
    fn config_validation() {
        assert!(validate(&pulse()).is_empty());
        assert!(validate(&separate()).is_empty());
        let bad = GateConfig {
            command_topic: Some("garage/+/set".into()),
            pedestrian_topic: Some("portail/#".into()),
            state_values: StateValues {
                open: vec!["1".into()],
                closed: vec![" 1".into()],
                ..Default::default()
            },
            confirmation_timeout_seconds: 1,
            min_command_interval_ms: 100,
            qos: 2,
            ..GateConfig::default()
        };
        assert_eq!(validate(&bad).len(), 6);
    }

    #[test]
    fn states_agree_with_the_kind() {
        assert_eq!(state_text("garage_door", PhysicalState::Open), "ouverte");
        assert_eq!(state_text("gate", PhysicalState::Closed), "fermé");
        assert_eq!(serde_json::to_value(GateCommand::Pedestrian).unwrap(), "pedestrian");
    }
}
