//! Évaluation des conditions.

use super::*;

/// Contexte d'évaluation des conditions (fonctions injectées pour les tests).
pub type MeasurementLookup<'a> = &'a (dyn Fn(Uuid, &str) -> Option<(f64, Freshness)> + Sync);
pub type WeatherLookup<'a> = &'a (dyn Fn(&str) -> Option<f64> + Sync);
pub type CameraLookup<'a> = &'a (dyn Fn(Uuid) -> Option<CameraActivity> + Sync);

pub struct EvalContext<'a> {
    pub now: DateTime<Utc>,
    pub local_time: NaiveTime,
    pub measurement: MeasurementLookup<'a>,
    pub weather: WeatherLookup<'a>,
    pub camera: CameraLookup<'a>,
    pub house_mode: HouseMode,
    /// Il fait jour ; `None` sans position de la maison.
    pub daylight: Option<bool>,
    /// Position de la maison (centre par défaut des zones).
    pub home: Option<GeoPoint>,
    /// Téléphones suivis et leur dernière position ; `None` si elles n'ont pas
    /// pu être lues.
    pub trackers: Option<&'a [Tracker]>,
}

pub fn time_between(now: NaiveTime, start: NaiveTime, end: NaiveTime) -> bool {
    if start <= end {
        now >= start && now < end
    } else {
        now >= start || now < end
    }
}

pub fn eval_condition(cond: &Condition, ctx: &EvalContext<'_>) -> Result<bool, String> {
    match cond {
        Condition::Measurement {
            device_id,
            kind,
            op,
            value,
        } => match (ctx.measurement)(*device_id, kind) {
            Some((v, Freshness::Fresh)) => Ok(op.eval(v, *value)),
            Some(_) => Err(format!("mesure {kind} trop ancienne pour être évaluée")),
            None => Err(format!("aucune mesure {kind} disponible")),
        },
        Condition::TimeBetween { start, end } => {
            let (Some(s), Some(e)) = (parse_hhmm(start), parse_hhmm(end)) else {
                return Err("horaire invalide".into());
            };
            Ok(time_between(ctx.local_time, s, e))
        }
        Condition::Daylight { daylight } => match ctx.daylight {
            Some(d) => Ok(d == *daylight),
            None => Err(MISSING_LOCATION.into()),
        },
        Condition::Weather { field, op, value } => match (ctx.weather)(field) {
            Some(v) => Ok(op.eval(v, *value)),
            None => Err(format!("donnée météo « {field} » indisponible")),
        },
        Condition::SensorFresh { device_id } => {
            Ok((ctx.measurement)(*device_id, "temperature").is_some_and(|(_, f)| f == Freshness::Fresh))
        }
        Condition::CameraActivity {
            camera_id,
            detection,
            within_minutes,
            detected,
        } => {
            let activity = (ctx.camera)(*camera_id).ok_or("détection inactive pour cette caméra")?;
            Ok(activity.recent(*detection, *within_minutes, ctx.now)? == *detected)
        }
        Condition::HouseMode { modes } => Ok(modes.contains(&ctx.house_mode)),
        Condition::Zone {
            tracker_id,
            center,
            radius_meters,
            inside,
        } => {
            let center = center.or(ctx.home).ok_or(MISSING_LOCATION)?;
            let trackers = ctx.trackers.ok_or("positions des téléphones indisponibles")?;
            eval_zone(
                trackers,
                *tracker_id,
                center,
                f64::from(*radius_meters),
                *inside,
                ctx.now,
            )
        }
    }
}
