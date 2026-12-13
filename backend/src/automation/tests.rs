use super::*;
use crate::devices::switch::SwitchCommand;

fn ctx_with(devices: &[(Uuid, &str, ShutterCapabilities)]) -> ValidationContext {
    ValidationContext {
        location: None,
        devices: devices
            .iter()
            .map(|(id, k, c)| (*id, (k.to_string(), c.clone())))
            .collect(),
        cameras: HashMap::new(),
        trackers: HashSet::new(),
    }
}

#[test]
fn camera_recording_action_is_validated() {
    let camera = Uuid::new_v4();
    let mut ctx = ValidationContext::default();
    ctx.cameras.insert(camera, CameraFeatures::default());
    let mk = |camera_id, seconds| Definition {
        trigger: Trigger::Alert { kind: None },
        conditions: vec![],
        actions: vec![Action::RecordCamera { camera_id, seconds }],
    };
    assert!(validate_definition(&mk(camera, None), &ctx).is_empty());
    assert!(validate_definition(&mk(camera, Some(120)), &ctx).is_empty());
    assert!(!validate_definition(&mk(camera, Some(2)), &ctx).is_empty());
    assert!(!validate_definition(&mk(Uuid::new_v4(), None), &ctx).is_empty());
    let parsed: Action =
        serde_json::from_value(json!({"type": "record_camera", "camera_id": camera, "seconds": 30})).unwrap();
    assert_eq!(
        parsed,
        Action::RecordCamera {
            camera_id: camera,
            seconds: Some(30)
        }
    );
}

fn notify(photo: Option<PhotoSource>) -> Action {
    Action::Notify {
        severity: Severity::Warning,
        message: "Mouvement : {camera}".into(),
        photo,
    }
}

#[test]
fn camera_triggers_require_onvif_detection() {
    let (onvif, plain) = (Uuid::new_v4(), Uuid::new_v4());
    let mut ctx = ValidationContext::default();
    ctx.cameras.insert(
        onvif,
        CameraFeatures {
            onvif: true,
            motion: false,
        },
    );
    ctx.cameras.insert(plain, CameraFeatures::default());
    let mk = |camera_id, event| Definition {
        trigger: Trigger::Camera { camera_id, event },
        conditions: vec![],
        actions: vec![notify(Some(PhotoSource::Trigger))],
    };
    assert!(validate_definition(&mk(Some(onvif), CameraEvent::Motion), &ctx).is_empty());
    assert!(validate_definition(&mk(None, CameraEvent::Person), &ctx).is_empty());
    let errors = validate_definition(&mk(Some(plain), CameraEvent::Motion), &ctx);
    assert_eq!(errors[0].field, "definition.trigger.camera_id");
    // Hors ligne : pas de détection requise, mais pas de photo possible.
    let offline = validate_definition(&mk(Some(plain), CameraEvent::Offline), &ctx);
    assert_eq!(offline.len(), 1);
    assert_eq!(offline[0].field, "definition.actions.0.photo");
    assert!(!validate_definition(&mk(Some(Uuid::new_v4()), CameraEvent::Online), &ctx).is_empty());

    // Photo d'une caméra désignée, ou de « la caméra du déclencheur » sans déclencheur caméra.
    let mut def = mk(Some(onvif), CameraEvent::Motion);
    def.trigger = Trigger::Interval { minutes: 10 };
    assert_eq!(validate_definition(&def, &ctx)[0].field, "definition.actions.0.photo");
    def.actions = vec![notify(Some(PhotoSource::Camera { camera_id: plain }))];
    assert_eq!(
        validate_definition(&def, &ctx)[0].field,
        "definition.actions.0.photo.camera_id"
    );
    def.actions = vec![notify(Some(PhotoSource::Camera { camera_id: onvif }))];
    assert!(validate_definition(&def, &ctx).is_empty());

    ctx.cameras.insert(onvif, CameraFeatures::default());
    let errors = validate_definition(&mk(None, CameraEvent::Motion), &ctx);
    assert_eq!(errors[0].field, "definition.trigger.event");

    // Analyse de l'image : mouvement et photo, mais pas de détection de personne.
    let analysed = Uuid::new_v4();
    ctx.cameras.insert(
        analysed,
        CameraFeatures {
            onvif: false,
            motion: true,
        },
    );
    assert!(validate_definition(&mk(Some(analysed), CameraEvent::Motion), &ctx).is_empty());
    assert!(validate_definition(&mk(None, CameraEvent::Motion), &ctx).is_empty());
    let person = validate_definition(&mk(Some(analysed), CameraEvent::Person), &ctx);
    assert_eq!(person[0].field, "definition.trigger.camera_id");
    assert!(person[0].message.contains("ONVIF"));
    assert_eq!(
        validate_definition(&mk(None, CameraEvent::Person), &ctx)[0].field,
        "definition.trigger.event"
    );
    let mut def = mk(Some(analysed), CameraEvent::Offline);
    def.actions = vec![notify(Some(PhotoSource::Camera { camera_id: analysed }))];
    def.conditions = vec![Condition::CameraActivity {
        camera_id: analysed,
        detection: Detection::Person,
        within_minutes: 5,
        detected: true,
    }];
    let errors = validate_definition(&def, &ctx);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].field, "definition.conditions.0.camera_id");

    let parsed: Definition = serde_json::from_value(json!({
        "trigger": {"type": "camera", "event": "motion"},
        "conditions": [{"type": "camera_activity", "camera_id": onvif, "within_minutes": 30, "detected": false}],
        "actions": [{"type": "notify", "message": "m", "photo": {"from": "camera", "camera_id": onvif}}]
    }))
    .unwrap();
    assert_eq!(
        parsed.conditions[0],
        Condition::CameraActivity {
            camera_id: onvif,
            detection: Detection::Motion,
            within_minutes: 30,
            detected: false
        }
    );
    assert_eq!(
        serde_json::to_value(notify(None)).unwrap(),
        json!({"type": "notify", "severity": "warning", "message": "Mouvement : {camera}"})
    );
}

