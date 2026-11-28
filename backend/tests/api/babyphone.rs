//! Babyphone : masquage, réglages, armement, enregistrement manuel, caméra Shelly par RPC MQTT.

use crate::common::*;

#[sqlx::test(migrations = "./migrations")]
async fn babyphone_can_be_hidden_configured_and_armed(pool: PgPool) {
    let mut app = setup(pool.clone()).await;
    let _writer = app.spawn_persister();
    let admin = app.admin().await;
    let viewer = app.viewer().await;

    // Masqué par défaut : visible des lecteurs comme tel, sans journal ni armement.
    let (s, state, _) = app.call(Method::GET, "/api/babyphone", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK, "{state}");
    assert_eq!(state["enabled"], false);
    assert_eq!(state["journal"], json!([]));
    let (_, settings, _) = app.call(Method::GET, "/api/settings", Some(&viewer), None).await;
    assert_eq!(settings["babyphone"]["enabled"], false);
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/babyphone/armed",
            Some(&viewer),
            Some(json!({"armed": true})),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "module masqué");
    let (s, _, _) = app
        .call(Method::PUT, "/api/babyphone/armed", None, Some(json!({"armed": true})))
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // Réglages : administrateurs uniquement, références et bornes vérifiées.
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&viewer),
            Some(json!({"enabled": true})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&admin),
            Some(json!({"enabled": true, "camera_id": Uuid::new_v4()})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["fields"][0]["field"], "camera_id");
    let (s, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(json!({"name": "Chambre", "stream_url": "rtsp://192.168.1.196:554/stream1"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{cam}");
    let mut babyphone = json!({
        "enabled": true,
        "name": "Chambre des jumeaux",
        "camera_id": cam["id"],
        "monitoring": "manual",
        "sound_threshold_db": 3,
    });
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&admin),
            Some(babyphone.clone()),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["fields"][0]["field"], "sound_threshold_db");
    babyphone["sound_threshold_db"] = json!(-45);
    let (s, saved, _) = app
        .call(Method::PUT, "/api/settings/babyphone", Some(&admin), Some(babyphone))
        .await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    assert_eq!(saved["sound_trigger_seconds"], 3, "valeurs par défaut complétées");

    // Armement manuel par un lecteur connecté, conservé au redémarrage et journalisé.
    let (_, state, _) = app.call(Method::GET, "/api/babyphone", Some(&viewer), None).await;
    assert_eq!(state["enabled"], true);
    assert_eq!(state["monitoring_active"], false, "désarmé");
    let (s, state, _) = app
        .call(
            Method::PUT,
            "/api/babyphone/armed",
            Some(&viewer),
            Some(json!({"armed": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{state}");
    assert_eq!(state["arm"]["armed"], true);
    assert_eq!(state["arm"]["changed_by"], "user:lecteur");
    assert_eq!(state["monitoring_active"], true);
    let reloaded = smart_home::babyphone::BabyphoneService::load(&pool).await.unwrap();
    assert!(reloaded.arm_state().armed, "armement conservé au redémarrage");
    let mut journal = Value::Null;
    for _ in 0..50 {
        journal = app.call(Method::GET, "/api/babyphone", Some(&viewer), None).await.1["journal"].clone();
        if journal.as_array().is_some_and(|j| !j.is_empty()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        journal[0]["message"], "Chambre des jumeaux : surveillance armée",
        "{journal}"
    );

    // Masqué de nouveau : plus de surveillance ni d'armement, l'état est conservé.
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&admin),
            Some(json!({"enabled": false})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (_, state, _) = app.call(Method::GET, "/api/babyphone", Some(&viewer), None).await;
    assert_eq!(state["enabled"], false);
    assert_eq!(state["monitoring_active"], false);
    assert_eq!(state["arm"]["armed"], true);
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/babyphone/armed",
            Some(&viewer),
            Some(json!({"armed": false})),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn babyphone_manual_recording_is_open_to_signed_in_accounts(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let record = |cookie: Option<&str>, method: Method| {
        let body = (method == Method::POST).then(|| json!({"seconds": 300}));
        let cookie = cookie.map(str::to_string);
        let app = &app;
        async move { app.call(method, "/api/babyphone/record", cookie.as_deref(), body).await }
    };

    let (s, _, _) = record(None, Method::POST).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, body, _) = record(Some(&viewer), Method::POST).await;
    assert_eq!(s, StatusCode::CONFLICT, "module masqué : {body}");

    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&admin),
            Some(json!({"enabled": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, body, _) = record(Some(&viewer), Method::POST).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(
        body["error"]["message"].as_str().unwrap().contains("aucune caméra"),
        "{body}"
    );

    let (_, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(json!({"name": "Chambre", "stream_url": "rtsp://192.168.1.196:554/stream1"})),
        )
        .await;
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&admin),
            Some(json!({"enabled": true, "camera_id": cam["id"]})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, body, _) = record(Some(&viewer), Method::POST).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(
        body["error"]["message"].as_str().unwrap().contains("désactivé"),
        "enregistrement désactivé par défaut : {body}"
    );

    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/cameras",
            Some(&admin),
            Some(
                json!({"layout": "auto", "max_simultaneous_streams": 4, "recording_enabled": true,
                        "recording_retention_days": 7, "recording_default_seconds": 60}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    // Un lecteur atteint la caméra de la chambre (refusé depuis la page Caméras).
    let (s, _, _) = record(Some(&viewer), Method::POST).await;
    assert_eq!(
        s,
        StatusCode::SERVICE_UNAVAILABLE,
        "passerelle vidéo désactivée dans les tests"
    );
    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/cameras/{}/record", cam["id"].as_str().unwrap()),
            Some(&viewer),
            Some(json!({})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body, _) = record(Some(&viewer), Method::DELETE).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("aucun enregistrement en cours"),
        "{body}"
    );
    let (s, _, _) = record(None, Method::DELETE).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

/// Caméra Shelly simulée pendant `call` : répond à chaque requête RPC publiée
/// (`Camera.GetConfig`, `Camera.SetConfig` qui fusionne la configuration
/// reçue) jusqu'à la fin de l'appel, puis renvoie son résultat et les requêtes
/// traitées. Aucun délai propre : sur une CI lente, l'appel peut mettre
/// plusieurs secondes à publier, et seul le délai RPC du serveur borne
/// l'attente d'une réponse.
async fn with_fake_shelly_camera<T>(
    app: &TestApp,
    config: &mut Value,
    call: impl Future<Output = T>,
) -> (T, Vec<(String, Value)>) {
    // Relevé avant le premier poll de l'appel : aucune requête ne peut précéder.
    let start = app.publisher.published.lock().unwrap().len();
    let mut handled = Vec::new();
    let mut call = std::pin::pin!(call);
    loop {
        loop {
            let next = app
                .publisher
                .published
                .lock()
                .unwrap()
                .get(start + handled.len())
                .cloned();
            let Some((topic, payload)) = next else {
                break;
            };
            let request: Value = serde_json::from_str(&payload).unwrap();
            let result = match request["method"].as_str().unwrap() {
                "Camera.GetConfig" => config.clone(),
                "Camera.SetConfig" => {
                    for (key, value) in request["params"]["config"].as_object().unwrap() {
                        config[key] = value.clone();
                    }
                    json!({"restart_required": false})
                }
                other => panic!("méthode inattendue : {other}"),
            };
            let reply =
                json!({"id": request["id"], "src": "shellycamera-a0b1c2", "dst": request["src"], "result": result});
            processor::process_message(
                &app.state,
                inbound(
                    &format!("{}/rpc", request["src"].as_str().unwrap()),
                    &reply.to_string(),
                    false,
                ),
            )
            .await;
            handled.push((topic, request));
        }
        tokio::select! {
            output = &mut call => return (output, handled),
            () = tokio::time::sleep(Duration::from_millis(10)) => {}
        }
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn babyphone_shelly_camera_is_tuned_over_mqtt_rpc(pool: PgPool) {
    let mut app = setup(pool).await;
    let _writer = app.spawn_persister();
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    assert!(mqtt::desired_filters(&app.state).contains("smart-home-dashboard-rpc/rpc"));
    let uri = "/api/babyphone/camera-settings";

    // Sans préfixe : rien n'est envoyé ; réglages réservés aux administrateurs.
    let (s, body, _) = app.call(Method::GET, uri, Some(&admin), None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let (s, _, _) = app.call(Method::GET, uri, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&admin),
            Some(json!({"camera_mqtt_prefix": "cameras/#"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["fields"][0]["field"], "camera_mqtt_prefix");
    let (s, saved, _) = app
        .call(
            Method::PUT,
            "/api/settings/babyphone",
            Some(&admin),
            Some(json!({"camera_mqtt_prefix": "cameras/chambre"})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    assert!(app.publisher.published.lock().unwrap().is_empty());

    // Lecture : `Camera.GetConfig` sur `<préfixe>/rpc`, réponse sur le topic RPC du tableau de bord.
    let mut camera = json!({
        "id": 0,
        "motion": {"sensitivity": "medium", "recording": {"enable": true}},
        "night_vision": {"mode": "auto", "ir_leds": true, "light_threshold": 50, "sensitivity": 50}
    });
    let ((s, body, _), requests) =
        with_fake_shelly_camera(&app, &mut camera, app.call(Method::GET, uri, Some(&admin), None)).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert_eq!(requests[0].0, "cameras/chambre/rpc");
    assert_eq!(requests[0].1["method"], "Camera.GetConfig");
    assert_eq!(requests[0].1["params"], json!({"id": 0}));
    assert_eq!(
        body["settings"],
        json!({"night_vision_mode": "auto", "ir_leds": true, "light_threshold": 50, "day_night_sensitivity": 50, "motion_sensitivity": "medium"})
    );
    assert_eq!(body["unsupported"], json!([]));
    assert_eq!(app.state.rpc.pending(), 0);

    // Écriture : soumise à l'autorisation des commandes, bornes vérifiées avant tout envoi.
    let changes = json!({"ir_leds": false, "light_threshold": 50, "motion_sensitivity": "high"});
    let (s, _, _) = app.call(Method::PUT, uri, Some(&admin), Some(changes.clone())).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/security",
            Some(&admin),
            Some(json!({"device_commands_enabled": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let sent = app.publisher.published.lock().unwrap().len();
    let (s, body, _) = app
        .call(Method::PUT, uri, Some(&admin), Some(json!({"light_threshold": 150})))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(app.publisher.published.lock().unwrap().len(), sent);

    // Lecture, écriture des objets complets (autres champs conservés), relecture.
    let ((s, body, _), requests) = with_fake_shelly_camera(
        &app,
        &mut camera,
        app.call(Method::PUT, uri, Some(&admin), Some(changes)),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let methods: Vec<&str> = requests.iter().map(|(_, r)| r["method"].as_str().unwrap()).collect();
    assert_eq!(methods, ["Camera.GetConfig", "Camera.SetConfig", "Camera.GetConfig"]);
    assert_eq!(
        requests[1].1["params"],
        json!({"id": 0, "config": {
            "night_vision": {"mode": "auto", "ir_leds": false, "light_threshold": 50, "sensitivity": 50},
            "motion": {"sensitivity": "high", "recording": {"enable": true}}
        }})
    );
    assert_eq!(body["settings"]["ir_leds"], false);
    assert_eq!(body["settings"]["motion_sensitivity"], "high");
    assert_eq!(body["restart_required"], false);

    let is_tuning = |e: &Value| {
        e["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("Réglages de la caméra Shelly"))
    };
    let mut events = Value::Null;
    for _ in 0..50 {
        events = app
            .call(Method::GET, "/api/events?category=config", Some(&admin), None)
            .await
            .1;
        if events["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(is_tuning))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let event = events["items"]
        .as_array()
        .and_then(|items| items.iter().find(|e| is_tuning(e)))
        .unwrap_or_else(|| panic!("{events}"));
    assert_eq!(event["source"], "user:admin");
    assert_eq!(
        event["message"],
        "Réglages de la caméra Shelly « cameras/chambre » modifiés : LED infrarouges éteintes, sensibilité du mouvement élevée"
    );
}
