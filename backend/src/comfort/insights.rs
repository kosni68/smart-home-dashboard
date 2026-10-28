//! Confort avancé par pièce : résumé de la dernière nuit (températures, temps
//! passé hors de la plage de confort) et risque de moisissure (humidité des
//! sept derniers jours, humidité estimée sur les points froids).
//!
//! Les statistiques sont pondérées par la durée : une valeur reste valable
//! jusqu'à la mesure suivante (les capteurs sur batterie n'émettent souvent
//! qu'aux changements), dans la limite de [`max_gap`].

use chrono::{DateTime, Duration, NaiveDateTime, NaiveTime, TimeZone, Utc};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use super::{fresh_value, report, saturation_pressure};
use crate::{automation::parse_hhmm, settings::ComfortSettings, state::AppState};

/// Durée maximale pendant laquelle une mesure reste valable sans nouvelle valeur.
pub fn max_gap() -> Duration {
    Duration::hours(3)
}

/// Coefficient de température superficielle d'un pont thermique courant
/// (fRsi, EN ISO 13788).
const F_RSI: f64 = 0.7;

/// Humidité relative au-delà de laquelle une heure est comptée comme humide.
pub const HUMID_THRESHOLD: f64 = 70.0;

/// Durée d'observation minimale pour juger l'humidité de la semaine.
const MIN_OBSERVED_HOURS: f64 = 24.0;

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct SeriesStats {
    pub min: f64,
    pub max: f64,
    /// Moyenne pondérée par la durée.
    pub avg: f64,
    /// Durées (s) sous le seuil bas et au-dessus du seuil haut.
    pub below_seconds: i64,
    pub above_seconds: i64,
    /// Durée couverte par des mesures valables.
    pub covered_seconds: i64,
    /// Mesures reçues dans la période.
    pub samples: usize,
}

/// Statistiques d'une série triée par date sur `[from, to]`. Une mesure
/// antérieure à `from` compte pour le début de la période si elle est encore
/// valable.
pub fn time_weighted(
    points: &[(DateTime<Utc>, f64)],
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    low: Option<f64>,
    high: Option<f64>,
) -> Option<SeriesStats> {
    let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut weighted, mut covered, mut below, mut above) = (0.0, 0i64, 0i64, 0i64);
    let (mut samples, mut in_scope, mut plain_sum) = (0usize, 0usize, 0.0);
    for (i, (ts, value)) in points.iter().enumerate() {
        if *ts > to {
            break;
        }
        let next = points.get(i + 1).map_or(to, |p| p.0);
        let end = next.min(to).min(*ts + max_gap());
        let start = (*ts).max(from);
        let seconds = (end - start).num_seconds().max(0);
        if *ts < from && seconds == 0 {
            continue;
        }
        in_scope += 1;
        plain_sum += value;
        if *ts >= from {
            samples += 1;
        }
        min = min.min(*value);
        max = max.max(*value);
        weighted += value * seconds as f64;
        covered += seconds;
        if low.is_some_and(|l| *value < l) {
            below += seconds;
        }
        if high.is_some_and(|h| *value > h) {
            above += seconds;
        }
    }
    (in_scope > 0).then(|| SeriesStats {
        min,
        max,
        avg: if covered > 0 {
            weighted / covered as f64
        } else {
            plain_sum / in_scope as f64
        },
        below_seconds: below,
        above_seconds: above,
        covered_seconds: covered,
        samples,
    })
}

/// Dernière nuit terminée (heures locales) : elle s'achève à `end` aujourd'hui
/// si cette heure est passée, sinon hier.
pub fn last_night(now: NaiveDateTime, start: NaiveTime, end: NaiveTime) -> (NaiveDateTime, NaiveDateTime) {
    let mut end_at = now.date().and_time(end);
    if end_at > now {
        end_at -= Duration::days(1);
    }
    let mut start_at = end_at.date().and_time(start);
    if start_at >= end_at {
        start_at -= Duration::days(1);
    }
    (start_at, end_at)
}

