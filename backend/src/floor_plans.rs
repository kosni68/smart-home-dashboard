//! Plans de la maison : une image par niveau et l'emplacement des
//! équipements (capteurs, volets, prises) et des caméras, affichés avec leurs
//! valeurs en direct par l'interface.
//!
//! Les positions sont des fractions (0 à 1) de la largeur et de la hauteur de
//! l'image : elles restent justes quelle que soit la taille d'affichage.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool, types::Json};
use uuid::Uuid;

use crate::error::{AppError, AppResult, Validator};

/// Taille maximale d'une image de plan.
pub const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;
const MAX_ITEMS: usize = 200;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    /// Équipement (capteur, volet, prise...).
    Device,
    Camera,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlanItem {
    pub kind: ItemKind,
    pub id: Uuid,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct FloorPlan {
    pub id: Uuid,
    pub name: String,
    pub sort_order: i32,
    pub items: Json<Vec<PlanItem>>,
    pub image_type: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlanInput {
    pub name: String,
    #[serde(default)]
    pub sort_order: Option<i32>,
    #[serde(default)]
    pub items: Option<Vec<PlanItem>>,
}

const COLUMNS: &str = "id, name, sort_order, items, image_type, created_at, updated_at";

/// Type MIME d'après la signature du fichier (le type déclaré n'est pas cru).
pub fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Validation du nom et des emplacements ; `known` : éléments existants.
pub fn validate(input: &PlanInput, known: &HashSet<(ItemKind, Uuid)>) -> AppResult<()> {
    let mut v = Validator::new();
    v.name("name", &input.name, 80);
    if let Some(items) = &input.items {
        v.check(
            items.len() <= MAX_ITEMS,
            "items",
            format!("{MAX_ITEMS} éléments maximum"),
        );
        let mut seen = HashSet::new();
        for (i, item) in items.iter().enumerate() {
            let (field, id_field) = (format!("items.{i}"), format!("items.{i}.id"));
            v.check(
                [item.x, item.y]
                    .iter()
                    .all(|c| c.is_finite() && (0.0..=1.0).contains(c)),
                &field,
                "position hors du plan",
            );
            if !known.contains(&(item.kind, item.id)) {
                v.add(&id_field, "élément introuvable");
            } else if !seen.insert((item.kind, item.id)) {
                v.add(&id_field, "élément déjà placé sur ce plan");
            }
        }
    }
    v.finish()
}

async fn known_items(db: &PgPool) -> Result<HashSet<(ItemKind, Uuid)>, sqlx::Error> {
    let devices: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM devices").fetch_all(db).await?;
    let cameras: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM cameras").fetch_all(db).await?;
    Ok(devices
        .into_iter()
        .map(|id| (ItemKind::Device, id))
        .chain(cameras.into_iter().map(|id| (ItemKind::Camera, id)))
        .collect())
}

pub async fn list(db: &PgPool) -> Result<Vec<FloorPlan>, sqlx::Error> {
    sqlx::query_as(&format!("SELECT {COLUMNS} FROM floor_plans ORDER BY sort_order, name"))
        .fetch_all(db)
        .await
}

pub async fn create(db: &PgPool, input: PlanInput) -> AppResult<FloorPlan> {
    validate(&input, &known_items(db).await?)?;
    Ok(sqlx::query_as(&format!(
        "INSERT INTO floor_plans (id, name, sort_order, items) VALUES ($1, $2, $3, $4) RETURNING {COLUMNS}"
    ))
    .bind(Uuid::new_v4())
    .bind(input.name.trim())
    .bind(input.sort_order.unwrap_or(0))
    .bind(Json(input.items.unwrap_or_default()))
    .fetch_one(db)
    .await?)
}

/// Mise à jour ; les emplacements ne sont remplacés que s'ils sont fournis.
pub async fn update(db: &PgPool, id: Uuid, input: PlanInput) -> AppResult<FloorPlan> {
    validate(&input, &known_items(db).await?)?;
    sqlx::query_as(&format!(
        "UPDATE floor_plans SET name = $2, sort_order = COALESCE($3, sort_order), items = COALESCE($4, items), updated_at = now()
         WHERE id = $1 RETURNING {COLUMNS}"
    ))
    .bind(id)
    .bind(input.name.trim())
    .bind(input.sort_order)
    .bind(input.items.map(Json))
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::not_found("plan"))
}

pub async fn delete(db: &PgPool, id: Uuid) -> AppResult<()> {
    let r = sqlx::query("DELETE FROM floor_plans WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("plan"));
    }
    Ok(())
}

pub async fn set_image(db: &PgPool, id: Uuid, bytes: &[u8]) -> AppResult<FloorPlan> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(AppError::BadRequest(format!(
            "image trop volumineuse ({} Mo maximum)",
            MAX_IMAGE_BYTES / 1024 / 1024
        )));
    }
    let content_type = sniff_image(bytes)
        .ok_or_else(|| AppError::BadRequest("format d'image non pris en charge (PNG, JPEG ou WebP)".into()))?;
    sqlx::query_as(&format!(
        "UPDATE floor_plans SET image = $2, image_type = $3, updated_at = now() WHERE id = $1 RETURNING {COLUMNS}"
    ))
    .bind(id)
    .bind(bytes)
    .bind(content_type)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::not_found("plan"))
}

pub async fn image(db: &PgPool, id: Uuid) -> Result<Option<(String, Vec<u8>)>, sqlx::Error> {
    let row: Option<(Option<String>, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT image_type, image FROM floor_plans WHERE id = $1")
            .bind(id)
            .fetch_optional(db)
            .await?;
    Ok(row.and_then(|(t, bytes)| Some((t?, bytes?))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_are_identified_by_their_signature() {
        assert_eq!(sniff_image(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(sniff_image(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(sniff_image(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff_image(b"<svg xmlns=..."), None, "SVG refusé (scripts possibles)");
        assert_eq!(sniff_image(b""), None);
    }

    #[test]
    fn items_must_exist_and_stay_on_the_plan() {
        let sensor = Uuid::new_v4();
        let known: HashSet<_> = [(ItemKind::Device, sensor)].into();
        let input = |items: Vec<PlanItem>| PlanInput {
            name: "Rez-de-chaussée".into(),
            sort_order: None,
            items: Some(items),
        };
        let item = |kind, id, x, y| PlanItem { kind, id, x, y };
        assert!(validate(&input(vec![item(ItemKind::Device, sensor, 0.2, 0.9)]), &known).is_ok());
        let errors = |items| match validate(&input(items), &known) {
            Err(AppError::Validation(f)) => f.into_iter().map(|e| e.field).collect::<Vec<_>>(),
            other => panic!("{:?}", other.is_ok()),
        };
        assert_eq!(errors(vec![item(ItemKind::Device, sensor, 1.2, 0.5)]), ["items.0"]);
        assert_eq!(errors(vec![item(ItemKind::Camera, sensor, 0.5, 0.5)]), ["items.0.id"]);
        assert_eq!(
            errors(vec![
                item(ItemKind::Device, sensor, 0.1, 0.1),
                item(ItemKind::Device, sensor, 0.2, 0.2)
            ]),
            ["items.1.id"]
        );
    }
}
