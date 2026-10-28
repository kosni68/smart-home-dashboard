//! Décodage configurable des payloads MQTT.
//!
//! Formats pris en charge (champ `format` du décodeur) :
//! - `number` : le payload est un nombre seul (`21.7`) ;
//! - `json` : un ou plusieurs champs extraits par chemin (`params.temperature:0.tC`) ;
//! - `auto` : détection **stricte** — un nombre seul n'est accepté que si un type
//!   de mesure est configuré, et seules des clés JSON non ambiguës sont
//!   reconnues (`temperature`, `humidity`, `tC`, `rh`, formats Shelly Gen2/Gen3,
//!   dont l'alarme du détecteur de fumée `smoke:0.alarm`) ; le statut publié
//!   sur `<préfixe>/status/<composant>` est rattaché à son composant d'après
//!   le topic (`status/smoke:0` et `status/flood:0` ont le même contenu) ;
//! - `ignore` : messages visibles en diagnostic uniquement.
//!
//! Un message dont l'interprétation est ambiguë ne produit aucune mesure.

use chrono::{DateTime, Duration, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::kinds::{normalize_unit, validate_kind_name, validate_value};
use crate::error::FieldError;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "format", rename_all = "snake_case")]
pub enum DecoderConfig {
    Auto {
        #[serde(default)]
        kind: Option<String>,
    },
    Number {
        kind: String,
        #[serde(default)]
        unit: Option<String>,
        #[serde(default)]
        scale: Option<f64>,
        #[serde(default)]
        offset: Option<f64>,
        #[serde(default)]
        min: Option<f64>,
        #[serde(default)]
        max: Option<f64>,
    },
    Json {
        fields: Vec<FieldMapping>,
        #[serde(default)]
        timestamp_path: Option<String>,
    },
    Ignore,
}

