//! Zones géographiques : arrivée ou départ d'un téléphone suivi (déclencheur)
//! et présence dans la zone (condition), d'après les positions envoyées par
//! l'application Android (voir [`crate::location`]).
//!
//! Une zone est un cercle autour de la maison (position de Configuration ›
//! Météo) ou d'un point choisi. Protections contre les déclenchements
//! intempestifs :
//! - un relevé dont l'incertitude dépasse le rayon ne fait pas entrer dans la
//!   zone ;
//! - on n'en sort qu'au-delà d'une marge (hystérésis) : un téléphone immobile
//!   à la limite ne déclenche pas en boucle ;
//! - un franchissement n'est retenu qu'entre deux relevés nets espacés d'une
//!   heure au plus (téléphone éteint loin de la maison puis rallumé chez soi :
//!   pas d'« arrivée ») et signalé moins de 5 minutes après le relevé (lot
//!   envoyé après une coupure du réseau : état mis à jour sans déclencher).

use chrono::Duration;

use super::*;

/// Rayon d'une zone, en mètres.
pub const MIN_ZONE_RADIUS_METERS: u32 = 50;
pub const MAX_ZONE_RADIUS_METERS: u32 = 100_000;
/// Âge maximal d'une position prise en compte (condition, état précédent d'un
/// franchissement).
pub const MAX_POSITION_AGE_MINUTES: i64 = 60;
/// Retard maximal d'un relevé pour déclencher un scénario.
pub const MAX_TRIGGER_LAG_MINUTES: i64 = 5;

pub(super) const NO_TRACKER: &str = "aucun téléphone suivi : ajoutez-en un (Configuration › Localisation)";

const EARTH_RADIUS_M: f64 = 6_371_008.8;

/// Position WGS 84.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct GeoPoint {
    pub latitude: f64,
    pub longitude: f64,
}

impl GeoPoint {
    pub fn is_valid(self) -> bool {
        self.latitude.is_finite()
            && self.longitude.is_finite()
            && (-90.0..=90.0).contains(&self.latitude)
            && (-180.0..=180.0).contains(&self.longitude)
    }
}

impl From<sun::Location> for GeoPoint {
    fn from(l: sun::Location) -> Self {
        Self {
            latitude: l.latitude,
            longitude: l.longitude,
        }
    }
}

impl From<&Point> for GeoPoint {
    fn from(p: &Point) -> Self {
        Self {
            latitude: p.latitude,
            longitude: p.longitude,
        }
    }
}

/// Arrivée dans la zone ou départ.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ZoneEvent {
    Enter,
    Leave,
}

