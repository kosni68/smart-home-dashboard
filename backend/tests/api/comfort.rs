//! Confort, énergie, résumé de nuit, journal des allergies.

use crate::common::*;

#[sqlx::test(migrations = "./migrations")]
async fn comfort_and_energy_cost_reports(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (s, report, _) = app.call(Method::GET, "/api/comfort", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(report["rooms"].as_array().unwrap().is_empty());
    assert!(report["reason"].as_str().unwrap().contains("extérieure"), "{report}");
    assert_eq!(report["settings"]["temperature_min"], 19.0);

    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/comfort",
            Some(&admin),
            Some(json!({"temperature_min": 22, "temperature_max": 20})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/energy",
            Some(&admin),
            Some(json!({"tariff": {"mode": "base", "base_price": 0.2516},
                        "pv_system": {"peak_power_kw": 3, "tilt": 30, "azimuth": 0, "performance_ratio": 0.8}})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, summary, _) = app.call(Method::GET, "/api/energy/summary", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(summary["tariff_mode"], "base");
    assert!(summary["cost"].is_null());
    assert!(
        summary["cost_reason"].as_str().unwrap().contains("compteur"),
        "{summary}"
    );
    assert!(summary["pv_forecast"].is_null(), "pas de météo dans les tests");
}

#[sqlx::test(migrations = "./migrations")]
async fn comfort_insights_summarize_the_night_and_the_week(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let device = app
        .create_sensor(
            &admin,
            "maison/chambre",
            json!({"format": "json", "fields": [
                {"path": "temperature", "kind": "temperature"},
                {"path": "humidity", "kind": "humidity"}
            ]}),
        )
        .await;
    processor::process_message(
        &app.state,
        inbound("maison/chambre", r#"{"temperature":20.5,"humidity":72}"#, false),
    )
    .await;
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/comfort",
            Some(&admin),
            Some(
                json!({"temperature_min": 19, "temperature_max": 24, "humidity_min": 35, "humidity_max": 60,
                        "night_start": "20:00", "night_end": "20:00"}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "nuit vide : {body}");

    let (_, insights, _) = app
        .call(Method::GET, "/api/comfort/insights", Some(&viewer), None)
        .await;
    let from: chrono::DateTime<Utc> = insights["night"]["from"].as_str().unwrap().parse().unwrap();
    let to: chrono::DateTime<Utc> = insights["night"]["to"].as_str().unwrap().parse().unwrap();
    assert_eq!((to - from).num_hours(), 11, "20:00 → 07:00 par défaut");
    // Nuit : 18 °C la première moitié, 20 °C ensuite ; semaine humide (75 %).
    let half = from + (to - from) / 2;
    let mut rows: Vec<(chrono::DateTime<Utc>, &str, f64)> = Vec::new();
    let mut t = from;
    while t < to {
        rows.push((t, "temperature", if t < half { 18.0 } else { 20.0 }));
        t += chrono::Duration::minutes(30);
    }
    let mut t = Utc::now() - chrono::Duration::days(6);
    while t < Utc::now() {
        rows.push((t, "humidity", 75.0));
        t += chrono::Duration::hours(2);
    }
    for (ts, kind, value) in rows {
        sqlx::query("INSERT INTO measurements (device_id, kind, ts, value, unit) VALUES ($1, $2, $3, $4, '') ON CONFLICT DO NOTHING")
            .bind(device)
            .bind(kind)
            .bind(ts)
            .bind(value)
            .execute(&app.state.db)
            .await
            .unwrap();
    }
    let (s, insights, _) = app
        .call(Method::GET, "/api/comfort/insights", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{insights}");
    let room = &insights["rooms"][0];
    assert_eq!(room["device_id"], device.to_string());
    let night = &room["night"]["temperature"];
    assert_eq!(night["min"], 18.0);
    assert_eq!(night["max"], 20.0);
    let below = night["below_seconds"].as_i64().unwrap();
    assert!((below - (half - from).num_seconds()).abs() <= 1, "{night}");
    assert_eq!(room["mold"]["level"], "high", "{room}");
    assert!(room["mold"]["observed_hours_7d"].as_f64().unwrap() > 100.0);
    assert!(
        room["mold"]["cold_spot_humidity"].is_null(),
        "pas de température extérieure"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn allergy_journal_belongs_to_each_account(pool: PgPool) {
    let app = setup(pool).await;
    let (s, _, _) = app.call(Method::GET, "/api/allergies", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let viewer = app.viewer().await;
    let admin = app.admin().await;
    let today = Utc::now().with_timezone(&chrono_tz::Europe::Paris).date_naive();
    let day = |offset: i64| (today + chrono::Duration::days(offset)).to_string();

    // Pics de pollens : seuls les jours écoulés entrent dans l'historique.
    let levels = |birch: f64| PollenLevels {
        birch: Some(birch),
        grass: Some(4.0),
        ..PollenLevels::default()
    };
    let forecast = PollenData {
        attribution: "test".into(),
        current: levels(80.0),
        daily: [(-1, 40.0), (0, 120.0), (1, 300.0)]
            .map(|(offset, birch)| PollenDay {
                date: day(offset),
                levels: levels(birch),
            })
            .to_vec(),
    };
    pollen::store_history(&app.state.db, &forecast, today).await.unwrap();

    let entry = json!({"severity": 3, "symptoms": ["sneezing", "itchy_eyes"], "medication": true, "note": "  Balade en forêt  "});
    let (s, saved, _) = app
        .call(
            Method::PUT,
            &format!("/api/allergies/{}", day(0)),
            Some(&viewer),
            Some(entry),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    assert_eq!(saved["day"], day(0));
    assert_eq!(saved["note"], "Balade en forêt");
    assert_eq!(saved["symptoms"], json!(["sneezing", "itchy_eyes"]));

    let (s, body, _) = app
        .call(
            Method::PUT,
            &format!("/api/allergies/{}", day(1)),
            Some(&viewer),
            Some(json!({"severity": 9, "symptoms": ["inconnu"]})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let fields: Vec<&str> = body["error"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["field"].as_str().unwrap())
        .collect();
    assert_eq!(fields, ["day", "severity", "symptoms.0"]);
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/allergies/pas-une-date",
            Some(&viewer),
            Some(json!({"severity": 1})),
        )
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // Nouvelle saisie du même jour : remplacement.
    let (s, _, _) = app
        .call(
            Method::PUT,
            &format!("/api/allergies/{}", day(0)),
            Some(&viewer),
            Some(json!({"severity": 2})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let range = format!("/api/allergies?from={}&to={}", day(-7), day(0));
    let (s, journal, _) = app.call(Method::GET, &range, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK, "{journal}");
    let entries = journal["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["severity"], 2);
    assert_eq!(entries[0]["symptoms"], json!([]));
    assert_eq!(entries[0]["note"], Value::Null);
    let pollen = journal["pollen"].as_array().unwrap();
    assert_eq!(pollen.len(), 2, "prévision du lendemain non enregistrée : {pollen:?}");
    assert_eq!(pollen[1]["date"], day(0));
    assert_eq!(pollen[1]["levels"]["birch"], 120.0);

    let (_, other, _) = app.call(Method::GET, &range, Some(&admin), None).await;
    assert_eq!(other["entries"], json!([]), "journal propre à chaque compte");
    let (s, _, _) = app
        .call(
            Method::DELETE,
            &format!("/api/allergies/{}", day(0)),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    let (s, _, _) = app
        .call(
            Method::GET,
            &format!("/api/allergies?from={}&to={}", day(0), day(-1)),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _, _) = app
        .call(
            Method::GET,
            &format!("/api/allergies?from={}&to={}", day(-400), day(0)),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    let (s, _, _) = app
        .call(
            Method::DELETE,
            &format!("/api/allergies/{}", day(0)),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, journal, _) = app.call(Method::GET, &range, Some(&viewer), None).await;
    assert_eq!(journal["entries"], json!([]));
}
