//! Journal des allergies : ressenti quotidien de chaque compte (intensité,
//! symptômes, traitement, note), affiché avec les pics de pollens du jour.

use std::collections::HashSet;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::error::{AppError, AppResult, Validator};

/// Symptômes proposés (libellés dans l'interface).
pub const SYMPTOMS: [&str; 10] = [
    "sneezing",
    "runny_nose",
    "blocked_nose",
    "itchy_eyes",
    "itchy_throat",
    "cough",
    "breathing",
    "skin",
    "fatigue",
    "headache",
];

/// Intensité maximale (0 : aucune gêne, 4 : très forte).
pub const MAX_SEVERITY: i16 = 4;
const MAX_NOTE_CHARS: usize = 1000;
/// Période maximale d'une consultation.
pub const MAX_RANGE_DAYS: i64 = 366;

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct JournalEntry {
    pub day: NaiveDate,
    pub severity: i16,
    pub symptoms: Vec<String>,
    pub medication: bool,
    pub note: Option<String>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EntryInput {
    pub severity: i16,
    #[serde(default)]
    pub symptoms: Vec<String>,
    #[serde(default)]
    pub medication: bool,
    #[serde(default)]
    pub note: Option<String>,
}

const COLUMNS: &str = "day, severity, symptoms, medication, note, updated_at";

/// Validation ; `today` : date locale du jour (pas de saisie anticipée).
pub fn validate(day: NaiveDate, input: &EntryInput, today: NaiveDate) -> AppResult<()> {
    let mut v = Validator::new();
    v.check(day <= today, "day", "impossible de noter un jour à venir");
    v.check(
        day >= NaiveDate::from_ymd_opt(2000, 1, 1).expect("date valide"),
        "day",
        "date trop ancienne",
    );
    v.check(
        (0..=MAX_SEVERITY).contains(&input.severity),
        "severity",
        format!("intensité de 0 à {MAX_SEVERITY}"),
    );
    let mut seen = HashSet::new();
    for (i, s) in input.symptoms.iter().enumerate() {
        if !SYMPTOMS.contains(&s.as_str()) {
            v.add(&format!("symptoms.{i}"), "symptôme inconnu");
        } else if !seen.insert(s) {
            v.add(&format!("symptoms.{i}"), "symptôme en double");
        }
    }
    if let Some(note) = &input.note {
        v.check(
            note.trim().chars().count() <= MAX_NOTE_CHARS,
            "note",
            format!("{MAX_NOTE_CHARS} caractères maximum"),
        );
    }
    v.finish()
}

pub async fn list(db: &PgPool, user: Uuid, from: NaiveDate, to: NaiveDate) -> Result<Vec<JournalEntry>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM allergy_journal WHERE user_id = $1 AND day BETWEEN $2 AND $3 ORDER BY day"
    ))
    .bind(user)
    .bind(from)
    .bind(to)
    .fetch_all(db)
    .await
}

/// Crée ou remplace le ressenti d'un jour.
pub async fn upsert(
    db: &PgPool,
    user: Uuid,
    day: NaiveDate,
    input: EntryInput,
    today: NaiveDate,
) -> AppResult<JournalEntry> {
    validate(day, &input, today)?;
    let note = input.note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    Ok(sqlx::query_as(&format!(
        "INSERT INTO allergy_journal (user_id, day, severity, symptoms, medication, note) VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (user_id, day) DO UPDATE SET severity = EXCLUDED.severity, symptoms = EXCLUDED.symptoms,
             medication = EXCLUDED.medication, note = EXCLUDED.note, updated_at = now()
         RETURNING {COLUMNS}"
    ))
    .bind(user)
    .bind(day)
    .bind(input.severity)
    .bind(input.symptoms)
    .bind(input.medication)
    .bind(note)
    .fetch_one(db)
    .await?)
}

pub async fn delete(db: &PgPool, user: Uuid, day: NaiveDate) -> AppResult<()> {
    let r = sqlx::query("DELETE FROM allergy_journal WHERE user_id = $1 AND day = $2")
        .bind(user)
        .bind(day)
        .execute(db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("ressenti"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn fields(day: NaiveDate, input: &EntryInput) -> Vec<String> {
        match validate(day, input, date(2026, 4, 12)) {
            Ok(()) => vec![],
            Err(AppError::Validation(f)) => f.into_iter().map(|e| e.field).collect(),
            Err(other) => panic!("{other}"),
        }
    }

    #[test]
    fn entries_are_validated() {
        let input = |severity, symptoms: &[&str], note: Option<String>| EntryInput {
            severity,
            symptoms: symptoms.iter().map(|s| s.to_string()).collect(),
            medication: false,
            note,
        };
        let today = date(2026, 4, 12);
        assert!(
            fields(
                today,
                &input(3, &["sneezing", "itchy_eyes"], Some("Balade en forêt".into()))
            )
            .is_empty()
        );
        assert!(fields(date(2026, 3, 1), &input(0, &[], None)).is_empty());
        assert_eq!(fields(date(2026, 4, 13), &input(1, &[], None)), ["day"]);
        assert_eq!(fields(today, &input(5, &[], None)), ["severity"]);
        assert_eq!(fields(today, &input(-1, &[], None)), ["severity"]);
        assert_eq!(
            fields(today, &input(2, &["sneezing", "grattage", "sneezing"], None)),
            ["symptoms.1", "symptoms.2"]
        );
        assert_eq!(fields(today, &input(2, &[], Some("x".repeat(1001)))), ["note"]);
    }
}