/// Distance à vol d'oiseau, en mètres (formule de haversine).
pub fn distance_meters(a: GeoPoint, b: GeoPoint) -> f64 {
    let (lat1, lat2) = (a.latitude.to_radians(), b.latitude.to_radians());
    let d_lat = lat2 - lat1;
    let d_lon = (b.longitude - a.longitude).to_radians();
    let h = (d_lat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (d_lon / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_M * h.sqrt().min(1.0).asin()
}

/// Marge au-delà du rayon avant de considérer le téléphone sorti : 20 % du
/// rayon, de 30 à 500 m.
pub fn leave_margin(radius: f64) -> f64 {
    (radius * 0.2).clamp(30.0, 500.0)
}

/// Présence d'un relevé dans la zone : `Some(true)` dedans, `Some(false)`
/// nettement dehors, `None` indécis (bordure ou relevé trop imprécis).
pub fn classify(point: &Point, center: GeoPoint, radius: f64) -> Option<bool> {
    let distance = distance_meters(center, point.into());
    let accuracy = point.accuracy.unwrap_or(0.0);
    if distance - accuracy > radius + leave_margin(radius) {
        Some(false)
    } else if distance <= radius && accuracy <= radius {
        Some(true)
    } else {
        None
    }
}

/// Dernier état net d'un téléphone vis-à-vis d'une zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoneState {
    pub inside: bool,
    /// Instant du relevé qui l'a établi.
    pub at: DateTime<Utc>,
}

/// État après un nouveau relevé, et le franchissement à signaler s'il y a lieu.
pub fn zone_step(
    previous: Option<ZoneState>,
    point: &Point,
    center: GeoPoint,
    radius: f64,
    now: DateTime<Utc>,
) -> (Option<ZoneState>, Option<ZoneEvent>) {
    // Relevé plus ancien que l'état connu (envoi en retard) : ignoré.
    if previous.is_some_and(|p| point.recorded_at <= p.at) {
        return (previous, None);
    }
    let Some(inside) = classify(point, center, radius) else {
        return (previous, None);
    };
    let crossed = previous
        .is_some_and(|p| p.inside != inside && point.recorded_at - p.at <= Duration::minutes(MAX_POSITION_AGE_MINUTES));
    let timely = now - point.recorded_at <= Duration::minutes(MAX_TRIGGER_LAG_MINUTES);
    let event = (crossed && timely).then_some(if inside { ZoneEvent::Enter } else { ZoneEvent::Leave });
    (
        Some(ZoneState {
            inside,
            at: point.recorded_at,
        }),
        event,
    )
}

/// Le téléphone est dans la zone d'après sa dernière position (d'une heure au
/// plus) ; erreur si on ne peut pas le savoir.
fn tracker_inside(t: &Tracker, center: GeoPoint, radius: f64, now: DateTime<Utc>) -> Result<bool, String> {
    if !t.enabled {
        return Err(format!("suivi de « {} » désactivé", t.name));
    }
    let p = t
        .last_point
        .as_ref()
        .ok_or_else(|| format!("aucune position reçue de « {} »", t.name))?;
    if now - p.recorded_at > Duration::minutes(MAX_POSITION_AGE_MINUTES) {
        return Err(format!(
            "position de « {} » trop ancienne (plus de {MAX_POSITION_AGE_MINUTES} min)",
            t.name
        ));
    }
    Ok(distance_meters(center, p.into()) <= radius)
}

/// Condition de zone : `tracker_id` dans la zone (ou dehors si `inside` est
/// faux) ; sans téléphone désigné, au moins un téléphone dans la zone (ou
/// aucun). Les téléphones dont le suivi est désactivé sont ignorés.
pub fn eval_zone(
    trackers: &[Tracker],
    tracker_id: Option<Uuid>,
    center: GeoPoint,
    radius: f64,
    inside: bool,
    now: DateTime<Utc>,
) -> Result<bool, String> {
    if let Some(id) = tracker_id {
        let t = trackers.iter().find(|t| t.id == id).ok_or("téléphone introuvable")?;
        return Ok(tracker_inside(t, center, radius, now)? == inside);
    }
    let mut enabled = trackers.iter().filter(|t| t.enabled).peekable();
    if enabled.peek().is_none() {
        return Err(NO_TRACKER.into());
    }
    let mut unknown = None;
    for t in enabled {
        match tracker_inside(t, center, radius, now) {
            // Un téléphone dans la zone suffit à conclure.
            Ok(true) => return Ok(inside),
            Ok(false) => {}
            Err(e) => unknown = unknown.or(Some(e)),
        }
    }
    match unknown {
        Some(e) => Err(e),
        None => Ok(!inside),
    }
}

/// Zone que l'application d'un téléphone surveille : en mode automatique, elle
/// relève sa position plus souvent à l'approche de la limite (voir `android/`).
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct WatchedZone {
    pub latitude: f64,
    pub longitude: f64,
    pub radius_meters: u32,
}

/// Zones des scénarios qui concernent un téléphone : déclencheurs et conditions
/// de zone qui le désignent ou valent pour tout téléphone, centre résolu (la
/// maison par défaut), sans doublon. Une condition compte aussi : elle lit la
/// dernière position, qui doit être fraîche à l'arrivée.
pub fn watched_zones<'a>(
    definitions: impl IntoIterator<Item = &'a Definition>,
    tracker_id: Uuid,
    home: Option<GeoPoint>,
) -> Vec<WatchedZone> {
    let mut zones: Vec<WatchedZone> = Vec::new();
    for def in definitions {
        let trigger = match &def.trigger {
            Trigger::Zone {
                tracker_id,
                center,
                radius_meters,
                ..
            } => Some((*tracker_id, *center, *radius_meters)),
            _ => None,
        };
        let conditions = def.conditions.iter().filter_map(|c| match c {
            Condition::Zone {
                tracker_id,
                center,
                radius_meters,
                ..
            } => Some((*tracker_id, *center, *radius_meters)),
            _ => None,
        });
        for (target, center, radius_meters) in trigger.into_iter().chain(conditions) {
            if target.is_some_and(|id| id != tracker_id) {
                continue;
            }
            let Some(c) = center.or(home).filter(|c| c.is_valid()) else {
                continue;
            };
            let zone = WatchedZone {
                latitude: c.latitude,
                longitude: c.longitude,
                radius_meters,
            };
            if !zones.contains(&zone) {
                zones.push(zone);
            }
        }
    }
    zones
}

