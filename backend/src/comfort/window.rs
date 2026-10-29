//! Fenêtre ouverte probable : chute rapide de la température d'une pièce,
//! repérée sur l'historique récent de son capteur (sans contact d'ouverture).
//!
//! Heuristique :
//! - ouverture : baisse d'au moins `drop` °C en 15 minutes au plus, quand il
//!   fait nettement plus frais dehors (si la température extérieure est connue) ;
//! - fermeture : remontée de 0,5 °C au-dessus du minimum atteint, ou aucun
//!   nouveau minimum pendant une heure (température stabilisée).
//!
//! Les capteurs sur pile (Shelly H&T…) n'émettent qu'aux changements de
//! valeur : l'ouverture est repérée à leur message suivant, avec quelques
//! minutes de retard. Un capteur au soleil qui passe à l'ombre peut aussi
//! produire une chute rapide : le seuil se règle par capteur.

use std::collections::{HashMap, VecDeque};

use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

use crate::sensors::{Freshness, SensorView};

/// Chute de température par défaut (°C).
pub const DEFAULT_DROP: f64 = 1.0;
pub const MIN_DROP: f64 = 0.3;
pub const MAX_DROP: f64 = 5.0;
/// Durée maximale de la chute (minutes).
pub const DROP_WINDOW_MINUTES: i64 = 15;
/// Remontée au-dessus du minimum signalant la fermeture (°C).
const REBOUND: f64 = 0.5;
/// Sans nouveau minimum pendant cette durée, la fenêtre est présumée refermée.
const STABLE_MINUTES: i64 = 60;
/// Écart minimal entre la pièce avant ouverture et l'extérieur (°C).
const OUTDOOR_MARGIN: f64 = 2.0;
/// Aération suffisante en saison froide (minutes).
pub const AIRING_MINUTES: i64 = 10;
/// Profondeur de l'historique conservé (heures).
const HISTORY_HOURS: i64 = 6;
/// Tolérance des comparaisons de valeurs décimales.
const EPSILON: f64 = 1e-6;

/// Relevés de température (horodatage de la mesure, °C), du plus ancien au plus récent.
pub type Series = Vec<(DateTime<Utc>, f64)>;

/// Données de la détection, fournies à l'évaluation des alertes.
#[derive(Debug, Clone, Default)]
pub struct WindowInputs {
    pub history: HashMap<Uuid, Series>,
    /// Température extérieure actuelle (capteur extérieur, à défaut météo).
    pub outdoor_temperature: Option<f64>,
    /// Capteur extérieur, exclu de la détection.
    pub outdoor_device_id: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Opening {
    /// Premier relevé en baisse.
    pub since: DateTime<Utc>,
    /// Température avant l'ouverture.
    pub before: f64,
    pub lowest: f64,
    pub lowest_at: DateTime<Utc>,
    pub current: f64,
}

/// Fenêtre ouverte à `now` d'après les relevés, en rejouant l'historique.
pub fn detect(
    samples: &[(DateTime<Utc>, f64)],
    drop: f64,
    outdoor: Option<f64>,
    now: DateTime<Utc>,
) -> Option<Opening> {
    let window = Duration::minutes(DROP_WINDOW_MINUTES);
    let stable = Duration::minutes(STABLE_MINUTES);
    let mut open: Option<Opening> = None;
    // Premier relevé pouvant servir de référence à une nouvelle ouverture.
    let mut start = 0;
    for (k, &(t, v)) in samples.iter().enumerate() {
        if open.is_some_and(|o| t - o.lowest_at >= stable) {
            open = None;
            start = k.saturating_sub(1);
        }
        match open.as_mut() {
            Some(o) => {
                o.current = v;
                if v < o.lowest {
                    o.lowest = v;
                    o.lowest_at = t;
                } else if v - o.lowest >= REBOUND - EPSILON {
                    open = None;
                    start = k;
                }
            }
            None => {
                // Dernier maximum des 15 minutes précédentes.
                let Some((i, &(_, peak))) = samples[start..=k]
                    .iter()
                    .enumerate()
                    .filter(|(_, (ts, _))| t - *ts <= window)
                    .max_by(|a, b| a.1.1.total_cmp(&b.1.1))
                else {
                    continue;
                };
                let cooler_outside = outdoor.is_none_or(|o| o <= peak - OUTDOOR_MARGIN);
                if peak - v >= drop - EPSILON && cooler_outside {
                    open = Some(Opening {
                        since: samples.get(start + i + 1).map_or(t, |s| s.0),
                        before: peak,
                        lowest: v,
                        lowest_at: t,
                        current: v,
                    });
                }
            }
        }
    }
    open.filter(|o| now - o.lowest_at < stable)
}

/// Historique récent des températures, alimenté à chaque évaluation des alertes.
#[derive(Debug, Default)]
pub struct TemperatureHistory {
    samples: HashMap<Uuid, VecDeque<(DateTime<Utc>, f64)>>,
}

impl TemperatureHistory {
    /// Ajoute la dernière température de chaque capteur (une fois par horodatage).
    pub fn record(&mut self, sensors: &[SensorView], now: DateTime<Utc>) {
        for s in sensors.iter().filter(|s| s.enabled) {
            let Some(r) = s
                .readings
                .iter()
                .find(|r| r.reading.kind == "temperature" && r.freshness == Freshness::Fresh)
            else {
                continue;
            };
            let series = self.samples.entry(s.device_id).or_default();
            if series.back().is_none_or(|(t, _)| r.reading.ts > *t) {
                series.push_back((r.reading.ts, r.reading.value));
            }
        }
        let horizon = now - Duration::hours(HISTORY_HOURS);
        for series in self.samples.values_mut() {
            while series.front().is_some_and(|(t, _)| *t < horizon) {
                series.pop_front();
            }
        }
        self.samples.retain(|_, s| !s.is_empty());
    }

