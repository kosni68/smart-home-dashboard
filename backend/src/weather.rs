//! Météo : fournisseur configurable (Open-Meteo par défaut), cache mémoire et
//! persistant. Le navigateur ne déclenche jamais de requête externe : seul
//! le backend interroge le fournisseur, au rythme configuré.
//!
//! Open-Meteo : gratuit pour un usage non commercial, sans clé API, données
//! sous licence CC BY 4.0 (attribution affichée dans l'interface). Les pollens
//! sont récupérés au même rythme, auprès de son API qualité de l'air.

use std::{
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::{
    events::Category,
    pollen::{self, POLLEN_VARIABLES, PollenData},
    state::AppState,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CurrentWeather {
    pub time: Option<String>,
    pub temperature: Option<f64>,
    pub apparent_temperature: Option<f64>,
    pub humidity: Option<f64>,
    pub precipitation: Option<f64>,
    pub weather_code: Option<i64>,
    pub wind_speed: Option<f64>,
    pub wind_gusts: Option<f64>,
    pub wind_direction: Option<f64>,
    pub is_day: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HourlyPoint {
    pub time: String,
    pub temperature: Option<f64>,
    pub precipitation_probability: Option<f64>,
    pub precipitation: Option<f64>,
    pub weather_code: Option<i64>,
    pub wind_speed: Option<f64>,
    /// Irradiance moyenne de l'heure écoulée sur le plan des panneaux (W/m²).
    #[serde(default)]
    pub irradiance: Option<f64>,
}

/// Orientation du plan sur lequel l'irradiance est demandée (panneaux
/// photovoltaïques). Azimut : 0 = sud, -90 = est, 90 = ouest.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct SolarPlane {
    pub tilt: f64,
    pub azimuth: f64,
}

impl Default for SolarPlane {
    fn default() -> Self {
        Self {
            tilt: 30.0,
            azimuth: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DailyPoint {
    pub date: String,
    pub weather_code: Option<i64>,
    pub temperature_max: Option<f64>,
    pub temperature_min: Option<f64>,
    pub precipitation_sum: Option<f64>,
    pub precipitation_probability_max: Option<f64>,
    pub wind_speed_max: Option<f64>,
    pub wind_gusts_max: Option<f64>,
    pub sunrise: Option<String>,
    pub sunset: Option<String>,
    /// Énergie solaire reçue sur le plan des panneaux sur la journée (Wh/m²).
    #[serde(default)]
    pub solar_irradiation: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct WeatherData {
    pub timezone: Option<String>,
    pub current: CurrentWeather,
    pub hourly: Vec<HourlyPoint>,
    pub daily: Vec<DailyPoint>,
    /// Plan utilisé pour l'irradiance (nouvelle requête s'il change).
    #[serde(default)]
    pub solar_plane: Option<SolarPlane>,
    /// Absents si le fournisseur ne les propose pas ou si leur récupération a échoué.
    #[serde(default)]
    pub pollen: Option<PollenData>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WeatherLocation {
    pub name: Option<String>,
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeatherSnapshot {
    pub provider: String,
    pub attribution: String,
    pub location: WeatherLocation,
    pub fetched_at: DateTime<Utc>,
    pub data: WeatherData,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct WeatherStatus {
    pub last_attempt_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub last_error_at: Option<DateTime<Utc>>,
    /// Échec de la dernière récupération des pollens (la météo reste disponible).
    pub pollen_error: Option<String>,
}

pub trait WeatherProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn attribution(&self) -> &'static str;
    fn fetch(&self, latitude: f64, longitude: f64, plane: SolarPlane) -> BoxFuture<'_, Result<WeatherData, String>>;

    /// Pollens ; `Ok(None)` si le fournisseur ne les propose pas.
    fn fetch_pollen(&self, _latitude: f64, _longitude: f64) -> BoxFuture<'_, Result<Option<PollenData>, String>> {
        Box::pin(async { Ok(None) })
    }
}

pub struct OpenMeteo {
    http: reqwest::Client,
    base: String,
    air_quality_base: String,
}

impl OpenMeteo {
    pub fn new(http: reqwest::Client, base: &str, air_quality_base: &str) -> Self {
        Self {
            http,
            base: base.trim_end_matches('/').to_string(),
            air_quality_base: air_quality_base.trim_end_matches('/').to_string(),
        }
    }
}

impl WeatherProvider for OpenMeteo {
    fn id(&self) -> &'static str {
        "open-meteo"
    }

    fn attribution(&self) -> &'static str {
        "Données météo : Open-Meteo.com (CC BY 4.0)"
    }

    fn fetch(&self, latitude: f64, longitude: f64, plane: SolarPlane) -> BoxFuture<'_, Result<WeatherData, String>> {
        Box::pin(async move {
            let url = format!("{}/v1/forecast", self.base);
            let resp = self
                .http
                .get(url)
                .query(&[
                    ("latitude", format!("{latitude:.4}")),
                    ("longitude", format!("{longitude:.4}")),
                    (
                        "current",
                        "temperature_2m,relative_humidity_2m,apparent_temperature,precipitation,weather_code,\
                         wind_speed_10m,wind_gusts_10m,wind_direction_10m,is_day"
                            .into(),
                    ),
                    (
                        "hourly",
                        "temperature_2m,precipitation_probability,precipitation,weather_code,wind_speed_10m,\
                         global_tilted_irradiance"
                            .into(),
                    ),
                    ("tilt", format!("{:.0}", plane.tilt)),
                    ("azimuth", format!("{:.0}", plane.azimuth)),
                    (
                        "daily",
                        "weather_code,temperature_2m_max,temperature_2m_min,precipitation_sum,precipitation_probability_max,\
                         wind_speed_10m_max,wind_gusts_10m_max,sunrise,sunset"
                            .into(),
                    ),
                    ("timezone", "auto".into()),
                    ("forecast_days", "7".into()),
                    ("wind_speed_unit", "kmh".into()),
                ])
                .send()
                .await
                .map_err(|e| format!("fournisseur météo injoignable : {}", e.without_url()))?;
            let status = resp.status();
            let body: Value = resp
                .json()
                .await
                .map_err(|e| format!("réponse météo illisible : {}", e.without_url()))?;
            if !status.is_success() {
                let reason = body.get("reason").and_then(Value::as_str).unwrap_or("erreur inconnue");
                return Err(format!("fournisseur météo : {status} {reason}"));
            }
            let mut data = parse_open_meteo(&body)?;
            data.solar_plane = Some(plane);
            Ok(data)
        })
    }

    fn fetch_pollen(&self, latitude: f64, longitude: f64) -> BoxFuture<'_, Result<Option<PollenData>, String>> {
        Box::pin(async move {
            let variables = POLLEN_VARIABLES.join(",");
            let resp = self
                .http
                .get(format!("{}/v1/air-quality", self.air_quality_base))
                .query(&[
                    ("latitude", format!("{latitude:.4}")),
                    ("longitude", format!("{longitude:.4}")),
                    ("current", variables.clone()),
                    ("hourly", variables),
                    ("timezone", "auto".into()),
                    // Veille comprise : complète l'historique après une interruption.
                    ("past_days", "1".into()),
                    ("forecast_days", "4".into()),
                ])
                .send()
                .await
                .map_err(|e| format!("service des pollens injoignable : {}", e.without_url()))?;
            let status = resp.status();
            let body: Value = resp
                .json()
                .await
                .map_err(|e| format!("réponse pollens illisible : {}", e.without_url()))?;
            if !status.is_success() {
                let reason = body.get("reason").and_then(Value::as_str).unwrap_or("erreur inconnue");
                return Err(format!("service des pollens : {status} {reason}"));
            }
            let mut data = pollen::parse_open_meteo(&body)?;
            data.attribution = "Pollens : Open-Meteo.com, prévisions CAMS Europe de Copernicus (CC BY 4.0)".into();
            Ok(Some(data))
        })
    }
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

fn arr_num(v: &Value, key: &str, i: usize) -> Option<f64> {
    v.get(key)
        .and_then(Value::as_array)
        .and_then(|a| a.get(i))
        .and_then(Value::as_f64)
}

fn arr_str(v: &Value, key: &str, i: usize) -> Option<String> {
    v.get(key)
        .and_then(Value::as_array)
        .and_then(|a| a.get(i))
        .and_then(Value::as_str)
        .map(str::to_string)
}

pub fn parse_open_meteo(body: &Value) -> Result<WeatherData, String> {
    let current = body.get("current").ok_or("réponse météo sans données actuelles")?;
    let current = CurrentWeather {
        time: current.get("time").and_then(Value::as_str).map(str::to_string),
        temperature: num(current, "temperature_2m"),
        apparent_temperature: num(current, "apparent_temperature"),
        humidity: num(current, "relative_humidity_2m"),
        precipitation: num(current, "precipitation"),
        weather_code: current.get("weather_code").and_then(Value::as_i64),
        wind_speed: num(current, "wind_speed_10m"),
        wind_gusts: num(current, "wind_gusts_10m"),
        wind_direction: num(current, "wind_direction_10m"),
        is_day: current.get("is_day").and_then(Value::as_i64).map(|v| v == 1),
    };
    let mut hourly = Vec::new();
    // Irradiation journalière (Wh/m²) : somme des moyennes horaires, heures passées comprises.
    let mut irradiation: Vec<(String, f64)> = Vec::new();
    if let Some(h) = body.get("hourly") {
        let times = h.get("time").and_then(Value::as_array).cloned().unwrap_or_default();
        let now_hour = current.time.as_deref().map(|t| format!("{}:00", &t[..t.len().min(13)]));
        for (i, t) in times.iter().enumerate() {
            let Some(time) = t.as_str() else { continue };
            let irradiance = arr_num(h, "global_tilted_irradiance", i);
            if let (Some(g), Some(date)) = (irradiance, time.get(..10)) {
                match irradiation.last_mut() {
                    Some((d, sum)) if d == date => *sum += g.max(0.0),
                    _ => irradiation.push((date.to_string(), g.max(0.0))),
                }
            }
            if now_hour.as_deref().is_some_and(|n| time < n) || hourly.len() >= 48 {
                continue;
            }
            hourly.push(HourlyPoint {
                time: time.to_string(),
                temperature: arr_num(h, "temperature_2m", i),
                precipitation_probability: arr_num(h, "precipitation_probability", i),
                precipitation: arr_num(h, "precipitation", i),
                weather_code: h
                    .get("weather_code")
                    .and_then(Value::as_array)
                    .and_then(|a| a.get(i))
                    .and_then(Value::as_i64),
                wind_speed: arr_num(h, "wind_speed_10m", i),
                irradiance,
            });
        }
    }
    let mut daily = Vec::new();
    if let Some(d) = body.get("daily") {
        let dates = d.get("time").and_then(Value::as_array).cloned().unwrap_or_default();
        for (i, date) in dates.iter().enumerate() {
            let Some(date) = date.as_str() else { continue };
            daily.push(DailyPoint {
                date: date.to_string(),
                weather_code: d
                    .get("weather_code")
                    .and_then(Value::as_array)
                    .and_then(|a| a.get(i))
                    .and_then(Value::as_i64),
                temperature_max: arr_num(d, "temperature_2m_max", i),
                temperature_min: arr_num(d, "temperature_2m_min", i),
                precipitation_sum: arr_num(d, "precipitation_sum", i),
                precipitation_probability_max: arr_num(d, "precipitation_probability_max", i),
                wind_speed_max: arr_num(d, "wind_speed_10m_max", i),
                wind_gusts_max: arr_num(d, "wind_gusts_10m_max", i),
                sunrise: arr_str(d, "sunrise", i),
                sunset: arr_str(d, "sunset", i),
                solar_irradiation: irradiation
                    .iter()
                    .find(|(day, _)| day == date)
                    .map(|(_, wh)| wh.round()),
            });
        }
    }
    Ok(WeatherData {
        timezone: body.get("timezone").and_then(Value::as_str).map(str::to_string),
        current,
        hourly,
        daily,
        solar_plane: None,
        pollen: None,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct GeoResult {
    pub name: String,
    pub admin1: Option<String>,
    pub country: Option<String>,
    pub latitude: f64,
    pub longitude: f64,
}

pub struct WeatherService {
    provider: Arc<dyn WeatherProvider>,
    http: reqwest::Client,
    geocoding_base: String,
    snapshot: RwLock<Option<WeatherSnapshot>>,
    status: RwLock<WeatherStatus>,
    refresh: Notify,
    last_manual: Mutex<Option<Instant>>,
}

impl WeatherService {
    pub fn new(provider: Arc<dyn WeatherProvider>, http: reqwest::Client, geocoding_base: &str) -> Self {
        Self {
            provider,
            http,
            geocoding_base: geocoding_base.trim_end_matches('/').to_string(),
            snapshot: RwLock::new(None),
            status: RwLock::new(WeatherStatus::default()),
            refresh: Notify::new(),
            last_manual: Mutex::new(None),
        }
    }

    pub async fn load_cache(&self, db: &PgPool) {
        let row: Result<Option<(Value, Value, DateTime<Utc>)>, _> =
            sqlx::query_as("SELECT location, payload, fetched_at FROM weather_cache WHERE provider = $1")
                .bind(self.provider.id())
                .fetch_optional(db)
                .await;
        if let Ok(Some((location, payload, fetched_at))) = row {
            if let (Ok(location), Ok(data)) = (serde_json::from_value(location), serde_json::from_value(payload)) {
                *self.snapshot.write().expect("verrou météo") = Some(WeatherSnapshot {
                    provider: self.provider.id().into(),
                    attribution: self.provider.attribution().into(),
                    location,
                    fetched_at,
                    data,
                });
            }
        }
    }

    pub fn snapshot(&self) -> Option<WeatherSnapshot> {
        self.snapshot.read().expect("verrou météo").clone()
    }

    pub fn status(&self) -> WeatherStatus {
        self.status.read().expect("verrou météo").clone()
    }

    /// Valeur actuelle pour les automatisations (uniquement si < 2 h).
    pub fn current_value(&self, field: &str) -> Option<f64> {
        let snap = self.snapshot()?;
        if (Utc::now() - snap.fetched_at).num_minutes() > 120 {
            return None;
        }
        let c = &snap.data.current;
        match field {
            "temperature" => c.temperature,
            "apparent_temperature" => c.apparent_temperature,
            "humidity" => c.humidity,
            "wind_speed" => c.wind_speed,
            "wind_gusts" => c.wind_gusts,
            "precipitation" => c.precipitation,
            // Pollens : nom de la variable Open-Meteo (`grass_pollen`...).
            other => snap.data.pollen.as_ref()?.current.get(other),
        }
    }

    /// Actualisation manuelle, limitée à une par minute.
    pub fn request_refresh(&self) -> Result<(), String> {
        let mut last = self.last_manual.lock().expect("verrou météo");
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            return Err("actualisation déjà demandée il y a moins d'une minute".into());
        }
        *last = Some(Instant::now());
        self.refresh.notify_one();
        Ok(())
    }

    pub async fn geocode(&self, query: &str) -> Result<Vec<GeoResult>, String> {
        let resp = self
            .http
            .get(format!("{}/v1/search", self.geocoding_base))
            .query(&[("name", query), ("count", "6"), ("language", "fr"), ("format", "json")])
            .send()
            .await
            .map_err(|e| format!("service de géocodage injoignable : {}", e.without_url()))?;
        let body: Value = resp
            .json()
            .await
            .map_err(|e| format!("réponse de géocodage illisible : {}", e.without_url()))?;
        Ok(body
            .get("results")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|r| {
                        Some(GeoResult {
                            name: r.get("name")?.as_str()?.to_string(),
                            admin1: r.get("admin1").and_then(Value::as_str).map(str::to_string),
                            country: r.get("country").and_then(Value::as_str).map(str::to_string),
                            latitude: r.get("latitude")?.as_f64()?,
                            longitude: r.get("longitude")?.as_f64()?,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    async fn fetch_and_store(&self, app: &AppState, location: WeatherLocation) {
        let now = Utc::now();
        self.status.write().expect("verrou météo").last_attempt_at = Some(now);
        let plane = app.settings.get().energy.pv_system.plane();
        match self.provider.fetch(location.latitude, location.longitude, plane).await {
            Ok(mut data) => {
                data.pollen = self.fetch_pollen(app, &location).await;
                let snapshot = WeatherSnapshot {
                    provider: self.provider.id().into(),
                    attribution: self.provider.attribution().into(),
                    location: location.clone(),
                    fetched_at: now,
                    data,
                };
                let had_error = self.status.read().expect("verrou météo").last_error.is_some();
                {
                    let mut status = self.status.write().expect("verrou météo");
                    status.last_error = None;
                    status.last_error_at = None;
                }
                if had_error {
                    app.events
                        .info(Category::Weather, "weather", "Service météo de nouveau disponible");
                }
                let persisted = sqlx::query(
                    "INSERT INTO weather_cache (provider, location, payload, fetched_at) VALUES ($1, $2, $3, $4)
                     ON CONFLICT (provider) DO UPDATE SET location = EXCLUDED.location, payload = EXCLUDED.payload, fetched_at = EXCLUDED.fetched_at",
                )
                .bind(&snapshot.provider)
                .bind(serde_json::to_value(&snapshot.location).unwrap_or(Value::Null))
                .bind(serde_json::to_value(&snapshot.data).unwrap_or(Value::Null))
                .bind(now)
                .execute(&app.db)
                .await;
                if let Err(e) = persisted {
                    tracing::warn!(erreur = %crate::storage::describe_db_error(&e), "cache météo non enregistré");
                }
                *self.snapshot.write().expect("verrou météo") = Some(snapshot);
                app.hub.publish("weather", &serde_json::json!({ "fetched_at": now }));
            }
            Err(e) => {
                let first = self.status.read().expect("verrou météo").last_error.is_none();
                {
                    let mut status = self.status.write().expect("verrou météo");
                    status.last_error = Some(e.clone());
                    status.last_error_at = Some(now);
                }
                if first {
                    app.events.warn(
                        Category::Weather,
                        "weather",
                        format!("Récupération de la météo impossible : {e}"),
                    );
                }
            }
        }
    }

    /// Pollens d'une récupération réussie : pics journaliers ajoutés à
    /// l'historique ; en cas d'échec, l'erreur est mémorisée et seule la météo
    /// est mise à jour.
    async fn fetch_pollen(&self, app: &AppState, location: &WeatherLocation) -> Option<PollenData> {
        match self.provider.fetch_pollen(location.latitude, location.longitude).await {
            Ok(data) => {
                self.status.write().expect("verrou météo").pollen_error = None;
                if let Some(data) = &data {
                    let tz: chrono_tz::Tz = app
                        .settings
                        .get()
                        .general
                        .timezone
                        .parse()
                        .unwrap_or(chrono_tz::Europe::Paris);
                    let today = Utc::now().with_timezone(&tz).date_naive();
                    if let Err(e) = pollen::store_history(&app.db, data, today).await {
                        tracing::warn!(erreur = %crate::storage::describe_db_error(&e), "historique des pollens non enregistré");
                    }
                }
                data
            }
            Err(e) => {
                let previous = self
                    .status
                    .write()
                    .expect("verrou météo")
                    .pollen_error
                    .replace(e.clone());
                if previous.is_none() {
                    tracing::warn!(erreur = %e, "pollens non récupérés");
                }
                None
            }
        }
    }
}

pub async fn run_weather(app: AppState, shutdown: CancellationToken) {
    let mut settings_rx = app.settings.subscribe();
    loop {
        let s = app.settings.get().weather;
        if let (true, Some(latitude), Some(longitude)) = (s.enabled, s.latitude, s.longitude) {
            let location = WeatherLocation {
                name: s.location_name.clone(),
                latitude,
                longitude,
            };
            let snapshot = app.weather.snapshot();
            let plane = app.settings.get().energy.pv_system.plane();
            let moved = snapshot.as_ref().is_none_or(|snap| {
                (snap.location.latitude - latitude).abs() > 1e-4
                    || (snap.location.longitude - longitude).abs() > 1e-4
                    || snap.data.solar_plane != Some(plane)
            });
            let age = snapshot
                .as_ref()
                .map(|snap| (Utc::now() - snap.fetched_at).num_seconds())
                .unwrap_or(i64::MAX);
            let refresh_s = i64::from(s.refresh_minutes) * 60;
            // En cas d'erreur, nouvel essai après 5 minutes au plus tôt.
            let recently_failed = app
                .weather
                .status()
                .last_error_at
                .is_some_and(|t| (Utc::now() - t).num_seconds() < 300);
            if (moved || age >= refresh_s) && !recently_failed {
                app.weather.fetch_and_store(&app, location).await;
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(60)) => {}
            _ = app.weather.refresh.notified() => {
                // Actualisation manuelle : on ignore la limite d'erreur récente.
                let s = app.settings.get().weather;
                if let (true, Some(latitude), Some(longitude)) = (s.enabled, s.latitude, s.longitude) {
                    app.weather.fetch_and_store(&app, WeatherLocation { name: s.location_name, latitude, longitude }).await;
                }
            }
            changed = settings_rx.changed() => {
                if changed.is_err() { return; }
            }
            _ = shutdown.cancelled() => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_open_meteo_payload() {
        let body = json!({
            "timezone": "Europe/Paris",
            "current": {"time": "2026-10-27T10:15", "temperature_2m": 12.3, "relative_humidity_2m": 81, "apparent_temperature": 10.4,
                        "precipitation": 0.2, "weather_code": 61, "wind_speed_10m": 14.0, "wind_gusts_10m": 31.0,
                        "wind_direction_10m": 230, "is_day": 1},
            "hourly": {"time": ["2026-10-27T09:00", "2026-10-27T10:00", "2026-10-27T11:00"],
                       "temperature_2m": [11.0, 12.0, null], "precipitation_probability": [10, 20, 30],
                       "precipitation": [0, 0.1, 0.4], "weather_code": [3, 61, 63], "wind_speed_10m": [10, 12, 15],
                       "global_tilted_irradiance": [68.8, 196.7, 100.8]},
            "daily": {"time": ["2026-10-27"], "weather_code": [63], "temperature_2m_max": [14.1], "temperature_2m_min": [8.2],
                      "precipitation_sum": [4.5], "precipitation_probability_max": [80], "wind_speed_10m_max": [25],
                      "wind_gusts_10m_max": [48], "sunrise": ["2026-10-27T07:21"], "sunset": ["2026-10-27T17:39"]}
        });
        let data = parse_open_meteo(&body).unwrap();
        assert_eq!(data.current.temperature, Some(12.3));
        assert_eq!(data.current.is_day, Some(true));
        assert_eq!(data.hourly.len(), 2, "les heures passées sont ignorées");
        assert_eq!(data.hourly[0].time, "2026-10-27T10:00");
        assert_eq!(
            data.hourly[1].temperature, None,
            "valeur manquante conservée comme absente"
        );
        assert_eq!(data.daily[0].temperature_min, Some(8.2));
        assert_eq!(data.timezone.as_deref(), Some("Europe/Paris"));
        assert_eq!(data.hourly[0].irradiance, Some(196.7));
        assert_eq!(
            data.daily[0].solar_irradiation,
            Some(366.0),
            "heures passées comprises dans le cumul journalier"
        );
    }

    #[test]
    fn missing_current_block_is_an_error() {
        assert!(parse_open_meteo(&json!({"hourly": {}})).is_err());
    }
}
