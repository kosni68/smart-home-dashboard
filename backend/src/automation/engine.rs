//! Moteur : signaux, déclenchement, limites d'exécution et exécution des actions.

use super::*;

#[derive(Debug, Clone)]
pub struct MeasurementSignal {
    pub device_id: Uuid,
    pub kind: String,
    pub value: f64,
}

#[derive(Debug, Clone)]
pub enum Signal {
    Measurement(MeasurementSignal),
    Alert {
        kind: String,
        message: String,
    },
    Camera {
        camera_id: Uuid,
        camera_name: String,
        event: CameraEvent,
    },
    HouseMode {
        mode: HouseMode,
        previous: HouseMode,
    },
    /// Nouvelle position d'un téléphone suivi (son relevé le plus récent).
    Location {
        tracker_id: Uuid,
        tracker_name: String,
        point: Point,
    },
}

#[derive(Clone)]
pub struct AutomationHandle {
    tx: mpsc::Sender<Signal>,
    reload: Arc<Notify>,
}

impl AutomationHandle {
    pub fn new() -> (Self, mpsc::Receiver<Signal>) {
        let (tx, rx) = mpsc::channel(512);
        (
            Self {
                tx,
                reload: Arc::new(Notify::new()),
            },
            rx,
        )
    }

    pub fn notify_measurement(&self, signal: MeasurementSignal) {
        let _ = self.tx.try_send(Signal::Measurement(signal));
    }

    pub fn notify_camera(&self, camera_id: Uuid, camera_name: &str, event: CameraEvent) {
        let _ = self.tx.try_send(Signal::Camera {
            camera_id,
            camera_name: camera_name.to_string(),
            event,
        });
    }

    pub fn notify_house_mode(&self, mode: HouseMode, previous: HouseMode) {
        let _ = self.tx.try_send(Signal::HouseMode { mode, previous });
    }

    pub fn notify_location(&self, tracker_id: Uuid, tracker_name: &str, point: Point) {
        let _ = self.tx.try_send(Signal::Location {
            tracker_id,
            tracker_name: tracker_name.to_string(),
            point,
        });
    }

    /// Les alertes issues d'une automatisation ne déclenchent pas d'autre règle.
    pub fn notify_alert(&self, alert: &AlertRecord) {
        if alert.source.starts_with("automation") {
            return;
        }
        let _ = self.tx.try_send(Signal::Alert {
            kind: alert.kind.clone(),
            message: alert.message.clone(),
        });
    }

    pub fn request_reload(&self) {
        self.reload.notify_one();
    }
}

/// Plafond global d'exécutions sur une fenêtre glissante d'une minute.
#[derive(Debug, Default)]
pub struct RateLimiter {
    timestamps: Vec<DateTime<Utc>>,
}

impl RateLimiter {
    pub fn allow(&mut self, now: DateTime<Utc>, max_per_minute: u32) -> bool {
        self.timestamps.retain(|t| (now - *t).num_seconds() < 60);
        if self.timestamps.len() as u32 >= max_per_minute {
            return false;
        }
        self.timestamps.push(now);
        true
    }
}

struct LoadedRule {
    row: RuleRow,
    def: Definition,
}

async fn load_rules(db: &PgPool) -> Vec<LoadedRule> {
    match sqlx::query_as::<_, RuleRow>(&format!("{SELECT_RULE} WHERE enabled"))
        .fetch_all(db)
        .await
    {
        Ok(rows) => rows
            .into_iter()
            .filter_map(|row| match serde_json::from_value(row.definition.clone()) {
                Ok(def) => Some(LoadedRule { row, def }),
                Err(e) => {
                    tracing::warn!(regle = %row.name, erreur = %e, "scénario illisible ignoré");
                    None
                }
            })
            .collect(),
        Err(e) => {
            tracing::warn!(erreur = %crate::storage::describe_db_error(&e), "chargement des scénarios impossible");
            Vec::new()
        }
    }
}

