//! Scénarios : validation, arrêt d'urgence, soleil, caméras, mode de la maison, branches.

use crate::common::*;

#[sqlx::test(migrations = "./migrations")]
async fn sun_scenarios_need_the_house_location(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let rule = json!({"name": "Volets au coucher", "min_interval_seconds": 60, "definition": {
        "trigger": {"type": "sun", "event": "sunset", "offset_minutes": 15},
        "conditions": [{"type": "daylight", "daylight": false}],
        "actions": [{"type": "log_event", "message": "Coucher du soleil"}]
    }});
    let (s, body, _) = app
        .call(Method::POST, "/api/automations", Some(&admin), Some(rule.clone()))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body["error"]["fields"][0]["message"]
            .as_str()
            .unwrap()
            .contains("position de la maison"),
        "{body}"
    );

    // Position renseignée, météo désactivée : suffisant pour le soleil.
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/weather",
            Some(&admin),
            Some(json!({"latitude": 48.8566, "longitude": 2.3522})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, body, _) = app
        .call(Method::POST, "/api/automations", Some(&admin), Some(rule))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    assert_eq!(body["definition"]["trigger"]["offset_minutes"], 15);
}

#[sqlx::test(migrations = "./migrations")]
async fn automations_are_validated_and_emergency_stop_blocks_commands(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Invalide", "definition": {
                "trigger": {"type": "measurement", "device_id": Uuid::new_v4(), "kind": "temperature", "op": "<", "value": 17},
                "actions": []
            }})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let (_, shutter, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(
                json!({"name": "Volet", "kind": "shutter", "capabilities": {"close": true},
                        "config": {"command_topic": "test/v/set", "payloads": {"close": "CLOSE"}}}),
            ),
        )
        .await;
    let shutter_id: Uuid = shutter["id"].as_str().unwrap().parse().unwrap();
    let definition = json!({
        "trigger": {"type": "interval", "minutes": 60},
        "actions": [{"type": "device_command", "device_id": shutter_id, "command": "close"}]
    });
    let (s, rule, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Fermer", "definition": definition})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");
    assert_eq!(rule["enabled"], false);
    let rule_id: Uuid = rule["id"].as_str().unwrap().parse().unwrap();
    let (s, _, _) = app
        .call(
            Method::PUT,
            &format!("/api/automations/{rule_id}/enabled"),
            Some(&admin),
            Some(json!({"enabled": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);

    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/automations/emergency-stop",
            Some(&admin),
            Some(json!({"active": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let def: smart_home::automation::Definition = serde_json::from_value(definition).unwrap();
    smart_home::automation::execute(&app.state, rule_id, "Fermer", &def, json!({"type": "test"})).await;
    let status: String = sqlx::query_scalar("SELECT status FROM automation_runs WHERE rule_id = $1")
        .bind(rule_id)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(status, "blocked");
    assert!(
        app.publisher.published.lock().unwrap().is_empty(),
        "aucune commande physique pendant l'arrêt d'urgence"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn camera_detection_scenarios(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let create = |name: &str, onvif: bool, port: i64| json!({"name": name, "stream_url": "rtsp://192.168.1.196:554/stream1", "onvif_enabled": onvif, "onvif_port": port});
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(create("Entrée", true, 70000)),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["fields"][0]["field"], "onvif_port");
    let (s, onvif_cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(create("Entrée", true, 80)),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{onvif_cam}");
    assert_eq!(onvif_cam["onvif_enabled"], true);
    assert_eq!(onvif_cam["onvif_port"], 80);
    let (_, plain_cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(create("Jardin", false, 80)),
        )
        .await;
    let (onvif_id, plain_id) = (
        onvif_cam["id"].as_str().unwrap().to_string(),
        plain_cam["id"].as_str().unwrap().to_string(),
    );

    let definition = |camera: &str| {
        json!({
            "trigger": {"type": "camera", "camera_id": camera, "event": "motion"},
            "conditions": [{"type": "camera_activity", "camera_id": camera, "detection": "person", "within_minutes": 5}],
            "actions": [{"type": "notify", "message": "Mouvement sur {camera}", "photo": {"from": "trigger"}}]
        })
    };
    let validate = |camera: &str| json!({"name": "Mouvement", "enabled": true, "min_interval_seconds": 60, "definition": definition(camera)});
    let (_, valid, _) = app
        .call(
            Method::POST,
            "/api/automations/validate",
            Some(&admin),
            Some(validate(&onvif_id)),
        )
        .await;
    assert_eq!(valid["valid"], true, "{valid}");
    let (_, invalid, _) = app
        .call(
            Method::POST,
            "/api/automations/validate",
            Some(&admin),
            Some(validate(&plain_id)),
        )
        .await;
    assert_eq!(invalid["valid"], false);
    assert!(
        invalid["errors"][0]["message"].as_str().unwrap().contains("ONVIF"),
        "{invalid}"
    );

    // Exécution : message personnalisé ; photo impossible (ONVIF désactivé) =>
    // notification envoyée sans photo, exécution partielle.
    let (s, rule, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Mouvement", "min_interval_seconds": 60, "definition": {
                "trigger": {"type": "camera", "event": "offline"},
                "actions": [{"type": "notify", "message": "Mouvement sur {camera}", "photo": {"from": "camera", "camera_id": onvif_id}}]
            }})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");
    let rule_id: Uuid = rule["id"].as_str().unwrap().parse().unwrap();
    sqlx::query("UPDATE cameras SET onvif_enabled = false")
        .execute(&app.state.db)
        .await
        .unwrap();
    let mut realtime = app.state.hub.subscribe();
    let def: smart_home::automation::Definition = serde_json::from_value(rule["definition"].clone()).unwrap();
    smart_home::automation::execute(
        &app.state,
        rule_id,
        "Mouvement",
        &def,
        json!({"type": "camera", "camera_id": plain_id, "camera_name": "Jardin", "event": "offline"}),
    )
    .await;
    let (status, result): (String, Value) =
        sqlx::query_as("SELECT status, result FROM automation_runs WHERE rule_id = $1")
            .bind(rule_id)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert_eq!(status, "partial");
    assert_eq!(result["actions"][0]["photo"], "failed", "{result}");
    let mut notified = None;
    while let Ok(text) = realtime.try_recv() {
        let msg: Value = serde_json::from_str(&text).unwrap();
        if msg["type"] == "notification" {
            notified = Some(msg["data"]["message"].clone());
        }
    }
    assert_eq!(notified, Some(json!("Mouvement sur Jardin")));
}

#[sqlx::test(migrations = "./migrations")]
async fn house_mode_is_persisted_and_drives_scenarios(pool: PgPool) {
    let mut app = setup(pool.clone()).await;
    let mut signals = app.receivers.take().unwrap().automation;
    let admin = app.admin().await;
    let viewer = app.viewer().await;

    let (s, house, _) = app.call(Method::GET, "/api/house", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(house["mode"], "home");
    let (s, _, _) = app
        .call(Method::PUT, "/api/house", Some(&viewer), Some(json!({"mode": "away"})))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "changement réservé aux administrateurs");
    let (s, _, _) = app
        .call(Method::PUT, "/api/house", Some(&admin), Some(json!({"mode": "garage"})))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "mode inconnu");

    let (s, house, _) = app
        .call(Method::PUT, "/api/house", Some(&admin), Some(json!({"mode": "away"})))
        .await;
    assert_eq!(s, StatusCode::OK, "{house}");
    assert_eq!(house["mode"], "away");
    assert_eq!(house["changed_by"], "user:admin");
    match signals.try_recv() {
        Ok(smart_home::automation::Signal::HouseMode { mode, previous }) => {
            assert_eq!(mode, smart_home::house::HouseMode::Away);
            assert_eq!(previous, smart_home::house::HouseMode::Home);
        }
        other => panic!("signal attendu : {other:?}"),
    }
    // Même mode : rien ne change, aucun déclenchement.
    app.call(Method::PUT, "/api/house", Some(&admin), Some(json!({"mode": "away"})))
        .await;
    assert!(signals.try_recv().is_err());
    let (_, overview, _) = app.call(Method::GET, "/api/overview", Some(&viewer), None).await;
    assert_eq!(overview["house"]["mode"], "away");

    // Action de scénario : pas de déclenchement en cascade.
    let definition = json!({
        "trigger": {"type": "house_mode", "mode": "away"},
        "conditions": [{"type": "house_mode", "modes": ["away"]}],
        "actions": [{"type": "set_house_mode", "mode": "vacation"}]
    });
    let (s, rule, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Vacances", "definition": definition})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");
    let rule_id: Uuid = rule["id"].as_str().unwrap().parse().unwrap();
    let def: smart_home::automation::Definition = serde_json::from_value(definition).unwrap();
    smart_home::automation::execute(&app.state, rule_id, "Vacances", &def, json!({"type": "test"})).await;
    assert_eq!(app.state.house.mode(), smart_home::house::HouseMode::Vacation);
    assert!(
        signals.try_recv().is_err(),
        "un scénario ne déclenche pas d'autre scénario"
    );

    let reloaded = smart_home::house::HouseService::load(&pool).await.unwrap();
    assert_eq!(
        reloaded.mode(),
        smart_home::house::HouseMode::Vacation,
        "mode conservé au redémarrage"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn branches_follow_conditions_at_execution_time(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    // Absents : vacances ; sinon journal puis mode absent ; dans tous les cas, suite commune.
    let definition = json!({
        "trigger": {"type": "interval", "minutes": 10},
        "actions": [
            {"type": "if", "conditions": [{"type": "house_mode", "modes": ["away"]}],
             "then": [{"type": "set_house_mode", "mode": "vacation"}],
             "else": [{"type": "log_event", "message": "présents"}, {"type": "set_house_mode", "mode": "away"}]},
            {"type": "log_event", "message": "suite"}
        ]
    });
    let (s, rule, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Branches", "definition": definition})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");
    assert_eq!(rule["definition"]["actions"][0]["else"][0]["message"], "présents");
    let rule_id: Uuid = rule["id"].as_str().unwrap().parse().unwrap();
    let def: smart_home::automation::Definition = serde_json::from_value(definition).unwrap();

    smart_home::automation::execute(&app.state, rule_id, "Branches", &def, json!({"type": "test"})).await;
    assert_eq!(app.state.house.mode(), smart_home::house::HouseMode::Away);
    // Conditions réévaluées à chaque exécution : la branche « oui » est suivie.
    smart_home::automation::execute(&app.state, rule_id, "Branches", &def, json!({"type": "test"})).await;
    assert_eq!(app.state.house.mode(), smart_home::house::HouseMode::Vacation);

    let runs: Vec<(String, Value)> =
        sqlx::query_as("SELECT status, result FROM automation_runs WHERE rule_id = $1 ORDER BY id")
            .bind(rule_id)
            .fetch_all(&app.state.db)
            .await
            .unwrap();
    assert_eq!(runs.len(), 2);
    let (status, first) = &runs[0];
    assert_eq!(status, "success");
    assert_eq!(first["actions"][0]["branch"], "else", "{first}");
    assert_eq!(first["actions"][0]["conditions"][0]["ok"], false);
    assert_eq!(first["actions"][0]["actions"][1]["action"], "set_house_mode");
    assert_eq!(first["actions"][1]["action"], "log_event");
    assert_eq!(runs[1].1["actions"][0]["branch"], "then", "{}", runs[1].1);
}
