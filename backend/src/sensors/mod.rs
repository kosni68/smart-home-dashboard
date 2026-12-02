//! Capteurs : liaisons MQTT chargées en mémoire, dernières valeurs, calcul de
//! la fraîcheur et de l'état de santé.
//!
//! États distingués :
//! - `ok` : mesure récente (âge ≤ `stale_after`) ;
//! - `stale` : mesure ancienne (âge ≤ `offline_after`) ou valeur retenue non datée ;
//! - `offline` : capteur présumé déconnecté (âge > `offline_after`) ;
//! - `no_data` : aucun message reçu (topic muet) ;
//! - `invalid` : le dernier message reçu n'a pas pu être interprété ;
//! - `disabled` : équipement ou liaisons désactivés.
//!
//! Les seuils sont configurables par liaison afin de tenir compte de la
//! fréquence d'émission réelle des capteurs (l'absence de message pendant
//! quelques minutes ne prouve pas qu'un capteur sur batterie est hors ligne).

pub mod decoder;
pub mod kinds;
pub mod processor;

use std::{
    collections::{BTreeMap, HashMap},
    sync::RwLock,
    time::{Duration as StdDuration, Instant},
};

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use self::decoder::{DecoderConfig, TsSource};
use crate::mqtt::topic::topic_matches;

#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub enabled: bool,
    pub room_id: Option<Uuid>,
    pub room_name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BindingRuntime {
    pub id: Uuid,
    pub device_id: Uuid,
    pub topic: String,
    pub include_subtopics: bool,
    pub enabled: bool,
    pub decoder: Result<DecoderConfig, String>,
    pub stale_after: i64,
    pub offline_after: i64,
}

impl BindingRuntime {
    pub fn filter(&self) -> String {
        if self.include_subtopics {
            format!("{}/#", self.topic.trim_end_matches('/'))
        } else {
            self.topic.clone()
        }
    }

