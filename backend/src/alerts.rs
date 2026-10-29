//! Alertes : règles configurables, évaluation périodique, temporisation,
//! déduplication, résolution automatique, acquittement et notifications.
//!
//! Une alerte active est unique par clé de déduplication (index partiel en
//! base) : une condition persistante ne génère donc qu'une seule
//! notification, éventuellement répétée selon `renotify_after_seconds`.
//!
//! Les règles à seuil acceptent une hystérésis : une alerte active ne se
//! résout qu'une fois la valeur revenue au-delà du seuil augmenté de cette
//! marge, ce qui évite les alternances déclenchement/résolution autour du seuil.
//!
//! L'alarme de fumée (`smoke_alarm`) suit le dernier état rapporté par le
//! détecteur, quelle que soit son ancienneté : seul un retour explicite à la
//! normale la résout, pas le silence du détecteur.
//!
//! La fenêtre ouverte probable (`window_open`, seuil : chute de température
//! en °C) s'appuie sur l'historique récent des températures tenu par
//! l'évaluateur ([`crate::comfort::window`]) ; elle se résout à la fermeture.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    cameras::{CameraState, CameraStatus, GatewayStatus},
    comfort::window::{self, TemperatureHistory, WindowInputs},
    error::{AppError, AppResult, Validator},
    events::{Category, NewEvent, Page, Severity},
    hub::Hub,
    mqtt::{MqttState, MqttStatus},
    sensors::{
        SensorHealth, SensorView,
        kinds::{kind_info, validate_kind_name},
    },
    settings::NotificationSettings,
    state::AppState,
    storage::{describe_db_error, persister::PersistStatsView},
};