#[test]
fn camera_activity_condition_and_message_template() {
    let camera = Uuid::new_v4();
    let now = Utc::now();
    let activity = CameraActivity {
        listening: true,
        listening_since: Some(now - chrono::Duration::hours(2)),
        last_motion_at: Some(now - chrono::Duration::minutes(20)),
        ..CameraActivity::default()
    };
    let lookup = move |id: Uuid| (id == camera).then(|| activity.clone());
    let measurement = |_: Uuid, _: &str| None;
    let weather = |_: &str| None;
    let ctx = EvalContext {
        now,
        local_time: NaiveTime::from_hms_opt(23, 0, 0).unwrap(),
        measurement: &measurement,
        weather: &weather,
        camera: &lookup,
        house_mode: HouseMode::Home,
        daylight: None,
        home: None,
        trackers: None,
    };
    let cond = |camera_id, within_minutes, detected| Condition::CameraActivity {
        camera_id,
        detection: Detection::Motion,
        within_minutes,
        detected,
    };
    assert_eq!(eval_condition(&cond(camera, 30, true), &ctx), Ok(true));
    assert_eq!(eval_condition(&cond(camera, 10, true), &ctx), Ok(false));
    assert_eq!(eval_condition(&cond(camera, 10, false), &ctx), Ok(true));
    assert!(eval_condition(&cond(Uuid::new_v4(), 10, false), &ctx).is_err());

    let info = json!({"type": "camera", "camera_id": camera, "camera_name": "Entrée", "event": "motion"});
    assert_eq!(render_message("Mouvement : {camera}", &info), "Mouvement : Entrée");
    assert_eq!(render_message("{camera}", &json!({"type": "interval"})), "{camera}");
    let zone = json!({"type": "zone", "event": "enter", "tracker_name": "Téléphone de Léa"});
    assert_eq!(
        render_message("{phone} arrive ({camera})", &zone),
        "Téléphone de Léa arrive ({camera})"
    );
    assert_eq!(photo_camera(PhotoSource::Trigger, &info), Some(camera));
}

