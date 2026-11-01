//! Appareils d'affichage (navigateurs, tablettes murales, applications
//! installées) et leur personnalisation : thème, dispositions des blocs,
//! préférences du kiosque, colonnes des caméras...
//!
//! L'interface garde ces préférences dans le navigateur et les enregistre ici
//! sous l'identifiant tiré au hasard par l'appareil : elles sont restaurées au
//! retour sur l'appareil et peuvent être copiées d'un appareil à l'autre. Leur
//! contenu est opaque pour le serveur : des valeurs texte rangées sous les
//! clés du stockage du navigateur (`shd-…`), bornées en nombre et en taille.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool, types::Json};
use uuid::Uuid;

use crate::error::{AppError, AppResult, Validator};

/// Nombre maximal d'appareils enregistrés.
pub const MAX_DEVICES: i64 = 200;
/// Nombre maximal de préférences par appareil.
pub const MAX_PREFS: usize = 32;
/// Taille maximale d'une préférence, en caractères.
pub const MAX_PREF_CHARS: usize = 16 * 1024;
const MAX_KEY_CHARS: usize = 64;

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct DisplayDevice {
    pub id: Uuid,
    pub name: String,
    pub user_agent: Option<String>,
    pub prefs: Json<BTreeMap<String, String>>,
    pub created_at: DateTime<Utc>,
    /// Date du dernier enregistrement : révision des préférences.
    pub updated_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
}

/// Appareil sans ses préférences (liste).
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct DisplayDeviceSummary {
    pub id: Uuid,
    pub name: String,
    pub user_agent: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DisplayDeviceInput {
    pub name: String,
    pub prefs: BTreeMap<String, String>,
}

const COLUMNS: &str = "id, name, user_agent, prefs, created_at, updated_at, last_seen_at";
const SUMMARY_COLUMNS: &str = "id, name, user_agent, created_at, updated_at, last_seen_at";

/// Clé du stockage du navigateur : `shd-` suivi de minuscules, chiffres et tirets.
fn valid_key(key: &str) -> bool {
    key.len() <= MAX_KEY_CHARS
        && key.strip_prefix("shd-").is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

pub fn validate(input: &DisplayDeviceInput) -> AppResult<()> {
    let mut v = Validator::new();
    v.name("name", &input.name, 80);
    v.check(
        input.prefs.len() <= MAX_PREFS,
        "prefs",
        format!("{MAX_PREFS} préférences maximum"),
    );
    v.check(
        input.prefs.keys().all(|k| valid_key(k)),
        "prefs",
        "clés attendues : shd- suivi de minuscules, chiffres et tirets",
    );
    for (key, value) in input.prefs.iter().filter(|(k, _)| valid_key(k)) {
        v.check(
            value.chars().count() <= MAX_PREF_CHARS,
            &format!("prefs.{key}"),
            format!("{MAX_PREF_CHARS} caractères maximum"),
        );
    }
    v.finish()
}

/// Appareils, du plus récemment utilisé au plus ancien.
pub async fn list(db: &PgPool) -> Result<Vec<DisplayDeviceSummary>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {SUMMARY_COLUMNS} FROM display_devices ORDER BY last_seen_at DESC, name"
    ))
    .fetch_all(db)
    .await
}

/// Préférences de l'appareil ; `seen` : lues par l'appareil lui-même à
/// l'ouverture de l'interface (date de dernière utilisation), et non pour
/// être copiées sur un autre.
pub async fn get(db: &PgPool, id: Uuid, seen: bool) -> AppResult<DisplayDevice> {
    let sql = if seen {
        format!("UPDATE display_devices SET last_seen_at = now() WHERE id = $1 RETURNING {COLUMNS}")
    } else {
        format!("SELECT {COLUMNS} FROM display_devices WHERE id = $1")
    };
    sqlx::query_as(&sql)
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::not_found("appareil"))
}

/// Enregistre l'appareil au premier appel, puis remplace son nom et toutes
/// ses préférences.
pub async fn save(
    db: &PgPool,
    id: Uuid,
    input: DisplayDeviceInput,
    user_agent: Option<&str>,
) -> AppResult<DisplayDevice> {
    validate(&input)?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM display_devices WHERE id = $1)")
        .bind(id)
        .fetch_one(db)
        .await?;
    if !exists {
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM display_devices")
            .fetch_one(db)
            .await?;
        if count >= MAX_DEVICES {
            return Err(AppError::Conflict(format!(
                "{MAX_DEVICES} appareils enregistrés au maximum : supprimez ceux qui ne servent plus"
            )));
        }
    }
    let user_agent: Option<String> = user_agent.map(|ua| ua.chars().take(256).collect());
    Ok(sqlx::query_as(&format!(
        "INSERT INTO display_devices (id, name, user_agent, prefs) VALUES ($1, $2, $3, $4)
         ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name,
             user_agent = COALESCE(EXCLUDED.user_agent, display_devices.user_agent),
             prefs = EXCLUDED.prefs, updated_at = now(), last_seen_at = now()
         RETURNING {COLUMNS}"
    ))
    .bind(id)
    .bind(input.name.trim())
    .bind(user_agent)
    .bind(Json(&input.prefs))
    .fetch_one(db)
    .await?)
}

pub async fn delete(db: &PgPool, id: Uuid) -> AppResult<()> {
    let r = sqlx::query("DELETE FROM display_devices WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("appareil"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(prefs: &[(&str, &str)]) -> DisplayDeviceInput {
        DisplayDeviceInput {
            name: "Tablette cuisine".into(),
            prefs: prefs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        }
    }

    fn fields(result: AppResult<()>) -> Vec<String> {
        match result {
            Err(AppError::Validation(errors)) => errors.into_iter().map(|e| e.field).collect(),
            other => panic!("erreur de validation attendue : {other:?}"),
        }
    }

    #[test]
    fn keys_are_browser_storage_keys() {
        assert!(valid_key("shd-theme"));
        assert!(valid_key("shd-overview-layout"));
        assert!(valid_key("shd-kiosk2"));
        assert!(!valid_key("shd-"));
        assert!(!valid_key("theme"));
        assert!(!valid_key("shd-Theme"));
        assert!(!valid_key("shd-thème"));
        assert!(!valid_key("shd-a_b"));
        assert!(!valid_key(&format!("shd-{}", "a".repeat(61))));
    }

    #[test]
    fn prefs_are_bounded_in_number_and_size() {
        assert!(validate(&input(&[("shd-theme", "dark"), ("shd-style", "geek")])).is_ok());
        assert!(validate(&input(&[])).is_ok());

        let big = "x".repeat(MAX_PREF_CHARS + 1);
        assert_eq!(fields(validate(&input(&[("shd-kiosk", &big)]))), ["prefs.shd-kiosk"]);
        assert_eq!(fields(validate(&input(&[("token", "x")]))), ["prefs"]);

        let mut many = input(&[]);
        many.prefs = (0..=MAX_PREFS).map(|i| (format!("shd-k{i}"), String::new())).collect();
        assert_eq!(fields(validate(&many)), ["prefs"]);

        let mut unnamed = input(&[]);
        unnamed.name = "  ".into();
        assert_eq!(fields(validate(&unnamed)), ["name"]);
    }
}