pub const ALERT_KINDS: [&str; 11] = [
    "sensor_stale",
    "temperature_low",
    "temperature_high",
    "measurement_low",
    "measurement_high",
    "smoke_alarm",
    "window_open",
    "camera_down",
    "mqtt_down",
    "storage_error",
    "service_anomaly",
];
pub const ALERT_SEVERITIES: [&str; 4] = ["info", "warning", "error", "critical"];

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct AlertRule {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub enabled: bool,
    pub device_id: Option<Uuid>,
    pub camera_id: Option<Uuid>,
    pub threshold: Option<f64>,
    /// Type de mesure surveillé (`measurement_low` / `measurement_high`).
    pub measurement_kind: Option<String>,
    pub hysteresis: Option<f64>,
    pub delay_seconds: i32,
    pub severity: String,
    pub renotify_after_seconds: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AlertRuleInput {
    pub name: String,
    pub kind: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub device_id: Option<Uuid>,
    #[serde(default)]
    pub camera_id: Option<Uuid>,
    #[serde(default)]
    pub threshold: Option<f64>,
    #[serde(default)]
    pub measurement_kind: Option<String>,
    #[serde(default)]
    pub hysteresis: Option<f64>,
    #[serde(default)]
    pub delay_seconds: i32,
    #[serde(default = "default_severity")]
    pub severity: String,
    #[serde(default)]
    pub renotify_after_seconds: i32,
}

fn default_true() -> bool {
    true
}
fn default_severity() -> String {
    "warning".into()
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct AlertRecord {
    pub id: Uuid,
    pub rule_id: Option<Uuid>,
    pub dedup_key: String,
    pub kind: String,
    pub severity: String,
    pub source: String,
    pub device_id: Option<Uuid>,
    pub camera_id: Option<Uuid>,
    pub message: String,
    pub value: Option<f64>,
    pub started_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub acknowledged_at: Option<DateTime<Utc>>,
    pub acknowledged_by: Option<String>,
    pub notification_count: i32,
    pub last_notified_at: Option<DateTime<Utc>>,
}

pub fn validate_rule(input: &AlertRuleInput) -> AppResult<()> {
    let mut v = Validator::new();
    v.name("name", &input.name, 120);
    v.check(
        ALERT_KINDS.contains(&input.kind.as_str()),
        "kind",
        "type d'alerte inconnu",
    );
    v.check(
        ALERT_SEVERITIES.contains(&input.severity.as_str()),
        "severity",
        "gravité inconnue",
    );
    v.check(
        (0..=86_400).contains(&input.delay_seconds),
        "delay_seconds",
        "entre 0 et 86400 secondes",
    );
    v.check(
        input.renotify_after_seconds == 0 || (300..=7 * 86_400).contains(&input.renotify_after_seconds),
        "renotify_after_seconds",
        "0 (jamais) ou entre 300 secondes et 7 jours",
    );
    let is_temperature = matches!(input.kind.as_str(), "temperature_low" | "temperature_high");
    let is_measurement = matches!(input.kind.as_str(), "measurement_low" | "measurement_high");
    let is_window = input.kind == "window_open";
    if is_window {
        v.check(
            input
                .threshold
                .is_some_and(|t| t.is_finite() && (window::MIN_DROP..=window::MAX_DROP).contains(&t)),
            "threshold",
            format!(
                "chute de température requise (entre {} et {} °C)",
                window::MIN_DROP,
                window::MAX_DROP
            ),
        );
    } else if is_temperature {
        v.check(
            input
                .threshold
                .is_some_and(|t| t.is_finite() && (-60.0..=100.0).contains(&t)),
            "threshold",
            "seuil de température requis (entre -60 et 100 °C)",
        );
    } else if is_measurement {
        match input.measurement_kind.as_deref() {
            None => {
                v.add("measurement_kind", "type de mesure requis");
            }
            Some(kind) => {
                if let Err(e) = validate_kind_name(kind) {
                    v.add("measurement_kind", e);
                }
                let range = kind_info(kind).map(|k| (k.min, k.max));
                v.check(
                    input
                        .threshold
                        .is_some_and(|t| t.is_finite() && range.is_none_or(|(min, max)| (min..=max).contains(&t))),
                    "threshold",
                    match range {
                        Some((min, max)) => format!("seuil requis, entre {min} et {max}"),
                        None => "seuil numérique requis".into(),
                    },
                );
            }
        }
    } else {
        v.check(
            input.threshold.is_none(),
            "threshold",
            "ce type d'alerte n'utilise pas de seuil",
        );
    }
    v.check(
        input.measurement_kind.is_none() || is_measurement,
        "measurement_kind",
        "ce type d'alerte ne porte pas sur un type de mesure",
    );
    match input.hysteresis {
        None => {}
        Some(h) if !(is_temperature || is_measurement) => {
            v.check(h == 0.0, "hysteresis", "ce type d'alerte n'utilise pas d'hystérésis");
        }
        Some(h) => {
            let kind = if is_temperature {
                Some("temperature")
            } else {
                input.measurement_kind.as_deref()
            };
            let max = kind
                .and_then(kind_info)
                .map(|k| (k.max - k.min) / 4.0)
                .unwrap_or(f64::MAX);
            v.check(
                h.is_finite() && (0.0..=max).contains(&h),
                "hysteresis",
                "valeur positive ou nulle, au plus un quart de la plage de mesure",
            );
        }
    }
    v.check(
        input.device_id.is_none()
            || is_temperature
            || is_measurement
            || matches!(input.kind.as_str(), "sensor_stale" | "smoke_alarm" | "window_open"),
        "device_id",
        "ce type d'alerte ne concerne pas un capteur",
    );
    v.check(
        input.camera_id.is_none() || input.kind == "camera_down",
        "camera_id",
        "ce type d'alerte ne concerne pas une caméra",
    );
    v.finish()
}

const RULE_COLUMNS: &str = "id, name, kind, enabled, device_id, camera_id, threshold, measurement_kind, hysteresis,
    delay_seconds, severity, renotify_after_seconds, created_at, updated_at";
const SELECT_ALERT: &str = "SELECT id, rule_id, dedup_key, kind, severity, source, device_id, camera_id, message, value,
    started_at, last_seen_at, resolved_at, acknowledged_at, acknowledged_by, notification_count, last_notified_at FROM alerts";
const RETURNING_ALERT: &str =
    "RETURNING id, rule_id, dedup_key, kind, severity, source, device_id, camera_id, message, value,
    started_at, last_seen_at, resolved_at, acknowledged_at, acknowledged_by, notification_count, last_notified_at";

pub async fn list_rules(db: &PgPool) -> Result<Vec<AlertRule>, sqlx::Error> {
    sqlx::query_as(&format!("SELECT {RULE_COLUMNS} FROM alert_rules ORDER BY kind, name"))
        .fetch_all(db)
        .await
}

pub async fn create_rule(db: &PgPool, input: AlertRuleInput) -> AppResult<AlertRule> {
    validate_rule(&input)?;
    Ok(sqlx::query_as(&format!(
        "INSERT INTO alert_rules (id, name, kind, enabled, device_id, camera_id, threshold, measurement_kind, hysteresis,
            delay_seconds, severity, renotify_after_seconds)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
         RETURNING {RULE_COLUMNS}"
    ))
    .bind(Uuid::new_v4())
    .bind(input.name.trim())
    .bind(&input.kind)
    .bind(input.enabled)
    .bind(input.device_id)
    .bind(input.camera_id)
    .bind(input.threshold)
    .bind(&input.measurement_kind)
    .bind(input.hysteresis.filter(|h| *h > 0.0))
    .bind(input.delay_seconds)
    .bind(&input.severity)
    .bind(input.renotify_after_seconds)
    .fetch_one(db)
    .await?)
}

pub async fn update_rule(db: &PgPool, id: Uuid, input: AlertRuleInput) -> AppResult<AlertRule> {
    validate_rule(&input)?;
    sqlx::query_as(&format!(
        "UPDATE alert_rules SET name = $2, kind = $3, enabled = $4, device_id = $5, camera_id = $6, threshold = $7,
            measurement_kind = $8, hysteresis = $9, delay_seconds = $10, severity = $11, renotify_after_seconds = $12,
            updated_at = now()
         WHERE id = $1
         RETURNING {RULE_COLUMNS}"
    ))
    .bind(id)
    .bind(input.name.trim())
    .bind(&input.kind)
    .bind(input.enabled)
    .bind(input.device_id)
    .bind(input.camera_id)
    .bind(input.threshold)
    .bind(&input.measurement_kind)
    .bind(input.hysteresis.filter(|h| *h > 0.0))
    .bind(input.delay_seconds)
    .bind(&input.severity)
    .bind(input.renotify_after_seconds)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::not_found("règle d'alerte"))
}

pub async fn delete_rule(db: &PgPool, id: Uuid) -> AppResult<()> {
    let r = sqlx::query("DELETE FROM alert_rules WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("règle d'alerte"));
    }
    Ok(())
}

pub async fn list_alerts(db: &PgPool, status: &str, limit: i64, offset: i64) -> Result<Page<AlertRecord>, sqlx::Error> {
    let limit = limit.clamp(1, 200);
    let offset = offset.max(0);
    let filter = match status {
        "active" => "WHERE resolved_at IS NULL",
        "resolved" => "WHERE resolved_at IS NOT NULL",
        _ => "",
    };
    let mut items: Vec<AlertRecord> = sqlx::query_as(&format!(
        "{SELECT_ALERT} {filter} ORDER BY resolved_at IS NOT NULL, started_at DESC LIMIT $1 OFFSET $2"
    ))
    .bind(limit + 1)
    .bind(offset)
    .fetch_all(db)
    .await?;
    let has_more = items.len() as i64 > limit;
    items.truncate(limit as usize);
    Ok(Page {
        items,
        limit,
        offset,
        has_more,
    })
}

pub async fn acknowledge(app: &AppState, id: Uuid, by: &str) -> AppResult<AlertRecord> {
    let record: Option<AlertRecord> = sqlx::query_as(&format!(
        "UPDATE alerts SET acknowledged_at = now(), acknowledged_by = $2 WHERE id = $1 AND acknowledged_at IS NULL {RETURNING_ALERT}"
    ))
    .bind(id)
    .bind(by)
    .fetch_optional(&app.db)
    .await?;
    let record = match record {
        Some(r) => r,
        None => sqlx::query_as(&format!("{SELECT_ALERT} WHERE id = $1"))
            .bind(id)
            .fetch_optional(&app.db)
            .await?
            .ok_or_else(|| AppError::not_found("alerte"))?,
    };
    app.hub.publish(
        "alert",
        &serde_json::json!({ "action": "acknowledged", "alert": record }),
    );
    Ok(record)
}