#[test]
fn definition_serde_roundtrip() {
    let json = json!({
        "trigger": {"type": "measurement", "device_id": "0f8fad5b-d9cb-469f-a165-70867728950e", "kind": "temperature", "op": "<", "value": 17},
        "conditions": [{"type": "time_between", "start": "22:00", "end": "07:00"}],
        "actions": [{"type": "notify", "message": "Chambre froide"}]
    });
    let def: Definition = serde_json::from_value(json).unwrap();
    assert!(matches!(def.trigger, Trigger::Measurement { op: CompareOp::Lt, .. }));
    assert!(matches!(
        def.actions[0],
        Action::Notify {
            severity: Severity::Warning,
            ..
        }
    ));
}

#[test]
fn validation_rejects_unknown_devices_and_bad_values() {
    let def = Definition {
        trigger: Trigger::Schedule {
            at: "25:00".into(),
            days: vec![8],
        },
        conditions: vec![Condition::Weather {
            field: "uv".into(),
            op: CompareOp::Gt,
            value: 1.0,
        }],
        actions: vec![Action::DeviceCommand {
            device_id: Uuid::new_v4(),
            command: ShutterCommand::Close.into(),
            value: None,
        }],
    };
    let errors = validate_definition(&def, &ValidationContext::default());
    assert!(errors.len() >= 4, "{errors:?}");
}

#[test]
fn validation_checks_device_capabilities() {
    let shutter = Uuid::new_v4();
    let ctx = ctx_with(&[(
        shutter,
        "shutter",
        ShutterCapabilities {
            open: true,
            close: true,
            stop: true,
            position: false,
        },
    )]);
    let mk = |device_id, command: DeviceCommand, value| Definition {
        trigger: Trigger::Interval { minutes: 10 },
        conditions: vec![],
        actions: vec![Action::DeviceCommand {
            device_id,
            command,
            value,
        }],
    };
    assert!(validate_definition(&mk(shutter, ShutterCommand::Close.into(), None), &ctx).is_empty());
    assert!(!validate_definition(&mk(shutter, ShutterCommand::SetPosition.into(), Some(50.0)), &ctx).is_empty());

    let plug = Uuid::new_v4();
    let sensor = Uuid::new_v4();
    let ctx = ctx_with(&[
        (shutter, "shutter", ShutterCapabilities::default()),
        (plug, "switch", ShutterCapabilities::default()),
        (sensor, "sensor", ShutterCapabilities::default()),
    ]);
    assert!(validate_definition(&mk(plug, SwitchCommand::Toggle.into(), None), &ctx).is_empty());
    let mismatch = validate_definition(&mk(plug, ShutterCommand::Open.into(), None), &ctx);
    assert_eq!(mismatch[0].field, "definition.actions.0.command");
    let mismatch = validate_definition(&mk(shutter, SwitchCommand::On.into(), None), &ctx);
    assert_eq!(mismatch[0].field, "definition.actions.0.command");
    let not_commandable = validate_definition(&mk(sensor, SwitchCommand::On.into(), None), &ctx);
    assert_eq!(not_commandable[0].field, "definition.actions.0.device_id");

    let garage = Uuid::new_v4();
    let ctx = ctx_with(&[(garage, "garage_door", ShutterCapabilities::default())]);
    assert!(validate_definition(&mk(garage, ShutterCommand::Close.into(), None), &ctx).is_empty());
    for refused in [
        GateCommand::Pulse.into(),
        GateCommand::Pedestrian.into(),
        ShutterCommand::SetPosition.into(),
        SwitchCommand::On.into(),
    ] {
        let errors = validate_definition(&mk(garage, refused, None), &ctx);
        assert_eq!(errors[0].field, "definition.actions.0.command", "{refused:?}");
    }
}

