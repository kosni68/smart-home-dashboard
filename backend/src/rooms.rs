//! Pièces de la maison.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::error::{AppError, AppResult, Validator};

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Room {
    pub id: Uuid,
    pub name: String,
    pub icon: Option<String>,
    pub sort_order: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RoomInput {
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub sort_order: Option<i32>,
}

pub(crate) fn validate(input: &RoomInput) -> AppResult<()> {
    let mut v = Validator::new();
    v.name("name", &input.name, 80);
    if let Some(icon) = &input.icon {
        v.check(
            icon.len() <= 40 && icon.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
            "icon",
            "identifiant d'icône invalide",
        );
    }
    v.finish()
}

pub async fn list(db: &PgPool) -> Result<Vec<Room>, sqlx::Error> {
    sqlx::query_as("SELECT id, name, icon, sort_order, created_at, updated_at FROM rooms ORDER BY sort_order, name")
        .fetch_all(db)
        .await
}

pub async fn create(db: &PgPool, input: RoomInput) -> AppResult<Room> {
    validate(&input)?;
    let sort_order = match input.sort_order {
        Some(s) => s,
        None => {
            sqlx::query_scalar("SELECT COALESCE(max(sort_order), 0) + 1 FROM rooms")
                .fetch_one(db)
                .await?
        }
    };
    Ok(sqlx::query_as(
        "INSERT INTO rooms (id, name, icon, sort_order) VALUES ($1, $2, $3, $4)
         RETURNING id, name, icon, sort_order, created_at, updated_at",
    )
    .bind(Uuid::new_v4())
    .bind(input.name.trim())
    .bind(input.icon.filter(|i| !i.is_empty()))
    .bind(sort_order)
    .fetch_one(db)
    .await?)
}

pub async fn update(db: &PgPool, id: Uuid, input: RoomInput) -> AppResult<Room> {
    validate(&input)?;
    sqlx::query_as(
        "UPDATE rooms SET name = $2, icon = $3, sort_order = COALESCE($4, sort_order), updated_at = now()
         WHERE id = $1 RETURNING id, name, icon, sort_order, created_at, updated_at",
    )
    .bind(id)
    .bind(input.name.trim())
    .bind(input.icon.filter(|i| !i.is_empty()))
    .bind(input.sort_order)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::not_found("pièce"))
}

/// Suppression : les équipements et caméras de la pièce sont conservés
/// (ils deviennent « sans pièce »).
pub async fn delete(db: &PgPool, id: Uuid) -> AppResult<()> {
    let result = sqlx::query("DELETE FROM rooms WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("pièce"));
    }
    Ok(())
}
