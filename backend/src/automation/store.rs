//! Règles et exécutions en base.

use super::*;

pub(super) const SELECT_RULE: &str = "SELECT id, name, description, enabled, definition, min_interval_seconds, last_run_at, created_at, updated_at FROM automation_rules";

pub async fn list_rules(db: &PgPool) -> Result<Vec<RuleRow>, sqlx::Error> {
    sqlx::query_as(&format!("{SELECT_RULE} ORDER BY name"))
        .fetch_all(db)
        .await
}

pub async fn create_rule(db: &PgPool, input: RuleInput) -> AppResult<RuleRow> {
    validate_input(db, &input).await?;
    Ok(sqlx::query_as("INSERT INTO automation_rules (id, name, description, enabled, definition, min_interval_seconds)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING id, name, description, enabled, definition, min_interval_seconds, last_run_at, created_at, updated_at")
    .bind(Uuid::new_v4())
    .bind(input.name.trim())
    .bind(input.description.as_deref().map(str::trim).filter(|s| !s.is_empty()))
    .bind(input.enabled)
    .bind(serde_json::to_value(&input.definition).map_err(anyhow::Error::from)?)
    .bind(input.min_interval_seconds)
    .fetch_one(db)
    .await?)
}

pub async fn update_rule(db: &PgPool, id: Uuid, input: RuleInput) -> AppResult<RuleRow> {
    validate_input(db, &input).await?;
    sqlx::query_as(
        "UPDATE automation_rules SET name = $2, description = $3, enabled = $4, definition = $5, min_interval_seconds = $6, updated_at = now()
         WHERE id = $1
         RETURNING id, name, description, enabled, definition, min_interval_seconds, last_run_at, created_at, updated_at",
    )
    .bind(id)
    .bind(input.name.trim())
    .bind(input.description.as_deref().map(str::trim).filter(|s| !s.is_empty()))
    .bind(input.enabled)
    .bind(serde_json::to_value(&input.definition).map_err(anyhow::Error::from)?)
    .bind(input.min_interval_seconds)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::not_found("scénario"))
}

/// Active ou désactive une règle ; l'activation exige une définition valide.
pub async fn set_enabled(db: &PgPool, id: Uuid, enabled: bool) -> AppResult<RuleRow> {
    let rule: RuleRow = sqlx::query_as(&format!("{SELECT_RULE} WHERE id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::not_found("scénario"))?;
    if enabled {
        let def: Definition = serde_json::from_value(rule.definition.clone())
            .map_err(|e| AppError::BadRequest(format!("définition illisible : {e}")))?;
        let errors = validate_definition(&def, &load_context(db).await?);
        if !errors.is_empty() {
            return Err(AppError::Validation(errors));
        }
    }
    Ok(sqlx::query_as(
        "UPDATE automation_rules SET enabled = $2, updated_at = now() WHERE id = $1
         RETURNING id, name, description, enabled, definition, min_interval_seconds, last_run_at, created_at, updated_at",
    )
    .bind(id)
    .bind(enabled)
    .fetch_one(db)
    .await?)
}

pub async fn delete_rule(db: &PgPool, id: Uuid) -> AppResult<()> {
    let r = sqlx::query("DELETE FROM automation_rules WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("scénario"));
    }
    Ok(())
}

pub async fn list_runs(db: &PgPool, rule_id: Option<Uuid>, limit: i64) -> Result<Vec<RunRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, rule_id, started_at, finished_at, status, trigger_info, result, error FROM automation_runs
         WHERE ($1::uuid IS NULL OR rule_id = $1) ORDER BY started_at DESC LIMIT $2",
    )
    .bind(rule_id)
    .bind(limit.clamp(1, 200))
    .fetch_all(db)
    .await
}
