//! Pollens : concentrations (grains/m³) par taxon, issues du modèle européen
//! CAMS via l'API qualité de l'air d'Open-Meteo (Europe uniquement : valeurs
//! absentes ailleurs). Le pic de chaque journée est conservé en base pour être
//! rapproché du journal des allergies.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;

/// Variables Open-Meteo, dans l'ordre des champs de [`PollenLevels`].
pub const POLLEN_VARIABLES: [&str; 6] = [
    "alder_pollen",
    "birch_pollen",
    "grass_pollen",
    "mugwort_pollen",
    "olive_pollen",
    "ragweed_pollen",
];

/// Concentration par taxon (grains/m³) ; `None` : donnée indisponible.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct PollenLevels {
    pub alder: Option<f64>,
    pub birch: Option<f64>,
    pub grass: Option<f64>,
    pub mugwort: Option<f64>,
    pub olive: Option<f64>,
    pub ragweed: Option<f64>,
}

impl PollenLevels {
    fn from_values(values: [Option<f64>; 6]) -> Self {
        let [alder, birch, grass, mugwort, olive, ragweed] = values;
        Self {
            alder,
            birch,
            grass,
            mugwort,
            olive,
            ragweed,
        }
    }

    pub fn values(&self) -> [Option<f64>; 6] {
        [
            self.alder,
            self.birch,
            self.grass,
            self.mugwort,
            self.olive,
            self.ragweed,
        ]
    }

    pub fn is_empty(&self) -> bool {
        self.values().iter().all(Option::is_none)
    }

    /// Valeur d'après le nom de la variable Open-Meteo (scénarios).
    pub fn get(&self, variable: &str) -> Option<f64> {
        let i = POLLEN_VARIABLES.iter().position(|v| *v == variable)?;
        self.values()[i]
    }