#[test]
fn climate_actions_are_validated() {
    let ac = Uuid::new_v4();
    let plug = Uuid::new_v4();
    let ctx = ctx_with(&[
        (ac, "climate", ShutterCapabilities::default()),
        (plug, "switch", ShutterCapabilities::default()),
    ]);
    let mk = |action: Action| Definition {
        trigger: Trigger::Interval { minutes: 10 },
        conditions: vec![],
        actions: vec![action],
    };
    let parsed: Action = serde_json::from_value(json!({
        "type": "climate_control",
        "device_id": ac,
        "settings": {"power": true, "mode": "cool", "target_temperature": 24.5}
    }))
    .unwrap();
    assert!(validate_definition(&mk(parsed), &ctx).is_empty());
    let climate = |device_id, settings| Action::ClimateControl { device_id, settings };
    let empty = validate_definition(&mk(climate(ac, ClimateSettings::default())), &ctx);
    assert_eq!(empty[0].field, "definition.actions.0.settings");
    let off = ClimateSettings {
        power: Some(false),
        ..ClimateSettings::default()
    };
    let not_climate = validate_definition(&mk(climate(plug, off.clone())), &ctx);
    assert_eq!(not_climate[0].field, "definition.actions.0.device_id");
    let too_hot = ClimateSettings {
        target_temperature: Some(60.0),
        ..ClimateSettings::default()
    };
    assert!(!validate_definition(&mk(climate(ac, too_hot)), &ctx).is_empty());
    // Une commande de prise ne règle pas un climatiseur.
    let wrong = validate_definition(
        &mk(Action::DeviceCommand {
            device_id: ac,
            command: SwitchCommand::On.into(),
            value: None,
        }),
        &ctx,
    );
    assert_eq!(wrong[0].field, "definition.actions.0.type");
}

#[test]
fn delays_are_bounded() {
    let def = Definition {
        trigger: Trigger::Interval { minutes: 10 },
        conditions: vec![],
        actions: vec![Action::Delay { seconds: 3000 }, Action::Delay { seconds: 1000 }],
    };
    assert!(!validate_definition(&def, &ValidationContext::default()).is_empty());
}

fn away() -> Condition {
    Condition::HouseMode {
        modes: vec![HouseMode::Away],
    }
}

fn log(message: &str) -> Action {
    Action::LogEvent {
        message: message.into(),
    }
}

fn branch(then: Vec<Action>, otherwise: Vec<Action>) -> Action {
    Action::If {
        conditions: vec![away()],
        then,
        otherwise,
    }
}

fn fields(def: &Definition) -> Vec<String> {
    validate_definition(def, &ValidationContext::default())
        .into_iter()
        .map(|e| e.field)
        .collect()
}

#[test]
fn branches_are_parsed_and_validated_recursively() {
    let def: Definition = serde_json::from_value(json!({
        "trigger": {"type": "interval", "minutes": 10},
        "actions": [
            {"type": "if", "conditions": [{"type": "house_mode", "modes": ["away"]}],
             "then": [{"type": "log_event", "message": "absents"}],
             "else": [{"type": "log_event", "message": " "}, {"type": "notify", "message": "photo", "photo": {"from": "trigger"}}]},
            {"type": "log_event", "message": "suite"}
        ]
    }))
    .unwrap();
    assert_eq!(
        serde_json::to_value(&def).unwrap()["actions"][0]["else"][0]["type"],
        "log_event"
    );
    assert_eq!(
        fields(&def),
        [
            "definition.actions.0.else.0.message",
            "definition.actions.0.else.1.photo"
        ]
    );
    // Branche « sinon » facultative.
    let only_then: Definition = serde_json::from_value(json!({
        "trigger": {"type": "interval", "minutes": 10},
        "actions": [{"type": "if", "conditions": [{"type": "house_mode", "modes": ["away"]}], "then": [{"type": "log_event", "message": "absents"}]}]
    }))
    .unwrap();
    assert!(fields(&only_then).is_empty());
}

