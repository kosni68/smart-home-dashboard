//! Requêtes d'historique agrégées (graphiques 24 h, 7 j, 30 j...).
//!
//! La granularité est choisie selon la durée demandée pour limiter le nombre
//! de points (≈ 300 par série). Au-delà de la rétention des mesures brutes, les
//! agrégats horaires sont utilisés, complétés par les mesures brutes récentes
//! non encore agrégées.

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HistorySource {
    Raw,
    Hourly,
}

pub fn choose_bucket_seconds(span: Duration) -> i64 {
    let hours = span.num_hours();
    if hours <= 36 {
        300
    } else if hours <= 8 * 24 {
        1800
    } else if hours <= 32 * 24 {
        7200
    } else if hours <= 400 * 24 {
        86_400
    } else {
        7 * 86_400
    }
}

pub fn choose_source(from: DateTime<Utc>, now: DateTime<Utc>, raw_retention_days: u32) -> HistorySource {
    if from >= now - Duration::days(raw_retention_days.into()) {
        HistorySource::Raw
    } else {
        HistorySource::Hourly
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct HistoryRow {
    pub device_id: Uuid,
    pub ts: DateTime<Utc>,
    pub avg: f64,
    pub min: f64,
    pub max: f64,
    pub count: i64,
    pub unit: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryPoint {
    pub ts: DateTime<Utc>,
    pub avg: f64,
    pub min: f64,
    pub max: f64,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct HistorySeries {
    pub device_id: Uuid,
    pub unit: Option<String>,
    pub points: Vec<HistoryPoint>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryResponse {
    pub kind: String,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub bucket_seconds: i64,
    pub source: HistorySource,
    pub series: Vec<HistorySeries>,
}

const ORIGIN: &str = "TIMESTAMPTZ '2000-01-01 00:00:00+00'";

pub async fn query_history(
    db: &PgPool,
    device_ids: &[Uuid],
    kind: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    raw_retention_days: u32,
) -> Result<HistoryResponse, sqlx::Error> {
    let bucket = choose_bucket_seconds(to - from);
    let source = choose_source(from, Utc::now(), raw_retention_days);
    let rows: Vec<HistoryRow> = match source {
        HistorySource::Raw => {
            let sql = format!(
                "SELECT device_id, date_bin(make_interval(secs => $1), ts, {ORIGIN}) AS ts,
                        avg(value) AS avg, min(value) AS min, max(value) AS max, count(*) AS count, max(unit) AS unit
                 FROM measurements
                 WHERE kind = $2 AND device_id = ANY($3) AND ts >= $4 AND ts < $5
                 GROUP BY device_id, 2 ORDER BY device_id, 2"
            );
            sqlx::query_as(&sql)
                .bind(bucket as f64)
                .bind(kind)
                .bind(device_ids)
                .bind(from)
                .bind(to)
                .fetch_all(db)
                .await?
        }
        HistorySource::Hourly => {
            let bucket = bucket.max(3600);
            let sql = format!(
                "WITH cutoff AS (
                     SELECT COALESCE(max(bucket) + interval '1 hour', $4) AS at
                     FROM measurements_hourly WHERE kind = $2 AND device_id = ANY($3)
                 ),
                 src AS (
                     SELECT device_id, bucket AS t, avg_value * sample_count AS s, sample_count::bigint AS c,
                            min_value AS mn, max_value AS mx, unit
                     FROM measurements_hourly, cutoff
                     WHERE kind = $2 AND device_id = ANY($3) AND bucket >= $4 AND bucket < LEAST($5, cutoff.at)
                     UNION ALL
                     SELECT device_id, ts, value, 1, value, value, unit
                     FROM measurements, cutoff
                     WHERE kind = $2 AND device_id = ANY($3) AND ts >= GREATEST($4, cutoff.at) AND ts < $5
                 )
                 SELECT device_id, date_bin(make_interval(secs => $1), t, {ORIGIN}) AS ts,
                        sum(s) / NULLIF(sum(c), 0) AS avg, min(mn) AS min, max(mx) AS max, sum(c)::bigint AS count,
                        max(unit) AS unit
                 FROM src GROUP BY device_id, 2 HAVING sum(c) > 0 ORDER BY device_id, 2"
            );
            sqlx::query_as(&sql)
                .bind(bucket as f64)
                .bind(kind)
                .bind(device_ids)
                .bind(from)
                .bind(to)
                .fetch_all(db)
                .await?
        }
    };

    let mut series: Vec<HistorySeries> = device_ids
        .iter()
        .map(|id| HistorySeries {
            device_id: *id,
            unit: None,
            points: Vec::new(),
        })
        .collect();
    for row in rows {
        if let Some(s) = series.iter_mut().find(|s| s.device_id == row.device_id) {
            s.unit.get_or_insert(row.unit);
            s.points.push(HistoryPoint {
                ts: row.ts,
                avg: row.avg,
                min: row.min,
                max: row.max,
                count: row.count,
            });
        }
    }
    Ok(HistoryResponse {
        kind: kind.to_string(),
        from,
        to,
        bucket_seconds: if source == HistorySource::Hourly {
            bucket.max(3600)
        } else {
            bucket
        },
        source,
        series,
    })
}

/// Minimum et maximum d'une mesure sur une période, avec leurs horodatages.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Extremes {
    pub device_id: Uuid,
    pub min: f64,
    pub min_ts: DateTime<Utc>,
    pub max: f64,
    pub max_ts: DateTime<Utc>,
    pub count: i64,
}

/// Extrêmes sur les mesures brutes (périodes courtes : la journée en cours).
/// À valeur égale, l'occurrence la plus récente est retenue.
pub async fn query_extremes(
    db: &PgPool,
    device_ids: &[Uuid],
    kind: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<Vec<Extremes>, sqlx::Error> {
    sqlx::query_as(
        "SELECT device_id,
                (array_agg(value ORDER BY value ASC, ts DESC))[1] AS min,
                (array_agg(ts ORDER BY value ASC, ts DESC))[1] AS min_ts,
                (array_agg(value ORDER BY value DESC, ts DESC))[1] AS max,
                (array_agg(ts ORDER BY value DESC, ts DESC))[1] AS max_ts,
                count(*) AS count
         FROM measurements
         WHERE kind = $1 AND device_id = ANY($2) AND ts >= $3 AND ts < $4
         GROUP BY device_id",
    )
    .bind(kind)
    .bind(device_ids)
    .bind(from)
    .bind(to)
    .fetch_all(db)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_sizes_keep_point_count_reasonable() {
        for (span, max_points) in [
            (Duration::hours(24), 300),
            (Duration::days(7), 340),
            (Duration::days(30), 370),
        ] {
            let bucket = choose_bucket_seconds(span);
            let points = span.num_seconds() / bucket;
            assert!(points <= max_points, "{span:?} → {points} points");
            assert!(points >= 24);
        }
        assert_eq!(choose_bucket_seconds(Duration::days(365)), 86_400);
    }

    #[test]
    fn source_depends_on_raw_retention() {
        let now = Utc::now();
        assert_eq!(choose_source(now - Duration::days(30), now, 90), HistorySource::Raw);
        assert_eq!(choose_source(now - Duration::days(120), now, 90), HistorySource::Hourly);
    }
}
