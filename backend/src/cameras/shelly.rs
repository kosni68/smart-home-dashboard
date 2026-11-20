//! Réglages d'une caméra Shelly (composant `camera:0`) par RPC MQTT : vision
//! de nuit (mode, LED infrarouges, seuil et sensibilité de la bascule
//! jour/nuit) et sensibilité de la détection de mouvement.
//!
//! Lecture par `Camera.GetConfig`, écriture par `Camera.SetConfig`. Les objets
//! `night_vision` et `motion` sont renvoyés **complets** (valeurs actuelles
//! de la caméra, champs inconnus compris, avec les changements par-dessus) :
//! le résultat ne dépend pas de la fusion des sous-objets par la caméra. Les
//! valeurs sont relues après l'écriture.
//!
//! La caméra ne propose pas de réglage d'intensité des LED infrarouges, seulement
//! leur activation en mode nuit.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    error::{AppError, AppResult, FieldError, Validator},
    mqtt::rpc::RpcError,
    state::AppState,
};

/// Composant de la caméra (un seul sur la Shelly Camera).
const CAMERA_ID: u8 = 0;
/// Délai de réponse d'une requête RPC.
const RPC_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NightVisionMode {
    /// Bascule automatique selon la luminosité.
    Auto,
    /// Mode jour forcé (filtre infrarouge en place, LED éteintes).
    Day,
    /// Mode nuit forcé.
    Night,
}

impl NightVisionMode {
    fn label(self) -> &'static str {
        match self {
            Self::Auto => "automatique",
            Self::Day => "jour forcé",
            Self::Night => "nuit forcée",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MotionSensitivity {
    Low,
    Medium,
    High,
}

impl MotionSensitivity {
    fn label(self) -> &'static str {
        match self {
            Self::Low => "faible",
            Self::Medium => "moyenne",
            Self::High => "élevée",
        }
    }
}

/// Réglages pilotés ; `None` : non annoncé par la caméra (lecture) ou
/// inchangé (écriture).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CameraTuning {
    pub night_vision_mode: Option<NightVisionMode>,
    /// LED infrarouges allumées en mode nuit.
    pub ir_leds: Option<bool>,
    /// Luminosité ambiante de la bascule jour/nuit (0–100, mode automatique).
    pub light_threshold: Option<u8>,
    /// Sensibilité de la bascule jour/nuit (0 : la plus stable, 100 : la plus réactive).
    pub day_night_sensitivity: Option<u8>,
    pub motion_sensitivity: Option<MotionSensitivity>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CameraTuningView {
    pub prefix: String,
    pub settings: CameraTuning,
    /// Réglages absents ou non reconnus dans la réponse de la caméra.
    pub unsupported: Vec<&'static str>,
    /// La caméra demande un redémarrage pour appliquer les changements.
    pub restart_required: bool,
}

/// Chemin de chaque réglage dans la configuration de la caméra et libellé.
const FIELDS: [(&str, &str, &str); 5] = [
    ("night_vision", "mode", "mode de vision de nuit"),
    ("night_vision", "ir_leds", "LED infrarouges"),
    ("night_vision", "light_threshold", "seuil de luminosité jour/nuit"),
    ("night_vision", "sensitivity", "sensibilité de la bascule jour/nuit"),
    ("motion", "sensitivity", "sensibilité du mouvement"),
];

fn field<'a>(config: &'a Value, (object, key, _): (&str, &str, &str)) -> Option<&'a Value> {
    config.get(object)?.get(key)
}

fn percent(value: Option<&Value>) -> Option<u8> {
    let v = value?.as_f64()?;
    (0.0..=100.0).contains(&v).then(|| v.round() as u8)
}

fn variant<T: for<'de> Deserialize<'de>>(value: Option<&Value>) -> Option<T> {
    serde_json::from_value(value?.clone()).ok()
}

/// Réglages lus dans le résultat de `Camera.GetConfig`.
pub fn parse_config(config: &Value) -> (CameraTuning, Vec<&'static str>) {
    let tuning = CameraTuning {
        night_vision_mode: variant(field(config, FIELDS[0])),
        ir_leds: field(config, FIELDS[1]).and_then(Value::as_bool),
        light_threshold: percent(field(config, FIELDS[2])),
        day_night_sensitivity: percent(field(config, FIELDS[3])),
        motion_sensitivity: variant(field(config, FIELDS[4])),
    };
    let present = [
        tuning.night_vision_mode.is_some(),
        tuning.ir_leds.is_some(),
        tuning.light_threshold.is_some(),
        tuning.day_night_sensitivity.is_some(),
        tuning.motion_sensitivity.is_some(),
    ];
    let unsupported = FIELDS
        .iter()
        .zip(present)
        .filter(|(_, present)| !present)
        .map(|((_, _, label), _)| *label)
        .collect();
    (tuning, unsupported)
}

