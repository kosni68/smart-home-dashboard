//! Pipeline MQTT → historique, explorateur, service MQTT, broker intégré, amorçage, découverte.

use crate::common::*;

#[sqlx::test(migrations = "./migrations")]
async fn measurements_flow_from_mqtt_to_history(pool: PgPool) {
    let mut app = setup(pool).await;
    let token = app.spawn_persister();
    let admin = app.admin().await;
    let device = app
        .create_sensor(
            &admin,
            "maison/salon",
            json!({"format": "json", "fields": [
                {"path": "temperature", "kind": "temperature"},
                {"path": "humidity", "kind": "humidity"}
            ]}),
        )
        .await;

    processor::process_message(
        &app.state,
        inbound("maison/salon", r#"{"temperature":21.7,"humidity":48}"#, false),
    )
    .await;
    let state = app.state.clone();
    wait_until(|| state.persister.stats().persisted >= 2).await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM measurements WHERE device_id = $1")
        .bind(device)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(count, 2);

    let (s, sensors, _) = app.call(Method::GET, "/api/sensors", Some(&admin), None).await;
    assert_eq!(s, StatusCode::OK);
    let sensor = sensors
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["device_id"] == device.to_string())
        .unwrap();
    assert_eq!(sensor["health"], "ok");
    let temp = sensor["readings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "temperature")
        .unwrap();
    assert_eq!(temp["value"], 21.7);
    assert_eq!(temp["unit"], "°C");

    let (s, history, _) = app
        .call(
            Method::GET,
            &format!("/api/measurements/history?kind=temperature&range=24h&device_ids={device}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{history}");
    assert_eq!(history["bucket_seconds"], 300);
    assert_eq!(history["series"][0]["points"][0]["avg"], 21.7);

    // Message retenu sans horodatage : affiché mais non historisé (date inconnue).
    let other = app
        .create_sensor(
            &admin,
            "maison/cave",
            json!({"format": "number", "kind": "temperature"}),
        )
        .await;
    processor::process_message(&app.state, inbound("maison/cave", "12.5", true)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM measurements WHERE device_id = $1")
        .bind(other)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(count, 0);
    assert_eq!(app.state.sensors.current(other, "temperature").unwrap().value, 12.5);
    token.cancel();
}

#[sqlx::test(migrations = "./migrations")]
async fn invalid_payloads_are_flagged_and_diagnosed(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let device = app
        .create_sensor(
            &admin,
            "maison/bureau",
            json!({"format": "number", "kind": "temperature"}),
        )
        .await;
    processor::process_message(
        &app.state,
        inbound("maison/bureau", r#"{"password":"secret","t":20}"#, false),
    )
    .await;
    let view = app.state.sensors.view(device, Utc::now()).unwrap();
    assert_eq!(view.health, SensorHealth::Invalid);
    assert_eq!(view.bindings[0].stats.error_count, 1);

    let (s, diag, _) = app.call(Method::GET, "/api/mqtt/diagnostics", Some(&admin), None).await;
    assert_eq!(s, StatusCode::OK);
    let entry = &diag["recent"][0];
    assert_eq!(entry["topic"], "maison/bureau");
    assert_eq!(entry["payload_kind"], "json");
    assert_eq!(entry["results"][0]["status"], "error");
    assert!(
        !entry["payload_preview"].as_str().unwrap().contains("secret"),
        "valeur sensible masquée"
    );

    // Un topic sans liaison reste visible dans le diagnostic.
    processor::process_message(&app.state, inbound("inconnu/topic", "online", false)).await;
    let (_, diag, _) = app
        .call(Method::GET, "/api/mqtt/diagnostics?topic=inconnu", Some(&admin), None)
        .await;
    assert_eq!(diag["topics"].as_array().unwrap().len(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn mqtt_explorer_tree_history_listening_and_publish(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (s, _, _) = app
        .call(Method::GET, "/api/mqtt/explorer/topics", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "explorateur réservé aux administrateurs");

    processor::process_message(
        &app.state,
        inbound("zigbee2mqtt/salon", r#"{"temperature":21.5}"#, true),
    )
    .await;
    processor::process_message(&app.state, inbound("zigbee2mqtt/cave", "12.5", false)).await;
    let (s, tree, _) = app
        .call(Method::GET, "/api/mqtt/explorer/topics", Some(&admin), None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(tree["full"], true);
    assert_eq!(tree["publish_enabled"], false);
    assert_eq!(tree["listening_until"], Value::Null);
    assert_eq!(tree["topics"].as_array().unwrap().len(), 2);
    assert_eq!(tree["topics"][1]["topic"], "zigbee2mqtt/salon");
    assert_eq!(tree["topics"][1]["retained"], true);
    let rev = tree["rev"].as_u64().unwrap();

    processor::process_message(
        &app.state,
        inbound("zigbee2mqtt/salon", r#"{"temperature":21.7}"#, false),
    )
    .await;
    let (_, delta, _) = app
        .call(
            Method::GET,
            &format!("/api/mqtt/explorer/topics?since={rev}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(delta["full"], false);
    assert_eq!(
        delta["topics"].as_array().unwrap().len(),
        1,
        "seul le topic modifié : {delta}"
    );
    assert_eq!(delta["topics"][0]["message_count"], 2);

    let (s, detail, _) = app
        .call(
            Method::GET,
            "/api/mqtt/explorer/topic?topic=zigbee2mqtt%2Fsalon",
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(detail["history"].as_array().unwrap().len(), 2);
    assert_eq!(detail["history"][0]["payload_preview"], r#"{"temperature":21.7}"#);
    assert_eq!(detail["last"]["suggestions"][0]["path"], "temperature");
    let (s, _, _) = app
        .call(Method::GET, "/api/mqtt/explorer/topic?topic=absent", Some(&admin), None)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Écoute de tous les topics le temps de l'exploration.
    let (s, listen, _) = app
        .call(
            Method::PUT,
            "/api/mqtt/explorer/listen",
            Some(&admin),
            Some(json!({"enabled": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert!(listen["listening_until"].is_string());
    let filters = mqtt::desired_filters(&app.state);
    assert!(filters.contains("#") && filters.contains("$SYS/#"), "{filters:?}");
    app.call(
        Method::PUT,
        "/api/mqtt/explorer/listen",
        Some(&admin),
        Some(json!({"enabled": false})),
    )
    .await;
    assert!(!mqtt::desired_filters(&app.state).contains("#"));

    // Les statistiques du broker ne deviennent pas des capteurs découverts.
    processor::process_message(&app.state, inbound("$SYS/broker/uptime", "42", false)).await;
    let (_, discovery, _) = app.call(Method::GET, "/api/discovery", Some(&admin), None).await;
    assert!(!discovery.to_string().contains("$SYS"), "{discovery}");

    // Publication : soumise à l'autorisation des commandes MQTT.
    let publish = json!({"topic": "zigbee2mqtt/salon/set", "payload": r#"{"state":"ON"}"#, "qos": 1});
    let (s, _, _) = app
        .call(Method::POST, "/api/mqtt/publish", Some(&admin), Some(publish.clone()))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/mqtt/publish",
            Some(&admin),
            Some(json!({"topic": "maison/+/set", "payload": "x", "qos": 3})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let fields: Vec<&str> = body["error"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["field"].as_str().unwrap())
        .collect();
    assert_eq!(fields, ["topic", "qos"]);
    let (s, body, _) = app
        .call(Method::POST, "/api/mqtt/publish", Some(&viewer), Some(publish.clone()))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, body, _) = app
        .call(Method::POST, "/api/mqtt/publish", Some(&admin), Some(publish))
        .await;
    assert_eq!(
        s,
        StatusCode::SERVICE_UNAVAILABLE,
        "broker de test non connecté : {body}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn last_readings_and_settings_survive_restart(pool: PgPool) {
    let mut app = setup(pool.clone()).await;
    let token = app.spawn_persister();
    let admin = app.admin().await;
    let device = app
        .create_sensor(
            &admin,
            "maison/chambre",
            json!({"format": "auto", "kind": "temperature"}),
        )
        .await;
    processor::process_message(&app.state, inbound("maison/chambre", "19.25", false)).await;
    let state = app.state.clone();
    wait_until(|| state.persister.stats().persisted >= 1).await;
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/retention",
            Some(&admin),
            Some(json!({"raw_measurements_days": 45})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/retention",
            Some(&admin),
            Some(json!({"raw_measurements_days": 0})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    token.cancel();

    // « Redémarrage » : nouvel état construit sur la même base.
    let (restarted, _) = AppState::build(
        test_config(&[]),
        pool.clone(),
        StateOptions {
            disable_gateway: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(restarted.sensors.current(device, "temperature").unwrap().value, 19.25);
    let settings = SettingsStore::load(&pool, &test_config(&[])).await.unwrap();
    assert_eq!(settings.get().retention.raw_measurements_days, 45);
}

#[sqlx::test(migrations = "./migrations")]
async fn sql_errors_are_retained_and_reported(pool: PgPool) {
    let app = setup(pool).await;
    // Base injoignable : l'écriture échoue, les mesures restent en attente.
    let broken = sqlx::postgres::PgPoolOptions::new()
        .acquire_timeout(Duration::from_millis(500))
        .connect_lazy("postgres://user:pwd@127.0.0.1:1/none")
        .unwrap();
    let (persister, rx) = smart_home::storage::persister::Persister::new();
    let token = CancellationToken::new();
    tokio::spawn(persister::run_persister(
        broken,
        rx,
        persister.stats_handle(),
        app.state.events.clone(),
        token.clone(),
    ));
    persister.enqueue(persister::MeasurementRow {
        device_id: Uuid::new_v4(),
        kind: "temperature".into(),
        ts: Utc::now(),
        value: 20.0,
        unit: "°C".into(),
        binding_id: None,
        received_at: Utc::now(),
    });
    wait_until(|| persister.stats().consecutive_failures > 0).await;
    let stats = persister.stats();
    assert!(!stats.healthy);
    assert_eq!(stats.persisted, 0, "aucune mesure n'est déclarée enregistrée");
    assert_eq!(stats.pending, 1, "la mesure est conservée pour un nouvel essai");
    assert!(stats.last_error.unwrap().contains("PostgreSQL") || stats.failed_batches > 0);
    token.cancel();
}

#[sqlx::test(migrations = "./migrations")]
async fn mqtt_service_reports_failures_and_retries(pool: PgPool) {
    let mut app = setup_with(pool, &[("MQTT_USERNAME", "")]).await;
    app.state
        .settings
        .modify(&app.state.db, Section::Mqtt, |s| {
            s.mqtt.host = "127.0.0.1".into();
            s.mqtt.port = 1;
            s.mqtt.username = None;
            s.mqtt.reconnect_min_seconds = 1;
            s.mqtt.reconnect_max_seconds = 2;
        })
        .await
        .unwrap();
    let receivers = app.receivers.take().unwrap();
    let (tx, _rx) = tokio::sync::mpsc::channel(8);
    let token = CancellationToken::new();
    tokio::spawn(mqtt::run_mqtt_service(
        app.state.clone(),
        receivers.mqtt_control,
        tx,
        token.clone(),
    ));
    let state = app.state.clone();
    wait_until(|| state.mqtt.status().reconnect_attempts >= 2).await;
    let status = app.state.mqtt.status();
    assert_eq!(status.broker.as_deref(), Some("127.0.0.1:1"));
    assert!(
        matches!(status.state, MqttState::Disconnected | MqttState::Connecting),
        "{:?}",
        status.state
    );
    assert!(status.reconnect_attempts >= 2, "reconnexions automatiques");
    assert!(status.last_error.is_some());
    token.cancel();
}

#[sqlx::test(migrations = "./migrations")]
async fn mqtt_without_password_is_not_attempted(pool: PgPool) {
    let mut app = setup(pool).await;
    let receivers = app.receivers.take().unwrap();
    let (tx, _rx) = tokio::sync::mpsc::channel(8);
    let token = CancellationToken::new();
    tokio::spawn(mqtt::run_mqtt_service(
        app.state.clone(),
        receivers.mqtt_control,
        tx,
        token.clone(),
    ));
    let state = app.state.clone();
    wait_until(|| state.mqtt.status().state == MqttState::NotConfigured && state.mqtt.status().detail.is_some()).await;
    let status = app.state.mqtt.status();
    assert_eq!(status.state, MqttState::NotConfigured);
    assert!(status.detail.unwrap().contains("MQTT_PASSWORD"));
    token.cancel();
}

#[sqlx::test(migrations = "./migrations")]
async fn mqtt_test_accepts_the_env_host_outside_allowed_networks(pool: PgPool) {
    // Broker intégré : MQTT_HOST désigne une adresse hors ALLOWED_NETWORKS
    // (réseau Docker), ici la boucle locale.
    let app = setup_with(pool, &[("MQTT_HOST", "127.0.0.1")]).await;
    let admin = app.admin().await;
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/mqtt/test",
            Some(&admin),
            Some(json!({ "host": "127.0.0.1", "port": 1, "password": "secret" })),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], false, "connexion tentée sur un port fermé : {body}");

    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/mqtt/test",
            Some(&admin),
            Some(json!({ "host": "127.0.0.2", "port": 1, "password": "secret" })),
        )
        .await;
    assert_eq!(
        s,
        StatusCode::UNPROCESSABLE_ENTITY,
        "autre hôte toujours contrôlé : {body}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn integrated_broker_files_follow_the_mode_and_accounts(pool: PgPool) {
    let dir = std::env::temp_dir().join(format!("shd-test-broker-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = setup_with(
        pool,
        &[
            ("MQTT_BROKER_CONFIG_DIR", dir.to_str().unwrap()),
            ("MQTT_PASSWORD", "mot de:passe externe"),
        ],
    )
    .await;
    let admin = app.admin().await;
    let passwd = dir.join("passwd");
    let bridge = dir.join("bridge.conf");
    let mqtt_settings = |mode: &str, host: &str| {
        let mut value = serde_json::to_value(app.state.settings.get().mqtt).unwrap();
        value["mode"] = json!(mode);
        value["host"] = json!(host);
        value
    };

    // Mode externe (par défaut) : rien pour le conteneur Mosquitto.
    mqtt::broker::sync(&app.state).await.unwrap();
    assert!(!passwd.exists());

    // Mode interne : compte du tableau de bord, puis celui d'un module.
    let internal = mqtt_settings("internal", "");
    let (s, body, _) = app
        .call(Method::PUT, "/api/settings/mqtt", Some(&admin), Some(internal))
        .await;
    assert_eq!(s, StatusCode::OK, "hôte facultatif en mode interne : {body}");
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/mqtt/broker/accounts/shelly-salon",
            Some(&admin),
            Some(json!({ "password": "secret-module" })),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    let content = std::fs::read_to_string(&passwd).unwrap();
    assert!(content.starts_with("smart-home-dashboard:$7$1000$"), "{content}");
    assert!(content.contains("\nshelly-salon:$7$1000$"), "{content}");
    assert!(!content.contains("secret-module"), "empreintes uniquement");
    assert!(!bridge.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&passwd).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640, "lisible par le groupe du conteneur Mosquitto");
    }

    let (s, body, _) = app
        .call(Method::GET, "/api/mqtt/broker/accounts", Some(&admin), None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body[0]["username"], "shelly-salon");
    assert!(body[0].get("password_hash").is_none(), "{body}");

    for (username, password) in [
        ("smart-home-dashboard", "assez long"),
        ("avec espace", "assez long"),
        ("module", "court"),
    ] {
        let (s, body, _) = app
            .call(
                Method::PUT,
                &format!("/api/mqtt/broker/accounts/{}", username.replace(' ', "%20")),
                Some(&admin),
                Some(json!({ "password": password })),
            )
            .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{username} : {body}");
    }
    let viewer = app.viewer().await;
    let (s, _, _) = app
        .call(Method::GET, "/api/mqtt/broker/accounts", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // Le tableau de bord joint le broker intégré avec son compte généré.
    let cfg = mqtt::effective_config(&app.state).await;
    assert_eq!(cfg.broker(), "mosquitto:1883");
    assert_eq!(cfg.username.as_deref(), Some("smart-home-dashboard"));
    assert!(cfg.readiness().is_ok(), "{:?}", cfg.readiness());
    let again = mqtt::effective_config(&app.state).await;
    assert_eq!(
        cfg.password.as_ref().map(|p| p.expose().to_string()),
        again.password.as_ref().map(|p| p.expose().to_string()),
        "mot de passe généré une seule fois"
    );

    // Mode mixte : pont vers le broker existant, hôte obligatoire.
    let without_host = mqtt_settings("mixed", "");
    let (s, _, _) = app
        .call(Method::PUT, "/api/settings/mqtt", Some(&admin), Some(without_host))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let mixed = mqtt_settings("mixed", "192.168.1.171");
    let (s, body, _) = app
        .call(Method::PUT, "/api/settings/mqtt", Some(&admin), Some(mixed))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    mqtt::broker::sync(&app.state).await.unwrap();
    let conf = std::fs::read_to_string(&bridge).unwrap();
    assert!(conf.contains("\naddress 192.168.1.171:1883\n"), "{conf}");
    assert!(conf.contains("\nremote_username ha-mqtt\nremote_password mot de:passe externe\n"));
    assert!(mqtt::desired_filters(&app.state).contains("$SYS/broker/connection/smart-home-dashboard-bridge/state"));
    assert_eq!(
        mqtt::effective_config(&app.state).await.bridge_state_topic.as_deref(),
        Some("$SYS/broker/connection/smart-home-dashboard-bridge/state")
    );

    // Suppression du compte, puis retour au mode externe.
    let (s, _, _) = app
        .call(
            Method::DELETE,
            "/api/mqtt/broker/accounts/shelly-salon",
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(!std::fs::read_to_string(&passwd).unwrap().contains("shelly-salon"));
    let (s, _, _) = app
        .call(
            Method::DELETE,
            "/api/mqtt/broker/accounts/shelly-salon",
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let external = mqtt_settings("external", "192.168.1.171");
    let (s, _, _) = app
        .call(Method::PUT, "/api/settings/mqtt", Some(&admin), Some(external))
        .await;
    assert_eq!(s, StatusCode::OK);
    mqtt::broker::sync(&app.state).await.unwrap();
    assert!(!passwd.exists() && !bridge.exists(), "broker arrêté en mode externe");
    assert_eq!(mqtt::effective_config(&app.state).await.broker(), "192.168.1.171:1883");
    let _ = std::fs::remove_dir_all(&dir);
}

#[sqlx::test(migrations = "./migrations")]
async fn mqtt_test_of_the_integrated_broker_requires_docker(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/mqtt/test",
            Some(&admin),
            Some(json!({ "internal": true })),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], false);
    assert!(
        body["message"].as_str().unwrap().contains("MQTT_BROKER_CONFIG_DIR"),
        "{body}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn initial_seed_is_applied_once(pool: PgPool) {
    let seed_path = concat!(env!("CARGO_MANIFEST_DIR"), "/seed/initial-setup.json");
    let app = setup_with(pool, &[("SEED_FILE", seed_path)]).await;
    seed::apply_if_needed(&app.state).await.unwrap();
    seed::apply_if_needed(&app.state).await.unwrap();
    let rooms: i64 = sqlx::query_scalar("SELECT count(*) FROM rooms")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    let bindings: Vec<String> = sqlx::query_scalar("SELECT topic FROM mqtt_bindings ORDER BY topic")
        .fetch_all(&app.state.db)
        .await
        .unwrap();
    let camera: String = sqlx::query_scalar("SELECT stream_url FROM cameras")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(rooms, 3);
    assert_eq!(
        bindings,
        vec!["ShellyHTG3/chambre/jumeaux", "ShellyHTG3/extérieur", "ShellyHTG3/salon"]
    );
    assert_eq!(camera, "rtsp://192.168.1.196:554/stream1");
    assert!(
        app.state
            .sensors
            .subscription_filters()
            .contains(&"ShellyHTG3/extérieur/#".to_string())
    );
    assert_eq!(app.state.settings.get().mqtt.discovery_filters, vec!["ShellyHTG3/#"]);
    let outdoor: String = sqlx::query_scalar("SELECT name FROM devices WHERE id = $1")
        .bind(app.state.settings.get().general.outdoor_device_id.unwrap())
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(outdoor, "Capteur extérieur");
}

#[sqlx::test(migrations = "./migrations")]
async fn discovered_sensors_are_added_in_one_click(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (s, _, _) = app.call(Method::GET, "/api/discovery", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body, _) = app.call(Method::GET, "/api/discovery", Some(&admin), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["auto_discovery"], true);
    assert!(body["scan_ends_at"].is_null());
    assert_eq!(body["devices"], json!([]));

    let filters = mqtt::desired_filters(&app.state);
    assert!(filters.contains("homeassistant/sensor/#"), "{filters:?}");
    assert!(filters.contains("shellies/+/sensor/+"));
    assert!(!filters.contains("#"));

    processor::process_message(
        &app.state,
        inbound(
            "homeassistant/sensor/0xa4c1/temperature/config",
            r#"{"state_topic":"zigbee2mqtt/bureau","device_class":"temperature","unit_of_measurement":"°C",
                "value_template":"{{ value_json.temperature }}","device":{"identifiers":["0xa4c1"],"name":"Bureau"}}"#,
            true,
        ),
    )
    .await;
    processor::process_message(
        &app.state,
        inbound("ShellyHTG3/garage/status/temperature:0", r#"{"id":0,"tC":12.5}"#, true),
    )
    .await;
    let (_, body, _) = app.call(Method::GET, "/api/discovery", Some(&admin), None).await;
    let devices = body["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 2, "{body}");
    let shelly = devices.iter().find(|d| d["source"] == "shelly").unwrap();
    let ha = devices.iter().find(|d| d["source"] == "home_assistant").unwrap();
    assert_eq!(shelly["configured"], false);
    assert_eq!(shelly["samples"][0]["value"], 12.5);
    let shelly_key = shelly["key"].as_str().unwrap().to_string();
    let ha_key = ha["key"].as_str().unwrap().to_string();

    let (s, room, _) = app
        .call(
            Method::POST,
            "/api/rooms",
            Some(&admin),
            Some(json!({"name": "Garage"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{room}");
    let (s, device, _) = app
        .call(
            Method::POST,
            &format!("/api/discovery/{shelly_key}/adopt"),
            Some(&admin),
            Some(json!({"name": "Capteur garage", "room_id": room["id"]})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{device}");
    assert_eq!(device["kind"], "sensor");
    assert_eq!(device["room_id"], room["id"]);
    let (_, bindings, _) = app
        .call(
            Method::GET,
            &format!("/api/devices/{}/bindings", device["id"].as_str().unwrap()),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(bindings[0]["topic"], "ShellyHTG3/garage");
    assert_eq!(bindings[0]["include_subtopics"], true);
    assert_eq!(bindings[0]["decoder"]["format"], "auto");
    assert!(mqtt::desired_filters(&app.state).contains("ShellyHTG3/garage/#"));

    // La mesure suivante est enregistrée par la nouvelle liaison.
    processor::process_message(
        &app.state,
        inbound("ShellyHTG3/garage/status/temperature:0", r#"{"id":0,"tC":12.7}"#, false),
    )
    .await;
    let (_, sensors, _) = app.call(Method::GET, "/api/sensors", Some(&admin), None).await;
    let garage = sensors
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["device_id"] == device["id"])
        .unwrap();
    let reading = garage["readings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "temperature")
        .unwrap();
    assert_eq!(reading["value"], 12.7, "{garage}");

    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/discovery/{shelly_key}/adopt"),
            Some(&admin),
            Some(json!({"name": "Doublon"})),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "déjà configuré");

    let (s, _, _) = app
        .call(
            Method::PUT,
            &format!("/api/discovery/{ha_key}/ignored"),
            Some(&admin),
            Some(json!({"ignored": true})),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, body, _) = app.call(Method::GET, "/api/discovery", Some(&admin), None).await;
    let ha = body["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["key"] == ha_key.as_str())
        .unwrap();
    assert_eq!(ha["ignored"], true);
    let ignored: i64 = sqlx::query_scalar("SELECT count(*) FROM discovery_ignored")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(ignored, 1, "mémorisé en base");

    let (s, _, _) = app
        .call(Method::POST, "/api/discovery/scan", Some(&admin), Some(json!({})))
        .await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "broker non connecté dans les tests");

    let (_, settings, _) = app.call(Method::GET, "/api/settings", Some(&admin), None).await;
    let mut mqtt_settings = settings["mqtt"].clone();
    mqtt_settings["ha_discovery_prefix"] = json!("ha/#");
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/mqtt",
            Some(&admin),
            Some(mqtt_settings.clone()),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    mqtt_settings["ha_discovery_prefix"] = json!("homeassistant");
    mqtt_settings["auto_discovery"] = json!(false);
    let (s, body, _) = app
        .call(Method::PUT, "/api/settings/mqtt", Some(&admin), Some(mqtt_settings))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert!(!mqtt::desired_filters(&app.state).contains("homeassistant/sensor/#"));
}

#[sqlx::test(migrations = "./migrations")]
async fn discovered_shelly_shutters_are_added_with_their_commands(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    processor::process_message(
        &app.state,
        inbound(
            "shellyshutter/cuisine/status/cover:0",
            r#"{"id":0,"source":"init","state":"stopped","apower":0.0,"pos_control":true,"current_pos":30}"#,
            false,
        ),
    )
    .await;
    let (_, body, _) = app.call(Method::GET, "/api/discovery", Some(&admin), None).await;
    let devices = body["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 1, "{body}");
    let found = &devices[0];
    assert_eq!(found["source"], "shelly");
    assert_eq!(found["configured"], false);
    assert_eq!(found["shutter"]["position"], 30.0);
    let key = found["key"].as_str().unwrap().to_string();

    let (s, device, _) = app
        .call(
            Method::POST,
            &format!("/api/discovery/{key}/adopt"),
            Some(&admin),
            Some(json!({"name": "Volet cuisine"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{device}");
    assert_eq!(device["kind"], "shutter");
    assert_eq!(device["capabilities"]["position"], true);
    assert_eq!(
        device["config"]["command_topic"],
        "shellyshutter/cuisine/command/cover:0"
    );
    assert!(mqtt::desired_filters(&app.state).contains("shellyshutter/cuisine/status/cover:0"));

    // Le retour d'état du module est interprété, puis les commandes partent au bon format.
    processor::process_message(
        &app.state,
        inbound(
            "shellyshutter/cuisine/status/cover:0",
            r#"{"id":0,"state":"closed","pos_control":true,"current_pos":0}"#,
            false,
        ),
    )
    .await;
    let (_, list, _) = app.call(Method::GET, "/api/shutters", Some(&admin), None).await;
    assert_eq!(list[0]["state"]["state"], "closed", "{list}");
    assert_eq!(list[0]["state"]["position"], 0.0);
    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;
    let uri = format!("/api/devices/{}/commands", device["id"].as_str().unwrap());
    let (s, cmd, _) = app
        .call(
            Method::POST,
            &uri,
            Some(&admin),
            Some(json!({"command": "set_position", "value": 75})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(
        app.publisher.published.lock().unwrap().as_slice(),
        &[(
            "shellyshutter/cuisine/command/cover:0".to_string(),
            "pos,75".to_string()
        )]
    );

    let (_, body, _) = app.call(Method::GET, "/api/discovery", Some(&admin), None).await;
    assert_eq!(body["devices"][0]["configured"], true);
    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/discovery/{key}/adopt"),
            Some(&admin),
            Some(json!({"name": "Doublon"})),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "déjà configuré");
}
