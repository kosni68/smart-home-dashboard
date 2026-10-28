//! Types de mesures connus : unité canonique, libellé et plage plausible.
//! Les types personnalisés sont acceptés (nom en snake_case) sans plage.
//! Les états binaires (`smoke`) valent 1 quand ils sont actifs, 0 sinon.

use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize)]
pub struct KindInfo {
    pub key: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
    pub min: f64,
    pub max: f64,
}

const fn k(key: &'static str, label: &'static str, unit: &'static str, min: f64, max: f64) -> KindInfo {
    KindInfo {
        key,
        label,
        unit,
        min,
        max,
    }
}

pub const KNOWN_KINDS: &[KindInfo] = &[
    k("temperature", "Température", "°C", -80.0, 100.0),
    k("humidity", "Humidité", "%", 0.0, 100.0),
    k("battery", "Batterie", "%", 0.0, 100.0),
    k("pressure", "Pression", "hPa", 300.0, 1200.0),
    k("illuminance", "Luminosité", "lx", 0.0, 200_000.0),
    k("co2", "CO₂", "ppm", 0.0, 10_000.0),
    k("voltage", "Tension", "V", 0.0, 1_000.0),
    k("current", "Courant", "A", -1_000.0, 1_000.0),
    k("position", "Position", "%", 0.0, 100.0),
    k("smoke", "Fumée", "", 0.0, 1.0),
    k("power", "Puissance", "W", -1_000_000.0, 1_000_000.0),
    k("energy", "Énergie", "Wh", 0.0, 1e12),
    k("pv_power", "Puissance photovoltaïque", "W", 0.0, 1_000_000.0),
    k("consumption_power", "Puissance consommée", "W", 0.0, 1_000_000.0),
    k("grid_import_power", "Puissance importée", "W", 0.0, 1_000_000.0),
    k("grid_export_power", "Puissance injectée", "W", 0.0, 1_000_000.0),
    k("pv_energy", "Production cumulée", "Wh", 0.0, 1e12),
    k("consumption_energy", "Consommation cumulée", "Wh", 0.0, 1e12),
    k("grid_import_energy", "Énergie importée cumulée", "Wh", 0.0, 1e12),
    k("grid_export_energy", "Énergie injectée cumulée", "Wh", 0.0, 1e12),
];

pub fn kind_info(key: &str) -> Option<&'static KindInfo> {
    KNOWN_KINDS.iter().find(|k| k.key == key)
}

pub fn validate_kind_name(key: &str) -> Result<(), String> {
    let ok = !key.is_empty()
        && key.len() <= 32
        && key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "type de mesure « {key} » invalide (snake_case, 32 caractères max.)"
        ))
    }
}

/// Convertit une valeur vers l'unité canonique de son type.
pub fn normalize_unit(kind: &str, value: f64, unit: Option<&str>) -> Result<(f64, String), String> {
    let canonical = kind_info(kind).map(|k| k.unit);
    let unit = unit.map(str::trim).filter(|u| !u.is_empty());
    match (canonical, unit) {
        (Some(c), None) => Ok((value, c.to_string())),
        (None, None) => Ok((value, String::new())),
        (None, Some(u)) => Ok((value, u.to_string())),
        (Some(c), Some(u)) => {
            let lower = u.to_lowercase();
            let converted = match (c, lower.as_str()) {
                ("°C", "°c" | "c" | "celsius") => Some(value),
                ("°C", "°f" | "f" | "fahrenheit") => Some((value - 32.0) * 5.0 / 9.0),
                ("°C", "k" | "kelvin") => Some(value - 273.15),
                ("%", "%") => Some(value),
                ("W", "w") => Some(value),
                ("W", "kw") => Some(value * 1_000.0),
                ("Wh", "wh") => Some(value),
                ("Wh", "kwh") => Some(value * 1_000.0),
                ("Wh", "mwh") => Some(value * 1_000_000.0),
                ("hPa", "hpa" | "mbar") => Some(value),
                ("hPa", "pa") => Some(value / 100.0),
                ("V", "v") | ("A", "a") | ("lx", "lx" | "lux") | ("ppm", "ppm") => Some(value),
                ("A", "ma") => Some(value / 1_000.0),
                ("V", "mv") => Some(value / 1_000.0),
                _ => None,
            };
            converted
                .map(|v| (v, c.to_string()))
                .ok_or_else(|| format!("unité « {u} » incompatible avec le type {kind} ({c})"))
        }
    }
}

/// Vérifie qu'une valeur est finie et plausible.
pub fn validate_value(kind: &str, value: f64, min: Option<f64>, max: Option<f64>) -> Result<(), String> {
    if !value.is_finite() {
        return Err("valeur non finie".into());
    }
    let info = kind_info(kind);
    let lo = min.or(info.map(|k| k.min));
    let hi = max.or(info.map(|k| k.max));
    if let Some(lo) = lo {
        if value < lo {
            return Err(format!("valeur {value} inférieure au minimum plausible ({lo})"));
        }
    }
    if let Some(hi) = hi {
        if value > hi {
            return Err(format!("valeur {value} supérieure au maximum plausible ({hi})"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_common_units() {
        assert_eq!(normalize_unit("power", 1.5, Some("kW")).unwrap(), (1500.0, "W".into()));
        assert_eq!(
            normalize_unit("energy", 2.0, Some("kWh")).unwrap(),
            (2000.0, "Wh".into())
        );
        assert_eq!(
            normalize_unit("voltage", 3010.0, Some("mV")).unwrap(),
            (3.01, "V".into())
        );
        let (c, _) = normalize_unit("temperature", 212.0, Some("°F")).unwrap();
        assert!((c - 100.0).abs() < 1e-9);
        assert_eq!(normalize_unit("temperature", 21.0, None).unwrap(), (21.0, "°C".into()));
    }

    #[test]
    fn rejects_incompatible_units() {
        assert!(normalize_unit("temperature", 21.0, Some("kW")).is_err());
    }

    #[test]
    fn custom_kinds_keep_their_unit() {
        assert_eq!(
            normalize_unit("water_level", 42.0, Some("cm")).unwrap(),
            (42.0, "cm".into())
        );
    }

    #[test]
    fn plausibility_ranges() {
        assert!(validate_value("temperature", 21.7, None, None).is_ok());
        assert!(validate_value("temperature", 250.0, None, None).is_err());
        assert!(validate_value("humidity", -1.0, None, None).is_err());
        assert!(validate_value("temperature", 21.0, Some(25.0), None).is_err());
        assert!(validate_value("smoke", 1.0, None, None).is_ok());
        assert!(validate_value("smoke", 2.0, None, None).is_err());
        assert!(validate_value("custom", f64::NAN, None, None).is_err());
    }

    #[test]
    fn kind_names() {
        assert!(validate_kind_name("temperature").is_ok());
        assert!(validate_kind_name("pv_power_2").is_ok());
        assert!(validate_kind_name("Temp").is_err());
        assert!(validate_kind_name("1abc").is_err());
        assert!(validate_kind_name("").is_err());
    }
}
