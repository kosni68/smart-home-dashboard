//! Photovoltaïque et énergie.
//!
//! Architecture par adaptateurs : chaque grandeur (production, consommation,
//! import, injection) est associée à une mesure d'un équipement, quelle que
//! soit sa source (MQTT aujourd'hui ; API fabricant ou onduleur demain via un
//! nouvel équipement alimentant la même table de mesures).
//!
//! Puissances en W, énergies en Wh (compteurs cumulés). Aucun taux
//! d'autoconsommation n'est calculé sans compteurs de production et
//! d'injection exploitables sur la période.

use chrono::{DateTime, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    error::{AppResult, Validator},
    sensors::{Freshness, SensorRegistry, compute_freshness, kinds::validate_kind_name},
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MetricRef {
    pub device_id: Uuid,
    pub kind: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct EnergyRoles {
    pub pv_power: Option<MetricRef>,
    pub consumption_power: Option<MetricRef>,
    pub grid_import_power: Option<MetricRef>,
    pub grid_export_power: Option<MetricRef>,
    pub pv_energy_total: Option<MetricRef>,
    pub consumption_energy_total: Option<MetricRef>,
    pub grid_import_energy_total: Option<MetricRef>,
    pub grid_export_energy_total: Option<MetricRef>,
}

impl EnergyRoles {
    pub fn entries(&self) -> [(&'static str, &Option<MetricRef>); 8] {
        [
            ("pv_power", &self.pv_power),
            ("consumption_power", &self.consumption_power),
            ("grid_import_power", &self.grid_import_power),
            ("grid_export_power", &self.grid_export_power),
            ("pv_energy_total", &self.pv_energy_total),
            ("consumption_energy_total", &self.consumption_energy_total),
            ("grid_import_energy_total", &self.grid_import_energy_total),
            ("grid_export_energy_total", &self.grid_export_energy_total),
        ]
    }

    pub fn is_configured(&self) -> bool {
        self.entries().iter().any(|(_, r)| r.is_some())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct EnergySettings {
    pub roles: EnergyRoles,
}

pub async fn validate_roles(db: &PgPool, roles: &EnergyRoles) -> AppResult<()> {
    let mut v = Validator::new();
    for (role, metric) in roles.entries() {
        let Some(m) = metric else { continue };
        if validate_kind_name(&m.kind).is_err() {
            v.add(&format!("roles.{role}.kind"), "type de mesure invalide");
        }
        let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM devices WHERE id = $1)")
            .bind(m.device_id)
            .fetch_one(db)
            .await?;
        if !exists {
            v.add(&format!("roles.{role}.device_id"), "équipement introuvable");
        }
    }
    v.finish()
}

#[derive(Debug, Clone, Serialize)]
pub struct RoleValue {
    pub role: &'static str,
    pub device_id: Uuid,
    pub kind: String,
    pub value: Option<f64>,
    pub unit: Option<String>,
    pub ts: Option<DateTime<Utc>>,
    pub freshness: Freshness,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct SelfConsumption {
    pub rate: Option<f64>,
    pub self_consumed_wh: Option<f64>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PeriodEnergy {
    pub pv_wh: Option<f64>,
    pub consumption_wh: Option<f64>,
    pub grid_import_wh: Option<f64>,
    pub grid_export_wh: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnergySummary {
    pub configured: bool,
    pub roles: EnergyRoles,
    pub current: Vec<RoleValue>,
    pub today: PeriodEnergy,
    pub self_consumption: SelfConsumption,
}

/// Taux d'autoconsommation = (production − injection) / production.
pub fn compute_self_consumption(pv_wh: Option<f64>, export_wh: Option<f64>) -> SelfConsumption {
    match (pv_wh, export_wh) {
        (Some(pv), Some(export)) if pv > 0.0 && export >= 0.0 && export <= pv * 1.02 => {
            let self_consumed = pv - export.min(pv);
            SelfConsumption {
                rate: Some(self_consumed / pv),
                self_consumed_wh: Some(self_consumed),
                reason: None,
            }
        }
        (Some(pv), Some(_)) if pv <= 0.0 => SelfConsumption {
            reason: Some("aucune production enregistrée sur la période".into()),
            ..Default::default()
        },
        (Some(_), Some(_)) => SelfConsumption {
            reason: Some("données incohérentes : injection supérieure à la production".into()),
            ..Default::default()
        },
        _ => SelfConsumption {
            reason: Some("compteurs cumulés de production et d'injection requis pour ce calcul".into()),
            ..Default::default()
        },
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PeriodValue {
    pub period: NaiveDateTime,
    pub energy_wh: Option<f64>,
    pub samples: i64,
}

/// Énergie par période (jour, mois, année) à partir d'un compteur cumulé :
/// différence entre la dernière valeur de la période et celle de la période
/// précédente. Une remise à zéro du compteur produit une valeur absente.
pub async fn energy_by_period(
    db: &PgPool,
    metric: &MetricRef,
    period: &str,
    from: DateTime<Utc>,
    timezone: &str,
) -> Result<Vec<PeriodValue>, sqlx::Error> {
    let rows: Vec<(NaiveDateTime, Option<f64>, i64)> = sqlx::query_as(
        "WITH cutoff AS (
             SELECT COALESCE(max(bucket) + interval '1 hour', $3) AS at FROM measurements_hourly WHERE device_id = $1 AND kind = $2
         ),
         src AS (
             SELECT bucket AS t, min_value AS mn, max_value AS mx FROM measurements_hourly, cutoff
             WHERE device_id = $1 AND kind = $2 AND bucket >= $3 AND bucket < cutoff.at
             UNION ALL
             SELECT ts, value, value FROM measurements, cutoff
             WHERE device_id = $1 AND kind = $2 AND ts >= GREATEST($3, cutoff.at)
         ),
         grouped AS (
             SELECT date_trunc($4, t AT TIME ZONE $5) AS period, min(mn) AS mn, max(mx) AS mx, count(*) AS samples
             FROM src GROUP BY 1
         )
         SELECT period,
                CASE WHEN d < 0 THEN NULL ELSE d END AS energy,
                samples
         FROM (
             SELECT period, samples, COALESCE(mx - LAG(mx) OVER (ORDER BY period), mx - mn) AS d FROM grouped
         ) x ORDER BY period",
    )
    .bind(metric.device_id)
    .bind(&metric.kind)
    .bind(from)
    .bind(period)
    .bind(timezone)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(period, energy_wh, samples)| PeriodValue {
            period,
            energy_wh,
            samples,
        })
        .collect())
}

async fn today_energy(db: &PgPool, metric: &Option<MetricRef>, timezone: &str) -> Option<f64> {
    let metric = metric.as_ref()?;
    let tz: chrono_tz::Tz = timezone.parse().ok()?;
    let today = Utc::now().with_timezone(&tz).date_naive();
    let rows = energy_by_period(db, metric, "day", Utc::now() - chrono::Duration::days(2), timezone)
        .await
        .ok()?;
    rows.into_iter()
        .find(|r| r.period.date() == today)
        .and_then(|r| r.energy_wh)
}

pub async fn summary(db: &PgPool, sensors: &SensorRegistry, roles: &EnergyRoles, timezone: &str) -> EnergySummary {
    let now = Utc::now();
    let current = roles
        .entries()
        .into_iter()
        .filter(|(role, _)| role.ends_with("_power"))
        .filter_map(|(role, metric)| {
            let m = metric.as_ref()?;
            let reading = sensors.current(m.device_id, &m.kind);
            let view = sensors.view(m.device_id, now);
            let (stale, offline) = view
                .map(|v| (v.stale_after_seconds, v.offline_after_seconds))
                .unwrap_or((900, 3600));
            Some(RoleValue {
                role,
                device_id: m.device_id,
                kind: m.kind.clone(),
                value: reading.as_ref().map(|r| r.value),
                unit: reading.as_ref().map(|r| r.unit.clone()),
                ts: reading.as_ref().map(|r| r.ts),
                freshness: compute_freshness(reading.as_ref().map(|r| (r.ts, r.ts_source)), now, stale, offline),
            })
        })
        .collect();
    let today = PeriodEnergy {
        pv_wh: today_energy(db, &roles.pv_energy_total, timezone).await,
        consumption_wh: today_energy(db, &roles.consumption_energy_total, timezone).await,
        grid_import_wh: today_energy(db, &roles.grid_import_energy_total, timezone).await,
        grid_export_wh: today_energy(db, &roles.grid_export_energy_total, timezone).await,
    };
    let self_consumption = compute_self_consumption(today.pv_wh, today.grid_export_wh);
    EnergySummary {
        configured: roles.is_configured(),
        roles: roles.clone(),
        current,
        today,
        self_consumption,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_consumption_requires_complete_data() {
        let ok = compute_self_consumption(Some(10_000.0), Some(4_000.0));
        assert_eq!(ok.rate, Some(0.6));
        assert_eq!(ok.self_consumed_wh, Some(6_000.0));
        assert!(compute_self_consumption(Some(10_000.0), None).rate.is_none());
        assert!(compute_self_consumption(None, Some(1.0)).reason.is_some());
        assert!(compute_self_consumption(Some(0.0), Some(0.0)).rate.is_none());
        assert!(
            compute_self_consumption(Some(1_000.0), Some(5_000.0))
                .reason
                .unwrap()
                .contains("incohérentes")
        );
    }

    #[test]
    fn roles_configuration_flag() {
        let mut roles = EnergyRoles::default();
        assert!(!roles.is_configured());
        roles.pv_power = Some(MetricRef {
            device_id: Uuid::new_v4(),
            kind: "pv_power".into(),
        });
        assert!(roles.is_configured());
    }
}
