//! Caméras : identifiants, pré-enregistrement, enregistrements, analyse du mouvement, chronologie, favoris.

use crate::common::*;

#[sqlx::test(migrations = "./migrations")]
async fn http_mjpeg_cameras_are_accepted(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let (s, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(json!({"name": "ESP32", "stream_url": "http://user:Secret42@192.168.1.196:81/stream"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{cam}");
    assert_eq!(cam["stream_url"], "http://192.168.1.196:81/stream");
    assert_eq!(cam["has_credentials"], true);
    assert!(!cam.to_string().contains("Secret42"));
}

#[sqlx::test(migrations = "./migrations")]
async fn camera_credentials_are_never_exposed(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    for url in [
        "rtsp://127.0.0.1/stream",
        "rtsp://169.254.169.254/x",
        "rtsp://10.1.2.3/x",
        // Flux HTTP admis, mais soumis à la même politique réseau.
        "http://169.254.169.254/latest/meta-data",
        "http://10.1.2.3:81/stream",
        "ftp://192.168.1.196/x",
    ] {
        let (s, _, _) = app
            .call(
                Method::POST,
                "/api/cameras",
                Some(&admin),
                Some(json!({"name": "C", "stream_url": url})),
            )
            .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{url} doit être refusée");
    }
    let (s, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(json!({"name": "Entrée", "stream_url": "rtsp://admin:SuperSecret42@192.168.1.196:554/stream1"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{cam}");
    assert_eq!(cam["stream_url"], "rtsp://192.168.1.196:554/stream1");
    assert_eq!(cam["has_credentials"], true);
    assert!(!cam.to_string().contains("SuperSecret42"));

    let stored: String = sqlx::query_scalar("SELECT stream_url FROM cameras")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert!(!stored.contains("SuperSecret42"));
    let ciphertext: Vec<u8> = sqlx::query_scalar("SELECT ciphertext FROM secrets")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert!(
        !String::from_utf8_lossy(&ciphertext).contains("SuperSecret42"),
        "secret chiffré en base"
    );

    let (s, list, _) = app.call(Method::GET, "/api/cameras", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(list[0].get("stream_url").is_none(), "pas d'URL pour les lecteurs");
    assert!(list[0]["path_name"].as_str().unwrap().starts_with("cam-"));
    let (s, _, _) = app.call(Method::GET, "/api/auth/media", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
}

/// Appel du crochet de fin de morceau, comme le fait la passerelle vidéo.
async fn segment_hook(app: &TestApp, query: &str, token: Option<&str>) -> StatusCode {
    let mut req = Request::builder()
        .uri(format!("/api/internal/recording-segments?{query}"))
        .header(header::HOST, "mediamtx");
    if let Some(t) = token {
        req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let resp = app
        .router
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    resp.status()
}

#[sqlx::test(migrations = "./migrations")]
async fn pre_recording_hook_keeps_only_segments_of_recordings(pool: PgPool) {
    let app = setup(pool).await;
    // Enregistrement de 30 s, pré-enregistrement compris.
    let started = Utc::now() - chrono::Duration::seconds(120);
    sqlx::query(
        "INSERT INTO recordings (id, camera_id, path_name, started_at, ends_at, status, reason, source)
         VALUES ($1, NULL, 'cam-abc-rec', $2, $3, 'completed', 'Mouvement', 'test')",
    )
    .bind(Uuid::new_v4())
    .bind(started)
    .bind(started + chrono::Duration::seconds(30))
    .execute(&app.state.db)
    .await
    .unwrap();
    let t = started.timestamp();
    let token = smart_home::cameras::mediamtx::hook_token(app.state.config.secret_key.expose());
    let good = Some(token.as_str());
    let query = |end: i64| format!("path=cam-abc-pre&end={end}&duration=4.016");

    assert_eq!(segment_hook(&app, &query(t + 2), good).await, StatusCode::OK, "début");
    assert_eq!(segment_hook(&app, &query(t + 20), good).await, StatusCode::OK);
    assert_eq!(
        segment_hook(&app, &query(t - 5), good).await,
        StatusCode::NOT_FOUND,
        "avant"
    );
    assert_eq!(
        segment_hook(&app, &query(t + 40), good).await,
        StatusCode::NOT_FOUND,
        "après"
    );
    assert_eq!(
        segment_hook(&app, "path=cam-xyz-pre&end=0", good).await,
        StatusCode::NOT_FOUND,
        "autre caméra"
    );
    assert_eq!(
        segment_hook(&app, &query(t + 20).replace("-pre", ""), good).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        segment_hook(&app, &query(t + 20), Some("jeton-faux")).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(segment_hook(&app, &query(t + 20), None).await, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "./migrations")]
async fn recordings_require_activation_and_a_gateway(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let (s, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(json!({"name": "Entrée", "stream_url": "rtsp://192.168.1.196:554/stream1"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{cam}");
    let id = cam["id"].as_str().unwrap().to_string();
    assert!(cam["status"]["recording_until"].is_null());

    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/cameras/{id}/record"),
            Some(&admin),
            Some(json!({})),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "enregistrement désactivé par défaut");
    let (s, body, _) = app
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
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, _, _) = app
        .call(
            Method::POST,
            &format!("/api/cameras/{id}/record"),
            Some(&admin),
            Some(json!({"seconds": 30})),
        )
        .await;
    assert_eq!(
        s,
        StatusCode::SERVICE_UNAVAILABLE,
        "passerelle vidéo désactivée dans les tests"
    );
    let (s, list, _) = app.call(Method::GET, "/api/recordings", Some(&admin), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list["items"].as_array().unwrap().len(), 0);

    // Relecture : session requise, enregistrement existant, passerelle active.
    let started = Utc::now() - chrono::Duration::seconds(120);
    let recording = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recordings (id, camera_id, path_name, started_at, ends_at, status, reason, source)
         VALUES ($1, NULL, 'cam-abc-rec', $2, $3, 'completed', 'Mouvement', 'test')",
    )
    .bind(recording)
    .bind(started)
    .bind(started + chrono::Duration::seconds(30))
    .execute(&app.state.db)
    .await
    .unwrap();
    let video = format!("/api/recordings/{recording}/video");
    let (s, _, _) = app.call(Method::GET, &video, None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, _) = app
        .call(
            Method::GET,
            &format!("/api/recordings/{}/video", Uuid::new_v4()),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _, _) = app.call(Method::GET, &video, Some(&admin), None).await;
    assert_eq!(
        s,
        StatusCode::SERVICE_UNAVAILABLE,
        "passerelle vidéo désactivée dans les tests"
    );

    // Suppression individuelle : administrateurs, enregistrement terminé.
    let viewer = app.viewer().await;
    let one = format!("/api/recordings/{recording}");
    let (s, _, _) = app.call(Method::DELETE, &one, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app
        .call(
            Method::DELETE,
            &format!("/api/recordings/{}", Uuid::new_v4()),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let running = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recordings (id, camera_id, path_name, started_at, ends_at, status, reason, source)
         VALUES ($1, NULL, 'cam-abc-rec', now(), now() + interval '30 seconds', 'recording', 'Mouvement', 'test')",
    )
    .bind(running)
    .execute(&app.state.db)
    .await
    .unwrap();
    let (s, body, _) = app
        .call(
            Method::DELETE,
            &format!("/api/recordings/{running}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let (s, _, _) = app.call(Method::DELETE, &one, Some(&admin), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, list, _) = app.call(Method::GET, "/api/recordings", Some(&admin), None).await;
    let ids: Vec<&str> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["id"].as_str())
        .collect();
    assert_eq!(ids, vec![running.to_string().as_str()]);
    let (s, _, _) = app.call(Method::GET, &video, Some(&admin), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    let definition = |camera: &str| {
        json!({"name": "Vidéo sur alerte", "enabled": false, "min_interval_seconds": 60, "definition": {
            "trigger": {"type": "alert"},
            "actions": [{"type": "record_camera", "camera_id": camera, "seconds": 120}]
        }})
    };
    let (_, valid, _) = app
        .call(
            Method::POST,
            "/api/automations/validate",
            Some(&admin),
            Some(definition(&id)),
        )
        .await;
    assert_eq!(valid["valid"], true, "{valid}");
    let (_, invalid, _) = app
        .call(
            Method::POST,
            "/api/automations/validate",
            Some(&admin),
            Some(definition(&Uuid::new_v4().to_string())),
        )
        .await;
    assert_eq!(invalid["valid"], false);
}

#[sqlx::test(migrations = "./migrations")]
async fn camera_motion_analysis(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let camera = |extra: Value| {
        let mut body = json!({"name": "Jardin", "stream_url": "rtsp://192.168.1.196:554/stream1"});
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        body
    };
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(camera(json!({"motion_detection": true, "onvif_enabled": true}))),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["fields"][0]["field"], "motion_detection");
    let (s, body, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(camera(json!({"motion_detection": true, "motion_sensitivity": 101}))),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["fields"][0]["field"], "motion_sensitivity");

    let (s, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(camera(json!({"motion_detection": true, "motion_sensitivity": 70}))),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{cam}");
    assert_eq!(cam["motion_detection"], true);
    assert_eq!(cam["motion_sensitivity"], 70);
    let id = cam["id"].as_str().unwrap().to_string();
    let (_, plain, _) = app
        .call(Method::POST, "/api/cameras", Some(&admin), Some(camera(json!({}))))
        .await;
    assert_eq!(plain["motion_detection"], false);
    assert_eq!(plain["motion_sensitivity"], 50);

    // Mouvement et photo : possibles par l'analyse de l'image ; personne : ONVIF requis.
    let validate = |event: &str| {
        json!({"name": "Jardin", "enabled": true, "min_interval_seconds": 60, "definition": {
            "trigger": {"type": "camera", "camera_id": id, "event": event},
            "actions": [{"type": "notify", "message": "{camera}", "photo": {"from": "camera", "camera_id": id}}]
        }})
    };
    let (_, valid, _) = app
        .call(
            Method::POST,
            "/api/automations/validate",
            Some(&admin),
            Some(validate("motion")),
        )
        .await;
    assert_eq!(valid["valid"], true, "{valid}");
    let (_, invalid, _) = app
        .call(
            Method::POST,
            "/api/automations/validate",
            Some(&admin),
            Some(validate("person")),
        )
        .await;
    assert_eq!(invalid["valid"], false);
    assert_eq!(invalid["errors"][0]["field"], "definition.trigger.camera_id");

    // Sans image analysée récente, la photo est refusée proprement.
    let id: Uuid = id.parse().unwrap();
    let err = smart_home::cameras::detection::snapshot(&app.state, id)
        .await
        .unwrap_err();
    assert!(err.contains("aucune image récente"), "{err}");
}

#[sqlx::test(migrations = "./migrations")]
async fn camera_timeline_lists_detections_and_recordings(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (s, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(json!({"name": "Entrée", "stream_url": "rtsp://192.168.1.196:554/stream1"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{cam}");
    let camera_id: Uuid = cam["id"].as_str().unwrap().parse().unwrap();
    app.call(Method::PUT, "/api/house", Some(&admin), Some(json!({"mode": "away"})))
        .await;

    let start = Utc::now() - chrono::Duration::minutes(5);
    use smart_home::cameras::{onvif::Detection, timeline};
    // Sans ONVIF, pas de photo : la détection est tout de même enregistrée.
    timeline::record_start(app.state.clone(), camera_id, Detection::Person, start).await;
    timeline::record_end(
        app.state.db.clone(),
        camera_id,
        Some(Detection::Person),
        start + chrono::Duration::seconds(40),
    )
    .await;
    sqlx::query(
        "INSERT INTO recordings (id, camera_id, path_name, started_at, ends_at, stopped_at, status, reason, source)
         VALUES ($1, $2, 'cam-rec', $3, $4, $4, 'completed', 'Scénario', 'test')",
    )
    .bind(Uuid::new_v4())
    .bind(camera_id)
    .bind(start)
    .bind(start + chrono::Duration::seconds(60))
    .execute(&app.state.db)
    .await
    .unwrap();

    let (s, _, _) = app.call(Method::GET, "/api/cameras/timeline", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, day, _) = app
        .call(Method::GET, "/api/cameras/timeline", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{day}");
    let detection = &day["detections"][0];
    assert_eq!(detection["detection"], "person");
    assert_eq!(detection["house_mode"], "away");
    assert_eq!(detection["has_snapshot"], false);
    assert!(detection["ended_at"].is_string());
    assert_eq!(day["recordings"][0]["status"], "completed");
    let (_, other, _) = app
        .call(
            Method::GET,
            &format!("/api/cameras/timeline?date=2020-01-01&camera_id={camera_id}"),
            Some(&viewer),
            None,
        )
        .await;
    assert!(other["detections"].as_array().unwrap().is_empty());

    let id = detection["id"].as_i64().unwrap();
    let uri = format!("/api/cameras/detections/{id}/snapshot");
    let (s, _, _) = app.call(Method::GET, &uri, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "pas de photo");
    sqlx::query("UPDATE camera_detections SET snapshot = $2 WHERE id = $1")
        .bind(id)
        .bind(vec![0xFF_u8, 0xD8, 0xFF])
        .execute(&app.state.db)
        .await
        .unwrap();
    let (s, _, _) = app.call(Method::GET, &uri, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn timeline_detections_can_be_favorited_and_deleted(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (_, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(json!({"name": "Entrée", "stream_url": "rtsp://192.168.1.196:554/stream1"})),
        )
        .await;
    let camera_id: Uuid = cam["id"].as_str().unwrap().parse().unwrap();
    use smart_home::cameras::{onvif::Detection, timeline};
    let old = Utc::now() - chrono::Duration::days(30);
    timeline::record_start(app.state.clone(), camera_id, Detection::Person, old).await;
    timeline::record_start(
        app.state.clone(),
        camera_id,
        Detection::Motion,
        old + chrono::Duration::hours(2),
    )
    .await;
    // Vidéo démarrée 10 s après la première détection, et une autre sans rapport.
    for start in [old + chrono::Duration::seconds(10), old + chrono::Duration::hours(5)] {
        sqlx::query(
            "INSERT INTO recordings (id, camera_id, path_name, started_at, ends_at, stopped_at, status, reason, source)
             VALUES ($1, $2, 'cam-rec', $3, $4, $4, 'completed', 'Scénario', 'test')",
        )
        .bind(Uuid::new_v4())
        .bind(camera_id)
        .bind(start)
        .bind(start + chrono::Duration::seconds(60))
        .execute(&app.state.db)
        .await
        .unwrap();
    }
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM camera_detections ORDER BY started_at")
        .fetch_all(&app.state.db)
        .await
        .unwrap();
    let (person, motion) = (ids[0], ids[1]);

    // Favoris : tout utilisateur connecté, pas l'invité du mode kiosque.
    let favorite = format!("/api/cameras/detections/{person}/favorite");
    let (s, _, _) = app
        .call(Method::PUT, &favorite, None, Some(json!({"favorite": true})))
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, _) = app
        .call(
            Method::PUT,
            "/api/cameras/detections/999999/favorite",
            Some(&viewer),
            Some(json!({"favorite": true})),
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, row, _) = app
        .call(Method::PUT, &favorite, Some(&viewer), Some(json!({"favorite": true})))
        .await;
    assert_eq!(s, StatusCode::OK, "{row}");
    assert_eq!(row["favorite"], true);
    assert_eq!(row["detection"], "person");

    let (s, favorites, _) = app
        .call(Method::GET, "/api/cameras/favorites", Some(&viewer), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{favorites}");
    let detections = favorites["detections"].as_array().unwrap();
    assert_eq!(detections.len(), 1);
    assert_eq!(detections[0]["id"], person);
    assert_eq!(
        favorites["recordings"].as_array().unwrap().len(),
        1,
        "seule la vidéo qui couvre le favori : {favorites}"
    );
    let (_, other, _) = app
        .call(
            Method::GET,
            &format!("/api/cameras/favorites?camera_id={}", Uuid::new_v4()),
            Some(&viewer),
            None,
        )
        .await;
    assert!(other["detections"].as_array().unwrap().is_empty());

    // La purge de la durée de conservation épargne les favoris.
    assert_eq!(timeline::purge(&app.state.db, 7).await.unwrap(), 1);
    let left: Vec<i64> = sqlx::query_scalar("SELECT id FROM camera_detections")
        .fetch_all(&app.state.db)
        .await
        .unwrap();
    assert_eq!(left, vec![person]);
    let (s, _, _) = app
        .call(
            Method::DELETE,
            &format!("/api/cameras/detections/{motion}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "déjà purgée");

    // Suppression : administrateurs ; la vidéo qui ne couvre plus aucune
    // détection est effacée avec elle, pas l'autre.
    let one = format!("/api/cameras/detections/{person}");
    let (s, _, _) = app.call(Method::DELETE, &one, Some(&viewer), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = app.call(Method::DELETE, &one, Some(&admin), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, favorites, _) = app
        .call(Method::GET, "/api/cameras/favorites", Some(&viewer), None)
        .await;
    assert!(favorites["detections"].as_array().unwrap().is_empty());
    let recordings: i64 = sqlx::query_scalar("SELECT count(*) FROM recordings")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(recordings, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn favorite_videos_are_copied_and_selections_handled(pool: PgPool) {
    let app = setup(pool).await;
    let admin = app.admin().await;
    let viewer = app.viewer().await;
    let (_, cam, _) = app
        .call(
            Method::POST,
            "/api/cameras",
            Some(&admin),
            Some(json!({"name": "Entrée", "stream_url": "rtsp://192.168.1.196:554/stream1"})),
        )
        .await;
    let camera_id: Uuid = cam["id"].as_str().unwrap().parse().unwrap();
    use smart_home::cameras::{onvif::Detection, recording, saved, timeline};
    let old = Utc::now() - chrono::Duration::days(30);
    // Deux détections couvertes par la même vidéo, une troisième par une autre.
    for at in [
        old,
        old + chrono::Duration::seconds(20),
        old + chrono::Duration::hours(1),
    ] {
        timeline::record_start(app.state.clone(), camera_id, Detection::Person, at).await;
    }
    let (shared, single) = (Uuid::new_v4(), Uuid::new_v4());
    for (id, start) in [
        (shared, old + chrono::Duration::seconds(10)),
        (single, old + chrono::Duration::hours(1)),
    ] {
        sqlx::query(
            "INSERT INTO recordings (id, camera_id, path_name, started_at, ends_at, stopped_at, status, reason, source)
             VALUES ($1, $2, 'cam-rec', $3, $4, $4, 'completed', 'Scénario', 'test')",
        )
        .bind(id)
        .bind(camera_id)
        .bind(start)
        .bind(start + chrono::Duration::seconds(60))
        .execute(&app.state.db)
        .await
        .unwrap();
    }
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM camera_detections ORDER BY started_at")
        .fetch_all(&app.state.db)
        .await
        .unwrap();
    let (first, second, third) = (ids[0], ids[1], ids[2]);
    let dir = app.state.config.saved_videos_dir.clone();
    let copy = dir.join(format!("{shared}.mp4"));
    let saved_bytes = |id: Uuid| {
        let db = app.state.db.clone();
        async move {
            sqlx::query_scalar::<_, Option<i64>>("SELECT saved_bytes FROM recordings WHERE id = $1")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };

    // Copie simulée (pas de passerelle dans les tests), préparée avant toute
    // synchronisation : celles lancées en tâche de fond la trouvent cohérente.
    let fake_copy = || {
        let db = app.state.db.clone();
        let (dir, copy) = (dir.clone(), copy.clone());
        async move {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&copy, b"\"copie\"").unwrap();
            sqlx::query("UPDATE recordings SET saved_bytes = 7 WHERE id = $1")
                .bind(shared)
                .execute(&db)
                .await
                .unwrap();
        }
    };
    fake_copy().await;

    // Favoris groupés : sélection validée, détections inconnues ignorées.
    let favorite = |ids: Value, favorite: bool| json!({"ids": ids, "favorite": favorite});
    let uri = "/api/cameras/detections/favorite";
    let (s, _, _) = app
        .call(Method::PUT, uri, Some(&viewer), Some(favorite(json!([]), true)))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let too_many: Vec<i64> = (1..=501).collect();
    let (s, _, _) = app
        .call(Method::PUT, uri, Some(&viewer), Some(favorite(json!(too_many), true)))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, rows, _) = app
        .call(
            Method::PUT,
            uri,
            Some(&viewer),
            Some(favorite(json!([first, 999_999, first]), true)),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{rows}");
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["favorite"], true);
    saved::sync(&app.state).await;
    assert_eq!(saved_bytes(shared).await, Some(7), "copie d'un favori gardée");

    // Copie servie à la place de la passerelle, jamais purgée.
    let (s, video, _) = app
        .call(
            Method::GET,
            &format!("/api/recordings/{shared}/video"),
            Some(&viewer),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(video, "copie");
    let (_, favorites, _) = app
        .call(Method::GET, "/api/cameras/favorites", Some(&viewer), None)
        .await;
    assert_eq!(favorites["recordings"][0]["saved_bytes"], 7);
    assert_eq!(
        recording::purge(&app.state.db, 7).await.unwrap(),
        1,
        "seule la vidéo non copiée"
    );
    assert_eq!(saved_bytes(shared).await, Some(7));

    // Fichiers inconnus du dossier : seules les copies orphelines sont effacées.
    let orphan = dir.join(format!("{}.mp4", Uuid::new_v4()));
    std::fs::write(&orphan, b"x").unwrap();
    std::fs::write(dir.join("notes.txt"), b"x").unwrap();
    saved::sync(&app.state).await;
    assert!(copy.exists() && !orphan.exists() && dir.join("notes.txt").exists());

    // Copie absente (base restaurée sans le volume) : à refaire.
    std::fs::remove_file(&copy).unwrap();
    saved::sync(&app.state).await;
    assert_eq!(saved_bytes(shared).await, None);

    // Plus de favori : copie effacée.
    fake_copy().await;
    let (s, _, _) = app
        .call(Method::PUT, uri, Some(&viewer), Some(favorite(json!([first]), false)))
        .await;
    assert_eq!(s, StatusCode::OK);
    saved::sync(&app.state).await;
    assert_eq!(saved_bytes(shared).await, None);
    assert!(!copy.exists());

    // Suppression groupée : administrateurs ; la vidéo partagée reste tant
    // qu'elle couvre une détection.
    let delete = |ids: Value| json!({ "ids": ids });
    let bulk = "/api/cameras/detections/delete";
    let (s, _, _) = app
        .call(Method::POST, bulk, Some(&viewer), Some(delete(json!([first]))))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body, _) = app
        .call(Method::POST, bulk, Some(&admin), Some(delete(json!([first]))))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body, json!({"deleted": 1, "videos": 0}));
    let (_, body, _) = app
        .call(
            Method::POST,
            bulk,
            Some(&admin),
            Some(delete(json!([second, third, 999_999]))),
        )
        .await;
    assert_eq!(
        body,
        json!({"deleted": 2, "videos": 1}),
        "vidéo partagée effacée, l'autre déjà purgée"
    );
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM recordings")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(left, 0);
    let _ = std::fs::remove_dir_all(&dir);
}