#[test]
fn branches_need_conditions_and_an_action() {
    let def = Definition {
        trigger: Trigger::Interval { minutes: 10 },
        conditions: vec![],
        actions: vec![Action::If {
            conditions: vec![Condition::HouseMode { modes: vec![] }],
            then: vec![],
            otherwise: vec![],
        }],
    };
    assert_eq!(
        fields(&def),
        ["definition.actions.0.conditions.0.modes", "definition.actions.0"]
    );
    let mut no_condition = def.clone();
    no_condition.actions = vec![Action::If {
        conditions: vec![],
        then: vec![log("ok")],
        otherwise: vec![],
    }];
    assert_eq!(fields(&no_condition), ["definition.actions.0.conditions"]);
}

#[test]
fn branch_depth_size_and_delays_are_bounded() {
    let nested = |levels: usize| (0..levels).fold(log("fond"), |inner, _| branch(vec![inner], vec![]));
    let def = |actions| Definition {
        trigger: Trigger::Interval { minutes: 10 },
        conditions: vec![],
        actions,
    };
    assert!(fields(&def(vec![nested(MAX_BRANCH_DEPTH)])).is_empty());
    assert_eq!(
        fields(&def(vec![nested(MAX_BRANCH_DEPTH + 1)])),
        ["definition.actions.0.then.0.then.0.then.0"]
    );

    let many = |n| (0..n).map(|_| log("ok")).collect::<Vec<_>>();
    assert_eq!(
        fields(&def(vec![branch(many(11), vec![])])),
        ["definition.actions.0.then"]
    );
    let big = (0..4).map(|_| branch(many(10), vec![])).collect();
    assert_eq!(fields(&def(big)), ["definition.actions"]);

    // Délais : seule la branche la plus longue compte.
    let wait = |seconds| Action::Delay { seconds };
    assert!(fields(&def(vec![branch(vec![wait(3000)], vec![wait(3000)])])).is_empty());
    assert_eq!(
        fields(&def(vec![branch(vec![wait(3000)], vec![wait(10)]), wait(1000)])),
        ["definition.actions"]
    );
}

#[test]
fn condition_evaluation() {
    let dev = Uuid::new_v4();
    let measurement =
        move |id: Uuid, kind: &str| (id == dev && kind == "temperature").then_some((16.0, Freshness::Fresh));
    let weather = |field: &str| (field == "temperature").then_some(31.0);
    let no_camera = |_: Uuid| None;
    let ctx = EvalContext {
        now: Utc::now(),
        local_time: NaiveTime::from_hms_opt(23, 30, 0).unwrap(),
        measurement: &measurement,
        weather: &weather,
        camera: &no_camera,
        house_mode: HouseMode::Home,
        daylight: None,
        home: None,
        trackers: None,
    };
    let c = Condition::Measurement {
        device_id: dev,
        kind: "temperature".into(),
        op: CompareOp::Lt,
        value: 17.0,
    };
    assert_eq!(eval_condition(&c, &ctx), Ok(true));
    let night = Condition::TimeBetween {
        start: "22:00".into(),
        end: "07:00".into(),
    };
    assert_eq!(eval_condition(&night, &ctx), Ok(true));
    let hot = Condition::Weather {
        field: "temperature".into(),
        op: CompareOp::Ge,
        value: 30.0,
    };
    assert_eq!(eval_condition(&hot, &ctx), Ok(true));
    let missing = Condition::Weather {
        field: "wind_speed".into(),
        op: CompareOp::Ge,
        value: 30.0,
    };
    assert!(eval_condition(&missing, &ctx).is_err());
    let unknown = Condition::Measurement {
        device_id: Uuid::new_v4(),
        kind: "temperature".into(),
        op: CompareOp::Lt,
        value: 1.0,
    };
    assert!(eval_condition(&unknown, &ctx).is_err());
}