pub fn validate(changes: &CameraTuning) -> Vec<FieldError> {
    let mut v = Validator::new();
    for (name, value) in [
        ("light_threshold", changes.light_threshold),
        ("day_night_sensitivity", changes.day_night_sensitivity),
    ] {
        v.check(value.is_none_or(|x| x <= 100), name, "entre 0 et 100");
    }
    v.into_errors()
}

/// Changements qui diffèrent des réglages actuels de la caméra.
pub fn effective_changes(current: &Value, changes: &CameraTuning) -> CameraTuning {
    let (now, _) = parse_config(current);
    CameraTuning {
        night_vision_mode: changes.night_vision_mode.filter(|v| now.night_vision_mode != Some(*v)),
        ir_leds: changes.ir_leds.filter(|v| now.ir_leds != Some(*v)),
        light_threshold: changes.light_threshold.filter(|v| now.light_threshold != Some(*v)),
        day_night_sensitivity: changes
            .day_night_sensitivity
            .filter(|v| now.day_night_sensitivity != Some(*v)),
        motion_sensitivity: changes
            .motion_sensitivity
            .filter(|v| now.motion_sensitivity != Some(*v)),
    }
}

/// Configuration à envoyer par `Camera.SetConfig` : objets `night_vision` et
/// `motion` actuels complétés des changements, ou `None` si rien ne change.
pub fn config_patch(current: &Value, changes: &CameraTuning) -> Option<Value> {
    let changes = effective_changes(current, changes);
    let values = [
        changes.night_vision_mode.map(|m| json!(m)),
        changes.ir_leds.map(Value::from),
        changes.light_threshold.map(Value::from),
        changes.day_night_sensitivity.map(Value::from),
        changes.motion_sensitivity.map(|s| json!(s)),
    ];
    let mut patch = Map::new();
    for ((object, key, _), value) in FIELDS.iter().zip(values) {
        let Some(value) = value else { continue };
        let entry = patch.entry(*object).or_insert_with(|| {
            current
                .get(*object)
                .filter(|o| o.is_object())
                .cloned()
                .unwrap_or_else(|| json!({}))
        });
        entry[*key] = value;
    }
    (!patch.is_empty()).then_some(Value::Object(patch))
}

/// Description des changements pour le journal (« LED infrarouges éteintes »…).
pub fn describe(changes: &CameraTuning) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(m) = changes.night_vision_mode {
        out.push(format!("vision de nuit {}", m.label()));
    }
    if let Some(on) = changes.ir_leds {
        out.push(format!("LED infrarouges {}", if on { "allumées" } else { "éteintes" }));
    }
    if let Some(t) = changes.light_threshold {
        out.push(format!("seuil jour/nuit {t}"));
    }
    if let Some(s) = changes.day_night_sensitivity {
        out.push(format!("sensibilité jour/nuit {s}"));
    }
    if let Some(s) = changes.motion_sensitivity {
        out.push(format!("sensibilité du mouvement {}", s.label()));
    }
    out
}

fn rpc_error(err: RpcError) -> AppError {
    match err {
        RpcError::NotSent(e) => AppError::Unavailable(format!("requête non envoyée à la caméra : {e}")),
        RpcError::Timeout(s) => AppError::Unavailable(format!(
            "la caméra n'a pas répondu en {s} s : vérifiez le préfixe MQTT, sa connexion au broker et l'option « RPC over MQTT » de la caméra"
        )),
        RpcError::Device { code, message } => {
            AppError::BadRequest(format!("la caméra a refusé la requête : {message} (code {code})"))
        }
        RpcError::InvalidResponse(e) => AppError::Unavailable(format!("réponse de la caméra illisible : {e}")),
    }
}

async fn get_config(state: &AppState, prefix: &str) -> AppResult<Value> {
    let config = state
        .rpc
        .call(prefix, "Camera.GetConfig", json!({ "id": CAMERA_ID }), RPC_TIMEOUT)
        .await
        .map_err(rpc_error)?;
    if !config.is_object() {
        return Err(AppError::Unavailable(
            "réponse de la caméra illisible : configuration attendue".into(),
        ));
    }
    Ok(config)
}

fn view(prefix: &str, config: &Value, restart_required: bool) -> CameraTuningView {
    let (settings, unsupported) = parse_config(config);
    CameraTuningView {
        prefix: prefix.to_string(),
        settings,
        unsupported,
        restart_required,
    }
}

/// Réglages actuels de la caméra.
pub async fn read(state: &AppState, prefix: &str) -> AppResult<CameraTuningView> {
    let config = get_config(state, prefix).await?;
    Ok(view(prefix, &config, false))
}

