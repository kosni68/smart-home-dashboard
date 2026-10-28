//! Mode de la maison (présent, absent, vacances) : état global affiché dans
//! l'interface et utilisé par les scénarios (déclencheur, condition, action).
//!
//! Persisté dans la table `settings` sous la clé `house_mode`. Un changement
//! demandé par un scénario ne déclenche pas d'autre scénario (pas de boucle).

use std::sync::RwLock;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::{
    error::AppResult,
    events::{Category, NewEvent, Severity},
    state::AppState,
};

const SETTINGS_KEY: &str = "house_mode";

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum HouseMode {
    #[default]
    Home,
    Away,
    Vacation,
}

impl HouseMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Home => "Présent",
            Self::Away => "Absent",
            Self::Vacation => "Vacances",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HouseState {
    pub mode: HouseMode,
    pub since: DateTime<Utc>,
    /// Auteur du dernier changement (`user:…`, `automation:…`).
    pub changed_by: String,
}

impl Default for HouseState {
    fn default() -> Self {
        Self {
            mode: HouseMode::Home,
            since: Utc::now(),
            changed_by: "system".into(),
        }
    }
}

pub struct HouseService {
    state: RwLock<HouseState>,
}

impl HouseService {
    pub async fn load(db: &PgPool) -> Result<Self, sqlx::Error> {
        let stored: Option<Value> = sqlx::query_scalar("SELECT value FROM settings WHERE key = $1")
            .bind(SETTINGS_KEY)
            .fetch_optional(db)
            .await?;
        let state = match stored.map(serde_json::from_value::<HouseState>) {
            Some(Ok(s)) => s,
            Some(Err(e)) => {
                tracing::warn!(erreur = %e, "mode de la maison illisible, « présent » utilisé");
                HouseState::default()
            }
            None => HouseState::default(),
        };
        Ok(Self {
            state: RwLock::new(state),
        })
    }

    pub fn get(&self) -> HouseState {
        self.state.read().expect("verrou mode maison").clone()
    }

    pub fn mode(&self) -> HouseMode {
        self.state.read().expect("verrou mode maison").mode
    }
}

/// Change le mode : persistance, journal, temps réel et déclencheurs des
/// scénarios. Sans effet si le mode demandé est déjà actif.
pub async fn set_mode(app: &AppState, mode: HouseMode, source: &str) -> AppResult<HouseState> {
    let previous = app.house.get();
    if previous.mode == mode {
        return Ok(previous);
    }
    let next = HouseState {
        mode,
        since: Utc::now(),
        changed_by: source.to_string(),
    };
    sqlx::query(
        "INSERT INTO settings (key, value, updated_at) VALUES ($1, $2, now())
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = now()",
    )
    .bind(SETTINGS_KEY)
    .bind(serde_json::to_value(&next).map_err(anyhow::Error::from)?)
    .execute(&app.db)
    .await?;
    *app.house.state.write().expect("verrou mode maison") = next.clone();
    app.events.emit(
        NewEvent::new(
            Category::System,
            Severity::Info,
            source,
            format!(
                "Mode de la maison : {} (auparavant {})",
                mode.label(),
                previous.mode.label().to_lowercase()
            ),
        )
        .details(json!({ "mode": mode, "previous": previous.mode })),
    );
    app.hub.publish("house_mode", &next);
    if !source.starts_with("automation") {
        app.automation.notify_house_mode(mode, previous.mode);
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_serialize_in_snake_case() {
        assert_eq!(serde_json::to_value(HouseMode::Vacation).unwrap(), json!("vacation"));
        let parsed: HouseState = serde_json::from_value(json!({
            "mode": "away", "since": "2026-10-27T08:00:00Z", "changed_by": "user:nico"
        }))
        .unwrap();
        assert_eq!(parsed.mode, HouseMode::Away);
        assert_eq!(HouseMode::default(), HouseMode::Home);
    }
}
