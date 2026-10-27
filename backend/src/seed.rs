//! Configuration initiale appliquée une seule fois, au premier démarrage,
//! à partir d'un fichier JSON (`SEED_FILE`). Les modifications ultérieures se
//! font depuis l'interface ; le fichier n'est plus relu ensuite.
//! Le fichier ne contient aucun secret.

use std::path::Path;

use anyhow::Context;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::{
    cameras::path_name_for,
    devices::{BindingInput, validate_binding},
    netguard::parse_stream_url,
    sensors::decoder::DecoderConfig,
    settings::Section,
    state::AppState,
};

#[derive(Debug, Deserialize)]
pub struct SeedFile {
    #[serde(default)]
    pub rooms: Vec<SeedRoom>,
    #[serde(default)]
    pub sensors: Vec<SeedSensor>,
    #[serde(default)]
    pub cameras: Vec<SeedCamera>,
    #[serde(default)]
    pub alert_rules: Vec<SeedAlertRule>,
    #[serde(default)]
    pub mqtt_discovery_filters: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct SeedRoom {
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SeedSensor {
    pub name: String,
    /// Capteur extérieur (affiché comme température extérieure).
    #[serde(default)]
    pub outdoor: bool,
    pub room: Option<String>,
    pub topic: String,
    #[serde(default)]
    pub include_subtopics: bool,
    pub decoder: DecoderConfig,
    #[serde(default)]
    pub stale_after_seconds: Option<i32>,
    #[serde(default)]
    pub offline_after_seconds: Option<i32>,
}

#[derive(Debug, Deserialize)]
pub struct SeedCamera {
    pub name: String,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub room: Option<String>,
    pub stream_url: String,
    #[serde(default)]
    pub substream_url: Option<String>,
    #[serde(default = "default_auto")]
    pub protocol: String,
    #[serde(default = "default_none")]
    pub transcode: String,
}

fn default_auto() -> String {
    "auto".into()
}
fn default_none() -> String {
    "none".into()
}

#[derive(Debug, Deserialize)]
pub struct SeedAlertRule {
    pub name: String,
    pub kind: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub sensor: Option<String>,
    #[serde(default)]
    pub threshold: Option<f64>,
    #[serde(default)]
    pub measurement_kind: Option<String>,
    #[serde(default)]
    pub hysteresis: Option<f64>,
    #[serde(default)]
    pub delay_seconds: i32,
    #[serde(default = "default_warning")]
    pub severity: String,
}

fn default_true() -> bool {
    true
}
fn default_warning() -> String {
    "warning".into()
}

pub fn load(path: &Path) -> anyhow::Result<SeedFile> {
    let raw = std::fs::read_to_string(path).with_context(|| format!("lecture de {}", path.display()))?;
    serde_json::from_str(&raw).with_context(|| format!("fichier d'amorçage invalide : {}", path.display()))
}

/// Applique le fichier d'amorçage si la base n'a jamais été initialisée.
pub async fn apply_if_needed(state: &AppState) -> anyhow::Result<()> {
    let already: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM settings WHERE key = 'bootstrap')")
        .fetch_one(&state.db)
        .await?;
    if already {
        return Ok(());
    }
    let Some(path) = state.config.seed_file.clone() else {
        mark_done(state, None).await?;
        return Ok(());
    };
    if !path.exists() {
        tracing::warn!(fichier = %path.display(), "fichier d'amorçage absent : démarrage sans configuration initiale");
        mark_done(state, None).await?;
        return Ok(());
    }
    let seed = load(&path)?;
    apply(state, &seed).await?;
    mark_done(state, Some(&path.display().to_string())).await?;
    state.reload_registries().await?;
    tracing::info!(fichier = %path.display(), "configuration initiale appliquée");
    Ok(())
}

async fn mark_done(state: &AppState, source: Option<&str>) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO settings (key, value) VALUES ('bootstrap', $1) ON CONFLICT (key) DO NOTHING")
        .bind(json!({ "seeded_at": chrono::Utc::now(), "source": source }))
        .execute(&state.db)
        .await?;
    Ok(())
}

