//! Alertes : règles configurables, évaluation périodique, temporisation,
//! déduplication, résolution automatique, acquittement et notifications.
//!
//! Une alerte active est unique par clé de déduplication (index partiel en
//! base) : une condition persistante ne génère donc qu'une seule
//! notification, éventuellement répétée selon `renotify_after_seconds`.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    cameras::{CameraState, CameraStatus, GatewayStatus},
    error::{AppError, AppResult, Validator},
    events::{Category, NewEvent, Page, Severity},
    hub::Hub,
    mqtt::{MqttState, MqttStatus},
    sensors::{SensorHealth, SensorView},
    state::AppState,
    storage::{describe_db_error, persister::PersistStatsView},
};

pub const ALERT_KINDS: [&str; 7] = [
    "sensor_stale",
    "temperature_low",
    "temperature_high",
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
    let needs_threshold = matches!(input.kind.as_str(), "temperature_low" | "temperature_high");
    if needs_threshold {
        v.check(
            input
                .threshold
                .is_some_and(|t| t.is_finite() && (-60.0..=100.0).contains(&t)),
            "threshold",
            "seuil de température requis (entre -60 et 100 °C)",
        );
    } else {
        v.check(
            input.threshold.is_none(),
            "threshold",
            "ce type d'alerte n'utilise pas de seuil",
        );
    }
    v.check(
        input.device_id.is_none()
            || matches!(
                input.kind.as_str(),
                "sensor_stale" | "temperature_low" | "temperature_high"
            ),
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

const SELECT_RULE: &str = "SELECT id, name, kind, enabled, device_id, camera_id, threshold, delay_seconds, severity,
    renotify_after_seconds, created_at, updated_at FROM alert_rules";
const SELECT_ALERT: &str = "SELECT id, rule_id, dedup_key, kind, severity, source, device_id, camera_id, message, value,
    started_at, last_seen_at, resolved_at, acknowledged_at, acknowledged_by, notification_count, last_notified_at FROM alerts";
const RETURNING_ALERT: &str =
    "RETURNING id, rule_id, dedup_key, kind, severity, source, device_id, camera_id, message, value,
    started_at, last_seen_at, resolved_at, acknowledged_at, acknowledged_by, notification_count, last_notified_at";

pub async fn list_rules(db: &PgPool) -> Result<Vec<AlertRule>, sqlx::Error> {
    sqlx::query_as(&format!("{SELECT_RULE} ORDER BY kind, name"))
        .fetch_all(db)
        .await
}

pub async fn create_rule(db: &PgPool, input: AlertRuleInput) -> AppResult<AlertRule> {
    validate_rule(&input)?;
    Ok(sqlx::query_as(
        "INSERT INTO alert_rules (id, name, kind, enabled, device_id, camera_id, threshold, delay_seconds, severity, renotify_after_seconds)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         RETURNING id, name, kind, enabled, device_id, camera_id, threshold, delay_seconds, severity, renotify_after_seconds, created_at, updated_at",
    )
    .bind(Uuid::new_v4())
    .bind(input.name.trim())
    .bind(&input.kind)
    .bind(input.enabled)
    .bind(input.device_id)
    .bind(input.camera_id)
    .bind(input.threshold)
    .bind(input.delay_seconds)
    .bind(&input.severity)
    .bind(input.renotify_after_seconds)
    .fetch_one(db)
    .await?)
}

pub async fn update_rule(db: &PgPool, id: Uuid, input: AlertRuleInput) -> AppResult<AlertRule> {
    validate_rule(&input)?;
    sqlx::query_as(
        "UPDATE alert_rules SET name = $2, kind = $3, enabled = $4, device_id = $5, camera_id = $6, threshold = $7,
            delay_seconds = $8, severity = $9, renotify_after_seconds = $10, updated_at = now()
         WHERE id = $1
         RETURNING id, name, kind, enabled, device_id, camera_id, threshold, delay_seconds, severity, renotify_after_seconds, created_at, updated_at",
    )
    .bind(id)
    .bind(input.name.trim())
    .bind(&input.kind)
    .bind(input.enabled)
    .bind(input.device_id)
    .bind(input.camera_id)
    .bind(input.threshold)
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

pub fn evaluate(rules: &[AlertRule], snap: &Snapshot) -> Vec<Candidate> {
    let mut out = Vec::new();
    for rule in rules.iter().filter(|r| r.enabled) {
        let mk = |suffix: String, source: &str, device_id, camera_id, message: String, value| Candidate {
            dedup_key: format!("{}:{}:{suffix}", rule.kind, rule.id),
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
            "temperature_low" | "temperature_high" => {
                let Some(threshold) = rule.threshold else { continue };
                let low = rule.kind == "temperature_low";
                for s in sensors {
                    let Some(r) = s.readings.iter().find(|r| r.reading.kind == "temperature") else {
                        continue;
                    };
                    if r.freshness != crate::sensors::Freshness::Fresh {
                        continue;
                    }
                    let v = r.reading.value;
                    if (low && v < threshold) || (!low && v > threshold) {
                        out.push(mk(
                            s.device_id.to_string(),
                            "sensor",
                            Some(s.device_id),
                            None,
                            format!(
                                "Température {} — {} : {v:.1} °C (seuil {threshold:.1} °C)",
                                if low { "trop basse" } else { "trop élevée" },
                                sensor_label(s)
                            ),
                            Some(v),
                        ));
                    }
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

#[derive(Debug, Clone, Serialize)]
pub struct Notification {
    pub title: String,
    pub message: String,
    pub severity: Severity,
    pub alert_id: Option<Uuid>,
    pub ts: DateTime<Utc>,
}

/// Canal de notification. Seule l'interface web est disponible ; un
/// adaptateur e-mail pourra implémenter ce trait.
pub trait Notifier: Send + Sync {
    fn name(&self) -> &'static str;
    fn notify(&self, notification: &Notification);
}

pub struct UiNotifier(pub Hub);

impl Notifier for UiNotifier {
    fn name(&self) -> &'static str {
        "interface"
    }
    fn notify(&self, notification: &Notification) {
        self.0.publish("notification", notification);
    }
}

pub fn dispatch(app: &AppState, notification: Notification) {
    let prefs = app.settings.get().notifications;
    if !prefs.ui_enabled || notification.severity < prefs.ui_min_severity {
        return;
    }
    for notifier in &app.notifiers {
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
    now: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    let active: Vec<AlertRecord> = sqlx::query_as(&format!("{SELECT_ALERT} WHERE resolved_at IS NULL"))
        .fetch_all(&app.db)
        .await?;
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
                            title: "Rappel d'alerte".into(),
                            message: c.message.clone(),
                            severity: severity_of(&c.severity),
                            alert_id: Some(existing.id),
                            ts: now,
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
                            title: "Nouvelle alerte".into(),
                            message: c.message.clone(),
                            severity: severity_of(&c.severity),
                            alert_id: Some(record.id),
                            ts: now,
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
        }
    }
    Ok(())
}

pub async fn run_alert_evaluator(app: AppState, shutdown: CancellationToken) {
    let mut tracker = DelayTracker::default();
    let mut last_drops = app.mqtt.status().messages_dropped;
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(15));
    let mut storage_alerted = false;
    loop {
        tokio::select! {
            _ = interval.tick() => {}
            _ = shutdown.cancelled() => return,
        }
        let rules = match sqlx::query_as::<_, AlertRule>(&format!("{SELECT_RULE} WHERE enabled"))
            .fetch_all(&app.db)
            .await
        {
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
        let snapshot = Snapshot {
            now,
            sensors: app.sensors.views(now),
            cameras,
            mqtt,
            storage: app.persister.stats(),
            gateway: app.cameras.gateway(),
            new_mqtt_drops,
        };
        let candidates = evaluate(&rules, &snapshot);
        let ready = tracker.filter(candidates, &rules, now);
        if let Err(e) = sync_alerts(&app, ready, &rules, now).await {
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
            delay_seconds: delay,
            severity: "warning".into(),
            renotify_after_seconds: 0,
            created_at: Utc::now(),
            updated_at: Utc::now(),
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
                .map(|v| {
                    vec![ReadingView {
                        reading: Reading {
                            kind: "temperature".into(),
                            value: v,
                            unit: "°C".into(),
                            ts: now,
                            ts_source: TsSource::Reception,
                            received_at: now,
                            binding_id: None,
                            topic: None,
                        },
                        label: None,
                        age_seconds: 0,
                        freshness: Freshness::Fresh,
                    }]
                })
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
            delay_seconds: 300,
            severity: "warning".into(),
            renotify_after_seconds: 0,
        };
        assert!(validate_rule(&base).is_ok());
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
}