    /// Garde, taxon par taxon, la plus forte des deux valeurs.
    fn keep_max(&mut self, other: &Self) {
        let (a, b) = (self.values(), other.values());
        *self = Self::from_values(std::array::from_fn(|i| match (a[i], b[i]) {
            (Some(x), Some(y)) => Some(x.max(y)),
            (x, y) => x.or(y),
        }));
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PollenDay {
    /// Date locale (AAAA-MM-JJ).
    pub date: String,
    /// Pic de la journée (maximum horaire).
    pub levels: PollenLevels,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PollenData {
    pub attribution: String,
    pub current: PollenLevels,
    /// Pics journaliers, de la veille à l'horizon de prévision.
    pub daily: Vec<PollenDay>,
}

fn levels_at(v: &Value, index: Option<usize>) -> PollenLevels {
    PollenLevels::from_values(POLLEN_VARIABLES.map(|key| {
        match index {
            Some(i) => v
                .get(key)
                .and_then(Value::as_array)
                .and_then(|a| a.get(i))
                .and_then(Value::as_f64),
            None => v.get(key).and_then(Value::as_f64),
        }
    }))
}

/// Heures renseignées nécessaires pour retenir le pic d'une journée.
const MIN_HOURS_PER_DAY: usize = 12;

/// Réponse de l'API qualité de l'air d'Open-Meteo (`current` et `hourly`).
pub fn parse_open_meteo(body: &Value) -> Result<PollenData, String> {
    let hourly = body.get("hourly");
    if body.get("current").is_none() && hourly.is_none() {
        return Err("réponse pollens sans données".into());
    }
    let current = body.get("current").map(|c| levels_at(c, None)).unwrap_or_default();
    // Jour et nombre d'heures renseignées.
    let mut days: Vec<(PollenDay, usize)> = Vec::new();
    if let Some(h) = hourly {
        let times = h.get("time").and_then(Value::as_array).cloned().unwrap_or_default();
        for (i, t) in times.iter().enumerate() {
            let Some(date) = t.as_str().and_then(|t| t.get(..10)) else {
                continue;
            };
            let levels = levels_at(h, Some(i));
            let known = usize::from(!levels.is_empty());
            match days.last_mut() {
                Some((day, hours)) if day.date == date => {
                    day.levels.keep_max(&levels);
                    *hours += known;
                }
                _ => days.push((
                    PollenDay {
                        date: date.to_string(),
                        levels,
                    },
                    known,
                )),
            }
        }
    }
    // L'horizon de prévision s'arrête en cours de journée : un pic calculé
    // sur quelques heures seulement serait trompeur.
    let daily = days
        .into_iter()
        .filter(|(_, hours)| *hours >= MIN_HOURS_PER_DAY)
        .map(|(day, _)| day)
        .collect();
    Ok(PollenData {
        attribution: String::new(),
        current,
        daily,
    })
}

/// Enregistre les pics journaliers jusqu'à `today` inclus ; les jours
/// suivants (prévisions) le seront lorsqu'ils seront arrivés.
pub async fn store_history(db: &PgPool, pollen: &PollenData, today: NaiveDate) -> Result<(), sqlx::Error> {
    for day in &pollen.daily {
        let Ok(date) = NaiveDate::parse_from_str(&day.date, "%Y-%m-%d") else {
            continue;
        };
        if date > today {
            continue;
        }
        let l = &day.levels;
        sqlx::query(
            "INSERT INTO pollen_daily (day, alder, birch, grass, mugwort, olive, ragweed) VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (day) DO UPDATE SET alder = EXCLUDED.alder, birch = EXCLUDED.birch, grass = EXCLUDED.grass,
                 mugwort = EXCLUDED.mugwort, olive = EXCLUDED.olive, ragweed = EXCLUDED.ragweed, updated_at = now()",
        )
        .bind(date)
        .bind(l.alder)
        .bind(l.birch)
        .bind(l.grass)
        .bind(l.mugwort)
        .bind(l.olive)
        .bind(l.ragweed)
        .execute(db)
        .await?;
    }
    Ok(())
}

type HistoryRow = (
    NaiveDate,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
);

/// Pics journaliers enregistrés entre deux dates incluses.
pub async fn history(db: &PgPool, from: NaiveDate, to: NaiveDate) -> Result<Vec<PollenDay>, sqlx::Error> {
    let rows: Vec<HistoryRow> = sqlx::query_as(
        "SELECT day, alder, birch, grass, mugwort, olive, ragweed FROM pollen_daily
         WHERE day BETWEEN $1 AND $2 ORDER BY day",
    )
    .bind(from)
    .bind(to)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(day, alder, birch, grass, mugwort, olive, ragweed)| PollenDay {
            date: day.format("%Y-%m-%d").to_string(),
            levels: PollenLevels::from_values([alder, birch, grass, mugwort, olive, ragweed]),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Série horaire du 12 au 14 avril ; le 14, l'horizon de prévision
    /// s'arrête après deux heures.
    fn hourly(f: impl Fn(u32, u32) -> Option<f64>) -> Vec<Option<f64>> {
        (12..=14)
            .flat_map(|d| (0..24).map(move |h| (d, h)))
            .map(|(d, h)| if d == 14 && h >= 2 { None } else { f(d, h) })
            .collect()
    }

    #[test]
    fn parses_daily_peaks_from_hourly_values() {
        let times: Vec<String> = (12..=14)
            .flat_map(|d| (0..24).map(move |h| format!("2026-04-{d}T{h:02}:00")))
            .collect();
        let body = json!({
            "timezone": "Europe/Paris",
            "current": {"time": "2026-04-12T10:00", "alder_pollen": 1.5, "birch_pollen": 85.2, "grass_pollen": 0.0,
                        "mugwort_pollen": null, "olive_pollen": 0.0, "ragweed_pollen": 0.0},
            "hourly": {
                "time": times,
                "alder_pollen": hourly(|d, h| Some(match (d, h) { (12, 0) => 2.0, (12, _) => 1.0, _ => 0.5 })),
                "birch_pollen": hourly(|d, h| Some(match (d, h) { (12, 12) => 120.5, (12, _) => 40.0, (13, _) => 30.0, _ => 500.0 })),
                "grass_pollen": hourly(|d, h| match (d, h) { (12, 0) => None, (12, 12) => Some(3.0), _ => Some(0.0) }),
                "mugwort_pollen": hourly(|_, _| None),
                "olive_pollen": hourly(|_, _| Some(0.0)),
                "ragweed_pollen": hourly(|_, _| Some(0.0))
            }
        });
        let data = parse_open_meteo(&body).unwrap();
        assert_eq!(data.current.birch, Some(85.2));
        assert_eq!(data.current.mugwort, None);
        assert_eq!(data.daily.len(), 2, "journée à peine commencée écartée");
        assert_eq!(data.daily[0].date, "2026-04-12");
        assert_eq!(data.daily[0].levels.birch, Some(120.5), "pic de la journée");
        assert_eq!(data.daily[0].levels.alder, Some(2.0));
        assert_eq!(data.daily[0].levels.grass, Some(3.0), "valeur absente ignorée");
        assert_eq!(data.daily[0].levels.mugwort, None);
        assert_eq!(data.daily[1].levels.birch, Some(30.0));
        assert_eq!(data.current.get("birch_pollen"), Some(85.2));
        assert_eq!(data.current.get("inconnu"), None);
    }

    #[test]
    fn empty_payload_is_an_error() {
        assert!(parse_open_meteo(&json!({"error": true})).is_err());
    }
}
