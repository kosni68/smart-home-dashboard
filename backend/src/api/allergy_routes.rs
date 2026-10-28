//! Journal des allergies du compte connecté, avec l'historique des pollens.

use axum::{Json, extract::State, http::StatusCode};
use chrono::{Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    allergies::{self, EntryInput, JournalEntry, MAX_RANGE_DAYS},
    auth::Authenticated,
    error::{ApiJson, ApiPath, ApiQuery, AppError, AppResult},
    pollen::{self, PollenDay},
    state::AppState,
};

fn local_today(state: &AppState) -> NaiveDate {
    let tz: chrono_tz::Tz = state
        .settings
        .get()
        .general
        .timezone
        .parse()
        .unwrap_or(chrono_tz::Europe::Paris);
    Utc::now().with_timezone(&tz).date_naive()
}

#[derive(Debug, Deserialize)]
pub struct JournalQuery {
    #[serde(default)]
    pub from: Option<NaiveDate>,
    #[serde(default)]
    pub to: Option<NaiveDate>,
}

#[derive(Debug, Serialize)]
pub struct JournalResponse {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub entries: Vec<JournalEntry>,
    /// Pics de pollens enregistrés sur la période.
    pub pollen: Vec<PollenDay>,
}

/// Ressentis et pollens d'une période (par défaut : les 30 derniers jours).
pub async fn list(
    State(state): State<AppState>,
    Authenticated(user): Authenticated,
    ApiQuery(q): ApiQuery<JournalQuery>,
) -> AppResult<Json<JournalResponse>> {
    let to = q.to.unwrap_or_else(|| local_today(&state));
    let from = q.from.unwrap_or(to - Duration::days(30));
    if from > to {
        return Err(AppError::field("from", "la date de début doit précéder la date de fin"));
    }
    if (to - from).num_days() >= MAX_RANGE_DAYS {
        return Err(AppError::field(
            "from",
            format!("période limitée à {MAX_RANGE_DAYS} jours"),
        ));
    }
    Ok(Json(JournalResponse {
        from,
        to,
        entries: allergies::list(&state.db, user.id, from, to).await?,
        pollen: pollen::history(&state.db, from, to).await?,
    }))
}

pub async fn upsert(
    State(state): State<AppState>,
    Authenticated(user): Authenticated,
    ApiPath(day): ApiPath<NaiveDate>,
    ApiJson(input): ApiJson<EntryInput>,
) -> AppResult<Json<JournalEntry>> {
    let today = local_today(&state);
    Ok(Json(allergies::upsert(&state.db, user.id, day, input, today).await?))
}

pub async fn delete(
    State(state): State<AppState>,
    Authenticated(user): Authenticated,
    ApiPath(day): ApiPath<NaiveDate>,
) -> AppResult<StatusCode> {
    allergies::delete(&state.db, user.id, day).await?;
    Ok(StatusCode::NO_CONTENT)
}
