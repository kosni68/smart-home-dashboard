//! Conseil d'aération : pour chaque pièce, compare l'air intérieur à l'air
//! extérieur (capteur extérieur, à défaut la météo) en température et en
//! humidité absolue, au regard des plages de confort configurées.
//!
//! L'humidité absolue (g/m³) indique si l'air extérieur, une fois entré et
//! réchauffé, assèchera ou humidifiera la pièce : c'est elle qu'il faut
//! comparer, pas l'humidité relative.

pub mod insights;
pub mod window;

use chrono::Utc;
use serde::Serialize;
use uuid::Uuid;

use crate::{
    sensors::{Freshness, SensorView},
    settings::ComfortSettings,
    state::AppState,
};

/// Pression de vapeur saturante (hPa), formule de Magnus.
fn saturation_pressure(t: f64) -> f64 {
    6.112 * (17.62 * t / (243.12 + t)).exp()
}

/// Humidité absolue (g/m³).
pub fn absolute_humidity(t: f64, rh: f64) -> f64 {
    216.7 * (rh / 100.0 * saturation_pressure(t)) / (273.15 + t)
}

/// Point de rosée (°C).
pub fn dew_point(t: f64, rh: f64) -> f64 {
    let gamma = (rh.max(0.1) / 100.0).ln() + 17.62 * t / (243.12 + t);
    243.12 * gamma / (17.62 - gamma)
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct AirState {
    pub temperature: f64,
    pub humidity: Option<f64>,
    pub absolute_humidity: Option<f64>,
    pub dew_point: Option<f64>,
}

impl AirState {
    pub fn new(temperature: f64, humidity: Option<f64>) -> Self {
        Self::with_moisture_source(temperature, humidity.map(|rh| (temperature, rh)))
    }

    /// Température d'une source, humidité éventuellement d'une autre (capteur
    /// extérieur sans hygromètre complété par la météo) : l'humidité absolue
    /// et le point de rosée sont calculés avec la température de leur source.
    pub fn with_moisture_source(temperature: f64, moisture: Option<(f64, f64)>) -> Self {
        Self {
            temperature,
            humidity: moisture.map(|(_, rh)| rh),
            absolute_humidity: moisture.map(|(t, rh)| round1(absolute_humidity(t, rh))),
            dew_point: moisture.map(|(t, rh)| round1(dew_point(t, rh))),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Aérer maintenant.
    Open,
    /// Aérer brièvement (5 à 10 minutes).
    Brief,
    /// Garder les fenêtres fermées.
    Closed,
    /// Pas d'action nécessaire.
    Neutral,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Advice {
    pub verdict: Verdict,
    pub summary: &'static str,
    /// Arguments en faveur de l'aération.
    pub pros: Vec<String>,
    /// Arguments contre.
    pub cons: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outdoor {
    pub air: AirState,
    pub raining: bool,
    pub wind_gusts: Option<f64>,
}

/// Écart minimal significatif (°C et g/m³).
const DELTA_T: f64 = 1.0;
const DELTA_AH: f64 = 0.5;
/// Rafales au-delà desquelles l'ouverture des fenêtres est déconseillée (km/h).
const STRONG_GUSTS: f64 = 60.0;

pub fn advise(indoor: &AirState, outdoor: &Outdoor, c: &ComfortSettings) -> Advice {
    let (ti, to) = (indoor.temperature, outdoor.air.temperature);
    let mut pros = Vec::new();
    let mut cons = Vec::new();
    let too_hot = ti > c.temperature_max;
    let too_cold = ti < c.temperature_min;
    let cold_outside = to < c.temperature_min - 4.0;

    if too_hot {
        if to <= ti - DELTA_T {
            pros.push(format!("rafraîchir la pièce : {to:.1} °C dehors contre {ti:.1} °C"));
        } else if to >= ti + DELTA_T {
            cons.push(format!(
                "il fait plus chaud dehors ({to:.1} °C) : fermez pour garder la fraîcheur"
            ));
        }
    } else if too_cold {
        if to >= ti + DELTA_T {
            pros.push(format!("réchauffer la pièce : {to:.1} °C dehors contre {ti:.1} °C"));
        } else {
            cons.push(format!("pièce déjà fraîche ({ti:.1} °C) et {to:.1} °C dehors"));
        }
    } else if to > c.temperature_max && to >= ti + DELTA_T {
        cons.push(format!("il fait plus chaud dehors ({to:.1} °C)"));
    }

    if let (Some(rh), Some(ahi), Some(aho)) = (indoor.humidity, indoor.absolute_humidity, outdoor.air.absolute_humidity)
    {
        if rh > c.humidity_max {
            if aho <= ahi - DELTA_AH {
                pros.push(format!(
                    "évacuer l'humidité ({rh:.0} %) : l'air extérieur est plus sec ({aho:.1} contre {ahi:.1} g/m³)"
                ));
            } else if aho >= ahi + DELTA_AH {
                cons.push(format!(
                    "l'air extérieur est plus humide ({aho:.1} contre {ahi:.1} g/m³) : l'aération n'assècherait pas la pièce"
                ));
            }
        } else if rh < c.humidity_min {
            if aho >= ahi + DELTA_AH {
                pros.push(format!("réhumidifier l'air sec ({rh:.0} %)"));
            } else if aho <= ahi - DELTA_AH {
                cons.push(format!("air déjà sec ({rh:.0} %) : l'aération l'assècherait davantage"));
            }
        }
    }

    if outdoor.raining {
        cons.push("pluie en cours".into());
    }
    if let Some(g) = outdoor.wind_gusts.filter(|g| *g >= STRONG_GUSTS) {
        cons.push(format!("rafales de vent ({g:.0} km/h)"));
    }

    let verdict = match (pros.is_empty(), cons.is_empty()) {
        (false, true) if cold_outside && !too_hot => Verdict::Brief,
        (false, true) => Verdict::Open,
        (false, false) => Verdict::Brief,
        (true, false) => Verdict::Closed,
        (true, true) => Verdict::Neutral,
    };
    let summary = match verdict {
        Verdict::Open => "Aérez maintenant",
        Verdict::Brief => "Aérez brièvement (5 à 10 min)",
        Verdict::Closed => "Gardez les fenêtres fermées",
        Verdict::Neutral => "Pas d'action nécessaire",
    };
    Advice {
        verdict,
        summary,
        pros,
        cons,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct OutdoorView {
    /// `sensor` (capteur extérieur) ou `weather` (météo).
    pub source: &'static str,
    pub air: AirState,
    pub raining: bool,
    pub wind_gusts: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RoomAdvice {
    pub device_id: Uuid,
    pub name: String,
    pub room_name: Option<String>,
    pub indoor: AirState,
    pub advice: Advice,
}

#[derive(Debug, Clone, Serialize)]
pub struct ComfortReport {
    pub settings: ComfortSettings,
    pub outdoor: Option<OutdoorView>,
    pub rooms: Vec<RoomAdvice>,
    /// Raison de l'absence de conseil.
    pub reason: Option<String>,
}

fn fresh_value(s: &SensorView, kind: &str) -> Option<f64> {
    s.readings
        .iter()
        .find(|r| r.reading.kind == kind && r.freshness == Freshness::Fresh)
        .map(|r| r.reading.value)
}

/// Codes météo WMO de pluie, bruine, averses et orages.
fn is_rain_code(code: i64) -> bool {
    matches!(code, 51..=67 | 80..=82 | 95..=99)
}

pub fn report(app: &AppState) -> ComfortReport {
    let settings = app.settings.get();
    let now = Utc::now();
    let sensors = app.sensors.views(now);
    let outdoor_id = settings.general.outdoor_device_id;

    let weather = app
        .weather
        .snapshot()
        .filter(|s| settings.weather.enabled && (now - s.fetched_at).num_minutes() <= 120);
    let weather_air = weather
        .as_ref()
        .and_then(|w| Some((w.data.current.temperature?, w.data.current.humidity)));
    let sensor = outdoor_id.and_then(|id| sensors.iter().find(|s| s.device_id == id));
    let outdoor_air = match sensor.and_then(|s| fresh_value(s, "temperature").map(|t| (s, t))) {
        Some((s, t)) => {
            let moisture = fresh_value(s, "humidity")
                .map(|rh| (t, rh))
                .or_else(|| weather_air.and_then(|(tw, rh)| rh.map(|rh| (tw, rh))));
            Some(("sensor", AirState::with_moisture_source(t, moisture)))
        }
        None => weather_air.map(|(t, rh)| ("weather", AirState::new(t, rh))),
    };
    let outdoor = outdoor_air.map(|(source, air)| OutdoorView {
        source,
        air,
        raining: weather.as_ref().is_some_and(|w| {
            w.data.current.precipitation.is_some_and(|p| p > 0.0)
                || w.data.current.weather_code.is_some_and(is_rain_code)
        }),
        wind_gusts: weather.as_ref().and_then(|w| w.data.current.wind_gusts),
    });

    let mut reason = None;
    let rooms = match &outdoor {
        None => {
            reason =
                Some("aucune donnée extérieure récente : définissez un capteur extérieur ou activez la météo".into());
            Vec::new()
        }
        Some(o) => {
            let ctx = Outdoor {
                air: o.air,
                raining: o.raining,
                wind_gusts: o.wind_gusts,
            };
            sensors
                .iter()
                .filter(|s| s.enabled && Some(s.device_id) != outdoor_id)
                .filter_map(|s| {
                    let indoor = AirState::new(fresh_value(s, "temperature")?, fresh_value(s, "humidity"));
                    Some(RoomAdvice {
                        device_id: s.device_id,
                        name: s.name.clone(),
                        room_name: s.room_name.clone(),
                        advice: advise(&indoor, &ctx, &settings.comfort),
                        indoor,
                    })
                })
                .collect()
        }
    };
    if reason.is_none() && rooms.is_empty() {
        reason = Some("aucune température intérieure récente".into());
    }
    ComfortReport {
        settings: settings.comfort,
        outdoor,
        rooms,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outdoor(t: f64, rh: f64) -> Outdoor {
        Outdoor {
            air: AirState::new(t, Some(rh)),
            raining: false,
            wind_gusts: None,
        }
    }

    #[test]
    fn psychrometric_formulas_match_reference_values() {
        // 20 °C / 50 % : 8,6 g/m³, point de rosée 9,3 °C.
        assert!((absolute_humidity(20.0, 50.0) - 8.63).abs() < 0.05);
        assert!((dew_point(20.0, 50.0) - 9.26).abs() < 0.1);
        // 0 °C / 80 % : 3,9 g/m³.
        assert!((absolute_humidity(0.0, 80.0) - 3.88).abs() < 0.05);
    }

    #[test]
    fn hot_room_with_cool_evening_air_should_be_opened() {
        let a = advise(
            &AirState::new(27.0, Some(55.0)),
            &outdoor(19.0, 60.0),
            &ComfortSettings::default(),
        );
        assert_eq!(a.verdict, Verdict::Open);
        assert!(a.pros[0].contains("rafraîchir"));
    }

    #[test]
    fn hot_room_on_a_hotter_afternoon_stays_closed() {
        let a = advise(
            &AirState::new(26.0, Some(50.0)),
            &outdoor(33.0, 30.0),
            &ComfortSettings::default(),
        );
        assert_eq!(a.verdict, Verdict::Closed);
    }

    #[test]
    fn winter_humidity_calls_for_brief_airing() {
        // 21 °C / 68 % dedans (12,4 g/m³), 3 °C / 90 % dehors (5,4 g/m³).
        let a = advise(
            &AirState::new(21.0, Some(68.0)),
            &outdoor(3.0, 90.0),
            &ComfortSettings::default(),
        );
        assert_eq!(a.verdict, Verdict::Brief, "{a:?}");
        assert!(a.pros[0].contains("humidité"));
    }

    #[test]
    fn humid_outdoor_air_does_not_dry_the_room() {
        let a = advise(
            &AirState::new(22.0, Some(65.0)),
            &outdoor(24.0, 85.0),
            &ComfortSettings::default(),
        );
        assert_eq!(a.verdict, Verdict::Closed);
        assert!(a.cons.iter().any(|c| c.contains("plus humide")));
    }

    #[test]
    fn comfortable_room_needs_nothing_and_rain_is_a_con() {
        let ok = advise(
            &AirState::new(21.0, Some(50.0)),
            &outdoor(18.0, 70.0),
            &ComfortSettings::default(),
        );
        assert_eq!(ok.verdict, Verdict::Neutral);
        let mut rainy = outdoor(18.0, 95.0);
        rainy.raining = true;
        let hot = advise(&AirState::new(26.0, Some(50.0)), &rainy, &ComfortSettings::default());
        assert_eq!(hot.verdict, Verdict::Brief, "pour (fraîcheur) et contre (pluie)");
    }

    #[test]
    fn moisture_can_come_from_another_source() {
        let air = AirState::with_moisture_source(12.0, Some((10.0, 80.0)));
        assert_eq!(air.temperature, 12.0);
        assert_eq!(air.absolute_humidity, Some(round1(absolute_humidity(10.0, 80.0))));
    }
}
