//! Export et import de la configuration.

use crate::common::*;

#[sqlx::test(migrations = "./migrations")]
async fn configuration_is_exported_and_imported(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let post = |uri: &'static str, body: Value| app.call(Method::POST, uri, Some(&admin), Some(body));

    // Configuration de départ.
    let (s, room, _) = post("/api/rooms", json!({"name": "Salon", "icon": "sofa"})).await;
    assert_eq!(s, StatusCode::CREATED, "{room}");
    let room_id = room["id"].as_str().unwrap().to_string();
    let sensor = app
        .create_sensor(&admin, "maison/salon", json!({"format": "auto"}))
        .await;
    let (s, body, _) = app
        .call(
            Method::PUT,
            &format!("/api/devices/{sensor}"),
            Some(&admin),
            Some(json!({"name": "Capteur salon", "kind": "sensor", "room_id": room_id})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    sqlx::query(
        "INSERT INTO measurements (device_id, kind, ts, value, unit) VALUES ($1, 'temperature', now(), 21.5, '°C')",
    )
    .bind(sensor)
    .execute(&app.state.db)
    .await
    .unwrap();
    let (s, cam, _) = post(
        "/api/cameras",
        json!({"name": "Entrée", "stream_url": "rtsp://admin:SuperSecret42@192.168.1.196:554/stream1",
            "motion_detection": true, "motion_sensitivity": 70}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{cam}");
    let cam_id = cam["id"].as_str().unwrap().to_string();
    let (s, rule, _) = post(
        "/api/alert-rules",
        json!({"name": "Salon trop froid", "kind": "temperature_low", "device_id": sensor, "threshold": 17}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{rule}");
    let rule_id = rule["id"].as_str().unwrap().to_string();
    let (s, body, _) = post(
        "/api/automations",
        json!({"name": "Froid au salon", "enabled": true, "definition": {
            "trigger": {"type": "measurement", "device_id": sensor, "kind": "temperature", "op": "<", "value": 17.0},
            "actions": [{"type": "log_event", "message": "Il fait froid"}]
        }}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    let (s, plan, _) = post("/api/floor-plans", json!({"name": "Rez-de-chaussée"})).await;
    assert_eq!(s, StatusCode::CREATED, "{plan}");
    let plan_id = plan["id"].as_str().unwrap().to_string();
    let (s, _, _) = app
        .call(
            Method::PUT,
            &format!("/api/floor-plans/{plan_id}"),
            Some(&admin),
            Some(json!({"name": "Rez-de-chaussée", "items": [{"kind": "device", "id": sensor, "x": 0.3, "y": 0.4}]})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.resize(100 * 1024, 7);
    let req = Request::builder()
        .method(Method::PUT)
        .uri(format!("/api/floor-plans/{plan_id}/image"))
        .header(header::HOST, "dashboard.local")
        .header(header::COOKIE, &admin)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(png.clone()))
        .unwrap();
    assert_eq!(app.router.clone().oneshot(req).await.unwrap().status(), StatusCode::OK);
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/mqtt/password",
            Some(&admin),
            Some(json!({"password": "mqtt-secret-1"})),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/comfort",
            Some(&admin),
            Some(json!({"temperature_min": 18.5})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/weather",
            Some(&admin),
            Some(json!({"latitude": 48.85, "longitude": 2.35})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, body, _) = post(
        "/api/automations",
        json!({"name": "Volets au lever", "enabled": true, "definition": {
            "trigger": {"type": "sun", "event": "sunrise"},
            "actions": [{"type": "log_event", "message": "Bonjour"}]
        }}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");

    // Export : réservé aux administrateurs, sans secrets par défaut.
    let (s, _, _) = app
        .call(Method::POST, "/api/config/export", Some(&viewer), Some(json!({})))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, file, _) = post("/api/config/export", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{file}");
    assert_eq!(file["format"], "smart-home-dashboard/config");
    assert!(file.get("secrets").is_none());
    assert!(!file.to_string().contains("SuperSecret42"));
    assert_eq!(file["settings"]["comfort"]["temperature_min"], 18.5);
    assert_eq!(file["devices"][0]["bindings"][0]["topic"], "maison/salon");
    assert_eq!(file["cameras"][0]["stream_url"], "rtsp://192.168.1.196:554/stream1");
    assert_eq!(file["cameras"][0]["motion_detection"], true);
    assert_eq!(file["floor_plans"][0]["image"]["content_type"], "image/png");
    let (s, body, _) = post("/api/config/export", json!({"passphrase": "court"})).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, file, _) = post("/api/config/export", json!({"passphrase": "phrase-de-passe-solide"})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(file["secrets"]["kdf"], "argon2id-v19-m19456-t2-p1");
    for secret in ["SuperSecret42", "mqtt-secret-1"] {
        assert!(!file.to_string().contains(secret), "{secret} chiffré");
    }

    // Modifications après l'export.
    let (s, _, _) = app
        .call(
            Method::PUT,
            &format!("/api/rooms/{room_id}"),
            Some(&admin),
            Some(json!({"name": "Séjour"})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = app
        .call(
            Method::DELETE,
            &format!("/api/alert-rules/{rule_id}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = app
        .call(Method::DELETE, &format!("/api/cameras/{cam_id}"), Some(&admin), None)
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    app.call(Method::DELETE, "/api/mqtt/password", Some(&admin), None).await;
    // Position effacée : les scénarios liés au soleil la retrouvent à l'import.
    let (s, body, _) = app
        .call(Method::PUT, "/api/settings/weather", Some(&admin), Some(json!({})))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let added = app
        .create_sensor(&admin, "maison/garage", json!({"format": "auto"}))
        .await;

    // Aperçu : rien n'est modifié, les secrets restent verrouillés.
    let (s, report, _) = post("/api/config/import", json!({"file": file, "dry_run": true})).await;
    assert_eq!(s, StatusCode::OK, "{report}");
    assert_eq!(report["secrets"], "locked");
    assert_eq!(report["sections"]["devices"]["updated"], 1);
    assert_eq!(report["sections"]["devices"]["deleted"], 1);
    assert_eq!(report["sections"]["devices"]["deleted_names"], json!(["Capteur test"]));
    assert_eq!(report["sections"]["alert_rules"]["created"], 1);
    assert_eq!(report["sections"]["cameras"]["created"], 1);
    let devices: i64 = sqlx::query_scalar("SELECT count(*) FROM devices")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(devices, 2, "aperçu sans effet");
    let (s, body, _) = post(
        "/api/config/import",
        json!({"file": file, "passphrase": "mauvaise phrase de passe"}),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["fields"][0]["field"], "passphrase");

    // Import en remplacement, avec les secrets.
    let (s, report, _) = post(
        "/api/config/import",
        json!({"file": file, "passphrase": "phrase-de-passe-solide"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{report}");
    assert_eq!(report["secrets"], "unlocked");
    let (_, rooms, _) = app.call(Method::GET, "/api/rooms", Some(&admin), None).await;
    assert_eq!(rooms[0]["id"], room_id.as_str());
    assert_eq!(rooms[0]["name"], "Salon");
    let (_, devices, _) = app.call(Method::GET, "/api/devices", Some(&admin), None).await;
    assert_eq!(devices.as_array().unwrap().len(), 1);
    assert_eq!(devices[0]["id"], sensor.to_string());
    assert!(!devices.to_string().contains(&added.to_string()));
    let history: i64 = sqlx::query_scalar("SELECT count(*) FROM measurements WHERE device_id = $1")
        .bind(sensor)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(history, 1, "historique conservé");
    let (_, rules, _) = app.call(Method::GET, "/api/alert-rules", Some(&admin), None).await;
    assert!(rules.as_array().unwrap().iter().any(|r| r["id"] == rule_id.as_str()));
    let (_, cams, _) = app.call(Method::GET, "/api/cameras", Some(&admin), None).await;
    assert_eq!(cams[0]["id"], cam_id.as_str());
    assert_eq!(cams[0]["has_credentials"], true);
    assert_eq!(cams[0]["motion_detection"], true);
    assert_eq!(cams[0]["motion_sensitivity"], 70);
    let (_, settings, _) = app.call(Method::GET, "/api/settings", Some(&admin), None).await;
    assert_eq!(settings["meta"]["mqtt_password_source"], "interface");
    assert_eq!(settings["comfort"]["temperature_min"], 18.5);
    assert!(report["warnings"].as_array().unwrap().is_empty(), "{report}");
    let (_, automations, _) = app.call(Method::GET, "/api/automations", Some(&admin), None).await;
    assert_eq!(automations.as_array().unwrap().len(), 2);
    assert!(
        automations.as_array().unwrap().iter().all(|a| a["enabled"] == true),
        "{automations}"
    );
    let image: Vec<u8> = sqlx::query_scalar("SELECT image FROM floor_plans WHERE id = $1::uuid")
        .bind(&plan_id)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(image, png);

    // Fusion : une autre pièce du même nom bloque l'import ; le remplacement passe.
    app.call(Method::DELETE, &format!("/api/rooms/{room_id}"), Some(&admin), None)
        .await;
    let (s, _, _) = post("/api/rooms", json!({"name": "Salon"})).await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, body, _) = post(
        "/api/config/import",
        json!({"file": file, "mode": "merge", "sections": ["rooms"]}),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["fields"][0]["field"], "rooms.0.name");
    let (s, report, _) = post("/api/config/import", json!({"file": file, "sections": ["rooms"]})).await;
    assert_eq!(s, StatusCode::OK, "{report}");
    assert_eq!(report["sections"].as_object().unwrap().len(), 1);
    let (_, rooms, _) = app.call(Method::GET, "/api/rooms", Some(&admin), None).await;
    assert_eq!(rooms.as_array().unwrap().len(), 1);
    assert_eq!(rooms[0]["id"], room_id.as_str());

    // Fichier étranger, lecteur.
    let (s, _, _) = post("/api/config/import", json!({"file": {"format": "autre", "version": 1}})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/config/import",
            Some(&viewer),
            Some(json!({"file": file, "dry_run": true})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}
