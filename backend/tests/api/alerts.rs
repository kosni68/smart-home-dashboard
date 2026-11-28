//! Alertes, journal, règles de mesure, notifications push et Web Push, fumée, fenêtre ouverte.

use crate::common::*;

#[sqlx::test(migrations = "./migrations")]
async fn alerts_can_be_listed_and_acknowledged(pool: PgPool) {
    let app = setup(pool).await;
    let viewer = app.viewer().await;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO alerts (id, dedup_key, kind, severity, source, message, started_at, last_seen_at) VALUES ($1, 'k', 'mqtt_down', 'error', 'mqtt', 'Broker perdu', now(), now())",
    )
    .bind(id)
    .execute(&app.state.db)
    .await
    .unwrap();
    let (s, page, _) = app
        .call(Method::GET, "/api/alerts?status=active", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    let (s, ack, _) = app
        .call(Method::POST, &format!("/api/alerts/{id}/ack"), Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(ack["acknowledged_by"], "lecteur");
    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/alerts/{}/ack", Uuid::new_v4()),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn events_are_paginated_and_filtered(pool: PgPool) {
    let mut app = setup(pool).await;
    let token = app.spawn_persister();
    let admin = app.admin().await;
    for i in 0..3 {
        app.state
            .events
            .info(Category::Config, "test", format!("événement {i}"));
    }
    app.state.events.warn(Category::Mqtt, "test", "avertissement");
    let db = app.state.db.clone();
    for _ in 0..50 {
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE source = 'test'")
            .fetch_one(&db)
            .await
            .unwrap();
        if n >= 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (s, page, _) = app
        .call(Method::GET, "/api/events?category=config&limit=2", Some(&admin), None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    assert_eq!(page["has_more"], true);
    let (_, page, _) = app
        .call(
            Method::GET,
            "/api/events?min_severity=warning&search=avert",
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    let (s, _, _) = app
        .call(Method::GET, "/api/events?category=inconnue", Some(&admin), None)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    token.cancel();
}

#[sqlx::test(migrations = "./migrations")]
async fn measurement_alert_rules_and_daily_extremes(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let device = app
        .create_sensor(
            &admin,
            "maison/chambre",
            json!({"format": "number", "kind": "temperature"}),
        )
        .await;
    for (offset, value) in [(90, 18.4), (60, 21.9), (30, 19.0)] {
        sqlx::query(
            "INSERT INTO measurements (device_id, kind, ts, value, unit)
             VALUES ($1, 'temperature', now() - make_interval(secs => $2), $3, '°C')",
        )
        .bind(device)
        .bind(f64::from(offset))
        .bind(value)
        .execute(&app.state.db)
        .await
        .unwrap();
    }
    let (s, body, _) = app
        .call(
            Method::GET,
            &format!("/api/measurements/extremes?kind=temperature&period=24h&device_ids={device}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["items"][0]["min"], 18.4);
    assert_eq!(body["items"][0]["max"], 21.9);
    assert_eq!(body["items"][0]["count"], 3);
    let (s, _, _) = app
        .call(
            Method::GET,
            "/api/measurements/extremes?kind=temperature&period=1w",
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    let (s, rule, _) = app
        .call(
            Method::POST,
            "/api/alert-rules",
            Some(&admin),
            Some(
                json!({"name": "Batterie faible", "kind": "measurement_low", "measurement_kind": "battery",
                        "threshold": 20, "hysteresis": 5, "delay_seconds": 0}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");
    assert_eq!(rule["measurement_kind"], "battery");
    assert_eq!(rule["hysteresis"], 5.0);
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/alert-rules",
            Some(&admin),
            Some(json!({"name": "Incomplète", "kind": "measurement_high", "threshold": 70})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.to_string().contains("measurement_kind"), "{body}");
}

#[sqlx::test(migrations = "./migrations")]
async fn push_channel_is_validated_and_token_never_exposed(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let push = |server: &str| {
        json!({"ui_enabled": true, "ui_min_severity": "warning", "email_enabled": false,
               "push": {"enabled": true, "provider": "ntfy", "server_url": server, "topic": "maison", "min_severity": "warning"}})
    };
    // Adresse privée hors ALLOWED_NETWORKS (réseau Docker) : refusée.
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/notifications",
            Some(&admin),
            Some(push("http://172.18.0.5")),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("push.server_url"));
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/notifications",
            Some(&admin),
            Some(push("http://192.168.1.20:8080")),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");

    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/notifications/push-token",
            Some(&viewer),
            Some(json!({"token": "x"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/notifications/push-token",
            Some(&admin),
            Some(json!({"token": "tk_tres_secret"})),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, settings, _) = app.call(Method::GET, "/api/settings", Some(&admin), None).await;
    assert_eq!(settings["meta"]["push_token_set"], true);
    assert!(!settings.to_string().contains("tk_tres_secret"));

    // Brouillon incomplet : erreurs par champ, aucun envoi.
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/notifications/test",
            Some(&admin),
            Some(json!({"push": {"provider": "telegram"}})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.to_string().contains("push.chat_id"), "{body}");

    let (s, _, _) = app
        .call(Method::DELETE, "/api/notifications/push-token", Some(&admin), None)
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, settings, _) = app.call(Method::GET, "/api/settings", Some(&admin), None).await;
    assert_eq!(settings["meta"]["push_token_set"], false);
}

#[sqlx::test(migrations = "./migrations")]
async fn web_push_subscriptions_belong_to_their_account(pool: PgPool) {
    let app = setup(pool).await;
    let (s, _, _) = app.call(Method::GET, "/api/notifications/web-push", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let viewer = app.viewer().await;
    let admin = app.admin().await;

    let (s, info, _) = app
        .call(Method::GET, "/api/notifications/web-push", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{info}");
    let key = info["public_key"].as_str().unwrap().to_string();
    assert_eq!(key.len(), 87, "point P-256 non compressé en base64url");
    assert_eq!(info["enabled"], true);
    assert_eq!(info["subscriptions"], json!([]));
    let (_, again, _) = app
        .call(Method::GET, "/api/notifications/web-push", Some(&admin), None)
        .await;
    assert_eq!(again["public_key"], key, "clé VAPID unique et conservée");

    // Toute clé publique P-256 valide convient : on réutilise la clé VAPID.
    let subscription =
        |endpoint: &str| json!({"endpoint": endpoint, "keys": {"p256dh": key, "auth": "AAAAAAAAAAAAAAAAAAAAAA"}});
    let (s, created, _) = app
        .call(
            Method::POST,
            "/api/notifications/web-push/subscriptions",
            Some(&viewer),
            Some(subscription("https://fcm.googleapis.com/fcm/send/lecteur")),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{created}");
    let viewer_sub = created["id"].as_str().unwrap().to_string();

    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/notifications/web-push/subscriptions",
            Some(&viewer),
            Some(json!({"endpoint": "https://192.168.1.10/push", "keys": {"p256dh": "AAAA", "auth": "x"}})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let fields: Vec<&str> = body["error"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["field"].as_str().unwrap())
        .collect();
    assert_eq!(fields, ["endpoint", "keys.p256dh", "keys.auth"]);

    let (_, info, _) = app
        .call(Method::GET, "/api/notifications/web-push", Some(&admin), None)
        .await;
    assert_eq!(
        info["subscriptions"],
        json!([]),
        "chaque compte ne voit que ses appareils"
    );
    let (_, body, _) = app
        .call(Method::POST, "/api/notifications/web-push/test", Some(&admin), None)
        .await;
    assert_eq!(body["ok"], false);
    assert!(body["message"].as_str().unwrap().contains("Aucun appareil"), "{body}");

    let (s, created, _) = app
        .call(
            Method::POST,
            "/api/notifications/web-push/subscriptions",
            Some(&admin),
            Some(subscription("https://updates.push.services.mozilla.com/wpush/v2/admin")),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    let admin_sub = created["id"].as_str().unwrap().to_string();
    let (s, _, _) = app
        .call(
            Method::DELETE,
            &format!("/api/notifications/web-push/subscriptions/{admin_sub}"),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "pas de suppression chez un autre compte");

    // Le même navigateur connecté à un autre compte : l'abonnement le suit.
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/notifications/web-push/subscriptions",
            Some(&admin),
            Some(subscription("https://fcm.googleapis.com/fcm/send/lecteur")),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    let (_, info, _) = app
        .call(Method::GET, "/api/notifications/web-push", Some(&viewer), None)
        .await;
    assert_eq!(info["subscriptions"], json!([]));
    let (s, _, _) = app
        .call(
            Method::DELETE,
            &format!("/api/notifications/web-push/subscriptions/{viewer_sub}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, info, _) = app
        .call(Method::GET, "/api/notifications/web-push", Some(&admin), None)
        .await;
    assert_eq!(info["subscriptions"].as_array().unwrap().len(), 1);

    let (s, settings, _) = app.call(Method::GET, "/api/settings", Some(&admin), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(settings["notifications"]["web_push"]["min_severity"], "warning");
    assert_eq!(settings["meta"]["web_push_status"]["sent"], 0);
    let mut notifications = settings["notifications"].clone();
    notifications["web_push"] = json!({"enabled": false, "min_severity": "critical", "send_resolved": false});
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/notifications",
            Some(&admin),
            Some(notifications),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["web_push"]["min_severity"], "critical");
}

/// Candidats d'alarme de fumée d'après l'état courant des capteurs.
async fn smoke_alarms(app: &TestApp) -> Vec<alerts::Candidate> {
    let now = Utc::now();
    let snapshot = alerts::Snapshot {
        now,
        sensors: app.state.sensors.views(now),
        cameras: vec![],
        mqtt: app.state.mqtt.status(),
        storage: app.state.persister.stats(),
        gateway: app.state.cameras.gateway(),
        new_mqtt_drops: 0,
        active_keys: Default::default(),
        windows: Default::default(),
    };
    let rules = alerts::list_rules(&app.state.db).await.unwrap();
    alerts::evaluate(&rules, &snapshot)
        .into_iter()
        .filter(|c| c.kind == "smoke_alarm")
        .collect()
}

#[sqlx::test(migrations = "./migrations")]
async fn window_open_rule_is_installed_and_validated(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    // Règle installée par la migration, active d'office, avec rappel.
    let (_, rules, _) = app.call(Method::GET, "/api/alert-rules", Some(&admin), None).await;
    let rule = rules
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "window_open")
        .expect("règle de fenêtre ouverte par défaut");
    assert_eq!(rule["enabled"], true);
    assert_eq!(rule["threshold"], 1.0);
    assert_eq!(rule["renotify_after_seconds"], 600);

    let input = |threshold: f64| json!({"name": "Chambre aérée", "kind": "window_open", "threshold": threshold, "renotify_after_seconds": 900});
    let (s, body, _) = app
        .call(Method::POST, "/api/alert-rules", Some(&admin), Some(input(0.6)))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    let (s, body, _) = app
        .call(Method::POST, "/api/alert-rules", Some(&admin), Some(input(10.0)))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["fields"][0]["field"], "threshold");

    // Utilisable comme déclencheur de scénario.
    let (_, valid, _) = app
        .call(
            Method::POST,
            "/api/automations/validate",
            Some(&admin),
            Some(json!({"name": "Fenêtre", "definition": {
                "trigger": {"type": "alert", "kind": "window_open"},
                "actions": [{"type": "log_event", "message": "Fenêtre ouverte"}]
            }})),
        )
        .await;
    assert_eq!(valid["valid"], true, "{valid}");
}

#[sqlx::test(migrations = "./migrations")]
async fn shelly_smoke_detectors_are_added_and_raise_alarms(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    // Règle installée par la migration, active d'office.
    let (_, rules, _) = app.call(Method::GET, "/api/alert-rules", Some(&admin), None).await;
    let rule = rules
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "smoke_alarm")
        .expect("règle d'alarme de fumée par défaut");
    assert_eq!(rule["enabled"], true);
    assert_eq!(rule["severity"], "critical");
    assert_eq!(rule["delay_seconds"], 0);

    // Réveil périodique du détecteur : statut complet.
    processor::process_message(
        &app.state,
        inbound(
            "detecteurs/cuisine/events/rpc",
            r#"{"src":"shellyplussmoke-441793cc9d30","method":"NotifyFullStatus","params":{
                "smoke:0":{"id":0,"alarm":false,"mute":false},
                "devicepower:0":{"id":0,"battery":{"V":2.98,"percent":93},"external":{"present":false}},
                "sys":{"wakeup_period":86400}}}"#,
            false,
        ),
    )
    .await;
    let (_, body, _) = app.call(Method::GET, "/api/discovery", Some(&admin), None).await;
    let found = &body["devices"][0];
    assert_eq!(found["bindings"][0]["kinds"], json!(["battery", "smoke"]), "{body}");
    let key = found["key"].as_str().unwrap().to_string();
    let (s, device, _) = app
        .call(
            Method::POST,
            &format!("/api/discovery/{key}/adopt"),
            Some(&admin),
            Some(json!({"name": "Détecteur cuisine"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{device}");
    let device_id = device["id"].as_str().unwrap().to_string();
    let (_, bindings, _) = app
        .call(
            Method::GET,
            &format!("/api/devices/{device_id}/bindings"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(bindings[0]["topic"], "detecteurs/cuisine");
    assert_eq!(bindings[0]["stale_after_seconds"], 95_040, "un réveil par jour");
    assert_eq!(bindings[0]["offline_after_seconds"], 181_440);
    assert!(smoke_alarms(&app).await.is_empty());

    // Alarme : notification immédiate du module, alertes réévaluées sans attendre.
    processor::process_message(
        &app.state,
        inbound(
            "detecteurs/cuisine/events/rpc",
            r#"{"method":"NotifyStatus","params":{"smoke:0":{"id":0,"alarm":true}}}"#,
            false,
        ),
    )
    .await;
    tokio::time::timeout(Duration::from_secs(1), app.state.alert_check.notified())
        .await
        .expect("évaluation immédiate des alertes demandée");
    let (_, sensors, _) = app.call(Method::GET, "/api/sensors", Some(&admin), None).await;
    let detector = sensors
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["device_id"] == device_id.as_str())
        .unwrap();
    let smoke = detector["readings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "smoke")
        .unwrap();
    assert_eq!(smoke["value"], 1.0, "{detector}");
    assert_eq!(smoke["label"], "Fumée");
    let alarms = smoke_alarms(&app).await;
    assert_eq!(alarms.len(), 1);
    assert_eq!(alarms[0].message, "Fumée détectée — « Détecteur cuisine »");
    assert_eq!(alarms[0].severity, "critical");

    // Fin de l'alarme, rapportée par le statut générique.
    processor::process_message(
        &app.state,
        inbound(
            "detecteurs/cuisine/status/smoke:0",
            r#"{"id":0,"alarm":false,"mute":false}"#,
            false,
        ),
    )
    .await;
    assert!(smoke_alarms(&app).await.is_empty());
}
