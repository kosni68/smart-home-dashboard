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
//!
//! Coût : énergie importée (à défaut consommée) par heure, valorisée selon le
//! tarif (base ou heures pleines / heures creuses). La répartition HP/HC se
//! fait à l'heure près, d'après l'heure de début de chaque tranche.
//!
//! Prévision photovoltaïque : irradiance prévue sur le plan des panneaux
//! (Open-Meteo) × puissance crête × rendement global. C'est une estimation,
//! indépendante de toute mesure, disponible avant même le raccordement.

use chrono::{DateTime, Datelike, NaiveDateTime, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    automation::{parse_hhmm, time_between},
    error::{AppResult, FieldError, Validator},
    sensors::{Freshness, SensorRegistry, compute_freshness, kinds::validate_kind_name},
    weather::{SolarPlane, WeatherData},
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MetricRef {
    pub device_id: Uuid,
    pub kind: String,
    /// Topic MQTT de la liaison à utiliser quand l'équipement en comporte plusieurs
    /// produisant le même type de mesure (absent : comportement historique).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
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

    pub fn entries_mut(&mut self) -> [(&'static str, &mut Option<MetricRef>); 8] {
        [
            ("pv_power", &mut self.pv_power),
            ("consumption_power", &mut self.consumption_power),
            ("grid_import_power", &mut self.grid_import_power),
            ("grid_export_power", &mut self.grid_export_power),
            ("pv_energy_total", &mut self.pv_energy_total),
            ("consumption_energy_total", &mut self.consumption_energy_total),
            ("grid_import_energy_total", &mut self.grid_import_energy_total),
            ("grid_export_energy_total", &mut self.grid_export_energy_total),
        ]
    }

    pub fn is_configured(&self) -> bool {
        self.entries().iter().any(|(_, r)| r.is_some())
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TariffMode {
    #[default]
    None,
    /// Prix unique.
    Base,
    /// Heures pleines / heures creuses.
    PeakOffpeak,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TimeRange {
    pub start: String,
    pub end: String,
}

/// Prix en euros TTC par kWh.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TariffSettings {
    pub mode: TariffMode,
    pub base_price: Option<f64>,
    pub peak_price: Option<f64>,
    pub offpeak_price: Option<f64>,
    pub offpeak_hours: Vec<TimeRange>,
    /// Prix de rachat de l'énergie injectée.
    pub export_price: Option<f64>,
}

impl Default for TariffSettings {
    fn default() -> Self {
        Self {
            mode: TariffMode::None,
            base_price: None,
            peak_price: None,
            offpeak_price: None,
            offpeak_hours: vec![TimeRange {
                start: "22:00".into(),
                end: "06:00".into(),
            }],
            export_price: None,
        }
    }
}

/// Installation photovoltaïque (prévision de production).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PvSystem {
    /// Puissance crête en kWc ; absente : pas de prévision.
    pub peak_power_kw: Option<f64>,
    /// Inclinaison (0 = horizontal, 90 = vertical).
    pub tilt: f64,
    /// Orientation : 0 = sud, -90 = est, 90 = ouest.
    pub azimuth: f64,
    /// Rendement global (onduleur, câblage, température, salissure).
    pub performance_ratio: f64,
}

impl Default for PvSystem {
    fn default() -> Self {
        Self {
            peak_power_kw: None,
            tilt: 30.0,
            azimuth: 0.0,
            performance_ratio: 0.8,
        }
    }
}

impl PvSystem {
    pub fn plane(&self) -> SolarPlane {
        SolarPlane {
            tilt: self.tilt,
            azimuth: self.azimuth,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EnergySettings {
    pub roles: EnergyRoles,
    pub tariff: TariffSettings,
    pub pv_system: PvSystem,
}

pub fn validate_settings(s: &EnergySettings) -> Vec<FieldError> {
    let mut v = Validator::new();
    let t = &s.tariff;
    let price_ok = |p: Option<f64>| p.is_none_or(|p| p.is_finite() && (0.0..=10.0).contains(&p));
    for (field, price) in [
        ("tariff.base_price", t.base_price),
        ("tariff.peak_price", t.peak_price),
        ("tariff.offpeak_price", t.offpeak_price),
        ("tariff.export_price", t.export_price),
    ] {
        v.check(price_ok(price), field, "prix entre 0 et 10 €/kWh");
    }
    match t.mode {
        TariffMode::None => {}
        TariffMode::Base => {
            v.check(t.base_price.is_some(), "tariff.base_price", "prix du kWh requis");
        }
        TariffMode::PeakOffpeak => {
            v.check(
                t.peak_price.is_some(),
                "tariff.peak_price",
                "prix heures pleines requis",
            );
            v.check(
                t.offpeak_price.is_some(),
                "tariff.offpeak_price",
                "prix heures creuses requis",
            );
            v.check(
                (1..=4).contains(&t.offpeak_hours.len()),
                "tariff.offpeak_hours",
                "1 à 4 plages d'heures creuses",
            );
        }
    }
    for (i, r) in t.offpeak_hours.iter().enumerate() {
        v.check(
            parse_hhmm(&r.start).is_some() && parse_hhmm(&r.end).is_some() && r.start != r.end,
            &format!("tariff.offpeak_hours.{i}"),
            "plage au format HH:MM – HH:MM",
        );
    }
    let p = &s.pv_system;
    v.check(
        p.peak_power_kw
            .is_none_or(|k| k.is_finite() && (0.1..=1000.0).contains(&k)),
        "pv_system.peak_power_kw",
        "entre 0,1 et 1000 kWc",
    );
    v.check(
        p.tilt.is_finite() && (0.0..=90.0).contains(&p.tilt),
        "pv_system.tilt",
        "entre 0 et 90°",
    );
    v.check(
        p.azimuth.is_finite() && (-180.0..=180.0).contains(&p.azimuth),
        "pv_system.azimuth",
        "entre -180 et 180° (0 = sud)",
    );
    v.check(
        p.performance_ratio.is_finite() && (0.5..=1.0).contains(&p.performance_ratio),
        "pv_system.performance_ratio",
        "entre 0,5 et 1",
    );
    v.into_errors()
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
        if let Some(topic) = &m.topic {
            let binding_exists: bool =
                sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM mqtt_bindings WHERE device_id = $1 AND topic = $2)")
                    .bind(m.device_id)
                    .bind(topic)
                    .fetch_one(db)
                    .await?;
            if !binding_exists {
                v.add(
                    &format!("roles.{role}.topic"),
                    "topic de liaison introuvable pour cet équipement",
                );
            }
        }
    }
    v.finish()
}

#[derive(Debug, Clone, Serialize)]
pub struct RoleValue {
    pub role: &'static str,
    pub device_id: Uuid,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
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

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct CostBreakdown {
    pub energy_wh: f64,
    pub peak_wh: f64,
    pub offpeak_wh: f64,
    /// Montant en euros.
    pub cost: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct CostSummary {
    pub mode: TariffMode,
    /// Compteur valorisé : `grid_import` ou, à défaut, `consumption`.
    pub basis: &'static str,
    pub today: CostBreakdown,
    pub month: CostBreakdown,
    /// Revenu de l'injection (euros), si un prix de rachat et un compteur existent.
    pub export_today: Option<f64>,
    pub export_month: Option<f64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PvForecastDay {
    pub date: String,
    pub energy_wh: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PvForecastHour {
    pub time: String,
    pub power_w: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PvForecast {
    pub peak_power_kw: f64,
    pub days: Vec<PvForecastDay>,
    pub hourly: Vec<PvForecastHour>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnergySummary {
    pub configured: bool,
    pub roles: EnergyRoles,
    pub current: Vec<RoleValue>,
    pub today: PeriodEnergy,
    pub self_consumption: SelfConsumption,
    pub tariff_mode: TariffMode,
    pub cost: Option<CostSummary>,
    /// Raison de l'absence de coût alors qu'un tarif est configuré.
    pub cost_reason: Option<String>,
    pub pv_forecast: Option<PvForecast>,
}

/// Valorise des consommations horaires selon le tarif (`None` : pas de tarif).
pub fn price_hours(
    hours: &[(DateTime<Utc>, f64)],
    tariff: &TariffSettings,
    tz: &chrono_tz::Tz,
) -> Option<CostBreakdown> {
    let ranges: Vec<(NaiveTime, NaiveTime)> = tariff
        .offpeak_hours
        .iter()
        .filter_map(|r| Some((parse_hhmm(&r.start)?, parse_hhmm(&r.end)?)))
        .collect();
    let mut out = CostBreakdown::default();
    for (hour, wh) in hours {
        let wh = wh.max(0.0);
        let (offpeak, price) = match tariff.mode {
            TariffMode::None => return None,
            TariffMode::Base => (false, tariff.base_price?),
            TariffMode::PeakOffpeak => {
                let local = hour.with_timezone(tz).time();
                let off = ranges.iter().any(|(s, e)| time_between(local, *s, *e));
                (off, if off { tariff.offpeak_price? } else { tariff.peak_price? })
            }
        };
        out.energy_wh += wh;
        if offpeak {
            out.offpeak_wh += wh;
        } else {
            out.peak_wh += wh;
        }
        out.cost += wh / 1000.0 * price;
    }
    Some(out)
}

/// Production estimée : irradiance sur le plan des panneaux (W/m²) ×
/// puissance crête (kWc) × rendement global = puissance (W).
pub fn pv_forecast(pv: &PvSystem, data: &WeatherData) -> Option<PvForecast> {
    let kw = pv.peak_power_kw?;
    // Données obtenues pour une autre orientation : en attente d'actualisation.
    if data.solar_plane != Some(pv.plane()) {
        return None;
    }
    let factor = kw * pv.performance_ratio;
    let days: Vec<PvForecastDay> = data
        .daily
        .iter()
        .filter_map(|d| {
            Some(PvForecastDay {
                date: d.date.clone(),
                energy_wh: (d.solar_irradiation? * factor).round(),
            })
        })
        .collect();
    if days.is_empty() {
        return None;
    }
    Some(PvForecast {
        peak_power_kw: kw,
        days,
        hourly: data
            .hourly
            .iter()
            .filter_map(|h| {
                Some(PvForecastHour {
                    time: h.time.clone(),
                    power_w: (h.irradiance? * factor).round(),
                })
            })
            .collect(),
    })
}

/// Début du jour (ou du mois) local, en UTC.
fn local_period_start(tz: &chrono_tz::Tz, now: DateTime<Utc>, month: bool) -> DateTime<Utc> {
    let today = now.with_timezone(tz).date_naive();
    let date = if month {
        today.with_day(1).unwrap_or(today)
    } else {
        today
    };
    tz.from_local_datetime(&date.and_time(NaiveTime::MIN))
        .earliest()
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or(now)
}

/// Énergie par heure (Wh) d'un compteur cumulé depuis `from` : écart entre la
/// dernière valeur de chaque heure et celle de l'heure précédente. Une remise
/// à zéro du compteur (écart négatif) est ignorée.
pub async fn hourly_energy(
    db: &PgPool,
    metric: &MetricRef,
    from: DateTime<Utc>,
) -> Result<Vec<(DateTime<Utc>, f64)>, sqlx::Error> {
    let rows: Vec<(DateTime<Utc>, Option<f64>)> = sqlx::query_as(
        "WITH cutoff AS (
             SELECT COALESCE(max(bucket) + interval '1 hour', $3) AS at FROM measurements_hourly WHERE device_id = $1 AND kind = $2
         ),
         src AS (
             SELECT bucket AS t, max_value AS mx FROM measurements_hourly, cutoff
             WHERE device_id = $1 AND kind = $2 AND bucket >= $3 AND bucket < cutoff.at
             UNION ALL
             SELECT ts, value FROM measurements, cutoff
             WHERE device_id = $1 AND kind = $2 AND ts >= GREATEST($3, cutoff.at)
               -- Quand un topic est précisé, seules les mesures brutes de cette liaison
               -- comptent (les agrégats horaires ne distinguent pas les liaisons).
               AND ($4::text IS NULL OR binding_id IN (SELECT id FROM mqtt_bindings WHERE device_id = $1 AND topic = $4))
         ),
         hours AS (SELECT date_trunc('hour', t) AS hour, max(mx) AS mx FROM src GROUP BY 1)
         SELECT hour, mx - LAG(mx) OVER (ORDER BY hour) FROM hours ORDER BY hour",
    )
    .bind(metric.device_id)
    .bind(&metric.kind)
    .bind(from - chrono::Duration::hours(1))
    .bind(&metric.topic)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter(|(hour, _)| *hour >= from)
        .filter_map(|(hour, d)| d.filter(|d| *d >= 0.0).map(|d| (hour, d)))
        .collect())
}

async fn cost_summary(db: &PgPool, s: &EnergySettings, tz: &chrono_tz::Tz) -> Result<Option<CostSummary>, String> {
    if s.tariff.mode == TariffMode::None {
        return Ok(None);
    }
    let (basis, metric) = match (&s.roles.grid_import_energy_total, &s.roles.consumption_energy_total) {
        (Some(m), _) => ("grid_import", m),
        (None, Some(m)) => ("consumption", m),
        (None, None) => {
            return Err("un compteur cumulé d'import réseau ou de consommation est nécessaire".into());
        }
    };
    let now = Utc::now();
    let month_start = local_period_start(tz, now, true);
    let today_start = local_period_start(tz, now, false);
    let describe = |e: sqlx::Error| crate::storage::describe_db_error(&e);
    let hours = hourly_energy(db, metric, month_start).await.map_err(describe)?;
    let today_hours: Vec<_> = hours.iter().filter(|(h, _)| *h >= today_start).copied().collect();
    let (Some(month), Some(today)) = (
        price_hours(&hours, &s.tariff, tz),
        price_hours(&today_hours, &s.tariff, tz),
    ) else {
        return Err("tarif incomplet".into());
    };
    let (export_today, export_month) = match (&s.roles.grid_export_energy_total, s.tariff.export_price) {
        (Some(m), Some(price)) => {
            let exported = hourly_energy(db, m, month_start).await.map_err(describe)?;
            let sum = |from: DateTime<Utc>| {
                exported
                    .iter()
                    .filter(|(h, _)| *h >= from)
                    .map(|(_, wh)| wh)
                    .sum::<f64>()
                    / 1000.0
                    * price
            };
            (Some(sum(today_start)), Some(sum(month_start)))
        }
        _ => (None, None),
    };
    Ok(Some(CostSummary {
        mode: s.tariff.mode,
        basis,
        today,
        month,
        export_today,
        export_month,
    }))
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
               -- Quand un topic est précisé, seules les mesures brutes de cette liaison
               -- comptent (les agrégats horaires ne distinguent pas les liaisons).
               AND ($6::text IS NULL OR binding_id IN (SELECT id FROM mqtt_bindings WHERE device_id = $1 AND topic = $6))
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
    .bind(&metric.topic)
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

pub async fn summary(
    db: &PgPool,
    sensors: &SensorRegistry,
    settings: &EnergySettings,
    timezone: &str,
    weather: Option<&WeatherData>,
) -> EnergySummary {
    let roles = &settings.roles;
    let now = Utc::now();
    let current = roles
        .entries()
        .into_iter()
        .filter(|(role, _)| role.ends_with("_power"))
        .filter_map(|(role, metric)| {
            let m = metric.as_ref()?;
            let reading = sensors.current_for(m.device_id, &m.kind, m.topic.as_deref());
            let view = sensors.view(m.device_id, now);
            let (stale, offline) = view
                .map(|v| (v.stale_after_seconds, v.offline_after_seconds))
                .unwrap_or((900, 3600));
            Some(RoleValue {
                role,
                device_id: m.device_id,
                kind: m.kind.clone(),
                topic: m.topic.clone(),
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
    let tz: chrono_tz::Tz = timezone.parse().unwrap_or(chrono_tz::Europe::Paris);
    let (cost, cost_reason) = match cost_summary(db, settings, &tz).await {
        Ok(cost) => (cost, None),
        Err(reason) => (None, Some(reason)),
    };
    EnergySummary {
        configured: roles.is_configured(),
        roles: roles.clone(),
        current,
        today,
        self_consumption,
        tariff_mode: settings.tariff.mode,
        cost,
        cost_reason,
        pv_forecast: weather.and_then(|w| pv_forecast(&settings.pv_system, w)),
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

    fn utc(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    #[test]
    fn offpeak_hours_are_priced_in_local_time() {
        let tariff = TariffSettings {
            mode: TariffMode::PeakOffpeak,
            peak_price: Some(0.27),
            offpeak_price: Some(0.20),
            ..TariffSettings::default()
        };
        let paris = chrono_tz::Europe::Paris;
        // 21:00 UTC = 22:00 à Paris (heure d'hiver) : heures creuses ; 06:00 UTC = 07:00 : pleines.
        let hours = [
            (utc("2026-11-03T21:00:00Z"), 1000.0),
            (utc("2026-11-03T06:00:00Z"), 2000.0),
            (utc("2026-11-03T04:00:00Z"), -50.0),
        ];
        let c = price_hours(&hours, &tariff, &paris).unwrap();
        assert_eq!(c.offpeak_wh, 1000.0);
        assert_eq!(c.peak_wh, 2000.0, "valeurs négatives ignorées");
        assert!((c.cost - (0.20 + 2.0 * 0.27)).abs() < 1e-9);
        let base = TariffSettings {
            mode: TariffMode::Base,
            base_price: Some(0.25),
            ..TariffSettings::default()
        };
        assert!((price_hours(&hours, &base, &paris).unwrap().cost - 0.75).abs() < 1e-9);
        assert!(price_hours(&hours, &TariffSettings::default(), &paris).is_none());
    }

    #[test]
    fn pv_forecast_uses_irradiance_on_panel_plane() {
        let pv = PvSystem {
            peak_power_kw: Some(3.0),
            ..PvSystem::default()
        };
        let mut data = WeatherData {
            daily: vec![crate::weather::DailyPoint {
                date: "2026-10-27".into(),
                weather_code: None,
                temperature_max: None,
                temperature_min: None,
                precipitation_sum: None,
                precipitation_probability_max: None,
                wind_speed_max: None,
                wind_gusts_max: None,
                sunrise: None,
                sunset: None,
                solar_irradiation: Some(4000.0),
            }],
            solar_plane: Some(pv.plane()),
            ..WeatherData::default()
        };
        let f = pv_forecast(&pv, &data).unwrap();
        assert_eq!(f.days[0].energy_wh, 9600.0, "4 kWh/m² × 3 kWc × 0,8");
        data.solar_plane = Some(SolarPlane {
            tilt: 10.0,
            azimuth: 0.0,
        });
        assert!(pv_forecast(&pv, &data).is_none(), "orientation différente : en attente");
        assert!(
            pv_forecast(&PvSystem::default(), &data).is_none(),
            "sans puissance crête"
        );
    }

    #[test]
    fn energy_settings_validation() {
        let mut s = EnergySettings::default();
        assert!(validate_settings(&s).is_empty());
        s.tariff.mode = TariffMode::PeakOffpeak;
        assert!(!validate_settings(&s).is_empty(), "prix HP/HC requis");
        s.tariff.peak_price = Some(0.27);
        s.tariff.offpeak_price = Some(0.2);
        assert!(validate_settings(&s).is_empty());
        s.tariff.offpeak_hours[0].end = "25:00".into();
        s.pv_system.tilt = 120.0;
        assert_eq!(validate_settings(&s).len(), 2);
    }

    #[test]
    fn roles_configuration_flag() {
        let mut roles = EnergyRoles::default();
        assert!(!roles.is_configured());
        roles.pv_power = Some(MetricRef {
            device_id: Uuid::new_v4(),
            kind: "pv_power".into(),
            topic: None,
        });
        assert!(roles.is_configured());
    }

    #[test]
    fn metric_ref_topic_is_optional_and_not_serialized_when_absent() {
        let legacy: MetricRef =
            serde_json::from_str(r#"{"device_id":"67e55044-10b1-426f-9247-bb680e5fe0c8","kind":"power"}"#).unwrap();
        assert_eq!(legacy.topic, None);
        let json = serde_json::to_string(&legacy).unwrap();
        assert!(!json.contains("topic"), "topic absent non sérialisé : {json}");

        let with_topic: MetricRef = serde_json::from_str(
            r#"{"device_id":"67e55044-10b1-426f-9247-bb680e5fe0c8","kind":"power","topic":"wattmetre/solaire"}"#,
        )
        .unwrap();
        assert_eq!(with_topic.topic.as_deref(), Some("wattmetre/solaire"));
    }
}
