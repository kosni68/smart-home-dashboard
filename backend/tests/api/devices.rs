//! Volets, prises, porte de garage et portail, plans de la maison, personnalisation par appareil.

use crate::common::*;

#[sqlx::test(migrations = "./migrations")]
async fn shutter_commands_are_protected_and_confirmed(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (s, shutter, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({
                "name": "Volet salon", "kind": "shutter",
                "capabilities": {"open": true, "close": true, "stop": true},
                "config": {
                    "command_topic": "test/volet/set",
                    "payloads": {"open": "OPEN", "close": "CLOSE", "stop": "STOP"},
                    "state_topic": "test/volet/state", "state_format": "text",
                    "state_values": {"opening": ["opening"], "closing": ["closing"], "open": ["open"], "closed": ["closed"], "stopped": ["stopped"]},
                    "min_command_interval_ms": 5000
                }
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{shutter}");
    let id = shutter["id"].as_str().unwrap();
    let uri = format!("/api/devices/{id}/commands");

    let (s, _, _) = app
        .call(Method::POST, &uri, Some(&viewer), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "commande refusée aux lecteurs");
    let (s, body, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "commandes désactivées par défaut : {body}");
    assert!(app.publisher.published.lock().unwrap().is_empty());

    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;
    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(cmd["status"], "sent", "envoyée mais pas encore confirmée");
    assert_eq!(
        app.publisher.published.lock().unwrap().as_slice(),
        &[("test/volet/set".to_string(), "OPEN".to_string())]
    );

    let (s, _, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "close"})))
        .await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "anti-rebond");
    let (s, _, _) = app
        .call(
            Method::POST,
            &uri,
            Some(&admin),
            Some(json!({"command": "set_position", "value": 50})),
        )
        .await;
    assert!(
        s == StatusCode::CONFLICT || s == StatusCode::TOO_MANY_REQUESTS,
        "position non supportée"
    );

    // L'état réel n'est pris en compte qu'au retour d'état.
    let (_, list, _) = app.call(Method::GET, "/api/shutters", Some(&admin), None).await;
    assert!(list[0]["state"].is_null());
    processor::process_message(&app.state, inbound("test/volet/state", "opening", false)).await;
    let (_, history, _) = app.call(Method::GET, &uri, Some(&admin), None).await;
    assert_eq!(history[0]["status"], "confirmed");
    let (_, list, _) = app.call(Method::GET, "/api/shutters", Some(&admin), None).await;
    assert_eq!(list[0]["state"]["state"], "opening");
}