#[test]
fn house_mode_trigger_condition_and_action() {
    let def: Definition = serde_json::from_value(json!({
        "trigger": {"type": "house_mode", "mode": "away"},
        "conditions": [{"type": "house_mode", "modes": ["away", "vacation"]}],
        "actions": [{"type": "set_house_mode", "mode": "vacation"}]
    }))
    .unwrap();
    assert_eq!(
        def.trigger,
        Trigger::HouseMode {
            mode: Some(HouseMode::Away)
        }
    );
    assert!(validate_definition(&def, &ValidationContext::default()).is_empty());
    let any: Trigger = serde_json::from_value(json!({"type": "house_mode"})).unwrap();
    assert_eq!(any, Trigger::HouseMode { mode: None });

    let empty = Definition {
        conditions: vec![Condition::HouseMode { modes: vec![] }],
        ..def.clone()
    };
    assert_eq!(
        validate_definition(&empty, &ValidationContext::default())[0].field,
        "definition.conditions.0.modes"
    );

    let measurement = |_: Uuid, _: &str| None;
    let weather = |_: &str| None;
    let no_camera = |_: Uuid| None;
    let mut ctx = EvalContext {
        now: Utc::now(),
        local_time: NaiveTime::from_hms_opt(12, 0, 0).unwrap(),
        measurement: &measurement,
        weather: &weather,
        camera: &no_camera,
        house_mode: HouseMode::Vacation,
        daylight: None,
        home: None,
        trackers: None,
    };
    assert_eq!(eval_condition(&def.conditions[0], &ctx), Ok(true));
    ctx.house_mode = HouseMode::Home;
    assert_eq!(eval_condition(&def.conditions[0], &ctx), Ok(false));
}

#[test]
fn stale_measurements_are_not_used() {
    let dev = Uuid::new_v4();
    let measurement = move |_: Uuid, _: &str| Some((10.0, Freshness::Stale));
    let weather = |_: &str| None;
    let no_camera = |_: Uuid| None;
    let ctx = EvalContext {
        now: Utc::now(),
        local_time: NaiveTime::from_hms_opt(12, 0, 0).unwrap(),
        measurement: &measurement,
        weather: &weather,
        camera: &no_camera,
        house_mode: HouseMode::Home,
        daylight: None,
        home: None,
        trackers: None,
    };
    let c = Condition::Measurement {
        device_id: dev,
        kind: "temperature".into(),
        op: CompareOp::Lt,
        value: 17.0,
    };
    assert!(eval_condition(&c, &ctx).is_err());
}

#[test]
fn time_windows() {
    let t = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();
    assert!(time_between(t(8, 0), t(7, 0), t(9, 0)));
    assert!(!time_between(t(9, 0), t(7, 0), t(9, 0)));
    assert!(time_between(t(23, 0), t(22, 0), t(6, 0)));
    assert!(time_between(t(3, 0), t(22, 0), t(6, 0)));
    assert!(!time_between(t(12, 0), t(22, 0), t(6, 0)));
}

#[test]
fn global_rate_limiter() {
    let mut l = RateLimiter::default();
    let t0 = Utc::now();
    assert!(l.allow(t0, 2));
    assert!(l.allow(t0, 2));
    assert!(!l.allow(t0 + chrono::Duration::seconds(10), 2));
    assert!(l.allow(t0 + chrono::Duration::seconds(61), 2));
}

#[test]
fn automation_alerts_do_not_cascade() {
    let (handle, mut rx) = AutomationHandle::new();
    let mut alert = AlertRecord {
        id: Uuid::new_v4(),
        rule_id: None,
        dedup_key: "k".into(),
        kind: "temperature_low".into(),
        severity: "warning".into(),
        source: "automation:x".into(),
        device_id: None,
        camera_id: None,
        message: "m".into(),
        value: None,
        started_at: Utc::now(),
        last_seen_at: Utc::now(),
        resolved_at: None,
        acknowledged_at: None,
        acknowledged_by: None,
        notification_count: 0,
        last_notified_at: None,
    };
    handle.notify_alert(&alert);
    assert!(rx.try_recv().is_err());
    alert.source = "sensor".into();
    handle.notify_alert(&alert);
    assert!(rx.try_recv().is_ok());
}

const PARIS: sun::Location = sun::Location {
    latitude: 48.8566,
    longitude: 2.3522,
};

fn sun_rule(trigger: Value, conditions: Value) -> Definition {
    serde_json::from_value(json!({
        "trigger": trigger,
        "conditions": conditions,
        "actions": [{"type": "log_event", "message": "soleil"}]
    }))
    .unwrap()
}