    pub fn matches(&self, topic: &str) -> bool {
        topic_matches(&self.filter(), topic)
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Reading {
    pub kind: String,
    pub value: f64,
    pub unit: String,
    pub ts: DateTime<Utc>,
    pub ts_source: TsSource,
    pub received_at: DateTime<Utc>,
    pub binding_id: Option<Uuid>,
    pub topic: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BindingStats {
    pub message_count: u64,
    pub valid_count: u64,
    pub ignored_count: u64,
    pub error_count: u64,
    pub last_message_at: Option<DateTime<Utc>>,
    pub last_topic: Option<String>,
    pub last_valid_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub last_error_at: Option<DateTime<Utc>>,
    pub last_ignored_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    Fresh,
    Stale,
    Offline,
    NoData,
    Undated,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SensorHealth {
    Ok,
    Stale,
    Offline,
    NoData,
    Invalid,
    Disabled,
}

impl SensorHealth {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ok => "à jour",
            Self::Stale => "données anciennes",
            Self::Offline => "hors ligne (présumé)",
            Self::NoData => "aucune donnée reçue",
            Self::Invalid => "messages invalides",
            Self::Disabled => "désactivé",
        }
    }
}

pub fn compute_freshness(
    reading: Option<(DateTime<Utc>, TsSource)>,
    now: DateTime<Utc>,
    stale_after: i64,
    offline_after: i64,
) -> Freshness {
    match reading {
        None => Freshness::NoData,
        Some((_, TsSource::RetainedUndated)) => Freshness::Undated,
        Some((ts, _)) => {
            let age = (now - ts).num_seconds();
            if age <= stale_after {
                Freshness::Fresh
            } else if age <= offline_after {
                Freshness::Stale
            } else {
                Freshness::Offline
            }
        }
    }
}

pub fn compute_health(active: bool, freshness: Freshness, invalid: bool) -> SensorHealth {
    if !active {
        return SensorHealth::Disabled;
    }
    if invalid {
        return SensorHealth::Invalid;
    }
    match freshness {
        Freshness::Fresh => SensorHealth::Ok,
        Freshness::Stale | Freshness::Undated => SensorHealth::Stale,
        Freshness::Offline => SensorHealth::Offline,
        Freshness::NoData => SensorHealth::NoData,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ReadingView {
    #[serde(flatten)]
    pub reading: Reading,
    pub label: Option<&'static str>,
    pub age_seconds: i64,
    pub freshness: Freshness,
}

#[derive(Debug, Clone, Serialize)]
pub struct BindingView {
    pub id: Uuid,
    pub topic: String,
    pub filter: String,
    pub include_subtopics: bool,
    pub enabled: bool,
    pub decoder_format: Option<&'static str>,
    pub decoder_error: Option<String>,
    pub stale_after_seconds: i64,
    pub offline_after_seconds: i64,
    #[serde(flatten)]
    pub stats: BindingStats,
}

#[derive(Debug, Clone, Serialize)]
pub struct SensorView {
    pub device_id: Uuid,
    pub name: String,
    pub device_kind: String,
    pub room_id: Option<Uuid>,
    pub room_name: Option<String>,
    pub enabled: bool,
    pub health: SensorHealth,
    pub freshness: Freshness,
    pub last_update: Option<DateTime<Utc>>,
    pub age_seconds: Option<i64>,
    pub stale_after_seconds: i64,
    pub offline_after_seconds: i64,
    pub monitoring_since: DateTime<Utc>,
    pub readings: Vec<ReadingView>,
    pub bindings: Vec<BindingView>,
}

/// Résultat de l'enregistrement d'une valeur valide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadingUpdate {
    /// La valeur a remplacé la valeur courante.
    pub stored: bool,
    /// Valeur identique reçue quelques secondes plus tôt (ex. : statut + notification).
    pub duplicate: bool,
}

#[derive(Default)]
struct Inner {
    devices: Vec<DeviceInfo>,
    bindings: Vec<BindingRuntime>,
    readings: HashMap<Uuid, BTreeMap<String, Reading>>,
    stats: HashMap<Uuid, BindingStats>,
    health: HashMap<Uuid, SensorHealth>,
    error_events: HashMap<Uuid, Instant>,
}

pub struct SensorRegistry {
    inner: RwLock<Inner>,
    started_at: DateTime<Utc>,
}

impl Default for SensorRegistry {
    fn default() -> Self {
        Self::new()
    }
}

const DUPLICATE_WINDOW_SECONDS: i64 = 10;

impl SensorRegistry {
    pub fn new() -> Self {
        Self {
            inner: RwLock::new(Inner::default()),
            started_at: Utc::now(),
        }
    }

    pub fn started_at(&self) -> DateTime<Utc> {
        self.started_at
    }

    /// Recharge équipements et liaisons depuis la base (après modification).
    pub async fn reload(&self, db: &PgPool) -> Result<(), sqlx::Error> {
        type DeviceTuple = (Uuid, String, String, bool, Option<Uuid>, Option<String>);
        let devices: Vec<DeviceTuple> = sqlx::query_as(
            "SELECT d.id, d.name, d.kind, d.enabled, d.room_id, r.name
             FROM devices d LEFT JOIN rooms r ON r.id = d.room_id
             ORDER BY r.sort_order NULLS LAST, r.name NULLS LAST, d.name",
        )
        .fetch_all(db)
        .await?;
        type BindingTuple = (Uuid, Uuid, String, bool, bool, Value, i32, i32);
        let bindings: Vec<BindingTuple> = sqlx::query_as(
            "SELECT id, device_id, topic, include_subtopics, enabled, decoder, stale_after_seconds, offline_after_seconds
             FROM mqtt_bindings ORDER BY created_at, id",
        )
        .fetch_all(db)
        .await?;
        let devices = devices
            .into_iter()
            .map(|(id, name, kind, enabled, room_id, room_name)| DeviceInfo {
                id,
                name,
                kind,
                enabled,
                room_id,
                room_name,
            })
            .collect();
        let bindings = bindings
            .into_iter()
            .map(
                |(id, device_id, topic, include_subtopics, enabled, decoder, stale, offline)| BindingRuntime {
                    id,
                    device_id,
                    topic,
                    include_subtopics,
                    enabled,
                    decoder: serde_json::from_value(decoder).map_err(|e| format!("décodeur illisible : {e}")),
                    stale_after: stale.into(),
                    offline_after: offline.into(),
                },
            )
            .collect();
        let mut inner = self.inner.write().expect("verrou capteurs");
        inner.devices = devices;
        inner.bindings = bindings;
        let known: std::collections::HashSet<Uuid> = inner.devices.iter().map(|d| d.id).collect();
        inner.readings.retain(|id, _| known.contains(id));
        Ok(())
    }

    /// Charge la dernière valeur connue de chaque mesure (survit aux redémarrages).
    pub async fn load_last_readings(&self, db: &PgPool) -> Result<(), sqlx::Error> {
        type LastReadingRow = (Uuid, String, f64, String, DateTime<Utc>, Option<Uuid>, DateTime<Utc>);
        let rows: Vec<LastReadingRow> = sqlx::query_as(
            "SELECT DISTINCT ON (device_id, kind) device_id, kind, value, unit, ts, binding_id, received_at
             FROM measurements ORDER BY device_id, kind, ts DESC",
        )
        .fetch_all(db)
        .await?;
        let mut inner = self.inner.write().expect("verrou capteurs");
        for (device_id, kind, value, unit, ts, binding_id, received_at) in rows {
            inner.readings.entry(device_id).or_default().insert(
                kind.clone(),
                Reading {
                    kind,
                    value,
                    unit,
                    ts,
                    ts_source: TsSource::Reception,
                    received_at,
                    binding_id,
                    topic: None,
                },
            );
        }
        Ok(())
    }

    pub fn matching_bindings(&self, topic: &str) -> Vec<(BindingRuntime, String)> {
        let inner = self.inner.read().expect("verrou capteurs");
        inner
            .bindings
            .iter()
            .filter(|b| b.enabled && b.matches(topic))
            .filter_map(|b| {
                let device = inner.devices.iter().find(|d| d.id == b.device_id)?;
                device.enabled.then(|| (b.clone(), device.name.clone()))
            })
            .collect()
    }

    pub fn subscription_filters(&self) -> Vec<String> {
        let inner = self.inner.read().expect("verrou capteurs");
        let enabled_devices: std::collections::HashSet<Uuid> =
            inner.devices.iter().filter(|d| d.enabled).map(|d| d.id).collect();
        let mut filters: Vec<String> = inner
            .bindings
            .iter()
            .filter(|b| b.enabled && enabled_devices.contains(&b.device_id))
            .map(BindingRuntime::filter)
            .collect();
        filters.sort();
        filters.dedup();
        filters
    }

    pub fn device(&self, id: Uuid) -> Option<DeviceInfo> {
        self.inner
            .read()
            .expect("verrou capteurs")
            .devices
            .iter()
            .find(|d| d.id == id)
            .cloned()
    }

    pub fn record_message(&self, binding_id: Uuid, topic: &str, at: DateTime<Utc>) {
        let mut inner = self.inner.write().expect("verrou capteurs");
        let stats = inner.stats.entry(binding_id).or_default();
        stats.message_count += 1;
        stats.last_message_at = Some(at);
        stats.last_topic = Some(topic.to_string());
    }

    pub fn record_ignored(&self, binding_id: Uuid, reason: &str) {
        let mut inner = self.inner.write().expect("verrou capteurs");
        let stats = inner.stats.entry(binding_id).or_default();
        stats.ignored_count += 1;
        stats.last_ignored_reason = Some(reason.to_string());
    }

    /// Enregistre une erreur ; renvoie `true` s'il faut la journaliser
    /// (au plus une fois toutes les 10 minutes par liaison).
    pub fn record_error(&self, binding_id: Uuid, at: DateTime<Utc>, error: &str) -> bool {
        let mut inner = self.inner.write().expect("verrou capteurs");
        let stats = inner.stats.entry(binding_id).or_default();
        stats.error_count += 1;
        stats.last_error = Some(error.to_string());
        stats.last_error_at = Some(at);
        let should_log = inner
            .error_events
            .get(&binding_id)
            .is_none_or(|t| t.elapsed() > StdDuration::from_secs(600));
        if should_log {
            inner.error_events.insert(binding_id, Instant::now());
        }
        should_log
    }

    pub fn record_valid(&self, binding_id: Uuid, device_id: Uuid, reading: Reading) -> ReadingUpdate {
        let mut inner = self.inner.write().expect("verrou capteurs");
        let stats = inner.stats.entry(binding_id).or_default();
        stats.valid_count += 1;
        stats.last_valid_at = Some(reading.received_at);
        let slot = inner.readings.entry(device_id).or_default();
        match slot.get(&reading.kind) {
            Some(current) => {
                let duplicate = (current.value - reading.value).abs() < 1e-9
                    && (current.ts - reading.ts).num_seconds().abs() <= DUPLICATE_WINDOW_SECONDS
                    && current.ts_source != TsSource::RetainedUndated;
                if duplicate {
                    return ReadingUpdate {
                        stored: false,
                        duplicate: true,
                    };
                }
                // Une valeur retenue non datée ne remplace jamais une valeur datée,
                // et une valeur plus ancienne ne remplace pas une plus récente.
                let replace = if reading.ts_source == TsSource::RetainedUndated {
                    current.ts_source == TsSource::RetainedUndated
                } else {
                    current.ts_source == TsSource::RetainedUndated || reading.ts >= current.ts
                };
                if replace {
                    slot.insert(reading.kind.clone(), reading);
                }
                ReadingUpdate {
                    stored: replace,
                    duplicate: false,
                }
            }
            None => {
                slot.insert(reading.kind.clone(), reading);
                ReadingUpdate {
                    stored: true,
                    duplicate: false,
                }
            }
        }
    }

    pub fn current(&self, device_id: Uuid, kind: &str) -> Option<Reading> {
        self.inner
            .read()
            .expect("verrou capteurs")
            .readings
            .get(&device_id)
            .and_then(|m| m.get(kind))
            .cloned()
    }

    /// Valeur courante d'une mesure, restreinte à une liaison (topic) précise quand
    /// l'équipement en comporte plusieurs pour ce type de mesure.
    pub fn current_for(&self, device_id: Uuid, kind: &str, topic: Option<&str>) -> Option<Reading> {
        let reading = self.current(device_id, kind)?;
        let topic = topic?;
        let inner = self.inner.read().expect("verrou capteurs");
        let binding = inner
            .bindings
            .iter()
            .find(|b| b.device_id == device_id && b.topic == topic)?;
        (reading.binding_id == Some(binding.id)).then_some(reading)
    }

    pub fn views(&self, now: DateTime<Utc>) -> Vec<SensorView> {
        let inner = self.inner.read().expect("verrou capteurs");
        inner
            .devices
            .iter()
            .filter(|d| {
                !matches!(d.kind.as_str(), "shutter" | "garage_door" | "gate")
                    && (d.kind == "sensor" || inner.bindings.iter().any(|b| b.device_id == d.id))
            })
            .map(|d| build_view(&inner, d, now, self.started_at))
            .collect()
    }

    pub fn view(&self, device_id: Uuid, now: DateTime<Utc>) -> Option<SensorView> {
        let inner = self.inner.read().expect("verrou capteurs");
        inner
            .devices
            .iter()
            .find(|d| d.id == device_id)
            .map(|d| build_view(&inner, d, now, self.started_at))
    }

    /// Détecte les changements d'état de santé depuis le dernier appel.
    pub fn health_transitions(
        &self,
        now: DateTime<Utc>,
    ) -> Vec<(DeviceInfo, Option<SensorHealth>, SensorHealth, Option<i64>)> {
        let views = self.views(now);
        let mut inner = self.inner.write().expect("verrou capteurs");
        let mut changes = Vec::new();
        for view in views {
            let previous = inner.health.insert(view.device_id, view.health);
            if previous != Some(view.health) {
                if let Some(device) = inner.devices.iter().find(|d| d.id == view.device_id) {
                    changes.push((device.clone(), previous, view.health, view.age_seconds));
                }
            }
        }
        changes
    }
}

fn build_view(inner: &Inner, device: &DeviceInfo, now: DateTime<Utc>, started_at: DateTime<Utc>) -> SensorView {
    let bindings: Vec<&BindingRuntime> = inner.bindings.iter().filter(|b| b.device_id == device.id).collect();
    let enabled_bindings: Vec<&&BindingRuntime> = bindings.iter().filter(|b| b.enabled).collect();
    // Seuils de l'équipement : les plus permissifs parmi ses liaisons actives.
    let stale_after = enabled_bindings.iter().map(|b| b.stale_after).max().unwrap_or(7200);
    let offline_after = enabled_bindings.iter().map(|b| b.offline_after).max().unwrap_or(21600);

    let readings: Vec<ReadingView> = inner
        .readings
        .get(&device.id)
        .map(|m| {
            m.values()
                .map(|r| ReadingView {
                    reading: r.clone(),
                    label: kinds::kind_info(&r.kind).map(|k| k.label),
                    age_seconds: (now - r.ts).num_seconds().max(0),
                    freshness: compute_freshness(Some((r.ts, r.ts_source)), now, stale_after, offline_after),
                })
                .collect()
        })
        .unwrap_or_default();

    let latest = inner
        .readings
        .get(&device.id)
        .and_then(|m| {
            m.values()
                .filter(|r| r.ts_source != TsSource::RetainedUndated)
                .max_by_key(|r| r.ts)
        })
        .or_else(|| inner.readings.get(&device.id).and_then(|m| m.values().next()));
    let freshness = compute_freshness(latest.map(|r| (r.ts, r.ts_source)), now, stale_after, offline_after);

    let invalid = enabled_bindings.iter().any(|b| {
        inner
            .stats
            .get(&b.id)
            .is_some_and(|s| match (s.last_error_at, s.last_valid_at) {
                (Some(err), Some(ok)) => err > ok,
                (Some(_), None) => true,
                _ => false,
            })
    }) || enabled_bindings.iter().any(|b| b.decoder.is_err());

    let health = compute_health(device.enabled && !enabled_bindings.is_empty(), freshness, invalid);

    SensorView {
        device_id: device.id,
        name: device.name.clone(),
        device_kind: device.kind.clone(),
        room_id: device.room_id,
        room_name: device.room_name.clone(),
        enabled: device.enabled,
        health,
        freshness,
        last_update: latest.map(|r| r.ts),
        age_seconds: latest.map(|r| (now - r.ts).num_seconds().max(0)),
        stale_after_seconds: stale_after,
        offline_after_seconds: offline_after,
        monitoring_since: started_at,
        readings,
        bindings: bindings
            .iter()
            .map(|b| BindingView {
                id: b.id,
                topic: b.topic.clone(),
                filter: b.filter(),
                include_subtopics: b.include_subtopics,
                enabled: b.enabled,
                decoder_format: b.decoder.as_ref().ok().map(DecoderConfig::format_name),
                decoder_error: b.decoder.as_ref().err().cloned(),
                stale_after_seconds: b.stale_after,
                offline_after_seconds: b.offline_after,
                stats: inner.stats.get(&b.id).cloned().unwrap_or_default(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn reading(kind: &str, value: f64, ts: DateTime<Utc>, source: TsSource) -> Reading {
        Reading {
            kind: kind.into(),
            value,
            unit: "°C".into(),
            ts,
            ts_source: source,
            received_at: ts,
            binding_id: None,
            topic: None,
        }
    }

    #[test]
    fn freshness_respects_configured_thresholds() {
        let now = Utc::now();
        let f = |age_s: i64| {
            compute_freshness(
                Some((now - Duration::seconds(age_s), TsSource::Reception)),
                now,
                3600,
                10800,
            )
        };
        assert_eq!(f(60), Freshness::Fresh);
        assert_eq!(f(3600), Freshness::Fresh);
        assert_eq!(f(3601), Freshness::Stale);
        assert_eq!(f(10801), Freshness::Offline);
        assert_eq!(compute_freshness(None, now, 3600, 10800), Freshness::NoData);
        assert_eq!(
            compute_freshness(Some((now, TsSource::RetainedUndated)), now, 3600, 10800),
            Freshness::Undated
        );
    }

    #[test]
    fn health_mapping() {
        assert_eq!(compute_health(false, Freshness::Fresh, false), SensorHealth::Disabled);
        assert_eq!(compute_health(true, Freshness::Fresh, true), SensorHealth::Invalid);
        assert_eq!(compute_health(true, Freshness::Undated, false), SensorHealth::Stale);
        assert_eq!(compute_health(true, Freshness::NoData, false), SensorHealth::NoData);
        assert_eq!(compute_health(true, Freshness::Offline, false), SensorHealth::Offline);
    }

    #[test]
    fn duplicates_and_out_of_order_readings() {
        let reg = SensorRegistry::new();
        let dev = Uuid::new_v4();
        let b = Uuid::new_v4();
        let t0 = Utc::now();
        assert!(
            reg.record_valid(b, dev, reading("temperature", 20.0, t0, TsSource::Reception))
                .stored
        );
        let dup = reg.record_valid(
            b,
            dev,
            reading("temperature", 20.0, t0 + Duration::seconds(2), TsSource::Payload),
        );
        assert!(dup.duplicate);
        let older = reg.record_valid(
            b,
            dev,
            reading("temperature", 19.0, t0 - Duration::minutes(5), TsSource::Payload),
        );
        assert!(!older.stored && !older.duplicate);
        assert_eq!(reg.current(dev, "temperature").unwrap().value, 20.0);
        let newer = reg.record_valid(
            b,
            dev,
            reading("temperature", 21.0, t0 + Duration::minutes(1), TsSource::Reception),
        );
        assert!(newer.stored);
        assert_eq!(reg.current(dev, "temperature").unwrap().value, 21.0);
    }

    #[test]
    fn retained_undated_never_overrides_dated_value() {
        let reg = SensorRegistry::new();
        let dev = Uuid::new_v4();
        let b = Uuid::new_v4();
        let t0 = Utc::now() - Duration::hours(1);
        reg.record_valid(b, dev, reading("temperature", 20.0, t0, TsSource::Reception));
        let r = reg.record_valid(
            b,
            dev,
            reading("temperature", 18.0, Utc::now(), TsSource::RetainedUndated),
        );
        assert!(!r.stored);
        assert_eq!(reg.current(dev, "temperature").unwrap().value, 20.0);
    }

    #[test]
    fn error_events_are_rate_limited() {
        let reg = SensorRegistry::new();
        let b = Uuid::new_v4();
        assert!(reg.record_error(b, Utc::now(), "x"));
        assert!(!reg.record_error(b, Utc::now(), "x"));
    }

    #[test]
    fn binding_filter_with_subtopics() {
        let b = BindingRuntime {
            id: Uuid::new_v4(),
            device_id: Uuid::new_v4(),
            topic: "ShellyHTG3/salon".into(),
            include_subtopics: true,
            enabled: true,
            decoder: Ok(DecoderConfig::Auto { kind: None }),
            stale_after: 60,
            offline_after: 120,
        };
        assert_eq!(b.filter(), "ShellyHTG3/salon/#");
        assert!(b.matches("ShellyHTG3/salon"));
        assert!(b.matches("ShellyHTG3/salon/status/temperature:0"));
        assert!(!b.matches("ShellyHTG3/chambre/jumeaux"));
    }
}