/// Applique les changements puis relit les réglages ; renvoie aussi la
/// description des changements effectivement envoyés.
pub async fn apply(
    state: &AppState,
    prefix: &str,
    changes: &CameraTuning,
) -> AppResult<(CameraTuningView, Vec<String>)> {
    let errors = validate(changes);
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let current = get_config(state, prefix).await?;
    let Some(patch) = config_patch(&current, changes) else {
        return Ok((view(prefix, &current, false), Vec::new()));
    };
    let result = state
        .rpc
        .call(
            prefix,
            "Camera.SetConfig",
            json!({ "id": CAMERA_ID, "config": patch }),
            RPC_TIMEOUT,
        )
        .await
        .map_err(rpc_error)?;
    let restart_required = result.get("restart_required").and_then(Value::as_bool).unwrap_or(false);
    let updated = get_config(state, prefix).await?;
    let sent = describe(&effective_changes(&current, changes));
    Ok((view(prefix, &updated, restart_required), sent))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Value {
        json!({
            "id": 0,
            "name": "Chambre",
            "led": {"enable": true},
            "motion": {"sensitivity": "medium", "recording": {"enable": true}},
            "night_vision": {"mode": "auto", "ir_leds": true, "light_threshold": 50, "sensitivity": 50},
            "rtsp": {"enable": true}
        })
    }

    #[test]
    fn settings_are_read_from_the_camera_config() {
        let (tuning, unsupported) = parse_config(&config());
        assert_eq!(
            tuning,
            CameraTuning {
                night_vision_mode: Some(NightVisionMode::Auto),
                ir_leds: Some(true),
                light_threshold: Some(50),
                day_night_sensitivity: Some(50),
                motion_sensitivity: Some(MotionSensitivity::Medium),
            }
        );
        assert!(unsupported.is_empty());
    }

    #[test]
    fn missing_or_unknown_values_are_reported_as_unsupported() {
        let partial = json!({
            "motion": {"sensitivity": "extreme"},
            "night_vision": {"mode": "night", "light_threshold": 150}
        });
        let (tuning, unsupported) = parse_config(&partial);
        assert_eq!(tuning.night_vision_mode, Some(NightVisionMode::Night));
        assert_eq!(tuning.ir_leds, None);
        assert_eq!(tuning.light_threshold, None, "hors bornes");
        assert_eq!(tuning.motion_sensitivity, None, "valeur inconnue");
        assert_eq!(
            unsupported,
            [
                "LED infrarouges",
                "seuil de luminosité jour/nuit",
                "sensibilité de la bascule jour/nuit",
                "sensibilité du mouvement"
            ]
        );
    }

    #[test]
    fn patches_keep_the_other_fields_of_each_object() {
        let changes = CameraTuning {
            ir_leds: Some(false),
            motion_sensitivity: Some(MotionSensitivity::High),
            ..Default::default()
        };
        assert_eq!(
            config_patch(&config(), &changes),
            Some(json!({
                "night_vision": {"mode": "auto", "ir_leds": false, "light_threshold": 50, "sensitivity": 50},
                "motion": {"sensitivity": "high", "recording": {"enable": true}}
            }))
        );
    }

    #[test]
    fn unchanged_values_send_nothing() {
        let same = CameraTuning {
            night_vision_mode: Some(NightVisionMode::Auto),
            light_threshold: Some(50),
            motion_sensitivity: Some(MotionSensitivity::Medium),
            ..Default::default()
        };
        assert_eq!(config_patch(&config(), &same), None);
        assert_eq!(config_patch(&config(), &CameraTuning::default()), None);
        let only_threshold = CameraTuning {
            light_threshold: Some(20),
            ..same
        };
        assert_eq!(
            config_patch(&config(), &only_threshold),
            Some(json!({"night_vision": {"mode": "auto", "ir_leds": true, "light_threshold": 20, "sensitivity": 50}})),
            "seul l'objet modifié est envoyé"
        );
    }

    #[test]
    fn objects_missing_from_the_camera_are_created() {
        let changes = CameraTuning {
            night_vision_mode: Some(NightVisionMode::Night),
            ..Default::default()
        };
        assert_eq!(
            config_patch(&json!({"id": 0}), &changes),
            Some(json!({"night_vision": {"mode": "night"}}))
        );
    }

    #[test]
    fn percentages_are_bounded() {
        let errors = validate(&CameraTuning {
            light_threshold: Some(101),
            day_night_sensitivity: Some(100),
            ..Default::default()
        });
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].field, "light_threshold");
    }

    #[test]
    fn changes_are_described_in_french() {
        let changes = CameraTuning {
            night_vision_mode: Some(NightVisionMode::Day),
            ir_leds: Some(false),
            light_threshold: Some(30),
            day_night_sensitivity: Some(70),
            motion_sensitivity: Some(MotionSensitivity::Low),
        };
        assert_eq!(
            describe(&changes),
            [
                "vision de nuit jour forcé",
                "LED infrarouges éteintes",
                "seuil jour/nuit 30",
                "sensibilité jour/nuit 70",
                "sensibilité du mouvement faible"
            ]
        );
    }

    #[test]
    fn requests_are_parsed_with_unknown_fields_rejected_by_type() {
        let changes: CameraTuning =
            serde_json::from_value(json!({"night_vision_mode": "night", "motion_sensitivity": "low"})).unwrap();
        assert_eq!(changes.ir_leds, None);
        assert!(serde_json::from_value::<CameraTuning>(json!({"night_vision_mode": "dusk"})).is_err());
    }
}
