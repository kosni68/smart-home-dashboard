//! Validation d'une règle avant son enregistrement ou son activation.

use super::*;

/// Informations nécessaires à la validation (équipements, caméras et
/// téléphones existants).
#[derive(Debug, Default)]
pub struct ValidationContext {
    /// Position de la maison, requise par le soleil et les zones centrées sur
    /// la maison.
    pub location: Option<sun::Location>,
    pub devices: HashMap<Uuid, (String, ShutterCapabilities)>,
    /// Caméras, avec leurs moyens de détection.
    pub cameras: HashMap<Uuid, CameraFeatures>,
    /// Téléphones suivis (page Localisation).
    pub trackers: HashSet<Uuid>,
}

/// Moyens de détection d'une caméra.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CameraFeatures {
    /// Événements ONVIF : mouvement, personne et photo.
    pub onvif: bool,
    /// Analyse de l'image : mouvement et photo.
    pub motion: bool,
}

impl CameraFeatures {
    pub fn detects(self, detection: Detection) -> bool {
        self.onvif || (self.motion && detection == Detection::Motion)
    }

    pub fn photo(self) -> bool {
        self.onvif || self.motion
    }
}

pub async fn load_context(db: &PgPool) -> Result<ValidationContext, sqlx::Error> {
    let weather: Option<Value> = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'weather'")
        .fetch_optional(db)
        .await?;
    let location = weather
        .and_then(|v| serde_json::from_value::<WeatherSettings>(v).ok())
        .and_then(|w| sun::Location::from_settings(&w));
    let rows: Vec<(Uuid, String, Value)> = sqlx::query_as("SELECT id, kind, capabilities FROM devices")
        .fetch_all(db)
        .await?;
    let cameras: Vec<(Uuid, bool, bool)> = sqlx::query_as("SELECT id, onvif_enabled, motion_detection FROM cameras")
        .fetch_all(db)
        .await?;
    let trackers: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM location_trackers")
        .fetch_all(db)
        .await?;
    Ok(ValidationContext {
        trackers: trackers.into_iter().collect(),
        location,
        devices: rows
            .into_iter()
            .map(|(id, kind, caps)| (id, (kind, serde_json::from_value(caps).unwrap_or_default())))
            .collect(),
        cameras: cameras
            .into_iter()
            .map(|(id, onvif, motion)| (id, CameraFeatures { onvif, motion }))
            .collect(),
    })
}

pub fn parse_hhmm(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M").ok()
}

/// Décalage maximal par rapport au lever ou au coucher du soleil.
pub const MAX_SUN_OFFSET_MINUTES: i32 = 180;

pub(super) const MISSING_LOCATION: &str = "renseignez la position de la maison (Configuration › Météo)";

/// Niveaux de « Si / Sinon » imbriqués au plus.
pub const MAX_BRANCH_DEPTH: usize = 3;

/// Actions d'un scénario au plus, branches comprises.
pub const MAX_TOTAL_ACTIONS: usize = 40;

/// Actions d'une même suite (scénario ou branche) au plus.
const MAX_ACTIONS: usize = 10;

const ENABLE_ONVIF: &str = "activez la détection ONVIF de cette caméra (Configuration › Caméras)";
const ENABLE_DETECTION: &str =
    "activez la détection ONVIF ou l'analyse de l'image de cette caméra (Configuration › Caméras)";

/// Caméra devant détecter le mouvement ou les personnes.
fn detecting_camera(ctx: &ValidationContext, id: &Uuid, detection: Detection) -> Option<&'static str> {
    match ctx.cameras.get(id) {
        None => Some("caméra introuvable"),
        Some(f) if f.detects(detection) => None,
        Some(_) if detection == Detection::Person => Some(ENABLE_ONVIF),
        Some(_) => Some(ENABLE_DETECTION),
    }
}

