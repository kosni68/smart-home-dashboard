//! Énergie : choix du topic d'un équipement parmi plusieurs, sources de mesure reçues.

use crate::common::*;

#[sqlx::test(migrations = "./migrations")]
async fn energy_role_can_target_a_specific_topic(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;

    // Un équipement « wattmetre » avec deux liaisons produisant le même type de mesure.
    let (s, device, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({"name": "wattmetre", "kind": "sensor"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{device}");
    let id: Uuid = device["id"].as_str().unwrap().parse().unwrap();
    let decoder = json!({"format": "json", "fields": [{"path": "v", "kind": "energy"}]});
    let mut binding_ids = Vec::new();
    for topic in ["wattmetre/solaire", "wattmetre/Linky"] {
        let (s, b, _) = app
            .call(
                Method::POST,
                &format!("/api/devices/{id}/bindings"),
                Some(&admin),
                Some(json!({"topic": topic, "decoder": decoder, "stale_after_seconds": 600})),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{b}");
        binding_ids.push(Uuid::parse_str(b["id"].as_str().unwrap()).unwrap());
    }
    // Une mesure reçue sur chaque topic, même type.
    for (i, b) in binding_ids.iter().enumerate() {
        sqlx::query(
            "INSERT INTO measurements (device_id, kind, ts, value, unit, binding_id, received_at)
             VALUES ($1, 'energy', now() - ($2 || ' hours')::interval, $3, 'Wh', $4, now())",
        )
        .bind(id)
        .bind((i + 1).to_string())
        .bind(100.0 + i as f64 * 50.0)
        .bind(b)
        .execute(&app.state.db)
        .await
        .unwrap();
    }

    // Les sources reçues distinguent les deux topics du même équipement.
    let (s, sources, _) = app
        .call(Method::GET, "/api/measurements/sources", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{sources}");
    let entries: Vec<&Value> = sources
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["device_id"].as_str() == Some(id.to_string().as_str()))
        .collect();
    assert_eq!(entries.len(), 2, "{sources}");
    let topics: Vec<&str> = entries.iter().map(|x| x["topic"].as_str().unwrap()).collect();
    assert!(topics.contains(&"wattmetre/solaire"), "{topics:?}");
    assert!(topics.contains(&"wattmetre/Linky"), "{topics:?}");

    // Rôle avec un topic valide : accepté et repris tel quel dans le résumé.
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/energy",
            Some(&admin),
            Some(json!({"roles": {"pv_energy_total": {"device_id": id, "kind": "energy", "topic": "wattmetre/solaire"}}})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, summary, _) = app.call(Method::GET, "/api/energy/summary", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK, "{summary}");
    assert_eq!(summary["roles"]["pv_energy_total"]["topic"], "wattmetre/solaire");

    // Topic inconnu sur cet équipement : 422.
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/energy",
            Some(&admin),
            Some(json!({"roles": {"pv_energy_total": {"device_id": id, "kind": "energy", "topic": "wattmetre/inconnu"}}})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // Rétrocompatibilité : un rôle sans topic reste accepté et non sérialisé.
    let (s, body, _) = app
        .call(
            Method::PUT,
            "/api/settings/energy",
            Some(&admin),
            Some(json!({"roles": {"pv_energy_total": {"device_id": id, "kind": "energy"}}})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, summary, _) = app.call(Method::GET, "/api/energy/summary", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK, "{summary}");
    assert!(summary["roles"]["pv_energy_total"]["topic"].is_null(), "{summary}");
}

#[sqlx::test(migrations = "./migrations")]
async fn measurement_sources_hide_stale_sources(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;

    let (s, device, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({"name": "compteur", "kind": "sensor"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{device}");
    let id: Uuid = device["id"].as_str().unwrap().parse().unwrap();
    let decoder = json!({"format": "json", "fields": [{"path": "v", "kind": "power"}]});
    let mut bindings = Vec::new();
    for topic in [
        "compteur/actif",
        "compteur/supprime",
        "compteur/desactive",
        "compteur/ancien",
    ] {
        let (s, b, _) = app
            .call(
                Method::POST,
                &format!("/api/devices/{id}/bindings"),
                Some(&admin),
                Some(json!({"topic": topic, "decoder": decoder, "stale_after_seconds": 600})),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{b}");
        bindings.push(Uuid::parse_str(b["id"].as_str().unwrap()).unwrap());
    }
    // Une mesure par liaison ; celle de « compteur/ancien » date de 30 jours.
    for (i, (b, age_hours)) in bindings.iter().zip([1, 2, 3, 30 * 24]).enumerate() {
        sqlx::query(
            "INSERT INTO measurements (device_id, kind, ts, value, unit, binding_id, received_at)
             VALUES ($1, 'power', now() - ($2 || ' hours')::interval - ($3 || ' seconds')::interval, 10, 'W', $4, now())",
        )
        .bind(id)
        .bind(age_hours.to_string())
        .bind(i.to_string())
        .bind(b)
        .execute(&app.state.db)
        .await
        .unwrap();
    }
    // Liaison supprimée (ses mesures restent en base) et liaison désactivée.
    sqlx::query("DELETE FROM mqtt_bindings WHERE id = $1")
        .bind(bindings[1])
        .execute(&app.state.db)
        .await
        .unwrap();
    sqlx::query("UPDATE mqtt_bindings SET enabled = FALSE WHERE id = $1")
        .bind(bindings[2])
        .execute(&app.state.db)
        .await
        .unwrap();

    let (s, sources, _) = app
        .call(Method::GET, "/api/measurements/sources", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{sources}");
    let entries: Vec<&Value> = sources
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["device_id"].as_str() == Some(id.to_string().as_str()))
        .collect();
    assert_eq!(entries.len(), 1, "{sources}");
    assert_eq!(entries[0]["topic"], "compteur/actif");
}