fn to_utc(tz: chrono_tz::Tz, local: NaiveDateTime) -> DateTime<Utc> {
    tz.from_local_datetime(&local)
        .earliest()
        // Heure inexistante (passage à l'heure d'été) : une heure plus tôt.
        .or_else(|| tz.from_local_datetime(&(local - Duration::hours(1))).earliest())
        .map_or_else(|| local.and_utc(), |d| d.with_timezone(&Utc))
}

/// Humidité relative estimée sur un point froid (pont thermique) : l'air de
/// la pièce, refroidi au contact d'une paroi à θsi = θe + fRsi (θi − θe), y
/// atteint une humidité plus élevée. Les moisissures se développent au-delà
/// de 80 %.
pub fn cold_spot_humidity(indoor_t: f64, indoor_rh: f64, outdoor_t: f64) -> f64 {
    let surface = outdoor_t + F_RSI * (indoor_t - outdoor_t);
    (indoor_rh * saturation_pressure(indoor_t) / saturation_pressure(surface)).min(100.0)
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Low,
    Moderate,
    High,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MoldRisk {
    /// Absent : données insuffisantes.
    pub level: Option<RiskLevel>,
    pub avg_humidity_7d: Option<f64>,
    /// Heures au-dessus de [`HUMID_THRESHOLD`] sur sept jours.
    pub humid_hours_7d: Option<f64>,
    pub observed_hours_7d: f64,
    pub cold_spot_humidity: Option<f64>,
    pub reasons: Vec<String>,
}

pub fn assess_mold(week: Option<SeriesStats>, cold_spot: Option<f64>) -> MoldRisk {
    let observed = week.map_or(0.0, |w| w.covered_seconds as f64 / 3600.0);
    let week = week.filter(|_| observed >= MIN_OBSERVED_HOURS);
    let avg = week.map(|w| w.avg);
    let humid_hours = week.map(|w| w.above_seconds as f64 / 3600.0);
    let mut findings: Vec<(RiskLevel, String)> = Vec::new();
    if let Some(a) = avg {
        if a >= 70.0 {
            findings.push((RiskLevel::High, format!("humidité moyenne de {a:.0} % sur 7 jours")));
        } else if a >= 60.0 {
            findings.push((RiskLevel::Moderate, format!("humidité moyenne de {a:.0} % sur 7 jours")));
        }
    }
    if let Some(h) = humid_hours {
        let share = h / observed;
        let text = format!("{h:.0} h au-dessus de {HUMID_THRESHOLD:.0} % sur 7 jours");
        if share >= 0.3 {
            findings.push((RiskLevel::High, text));
        } else if share >= 0.1 {
            findings.push((RiskLevel::Moderate, text));
        }
    }
    if let Some(c) = cold_spot {
        if c >= 90.0 {
            findings.push((
                RiskLevel::High,
                format!("≈ {c:.0} % estimés sur les points froids : condensation probable"),
            ));
        } else if c >= 80.0 {
            findings.push((
                RiskLevel::Moderate,
                format!("≈ {c:.0} % estimés sur les points froids (moisissures au-delà de 80 %)"),
            ));
        }
    }
    let level = findings
        .iter()
        .map(|(l, _)| *l)
        .max()
        .or_else(|| (week.is_some() || cold_spot.is_some()).then_some(RiskLevel::Low));
    MoldRisk {
        level,
        avg_humidity_7d: avg,
        humid_hours_7d: humid_hours,
        observed_hours_7d: observed,
        cold_spot_humidity: cold_spot,
        reasons: findings.into_iter().map(|(_, r)| r).collect(),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct NightWindow {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NightSummary {
    /// Seuils : plage de température de confort.
    pub temperature: Option<SeriesStats>,
    /// Seuils : plage d'humidité de confort.
    pub humidity: Option<SeriesStats>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RoomInsight {
    pub device_id: Uuid,
    pub name: String,
    pub room_name: Option<String>,
    pub night: NightSummary,
    pub mold: MoldRisk,
}

#[derive(Debug, Clone, Serialize)]
pub struct ComfortInsights {
    pub settings: ComfortSettings,
    pub night: NightWindow,
    pub rooms: Vec<RoomInsight>,
}

/// Mesures d'une série sur `[from, to]`, précédées de la dernière valeur antérieure.
async fn points(
    db: &PgPool,
    device_id: Uuid,
    kind: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<Vec<(DateTime<Utc>, f64)>, sqlx::Error> {
    sqlx::query_as(
        "(SELECT ts, value FROM measurements WHERE device_id = $1 AND kind = $2 AND ts < $3 ORDER BY ts DESC LIMIT 1)
         UNION ALL
         (SELECT ts, value FROM measurements WHERE device_id = $1 AND kind = $2 AND ts >= $3 AND ts <= $4 ORDER BY ts LIMIT 50000)
         ORDER BY ts",
    )
    .bind(device_id)
    .bind(kind)
    .bind(from)
    .bind(to)
    .fetch_all(db)
    .await
}

pub async fn insights(app: &AppState) -> Result<ComfortInsights, sqlx::Error> {
    let settings = app.settings.get();
    let comfort = settings.comfort.clone();
    let tz: chrono_tz::Tz = settings.general.timezone.parse().unwrap_or(chrono_tz::Europe::Paris);
    let now = Utc::now();
    let (start, end) = last_night(
        now.with_timezone(&tz).naive_local(),
        parse_hhmm(&comfort.night_start).unwrap_or(NaiveTime::MIN),
        parse_hhmm(&comfort.night_end).unwrap_or(NaiveTime::MIN),
    );
    let night = NightWindow {
        from: to_utc(tz, start),
        to: to_utc(tz, end),
    };
    let week_start = now - Duration::days(7);
    let outdoor_t = report(app).outdoor.map(|o| o.air.temperature);
    let outdoor_id = settings.general.outdoor_device_id;

    let mut rooms = Vec::new();
    for s in app.sensors.views(now) {
        if !s.enabled || Some(s.device_id) == outdoor_id {
            continue;
        }
        let has = |kind: &str| s.readings.iter().any(|r| r.reading.kind == kind);
        if !has("temperature") && !has("humidity") {
            continue;
        }
        let temperature = time_weighted(
            &points(&app.db, s.device_id, "temperature", night.from, night.to).await?,
            night.from,
            night.to,
            Some(comfort.temperature_min),
            Some(comfort.temperature_max),
        );
        let humidity_points = points(&app.db, s.device_id, "humidity", week_start, now).await?;
        let humidity = time_weighted(
            &humidity_points,
            night.from,
            night.to,
            Some(comfort.humidity_min),
            Some(comfort.humidity_max),
        );
        let week = time_weighted(&humidity_points, week_start, now, None, Some(HUMID_THRESHOLD));
        let cold_spot = match (fresh_value(&s, "temperature"), fresh_value(&s, "humidity"), outdoor_t) {
            (Some(t), Some(rh), Some(out)) => Some(cold_spot_humidity(t, rh, out)),
            _ => None,
        };
        rooms.push(RoomInsight {
            device_id: s.device_id,
            name: s.name.clone(),
            room_name: s.room_name.clone(),
            night: NightSummary { temperature, humidity },
            mold: assess_mold(week, cold_spot),
        });
    }
    Ok(ComfortInsights {
        settings: comfort,
        night,
        rooms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(h: u32, m: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 10, 27, h, m, 0).unwrap()
    }

    #[test]
    fn values_hold_until_the_next_measurement() {
        // 20 °C mesurés à 19 h 30 (valables jusqu'à 22 h 30), 17 °C à 23 h, 17,5 °C à 23 h 59.
        let points = vec![(at(19, 30), 20.0), (at(23, 0), 17.0), (at(23, 59), 17.5)];
        let s = time_weighted(
            &points,
            at(20, 0),
            at(23, 59) + Duration::minutes(1),
            Some(18.0),
            Some(24.0),
        )
        .unwrap();
        assert_eq!(s.samples, 2, "la valeur de 19 h 30 est reprise sans être comptée");
        assert_eq!(s.min, 17.0);
        assert_eq!(s.max, 20.0);
        assert_eq!(s.covered_seconds, 9000 + 3540 + 60);
        assert_eq!(s.below_seconds, 3540 + 60);
        assert_eq!(s.above_seconds, 0);
        assert!((s.avg - (20.0 * 9000.0 + 17.0 * 3540.0 + 17.5 * 60.0) / 12600.0).abs() < 1e-9);
    }

    #[test]
    fn long_silences_are_not_counted() {
        let points = vec![(at(10, 0), 21.0), (at(20, 0), 22.0)];
        let s = time_weighted(&points, at(9, 0), at(21, 0), None, None).unwrap();
        assert_eq!(s.covered_seconds, 3 * 3600 + 3600, "3 h de validité max., puis 1 h");
        // Valeur antérieure trop ancienne : ignorée.
        let s = time_weighted(&[(at(1, 0), 30.0), (at(9, 30), 20.0)], at(9, 0), at(10, 0), None, None).unwrap();
        assert_eq!((s.min, s.max, s.covered_seconds), (20.0, 20.0, 1800));
        assert!(time_weighted(&[], at(9, 0), at(10, 0), None, None).is_none());
    }

    #[test]
    fn last_completed_night() {
        let t = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();
        let day = |d| chrono::NaiveDate::from_ymd_opt(2026, 10, d).unwrap();
        let (s, e) = last_night(day(27).and_time(t(8, 15)), t(20, 0), t(7, 0));
        assert_eq!((s, e), (day(26).and_time(t(20, 0)), day(27).and_time(t(7, 0))));
        let (s, e) = last_night(day(27).and_time(t(3, 0)), t(20, 0), t(7, 0));
        assert_eq!((s, e), (day(25).and_time(t(20, 0)), day(26).and_time(t(7, 0))));
        let (s, e) = last_night(day(27).and_time(t(23, 0)), t(13, 0), t(15, 0));
        assert_eq!((s, e), (day(27).and_time(t(13, 0)), day(27).and_time(t(15, 0))));
    }

    #[test]
    fn cold_spots_are_more_humid_in_winter() {
        // 20 °C / 60 % dedans, 0 °C dehors : paroi à 14 °C, ≈ 87 %.
        let rh = cold_spot_humidity(20.0, 60.0, 0.0);
        assert!((rh - 87.0).abs() < 1.5, "{rh}");
        assert!(cold_spot_humidity(20.0, 60.0, 20.0) - 60.0 < 1e-9);
        assert_eq!(cold_spot_humidity(20.0, 95.0, -10.0), 100.0);
    }

    #[test]
    fn mold_risk_levels() {
        let week = |avg: f64, humid_h: i64, observed_h: i64| SeriesStats {
            min: 0.0,
            max: 0.0,
            avg,
            below_seconds: 0,
            above_seconds: humid_h * 3600,
            covered_seconds: observed_h * 3600,
            samples: 100,
        };
        let dry = assess_mold(Some(week(50.0, 0, 168)), Some(65.0));
        assert_eq!(dry.level, Some(RiskLevel::Low));
        assert!(dry.reasons.is_empty());
        let damp = assess_mold(Some(week(62.0, 10, 168)), None);
        assert_eq!(damp.level, Some(RiskLevel::Moderate));
        let wet = assess_mold(Some(week(66.0, 60, 168)), Some(84.0));
        assert_eq!(wet.level, Some(RiskLevel::High));
        assert_eq!(wet.reasons.len(), 3);
        let unknown = assess_mold(Some(week(80.0, 100, 12)), None);
        assert_eq!(unknown.level, None, "moins de 24 h d'observation");
        assert_eq!(assess_mold(None, Some(91.0)).level, Some(RiskLevel::High));
    }
}