// ---------------------------------------------------------------------------
// Évaluation
// ---------------------------------------------------------------------------

pub struct Snapshot {
    pub now: DateTime<Utc>,
    pub sensors: Vec<SensorView>,
    pub cameras: Vec<(Uuid, String, bool, CameraStatus)>,
    pub mqtt: MqttStatus,
    pub storage: PersistStatsView,
    pub gateway: GatewayStatus,
    /// Messages MQTT abandonnés depuis la précédente évaluation.
    pub new_mqtt_drops: u64,
    /// Clés de déduplication des alertes actives (hystérésis).
    pub active_keys: HashSet<String>,
    /// Historique des températures et air extérieur (fenêtre ouverte).
    pub windows: WindowInputs,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub dedup_key: String,
    pub rule_id: Uuid,
    pub kind: String,
    pub severity: String,
    pub source: String,
    pub device_id: Option<Uuid>,
    pub camera_id: Option<Uuid>,
    pub message: String,
    pub value: Option<f64>,
}

pub fn format_duration(seconds: i64) -> String {
    let s = seconds.max(0);
    if s < 120 {
        format!("{s} s")
    } else if s < 7200 {
        format!("{} min", s / 60)
    } else if s < 172_800 {
        format!("{} h", s / 3600)
    } else {
        format!("{} jours", s / 86_400)
    }
}

/// Type de mesure surveillé et sens (`true` : alerte sous le seuil).
fn threshold_target(rule: &AlertRule) -> Option<(&str, bool)> {
    match rule.kind.as_str() {
        "temperature_low" => Some(("temperature", true)),
        "temperature_high" => Some(("temperature", false)),
        "measurement_low" => Some((rule.measurement_kind.as_deref()?, true)),
        "measurement_high" => Some((rule.measurement_kind.as_deref()?, false)),
        _ => None,
    }
}

/// Seuil franchi ? Une alerte déjà active reste active tant que la valeur n'a
/// pas dépassé le seuil de plus de l'hystérésis (dans le sens du retour à la
/// normale).
pub fn threshold_crossed(value: f64, threshold: f64, low: bool, hysteresis: f64, active: bool) -> bool {
    let margin = if active { hysteresis.max(0.0) } else { 0.0 };
    if low {
        value < threshold + margin
    } else {
        value > threshold - margin
    }
}

fn format_measure(value: f64, unit: &str) -> String {
    let decimals = if value.abs() >= 100.0 || unit == "%" { 0 } else { 1 };
    format!("{value:.decimals$} {unit}")
}

fn dedup_key(rule: &AlertRule, suffix: &str) -> String {
    format!("{}:{}:{suffix}", rule.kind, rule.id)
}

