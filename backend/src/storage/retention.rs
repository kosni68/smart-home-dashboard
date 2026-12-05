//! Agrégation horaire et purge des historiques selon la rétention configurée.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;

use crate::{events::Category, settings::RetentionSettings, state::AppState, storage::describe_db_error};

#[derive(Debug, Default, Clone, Serialize)]
pub struct RetentionReport {
    pub aggregated_buckets: u64,
    pub raw_deleted: u64,
    pub hourly_deleted: u64,
    pub events_deleted: u64,
    pub alerts_deleted: u64,
    pub commands_deleted: u64,
    pub runs_deleted: u64,
    pub sessions_deleted: u64,
    pub locations_deleted: u64,
}

impl RetentionReport {
    pub fn total_deleted(&self) -> u64 {
        self.raw_deleted
            + self.hourly_deleted
            + self.events_deleted
            + self.alerts_deleted
            + self.commands_deleted
            + self.runs_deleted
            + self.locations_deleted
    }
}

/// Agrège en heures complètes les mesures brutes depuis `since`.
pub async fn aggregate_hourly(db: &PgPool, since: DateTime<Utc>) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(
        "INSERT INTO measurements_hourly (device_id, kind, bucket, avg_value, min_value, max_value, sample_count, unit)
         SELECT device_id, kind, date_trunc('hour', ts), avg(value), min(value), max(value), count(*)::int, max(unit)
         FROM measurements
         WHERE ts >= date_trunc('hour', $1::timestamptz) AND ts < date_trunc('hour', now())
         GROUP BY device_id, kind, date_trunc('hour', ts)
         ON CONFLICT (device_id, kind, bucket) DO UPDATE SET
             avg_value = EXCLUDED.avg_value, min_value = EXCLUDED.min_value, max_value = EXCLUDED.max_value,
             sample_count = EXCLUDED.sample_count, unit = EXCLUDED.unit",
    )
    .bind(since)
    .execute(db)
    .await?;
    Ok(result.rows_affected())
}

pub async fn apply_retention(db: &PgPool, r: &RetentionSettings) -> Result<RetentionReport, sqlx::Error> {
    let mut report = RetentionReport::default();
    let raw_cutoff = Utc::now() - chrono::Duration::days(r.raw_measurements_days.into());
    // Garantit que les heures supprimées ont bien été agrégées.
    report.aggregated_buckets = aggregate_hourly(db, raw_cutoff - chrono::Duration::days(2)).await?;

    let days = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
    report.raw_deleted = sqlx::query("DELETE FROM measurements WHERE ts < date_trunc('hour', $1::timestamptz)")
        .bind(raw_cutoff)
        .execute(db)
        .await?
        .rows_affected();
    report.hourly_deleted =
        sqlx::query("DELETE FROM measurements_hourly WHERE bucket < now() - make_interval(days => $1)")
            .bind(days(r.hourly_measurements_days))
            .execute(db)
            .await?
            .rows_affected();
    report.events_deleted = sqlx::query("DELETE FROM events WHERE ts < now() - make_interval(days => $1)")
        .bind(days(r.events_days))
        .execute(db)
        .await?
        .rows_affected();
    report.alerts_deleted = sqlx::query(
        "DELETE FROM alerts WHERE resolved_at IS NOT NULL AND resolved_at < now() - make_interval(days => $1)",
    )
    .bind(days(r.alerts_days))
    .execute(db)
    .await?
    .rows_affected();
    report.commands_deleted =
        sqlx::query("DELETE FROM device_commands WHERE requested_at < now() - make_interval(days => $1)")
            .bind(days(r.commands_days))
            .execute(db)
            .await?
            .rows_affected();
    report.runs_deleted =
        sqlx::query("DELETE FROM automation_runs WHERE started_at < now() - make_interval(days => $1)")
            .bind(days(r.automation_runs_days))
            .execute(db)
            .await?
            .rows_affected();
    report.sessions_deleted = sqlx::query("DELETE FROM sessions WHERE expires_at < now()")
        .execute(db)
        .await?
        .rows_affected();
    report.locations_deleted = crate::location::purge(db, r.location_points_days).await?;
    Ok(report)
}

pub async fn run_retention(state: AppState, shutdown: CancellationToken) {
    // Premier passage peu après le démarrage : agrégation de toute la période brute.
    tokio::select! {
        _ = tokio::time::sleep(Duration::from_secs(60)) => {}
        _ = shutdown.cancelled() => return,
    }
    let raw_days = state.settings.get().retention.raw_measurements_days;
    if let Err(err) = aggregate_hourly(&state.db, Utc::now() - chrono::Duration::days(i64::from(raw_days) + 1)).await {
        tracing::warn!(erreur = %describe_db_error(&err), "agrégation initiale impossible");
    }
    let mut interval = tokio::time::interval(Duration::from_secs(3600));
    loop {
        tokio::select! {
            _ = interval.tick() => {}
            _ = shutdown.cancelled() => return,
        }
        if let Err(err) = aggregate_hourly(&state.db, Utc::now() - chrono::Duration::hours(48)).await {
            tracing::warn!(erreur = %describe_db_error(&err), "agrégation horaire impossible");
        }
        let settings = state.settings.get().retention;
        match apply_retention(&state.db, &settings).await {
            Ok(report) if report.total_deleted() > 0 => {
                state.events.info(
                    Category::Storage,
                    "retention",
                    format!(
                        "Rétention appliquée : {} mesure(s) brute(s), {} agrégat(s), {} événement(s), {} position(s) supprimés",
                        report.raw_deleted, report.hourly_deleted, report.events_deleted, report.locations_deleted
                    ),
                );
            }
            Ok(_) => {}
            Err(err) => state.events.error(
                Category::Storage,
                "retention",
                format!("Échec de l'application de la rétention : {}", describe_db_error(&err)),
            ),
        }
    }
}