/// Caméra devant fournir une photo.
fn photo_camera_error(ctx: &ValidationContext, id: &Uuid) -> Option<&'static str> {
    match ctx.cameras.get(id) {
        None => Some("caméra introuvable"),
        Some(f) if f.photo() => None,
        Some(_) => Some(ENABLE_DETECTION),
    }
}

pub fn validate_definition(def: &Definition, ctx: &ValidationContext) -> Vec<FieldError> {
    let mut errors = Vec::new();
    let mut err = |field: String, msg: &str| errors.push(FieldError::new(field, msg));
    let device_exists = |id: &Uuid| ctx.devices.contains_key(id);

    match &def.trigger {
        Trigger::Measurement {
            device_id, kind, value, ..
        } => {
            if !device_exists(device_id) {
                err("definition.trigger.device_id".into(), "équipement introuvable");
            }
            if validate_kind_name(kind).is_err() {
                err("definition.trigger.kind".into(), "type de mesure invalide");
            }
            if !value.is_finite() {
                err("definition.trigger.value".into(), "valeur numérique attendue");
            }
        }
        Trigger::Schedule { at, days } => {
            if parse_hhmm(at).is_none() {
                err("definition.trigger.at".into(), "heure au format HH:MM attendue");
            }
            if days.iter().any(|d| !(1..=7).contains(d)) {
                err("definition.trigger.days".into(), "jours de 1 (lundi) à 7 (dimanche)");
            }
        }
        Trigger::Interval { minutes } => {
            if !(1..=1440).contains(minutes) {
                err("definition.trigger.minutes".into(), "entre 1 et 1440 minutes");
            }
        }
        Trigger::Sun {
            offset_minutes, days, ..
        } => {
            if ctx.location.is_none() {
                err("definition.trigger".into(), MISSING_LOCATION);
            }
            if !(-MAX_SUN_OFFSET_MINUTES..=MAX_SUN_OFFSET_MINUTES).contains(offset_minutes) {
                err(
                    "definition.trigger.offset_minutes".into(),
                    &format!("décalage de {MAX_SUN_OFFSET_MINUTES} minutes au plus, avant ou après"),
                );
            }
            if days.iter().any(|d| !(1..=7).contains(d)) {
                err("definition.trigger.days".into(), "jours de 1 (lundi) à 7 (dimanche)");
            }
        }
        Trigger::Alert { kind } => {
            if kind.as_deref().is_some_and(|k| !ALERT_KINDS.contains(&k)) {
                err("definition.trigger.kind".into(), "type d'alerte inconnu");
            }
        }
        Trigger::Camera { camera_id, event } => match (camera_id, event.detection()) {
            (Some(id), Some(detection)) => {
                if let Some(msg) = detecting_camera(ctx, id, detection) {
                    err("definition.trigger.camera_id".into(), msg);
                }
            }
            (Some(id), None) => {
                if !ctx.cameras.contains_key(id) {
                    err("definition.trigger.camera_id".into(), "caméra introuvable");
                }
            }
            (None, Some(detection)) => {
                if !ctx.cameras.values().any(|f| f.detects(detection)) {
                    err(
                        "definition.trigger.event".into(),
                        match detection {
                            Detection::Person => "aucune caméra n'a la détection ONVIF activée",
                            Detection::Motion => {
                                "aucune caméra ne détecte les mouvements (ONVIF ou analyse de l'image)"
                            }
                        },
                    );
                }
            }
            (None, None) => {}
        },
        Trigger::HouseMode { .. } => {}
        Trigger::Zone {
            tracker_id,
            center,
            radius_meters,
            ..
        } => {
            for (field, msg) in zone_problems(ctx, *tracker_id, *center, *radius_meters) {
                err(format!("definition.trigger.{field}"), &msg);
            }
        }
    }

    let mut checker = Checker {
        ctx,
        trigger: &def.trigger,
        errors,
        count: 0,
    };
    checker.conditions(&def.conditions, "definition.conditions");
    if def.actions.is_empty() || def.actions.len() > MAX_ACTIONS {
        checker.err("definition.actions", "entre 1 et 10 actions");
    }
    let total_delay = checker.actions(&def.actions, "definition.actions", 0);
    if checker.count > MAX_TOTAL_ACTIONS {
        checker.err(
            "definition.actions",
            &format!("{MAX_TOTAL_ACTIONS} actions au plus, branches comprises"),
        );
    }
    if total_delay > 3600 {
        checker.err("definition.actions", "durée cumulée des délais limitée à 1 heure");
    }
    checker.errors
}