pub fn evaluate(rules: &[AlertRule], snap: &Snapshot) -> Vec<Candidate> {
    let mut out = Vec::new();
    for rule in rules.iter().filter(|r| r.enabled) {
        let mk = |suffix: String, source: &str, device_id, camera_id, message: String, value| Candidate {
            dedup_key: dedup_key(rule, &suffix),
            rule_id: rule.id,
            kind: rule.kind.clone(),
            severity: rule.severity.clone(),
            source: source.to_string(),
            device_id,
            camera_id,
            message,
            value,
        };
        let sensors = snap
            .sensors
            .iter()
            .filter(|s| s.enabled && rule.device_id.is_none_or(|d| d == s.device_id));
        match rule.kind.as_str() {
            "sensor_stale" => {
                for s in sensors {
                    let label = sensor_label(s);
                    match s.health {
                        SensorHealth::Stale | SensorHealth::Offline => out.push(mk(
                            s.device_id.to_string(),
                            "sensor",
                            Some(s.device_id),
                            None,
                            format!(
                                "Capteur {label} sans données récentes depuis {}",
                                format_duration(s.age_seconds.unwrap_or(0))
                            ),
                            None,
                        )),
                        SensorHealth::NoData => {
                            let waited = (snap.now - s.monitoring_since).num_seconds();
                            if waited > s.offline_after_seconds {
                                out.push(mk(
                                    s.device_id.to_string(),
                                    "sensor",
                                    Some(s.device_id),
                                    None,
                                    format!(
                                        "Aucune donnée reçue du capteur {label} depuis {}",
                                        format_duration(waited)
                                    ),
                                    None,
                                ));
                            }
                        }
                        _ => {}
                    }
                }
            }
            "temperature_low" | "temperature_high" | "measurement_low" | "measurement_high" => {
                let (Some(threshold), Some((kind, low))) = (rule.threshold, threshold_target(rule)) else {
                    continue;
                };
                let hysteresis = rule.hysteresis.unwrap_or(0.0);
                for s in sensors {
                    let Some(r) = s.readings.iter().find(|r| r.reading.kind == kind) else {
                        continue;
                    };
                    if r.freshness != crate::sensors::Freshness::Fresh {
                        continue;
                    }
                    let v = r.reading.value;
                    let suffix = s.device_id.to_string();
                    let active = snap.active_keys.contains(&dedup_key(rule, &suffix));
                    if !threshold_crossed(v, threshold, low, hysteresis, active) {
                        continue;
                    }
                    let message = if kind == "temperature" {
                        format!(
                            "Température {} — {} : {v:.1} °C (seuil {threshold:.1} °C)",
                            if low { "trop basse" } else { "trop élevée" },
                            sensor_label(s)
                        )
                    } else {
                        let (label, unit) = kind_info(kind)
                            .map(|k| (k.label, k.unit))
                            .unwrap_or((kind, r.reading.unit.as_str()));
                        format!(
                            "{label} : valeur {} — {} : {} (seuil {})",
                            if low { "basse" } else { "élevée" },
                            sensor_label(s),
                            format_measure(v, unit),
                            format_measure(threshold, unit)
                        )
                    };
                    out.push(mk(suffix, "sensor", Some(s.device_id), None, message, Some(v)));
                }
            }
            "smoke_alarm" => {
                for s in sensors {
                    let Some(r) = s.readings.iter().find(|r| r.reading.kind == "smoke") else {
                        continue;
                    };
                    if r.reading.value < 0.5 {
                        continue;
                    }
                    let silent = if r.freshness == crate::sensors::Freshness::Fresh {
                        String::new()
                    } else {
                        format!(" — détecteur muet depuis {}", format_duration(r.age_seconds))
                    };
                    out.push(mk(
                        s.device_id.to_string(),
                        "sensor",
                        Some(s.device_id),
                        None,
                        format!("Fumée détectée — {}{silent}", sensor_label(s)),
                        Some(r.reading.value),
                    ));
                }
            }
            "window_open" => {
                let drop = rule.threshold.unwrap_or(window::DEFAULT_DROP);
                let w = &snap.windows;
                for s in sensors.filter(|s| Some(s.device_id) != w.outdoor_device_id) {
                    let Some(o) = w
                        .history
                        .get(&s.device_id)
                        .and_then(|samples| window::detect(samples, drop, w.outdoor_temperature, snap.now))
                    else {
                        continue;
                    };
                    let minutes = (snap.now - o.since).num_minutes().max(0);
                    let temperatures = format!("{:.1} → {:.1} °C", o.before, o.current);
                    // Le message suit l'aération : les rappels invitent à refermer.
                    let message = if minutes >= window::AIRING_MINUTES {
                        format!(
                            "Fenêtre ouverte depuis {minutes} min — {} : {temperatures} ; aération suffisante, pensez à refermer",
                            sensor_label(s)
                        )
                    } else {
                        format!("Fenêtre ouverte probable — {} : {temperatures}", sensor_label(s))
                    };
                    out.push(mk(
                        s.device_id.to_string(),
                        "sensor",
                        Some(s.device_id),
                        None,
                        message,
                        Some(o.current),
                    ));
                }
            }
            "camera_down" => {
                for (id, name, enabled, status) in &snap.cameras {
                    if *enabled && rule.camera_id.is_none_or(|c| c == *id) && status.state == CameraState::Unreachable {
                        out.push(mk(
                            id.to_string(),
                            "camera",
                            None,
                            Some(*id),
                            format!("Caméra « {name} » indisponible"),
                            None,
                        ));
                    }
                }
            }
            "mqtt_down" => {
                if matches!(snap.mqtt.state, MqttState::Disconnected | MqttState::AuthFailed)
                    || (snap.mqtt.state == MqttState::Connecting && snap.mqtt.last_error.is_some())
                {
                    out.push(mk(
                        "broker".into(),
                        "mqtt",
                        None,
                        None,
                        format!(
                            "Connexion au broker MQTT perdue{}",
                            snap.mqtt
                                .last_error
                                .as_ref()
                                .map(|e| format!(" : {e}"))
                                .unwrap_or_default()
                        ),
                        None,
                    ));
                }
            }
            "storage_error" => {
                if snap.storage.consecutive_failures > 0 {
                    out.push(mk(
                        "measurements".into(),
                        "storage",
                        None,
                        None,
                        format!(
                            "Échecs d'enregistrement des mesures ({} en attente){}",
                            snap.storage.pending,
                            snap.storage
                                .last_error
                                .as_ref()
                                .map(|e| format!(" : {e}"))
                                .unwrap_or_default()
                        ),
                        Some(snap.storage.pending as f64),
                    ));
                }
            }
            "service_anomaly" => {
                if snap.gateway.enabled && !snap.gateway.reachable && snap.gateway.last_check_at.is_some() {
                    out.push(mk(
                        "mediamtx".into(),
                        "mediamtx",
                        None,
                        None,
                        format!(
                            "Passerelle vidéo injoignable{}",
                            snap.gateway
                                .last_error
                                .as_ref()
                                .map(|e| format!(" : {e}"))
                                .unwrap_or_default()
                        ),
                        None,
                    ));
                }
                if snap.new_mqtt_drops > 0 {
                    out.push(mk(
                        "mqtt-queue".into(),
                        "mqtt",
                        None,
                        None,
                        format!(
                            "{} message(s) MQTT abandonné(s) : file de traitement saturée",
                            snap.new_mqtt_drops
                        ),
                        Some(snap.new_mqtt_drops as f64),
                    ));
                }
            }
            _ => {}
        }
    }
    out
}

fn sensor_label(s: &SensorView) -> String {
    match &s.room_name {
        Some(room) => format!("« {} » ({room})", s.name),
        None => format!("« {} »", s.name),
    }
}

/// Temporisation : une condition doit persister `delay_seconds` avant de
/// déclencher une alerte.
#[derive(Default)]
pub struct DelayTracker {
    pending: HashMap<String, DateTime<Utc>>,
}

