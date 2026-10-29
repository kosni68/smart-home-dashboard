//! Lever et coucher du soleil, calculés sur place d'après la position de la
//! maison (paramètres météo) : aucun service externe, heures disponibles même
//! quand la météo est désactivée ou injoignable.
//!
//! Équation du lever du soleil, pour le bord supérieur du disque à l'horizon
//! (−0,833° : réfraction atmosphérique et demi-diamètre du soleil) ; précision
//! de l'ordre de la minute aux latitudes habitées. Au-delà des cercles
//! polaires, une journée peut n'avoir ni lever ni coucher.

use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::settings::WeatherSettings;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SunEvent {
    Sunrise,
    Sunset,
}

impl SunEvent {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sunrise => "lever du soleil",
            Self::Sunset => "coucher du soleil",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Location {
    pub latitude: f64,
    pub longitude: f64,
}

impl Location {
    /// Position de la maison, renseignée avec la météo (même désactivée).
    pub fn from_settings(weather: &WeatherSettings) -> Option<Self> {
        Some(Self {
            latitude: weather.latitude?,
            longitude: weather.longitude?,
        })
    }
}

/// Course du soleil sur une journée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SunDay {
    Normal {
        sunrise: DateTime<Utc>,
        sunset: DateTime<Utc>,
    },
    /// Soleil au-dessus de l'horizon toute la journée.
    PolarDay,
    /// Soleil sous l'horizon toute la journée.
    PolarNight,
}

impl SunDay {
    pub fn event(&self, event: SunEvent) -> Option<DateTime<Utc>> {
        match (self, event) {
            (Self::Normal { sunrise, .. }, SunEvent::Sunrise) => Some(*sunrise),
            (Self::Normal { sunset, .. }, SunEvent::Sunset) => Some(*sunset),
            _ => None,
        }
    }
}

/// Jour julien du 1er janvier 2000 à 12 h UTC (J2000).
const J2000: f64 = 2_451_545.0;
/// Jour julien du 1er janvier 1970 à 0 h UTC.
const UNIX_EPOCH_JD: f64 = 2_440_587.5;

/// Lever et coucher du soleil le jour `date` (date civile du lieu).
pub fn sun_day(date: NaiveDate, location: Location) -> SunDay {
    let j2000 = NaiveDate::from_ymd_opt(2000, 1, 1).expect("date valide");
    // Midi solaire moyen du lieu, en jours depuis J2000.
    let mean_noon = (date - j2000).num_days() as f64 - location.longitude / 360.0;
    let anomaly = (357.5291 + 0.985_600_28 * mean_noon).rem_euclid(360.0).to_radians();
    let center = 1.9148 * anomaly.sin() + 0.02 * (2.0 * anomaly).sin() + 0.0003 * (3.0 * anomaly).sin();
    let ecliptic_longitude = (anomaly.to_degrees() + center + 180.0 + 102.9372)
        .rem_euclid(360.0)
        .to_radians();
    let transit = J2000 + mean_noon + 0.0053 * anomaly.sin() - 0.0069 * (2.0 * ecliptic_longitude).sin();
    let sin_declination = ecliptic_longitude.sin() * 23.4397_f64.to_radians().sin();
    let cos_declination = (1.0 - sin_declination * sin_declination).sqrt();
    let latitude = location.latitude.to_radians();
    let cos_hour_angle =
        ((-0.833_f64).to_radians().sin() - latitude.sin() * sin_declination) / (latitude.cos() * cos_declination);
    if cos_hour_angle > 1.0 {
        return SunDay::PolarNight;
    }
    if cos_hour_angle < -1.0 {
        return SunDay::PolarDay;
    }
    let half_day = cos_hour_angle.acos().to_degrees() / 360.0;
    SunDay::Normal {
        sunrise: from_julian(transit - half_day),
        sunset: from_julian(transit + half_day),
    }
}

fn from_julian(jd: f64) -> DateTime<Utc> {
    let millis = ((jd - UNIX_EPOCH_JD) * 86_400_000.0).round() as i64;
    DateTime::from_timestamp_millis(millis).expect("instant proche d'une date valide")
}