/// Erreurs d'une zone (déclencheur ou condition) : champ relatif et message.
pub(super) fn zone_problems(
    ctx: &ValidationContext,
    tracker_id: Option<Uuid>,
    center: Option<GeoPoint>,
    radius_meters: u32,
) -> Vec<(&'static str, String)> {
    let mut problems = Vec::new();
    match tracker_id {
        Some(id) if !ctx.trackers.contains(&id) => problems.push(("tracker_id", "téléphone introuvable".into())),
        None if ctx.trackers.is_empty() => problems.push(("tracker_id", NO_TRACKER.into())),
        _ => {}
    }
    match center {
        None if ctx.location.is_none() => problems.push(("center", MISSING_LOCATION.into())),
        Some(c) if !c.is_valid() => problems.push(("center", "latitude de -90 à 90, longitude de -180 à 180".into())),
        _ => {}
    }
    if !(MIN_ZONE_RADIUS_METERS..=MAX_ZONE_RADIUS_METERS).contains(&radius_meters) {
        problems.push((
            "radius_meters",
            format!(
                "rayon de {MIN_ZONE_RADIUS_METERS} m à {} km",
                MAX_ZONE_RADIUS_METERS / 1000
            ),
        ));
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: GeoPoint = GeoPoint {
        latitude: 47.75,
        longitude: 7.34,
    };

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    /// Relevé à `north` mètres au nord de la maison.
    fn point(north: f64, accuracy: Option<f64>, when: &str) -> Point {
        Point {
            recorded_at: at(when),
            latitude: HOME.latitude + north / 111_195.0,
            longitude: HOME.longitude,
            altitude: None,
            speed: None,
            bearing: None,
            accuracy,
            battery: None,
        }
    }

    fn tracker(name: &str, enabled: bool, last_point: Option<Point>) -> Tracker {
        Tracker {
            id: Uuid::new_v4(),
            name: name.into(),
            enabled,
            created_at: at("2026-12-01T00:00:00Z"),
            last_seen_at: None,
            app_version: None,
            last_point,
        }
    }

    #[test]
    fn distances_follow_the_haversine_formula() {
        let paris = GeoPoint {
            latitude: 48.8566,
            longitude: 2.3522,
        };
        // Même référence que le calcul de l'interface (features/location/geo.ts).
        let lyon = GeoPoint {
            latitude: 45.764,
            longitude: 4.8357,
        };
        let d = distance_meters(paris, lyon);
        assert!((d - 391_500.0).abs() < 500.0, "{d}");
        assert!(distance_meters(HOME, HOME).abs() < 1e-6);
        let p = point(250.0, None, "2026-12-05T12:00:00Z");
        assert!((distance_meters(HOME, (&p).into()) - 250.0).abs() < 1.0);
    }

    #[test]
    fn the_border_band_and_imprecise_points_are_undecided() {
        let when = "2026-12-05T12:00:00Z";
        // Rayon 200 m : marge de 40 m pour sortir.
        assert_eq!(classify(&point(150.0, Some(10.0), when), HOME, 200.0), Some(true));
        assert_eq!(classify(&point(220.0, Some(10.0), when), HOME, 200.0), None);
        assert_eq!(classify(&point(260.0, Some(10.0), when), HOME, 200.0), Some(false));
        // Relevé plus imprécis que la zone : jamais « dedans ».
        assert_eq!(classify(&point(50.0, Some(300.0), when), HOME, 200.0), None);
        // Imprécis mais loin : nettement dehors.
        assert_eq!(classify(&point(5_000.0, Some(800.0), when), HOME, 200.0), Some(false));
        assert_eq!(leave_margin(100.0), 30.0);
        assert_eq!(leave_margin(50_000.0), 500.0);
    }

    #[test]
    fn crossing_into_the_zone_fires_once() {
        let now = at("2026-12-05T18:00:00Z");
        let away = point(3_000.0, Some(8.0), "2026-12-05T17:58:00Z");
        let (state, event) = zone_step(None, &away, HOME, 300.0, now);
        assert_eq!(event, None, "premier relevé : état établi sans déclencher");
        let home = point(100.0, Some(8.0), "2026-12-05T17:59:30Z");
        let (state, event) = zone_step(state, &home, HOME, 300.0, now);
        assert_eq!(event, Some(ZoneEvent::Enter));
        let again = point(20.0, Some(8.0), "2026-12-05T17:59:50Z");
        assert_eq!(zone_step(state, &again, HOME, 300.0, now).1, None);
        let gone = point(2_000.0, Some(8.0), "2026-12-05T17:59:55Z");
        assert_eq!(zone_step(state, &gone, HOME, 300.0, now).1, Some(ZoneEvent::Leave));
    }

    #[test]
    fn jitter_at_the_border_does_not_fire() {
        let now = at("2026-12-05T18:00:00Z");
        let mut state = zone_step(None, &point(150.0, Some(5.0), "2026-12-05T17:50:00Z"), HOME, 200.0, now).0;
        for (i, north) in [210.0, 190.0, 225.0, 199.0, 230.0].into_iter().enumerate() {
            let p = point(north, Some(5.0), &format!("2026-12-05T17:5{}:00Z", i + 1));
            let (next, event) = zone_step(state, &p, HOME, 200.0, now);
            assert_eq!(event, None, "{north} m");
            state = next;
        }
        assert_eq!(state.map(|s| s.inside), Some(true));
    }

    #[test]
    fn stale_states_and_late_reports_do_not_fire() {
        let now = at("2026-12-05T18:00:00Z");
        // Téléphone éteint loin de la maison puis rallumé chez soi.
        let away = zone_step(None, &point(5_000.0, None, "2026-12-05T15:00:00Z"), HOME, 300.0, now).0;
        let (state, event) = zone_step(away, &point(10.0, Some(10.0), "2026-12-05T17:59:00Z"), HOME, 300.0, now);
        assert_eq!(event, None);
        assert_eq!(state.map(|s| s.inside), Some(true));

        // Lot envoyé après une coupure : arrivée vieille de 20 minutes.
        let away = zone_step(None, &point(5_000.0, None, "2026-12-05T17:30:00Z"), HOME, 300.0, now).0;
        let (state, event) = zone_step(away, &point(10.0, Some(10.0), "2026-12-05T17:40:00Z"), HOME, 300.0, now);
        assert_eq!(event, None);
        assert_eq!(state.map(|s| s.inside), Some(true));

        // Relevé plus ancien que l'état connu : ignoré.
        let older = point(5_000.0, None, "2026-12-05T17:35:00Z");
        assert_eq!(zone_step(state, &older, HOME, 300.0, now), (state, None));
    }

    #[test]
    fn zone_condition_for_one_phone_or_any() {
        let now = at("2026-12-05T18:00:00Z");
        let home = tracker("Léa", true, Some(point(40.0, Some(10.0), "2026-12-05T17:55:00Z")));
        let away = tracker("Tom", true, Some(point(8_000.0, Some(10.0), "2026-12-05T17:58:00Z")));
        let off = tracker("Ancien", false, None);
        let all = [home.clone(), away.clone(), off.clone()];

        assert_eq!(eval_zone(&all, Some(home.id), HOME, 200.0, true, now), Ok(true));
        assert_eq!(eval_zone(&all, Some(away.id), HOME, 200.0, true, now), Ok(false));
        assert_eq!(eval_zone(&all, Some(away.id), HOME, 200.0, false, now), Ok(true));
        assert!(
            eval_zone(&all, Some(off.id), HOME, 200.0, true, now)
                .unwrap_err()
                .contains("désactivé")
        );
        assert!(eval_zone(&all, Some(Uuid::new_v4()), HOME, 200.0, true, now).is_err());

        // Au moins un téléphone à la maison / aucun (désactivés ignorés).
        assert_eq!(eval_zone(&all, None, HOME, 200.0, true, now), Ok(true));
        assert_eq!(eval_zone(&all, None, HOME, 200.0, false, now), Ok(false));
        let nobody = [away.clone(), off];
        assert_eq!(eval_zone(&nobody, None, HOME, 200.0, true, now), Ok(false));
        assert_eq!(eval_zone(&nobody, None, HOME, 200.0, false, now), Ok(true));
        assert_eq!(eval_zone(&[], None, HOME, 200.0, true, now), Err(NO_TRACKER.into()));
    }

    #[test]
    fn phones_watch_the_zones_of_their_scenarios() {
        let lea = Uuid::new_v4();
        let tom = Uuid::new_v4();
        let work = GeoPoint {
            latitude: 47.8,
            longitude: 7.3,
        };
        let def = |trigger: Value, conditions: Value| -> Definition {
            serde_json::from_value(json!({ "trigger": trigger, "conditions": conditions, "actions": [] })).unwrap()
        };
        let defs = [
            // Léa arrive à la maison (centre par défaut).
            def(
                json!({ "type": "zone", "tracker_id": lea, "event": "enter", "radius_meters": 300 }),
                json!([]),
            ),
            // N'importe quel téléphone quitte le travail ; condition : Tom à la maison.
            def(
                json!({ "type": "zone", "event": "leave", "center": work, "radius_meters": 1000 }),
                json!([{ "type": "zone", "tracker_id": tom, "radius_meters": 300 }]),
            ),
            // Personne à la maison (même zone que la première : pas de doublon).
            def(
                json!({ "type": "interval", "minutes": 30 }),
                json!([{ "type": "zone", "radius_meters": 300, "inside": false }]),
            ),
        ];
        let at_home = WatchedZone {
            latitude: HOME.latitude,
            longitude: HOME.longitude,
            radius_meters: 300,
        };
        let at_work = WatchedZone {
            latitude: work.latitude,
            longitude: work.longitude,
            radius_meters: 1000,
        };
        assert_eq!(watched_zones(&defs, lea, Some(HOME)), [at_home, at_work]);
        assert_eq!(watched_zones(&defs, tom, Some(HOME)), [at_work, at_home]);
        assert_eq!(watched_zones(&defs, Uuid::new_v4(), Some(HOME)), [at_work, at_home]);
        // Maison non réglée : seules les zones au centre choisi restent.
        assert_eq!(watched_zones(&defs, lea, None), [at_work]);
        assert_eq!(watched_zones(&[], lea, Some(HOME)), []);
    }

    #[test]
    fn old_positions_make_the_zone_condition_unknown() {
        let now = at("2026-12-05T18:00:00Z");
        let stale = tracker("Léa", true, Some(point(40.0, None, "2026-12-05T16:00:00Z")));
        let away = tracker("Tom", true, Some(point(8_000.0, None, "2026-12-05T17:58:00Z")));
        assert!(
            eval_zone(std::slice::from_ref(&stale), Some(stale.id), HOME, 200.0, true, now)
                .unwrap_err()
                .contains("trop ancienne")
        );
        // Personne de sûr à la maison : on ne peut pas conclure « aucun ».
        assert!(eval_zone(&[stale.clone(), away.clone()], None, HOME, 200.0, false, now).is_err());
        // Un téléphone récent dans la zone suffit.
        let home = tracker("Max", true, Some(point(10.0, None, "2026-12-05T17:59:00Z")));
        assert_eq!(eval_zone(&[stale, away, home], None, HOME, 200.0, true, now), Ok(true));
        let silent = tracker("Muet", true, None);
        assert!(
            eval_zone(std::slice::from_ref(&silent), Some(silent.id), HOME, 200.0, true, now)
                .unwrap_err()
                .contains("aucune position")
        );
    }
}