impl DelayTracker {
    pub fn filter(
        &mut self,
        candidates: Vec<Candidate>,
        rules: &[AlertRule],
        now: DateTime<Utc>,
    ) -> Vec<(Candidate, DateTime<Utc>)> {
        let keys: HashSet<String> = candidates.iter().map(|c| c.dedup_key.clone()).collect();
        self.pending.retain(|k, _| keys.contains(k));
        candidates
            .into_iter()
            .filter_map(|c| {
                let since = *self.pending.entry(c.dedup_key.clone()).or_insert(now);
                let delay = rules
                    .iter()
                    .find(|r| r.id == c.rule_id)
                    .map(|r| r.delay_seconds)
                    .unwrap_or(0);
                ((now - since).num_seconds() >= i64::from(delay)).then_some((c, since))
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Notifications
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    Alert,
    Reminder,
    Resolved,
    Automation,
}

#[derive(Debug, Clone, Serialize)]
pub struct Notification {
    pub kind: NotificationKind,
    pub title: String,
    pub message: String,
    pub severity: Severity,
    pub alert_id: Option<Uuid>,
    pub ts: DateTime<Utc>,
    /// Photo jointe (JPEG), transmise aux seuls canaux push qui l'acceptent.
    #[serde(skip)]
    pub image: Option<Arc<[u8]>>,
}

/// Canal de notification : interface web, notifications push
/// ([`crate::push`]) ; un adaptateur e-mail pourra implémenter ce trait.
pub trait Notifier: Send + Sync {
    fn name(&self) -> &'static str;
    /// Filtre propre au canal (activation, gravité minimale...).
    fn accepts(&self, prefs: &NotificationSettings, notification: &Notification) -> bool;
    fn notify(&self, notification: &Notification);
}

pub struct UiNotifier(pub Hub);

impl Notifier for UiNotifier {
    fn name(&self) -> &'static str {
        "interface"
    }
    fn accepts(&self, prefs: &NotificationSettings, notification: &Notification) -> bool {
        // Les résolutions sont déjà visibles dans l'interface (événements « alert »).
        prefs.ui_enabled
            && notification.kind != NotificationKind::Resolved
            && notification.severity >= prefs.ui_min_severity
    }
    fn notify(&self, notification: &Notification) {
        self.0.publish("notification", notification);
    }
}

pub fn dispatch(app: &AppState, notification: Notification) {
    let prefs = app.settings.get().notifications;
    for notifier in app.notifiers.iter().filter(|n| n.accepts(&prefs, &notification)) {
        notifier.notify(&notification);
    }
}

fn severity_of(s: &str) -> Severity {
    s.parse().unwrap_or(Severity::Warning)
}

async fn sync_alerts(
    app: &AppState,
    ready: Vec<(Candidate, DateTime<Utc>)>,
    rules: &[AlertRule],
    active: &[AlertRecord],
    now: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    let ready_keys: HashSet<&str> = ready.iter().map(|(c, _)| c.dedup_key.as_str()).collect();

    for (c, started) in &ready {
        match active.iter().find(|a| a.dedup_key == c.dedup_key) {
            Some(existing) => {
                let renotify = rules
                    .iter()
                    .find(|r| r.id == c.rule_id)
                    .map(|r| r.renotify_after_seconds)
                    .unwrap_or(0);
                let due = renotify > 0
                    && existing.acknowledged_at.is_none()
                    && existing
                        .last_notified_at
                        .is_none_or(|t| (now - t).num_seconds() >= i64::from(renotify));
                sqlx::query(
                    "UPDATE alerts SET last_seen_at = $2, value = $3, message = $4,
                        notification_count = notification_count + CASE WHEN $5 THEN 1 ELSE 0 END,
                        last_notified_at = CASE WHEN $5 THEN $2 ELSE last_notified_at END
                     WHERE id = $1",
                )
                .bind(existing.id)
                .bind(now)
                .bind(c.value)
                .bind(&c.message)
                .bind(due)
                .execute(&app.db)
                .await?;
                if due {
                    dispatch(
                        app,
                        Notification {
                            kind: NotificationKind::Reminder,
                            title: "Rappel d'alerte".into(),
                            message: c.message.clone(),
                            severity: severity_of(&c.severity),
                            alert_id: Some(existing.id),
                            ts: now,
                            image: None,
                        },
                    );
                }
            }
            None => {
                let record: Option<AlertRecord> = sqlx::query_as(&format!(
                    "INSERT INTO alerts (id, rule_id, dedup_key, kind, severity, source, device_id, camera_id, message, value,
                        started_at, last_seen_at, notification_count, last_notified_at)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, 1, $12)
                     ON CONFLICT DO NOTHING {RETURNING_ALERT}"
                ))
                .bind(Uuid::new_v4())
                .bind(c.rule_id)
                .bind(&c.dedup_key)
                .bind(&c.kind)
                .bind(&c.severity)
                .bind(&c.source)
                .bind(c.device_id)
                .bind(c.camera_id)
                .bind(&c.message)
                .bind(c.value)
                .bind(started)
                .bind(now)
                .fetch_optional(&app.db)
                .await?;
                if let Some(record) = record {
                    let mut ev = NewEvent::new(
                        Category::Alert,
                        severity_of(&c.severity),
                        &c.source,
                        format!("Alerte : {}", c.message),
                    );
                    ev.device_id = c.device_id;
                    ev.camera_id = c.camera_id;
                    app.events.emit(ev);
                    app.hub
                        .publish("alert", &serde_json::json!({ "action": "raised", "alert": record }));
                    app.automation.notify_alert(&record);
                    dispatch(
                        app,
                        Notification {
                            kind: NotificationKind::Alert,
                            title: "Nouvelle alerte".into(),
                            message: c.message.clone(),
                            severity: severity_of(&c.severity),
                            alert_id: Some(record.id),
                            ts: now,
                            image: None,
                        },
                    );
                }
            }
        }
    }

    for alert in active.iter().filter(|a| !ready_keys.contains(a.dedup_key.as_str())) {
        let resolved: Option<AlertRecord> = sqlx::query_as(&format!(
            "UPDATE alerts SET resolved_at = $2 WHERE id = $1 AND resolved_at IS NULL {RETURNING_ALERT}"
        ))
        .bind(alert.id)
        .bind(now)
        .fetch_optional(&app.db)
        .await?;
        if let Some(record) = resolved {
            let mut ev = NewEvent::new(
                Category::Alert,
                Severity::Info,
                &record.source,
                format!("Alerte résolue : {}", record.message),
            );
            ev.device_id = record.device_id;
            ev.camera_id = record.camera_id;
            app.events.emit(ev);
            app.hub
                .publish("alert", &serde_json::json!({ "action": "resolved", "alert": record }));
            dispatch(
                app,
                Notification {
                    kind: NotificationKind::Resolved,
                    title: "Alerte résolue".into(),
                    message: format!(
                        "{} (durée {})",
                        record.message,
                        format_duration((now - record.started_at).num_seconds())
                    ),
                    severity: severity_of(&record.severity),
                    alert_id: Some(record.id),
                    ts: now,
                    image: None,
                },
            );
        }
    }
    Ok(())
}