fn timezone(app: &AppState) -> chrono_tz::Tz {
    app.settings
        .get()
        .general
        .timezone
        .parse()
        .unwrap_or(chrono_tz::Europe::Paris)
}

fn local_now(app: &AppState) -> chrono::NaiveDateTime {
    Utc::now().with_timezone(&timezone(app)).naive_local()
}

/// Position de la maison (Configuration › Météo).
fn home(app: &AppState) -> Option<GeoPoint> {
    sun::Location::from_settings(&app.settings.get().weather).map(GeoPoint::from)
}

/// Zones des scénarios actifs à surveiller par l'application d'un téléphone
/// (voir [`watched_zones`]) ; `None` si les scénarios sont illisibles : le
/// téléphone garde alors les zones déjà connues.
pub async fn tracker_zones(app: &AppState, tracker_id: Uuid) -> Option<Vec<WatchedZone>> {
    let rows: Vec<(Value,)> = match sqlx::query_as(
        r#"SELECT definition FROM automation_rules
           WHERE enabled
             AND (definition->'trigger'->>'type' = 'zone'
                  OR definition->'conditions' @> '[{"type": "zone"}]')"#,
    )
    .fetch_all(&app.db)
    .await
    {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(erreur = %crate::storage::describe_db_error(&e), "zones des scénarios illisibles");
            return None;
        }
    };
    // Scénario illisible : déjà signalé au chargement par le moteur.
    let definitions: Vec<Definition> = rows
        .into_iter()
        .filter_map(|(v,)| serde_json::from_value(v).ok())
        .collect();
    Some(watched_zones(&definitions, tracker_id, home(app)))
}

/// État de chaque téléphone vis-à-vis des zones des scénarios, d'après sa
/// dernière position connue : une arrivée peut ainsi déclencher dès le premier
/// relevé reçu après un redémarrage ou une modification des scénarios.
async fn seed_zones(app: &AppState, rules: &[LoadedRule]) -> HashMap<(Uuid, Uuid), ZoneState> {
    let mut states = HashMap::new();
    if !rules.iter().any(|r| matches!(r.def.trigger, Trigger::Zone { .. })) {
        return states;
    }
    let trackers = match location::list(&app.db).await {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!(erreur = %crate::storage::describe_db_error(&e), "positions des téléphones illisibles");
            return states;
        }
    };
    let home = home(app);
    let now = Utc::now();
    for rule in rules {
        let Trigger::Zone {
            tracker_id,
            center,
            radius_meters,
            ..
        } = &rule.def.trigger
        else {
            continue;
        };
        let Some(center) = center.or(home) else { continue };
        for t in trackers.iter().filter(|t| tracker_id.is_none_or(|id| id == t.id)) {
            let Some(point) = &t.last_point else { continue };
            if let (Some(state), _) = zone_step(None, point, center, f64::from(*radius_meters), now) {
                states.insert((rule.row.id, t.id), state);
            }
        }
    }
    states
}

/// Événement solaire dont l'heure de déclenchement vient d'être atteinte
/// (fenêtre de 90 s, comme les horaires) : sa date locale et son instant. Le
/// décalage peut faire tomber le déclenchement la veille ou le lendemain.
pub fn sun_trigger_due(
    today: NaiveDate,
    now: DateTime<Utc>,
    location: sun::Location,
    event: SunEvent,
    offset_minutes: i32,
) -> Option<(NaiveDate, DateTime<Utc>)> {
    [today.pred_opt()?, today, today.succ_opt()?]
        .into_iter()
        .find_map(|date| {
            let at = sun::event_time(date, location, event, offset_minutes)?;
            (0..90).contains(&(now - at).num_seconds()).then_some((date, at))
        })
}