#[test]
fn sun_trigger_and_daylight_condition_need_the_house_location() {
    let def = sun_rule(
        json!({"type": "sun", "event": "sunset"}),
        json!([{"type": "daylight", "daylight": false}]),
    );
    assert_eq!(
        def.trigger,
        Trigger::Sun {
            event: SunEvent::Sunset,
            offset_minutes: 0,
            days: vec![]
        }
    );
    let fields: Vec<String> = validate_definition(&def, &ValidationContext::default())
        .into_iter()
        .map(|e| e.field)
        .collect();
    assert_eq!(fields, ["definition.trigger", "definition.conditions.0"]);
    let located = ValidationContext {
        location: Some(PARIS),
        ..ValidationContext::default()
    };
    assert!(validate_definition(&def, &located).is_empty());

    let bounds = sun_rule(
        json!({"type": "sun", "event": "sunrise", "offset_minutes": -181, "days": [0]}),
        json!([]),
    );
    let fields: Vec<String> = validate_definition(&bounds, &located)
        .into_iter()
        .map(|e| e.field)
        .collect();
    assert_eq!(fields, ["definition.trigger.offset_minutes", "definition.trigger.days"]);
}

#[test]
fn sun_trigger_fires_once_in_its_window() {
    let today = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
    let at = sun::event_time(today, PARIS, SunEvent::Sunset, 30).unwrap();
    let due = |now| sun_trigger_due(today, now, PARIS, SunEvent::Sunset, 30);
    assert_eq!(due(at + chrono::Duration::seconds(10)), Some((today, at)));
    assert_eq!(due(at - chrono::Duration::seconds(10)), None);
    assert_eq!(due(at + chrono::Duration::seconds(95)), None);
}

#[test]
fn sun_offset_can_move_the_trigger_to_the_next_day() {
    // Coucher vers 21 h 58 (heure d'été) + 3 h : déclenchement le lendemain
    // vers 0 h 58, rattaché au coucher de la veille.
    let evening = NaiveDate::from_ymd_opt(2026, 6, 21).unwrap();
    let at = sun::event_time(evening, PARIS, SunEvent::Sunset, 180).unwrap();
    let next_day = evening.succ_opt().unwrap();
    assert_eq!(
        sun_trigger_due(
            next_day,
            at + chrono::Duration::seconds(30),
            PARIS,
            SunEvent::Sunset,
            180
        ),
        Some((evening, at))
    );
}

#[test]
fn daylight_condition() {
    let measurement = |_: Uuid, _: &str| None;
    let weather = |_: &str| None;
    let no_camera = |_: Uuid| None;
    let mut ctx = EvalContext {
        now: Utc::now(),
        local_time: NaiveTime::from_hms_opt(22, 0, 0).unwrap(),
        measurement: &measurement,
        weather: &weather,
        camera: &no_camera,
        house_mode: HouseMode::Home,
        daylight: Some(false),
        home: None,
        trackers: None,
    };
    let night = Condition::Daylight { daylight: false };
    assert_eq!(eval_condition(&night, &ctx), Ok(true));
    assert_eq!(eval_condition(&Condition::Daylight { daylight: true }, &ctx), Ok(false));
    ctx.daylight = None;
    assert!(eval_condition(&night, &ctx).is_err());
}

fn zone_rule(trigger: Value, conditions: Value) -> Definition {
    serde_json::from_value(json!({
        "trigger": trigger,
        "conditions": conditions,
        "actions": [{"type": "notify", "message": "{phone} arrive"}]
    }))
    .unwrap()
}