pub async fn apply(state: &AppState, seed: &SeedFile) -> anyhow::Result<()> {
    let mut tx = state.db.begin().await?;
    let mut rooms: Vec<(String, Uuid)> = Vec::new();
    for (i, room) in seed.rooms.iter().enumerate() {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO rooms (id, name, icon, sort_order) VALUES ($1, $2, $3, $4)")
            .bind(id)
            .bind(&room.name)
            .bind(&room.icon)
            .bind(i as i32)
            .execute(&mut *tx)
            .await?;
        rooms.push((room.name.clone(), id));
    }
    let room_id = |name: &Option<String>| {
        name.as_ref()
            .and_then(|n| rooms.iter().find(|(r, _)| r == n).map(|(_, id)| *id))
    };

    let mut sensors: Vec<(String, Uuid)> = Vec::new();
    let mut outdoor: Option<Uuid> = None;
    for s in &seed.sensors {
        let binding = BindingInput {
            topic: s.topic.clone(),
            include_subtopics: s.include_subtopics,
            enabled: true,
            decoder: s.decoder.clone(),
            stale_after_seconds: s.stale_after_seconds,
            offline_after_seconds: s.offline_after_seconds,
        };
        validate_binding(&binding).map_err(|e| anyhow::anyhow!("capteur « {} » invalide : {e:?}", s.name))?;
        let device_id = Uuid::new_v4();
        sqlx::query("INSERT INTO devices (id, room_id, name, kind) VALUES ($1, $2, $3, 'sensor')")
            .bind(device_id)
            .bind(room_id(&s.room))
            .bind(&s.name)
            .execute(&mut *tx)
            .await?;
        let stale = s.stale_after_seconds.unwrap_or(7200);
        sqlx::query(
            "INSERT INTO mqtt_bindings (id, device_id, topic, include_subtopics, decoder, stale_after_seconds, offline_after_seconds)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(Uuid::new_v4())
        .bind(device_id)
        .bind(&s.topic)
        .bind(s.include_subtopics)
        .bind(serde_json::to_value(&s.decoder)?)
        .bind(stale)
        .bind(s.offline_after_seconds.unwrap_or(stale * 3))
        .execute(&mut *tx)
        .await?;
        if s.outdoor {
            outdoor = Some(device_id);
        }
        sensors.push((s.name.clone(), device_id));
    }

    for (i, c) in seed.cameras.iter().enumerate() {
        let main = parse_stream_url(&c.stream_url).map_err(|e| anyhow::anyhow!("caméra « {} » : {e}", c.name))?;
        if main.username.is_some() {
            anyhow::bail!(
                "caméra « {} » : le fichier d'amorçage ne doit pas contenir d'identifiants",
                c.name
            );
        }
        let sub = c
            .substream_url
            .as_deref()
            .map(parse_stream_url)
            .transpose()
            .map_err(|e| anyhow::anyhow!("caméra « {} » : {e}", c.name))?;
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO cameras (id, name, location, room_id, stream_url, substream_url, protocol, transcode, sort_order, path_name)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(id)
        .bind(&c.name)
        .bind(&c.location)
        .bind(room_id(&c.room))
        .bind(&main.sanitized)
        .bind(sub.map(|s| s.sanitized))
        .bind(&c.protocol)
        .bind(&c.transcode)
        .bind(i as i32)
        .bind(path_name_for(id))
        .execute(&mut *tx)
        .await?;
    }

    for r in &seed.alert_rules {
        let device_id = r
            .sensor
            .as_ref()
            .and_then(|n| sensors.iter().find(|(s, _)| s == n).map(|(_, id)| *id));
        sqlx::query(
            "INSERT INTO alert_rules (id, name, kind, enabled, device_id, threshold, measurement_kind, hysteresis, delay_seconds, severity)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(Uuid::new_v4())
        .bind(&r.name)
        .bind(&r.kind)
        .bind(r.enabled)
        .bind(device_id)
        .bind(r.threshold)
        .bind(&r.measurement_kind)
        .bind(r.hysteresis)
        .bind(r.delay_seconds)
        .bind(&r.severity)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;

    if let Some(id) = outdoor {
        state
            .settings
            .modify(&state.db, Section::General, |s| s.general.outdoor_device_id = Some(id))
            .await
            .map_err(|e| anyhow::anyhow!("capteur extérieur invalide : {e}"))?;
    }
    if !seed.mqtt_discovery_filters.is_empty() {
        let filters = seed.mqtt_discovery_filters.clone();
        state
            .settings
            .modify(&state.db, Section::Mqtt, |s| s.mqtt.discovery_filters = filters)
            .await
            .map_err(|e| anyhow::anyhow!("filtres de découverte invalides : {e}"))?;
    }
    Ok(())
}

/// Vérifie qu'un fichier d'amorçage est lisible et cohérent (utilisé par les tests).
pub fn check(seed: &SeedFile) -> Result<(), String> {
    for s in &seed.sensors {
        if let Some(room) = &s.room {
            if !seed.rooms.iter().any(|r| &r.name == room) {
                return Err(format!("capteur « {} » : pièce « {room} » inconnue", s.name));
            }
        }
    }
    for r in &seed.alert_rules {
        crate::alerts::validate_rule(&crate::alerts::AlertRuleInput {
            name: r.name.clone(),
            kind: r.kind.clone(),
            enabled: r.enabled,
            device_id: None,
            camera_id: None,
            threshold: r.threshold,
            measurement_kind: r.measurement_kind.clone(),
            hysteresis: r.hysteresis,
            delay_seconds: r.delay_seconds,
            severity: r.severity.clone(),
            renotify_after_seconds: 0,
        })
        .map_err(|e| format!("règle d'alerte « {} » invalide : {e:?}", r.name))?;
    }
    for c in &seed.cameras {
        let parsed = parse_stream_url(&c.stream_url)?;
        if parsed.username.is_some() {
            return Err(format!(
                "caméra « {} » : identifiants interdits dans le fichier d'amorçage",
                c.name
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_seed_file_is_valid() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("seed/initial-setup.json");
        let seed = load(&path).unwrap();
        check(&seed).unwrap();
        assert_eq!(seed.sensors.len(), 3);
        assert_eq!(seed.cameras.len(), 1);
        let topics: Vec<&str> = seed.sensors.iter().map(|s| s.topic.as_str()).collect();
        assert_eq!(
            topics,
            vec!["ShellyHTG3/salon", "ShellyHTG3/chambre/jumeaux", "ShellyHTG3/extérieur"]
        );
        for s in &seed.sensors {
            let binding = BindingInput {
                topic: s.topic.clone(),
                include_subtopics: s.include_subtopics,
                enabled: true,
                decoder: s.decoder.clone(),
                stale_after_seconds: s.stale_after_seconds,
                offline_after_seconds: s.offline_after_seconds,
            };
            validate_binding(&binding).unwrap();
        }
    }
}
