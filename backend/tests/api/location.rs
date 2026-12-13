//! Suivi de position : téléphones, jetons, envois de relevés, trajets.

use smart_home::{settings::RetentionSettings, storage::retention};

use crate::common::*;

const SERVER: &str = "http://192.168.1.20:8080";

/// Ajoute un téléphone ; renvoie son identifiant et son jeton.
async fn add_phone(app: &TestApp, admin: &str, name: &str) -> (String, String) {
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/location/trackers",
            Some(admin),
            Some(json!({"name": name, "server_url": format!("{SERVER}/")})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    (
        body["tracker"]["id"].as_str().unwrap().to_string(),
        body["setup"]["token"].as_str().unwrap().to_string(),
    )
}

fn minutes_ago(minutes: i64) -> String {
    (Utc::now() - chrono::Duration::minutes(minutes)).to_rfc3339()
}

fn point(lat: f64, lon: f64, recorded_at: &str) -> Value {
    json!({
        "recorded_at": recorded_at, "latitude": lat, "longitude": lon,
        "altitude": 268.5, "speed": 1.4, "bearing": 92.0, "accuracy": 9.0, "battery": 81
    })
}

#[sqlx::test(migrations = "./migrations")]
async fn phone_reports_are_stored_and_readable(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;

    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/location/trackers",
            Some(&viewer),
            Some(json!({"name": "Téléphone", "server_url": SERVER})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "ajout réservé aux administrateurs");
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/location/trackers",
            Some(&admin),
            Some(json!({"name": " ", "server_url": "ftp://maison"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let (s, created, _) = app
        .call(
            Method::POST,
            "/api/location/trackers",
            Some(&admin),
            Some(json!({"name": "Téléphone de Léa", "server_url": format!("{SERVER}/")})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{created}");
    let id = created["tracker"]["id"].as_str().unwrap().to_string();
    let token = created["setup"]["token"].as_str().unwrap().to_string();
    assert_eq!(token.len(), 64);
    assert_eq!(created["setup"]["server_url"], SERVER, "origine sans barre finale");
    let link = created["setup"]["link"].as_str().unwrap();
    assert!(
        link.starts_with("shd-localisation://setup?server=http%3A%2F%2F192"),
        "{link}"
    );
    assert!(link.contains(&format!("&token={token}&")), "{link}");
    assert!(created["setup"]["qr_svg"].as_str().unwrap().contains("<svg"));
    assert!(created["tracker"]["last_point"].is_null());

    let (s, me) = app.bridge(Method::GET, "/api/location/me", Some(&token), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(me["name"], "Téléphone de Léa");
    // Aucun scénario de zone : rien à surveiller de près.
    assert_eq!(me["zones"], json!([]));

    // Lot mêlant relevés valides, position impossible et relevé mal formé.
    let (older, newer) = (minutes_ago(10), minutes_ago(5));
    let (s, outcome) = app
        .bridge(
            Method::POST,
            "/api/location/report",
            Some(&token),
            Some(json!({
                "app_version": "0.1.0",
                "points": [
                    point(47.7508, 7.3359, &older),
                    point(47.7512, 7.3371, &newer),
                    point(95.0, 7.3, &minutes_ago(4)),
                    {"latitude": "47.75"},
                ]
            })),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{outcome}");
    assert_eq!(
        (&outcome["accepted"], &outcome["duplicates"], &outcome["rejected"]),
        (&json!(2), &json!(0), &json!(2))
    );
    assert_eq!(outcome["tracker"]["name"], "Téléphone de Léa");

    // Renvoi du même lot (réponse perdue) : sans effet.
    let (s, outcome) = app
        .bridge(
            Method::POST,
            "/api/location/report",
            Some(&token),
            Some(json!({"points": [point(47.7508, 7.3359, &older)]})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((&outcome["accepted"], &outcome["duplicates"]), (&json!(0), &json!(1)));

    // Lecture par un lecteur : dernière position et trajet chronologique.
    let (s, list, _) = app
        .call(Method::GET, "/api/location/trackers", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK);
    let phone = &list[0];
    assert_eq!(phone["app_version"], "0.1.0");
    assert!(phone["last_seen_at"].is_string());
    assert_eq!(phone["last_point"]["longitude"], 7.3371);
    assert_eq!(phone["last_point"]["battery"], 81);

    let (s, track, _) = app
        .call(
            Method::GET,
            &format!("/api/location/trackers/{id}/points"),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{track}");
    let lons: Vec<f64> = track["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["longitude"].as_f64().unwrap())
        .collect();
    assert_eq!(lons, vec![7.3359, 7.3371]);
    assert_eq!(track["truncated"], false);

    let (s, _, _) = app
        .call(
            Method::GET,
            &format!("/api/location/trackers/{id}/points?from=2026-01-01T00:00:00Z&to=2026-03-01T00:00:00Z"),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "période trop longue");

    // Invité du mode kiosque : positions jamais visibles.
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/security",
            Some(&admin),
            Some(json!({"anonymous_read": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = app.call(Method::GET, "/api/location/trackers", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, _) = app
        .call(Method::GET, &format!("/api/location/trackers/{id}/points"), None, None)
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "./migrations")]
async fn phone_tokens_can_be_disabled_renewed_and_revoked(pool: PgPool) {
    let app = setup(pool.clone()).await;
    let admin = app.admin().await;
    let (id, token) = add_phone(&app, &admin, "Téléphone").await;
    let report = || json!({"points": [point(47.75, 7.33, &minutes_ago(1))]});

    let (s, _) = app
        .bridge(Method::POST, "/api/location/report", None, Some(report()))
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "jeton requis");
    let (s, _) = app
        .bridge(
            Method::POST,
            "/api/location/report",
            Some(&"0".repeat(64)),
            Some(report()),
        )
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "jeton inconnu");
    let (s, _, _) = app
        .call(Method::POST, "/api/location/report", Some(&admin), Some(report()))
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "une session ne remplace pas le jeton");

    // Désactivé : envois refusés avec un message explicite.
    let (s, body, _) = app
        .call(
            Method::PUT,
            &format!("/api/location/trackers/{id}"),
            Some(&admin),
            Some(json!({"name": "Téléphone pro", "enabled": false})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["name"], "Téléphone pro");
    let (s, body) = app
        .bridge(Method::POST, "/api/location/report", Some(&token), Some(report()))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert!(
        body["error"]["message"].as_str().unwrap().contains("désactivé"),
        "{body}"
    );
    let (s, _, _) = app
        .call(
            Method::PUT,
            &format!("/api/location/trackers/{id}"),
            Some(&admin),
            Some(json!({"name": "Téléphone pro", "enabled": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);

    // Nouveau jeton : l'ancien est aussitôt refusé.
    let (s, setup, _) = app
        .call(
            Method::POST,
            &format!("/api/location/trackers/{id}/token"),
            Some(&admin),
            Some(json!({"server_url": "https://maison.local"})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{setup}");
    let renewed = setup["token"].as_str().unwrap().to_string();
    assert_ne!(renewed, token);
    assert!(
        setup["link"]
            .as_str()
            .unwrap()
            .contains("name=T%C3%A9l%C3%A9phone%20pro")
    );
    let (s, _) = app
        .bridge(Method::POST, "/api/location/report", Some(&token), Some(report()))
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "ancien jeton");
    let (s, _) = app
        .bridge(Method::POST, "/api/location/report", Some(&renewed), Some(report()))
        .await;
    assert_eq!(s, StatusCode::OK);

    // Suppression : jeton refusé, historique effacé.
    let (s, _, _) = app
        .call(
            Method::DELETE,
            &format!("/api/location/trackers/{id}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _) = app
        .bridge(Method::POST, "/api/location/report", Some(&renewed), Some(report()))
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM location_points")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn old_positions_are_rejected_then_purged(pool: PgPool) {
    let app = setup(pool.clone()).await;
    let admin = app.admin().await;
    let (id, token) = add_phone(&app, &admin, "Téléphone").await;

    // Plus ancien que la durée de conservation (90 jours) : écarté à l'envoi.
    let (s, outcome) = app
        .bridge(
            Method::POST,
            "/api/location/report",
            Some(&token),
            Some(json!({"points": [point(47.75, 7.33, &minutes_ago(91 * 24 * 60))]})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(outcome["rejected"], 1);

    // Reçu avant une réduction de la durée de conservation : purgé.
    let (s, _) = app
        .bridge(
            Method::POST,
            "/api/location/report",
            Some(&token),
            Some(json!({"points": [
                point(47.75, 7.33, &minutes_ago(40 * 24 * 60)),
                point(47.76, 7.34, &minutes_ago(60)),
            ]})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let settings = RetentionSettings {
        location_points_days: 30,
        ..RetentionSettings::default()
    };
    let report = retention::apply_retention(&pool, &settings).await.unwrap();
    assert_eq!(report.locations_deleted, 1);
    let left: Vec<f64> = sqlx::query_scalar("SELECT latitude FROM location_points WHERE tracker_id = $1::uuid")
        .bind(id)
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(left, vec![47.76]);
}

/// Exécutions d'un scénario : statut et informations du déclencheur.
async fn runs_of(pool: &PgPool, rule_id: &str) -> Vec<(String, Value, Option<Value>)> {
    sqlx::query_as("SELECT status, trigger_info, result FROM automation_runs WHERE rule_id = $1::uuid")
        .bind(rule_id)
        .fetch_all(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn arriving_home_runs_zone_scenarios(pool: PgPool) {
    let mut app = setup(pool.clone()).await;
    let mut receivers = app.receivers.take().unwrap();
    let admin = app.admin().await;
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/weather",
            Some(&admin),
            Some(json!({"latitude": 47.75, "longitude": 7.34})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (phone, token) = add_phone(&app, &admin, "Téléphone de Léa").await;

    // Arrivée de ce téléphone à moins de 300 m de la maison, si quelqu'un y est.
    let rule = json!({"name": "Portail à l'arrivée", "enabled": true, "definition": {
        "trigger": {"type": "zone", "tracker_id": phone, "event": "enter", "radius_meters": 300},
        "conditions": [{"type": "zone", "radius_meters": 300, "inside": true}],
        "actions": [{"type": "log_event", "message": "{phone} arrive"}]
    }});
    let (s, created, _) = app
        .call(Method::POST, "/api/automations", Some(&admin), Some(rule))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{created}");
    let rule_id = created["id"].as_str().unwrap().to_string();

    let stop = CancellationToken::new();
    let signals = std::mem::replace(&mut receivers.automation, tokio::sync::mpsc::channel(1).1);
    tokio::spawn(smart_home::automation::run_engine(
        app.state.clone(),
        signals,
        stop.clone(),
    ));
    tokio::time::sleep(Duration::from_millis(300)).await;

    // À 3 km : dehors, aucun déclenchement.
    let (s, outcome) = app
        .bridge(
            Method::POST,
            "/api/location/report",
            Some(&token),
            Some(json!({"points": [point(47.777, 7.34, &minutes_ago(2))]})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    // Zone renvoyée au téléphone (déclencheur et condition confondus) : il
    // relève plus souvent à son approche.
    assert_eq!(
        outcome["zones"],
        json!([{"latitude": 47.75, "longitude": 7.34, "radius_meters": 300}])
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(runs_of(&pool, &rule_id).await.is_empty());

    // À 100 m : arrivée.
    let (s, _) = app
        .bridge(
            Method::POST,
            "/api/location/report",
            Some(&token),
            Some(json!({"points": [point(47.7509, 7.34, &minutes_ago(0))]})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let mut runs = Vec::new();
    for _ in 0..50 {
        runs = runs_of(&pool, &rule_id).await;
        if !runs.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    stop.cancel();
    let [(status, trigger, result)] = runs.as_slice() else {
        panic!("une exécution attendue : {runs:?}");
    };
    assert_eq!(status, "success", "{result:?}");
    assert_eq!(
        trigger,
        &json!({"type": "zone", "event": "enter", "tracker_id": phone, "tracker_name": "Téléphone de Léa"})
    );
    assert_eq!(result.as_ref().unwrap()["conditions"], json!([{"ok": true}]));
}