/// Instant de `event` le jour `date`, décalé de `offset_minutes` ; `None` si
/// le soleil ne se lève pas ou ne se couche pas ce jour-là.
pub fn event_time(date: NaiveDate, location: Location, event: SunEvent, offset_minutes: i32) -> Option<DateTime<Utc>> {
    sun_day(date, location)
        .event(event)
        .map(|t| t + Duration::minutes(offset_minutes.into()))
}

/// Il fait jour à `now` (entre le lever et le coucher du jour local `date`).
pub fn is_daylight(date: NaiveDate, location: Location, now: DateTime<Utc>) -> bool {
    match sun_day(date, location) {
        SunDay::Normal { sunrise, sunset } => sunrise <= now && now < sunset,
        SunDay::PolarDay => true,
        SunDay::PolarNight => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARIS: Location = Location {
        latitude: 48.8566,
        longitude: 2.3522,
    };
    const TROMSO: Location = Location {
        latitude: 69.6492,
        longitude: 18.9553,
    };

    fn date(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    fn utc(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn assert_close(actual: Option<DateTime<Utc>>, expected: &str) {
        let delta = (actual.expect("événement attendu") - utc(expected)).num_seconds().abs();
        assert!(delta <= 120, "{actual:?} au lieu de {expected}");
    }

    #[test]
    fn paris_at_the_solstices() {
        // Éphémérides : 5 h 47 / 21 h 58 (heure d'été), 8 h 41 / 16 h 56 (heure d'hiver).
        let summer = sun_day(date("2026-06-21"), PARIS);
        assert_close(summer.event(SunEvent::Sunrise), "2026-06-21T03:47:00Z");
        assert_close(summer.event(SunEvent::Sunset), "2026-06-21T19:58:00Z");
        let winter = sun_day(date("2026-12-21"), PARIS);
        assert_close(winter.event(SunEvent::Sunrise), "2026-12-21T07:41:00Z");
        assert_close(winter.event(SunEvent::Sunset), "2026-12-21T15:56:00Z");
    }

    #[test]
    fn southern_hemisphere_far_east() {
        // Sydney, 15 janvier : 6 h 00 / 20 h 09 (UTC+11) ; le lever tombe la veille en UTC.
        let sydney = Location {
            latitude: -33.8688,
            longitude: 151.2093,
        };
        let day = sun_day(date("2026-01-15"), sydney);
        assert_close(day.event(SunEvent::Sunrise), "2026-01-14T19:00:00Z");
        assert_close(day.event(SunEvent::Sunset), "2026-01-15T09:09:00Z");
    }

    #[test]
    fn polar_day_and_night() {
        assert_eq!(sun_day(date("2026-06-21"), TROMSO), SunDay::PolarDay);
        assert_eq!(sun_day(date("2026-12-21"), TROMSO), SunDay::PolarNight);
        assert_eq!(event_time(date("2026-06-21"), TROMSO, SunEvent::Sunset, 0), None);
        assert!(is_daylight(date("2026-06-21"), TROMSO, utc("2026-06-21T23:30:00Z")));
        assert!(!is_daylight(date("2026-12-21"), TROMSO, utc("2026-12-21T11:00:00Z")));
    }

    #[test]
    fn offset_and_daylight() {
        let d = date("2026-12-21");
        let sunset = event_time(d, PARIS, SunEvent::Sunset, 0).unwrap();
        assert_eq!(
            event_time(d, PARIS, SunEvent::Sunset, -30).unwrap(),
            sunset - Duration::minutes(30)
        );
        assert!(is_daylight(d, PARIS, utc("2026-12-21T12:00:00Z")));
        assert!(!is_daylight(d, PARIS, utc("2026-12-21T06:00:00Z")));
        assert!(!is_daylight(d, PARIS, sunset));
    }

    #[test]
    fn location_requires_both_coordinates() {
        let mut w = WeatherSettings::default();
        assert_eq!(Location::from_settings(&w), None);
        w.latitude = Some(48.8566);
        assert_eq!(Location::from_settings(&w), None);
        w.longitude = Some(2.3522);
        assert_eq!(Location::from_settings(&w), Some(PARIS));
    }
}