    pub fn series(&self) -> HashMap<Uuid, Series> {
        self.samples
            .iter()
            .map(|(id, s)| (*id, s.iter().copied().collect()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> DateTime<Utc> {
        "2026-11-15T08:00:00Z".parse().unwrap()
    }

    /// Relevés à (minutes après 8 h, °C).
    fn series(points: &[(i64, f64)]) -> Series {
        points.iter().map(|&(m, v)| (t0() + Duration::minutes(m), v)).collect()
    }

    fn at(minutes: i64) -> DateTime<Utc> {
        t0() + Duration::minutes(minutes)
    }

    #[test]
    fn fast_drop_opens_and_rebound_closes() {
        // Stable à 21,4 °C, fenêtre ouverte vers 8 h 31 (capteur à 0,5 °C près).
        let s = series(&[(0, 21.4), (30, 21.4), (33, 20.9), (37, 20.4), (42, 19.8)]);
        assert_eq!(detect(&s[..3], 1.0, Some(4.0), at(34)), None, "0,5 °C : pas encore");
        let o = detect(&s[..4], 1.0, Some(4.0), at(38)).expect("ouverture");
        assert_eq!((o.since, o.before, o.current), (at(33), 21.4, 20.4));
        let o = detect(&s, 1.0, Some(4.0), at(43)).unwrap();
        assert_eq!((o.since, o.lowest, o.current), (at(33), 19.8, 19.8));

        // Fenêtre refermée : la pièce se réchauffe.
        let mut closed = s.clone();
        closed.extend(series(&[(50, 20.3)]));
        assert_eq!(detect(&closed, 1.0, Some(4.0), at(51)), None);
    }

    #[test]
    fn slow_cooling_and_warm_outdoor_air_are_ignored() {
        // Chauffage coupé : 1,2 °C en une heure.
        let slow = series(&[(0, 21.0), (20, 20.6), (40, 20.2), (60, 19.8)]);
        assert_eq!(detect(&slow, 1.0, Some(4.0), at(61)), None);
        // Chute rapide mais il fait aussi chaud dehors : pas une aération.
        let fast = series(&[(0, 24.0), (5, 23.4), (10, 22.8)]);
        assert_eq!(detect(&fast, 1.0, Some(23.0), at(11)), None);
        // Température extérieure inconnue : la chute suffit.
        assert!(detect(&fast, 1.0, None, at(11)).is_some());
    }

    #[test]
    fn stable_temperature_ends_the_opening_and_allows_a_new_one() {
        let mut s = series(&[(0, 21.0), (5, 20.4), (10, 19.8)]);
        assert!(detect(&s, 1.0, None, at(65)).is_some());
        assert_eq!(detect(&s, 1.0, None, at(75)), None, "plus de baisse depuis une heure");
        // Nouvelle ouverture plus tard, sans remontée entre les deux.
        s.extend(series(&[(200, 19.8), (205, 19.2), (210, 18.7)]));
        let o = detect(&s, 1.0, None, at(211)).expect("seconde ouverture");
        assert_eq!((o.since, o.before), (at(205), 19.8));
    }

    #[test]
    fn decimal_drops_reach_the_threshold() {
        // 21,4 − 20,4 n'est pas exactement 1,0 en virgule flottante.
        let s = series(&[(0, 21.4), (5, 20.4)]);
        assert!(detect(&s, 1.0, None, at(6)).is_some());
    }
}
