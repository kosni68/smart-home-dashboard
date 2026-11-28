//! Pont Matter : jeton, équipements exposés.

use crate::common::*;

const BRIDGE_TOKEN: &str = "jeton-du-pont-matter-pour-les-tests-0123";

#[sqlx::test(migrations = "./migrations")]
async fn matter_bridge_is_limited_to_exposed_devices(pool: PgPool) {
    let app = setup_with(pool, &[("MATTER_BRIDGE_TOKEN", BRIDGE_TOKEN)]).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;

    let (s, _) = app.bridge(Method::GET, "/api/bridge/snapshot", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "jeton requis");
    let (s, _) = app
        .bridge(
            Method::GET,
            "/api/bridge/snapshot",
            Some("mauvais-jeton-0123456789-abcdefghij"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "jeton incorrect");
    let (s, _, _) = app.call(Method::GET, "/api/bridge/snapshot", Some(&admin), None).await;
    assert_eq!(
        s,
        StatusCode::UNAUTHORIZED,
        "une session ne remplace pas le jeton du pont"
    );

    let switch_config = |topic: &str| {
        json!({
            "command_topic": format!("cmnd/{topic}/POWER"), "payload_on": "ON", "payload_off": "OFF",
            "state_topic": format!("stat/{topic}/POWER"), "state_format": "text",
            "state_on": ["ON"], "state_off": ["OFF"]
        })
    };
    let (s, plug, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({"name": "Prise salon", "kind": "switch", "config": switch_config("salon")})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{plug}");
    let plug = plug["id"].as_str().unwrap().to_string();
    let (_, hidden, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({"name": "Prise garage", "kind": "switch", "config": switch_config("garage")})),
        )
        .await;
    let hidden = hidden["id"].as_str().unwrap().to_string();
    let (s, shutter, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({
                "name": "Volet chambre", "kind": "shutter",
                "capabilities": {"open": true, "close": true, "stop": true, "position": true},
                "config": {
                    "command_topic": "volet/chambre/set",
                    "payloads": {"open": "open", "close": "close", "stop": "stop", "position": "{{position}}"}
                }
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{shutter}");
    let shutter = shutter["id"].as_str().unwrap().to_string();
    let sensor = app
        .create_sensor(
            &admin,
            "maison/salon",
            json!({"format": "json", "fields": [
                {"path": "temperature", "kind": "temperature"},
                {"path": "humidity", "kind": "humidity"}
            ]}),
        )
        .await
        .to_string();
    processor::process_message(
        &app.state,
        inbound("maison/salon", r#"{"temperature":21.5,"humidity":48}"#, false),
    )
    .await;

    // Exposition : équipements existants uniquement, réservée aux administrateurs.
    let exposure = json!({"expose_house_modes": true, "devices": [plug, shutter, sensor]});
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/matter",
            Some(&viewer),
            Some(exposure.clone()),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/matter",
            Some(&admin),
            Some(json!({"devices": [Uuid::new_v4()]})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, body, _) = app
        .call(Method::PUT, "/api/settings/matter", Some(&admin), Some(exposure))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");

    let (s, snap) = app
        .bridge(Method::GET, "/api/bridge/snapshot", Some(BRIDGE_TOKEN), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{snap}");
    assert_eq!(snap["house_mode"], "home");
    assert_eq!(snap["expose_house_modes"], true);
    let devices = snap["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 3, "{snap}");
    let by_id = |id: &str| devices.iter().find(|d| d["id"] == id).unwrap().clone();
    assert_eq!(by_id(&plug)["kind"], "switch");
    assert_eq!(by_id(&shutter)["kind"], "shutter");
    assert_eq!(by_id(&shutter)["capabilities"]["position"], true);
    let salon = by_id(&sensor);
    assert_eq!(salon["kind"], "sensor");
    assert_eq!(salon["temperature"], 21.5);
    assert_eq!(salon["humidity"], 48.0);
    assert_eq!(salon["reachable"], true);

    // Commandes : mêmes protections que depuis l'interface, équipements exposés seulement.
    let plug_uri = format!("/api/bridge/devices/{plug}/commands");
    let (s, _) = app
        .bridge(
            Method::POST,
            &plug_uri,
            Some(BRIDGE_TOKEN),
            Some(json!({"command": "on"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "commandes désactivées par défaut");
    app.call(
        Method::PUT,
        "/api/settings/security",
        Some(&admin),
        Some(json!({"device_commands_enabled": true})),
    )
    .await;
    let (s, cmd) = app
        .bridge(
            Method::POST,
            &plug_uri,
            Some(BRIDGE_TOKEN),
            Some(json!({"command": "on"})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    assert_eq!(cmd["source"], "matter");
    let (s, cmd) = app
        .bridge(
            Method::POST,
            &format!("/api/bridge/devices/{shutter}/commands"),
            Some(BRIDGE_TOKEN),
            Some(json!({"command": "set_position", "value": 40})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{cmd}");
    let (s, _) = app
        .bridge(
            Method::POST,
            &format!("/api/bridge/devices/{hidden}/commands"),
            Some(BRIDGE_TOKEN),
            Some(json!({"command": "on"})),
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "équipement non exposé");
    assert_eq!(
        app.publisher.published.lock().unwrap().as_slice(),
        &[
            ("cmnd/salon/POWER".to_string(), "ON".to_string()),
            ("volet/chambre/set".to_string(), "40".to_string())
        ]
    );
    processor::process_message(&app.state, inbound("stat/salon/POWER", "ON", false)).await;
    let (_, snap) = app
        .bridge(Method::GET, "/api/bridge/snapshot", Some(BRIDGE_TOKEN), None)
        .await;
    let reported = snap["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["id"] == plug)
        .unwrap()["on"]
        .clone();
    assert_eq!(reported, true, "état rapporté par le module");

    // Mode de la maison : journalisé avec la source « matter ».
    let (s, house) = app
        .bridge(
            Method::PUT,
            "/api/bridge/house",
            Some(BRIDGE_TOKEN),
            Some(json!({"mode": "away"})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{house}");
    assert_eq!(app.state.house.get().changed_by, "matter");
    app.call(
        Method::PUT,
        "/api/settings/matter",
        Some(&admin),
        Some(json!({"expose_house_modes": false, "devices": [plug]})),
    )
    .await;
    let (s, _) = app
        .bridge(
            Method::PUT,
            "/api/bridge/house",
            Some(BRIDGE_TOKEN),
            Some(json!({"mode": "home"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "modes non exposés");

    // Compte rendu du pont : QR code d'appairage pour les administrateurs.
    let (_, status, _) = app.call(Method::GET, "/api/matter", Some(&admin), None).await;
    assert_eq!(status["configured"], true);
    assert_eq!(status["online"], false);
    let report = json!({
        "version": "0.1.0", "commissioned": false, "endpoints": 1,
        "pairing": {"qr": "MT:Y.K90AFN00KA0648G00", "manual": "34970112332"}, "fabrics": []
    });
    let (s, _) = app
        .bridge(Method::PUT, "/api/bridge/status", Some(BRIDGE_TOKEN), Some(report))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, status, _) = app.call(Method::GET, "/api/matter", Some(&admin), None).await;
    assert_eq!(status["online"], true);
    assert!(status["qr_svg"].as_str().unwrap().contains("<svg"));
    let (s, _, _) = app.call(Method::GET, "/api/matter", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let report = json!({
        "version": "0.1.0", "commissioned": true, "endpoints": 1,
        "fabrics": [{"vendor_id": 0x1217, "label": ""}]
    });
    app.bridge(Method::PUT, "/api/bridge/status", Some(BRIDGE_TOKEN), Some(report))
        .await;
    let (_, status, _) = app.call(Method::GET, "/api/matter", Some(&admin), None).await;
    assert!(status["qr_svg"].is_null(), "plus d'appairage une fois associé");
    assert_eq!(status["ecosystems"], json!(["Amazon Alexa"]));
}

#[sqlx::test(migrations = "./migrations")]
async fn matter_bridge_routes_are_disabled_without_token(pool: PgPool) {
    let app = setup(pool).await;
    let (s, _) = app
        .bridge(Method::GET, "/api/bridge/snapshot", Some(BRIDGE_TOKEN), None)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let admin = app.admin().await;
    let (_, status, _) = app.call(Method::GET, "/api/matter", Some(&admin), None).await;
    assert_eq!(status["configured"], false);
}