pub async fn run_engine(app: AppState, mut rx: mpsc::Receiver<Signal>, shutdown: CancellationToken) {
    let mut rules = load_rules(&app.db).await;
    let mut zones = seed_zones(&app, &rules).await;
    let mut edges: HashMap<Uuid, bool> = HashMap::new();
    let mut schedule_fired: HashMap<Uuid, String> = HashMap::new();
    let mut last_fire: HashMap<Uuid, DateTime<Utc>> = rules
        .iter()
        .filter_map(|r| r.row.last_run_at.map(|t| (r.row.id, t)))
        .collect();
    let started = Utc::now();
    let mut limiter = RateLimiter::default();
    let running: Arc<Mutex<HashSet<Uuid>>> = Arc::new(Mutex::new(HashSet::new()));
    let mut tick = tokio::time::interval(Duration::from_secs(30));
    let reload = app.automation.reload.clone();

    loop {
        let mut to_fire: Vec<(usize, Value)> = Vec::new();
        tokio::select! {
            _ = shutdown.cancelled() => return,
            _ = reload.notified() => {
                rules = load_rules(&app.db).await;
                let ids: HashSet<Uuid> = rules.iter().map(|r| r.row.id).collect();
                edges.retain(|id, _| ids.contains(id));
                // Zone éventuellement modifiée : états recalculés.
                zones = seed_zones(&app, &rules).await;
                continue;
            }
            maybe = rx.recv() => {
                let Some(signal) = maybe else { return };
                let home = matches!(signal, Signal::Location { .. }).then(|| home(&app)).flatten();
                for (i, rule) in rules.iter().enumerate() {
                    match (&rule.def.trigger, &signal) {
                        (Trigger::Measurement { device_id, kind, op, value }, Signal::Measurement(m))
                            if *device_id == m.device_id && *kind == m.kind =>
                        {
                            let active = op.eval(m.value, *value);
                            let was = edges.insert(rule.row.id, active).unwrap_or(false);
                            if active && !was {
                                to_fire.push((i, json!({"type": "measurement", "kind": m.kind, "value": m.value})));
                            }
                        }
                        (Trigger::Alert { kind }, Signal::Alert { kind: alert_kind, message })
                            if kind.as_ref().is_none_or(|k| k == alert_kind) =>
                        {
                            to_fire.push((i, json!({"type": "alert", "kind": alert_kind, "message": message})));
                        }
                        (Trigger::Camera { camera_id, event }, Signal::Camera { camera_id: id, camera_name, event: ev })
                            if event == ev && camera_id.is_none_or(|c| c == *id) =>
                        {
                            to_fire.push((
                                i,
                                json!({"type": "camera", "camera_id": id, "camera_name": camera_name, "event": ev}),
                            ));
                        }
                        (Trigger::HouseMode { mode }, Signal::HouseMode { mode: m, previous })
                            if mode.is_none_or(|x| x == *m) =>
                        {
                            to_fire.push((i, json!({"type": "house_mode", "mode": m, "previous": previous})));
                        }
                        (
                            Trigger::Zone { tracker_id, event, center, radius_meters },
                            Signal::Location { tracker_id: id, tracker_name, point },
                        ) if tracker_id.is_none_or(|t| t == *id) => {
                            let Some(center) = center.or(home) else { continue };
                            let key = (rule.row.id, *id);
                            let (state, crossed) =
                                zone_step(zones.get(&key).copied(), point, center, f64::from(*radius_meters), Utc::now());
                            if let Some(state) = state {
                                zones.insert(key, state);
                            }
                            // Ni coordonnées ni distance dans le journal, lisible par l'invité du kiosque.
                            if crossed == Some(*event) {
                                to_fire.push((
                                    i,
                                    json!({"type": "zone", "event": event, "tracker_id": id, "tracker_name": tracker_name}),
                                ));
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ = tick.tick() => {
                let tz = timezone(&app);
                let now = Utc::now();
                let local = now.with_timezone(&tz).naive_local();
                let location = sun::Location::from_settings(&app.settings.get().weather);
                for (i, rule) in rules.iter().enumerate() {
                    match &rule.def.trigger {
                        Trigger::Schedule { at, days } => {
                            let Some(at_time) = parse_hhmm(at) else { continue };
                            let weekday = local.weekday().number_from_monday() as u8;
                            let day_ok = days.is_empty() || days.contains(&weekday);
                            let key = local.date().to_string();
                            let in_window = local.time() >= at_time && (local.time() - at_time).num_seconds() < 90;
                            if day_ok && in_window && schedule_fired.get(&rule.row.id) != Some(&key) {
                                schedule_fired.insert(rule.row.id, key);
                                to_fire.push((i, json!({"type": "schedule", "at": at})));
                            }
                        }
                        Trigger::Interval { minutes } => {
                            let reference = last_fire.get(&rule.row.id).copied().unwrap_or(started);
                            if (now - reference).num_seconds() >= i64::from(*minutes) * 60 {
                                to_fire.push((i, json!({"type": "interval", "minutes": minutes})));
                            }
                        }
                        Trigger::Sun { event, offset_minutes, days } => {
                            let Some(location) = location else { continue };
                            let Some((date, at)) = sun_trigger_due(local.date(), now, location, *event, *offset_minutes)
                            else {
                                continue;
                            };
                            let weekday = date.weekday().number_from_monday() as u8;
                            let key = date.to_string();
                            if (days.is_empty() || days.contains(&weekday)) && schedule_fired.get(&rule.row.id) != Some(&key) {
                                schedule_fired.insert(rule.row.id, key);
                                to_fire.push((
                                    i,
                                    json!({
                                        "type": "sun",
                                        "event": event,
                                        "offset_minutes": offset_minutes,
                                        "at": at.with_timezone(&tz).format("%H:%M").to_string(),
                                    }),
                                ));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        for (i, trigger_info) in to_fire {
            let rule = &rules[i];
            let now = Utc::now();
            let id = rule.row.id;
            if running.lock().expect("verrou scénarios").contains(&id) {
                continue;
            }
            if last_fire
                .get(&id)
                .is_some_and(|t| (now - *t).num_seconds() < i64::from(rule.row.min_interval_seconds))
            {
                tracing::debug!(regle = %rule.row.name, "déclenchement ignoré : intervalle minimal non écoulé");
                continue;
            }
            let max = app.settings.get().automation.max_runs_per_minute;
            if !limiter.allow(now, max) {
                record_run(
                    &app,
                    id,
                    now,
                    "blocked",
                    &trigger_info,
                    json!([]),
                    Some("plafond global d'exécutions atteint"),
                )
                .await;
                app.events.warn(
                    Category::Automation,
                    "automation",
                    format!("Scénario « {} » bloqué : trop d'exécutions par minute", rule.row.name),
                );
                continue;
            }
            last_fire.insert(id, now);
            running.lock().expect("verrou scénarios").insert(id);
            let app2 = app.clone();
            let running2 = running.clone();
            let name = rule.row.name.clone();
            let def = rule.def.clone();
            tokio::spawn(async move {
                execute(&app2, id, &name, &def, trigger_info).await;
                running2.lock().expect("verrou scénarios").remove(&id);
            });
        }
    }
}

async fn record_run(
    app: &AppState,
    rule_id: Uuid,
    started: DateTime<Utc>,
    status: &str,
    trigger: &Value,
    result: Value,
    error: Option<&str>,
) {
    let r = sqlx::query(
        "INSERT INTO automation_runs (rule_id, started_at, finished_at, status, trigger_info, result, error) VALUES ($1, $2, now(), $3, $4, $5, $6)",
    )
    .bind(rule_id)
    .bind(started)
    .bind(status)
    .bind(trigger)
    .bind(&result)
    .bind(error)
    .execute(&app.db)
    .await;
    if let Err(e) = r {
        tracing::warn!(erreur = %crate::storage::describe_db_error(&e), "journal d'exécution non enregistré");
    }
    if status != "skipped" {
        let _ = sqlx::query("UPDATE automation_rules SET last_run_at = $2 WHERE id = $1")
            .bind(rule_id)
            .bind(started)
            .execute(&app.db)
            .await;
    }
    app.hub.publish(
        "automation_run",
        &json!({ "rule_id": rule_id, "status": status, "started_at": started }),
    );
}

/// Remplace `{camera}` par le nom de la caméra à l'origine du déclenchement,
/// `{phone}` par celui du téléphone.
pub fn render_message(message: &str, trigger_info: &Value) -> String {
    [("{camera}", "camera_name"), ("{phone}", "tracker_name")]
        .into_iter()
        .fold(message.to_string(), |text, (placeholder, key)| {
            match trigger_info.get(key).and_then(Value::as_str) {
                Some(name) => text.replace(placeholder, name),
                None => text,
            }
        })
}

pub(super) fn photo_camera(from: PhotoSource, trigger_info: &Value) -> Option<Uuid> {
    match from {
        PhotoSource::Camera { camera_id } => Some(camera_id),
        PhotoSource::Trigger => trigger_info
            .get("camera_id")
            .and_then(Value::as_str)
            .and_then(|s| s.parse().ok()),
    }
}

/// Évalue des conditions dans l'ordre, jusqu'à la première non remplie, avec
/// l'heure, les mesures, le mode de la maison et les positions du moment.
async fn check_conditions(app: &AppState, conditions: &[Condition]) -> (Vec<Value>, Result<bool, String>) {
    // Positions lues en base seulement si une condition de zone en a besoin.
    let trackers = if conditions.iter().any(|c| matches!(c, Condition::Zone { .. })) {
        location::list(&app.db)
            .await
            .inspect_err(|e| {
                tracing::warn!(erreur = %crate::storage::describe_db_error(e), "positions des téléphones illisibles")
            })
            .ok()
    } else {
        Some(Vec::new())
    };
    let now = Utc::now();
    let local_date_time = local_now(app);
    let daylight = sun::Location::from_settings(&app.settings.get().weather)
        .map(|location| sun::is_daylight(local_date_time.date(), location, now));
    let measurement = |device_id: Uuid, kind: &str| {
        let r = app.sensors.current(device_id, kind)?;
        let view = app.sensors.view(device_id, Utc::now());
        let (stale, offline) = view
            .map(|v| (v.stale_after_seconds, v.offline_after_seconds))
            .unwrap_or((7200, 21600));
        Some((
            r.value,
            compute_freshness(Some((r.ts, r.ts_source)), Utc::now(), stale, offline),
        ))
    };
    let weather = |field: &str| app.weather.current_value(field);
    let camera = |id: Uuid| app.cameras.activity(id);
    let ctx = EvalContext {
        now,
        local_time: local_date_time.time(),
        measurement: &measurement,
        weather: &weather,
        camera: &camera,
        house_mode: app.house.mode(),
        daylight,
        home: home(app),
        trackers: trackers.as_deref(),
    };

    let mut results = Vec::new();
    for c in conditions {
        match eval_condition(c, &ctx) {
            Ok(true) => results.push(json!({"ok": true})),
            Ok(false) => {
                results.push(json!({"ok": false}));
                return (results, Ok(false));
            }
            Err(e) => {
                results.push(json!({"ok": false, "error": e}));
                return (results, Err(e));
            }
        }
    }
    (results, Ok(true))
}

/// Exécute une règle : conditions puis actions, avec journal détaillé.
pub async fn execute(app: &AppState, rule_id: Uuid, name: &str, def: &Definition, trigger_info: Value) {
    let started = Utc::now();
    let (condition_results, outcome) = check_conditions(app, &def.conditions).await;
    if outcome != Ok(true) {
        record_run(
            app,
            rule_id,
            started,
            "skipped",
            &trigger_info,
            json!({"conditions": condition_results}),
            outcome.err().as_deref(),
        )
        .await;
        return;
    }

    let source = format!("automation:{rule_id}");
    let mut run = Run {
        app,
        name,
        source: &source,
        trigger_info: &trigger_info,
        ok: 0,
        failed: 0,
        blocked: 0,
    };
    let results = run_actions(&mut run, &def.actions).await;
    let Run {
        ok, failed, blocked, ..
    } = run;
    let status = match (ok, failed, blocked) {
        (_, 0, 0) => "success",
        (0, _, b) if b > 0 && failed == 0 => "blocked",
        (0, _, _) => "failed",
        _ => "partial",
    };
    app.events.emit(NewEvent::new(
        Category::Automation,
        if status == "success" {
            Severity::Info
        } else {
            Severity::Warning
        },
        &source,
        format!("Scénario « {name} » exécuté ({status})"),
    ));
    record_run(
        app,
        rule_id,
        started,
        status,
        &trigger_info,
        json!({"conditions": condition_results, "actions": results}),
        None,
    )
    .await;
}

/// Exécution en cours d'une règle : identité et bilan des actions.
struct Run<'a> {
    app: &'a AppState,
    name: &'a str,
    source: &'a str,
    trigger_info: &'a Value,
    ok: u32,
    failed: u32,
    blocked: u32,
}

type ActionsFuture<'a> = Pin<Box<dyn Future<Output = Vec<Value>> + Send + 'a>>;

/// Exécute une suite d'actions dans l'ordre et renvoie leur compte rendu. Un
/// « Si / Sinon » évalue ses conditions quand il est atteint, après les délais
/// qui le précèdent ; son compte rendu contient celui de la branche suivie.
fn run_actions<'a>(run: &'a mut Run<'_>, actions: &'a [Action]) -> ActionsFuture<'a> {
    Box::pin(async move {
        let Run {
            app,
            name,
            source,
            trigger_info,
            ..
        } = *run;
        let mut results = Vec::new();
        for action in actions {
            match action {
                Action::Notify {
                    severity,
                    message,
                    photo,
                } => {
                    let message = render_message(message, trigger_info);
                    app.events.emit(NewEvent::new(
                        Category::Automation,
                        *severity,
                        source,
                        format!("{name} : {message}"),
                    ));
                    let (image, photo_error) = match photo {
                        None => (None, None),
                        Some(from) => match photo_camera(*from, trigger_info) {
                            Some(id) => match detection::snapshot(app, id).await {
                                Ok(bytes) => (Some(Arc::<[u8]>::from(bytes)), None),
                                Err(e) => (None, Some(e)),
                            },
                            None => (None, Some("caméra du déclencheur inconnue".to_string())),
                        },
                    };
                    let attached = image.is_some();
                    dispatch(
                        app,
                        Notification {
                            kind: NotificationKind::Automation,
                            title: name.to_string(),
                            message,
                            severity: *severity,
                            alert_id: None,
                            ts: Utc::now(),
                            image,
                        },
                    );
                    run.ok += 1;
                    match photo_error {
                        // Notification envoyée sans photo : exécution partielle.
                        Some(e) => {
                            run.failed += 1;
                            results.push(json!({"action": "notify", "status": "ok", "photo": "failed", "error": e}));
                        }
                        None if attached => {
                            results.push(json!({"action": "notify", "status": "ok", "photo": "attached"}))
                        }
                        None => results.push(json!({"action": "notify", "status": "ok"})),
                    }
                }
                Action::LogEvent { message } => {
                    let message = render_message(message, trigger_info);
                    app.events.emit(NewEvent::new(
                        Category::Automation,
                        Severity::Info,
                        source,
                        format!("{name} : {message}"),
                    ));
                    results.push(json!({"action": "log_event", "status": "ok"}));
                    run.ok += 1;
                }
                Action::DeviceCommand {
                    device_id,
                    command,
                    value,
                } => {
                    if app.settings.get().automation.emergency_stop {
                        run.blocked += 1;
                        results.push(
                            json!({"action": "device_command", "status": "blocked", "reason": "arrêt d'urgence actif"}),
                        );
                        app.events.emit(
                            NewEvent::new(
                                Category::Automation,
                                Severity::Warning,
                                source,
                                format!(
                                    "{name} : commande « {} » bloquée par l'arrêt d'urgence",
                                    command.label()
                                ),
                            )
                            .device(*device_id),
                        );
                        continue;
                    }
                    // « Fermer le garage à 22 h » alors qu'il est déjà fermé : rien
                    // à envoyer, ce n'est pas un échec.
                    if app.devices.gate_target_reached(*device_id, *command) {
                        run.ok += 1;
                        results.push(json!({"action": "device_command", "status": "unchanged", "reason": "état déjà atteint d'après le dernier état rapporté"}));
                        continue;
                    }
                    match app
                        .devices
                        .send_command(app, *device_id, *command, *value, source)
                        .await
                    {
                        Ok(record) => {
                            run.ok += 1;
                            results.push(
                                json!({"action": "device_command", "status": record.status, "command_id": record.id}),
                            );
                        }
                        Err(e) => {
                            run.failed += 1;
                            results
                                .push(json!({"action": "device_command", "status": "failed", "error": e.to_string()}));
                        }
                    }
                }
                Action::ClimateControl { device_id, settings } => {
                    if app.settings.get().automation.emergency_stop {
                        run.blocked += 1;
                        results.push(
                            json!({"action": "climate_control", "status": "blocked", "reason": "arrêt d'urgence actif"}),
                        );
                        app.events.emit(
                            NewEvent::new(
                                Category::Automation,
                                Severity::Warning,
                                source,
                                format!(
                                    "{name} : réglage « {} » du climatiseur bloqué par l'arrêt d'urgence",
                                    settings.describe()
                                ),
                            )
                            .device(*device_id),
                        );
                        continue;
                    }
                    match app.climate.send(app, *device_id, settings.clone(), source).await {
                        Ok(record) => {
                            run.ok += 1;
                            results.push(
                                json!({"action": "climate_control", "status": record.status, "command_id": record.id}),
                            );
                        }
                        Err(e) => {
                            run.failed += 1;
                            results
                                .push(json!({"action": "climate_control", "status": "failed", "error": e.to_string()}));
                        }
                    }
                }
                Action::Delay { seconds } => {
                    tokio::time::sleep(Duration::from_secs((*seconds).into())).await;
                    results.push(json!({"action": "delay", "status": "ok"}));
                }
                Action::RecordCamera { camera_id, seconds } => {
                    match recording::start(app, *camera_id, *seconds, &format!("Scénario « {name} »"), source).await
                    {
                        Ok(row) => {
                            run.ok += 1;
                            results.push(json!({"action": "record_camera", "status": "ok", "recording_id": row.id}));
                        }
                        Err(e) => {
                            run.failed += 1;
                            results
                                .push(json!({"action": "record_camera", "status": "failed", "error": e.to_string()}));
                        }
                    }
                }
                Action::SetHouseMode { mode } => match house::set_mode(app, *mode, source).await {
                    Ok(_) => {
                        run.ok += 1;
                        results.push(json!({"action": "set_house_mode", "status": "ok", "mode": mode}));
                    }
                    Err(e) => {
                        run.failed += 1;
                        results.push(json!({"action": "set_house_mode", "status": "failed", "error": e.to_string()}));
                    }
                },
                Action::If {
                    conditions,
                    then,
                    otherwise,
                } => {
                    let (checks, outcome) = check_conditions(app, conditions).await;
                    match outcome {
                        Ok(met) => {
                            let branch = run_actions(run, if met { then } else { otherwise }).await;
                            results.push(json!({
                                "action": "if",
                                "status": "ok",
                                "branch": if met { "then" } else { "else" },
                                "conditions": checks,
                                "actions": branch,
                            }));
                        }
                        // Donnée indisponible : aucune des deux branches n'est sûre.
                        Err(e) => {
                            run.failed += 1;
                            results.push(json!({"action": "if", "status": "failed", "error": e, "conditions": checks}));
                        }
                    }
                }
            }
        }
        results
    })
}