/// Volet Shelly 2.5 piloté en HTTP (module simulé) : interrogation du module,
/// relevé de l'état, commandes confirmées, adresse redonnée à un autre volet,
/// module retrouvé par sa MAC à sa nouvelle adresse.
#[sqlx::test(migrations = "./migrations")]
async fn shelly_http_shutter_is_polled_commanded_and_followed(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    // Relevés forcés : tous les volets sont dus.
    let poll_all = || {
        app.state
            .devices
            .poll_shelly_http(&app.state, std::time::Instant::now() + Duration::from_secs(3600))
    };
    let pause = || tokio::time::sleep(Duration::from_millis(250));

    // « Interroger le module » : lecture seule, réseaux autorisés, administrateurs.
    let (s, probe, _) = app
        .call(
            Method::POST,
            "/api/shelly/probe",
            Some(&admin),
            Some(json!({"host": "192.168.1.50"})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{probe}");
    assert_eq!(probe["model"], "SHSW-25");
    assert_eq!(probe["mac"], "8CAAB5617FA0");
    assert_eq!(probe["rollers"][0]["calibrated"], true);
    assert_eq!(probe["problems"], json!([]));
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/shelly/probe",
            Some(&admin),
            Some(json!({"host": "10.0.0.5"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "réseau non autorisé : {body}");
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/shelly/probe",
            Some(&admin),
            Some(json!({"host": "192.168.1.99"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "aucun module : {body}");
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/shelly/probe",
            Some(&viewer),
            Some(json!({"host": "192.168.1.50"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert!(
        !app.shelly.take_requests().iter().any(|r| r.contains("/roller/")),
        "l'interrogation ne commande rien"
    );

    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({"name": "Volet invalide", "kind": "shutter",
                "config": {"transport": "shelly_http", "shelly": {"host": "http://192.168.1.50", "mac": "zz"}}})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let (s, shutter, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({
                "name": "Volet bureau", "kind": "shutter",
                "capabilities": {"open": true, "close": true, "stop": true, "position": true},
                "config": {
                    "transport": "shelly_http",
                    "shelly": {"host": "192.168.1.50", "mac": "8c:aa:b5:61:7f:a0"},
                    "min_command_interval_ms": 200
                }
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{shutter}");
    let id = shutter["id"].as_str().unwrap().to_string();
    let uri = format!("/api/devices/{id}/commands");
    let (_, list, _) = app.call(Method::GET, "/api/shutters", Some(&admin), None).await;
    assert_eq!(list[0]["transport"], "shelly_http");
    assert_eq!(list[0]["configured"], true);
    assert_eq!(list[0]["has_feedback"], true);
    assert_eq!(list[0]["missing"], json!([]));
    assert!(list[0]["state"].is_null());

    // Relevé de l'état.
    poll_all().await;
    assert_eq!(app.shelly.take_requests(), ["192.168.1.50:80/status"]);
    let (_, list, _) = app.call(Method::GET, "/api/shutters", Some(&admin), None).await;
    assert_eq!(list[0]["state"]["state"], "open", "{list}");
    assert_eq!(list[0]["state"]["position"], 100.0);
    assert_eq!(list[0]["connection"]["reachable"], true);
    assert_eq!(list[0]["connection"]["address"], "192.168.1.50");

    // Positionnement : MAC vérifiée avant l'envoi, confirmation au relevé
    // qui rapporte la position atteinte.
    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;
    let (s, cmd, _) = app
        .call(
            Method::POST,
            &uri,
            Some(&admin),
            Some(json!({"command": "set_position", "value": 30})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(
        cmd["status"], "sent",
        "course en cours : position visée annoncée, pas atteinte"
    );
    assert_eq!(
        app.shelly.take_requests(),
        [
            "192.168.1.50:80/shelly",
            "192.168.1.50:80/roller/0?go=to_pos&roller_pos=30"
        ]
    );
    poll_all().await;
    let (_, history, _) = app.call(Method::GET, &uri, Some(&admin), None).await;
    assert_eq!(history[0]["status"], "sent", "toujours en course : {history}");
    let (_, list, _) = app.call(Method::GET, "/api/shutters", Some(&admin), None).await;
    assert_eq!(list[0]["state"]["state"], "closing");
    app.shelly.finish_move();
    poll_all().await;
    let (_, history, _) = app.call(Method::GET, &uri, Some(&admin), None).await;
    assert_eq!(history[0]["status"], "confirmed", "{history}");
    let (_, list, _) = app.call(Method::GET, "/api/shutters", Some(&admin), None).await;
    assert_eq!(list[0]["state"]["state"], "stopped");
    assert_eq!(list[0]["state"]["position"], 30.0);

    // Fermeture : la réponse du module (course en cours) confirme aussitôt.
    pause().await;
    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "close"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(cmd["status"], "confirmed", "{cmd}");
    app.shelly.finish_move();

    // Le module change d'adresse et un autre volet prend l'ancienne : aucune
    // commande ne part vers l'autre volet.
    {
        let mut sim = app.shelly.inner.lock().unwrap();
        sim.addr = "192.168.1.77:80".parse().unwrap();
        sim.others
            .insert("192.168.1.50:80".parse().unwrap(), "8CAAB55D6220".into());
    }
    app.shelly.take_requests();
    pause().await;
    let (s, body, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert!(
        body["error"]["message"].as_str().unwrap().contains("autre module"),
        "{body}"
    );
    assert_eq!(
        app.shelly.take_requests(),
        ["192.168.1.50:80/shelly"],
        "rien d'autre envoyé"
    );
    let (_, history, _) = app.call(Method::GET, &uri, Some(&admin), None).await;
    assert_eq!(history[0]["status"], "failed");

    // Deux relevés en échec, puis recherche par la MAC : la nouvelle adresse
    // remplace l'ancienne dans la configuration.
    poll_all().await;
    poll_all().await;
    let (_, device, _) = app
        .call(Method::GET, &format!("/api/devices/{id}"), Some(&admin), None)
        .await;
    assert_eq!(device["config"]["shelly"]["host"], "192.168.1.77", "{device}");
    let (_, list, _) = app.call(Method::GET, "/api/shutters", Some(&admin), None).await;
    assert_eq!(list[0]["connection"]["address"], "192.168.1.77");
    assert_eq!(list[0]["connection"]["reachable"], true);
    assert_eq!(list[0]["state"]["state"], "closed");
    app.shelly.take_requests();
    pause().await;
    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(
        app.shelly.take_requests(),
        ["192.168.1.77:80/shelly", "192.168.1.77:80/roller/0?go=open"]
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn shutter_group_commands_report_each_shutter(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let mut ids = Vec::new();
    for (name, topic, stop) in [
        ("Volet bureau", "test/bureau/set", true),
        ("Volet cuisine", "test/cuisine/set", false),
        ("Volet salon", "test/salon/set", true),
    ] {
        let (s, device, _) = app
            .call(
                Method::POST,
                "/api/devices",
                Some(&admin),
                Some(json!({
                    "name": name, "kind": "shutter", "enabled": name != "Volet salon",
                    "capabilities": {"open": true, "close": true, "stop": stop, "position": true},
                    "config": {
                        "command_topic": topic,
                        "payloads": {"open": "OPEN", "close": "CLOSE", "stop": "STOP", "position": "pos,{{position}}"}
                    }
                })),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{device}");
        ids.push(device["id"].as_str().unwrap().to_string());
    }

    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/shutters/commands",
            Some(&viewer),
            Some(json!({"command": "stop"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "commande groupée refusée aux lecteurs");
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/shutters/commands",
            Some(&admin),
            Some(json!({"command": "stop"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "commandes désactivées par défaut");
    assert!(app.publisher.published.lock().unwrap().is_empty());

    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;

    // Tous les volets activés : le refus de l'un n'empêche pas les autres envois.
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/shutters/commands",
            Some(&admin),
            Some(json!({"command": "stop"})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{body}");
    let results = body["results"].as_array().unwrap();
    assert_eq!(results.len(), 2, "volet désactivé exclu : {body}");
    assert_eq!(results[0]["name"], "Volet bureau");
    assert_eq!(results[0]["record"]["status"], "unconfirmable");
    assert!(results[0]["error"].is_null());
    assert_eq!(results[1]["name"], "Volet cuisine");
    assert!(results[1]["record"].is_null());
    assert!(results[1]["error"].as_str().unwrap().contains("capacité"), "{body}");
    assert_eq!(
        app.publisher.published.lock().unwrap().as_slice(),
        &[("test/bureau/set".to_string(), "STOP".to_string())]
    );

    // Sélection explicite : positionnement des seuls volets désignés.
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/shutters/commands",
            Some(&admin),
            Some(json!({"command": "set_position", "value": 40, "device_ids": [ids[1]]})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["results"][0]["record"]["value"], 40.0);
    assert_eq!(
        app.publisher.published.lock().unwrap().last().unwrap(),
        &("test/cuisine/set".to_string(), "pos,40".to_string())
    );

    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/shutters/commands",
            Some(&admin),
            Some(json!({"command": "open", "device_ids": [Uuid::new_v4()]})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "volet inconnu : {body}");
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/shutters/commands",
            Some(&admin),
            Some(json!({"command": "on"})),
        )
        .await;
    assert!(s.is_client_error(), "commande de prise refusée");
}

#[sqlx::test(migrations = "./migrations")]
async fn switches_are_commanded_and_confirmed(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({"name": "Prise", "kind": "switch", "config": {"command_topic": "prise/#"}})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, plug, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({
                "name": "Prise lave-linge", "kind": "switch",
                "config": {
                    "command_topic": "cmnd/lavelinge/POWER", "payload_on": "ON", "payload_off": "OFF",
                    "state_topic": "stat/lavelinge/POWER", "state_format": "text",
                    "state_on": ["ON"], "state_off": ["OFF"], "min_command_interval_ms": 100
                }
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{plug}");
    let id = plug["id"].as_str().unwrap();
    let uri = format!("/api/devices/{id}/commands");
    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;

    let (_, list, _) = app.call(Method::GET, "/api/switches", Some(&admin), None).await;
    assert_eq!(list[0]["configured"], true);
    assert!(list[0]["state"].is_null());
    let (s, body, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "toggle"})))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "bascule impossible sans état connu : {body}");
    let (s, _, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "commande de volet refusée");

    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "on"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(cmd["status"], "sent");
    processor::process_message(&app.state, inbound("stat/lavelinge/POWER", "ON", false)).await;
    let (_, history, _) = app.call(Method::GET, &uri, Some(&admin), None).await;
    assert_eq!(history[0]["status"], "confirmed");
    assert_eq!(history[0]["command"], "on");
    let (_, list, _) = app.call(Method::GET, "/api/switches", Some(&admin), None).await;
    assert_eq!(list[0]["state"]["on"], true);

    tokio::time::sleep(Duration::from_millis(150)).await;
    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "toggle"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(cmd["command"], "off", "bascule résolue d'après l'état rapporté");
    assert_eq!(
        app.publisher.published.lock().unwrap().as_slice(),
        &[
            ("cmnd/lavelinge/POWER".to_string(), "ON".to_string()),
            ("cmnd/lavelinge/POWER".to_string(), "OFF".to_string())
        ]
    );

    // Scénario : commande de prise validée selon le type d'équipement.
    let (s, rule, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Couper", "definition": {
                "trigger": {"type": "schedule", "at": "23:00"},
                "actions": [{"type": "device_command", "device_id": id, "command": "off"}]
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
                "trigger": {"type": "schedule", "at": "23:00"},
                "actions": [{"type": "device_command", "device_id": id, "command": "close"}]
            }})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}

#[sqlx::test(migrations = "./migrations")]
async fn garage_doors_and_gates_never_move_the_wrong_way(pool: PgPool) {
    let mut app = setup(pool).await;
    let token = app.spawn_persister();
    let admin = app.admin().await;
    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;

    // Porte de garage : relais en impulsion, contact de fin de course « fermé ».
    let (s, garage, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({
                "name": "Porte du garage", "kind": "garage_door",
                "config": {
                    "command_topic": "garage/rpc", "payloads": {"pulse": "PULSE"},
                    "state_topic": "garage/status/input:0", "state_path": "state",
                    "state_values": {"closed": ["true"], "open": ["false"]},
                    "min_command_interval_ms": 500
                }
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{garage}");
    let id = garage["id"].as_str().unwrap().to_string();
    let uri = format!("/api/devices/{id}/commands");
    let (_, list, _) = app.call(Method::GET, "/api/gates", Some(&admin), None).await;
    assert_eq!(list[0]["kind"], "garage_door");
    assert_eq!(list[0]["control"], "pulse");
    assert_eq!(list[0]["configured"], true);
    assert!(list[0]["state"].is_null());

    // État inconnu : sens incertain, seule l'impulsion est envoyée.
    let (s, body, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "pulse"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    processor::process_message(
        &app.state,
        inbound("garage/status/input:0", r#"{"id":0,"state":false}"#, false),
    )
    .await;
    let (_, history, _) = app.call(Method::GET, &uri, Some(&admin), None).await;
    assert_eq!(history[0]["command"], "pulse");
    assert_eq!(history[0]["status"], "confirmed");
    let (_, list, _) = app.call(Method::GET, "/api/gates", Some(&admin), None).await;
    assert_eq!(list[0]["state"]["state"], "open");

    // Ouverte : « ouvrir » refusé, « fermer » envoie l'impulsion.
    tokio::time::sleep(Duration::from_millis(550)).await;
    let (s, body, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "close"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    processor::process_message(
        &app.state,
        inbound("garage/status/input:0", r#"{"id":0,"state":true}"#, false),
    )
    .await;
    let (_, history, _) = app.call(Method::GET, &uri, Some(&admin), None).await;
    assert_eq!(history[0]["command"], "close");
    assert_eq!(history[0]["status"], "confirmed");
    assert_eq!(
        app.publisher.published.lock().unwrap().as_slice(),
        &[
            ("garage/rpc".to_string(), "PULSE".to_string()),
            ("garage/rpc".to_string(), "PULSE".to_string())
        ]
    );

    // Impulsion non confirmée : le sens est incertain, « ouvrir » est refusé ;
    // une nouvelle impulsion (pour arrêter) reste possible.
    tokio::time::sleep(Duration::from_millis(550)).await;
    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "pulse"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    tokio::time::sleep(Duration::from_millis(550)).await;
    let (s, body, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "open"})))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let (s, cmd, _) = app
        .call(Method::POST, &uri, Some(&admin), Some(json!({"command": "pulse"})))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(app.publisher.published.lock().unwrap().len(), 4);

    // Journal : la fermeture est consignée (l'ouverture partait d'un état inconnu).
    let db = app.state.db.clone();
    let mut logged = 0;
    for _ in 0..50 {
        logged = sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM events WHERE device_id = $1 AND message = '« Porte du garage » fermée'",
        )
        .bind(Uuid::parse_str(&id).unwrap())
        .fetch_one(&db)
        .await
        .unwrap();
        if logged > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(logged, 1);

    // Portail : commandes séparées, ouverture piéton sur un autre module.
    let (s, gate, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({
                "name": "Portail", "kind": "gate",
                "config": {
                    "control": "separate", "command_topic": "portail/command/cover:0",
                    "payloads": {"open": "open", "close": "close", "pedestrian": "on"},
                    "pedestrian_topic": "pieton/command/switch:0"
                }
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{gate}");
    let gate_uri = format!("/api/devices/{}/commands", gate["id"].as_str().unwrap());
    let (s, cmd, _) = app
        .call(
            Method::POST,
            &gate_uri,
            Some(&admin),
            Some(json!({"command": "pedestrian"})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(cmd["status"], "unconfirmable");
    assert_eq!(
        app.publisher.published.lock().unwrap().last().unwrap(),
        &("pieton/command/switch:0".to_string(), "on".to_string())
    );
    let (_, list, _) = app.call(Method::GET, "/api/gates", Some(&admin), None).await;
    assert_eq!(list[1]["kind"], "gate");
    assert_eq!(list[1]["pedestrian"], true);
    assert_eq!(list[1]["can_stop"], false);
    assert_eq!(list[1]["has_feedback"], false);

    // Scénarios : « fermer » oui, l'impulsion non.
    let definition = |command: &str| {
        json!({
            "trigger": {"type": "schedule", "at": "22:00"},
            "actions": [{"type": "device_command", "device_id": id, "command": command}]
        })
    };
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Actionner le garage", "definition": definition("pulse")})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, rule, _) = app
        .call(
            Method::POST,
            "/api/automations",
            Some(&admin),
            Some(json!({"name": "Fermer le garage", "definition": definition("close")})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");

    // Déjà fermée : le scénario réussit sans rien envoyer.
    let rule_id: Uuid = rule["id"].as_str().unwrap().parse().unwrap();
    let sent = app.publisher.published.lock().unwrap().len();
    let def: smart_home::automation::Definition = serde_json::from_value(definition("close")).unwrap();
    smart_home::automation::execute(&app.state, rule_id, "Fermer le garage", &def, json!({"type": "test"})).await;
    let status: String = sqlx::query_scalar("SELECT status FROM automation_runs WHERE rule_id = $1")
        .bind(rule_id)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(status, "success");
    assert_eq!(app.publisher.published.lock().unwrap().len(), sent);

    // Jamais exposés à la commande vocale.
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/matter",
            Some(&admin),
            Some(json!({"devices": [id]})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    token.cancel();
}

#[sqlx::test(migrations = "./migrations")]
async fn floor_plans_store_an_image_and_item_positions(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (s, plans, _) = app.call(Method::GET, "/api/floor-plans", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(plans.as_array().unwrap().is_empty());
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/floor-plans",
            Some(&viewer),
            Some(json!({"name": "Étage"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, plan, _) = app
        .call(
            Method::POST,
            "/api/floor-plans",
            Some(&admin),
            Some(json!({"name": "Rez-de-chaussée"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{plan}");
    let id = plan["id"].as_str().unwrap();
    assert!(plan["image_type"].is_null());

    let sensor = app
        .create_sensor(&admin, "maison/salon", json!({"format": "auto"}))
        .await;
    let uri = format!("/api/floor-plans/{id}");
    let (s, body, _) = app
        .call(
            Method::PUT,
            &uri,
            Some(&admin),
            Some(json!({"name": "Rez-de-chaussée", "items": [{"kind": "device", "id": Uuid::new_v4(), "x": 0.5, "y": 0.5}]})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, plan, _) = app
        .call(
            Method::PUT,
            &uri,
            Some(&admin),
            Some(json!({"name": "Rez-de-chaussée", "items": [{"kind": "device", "id": sensor, "x": 0.3, "y": 0.4}]})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{plan}");
    assert_eq!(plan["items"][0]["x"], 0.3);

    let upload = |bytes: Vec<u8>, cookie: &str, origin: Option<&str>| {
        let mut req = Request::builder()
            .method(Method::PUT)
            .uri(format!("{uri}/image"))
            .header(header::HOST, "dashboard.local")
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/octet-stream");
        if let Some(o) = origin {
            req = req.header(header::ORIGIN, o);
        }
        app.router.clone().oneshot(req.body(Body::from(bytes)).unwrap())
    };
    // Image de 300 Ko : au-delà de la limite générale de 64 Ko.
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.resize(300 * 1024, 7);
    let resp = upload(png.clone(), &admin, None).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let resp = upload(png.clone(), &admin, Some("http://evil.example")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "origine contrôlée");
    let resp = upload(png.clone(), &viewer, None).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let resp = upload(b"<svg onload=alert(1)>".to_vec(), &admin, None).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "SVG refusé");
    let resp = upload(vec![0xFF; 6 * 1024 * 1024], &admin, None).await.unwrap();
    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

    let resp = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("{uri}/image"))
                .header(header::HOST, "dashboard.local")
                .header(header::COOKIE, &viewer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(resp.into_body().collect().await.unwrap().to_bytes().len(), png.len());

    // La limite générale reste appliquée aux autres routes.
    let big = json!({"name": "x".repeat(100 * 1024)});
    let (s, _, _) = app.call(Method::POST, "/api/rooms", Some(&admin), Some(big)).await;
    // Sans Content-Length, le dépassement est signalé à la lecture du JSON (400) ;
    // sans limite, ce nom trop long donnerait une erreur de validation (422).
    assert!(
        s == StatusCode::PAYLOAD_TOO_LARGE || s == StatusCode::BAD_REQUEST,
        "{s}"
    );

    let (s, _, _) = app.call(Method::DELETE, &uri, Some(&admin), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
}

#[sqlx::test(migrations = "./migrations")]
async fn display_device_personalization_is_saved_per_device(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let id = Uuid::new_v4();
    let uri = format!("/api/display-devices/{id}");

    // Inconnu tant que l'appareil n'a rien enregistré.
    let (s, _, _) = app.call(Method::GET, &uri, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Un lecteur enregistre la personnalisation de son appareil...
    let prefs = json!({"shd-theme": "dark", "shd-overview-layout": "{\"version\":1,\"widgets\":[]}"});
    let (s, body, _) = app
        .call(
            Method::PUT,
            &uri,
            Some(&viewer),
            Some(json!({"name": " Tablette cuisine ", "prefs": prefs})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["name"], "Tablette cuisine");
    assert_eq!(body["prefs"], prefs);
    let revision = body["updated_at"].clone();

    // ... retrouvée telle quelle (à l'ouverture : dernière utilisation), puis remplacée entièrement.
    let (_, saved, _) = app.call(Method::GET, &uri, Some(&viewer), None).await;
    let (s, body, _) = app
        .call(Method::GET, &format!("{uri}?seen=true"), Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((&body["prefs"], &body["updated_at"]), (&prefs, &revision));
    assert_eq!(saved["last_seen_at"], revision, "simple lecture");
    assert_ne!(body["last_seen_at"], revision);
    let (s, body, _) = app
        .call(
            Method::PUT,
            &uri,
            Some(&viewer),
            Some(json!({"name": "Tablette cuisine", "prefs": {"shd-style": "geek"}})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["prefs"], json!({"shd-style": "geek"}));
    assert_ne!(body["updated_at"], revision);

    // Liste des appareils, sans leurs préférences.
    let (s, list, _) = app.call(Method::GET, "/api/display-devices", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], id.to_string());
    assert!(list[0].get("prefs").is_none());

    // Clés du stockage du navigateur seulement.
    let (s, body, _) = app
        .call(
            Method::PUT,
            &uri,
            Some(&viewer),
            Some(json!({"name": "Tablette cuisine", "prefs": {"token": "x"}})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["fields"][0]["field"], "prefs");

    // Mode kiosque sans compte : lecture seule.
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/security",
            Some(&admin),
            Some(json!({"anonymous_read": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, body, _) = app.call(Method::GET, &uri, None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["prefs"], json!({"shd-style": "geek"}));
    let (s, _, _) = app
        .call(
            Method::PUT,
            &uri,
            None,
            Some(json!({"name": "Tablette cuisine", "prefs": {}})),
        )
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, _) = app.call(Method::GET, "/api/display-devices", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // Suppression réservée aux administrateurs.
    let (s, _, _) = app.call(Method::DELETE, &uri, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app.call(Method::DELETE, &uri, Some(&admin), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = app.call(Method::GET, &uri, Some(&admin), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}
