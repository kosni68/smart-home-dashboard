//! Export et import de la configuration (administrateurs), voir
//! [`crate::config_transfer`].

use axum::{Json, extract::State};
use serde::Deserialize;

use crate::{
    auth::Admin,
    config_transfer::{self, ConfigFile, ImportReport, ImportRequest},
    crypto::PASSPHRASE_MIN_CHARS,
    error::{ApiJson, AppError, AppResult},
    events::{Category, NewEvent, Severity},
    state::AppState,
};

/// Volontairement sans `Debug` (phrase de passe).
#[derive(Default, Deserialize)]
pub struct ExportInput {
    /// Inclut les mots de passe et jetons, chiffrés par cette phrase de passe.
    #[serde(default)]
    pub passphrase: Option<String>,
}

pub async fn export(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<ExportInput>,
) -> AppResult<Json<ConfigFile>> {
    let passphrase = input.passphrase.filter(|p| !p.is_empty());
    if let Some(p) = &passphrase {
        let len = p.chars().count();
        if !(PASSPHRASE_MIN_CHARS..=256).contains(&len) {
            return Err(AppError::field(
                "passphrase",
                format!("entre {PASSPHRASE_MIN_CHARS} et 256 caractères"),
            ));
        }
    }
    let file = config_transfer::export(&state, passphrase.as_deref()).await?;
    state.events.emit(NewEvent::new(
        if passphrase.is_some() {
            Category::Security
        } else {
            Category::Config
        },
        Severity::Info,
        format!("user:{}", user.username),
        if passphrase.is_some() {
            "Configuration exportée avec les mots de passe (chiffrés par une phrase de passe)"
        } else {
            "Configuration exportée (sans mots de passe)"
        },
    ));
    Ok(Json(file))
}

pub async fn import(
    State(state): State<AppState>,
    Admin(user): Admin,
    ApiJson(input): ApiJson<ImportRequest>,
) -> AppResult<Json<ImportReport>> {
    Ok(Json(config_transfer::import(&state, input, &user.username).await?))
}