/// Validation des conditions et des actions, branches comprises.
struct Checker<'a> {
    ctx: &'a ValidationContext,
    trigger: &'a Trigger,
    errors: Vec<FieldError>,
    /// Actions rencontrées, branches comprises.
    count: usize,
}

impl Checker<'_> {
    fn err(&mut self, field: impl Into<String>, msg: &str) {
        self.errors.push(FieldError::new(field, msg));
    }

    fn conditions(&mut self, conditions: &[Condition], prefix: &str) {
        let ctx = self.ctx;
        if conditions.len() > 10 {
            self.err(prefix, "10 conditions maximum");
        }
        for (i, c) in conditions.iter().enumerate() {
            let p = format!("{prefix}.{i}");
            match c {
                Condition::Measurement {
                    device_id, kind, value, ..
                } => {
                    if !ctx.devices.contains_key(device_id) {
                        self.err(format!("{p}.device_id"), "équipement introuvable");
                    }
                    if validate_kind_name(kind).is_err() {
                        self.err(format!("{p}.kind"), "type de mesure invalide");
                    }
                    if !value.is_finite() {
                        self.err(format!("{p}.value"), "valeur numérique attendue");
                    }
                }
                Condition::TimeBetween { start, end } => {
                    if parse_hhmm(start).is_none() || parse_hhmm(end).is_none() {
                        self.err(p, "heures au format HH:MM attendues");
                    }
                }
                Condition::Daylight { .. } => {
                    if ctx.location.is_none() {
                        self.err(p, MISSING_LOCATION);
                    }
                }
                Condition::Weather { field, value, .. } => {
                    if !WEATHER_FIELDS.contains(&field.as_str()) && !POLLEN_VARIABLES.contains(&field.as_str()) {
                        self.err(format!("{p}.field"), "donnée météo inconnue");
                    }
                    if !value.is_finite() {
                        self.err(format!("{p}.value"), "valeur numérique attendue");
                    }
                }
                Condition::SensorFresh { device_id } => {
                    if !ctx.devices.contains_key(device_id) {
                        self.err(format!("{p}.device_id"), "équipement introuvable");
                    }
                }
                Condition::CameraActivity {
                    camera_id,
                    detection,
                    within_minutes,
                    ..
                } => {
                    if let Some(msg) = detecting_camera(ctx, camera_id, *detection) {
                        self.err(format!("{p}.camera_id"), msg);
                    }
                    if !(1..=1440).contains(within_minutes) {
                        self.err(format!("{p}.within_minutes"), "entre 1 et 1440 minutes");
                    }
                }
                Condition::HouseMode { modes } => {
                    if modes.is_empty() {
                        self.err(format!("{p}.modes"), "au moins un mode attendu");
                    }
                }
                Condition::Zone {
                    tracker_id,
                    center,
                    radius_meters,
                    ..
                } => {
                    for (field, msg) in zone_problems(ctx, *tracker_id, *center, *radius_meters) {
                        self.err(format!("{p}.{field}"), &msg);
                    }
                }
            }
        }
    }

    /// Valide une suite d'actions de profondeur `depth` (0 : le scénario) et
    /// renvoie la durée de ses délais, branche la plus longue pour un « Si / Sinon ».
    fn actions(&mut self, actions: &[Action], prefix: &str, depth: usize) -> u32 {
        let ctx = self.ctx;
        self.count += actions.len();
        let mut total_delay = 0u32;
        for (i, a) in actions.iter().enumerate() {
            let p = format!("{prefix}.{i}");
            match a {
                Action::Notify {
                    message,
                    severity,
                    photo,
                } => {
                    if message.trim().is_empty() || message.chars().count() > 500 {
                        self.err(format!("{p}.message"), "message de 1 à 500 caractères");
                    }
                    if *severity == Severity::Debug {
                        self.err(format!("{p}.severity"), "gravité trop basse pour une notification");
                    }
                    match (photo, self.trigger) {
                        (Some(PhotoSource::Camera { camera_id }), _) => {
                            if let Some(msg) = photo_camera_error(ctx, camera_id) {
                                self.err(format!("{p}.photo.camera_id"), msg);
                            }
                        }
                        (
                            Some(PhotoSource::Trigger),
                            Trigger::Camera {
                                event: CameraEvent::Offline,
                                ..
                            },
                        ) => self.err(
                            format!("{p}.photo"),
                            "photo impossible : la caméra du déclencheur est hors ligne",
                        ),
                        (Some(PhotoSource::Trigger), Trigger::Camera { .. }) | (None, _) => {}
                        (Some(PhotoSource::Trigger), _) => self.err(
                            format!("{p}.photo"),
                            "« caméra du déclencheur » exige un déclencheur caméra",
                        ),
                    }
                }
                Action::LogEvent { message } => {
                    if message.trim().is_empty() || message.chars().count() > 500 {
                        self.err(format!("{p}.message"), "message de 1 à 500 caractères");
                    }
                }
                Action::DeviceCommand {
                    device_id,
                    command,
                    value,
                } => match (ctx.devices.get(device_id), command) {
                    (None, _) => self.err(format!("{p}.device_id"), "équipement introuvable"),
                    (Some((kind, caps)), DeviceCommand::Shutter(command)) if kind == "shutter" => {
                        let supported = match command {
                            ShutterCommand::Open => caps.open,
                            ShutterCommand::Close => caps.close,
                            ShutterCommand::Stop => caps.stop,
                            ShutterCommand::SetPosition => caps.position,
                        };
                        if !supported {
                            self.err(format!("{p}.command"), "commande non prise en charge par l'équipement");
                        }
                        if *command == ShutterCommand::SetPosition && !value.is_some_and(|v| (0.0..=100.0).contains(&v))
                        {
                            self.err(format!("{p}.value"), "position de 0 à 100 requise");
                        }
                    }
                    (Some((kind, _)), DeviceCommand::Switch(_)) if kind == "switch" => {}
                    // L'effet d'une impulsion dépend de l'état de la motorisation :
                    // seuls « ouvrir », « fermer » et « arrêter » sont sûrs sans
                    // personne pour regarder.
                    (Some((kind, _)), command) if gate::is_gate_kind(kind) => match command.as_gate() {
                        Some(GateCommand::Open | GateCommand::Close | GateCommand::Stop) => {}
                        Some(GateCommand::Pulse | GateCommand::Pedestrian) => self.err(
                            format!("{p}.command"),
                            "commande réservée à l'interface : effet selon l'état de la motorisation",
                        ),
                        None => self.err(
                            format!("{p}.command"),
                            "commande incompatible avec ce type d'équipement",
                        ),
                    },
                    (Some((kind, _)), _) if kind == "shutter" || kind == "switch" => self.err(
                        format!("{p}.command"),
                        "commande incompatible avec ce type d'équipement",
                    ),
                    (Some((kind, _)), _) if kind == climate::KIND => self.err(
                        format!("{p}.type"),
                        "un climatiseur se règle par l'action « Réglage de climatiseur »",
                    ),
                    (Some(_), _) => self.err(
                        format!("{p}.device_id"),
                        "seuls les volets, portes de garage, portails, prises et interrupteurs sont commandables",
                    ),
                },
                Action::ClimateControl { device_id, settings } => {
                    match ctx.devices.get(device_id) {
                        None => self.err(format!("{p}.device_id"), "climatiseur introuvable"),
                        Some((kind, _)) if kind != climate::KIND => {
                            self.err(format!("{p}.device_id"), "cet équipement n'est pas un climatiseur");
                        }
                        Some(_) => {}
                    }
                    if settings.is_empty() {
                        self.err(format!("{p}.settings"), "choisissez au moins un réglage");
                    }
                    // Plage propre à chaque climatiseur vérifiée à l'envoi.
                    if settings
                        .target_temperature
                        .is_some_and(|t| !(t.is_finite() && (5.0..=40.0).contains(&t)))
                    {
                        self.err(format!("{p}.settings.target_temperature"), "consigne de 5 à 40 °C");
                    }
                }
                Action::Delay { seconds } => {
                    if !(1..=3600).contains(seconds) {
                        self.err(format!("{p}.seconds"), "entre 1 et 3600 secondes");
                    }
                    total_delay = total_delay.saturating_add(*seconds);
                }
                Action::RecordCamera { camera_id, seconds } => {
                    if !ctx.cameras.contains_key(camera_id) {
                        self.err(format!("{p}.camera_id"), "caméra introuvable");
                    }
                    if seconds.is_some_and(|s| !(MIN_RECORDING_SECONDS..=MAX_RECORDING_SECONDS).contains(&s)) {
                        self.err(
                            format!("{p}.seconds"),
                            &format!("entre {MIN_RECORDING_SECONDS} et {MAX_RECORDING_SECONDS} secondes"),
                        );
                    }
                }
                Action::SetHouseMode { .. } => {}
                Action::If {
                    conditions,
                    then,
                    otherwise,
                } => {
                    if depth >= MAX_BRANCH_DEPTH {
                        self.err(
                            p.clone(),
                            &format!("{MAX_BRANCH_DEPTH} niveaux de « Si / Sinon » imbriqués au plus"),
                        );
                    }
                    if conditions.is_empty() {
                        self.err(format!("{p}.conditions"), "au moins une condition attendue");
                    }
                    self.conditions(conditions, &format!("{p}.conditions"));
                    if then.is_empty() && otherwise.is_empty() {
                        self.err(p.clone(), "au moins une action, si la condition est remplie ou sinon");
                    }
                    for (branch, key) in [(then, "then"), (otherwise, "else")] {
                        if branch.len() > MAX_ACTIONS {
                            self.err(format!("{p}.{key}"), "10 actions maximum");
                        }
                    }
                    let then_delay = self.actions(then, &format!("{p}.then"), depth + 1);
                    let else_delay = self.actions(otherwise, &format!("{p}.else"), depth + 1);
                    total_delay = total_delay.saturating_add(then_delay.max(else_delay));
                }
            }
        }
        total_delay
    }
}

pub async fn validate_input(db: &PgPool, input: &RuleInput) -> AppResult<()> {
    let ctx = load_context(db).await?;
    let mut v = Validator::new();
    v.extend(validate_fields(
        &input.name,
        input.description.as_deref(),
        input.min_interval_seconds,
    ));
    v.extend(validate_definition(&input.definition, &ctx));
    v.finish()
}

/// Nom, description et intervalle minimal d'un scénario (hors définition).
pub fn validate_fields(name: &str, description: Option<&str>, min_interval_seconds: i32) -> Vec<FieldError> {
    let mut v = Validator::new();
    v.name("name", name, 120);
    if let Some(d) = description {
        v.check(d.chars().count() <= 1000, "description", "1000 caractères maximum");
    }
    v.check(
        (10..=86_400).contains(&min_interval_seconds),
        "min_interval_seconds",
        "entre 10 secondes et 24 heures",
    );
    v.into_errors()
}
