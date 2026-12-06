//! Climatiseurs pilotés par un module Faikin : état rapporté, relevés
//! historisés, réglages confirmés par le retour d'état ou refusés par le module.

use crate::common::*;

fn published(app: &TestApp) -> Vec<(String, Value)> {
    app.publisher
        .published
        .lock()
        .unwrap()
        .iter()
        .map(|(topic, payload)| {
            let value = if payload.is_empty() {
                Value::Null
            } else {
                serde_json::from_str(payload).unwrap()
            };
            (topic.clone(), value)
        })
        .collect()
}

#[sqlx::test(migrations = "./migrations")]
async fn faikin_units_report_and_are_commanded(pool: PgPool) {
    let mut app = setup(pool).await;
    let _writer = app.spawn_persister();
    let admin = app.admin().await;
    let viewer = app.viewer().await;

    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({"name": "Clim", "kind": "climate", "config": {"command_topic": "command/#"}})),
        )
        .await;
    assert_eq!(
        s,
        StatusCode::UNPROCESSABLE_ENTITY,
        "topic de commande avec joker : {body}"
    );
    let (s, ac, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({
                "name": "Clim salon", "kind": "climate",
                "config": {
                    "command_topic": "command/ClimSalon",
                    "state_topic": "state/ClimSalon/status",
                    "report_topic": "Faikin/ClimSalon",
                    "availability_topic": "state/ClimSalon",
                    "error_topic": "error/ClimSalon/control",
                    "min_command_interval_ms": 100
                }
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{ac}");
    let id = ac["id"].as_str().unwrap().to_string();
    let send_uri = format!("/api/devices/{id}/climate");
    let history_uri = format!("/api/devices/{id}/commands");
    let filters = mqtt::desired_filters(&app.state);
    for topic in [
        "state/ClimSalon/status",
        "Faikin/ClimSalon",
        "state/ClimSalon",
        "error/ClimSalon/control",
    ] {
        assert!(filters.contains(topic), "abonnement à {topic}");
    }

    let (s, list, _) = app.call(Method::GET, "/api/climates", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(list[0]["configured"], true);
    assert_eq!(list[0]["has_feedback"], true);
    assert!(list[0]["state"].is_null());

    // Commandes désactivées par défaut, puis réservées aux administrateurs.
    let (s, _, _) = app
        .call(Method::POST, &send_uri, Some(&admin), Some(json!({"power": true})))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;
    let (s, _, _) = app
        .call(Method::POST, &send_uri, Some(&viewer), Some(json!({"power": true})))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // Présence du module puis état complet.
    processor::process_message(&app.state, inbound("state/ClimSalon", r#"{"up":12}"#, true)).await;
    processor::process_message(
        &app.state,
        inbound(
            "state/ClimSalon/status",
            r#"{"online":true,"power":false,"mode":"H","temp":21,"fan":"A","home":19.5,"outside":3.0,"comp":0,"model":"FTXM25R"}"#,
            false,
        ),
    )
    .await;
    let (_, list, _) = app.call(Method::GET, "/api/climates", Some(&viewer), None).await;
    let state = &list[0]["state"];
    assert_eq!(state["module_online"], true);
    assert_eq!(state["power"], false);
    assert_eq!(state["mode"], "heat");
    assert_eq!(state["target_temperature"], 21.0);
    assert_eq!(state["fan"], "auto");
    assert_eq!(state["room_temperature"], 19.5);
    assert_eq!(state["model"], "FTXM25R");
    assert_eq!(list[0]["stale"], false);

    // Réglages invalides : rien n'est publié.
    let (s, body, _) = app.call(Method::POST, &send_uri, Some(&admin), Some(json!({}))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, body, _) = app
        .call(
            Method::POST,
            &send_uri,
            Some(&admin),
            Some(json!({"target_temperature": 40})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "hors plage : {body}");
    let (s, _, _) = app
        .call(Method::POST, &send_uri, Some(&admin), Some(json!({"powr": true})))
        .await;
    assert!(s.is_client_error(), "champ inconnu refusé");
    assert!(published(&app).is_empty());

    // Marche en froid à 24 °C (consigne ramenée au pas de 0,5 °C).
    let (s, cmd, _) = app
        .call(
            Method::POST,
            &send_uri,
            Some(&admin),
            Some(json!({"power": true, "mode": "cool", "target_temperature": 24.2})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(cmd["status"], "sent");
    assert_eq!(cmd["command"], "climate");
    assert_eq!(
        cmd["details"],
        json!({"power": true, "mode": "cool", "target_temperature": 24.0})
    );
    assert_eq!(
        published(&app),
        vec![
            (
                "command/ClimSalon".to_string(),
                json!({"power": true, "mode": "C", "temp": 24.0})
            ),
            ("command/ClimSalon/status".to_string(), Value::Null),
        ],
        "réglages puis demande d'état"
    );
    tokio::time::sleep(Duration::from_millis(150)).await;
    let (s, _, _) = app
        .call(
            Method::POST,
            &send_uri,
            Some(&admin),
            Some(json!({"power": true, "mode": "cool", "target_temperature": 24})),
        )
        .await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "commande identique en attente");
    let (_, list, _) = app.call(Method::GET, "/api/climates", Some(&viewer), None).await;
    assert_eq!(list[0]["pending_command"], cmd["id"]);

    // Un état partiel ne confirme pas ; l'état complet si.
    processor::process_message(
        &app.state,
        inbound("state/ClimSalon/status", r#"{"power":true,"mode":"H"}"#, false),
    )
    .await;
    let (_, history, _) = app.call(Method::GET, &history_uri, Some(&admin), None).await;
    assert_eq!(history[0]["status"], "sent");
    processor::process_message(
        &app.state,
        inbound(
            "state/ClimSalon/status",
            r#"{"online":true,"power":true,"mode":"C","temp":24,"fan":"A","home":19.6}"#,
            false,
        ),
    )
    .await;
    let (_, history, _) = app.call(Method::GET, &history_uri, Some(&admin), None).await;
    assert_eq!(history[0]["status"], "confirmed");
    assert!(history[0]["confirmed_at"].is_string());
    let (_, list, _) = app.call(Method::GET, "/api/climates", Some(&viewer), None).await;
    assert!(list[0]["pending_command"].is_null());
    assert_eq!(list[0]["state"]["mode"], "cool");
    assert_eq!(list[0]["last_command"]["id"], cmd["id"]);

    // Relevé périodique : moyenne de la minute écoulée.
    processor::process_message(
        &app.state,
        inbound(
            "Faikin/ClimSalon",
            r#"{"home":[19.8,20.0,20.2],"outside":[2.5,3,3.5],"power":1}"#,
            false,
        ),
    )
    .await;
    let (_, list, _) = app.call(Method::GET, "/api/climates", Some(&viewer), None).await;
    assert_eq!(list[0]["state"]["room_temperature"], 20.0);
    assert_eq!(list[0]["state"]["outside_temperature"], 3.0);

    // Réglage non pris en charge : la commande échoue.
    tokio::time::sleep(Duration::from_millis(150)).await;
    let (s, cmd, _) = app
        .call(
            Method::POST,
            &send_uri,
            Some(&admin),
            Some(json!({"swing_horizontal": true})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    processor::process_message(
        &app.state,
        inbound(
            "error/ClimSalon/control",
            r#"{"field":"swingh","error":"Setting cannot be controlled"}"#,
            false,
        ),
    )
    .await;
    let (_, history, _) = app.call(Method::GET, &history_uri, Some(&admin), None).await;
    assert_eq!(history[0]["id"], cmd["id"]);
    assert_eq!(history[0]["status"], "failed");
    assert!(
        history[0]["error"].as_str().unwrap().contains("non pris en charge"),
        "{}",
        history[0]
    );

    // Module déconnecté (dernière volonté retenue).
    processor::process_message(&app.state, inbound("state/ClimSalon", r#"{"up":false}"#, true)).await;
    let (_, list, _) = app.call(Method::GET, "/api/climates", Some(&viewer), None).await;
    assert_eq!(list[0]["state"]["module_online"], false);
    assert_eq!(list[0]["state"]["mode"], "cool", "dernier état conservé");

    // Relevés historisés sans liaison de capteur : pièce, extérieur et
    // compresseur au premier état, consigne une fois le climatiseur allumé.
    let state = app.state.clone();
    wait_until(|| state.persister.stats().persisted >= 4).await;
    let kinds: Vec<String> =
        sqlx::query_scalar("SELECT kind FROM measurements WHERE device_id = $1::uuid ORDER BY kind")
            .bind(&id)
            .fetch_all(&app.state.db)
            .await
            .unwrap();
    assert_eq!(
        kinds,
        [
            "compressor_frequency",
            "outdoor_temperature",
            "target_temperature",
            "temperature"
        ]
    );
    let (s, h, _) = app
        .call(
            Method::GET,
            &format!("/api/measurements/history?kind=temperature&range=24h&device_ids={id}"),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{h}");
    assert_eq!(h["series"][0]["points"][0]["avg"], 19.5);

    // Scénario : réglages validés selon le type d'équipement.
    let (s, rule, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Rafraîchir", "definition": {
                "trigger": {"type": "schedule", "at": "14:00"},
                "actions": [{"type": "climate_control", "device_id": id, "settings": {"power": true, "mode": "cool", "target_temperature": 25}}]
            }})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Invalide", "definition": {
                "trigger": {"type": "schedule", "at": "14:00"},
                "actions": [{"type": "climate_control", "device_id": id, "settings": {}}]
            }})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}