impl DecoderConfig {
    pub fn format_name(&self) -> &'static str {
        match self {
            Self::Auto { .. } => "auto",
            Self::Number { .. } => "number",
            Self::Json { .. } => "json",
            Self::Ignore => "ignore",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FieldMapping {
    /// Chemin à points ; les segments numériques indexent les tableaux.
    pub path: String,
    pub kind: String,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub scale: Option<f64>,
    #[serde(default)]
    pub offset: Option<f64>,
    /// Bornes de plausibilité exprimées dans l'unité canonique.
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    /// Un champ optionnel absent n'est pas une erreur.
    #[serde(default)]
    pub optional: bool,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PayloadKind {
    Empty,
    Number,
    Json,
    Text,
    Binary,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DecodedValue {
    pub kind: String,
    pub value: f64,
    pub unit: String,
    pub source_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct DecodeOutcome {
    pub values: Vec<DecodedValue>,
    pub payload_timestamp: Option<DateTime<Utc>>,
    pub warnings: Vec<String>,
    /// Renseigné lorsque le message est volontairement ignoré (pas une erreur).
    pub ignored_reason: Option<String>,
}

impl DecodeOutcome {
    fn ignored(reason: impl Into<String>) -> Self {
        Self {
            ignored_reason: Some(reason.into()),
            ..Self::default()
        }
    }

    fn values(values: Vec<DecodedValue>) -> Self {
        Self {
            values,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct DecodeError(pub String);

fn err(message: impl Into<String>) -> DecodeError {
    DecodeError(message.into())
}

/// Clés reconnues par le mode `auto`, par type de mesure.
const AUTO_RULES: &[(&str, &[&str])] = &[
    (
        "temperature",
        &["temperature", "tC", "params.temperature:0.tC", "temperature:0.tC"],
    ),
    ("humidity", &["humidity", "rh", "params.humidity:0.rh", "humidity:0.rh"]),
    (
        "battery",
        &[
            "battery",
            "battery.percent",
            "params.devicepower:0.battery.percent",
            "devicepower:0.battery.percent",
        ],
    ),
];

/// États binaires reconnus par le mode `auto` (`true` → 1, `false` → 0).
const AUTO_STATE_RULES: &[(&str, &[&str])] = &[("smoke", &["params.smoke:0.alarm", "smoke:0.alarm"])];

const AUTO_TIMESTAMP_PATHS: &[&str] = &["params.ts", "ts", "timestamp", "time"];

/// Décode un message ; le topic ne sert qu'au mode `auto` (statuts Shelly).
pub fn decode(config: &DecoderConfig, topic: &str, payload: &[u8]) -> Result<DecodeOutcome, DecodeError> {
    match config {
        DecoderConfig::Ignore => Ok(DecodeOutcome::ignored("liaison configurée pour ignorer les messages")),
        DecoderConfig::Number {
            kind,
            unit,
            scale,
            offset,
            min,
            max,
        } => {
            let text = std::str::from_utf8(payload)
                .map_err(|_| err("payload non UTF-8"))?
                .trim();
            let raw = parse_plain_number(text)
                .ok_or_else(|| err(format!("payload non numérique : « {} »", preview(text, 60))))?;
            let value = transform(kind, raw, unit.as_deref(), *scale, *offset, *min, *max, None)?;
            Ok(DecodeOutcome::values(vec![value]))
        }
        DecoderConfig::Json { fields, timestamp_path } => decode_json(fields, timestamp_path.as_deref(), payload),
        DecoderConfig::Auto { kind } => decode_auto(kind.as_deref(), topic, payload),
    }
}

/// Composant d'un statut Shelly Gen2/Gen3 : `<préfixe>/status/smoke:0` → `smoke:0`.
fn shelly_status_component(topic: &str) -> Option<&str> {
    let (head, component) = topic.rsplit_once('/')?;
    let (name, id) = component.split_once(':')?;
    let status = head == "status" || head.ends_with("/status");
    (status && !name.is_empty() && !id.is_empty() && id.chars().all(|c| c.is_ascii_digit())).then_some(component)
}

fn state_value(value: &Value) -> Option<f64> {
    value.as_bool().map(f64::from)
}

fn decode_json(
    fields: &[FieldMapping],
    timestamp_path: Option<&str>,
    payload: &[u8],
) -> Result<DecodeOutcome, DecodeError> {
    let json: Value = serde_json::from_slice(payload).map_err(|e| err(format!("JSON invalide : {e}")))?;
    let mut values = Vec::new();
    let mut problems = Vec::new();
    for field in fields {
        match lookup_path(&json, &field.path) {
            None | Some(Value::Null) => {
                if !field.optional {
                    problems.push(format!("champ « {} » absent", field.path));
                }
            }
            Some(raw) => match value_as_f64(raw) {
                None => problems.push(format!("champ « {} » non numérique", field.path)),
                Some(raw) => match transform(
                    &field.kind,
                    raw,
                    field.unit.as_deref(),
                    field.scale,
                    field.offset,
                    field.min,
                    field.max,
                    Some(&field.path),
                ) {
                    Ok(v) => values.push(v),
                    Err(e) => problems.push(format!("champ « {} » : {}", field.path, e.0)),
                },
            },
        }
    }
    let payload_timestamp = timestamp_path
        .and_then(|p| lookup_path(&json, p))
        .and_then(parse_timestamp);
    let mut warnings = Vec::new();
    if timestamp_path.is_some() && payload_timestamp.is_none() {
        warnings.push("horodatage absent ou illisible : heure de réception utilisée".to_string());
    }
    if values.is_empty() {
        if problems.is_empty() {
            return Ok(DecodeOutcome::ignored("aucun des champs (optionnels) n'est présent"));
        }
        return Err(err(problems.join(" ; ")));
    }
    warnings.extend(problems);
    Ok(DecodeOutcome {
        values,
        payload_timestamp,
        warnings,
        ignored_reason: None,
    })
}

fn decode_auto(kind: Option<&str>, topic: &str, payload: &[u8]) -> Result<DecodeOutcome, DecodeError> {
    let Ok(text) = std::str::from_utf8(payload) else {
        return Ok(DecodeOutcome::ignored("payload binaire non interprétable"));
    };
    let text = text.trim();
    if text.is_empty() {
        return Ok(DecodeOutcome::ignored("payload vide"));
    }
    if let Some(raw) = parse_plain_number(text) {
        return match kind {
            Some(kind) => Ok(DecodeOutcome::values(vec![transform(
                kind, raw, None, None, None, None, None, None,
            )?])),
            None => Ok(DecodeOutcome::ignored(
                "nombre seul sans type de mesure configuré : interprétation ambiguë, aucune mesure enregistrée",
            )),
        };
    }
    let Ok(json) = serde_json::from_str::<Value>(text) else {
        return Ok(DecodeOutcome::ignored("texte non interprétable automatiquement"));
    };
    let Value::Object(mut map) = json else {
        return Ok(DecodeOutcome::ignored(
            "valeur JSON non numérique (booléen, texte ou tableau)",
        ));
    };
    // Statut d'un composant (`…/status/smoke:0`) : également lisible sous son
    // nom, comme dans les notifications `events/rpc`.
    if let Some(component) = shelly_status_component(topic).filter(|c| !map.contains_key(*c)) {
        let status = Value::Object(map.clone());
        map.insert(component.to_string(), status);
    }
    let json = Value::Object(map);

    let mut values = Vec::new();
    let mut problems = Vec::new();
    type Extract = fn(&Value) -> Option<f64>;
    let numeric = AUTO_RULES.iter().map(|rule| (rule, Value::as_f64 as Extract));
    let states = AUTO_STATE_RULES.iter().map(|rule| (rule, state_value as Extract));
    for (&(kind, paths), extract) in numeric.chain(states) {
        let found: Vec<(&str, f64)> = paths
            .iter()
            .filter_map(|p| lookup_path(&json, p).and_then(extract).map(|x| (*p, x)))
            .collect();
        let Some(&(path, first)) = found.first() else { continue };
        if found.iter().any(|(_, x)| (x - first).abs() > 1e-9) {
            let detail: Vec<String> = found.iter().map(|(p, x)| format!("{p}={x}")).collect();
            problems.push(format!(
                "{kind} : valeurs contradictoires ({}), mesure ambiguë ignorée",
                detail.join(", ")
            ));
            continue;
        }
        match transform(kind, first, None, None, None, None, None, Some(path)) {
            Ok(v) => values.push(v),
            Err(e) => problems.push(format!("{kind} : {}", e.0)),
        }
    }
    let payload_timestamp = AUTO_TIMESTAMP_PATHS
        .iter()
        .find_map(|p| lookup_path(&json, p).and_then(parse_timestamp));
    if values.is_empty() {
        if problems.is_empty() {
            return Ok(DecodeOutcome::ignored(
                "aucun champ reconnu (temperature, humidity, tC, rh...) : configurez un décodage JSON explicite",
            ));
        }
        return Err(err(problems.join(" ; ")));
    }
    Ok(DecodeOutcome {
        values,
        payload_timestamp,
        warnings: problems,
        ignored_reason: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn transform(
    kind: &str,
    raw: f64,
    unit: Option<&str>,
    scale: Option<f64>,
    offset: Option<f64>,
    min: Option<f64>,
    max: Option<f64>,
    path: Option<&str>,
) -> Result<DecodedValue, DecodeError> {
    let scaled = raw * scale.unwrap_or(1.0) + offset.unwrap_or(0.0);
    let (value, unit) = normalize_unit(kind, scaled, unit).map_err(DecodeError)?;
    validate_value(kind, value, min, max).map_err(DecodeError)?;
    Ok(DecodedValue {
        kind: kind.to_string(),
        value,
        unit,
        source_path: path.map(str::to_string),
    })
}

/// Nombre décimal simple (point décimal) et fini.
pub fn parse_plain_number(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.is_empty()
        || !text
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))
    {
        return None;
    }
    text.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn value_as_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => parse_plain_number(s),
        _ => None,
    }
}

/// Parcourt un chemin à points dans un document JSON.
pub fn lookup_path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    if path.is_empty() {
        return None;
    }
    path.split('.').try_fold(value, |current, segment| match current {
        Value::Object(map) => map.get(segment),
        Value::Array(items) => segment.parse::<usize>().ok().and_then(|i| items.get(i)),
        _ => None,
    })
}

/// Horodatage : époque en secondes ou millisecondes, ou chaîne RFC 3339.
pub fn parse_timestamp(value: &Value) -> Option<DateTime<Utc>> {
    match value {
        Value::Number(n) => {
            let x = n.as_f64()?;
            let seconds = if x > 1e12 {
                x / 1000.0
            } else if x > 1e9 {
                x
            } else {
                return None;
            };
            let secs = seconds.trunc() as i64;
            let nanos = ((seconds.fract()) * 1e9).round().clamp(0.0, 999_999_999.0) as u32;
            Utc.timestamp_opt(secs, nanos).single()
        }
        Value::String(s) => DateTime::parse_from_rfc3339(s.trim())
            .ok()
            .map(|d| d.with_timezone(&Utc)),
        _ => None,
    }
}

pub fn classify_payload(payload: &[u8]) -> PayloadKind {
    if payload.is_empty() {
        return PayloadKind::Empty;
    }
    match std::str::from_utf8(payload) {
        Err(_) => PayloadKind::Binary,
        Ok(text) => {
            let text = text.trim();
            if text.is_empty() {
                PayloadKind::Empty
            } else if parse_plain_number(text).is_some() {
                PayloadKind::Number
            } else if serde_json::from_str::<Value>(text).is_ok() {
                PayloadKind::Json
            } else {
                PayloadKind::Text
            }
        }
    }
}

/// Origine de l'horodatage d'une mesure.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TsSource {
    /// Horodatage présent dans le message.
    Payload,
    /// Heure de réception par le backend.
    Reception,
    /// Message retenu (retained) sans horodatage : date réelle inconnue.
    RetainedUndated,
}

impl TsSource {
    /// Une valeur retenue non datée n'est pas historisée (date inconnue).
    pub fn persistable(self) -> bool {
        !matches!(self, Self::RetainedUndated)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTimestamp {
    pub ts: DateTime<Utc>,
    pub source: TsSource,
    pub warning: Option<String>,
}

pub fn resolve_timestamp(
    payload_ts: Option<DateTime<Utc>>,
    received_at: DateTime<Utc>,
    retained: bool,
) -> ResolvedTimestamp {
    let fallback = if retained {
        TsSource::RetainedUndated
    } else {
        TsSource::Reception
    };
    match payload_ts {
        Some(ts) if ts > received_at + Duration::minutes(5) => ResolvedTimestamp {
            ts: received_at,
            source: fallback,
            warning: Some("horodatage du message dans le futur : heure de réception utilisée".into()),
        },
        Some(ts) if ts < received_at - Duration::days(365) => ResolvedTimestamp {
            ts: received_at,
            source: fallback,
            warning: Some("horodatage du message trop ancien : heure de réception utilisée".into()),
        },
        Some(ts) => ResolvedTimestamp {
            ts,
            source: TsSource::Payload,
            warning: None,
        },
        None => ResolvedTimestamp {
            ts: received_at,
            source: fallback,
            warning: None,
        },
    }
}

/// Valide la configuration d'un décodeur.
pub fn validate_config(config: &DecoderConfig) -> Vec<FieldError> {
    let mut errors = Vec::new();
    #[allow(clippy::too_many_arguments)]
    fn check_transform(
        errors: &mut Vec<FieldError>,
        prefix: &str,
        kind: &str,
        unit: Option<&str>,
        scale: Option<f64>,
        offset: Option<f64>,
        min: Option<f64>,
        max: Option<f64>,
    ) {
        if let Err(e) = validate_kind_name(kind) {
            errors.push(FieldError::new(format!("{prefix}kind"), e));
        } else if let Err(e) = normalize_unit(kind, 1.0, unit) {
            errors.push(FieldError::new(format!("{prefix}unit"), e));
        }
        if let Some(s) = scale {
            if !s.is_finite() || s == 0.0 {
                errors.push(FieldError::new(
                    format!("{prefix}scale"),
                    "facteur fini et non nul attendu",
                ));
            }
        }
        if let Some(o) = offset {
            if !o.is_finite() {
                errors.push(FieldError::new(format!("{prefix}offset"), "décalage fini attendu"));
            }
        }
        if let (Some(lo), Some(hi)) = (min, max) {
            if lo >= hi {
                errors.push(FieldError::new(
                    format!("{prefix}min"),
                    "le minimum doit être inférieur au maximum",
                ));
            }
        }
    }
    match config {
        DecoderConfig::Ignore => {}
        DecoderConfig::Auto { kind } => {
            if let Some(kind) = kind {
                check_transform(&mut errors, "decoder.", kind, None, None, None, None, None);
            }
        }
        DecoderConfig::Number {
            kind,
            unit,
            scale,
            offset,
            min,
            max,
        } => {
            check_transform(
                &mut errors,
                "decoder.",
                kind,
                unit.as_deref(),
                *scale,
                *offset,
                *min,
                *max,
            );
        }
        DecoderConfig::Json { fields, timestamp_path } => {
            if fields.is_empty() || fields.len() > 16 {
                errors.push(FieldError::new("decoder.fields", "entre 1 et 16 champs"));
            }
            let mut kinds = std::collections::HashSet::new();
            for (i, f) in fields.iter().enumerate() {
                let prefix = format!("decoder.fields.{i}.");
                if f.path.trim().is_empty() || f.path.len() > 200 {
                    errors.push(FieldError::new(
                        format!("{prefix}path"),
                        "chemin obligatoire (200 caractères max.)",
                    ));
                }
                if !kinds.insert(f.kind.clone()) {
                    errors.push(FieldError::new(
                        format!("{prefix}kind"),
                        "chaque type de mesure ne peut apparaître qu'une fois",
                    ));
                }
                check_transform(
                    &mut errors,
                    &prefix,
                    &f.kind,
                    f.unit.as_deref(),
                    f.scale,
                    f.offset,
                    f.min,
                    f.max,
                );
            }
            if let Some(p) = timestamp_path {
                if p.trim().is_empty() || p.len() > 200 {
                    errors.push(FieldError::new("decoder.timestamp_path", "chemin invalide"));
                }
            }
        }
    }
    errors
}

/// Champ numérique repéré dans un payload JSON (aide à la configuration).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FieldSuggestion {
    pub path: String,
    pub value: f64,
    pub suggested_kind: Option<String>,
}

pub fn suggest_fields(payload: &[u8]) -> Vec<FieldSuggestion> {
    let Ok(json) = serde_json::from_slice::<Value>(payload) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    collect_numeric(&json, String::new(), 0, &mut out);
    out
}

fn collect_numeric(value: &Value, path: String, depth: usize, out: &mut Vec<FieldSuggestion>) {
    if depth > 6 || out.len() >= 40 {
        return;
    }
    match value {
        Value::Number(n) if !path.is_empty() => {
            if let Some(x) = n.as_f64() {
                let suggested_kind = suggest_kind(&path).map(str::to_string);
                out.push(FieldSuggestion {
                    path,
                    value: x,
                    suggested_kind,
                });
            }
        }
        Value::Object(map) => {
            for (key, child) in map {
                let child_path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                collect_numeric(child, child_path, depth + 1, out);
            }
        }
        Value::Array(items) => {
            for (i, child) in items.iter().enumerate().take(10) {
                let child_path = if path.is_empty() {
                    i.to_string()
                } else {
                    format!("{path}.{i}")
                };
                collect_numeric(child, child_path, depth + 1, out);
            }
        }
        _ => {}
    }
}

/// Type de mesure suggéré d'après le dernier segment d'un chemin ou d'un topic.
pub fn suggest_kind(path: &str) -> Option<&'static str> {
    let last = path.rsplit('.').next().unwrap_or(path).to_lowercase();
    match last.as_str() {
        "temperature" | "temp" | "tc" => Some("temperature"),
        "humidity" | "rh" | "hum" => Some("humidity"),
        "percent" if path.to_lowercase().contains("battery") => Some("battery"),
        "battery" => Some("battery"),
        "pressure" => Some("pressure"),
        "illuminance" | "lux" => Some("illuminance"),
        "co2" => Some("co2"),
        "voltage" => Some("voltage"),
        "current" => Some("current"),
        "power" | "apower" => Some("power"),
        "position" | "current_pos" | "pos" => Some("position"),
        _ => None,
    }
}

pub fn preview(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut s: String = text.chars().take(max_chars).collect();
        s.push('…');
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn auto(kind: Option<&str>) -> DecoderConfig {
        DecoderConfig::Auto {
            kind: kind.map(str::to_string),
        }
    }

    #[test]
    fn number_mode_parses_plain_values() {
        let cfg = DecoderConfig::Number {
            kind: "temperature".into(),
            unit: None,
            scale: None,
            offset: None,
            min: None,
            max: None,
        };
        let out = decode(&cfg, "", b" 21.7\n").unwrap();
        assert_eq!(out.values.len(), 1);
        assert_eq!(out.values[0].value, 21.7);
        assert_eq!(out.values[0].unit, "°C");
    }

    #[test]
    fn number_mode_rejects_non_numeric_payloads() {
        let cfg = DecoderConfig::Number {
            kind: "temperature".into(),
            unit: None,
            scale: None,
            offset: None,
            min: None,
            max: None,
        };
        assert!(decode(&cfg, "", br#"{"temperature":21.7}"#).is_err());
        assert!(decode(&cfg, "", b"NaN").is_err());
        assert!(decode(&cfg, "", b"21,7").is_err());
    }

    #[test]
    fn number_mode_applies_scale_and_unit() {
        let cfg = DecoderConfig::Number {
            kind: "power".into(),
            unit: Some("kW".into()),
            scale: Some(0.001),
            offset: None,
            min: None,
            max: None,
        };
        let out = decode(&cfg, "", b"2500").unwrap();
        assert!((out.values[0].value - 2500.0).abs() < 1e-9);
        assert_eq!(out.values[0].unit, "W");
    }

    #[test]
    fn json_mode_extracts_multiple_fields() {
        let cfg = DecoderConfig::Json {
            fields: vec![
                FieldMapping {
                    path: "temperature".into(),
                    kind: "temperature".into(),
                    unit: None,
                    scale: None,
                    offset: None,
                    min: None,
                    max: None,
                    optional: false,
                },
                FieldMapping {
                    path: "humidity".into(),
                    kind: "humidity".into(),
                    unit: None,
                    scale: None,
                    offset: None,
                    min: None,
                    max: None,
                    optional: false,
                },
            ],
            timestamp_path: None,
        };
        let out = decode(&cfg, "", br#"{"temperature":21.7,"humidity":48}"#).unwrap();
        assert_eq!(out.values.len(), 2);
        assert_eq!(out.values[1].kind, "humidity");
        assert_eq!(out.values[1].value, 48.0);
    }

    #[test]
    fn json_mode_reports_missing_fields() {
        let cfg = DecoderConfig::Json {
            fields: vec![FieldMapping {
                path: "params.temperature:0.tC".into(),
                kind: "temperature".into(),
                unit: None,
                scale: None,
                offset: None,
                min: None,
                max: None,
                optional: false,
            }],
            timestamp_path: None,
        };
        let e = decode(&cfg, "", br#"{"params":{}}"#).unwrap_err();
        assert!(e.0.contains("absent"));
        assert!(decode(&cfg, "", b"pas du json").is_err());
    }

    #[test]
    fn json_mode_partial_success_produces_warnings() {
        let cfg = DecoderConfig::Json {
            fields: vec![
                FieldMapping {
                    path: "t".into(),
                    kind: "temperature".into(),
                    unit: None,
                    scale: None,
                    offset: None,
                    min: None,
                    max: None,
                    optional: false,
                },
                FieldMapping {
                    path: "h".into(),
                    kind: "humidity".into(),
                    unit: None,
                    scale: None,
                    offset: None,
                    min: None,
                    max: None,
                    optional: false,
                },
            ],
            timestamp_path: None,
        };
        let out = decode(&cfg, "", br#"{"t":20.5}"#).unwrap();
        assert_eq!(out.values.len(), 1);
        assert_eq!(out.warnings.len(), 1);
    }

    #[test]
    fn json_mode_reads_timestamp() {
        let cfg = DecoderConfig::Json {
            fields: vec![FieldMapping {
                path: "v".into(),
                kind: "temperature".into(),
                unit: None,
                scale: None,
                offset: None,
                min: None,
                max: None,
                optional: false,
            }],
            timestamp_path: Some("ts".into()),
        };
        let out = decode(&cfg, "", br#"{"v":19.0,"ts":1761555600}"#).unwrap();
        assert_eq!(out.payload_timestamp.unwrap().timestamp(), 1_761_555_600);
    }

    #[test]
    fn auto_mode_refuses_ambiguous_bare_numbers() {
        let out = decode(&auto(None), "", b"21.7").unwrap();
        assert!(out.values.is_empty());
        assert!(out.ignored_reason.unwrap().contains("ambiguë"));
        let out = decode(&auto(Some("temperature")), "", b"21.7").unwrap();
        assert_eq!(out.values[0].value, 21.7);
    }

    #[test]
    fn auto_mode_reads_generic_json() {
        let out = decode(&auto(None), "", br#"{"temperature":21.7,"humidity":48}"#).unwrap();
        let kinds: Vec<&str> = out.values.iter().map(|v| v.kind.as_str()).collect();
        assert_eq!(kinds, vec!["temperature", "humidity"]);
    }

    #[test]
    fn auto_mode_reads_shelly_component_status() {
        let out = decode(
            &auto(None),
            "ShellyHTG3/salon/status/temperature:0",
            br#"{"id":0,"tC":21.6,"tF":70.9}"#,
        )
        .unwrap();
        assert_eq!(out.values.len(), 1);
        assert_eq!(out.values[0].kind, "temperature");
        assert_eq!(out.values[0].value, 21.6);
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        let out = decode(&auto(None), "", br#"{"id":0,"rh":52.3}"#).unwrap();
        assert_eq!(out.values[0].kind, "humidity");
    }

    #[test]
    fn auto_mode_reads_shelly_smoke_alarm() {
        let status = br#"{"id":0,"alarm":true,"mute":false}"#;
        let out = decode(&auto(None), "detecteurs/cuisine/status/smoke:0", status).unwrap();
        assert_eq!(out.values.len(), 1);
        assert_eq!((out.values[0].kind.as_str(), out.values[0].value), ("smoke", 1.0));
        assert_eq!(out.values[0].unit, "");
        // Même contenu pour un détecteur de fuite d'eau : le topic tranche.
        let out = decode(&auto(None), "detecteurs/cave/status/flood:0", status).unwrap();
        assert!(out.values.is_empty());
        let out = decode(&auto(None), "", status).unwrap();
        assert!(out.values.is_empty(), "composant inconnu sans topic");

        let notification = json!({
            "src": "shellyplussmoke-441793cc9d30", "dst": "detecteurs/cuisine/events", "method": "NotifyStatus",
            "params": {"ts": 1761555600.5, "smoke:0": {"id": 0, "alarm": false}}
        });
        let out = decode(
            &auto(None),
            "detecteurs/cuisine/events/rpc",
            notification.to_string().as_bytes(),
        )
        .unwrap();
        assert_eq!((out.values[0].kind.as_str(), out.values[0].value), ("smoke", 0.0));
        assert_eq!(out.payload_timestamp.unwrap().timestamp(), 1_761_555_600);
        // Notification de mise en sourdine seule : pas d'état d'alarme.
        let muted = br#"{"method":"NotifyStatus","params":{"smoke:0":{"id":0,"mute":true}}}"#;
        assert!(
            decode(&auto(None), "detecteurs/cuisine/events/rpc", muted)
                .unwrap()
                .values
                .is_empty()
        );
    }

    #[test]
    fn auto_mode_reads_shelly_rpc_notifications() {
        let payload = json!({
            "src": "shellyhtg3-abc", "dst": "ShellyHTG3/salon/events", "method": "NotifyFullStatus",
            "params": {
                "ts": 1761555600.12,
                "temperature:0": {"id": 0, "tC": 20.4, "tF": 68.7},
                "humidity:0": {"id": 0, "rh": 55.1},
                "devicepower:0": {"id": 0, "battery": {"V": 5.9, "percent": 96}}
            }
        });
        let out = decode(&auto(None), "", payload.to_string().as_bytes()).unwrap();
        assert_eq!(out.values.len(), 3);
        assert_eq!(out.payload_timestamp.unwrap().timestamp(), 1_761_555_600);
    }

    #[test]
    fn auto_mode_rejects_contradictory_values() {
        let err = decode(&auto(None), "", br#"{"temperature":21.0,"tC":25.0}"#).unwrap_err();
        assert!(err.0.contains("contradictoires"));
    }

    #[test]
    fn auto_mode_ignores_unknown_shapes() {
        for payload in [&b"true"[..], b"online", br#"{"foo":1}"#, b"", br#"[1,2]"#] {
            let out = decode(&auto(None), "", payload).unwrap();
            assert!(out.values.is_empty());
            assert!(out.ignored_reason.is_some());
        }
    }

    #[test]
    fn auto_mode_flags_out_of_range_values() {
        assert!(decode(&auto(None), "", br#"{"temperature":500}"#).is_err());
    }

    #[test]
    fn decoder_config_serde_format() {
        let cfg: DecoderConfig = serde_json::from_value(json!({"format": "auto"})).unwrap();
        assert_eq!(cfg, DecoderConfig::Auto { kind: None });
        let cfg: DecoderConfig = serde_json::from_value(json!({"format": "ignore"})).unwrap();
        assert_eq!(cfg, DecoderConfig::Ignore);
        assert!(serde_json::from_value::<DecoderConfig>(json!({"format": "xml"})).is_err());
    }

    #[test]
    fn config_validation() {
        let bad = DecoderConfig::Json {
            fields: vec![
                FieldMapping {
                    path: "a".into(),
                    kind: "temperature".into(),
                    unit: Some("kW".into()),
                    scale: Some(0.0),
                    offset: None,
                    min: Some(5.0),
                    max: Some(1.0),
                    optional: false,
                },
                FieldMapping {
                    path: "".into(),
                    kind: "temperature".into(),
                    unit: None,
                    scale: None,
                    offset: None,
                    min: None,
                    max: None,
                    optional: false,
                },
            ],
            timestamp_path: None,
        };
        let errors = validate_config(&bad);
        assert!(errors.len() >= 4, "{errors:?}");
        assert!(validate_config(&auto(Some("temperature"))).is_empty());
    }

    #[test]
    fn timestamps() {
        let received = Utc.with_ymd_and_hms(2026, 10, 27, 12, 0, 0).unwrap();
        let r = resolve_timestamp(None, received, false);
        assert_eq!((r.ts, r.source), (received, TsSource::Reception));
        let r = resolve_timestamp(None, received, true);
        assert_eq!(r.source, TsSource::RetainedUndated);
        assert!(!r.source.persistable());
        let past = received - Duration::minutes(10);
        let r = resolve_timestamp(Some(past), received, true);
        assert_eq!((r.ts, r.source), (past, TsSource::Payload));
        let future = received + Duration::hours(1);
        let r = resolve_timestamp(Some(future), received, false);
        assert_eq!(r.ts, received);
        assert!(r.warning.is_some());
        assert_eq!(
            parse_timestamp(&json!(1761555600000u64)).unwrap().timestamp(),
            1_761_555_600
        );
        assert_eq!(parse_timestamp(&json!("2026-10-27T12:00:00Z")).unwrap(), received);
        assert!(parse_timestamp(&json!(42)).is_none());
    }

    #[test]
    fn payload_classification() {
        assert_eq!(classify_payload(b""), PayloadKind::Empty);
        assert_eq!(classify_payload(b"21.7"), PayloadKind::Number);
        assert_eq!(classify_payload(br#"{"a":1}"#), PayloadKind::Json);
        assert_eq!(classify_payload(b"online"), PayloadKind::Text);
        assert_eq!(classify_payload(&[0xff, 0xfe, 0x00]), PayloadKind::Binary);
    }

    #[test]
    fn field_suggestions() {
        let s = suggest_fields(br#"{"params":{"temperature:0":{"tC":20.1},"humidity:0":{"rh":50}},"id":1}"#);
        let tc = s.iter().find(|f| f.path == "params.temperature:0.tC").unwrap();
        assert_eq!(tc.suggested_kind.as_deref(), Some("temperature"));
        assert!(s.iter().any(|f| f.path == "id" && f.suggested_kind.is_none()));
    }
}
