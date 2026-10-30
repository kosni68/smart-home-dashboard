//! Routes internes appelées par la passerelle vidéo (`/api/internal/*`) :
//! jeton du crochet de fin de morceau ([`hook_token`], dérivé de
//! `APP_SECRET_KEY`) ; routes bloquées par le serveur web frontal.

use axum::{
    extract::{FromRequestParts, State},
    http::{StatusCode, header, request::Parts},
};
use chrono::DateTime;
use serde::Deserialize;

use crate::{
    cameras::{
        mediamtx::{PRE_SEGMENT_SECONDS, hook_token, recording_path},
        recording,
    },
    crypto::sha256_hex,
    error::{ApiQuery, AppError, AppResult},
    state::AppState,
};

/// Requête de la passerelle vidéo (`Authorization: Bearer …`).
pub struct MediaGateway;

impl FromRequestParts<AppState> for MediaGateway {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let provided = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::trim);
        match provided {
            Some(token) if same_secret(token, &hook_token(state.config.secret_key.expose())) => Ok(Self),
            _ => Err(AppError::Unauthorized),
        }
    }
}

/// Comparaison en temps constant (condensats de longueur fixe).
fn same_secret(provided: &str, expected: &str) -> bool {
    let (a, b) = (sha256_hex(provided), sha256_hex(expected));
    a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[derive(Debug, Deserialize)]
pub struct SegmentQuery {
    /// Chemin du tampon de pré-enregistrement (`cam-…-pre`).
    pub path: String,
    /// Fin du morceau (secondes depuis l'époque Unix, date du fichier).
    pub end: i64,
    /// Durée du morceau en secondes (`MTX_SEGMENT_DURATION`).
    #[serde(default)]
    pub duration: Option<String>,
}

/// Durée transmise par la passerelle (« 4 », « 4.016 » ou « 4.016s ») ; à
/// défaut, la durée nominale d'un morceau.
pub fn segment_duration(raw: Option<&str>) -> f64 {
    raw.map(|d| d.trim().trim_end_matches('s'))
        .and_then(|d| d.parse::<f64>().ok())
        .filter(|d| d.is_finite() && (0.0..=3600.0).contains(d))
        .unwrap_or(f64::from(PRE_SEGMENT_SECONDS))
}

/// Crochet de fin de morceau : 200 (sans contenu, réponse la plus sûre pour
/// le `wget` de busybox) si le morceau recouvre un enregistrement — la
/// passerelle le conserve —, 404 sinon.
pub async fn recording_segment(
    State(state): State<AppState>,
    _: MediaGateway,
    ApiQuery(q): ApiQuery<SegmentQuery>,
) -> AppResult<StatusCode> {
    let camera_path = q
        .path
        .strip_suffix("-pre")
        .filter(|p| p.starts_with("cam-"))
        .ok_or_else(|| AppError::BadRequest("chemin de tampon « cam-…-pre » attendu".into()))?;
    let end =
        DateTime::from_timestamp(q.end, 0).ok_or_else(|| AppError::BadRequest("fin de morceau invalide".into()))?;
    let duration = segment_duration(q.duration.as_deref());
    if recording::keeps_segment(&state.db, &recording_path(camera_path), end, duration).await? {
        Ok(StatusCode::OK)
    } else {
        Err(AppError::NotFound("morceau hors enregistrement".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_from_the_gateway_are_parsed_leniently() {
        assert_eq!(segment_duration(Some("4")), 4.0);
        assert_eq!(segment_duration(Some("4.016s")), 4.016);
        assert_eq!(segment_duration(Some("n/a")), f64::from(PRE_SEGMENT_SECONDS));
        assert_eq!(segment_duration(None), f64::from(PRE_SEGMENT_SECONDS));
    }
}
