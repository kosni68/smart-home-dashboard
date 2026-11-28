//! Authentification, sessions, droits, CSRF, validation, double authentification, scanner réseau.

use crate::common::*;

#[sqlx::test(migrations = "./migrations")]
async fn health_and_readiness(pool: PgPool) {
    let app = setup(pool).await;
    let (s, body, _) = app.call(Method::GET, "/health", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    let (s, body, _) = app.call(Method::GET, "/ready", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["checks"]["database"], "ok");
}

#[sqlx::test(migrations = "./migrations")]
async fn protected_routes_require_authentication(pool: PgPool) {
    let app = setup(pool).await;
    for uri in [
        "/api/sensors",
        "/api/overview",
        "/api/cameras",
        "/api/events",
        "/api/system/health",
    ] {
        let (s, body, _) = app.call(Method::GET, uri, None, None).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(body["error"]["code"], "unauthorized");
    }
    let (s, _, _) = app.call(Method::GET, "/api/auth/media", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "flux vidéo protégés");
}

#[sqlx::test(migrations = "./migrations")]
async fn anonymous_read_mode_is_read_only(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/settings/security",
            Some(&admin),
            Some(json!({"anonymous_read": true})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = app.call(Method::GET, "/api/sensors", None, None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = app
        .call(Method::POST, "/api/rooms", None, Some(json!({"name": "Garage"})))
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "./migrations")]
async fn login_logout_and_session_revocation(pool: PgPool) {
    let app = setup(pool).await;
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({"username": "admin", "password": "mauvais"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "invalid_credentials");

    let (s, body, cookie) = app
        .call(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({"username": "admin", "password": ADMIN_PASSWORD})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["user"]["role"], "admin");
    let raw_cookie = cookie.unwrap();
    assert!(raw_cookie.contains("HttpOnly") && raw_cookie.contains("SameSite=Strict"));
    let cookie = raw_cookie.split(';').next().unwrap().to_string();

    let token = cookie.split('=').nth(1).unwrap();
    let stored: String = sqlx::query_scalar("SELECT token_hash FROM sessions LIMIT 1")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_ne!(stored, token, "le jeton n'est jamais stocké en clair");

    let (s, me, _) = app.call(Method::GET, "/api/auth/me", Some(&cookie), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(me["user"]["username"], "admin");

    let (s, _, _) = app.call(Method::POST, "/api/auth/logout", Some(&cookie), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = app.call(Method::GET, "/api/sensors", Some(&cookie), None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "session révoquée");
}

#[sqlx::test(migrations = "./migrations")]
async fn repeated_login_failures_are_throttled(pool: PgPool) {
    let app = setup(pool).await;
    for _ in 0..5 {
        let (s, _, _) = app
            .call(
                Method::POST,
                "/api/auth/login",
                None,
                Some(json!({"username": "admin", "password": "faux"})),
            )
            .await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
    }
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({"username": "admin", "password": ADMIN_PASSWORD})),
        )
        .await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
}

#[sqlx::test(migrations = "./migrations")]
async fn viewers_cannot_modify_configuration(pool: PgPool) {
    let app = setup(pool).await;
    let viewer = app.viewer().await;
    let admin = app.admin().await;
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/rooms",
            Some(&viewer),
            Some(json!({"name": "Garage"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app
        .call(Method::PUT, "/api/settings/general", Some(&viewer), Some(json!({})))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app
        .call(Method::GET, "/api/mqtt/diagnostics", Some(&viewer), None)
        .await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "les payloads MQTT sont réservés aux administrateurs"
    );
    let (s, room, _) = app
        .call(
            Method::POST,
            "/api/rooms",
            Some(&admin),
            Some(json!({"name": "Garage"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(room["name"], "Garage");
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/rooms",
            Some(&admin),
            Some(json!({"name": "Garage"})),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "nom de pièce unique");
}

#[sqlx::test(migrations = "./migrations")]
async fn cross_origin_mutations_are_rejected(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/rooms")
        .header(header::HOST, "dashboard.local")
        .header(header::ORIGIN, "http://malveillant.example")
        .header(header::COOKIE, &admin)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"name": "Piège"}).to_string()))
        .unwrap();
    let resp = app.router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "./migrations")]
async fn validation_errors_are_reported_per_field(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let (_, device, _) = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&admin),
            Some(json!({"name": "X", "kind": "sensor"})),
        )
        .await;
    let id = device["id"].as_str().unwrap();
    let (s, body, _) = app
        .call(
            Method::POST,
            &format!("/api/devices/{id}/bindings"),
            Some(&admin),
            Some(json!({"topic": "a/#/b", "decoder": {"format": "json", "fields": []}, "stale_after_seconds": 1})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let fields: Vec<&str> = body["error"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["field"].as_str().unwrap())
        .collect();
    assert!(
        fields.contains(&"topic") && fields.contains(&"decoder.fields") && fields.contains(&"stale_after_seconds"),
        "{fields:?}"
    );
    let (s, body, _) = app
        .call(Method::POST, "/api/devices", Some(&admin), Some(json!({"name": "X"})))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
}

fn totp_code(secret: &str, offset: i64) -> String {
    use smart_home::totp::{base32_decode, hotp, step_at};
    let step = step_at(Utc::now()) + offset;
    format!("{:06}", hotp(&base32_decode(secret).unwrap(), step as u64))
}

#[sqlx::test(migrations = "./migrations")]
async fn two_factor_authentication(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let (_, status, _) = app.call(Method::GET, "/api/auth/totp", Some(&admin), None).await;
    assert_eq!(status["enabled"], false);

    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/auth/totp/setup",
            Some(&admin),
            Some(json!({"password": "faux"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "mot de passe exigé");
    let (s, setup, _) = app
        .call(
            Method::POST,
            "/api/auth/totp/setup",
            Some(&admin),
            Some(json!({"password": ADMIN_PASSWORD})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{setup}");
    let secret = setup["secret"].as_str().unwrap().to_string();
    assert!(setup["otpauth_uri"].as_str().unwrap().contains(&secret));
    assert!(
        setup["qr_svg"].as_str().unwrap().starts_with("<?xml") || setup["qr_svg"].as_str().unwrap().contains("<svg")
    );
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/auth/totp/enable",
            Some(&admin),
            Some(json!({"code": "000000"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let first_code = totp_code(&secret, 0);
    let (s, enabled, _) = app
        .call(
            Method::POST,
            "/api/auth/totp/enable",
            Some(&admin),
            Some(json!({"code": first_code})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{enabled}");
    let recovery: Vec<String> = serde_json::from_value(enabled["recovery_codes"].clone()).unwrap();
    assert_eq!(recovery.len(), 10);
    let (_, users, _) = app.call(Method::GET, "/api/users", Some(&admin), None).await;
    assert!(
        users
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["username"] == "admin" && u["totp_enabled"] == true)
    );

    // Connexion en deux étapes : pas de session après le seul mot de passe.
    let login = || {
        app.call(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({"username": "admin", "password": ADMIN_PASSWORD})),
        )
    };
    let (s, step1, cookie) = login().await;
    assert_eq!(s, StatusCode::OK);
    assert!(step1["user"].is_null() && cookie.is_none());
    let challenge = step1["totp_challenge"].as_str().unwrap().to_string();
    let second = |challenge: String, code: String| {
        app.call(
            Method::POST,
            "/api/auth/login/totp",
            None,
            Some(json!({"challenge": challenge, "code": code})),
        )
    };
    let (s, _, _) = second(challenge.clone(), first_code).await;
    assert_eq!(
        s,
        StatusCode::UNPROCESSABLE_ENTITY,
        "code déjà utilisé à l'activation : pas de rejeu"
    );
    let (s, me, cookie) = second(challenge.clone(), totp_code(&secret, 1)).await;
    assert_eq!(s, StatusCode::OK, "{me}");
    assert_eq!(me["user"]["username"], "admin");
    let session = cookie.unwrap().split(';').next().unwrap().to_string();
    let (s, _, _) = app.call(Method::GET, "/api/auth/totp", Some(&session), None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = second(challenge, totp_code(&secret, 1)).await;
    assert_eq!(s, StatusCode::CONFLICT, "défi consommé");

    // Code de secours : valable une seule fois.
    let (_, step1, _) = login().await;
    let challenge = step1["totp_challenge"].as_str().unwrap().to_string();
    let (s, _, cookie) = second(challenge, recovery[0].to_uppercase()).await;
    assert_eq!(s, StatusCode::OK);
    assert!(cookie.is_some());
    let (_, step1, _) = login().await;
    let challenge = step1["totp_challenge"].as_str().unwrap().to_string();
    let (s, _, _) = second(challenge, recovery[0].clone()).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, status, _) = app.call(Method::GET, "/api/auth/totp", Some(&session), None).await;
    assert_eq!(status["recovery_codes_left"], 9);

    // Un administrateur réinitialise la double authentification d'un autre compte.
    let viewer = app.viewer().await;
    let (_, setup, _) = app
        .call(
            Method::POST,
            "/api/auth/totp/setup",
            Some(&viewer),
            Some(json!({"password": VIEWER_PASSWORD})),
        )
        .await;
    let viewer_secret = setup["secret"].as_str().unwrap().to_string();
    app.call(
        Method::POST,
        "/api/auth/totp/enable",
        Some(&viewer),
        Some(json!({"code": totp_code(&viewer_secret, 0)})),
    )
    .await;
    let (_, users, _) = app.call(Method::GET, "/api/users", Some(&session), None).await;
    let viewer_id = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "lecteur")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/users/{viewer_id}/reset-totp"),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/users/{viewer_id}/reset-totp"),
            Some(&session),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    app.viewer().await; // connexion directe par mot de passe

    // Désactivation : mot de passe et code requis.
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/auth/totp/disable",
            Some(&session),
            Some(json!({"password": ADMIN_PASSWORD, "code": "123456"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/auth/totp/disable",
            Some(&session),
            Some(json!({"password": ADMIN_PASSWORD, "code": recovery[1]})),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    app.admin().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn network_scan_is_limited_to_admins_and_allowed_networks(pool: PgPool) {
    // 192.0.2.0/24 (documentation) : aucune machine ne répond.
    let app = setup_with(pool, &[("ALLOWED_NETWORKS", "192.168.1.0/24,192.0.2.0/24")]).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (s, _, _) = app.call(Method::GET, "/api/network/scan", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/network/scan",
            Some(&viewer),
            Some(json!({"target": "192.0.2.10"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    let (s, body, _) = app.call(Method::GET, "/api/network/scan", Some(&admin), None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(body["scan"].is_null());
    // Réseau du broker MQTT (192.168.1.171) en premier.
    assert_eq!(body["suggestions"], json!(["192.168.1.0/24", "192.0.2.0/24"]));
    assert_eq!(body["max_hosts"], 1024);

    for target in ["8.8.8.8", "127.0.0.1", "10.0.0.0/8", "192.0.2.50-10", "pas une adresse"] {
        let (s, body, _) = app
            .call(
                Method::POST,
                "/api/network/scan",
                Some(&admin),
                Some(json!({ "target": target })),
            )
            .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{target} : {body}");
        assert_eq!(body["error"]["fields"][0]["field"], "target");
    }

    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/network/scan",
            Some(&admin),
            Some(json!({"target": "192.0.2.10-12"})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["state"], "running");
    assert_eq!(body["total"], 3);
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/network/scan",
            Some(&admin),
            Some(json!({"target": "192.0.2.20"})),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT);

    let (s, _, _) = app.call(Method::DELETE, "/api/network/scan", Some(&admin), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, body, _) = app.call(Method::GET, "/api/network/scan", Some(&admin), None).await;
    assert_eq!(body["scan"]["state"], "cancelled");
    assert_eq!(body["scan"]["target"], "192.0.2.10-12");
    let (s, _, _) = app
        .call(
            Method::POST,
            "/api/network/scan",
            Some(&admin),
            Some(json!({"target": "192.0.2.20"})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED);
    app.call(Method::DELETE, "/api/network/scan", Some(&admin), None).await;
}