#[test]
fn zone_trigger_and_condition_parse_with_defaults() {
    let phone = Uuid::new_v4();
    let def = zone_rule(
        json!({"type": "zone", "tracker_id": phone, "event": "enter", "radius_meters": 300}),
        json!([{"type": "zone", "center": {"latitude": 47.7, "longitude": 7.3}, "radius_meters": 1000}]),
    );
    assert_eq!(
        def.trigger,
        Trigger::Zone {
            tracker_id: Some(phone),
            event: ZoneEvent::Enter,
            center: None,
            radius_meters: 300
        }
    );
    assert_eq!(
        def.conditions[0],
        Condition::Zone {
            tracker_id: None,
            center: Some(GeoPoint {
                latitude: 47.7,
                longitude: 7.3
            }),
            radius_meters: 1000,
            inside: true
        }
    );
    // Zone autour de la maison : pas de centre enregistré.
    let saved = serde_json::to_value(&def).unwrap();
    assert!(saved["trigger"].get("center").is_none(), "{saved}");
    assert_eq!(serde_json::from_value::<Definition>(saved).unwrap(), def);
}

#[test]
fn zone_scenarios_need_a_phone_a_center_and_a_radius() {
    let phone = Uuid::new_v4();
    let def = zone_rule(
        json!({"type": "zone", "tracker_id": phone, "event": "enter", "radius_meters": 300}),
        json!([{"type": "zone", "radius_meters": 200, "inside": false}]),
    );
    let fields = |def: &Definition, ctx: &ValidationContext| -> Vec<String> {
        validate_definition(def, ctx).into_iter().map(|e| e.field).collect()
    };
    assert_eq!(
        fields(&def, &ValidationContext::default()),
        [
            "definition.trigger.tracker_id",
            "definition.trigger.center",
            "definition.conditions.0.tracker_id",
            "definition.conditions.0.center"
        ]
    );
    let ctx = ValidationContext {
        location: Some(PARIS),
        trackers: HashSet::from([phone]),
        ..ValidationContext::default()
    };
    assert!(fields(&def, &ctx).is_empty());

    let bad = zone_rule(
        json!({"type": "zone", "tracker_id": Uuid::new_v4(), "event": "leave", "radius_meters": 20,
               "center": {"latitude": 95.0, "longitude": 7.3}}),
        json!([{"type": "zone", "radius_meters": 200_000}]),
    );
    assert_eq!(
        fields(&bad, &ctx),
        [
            "definition.trigger.tracker_id",
            "definition.trigger.center",
            "definition.trigger.radius_meters",
            "definition.conditions.0.radius_meters"
        ]
    );
}

#[test]
fn zone_condition_uses_the_house_location_and_known_positions() {
    let measurement = |_: Uuid, _: &str| None;
    let weather = |_: &str| None;
    let no_camera = |_: Uuid| None;
    let now = Utc::now();
    let phone = Tracker {
        id: Uuid::new_v4(),
        name: "Léa".into(),
        enabled: true,
        created_at: now,
        last_seen_at: Some(now),
        app_version: None,
        last_point: Some(Point {
            recorded_at: now - chrono::Duration::minutes(2),
            latitude: PARIS.latitude + 0.0005,
            longitude: PARIS.longitude,
            altitude: None,
            speed: None,
            bearing: None,
            accuracy: Some(12.0),
            battery: Some(60),
        }),
    };
    let trackers = [phone.clone()];
    let mut ctx = EvalContext {
        now,
        local_time: NaiveTime::from_hms_opt(18, 0, 0).unwrap(),
        measurement: &measurement,
        weather: &weather,
        camera: &no_camera,
        house_mode: HouseMode::Home,
        daylight: None,
        home: Some(PARIS.into()),
        trackers: Some(&trackers),
    };
    let at_home = |tracker_id, inside| Condition::Zone {
        tracker_id,
        center: None,
        radius_meters: 200,
        inside,
    };
    assert_eq!(eval_condition(&at_home(Some(phone.id), true), &ctx), Ok(true));
    assert_eq!(eval_condition(&at_home(None, false), &ctx), Ok(false));
    ctx.trackers = None;
    assert!(eval_condition(&at_home(None, true), &ctx).is_err());
    ctx.trackers = Some(&trackers);
    ctx.home = None;
    assert_eq!(
        eval_condition(&at_home(None, true), &ctx),
        Err(MISSING_LOCATION.to_string())
    );
}