pub async fn run_alert_evaluator(app: AppState, shutdown: CancellationToken) {
    let mut tracker = DelayTracker::default();
    let mut temperatures = TemperatureHistory::default();
    let mut last_drops = app.mqtt.status().messages_dropped;
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(15));
    let mut storage_alerted = false;
    loop {
        tokio::select! {
            _ = interval.tick() => {}
            _ = app.alert_check.notified() => {}
            _ = shutdown.cancelled() => return,
        }
        let loaded = async {
            let rules =
                sqlx::query_as::<_, AlertRule>(&format!("SELECT {RULE_COLUMNS} FROM alert_rules WHERE enabled"))
                    .fetch_all(&app.db)
                    .await?;
            let active: Vec<AlertRecord> = sqlx::query_as(&format!("{SELECT_ALERT} WHERE resolved_at IS NULL"))
                .fetch_all(&app.db)
                .await?;
            Ok::<_, sqlx::Error>((rules, active))
        };
        let (rules, active) = match loaded.await {
            Ok(r) => {
                storage_alerted = false;
                r
            }
            Err(e) => {
                if !storage_alerted {
                    storage_alerted = true;
                    app.events.error(
                        Category::Storage,
                        "alerts",
                        format!("Évaluation des alertes impossible : {}", describe_db_error(&e)),
                    );
                }
                continue;
            }
        };
        let now = Utc::now();
        let mqtt = app.mqtt.status();
        let new_mqtt_drops = mqtt.messages_dropped.saturating_sub(last_drops);
        last_drops = mqtt.messages_dropped;
        let statuses = app.cameras.statuses();
        let cameras = crate::cameras::list_cameras(&app.db)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|c| {
                let status = statuses.get(&c.id).cloned().unwrap_or_default();
                (c.id, c.name, c.enabled, status)
            })
            .collect();
        let sensors = app.sensors.views(now);
        // Historique tenu en permanence : la détection est prête dès l'activation d'une règle.
        temperatures.record(&sensors, now);
        let windows = if rules.iter().any(|r| r.kind == "window_open") {
            WindowInputs {
                history: temperatures.series(),
                outdoor_temperature: crate::comfort::report(&app).outdoor.map(|o| o.air.temperature),
                outdoor_device_id: app.settings.get().general.outdoor_device_id,
            }
        } else {
            WindowInputs::default()
        };
        let snapshot = Snapshot {
            now,
            sensors,
            cameras,
            mqtt,
            storage: app.persister.stats(),
            gateway: app.cameras.gateway(),
            new_mqtt_drops,
            active_keys: active.iter().map(|a| a.dedup_key.clone()).collect(),
            windows,
        };
        let candidates = evaluate(&rules, &snapshot);
        let ready = tracker.filter(candidates, &rules, now);
        if let Err(e) = sync_alerts(&app, ready, &rules, &active, now).await {
            tracing::warn!(erreur = %describe_db_error(&e), "mise à jour des alertes impossible");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sensors::{Freshness, Reading, ReadingView, decoder::TsSource};
    use chrono::Duration;

    fn rule(kind: &str, threshold: Option<f64>, delay: i32) -> AlertRule {
        AlertRule {
            id: Uuid::new_v4(),
            name: kind.into(),
            kind: kind.into(),
            enabled: true,
            device_id: None,
            camera_id: None,
            threshold,
            measurement_kind: None,
            hysteresis: None,
            delay_seconds: delay,
            severity: "warning".into(),
            renotify_after_seconds: 0,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn reading(kind: &str, value: f64, unit: &str, now: DateTime<Utc>) -> ReadingView {
        ReadingView {
            reading: Reading {
                kind: kind.into(),
                value,
                unit: unit.into(),
                ts: now,
                ts_source: TsSource::Reception,
                received_at: now,
                binding_id: None,
                topic: None,
            },
            label: None,
            age_seconds: 0,
            freshness: Freshness::Fresh,
        }
    }

    fn sensor(health: SensorHealth, temp: Option<f64>, now: DateTime<Utc>) -> SensorView {
        SensorView {
            device_id: Uuid::new_v4(),
            name: "Capteur salon".into(),
            device_kind: "sensor".into(),
            room_id: None,
            room_name: Some("Salon".into()),
            enabled: true,
            health,
            freshness: Freshness::Fresh,
            last_update: Some(now),
            age_seconds: Some(9000),
            stale_after_seconds: 3600,
            offline_after_seconds: 10800,
            monitoring_since: now - Duration::hours(5),
            readings: temp
                .map(|v| vec![reading("temperature", v, "°C", now)])
                .unwrap_or_default(),
            bindings: vec![],
        }
    }

    fn snapshot(sensors: Vec<SensorView>) -> Snapshot {
        Snapshot {
            now: Utc::now(),
            sensors,
            cameras: vec![],
            mqtt: MqttStatus {
                state: MqttState::Connected,
                ..MqttStatus::default()
            },
            storage: crate::storage::persister::PersistStats::default().view(),
            gateway: GatewayStatus::default(),
            new_mqtt_drops: 0,
            active_keys: HashSet::new(),
            windows: WindowInputs::default(),
        }
    }

    #[test]
    fn temperature_thresholds() {
        let now = Utc::now();
        let rules = vec![
            rule("temperature_low", Some(17.0), 0),
            rule("temperature_high", Some(26.0), 0),
        ];
        let c = evaluate(&rules, &snapshot(vec![sensor(SensorHealth::Ok, Some(16.2), now)]));
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].kind, "temperature_low");
        assert!(c[0].message.contains("16.2"));
        assert!(evaluate(&rules, &snapshot(vec![sensor(SensorHealth::Ok, Some(21.0), now)])).is_empty());
    }

    #[test]
    fn any_measurement_kind_can_be_monitored() {
        let now = Utc::now();
        let mut battery = rule("measurement_low", Some(20.0), 0);
        battery.measurement_kind = Some("battery".into());
        let mut humid = rule("measurement_high", Some(70.0), 0);
        humid.measurement_kind = Some("humidity".into());
        let mut s = sensor(SensorHealth::Ok, Some(20.0), now);
        s.readings.push(reading("battery", 12.0, "%", now));
        s.readings.push(reading("humidity", 65.0, "%", now));
        let c = evaluate(&[battery.clone(), humid.clone()], &snapshot(vec![s.clone()]));
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].kind, "measurement_low");
        assert_eq!(c[0].value, Some(12.0));
        assert!(c[0].message.starts_with("Batterie : valeur basse"), "{}", c[0].message);
        assert!(c[0].message.contains("12 %") && c[0].message.contains("seuil 20 %"));
        // Capteur sans la mesure concernée : aucune alerte.
        s.readings.retain(|r| r.reading.kind == "temperature");
        assert!(evaluate(&[battery, humid], &snapshot(vec![s])).is_empty());
    }

    #[test]
    fn hysteresis_keeps_active_alerts_until_clear_recovery() {
        assert!(threshold_crossed(16.9, 17.0, true, 0.5, false));
        assert!(!threshold_crossed(17.2, 17.0, true, 0.5, false), "pas encore d'alerte");
        assert!(
            threshold_crossed(17.2, 17.0, true, 0.5, true),
            "alerte active : marge de 0,5"
        );
        assert!(
            !threshold_crossed(17.6, 17.0, true, 0.5, true),
            "retour franc à la normale"
        );
        assert!(threshold_crossed(69.0, 70.0, false, 3.0, true));
        assert!(!threshold_crossed(66.5, 70.0, false, 3.0, true));

        let now = Utc::now();
        let mut r = rule("temperature_low", Some(17.0), 0);
        r.hysteresis = Some(0.5);
        let s = sensor(SensorHealth::Ok, Some(17.2), now);
        let mut snap = snapshot(vec![s.clone()]);
        assert!(evaluate(std::slice::from_ref(&r), &snap).is_empty());
        snap.active_keys.insert(dedup_key(&r, &s.device_id.to_string()));
        assert_eq!(
            evaluate(&[r], &snap).len(),
            1,
            "l'alerte active n'est pas résolue dans la marge"
        );
    }

    #[test]
    fn smoke_alarm_follows_the_last_reported_state() {
        let now = Utc::now();
        let rules = vec![rule("smoke_alarm", None, 0)];
        let detector = |value: f64, freshness: Freshness| {
            let mut s = sensor(SensorHealth::Ok, None, now);
            s.name = "Détecteur cuisine".into();
            s.room_name = Some("Cuisine".into());
            let mut r = reading("smoke", value, "", now);
            r.freshness = freshness;
            r.age_seconds = 7200;
            s.readings = vec![r, reading("battery", 80.0, "%", now)];
            s
        };
        let c = evaluate(&rules, &snapshot(vec![detector(1.0, Freshness::Fresh)]));
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].message, "Fumée détectée — « Détecteur cuisine » (Cuisine)");
        assert_eq!(c[0].value, Some(1.0));
        assert!(evaluate(&rules, &snapshot(vec![detector(0.0, Freshness::Fresh)])).is_empty());
        // Détecteur devenu muet en pleine alarme : l'alerte n'est pas résolue.
        let c = evaluate(&rules, &snapshot(vec![detector(1.0, Freshness::Offline)]));
        assert_eq!(c.len(), 1);
        assert!(c[0].message.ends_with("détecteur muet depuis 2 h"), "{}", c[0].message);
        // Capteur sans détection de fumée ou règle limitée à un autre capteur.
        assert!(evaluate(&rules, &snapshot(vec![sensor(SensorHealth::Ok, Some(20.0), now)])).is_empty());
        let mut other = rules[0].clone();
        other.device_id = Some(Uuid::new_v4());
        assert!(evaluate(&[other], &snapshot(vec![detector(1.0, Freshness::Fresh)])).is_empty());
    }

    #[test]
    fn stale_and_silent_sensors() {
        let now = Utc::now();
        let rules = vec![rule("sensor_stale", None, 0)];
        assert_eq!(
            evaluate(&rules, &snapshot(vec![sensor(SensorHealth::Offline, None, now)])).len(),
            1
        );
        assert_eq!(
            evaluate(&rules, &snapshot(vec![sensor(SensorHealth::NoData, None, now)])).len(),
            1
        );
        assert!(evaluate(&rules, &snapshot(vec![sensor(SensorHealth::Ok, None, now)])).is_empty());
        let mut disabled = rules.clone();
        disabled[0].enabled = false;
        assert!(evaluate(&disabled, &snapshot(vec![sensor(SensorHealth::Offline, None, now)])).is_empty());
    }

    #[test]
    fn mqtt_loss_and_not_configured() {
        let rules = vec![rule("mqtt_down", None, 0)];
        let mut snap = snapshot(vec![]);
        snap.mqtt.state = MqttState::Disconnected;
        assert_eq!(evaluate(&rules, &snap).len(), 1);
        snap.mqtt.state = MqttState::NotConfigured;
        assert!(evaluate(&rules, &snap).is_empty());
    }

    #[test]
    fn delay_prevents_flapping() {
        let r = rule("mqtt_down", None, 60);
        let rules = vec![r.clone()];
        let mut snap = snapshot(vec![]);
        snap.mqtt.state = MqttState::Disconnected;
        let mut tracker = DelayTracker::default();
        let t0 = Utc::now();
        assert!(tracker.filter(evaluate(&rules, &snap), &rules, t0).is_empty());
        assert!(
            tracker
                .filter(evaluate(&rules, &snap), &rules, t0 + Duration::seconds(30))
                .is_empty()
        );
        let ready = tracker.filter(evaluate(&rules, &snap), &rules, t0 + Duration::seconds(61));
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].1, t0, "l'alerte démarre au début de la condition");
        // Condition disparue : la temporisation repart de zéro.
        assert!(tracker.filter(vec![], &rules, t0 + Duration::seconds(70)).is_empty());
        assert!(
            tracker
                .filter(evaluate(&rules, &snap), &rules, t0 + Duration::seconds(80))
                .is_empty()
        );
    }

    #[test]
    fn rule_validation() {
        let base = AlertRuleInput {
            name: "Chambre froide".into(),
            kind: "temperature_low".into(),
            enabled: true,
            device_id: None,
            camera_id: None,
            threshold: Some(17.0),
            measurement_kind: None,
            hysteresis: Some(0.5),
            delay_seconds: 300,
            severity: "warning".into(),
            renotify_after_seconds: 0,
        };
        assert!(validate_rule(&base).is_ok());
        let battery = AlertRuleInput {
            kind: "measurement_low".into(),
            measurement_kind: Some("battery".into()),
            threshold: Some(20.0),
            hysteresis: Some(5.0),
            ..base.clone()
        };
        assert!(validate_rule(&battery).is_ok());
        let smoke = AlertRuleInput {
            kind: "smoke_alarm".into(),
            device_id: Some(Uuid::new_v4()),
            threshold: None,
            hysteresis: None,
            delay_seconds: 0,
            severity: "critical".into(),
            ..base.clone()
        };
        assert!(validate_rule(&smoke).is_ok());
        assert!(
            validate_rule(&AlertRuleInput {
                threshold: Some(1.0),
                ..smoke
            })
            .is_err(),
            "pas de seuil pour l'alarme de fumée"
        );
        for invalid in [
            AlertRuleInput {
                measurement_kind: None,
                ..battery.clone()
            },
            AlertRuleInput {
                threshold: Some(150.0),
                ..battery.clone()
            },
            AlertRuleInput {
                measurement_kind: Some("Pas Valide".into()),
                ..battery.clone()
            },
            AlertRuleInput {
                hysteresis: Some(-1.0),
                ..battery.clone()
            },
            AlertRuleInput {
                kind: "temperature_low".into(),
                ..battery.clone()
            },
            AlertRuleInput {
                kind: "mqtt_down".into(),
                threshold: None,
                measurement_kind: None,
                hysteresis: Some(2.0),
                ..battery.clone()
            },
        ] {
            assert!(validate_rule(&invalid).is_err(), "{invalid:?}");
        }
        assert!(
            validate_rule(&AlertRuleInput {
                threshold: None,
                ..base.clone()
            })
            .is_err()
        );
        assert!(
            validate_rule(&AlertRuleInput {
                kind: "mqtt_down".into(),
                ..base.clone()
            })
            .is_err()
        );
        assert!(
            validate_rule(&AlertRuleInput {
                renotify_after_seconds: 10,
                ..base.clone()
            })
            .is_err()
        );
        assert!(
            validate_rule(&AlertRuleInput {
                severity: "panic".into(),
                ..base
            })
            .is_err()
        );
    }

    #[test]
    fn durations_are_human_readable() {
        assert_eq!(format_duration(45), "45 s");
        assert_eq!(format_duration(600), "10 min");
        assert_eq!(format_duration(10_800), "3 h");
        assert_eq!(format_duration(300_000), "3 jours");
    }

    #[test]
    fn window_open_rule_validation() {
        let window = AlertRuleInput {
            name: "Fenêtre ouverte probable".into(),
            kind: "window_open".into(),
            enabled: true,
            device_id: Some(Uuid::new_v4()),
            camera_id: None,
            threshold: Some(1.0),
            measurement_kind: None,
            hysteresis: None,
            delay_seconds: 0,
            severity: "warning".into(),
            renotify_after_seconds: 600,
        };
        assert!(validate_rule(&window).is_ok());
        for threshold in [None, Some(0.1), Some(8.0)] {
            assert!(
                validate_rule(&AlertRuleInput {
                    threshold,
                    ..window.clone()
                })
                .is_err(),
                "{threshold:?}"
            );
        }
    }

    #[test]
    fn window_open_follows_the_temperature_history() {
        let now = Utc::now();
        let room = sensor(SensorHealth::Ok, Some(19.9), now);
        let outdoor = sensor(SensorHealth::Ok, Some(4.0), now);
        let series = |points: &[(i64, f64)]| -> window::Series {
            points.iter().map(|&(m, v)| (now - Duration::minutes(m), v)).collect()
        };
        let falling = series(&[(40, 21.4), (8, 21.4), (5, 20.8), (1, 19.9)]);
        let mut snap = snapshot(vec![room.clone(), outdoor.clone()]);
        snap.now = now;
        snap.windows = WindowInputs {
            history: HashMap::from([(room.device_id, falling.clone()), (outdoor.device_id, falling)]),
            outdoor_temperature: Some(4.0),
            outdoor_device_id: Some(outdoor.device_id),
        };
        let rules = vec![rule("window_open", Some(1.0), 0)];
        let c = evaluate(&rules, &snap);
        assert_eq!(c.len(), 1, "capteur extérieur exclu : {c:?}");
        assert_eq!(c[0].device_id, Some(room.device_id));
        assert_eq!(
            c[0].message,
            "Fenêtre ouverte probable — « Capteur salon » (Salon) : 21.4 → 19.9 °C"
        );

        // Ouverte depuis plus de 10 minutes : le message invite à refermer.
        let long = series(&[(40, 21.4), (14, 21.4), (12, 20.8), (6, 20.1), (1, 19.5)]);
        snap.windows.history.insert(room.device_id, long);
        let c = evaluate(&rules, &snap);
        assert!(
            c[0].message
                .starts_with("Fenêtre ouverte depuis 12 min — « Capteur salon » (Salon) : 21.4 → 19.5 °C"),
            "{}",
            c[0].message
        );
        assert!(c[0].message.ends_with("pensez à refermer"));

        // Refermée : la température remonte, l'alerte se résout.
        let closed = series(&[(40, 21.4), (14, 21.4), (12, 20.8), (6, 20.1), (1, 20.7)]);
        snap.windows.history.insert(room.device_id, closed);
        assert!(evaluate(&rules, &snap).is_empty());
    }
}
