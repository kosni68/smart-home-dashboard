//! Export de la configuration (secrets chiffrés sur demande).

use super::*;

pub async fn export(state: &AppState, passphrase: Option<&str>) -> AppResult<ConfigFile> {
    let db = &state.db;
    let current = state.settings.get();
    let settings = Section::ALL
        .into_iter()
        .map(|s| (s.as_str().to_string(), section_value(&current, s)))
        .collect();
    let rooms = rooms::list(db)
        .await?
        .into_iter()
        .map(|r| RoomEntry {
            id: r.id,
            name: r.name,
            icon: r.icon,
            sort_order: r.sort_order,
        })
        .collect();

    let mut bindings: HashMap<Uuid, Vec<BindingEntry>> = HashMap::new();
    for b in devices::list_bindings(db, None).await? {
        bindings.entry(b.device_id).or_default().push(BindingEntry {
            id: b.id,
            topic: b.topic,
            include_subtopics: b.include_subtopics,
            enabled: b.enabled,
            decoder: b.decoder,
            stale_after_seconds: Some(b.stale_after_seconds),
            offline_after_seconds: Some(b.offline_after_seconds),
        });
    }
    let devices = devices::list_devices(db, None, None)
        .await?
        .into_iter()
        .map(|d| DeviceEntry {
            bindings: bindings.remove(&d.id).unwrap_or_default(),
            id: d.id,
            room_id: d.room_id,
            name: d.name,
            kind: d.kind,
            enabled: d.enabled,
            capabilities: d.capabilities,
            config: d.config,
        })
        .collect();

    let cameras: Vec<CameraEntry> = cameras::list_cameras(db)
        .await?
        .into_iter()
        .map(|c| CameraEntry {
            id: c.id,
            name: c.name,
            location: c.location,
            room_id: c.room_id,
            stream_url: c.stream_url,
            substream_url: c.substream_url,
            enabled: c.enabled,
            protocol: c.protocol,
            transcode: c.transcode,
            always_on: c.always_on,
            sort_order: c.sort_order,
            onvif_enabled: c.onvif_enabled,
            onvif_port: c.onvif_port,
            motion_detection: c.motion_detection,
            motion_sensitivity: c.motion_sensitivity,
        })
        .collect();

    let alert_rules = alerts::list_rules(db)
        .await?
        .into_iter()
        .map(|r| AlertRuleEntry {
            id: r.id,
            name: r.name,
            kind: r.kind,
            enabled: r.enabled,
            device_id: r.device_id,
            camera_id: r.camera_id,
            threshold: r.threshold,
            measurement_kind: r.measurement_kind,
            hysteresis: r.hysteresis,
            delay_seconds: r.delay_seconds,
            severity: r.severity,
            renotify_after_seconds: r.renotify_after_seconds,
        })
        .collect();

    let automations = automation::list_rules(db)
        .await?
        .into_iter()
        .map(|r| AutomationEntry {
            id: r.id,
            name: r.name,
            description: r.description,
            enabled: r.enabled,
            definition: r.definition,
            min_interval_seconds: r.min_interval_seconds,
        })
        .collect();

    let images: Vec<(Uuid, String, Vec<u8>)> = sqlx::query_as(
        "SELECT id, image_type, image FROM floor_plans WHERE image IS NOT NULL AND image_type IS NOT NULL",
    )
    .fetch_all(db)
    .await?;
    let mut images: HashMap<Uuid, PlanImage> = images
        .into_iter()
        .map(|(id, content_type, bytes)| {
            (
                id,
                PlanImage {
                    content_type,
                    data: crypto::base64(&bytes),
                },
            )
        })
        .collect();
    let floor_plans = floor_plans::list(db)
        .await?
        .into_iter()
        .map(|p| FloorPlanEntry {
            image: images.remove(&p.id),
            id: p.id,
            name: p.name,
            sort_order: p.sort_order,
            items: p.items.0,
        })
        .collect();

    let discovery_ignored = sqlx::query_scalar("SELECT key FROM discovery_ignored ORDER BY key")
        .fetch_all(db)
        .await?;

    let secrets = match passphrase {
        Some(p) => Some(seal_secrets(state, &cameras, p).await?),
        None => None,
    };

    Ok(ConfigFile {
        format: FORMAT,
        version: FORMAT_VERSION,
        exported_at: Utc::now(),
        app_version: crate::VERSION,
        settings,
        rooms,
        devices,
        cameras,
        alert_rules,
        automations,
        floor_plans,
        discovery_ignored,
        secrets,
    })
}

async fn seal_secrets(state: &AppState, cams: &[CameraEntry], passphrase: &str) -> AppResult<Sealed> {
    let mut bundle = SecretBundle {
        mqtt_password: crypto::get_secret(&state.db, &state.crypto, PASSWORD_SECRET_KEY).await?,
        push_token: crypto::get_secret(&state.db, &state.crypto, push::TOKEN_SECRET_KEY).await?,
        cameras: BTreeMap::new(),
    };
    for cam in cams {
        if let Some(raw) = crypto::get_secret(&state.db, &state.crypto, &cameras::secret_key(cam.id)).await? {
            let creds = serde_json::from_str(&raw).map_err(anyhow::Error::from)?;
            bundle.cameras.insert(cam.id, creds);
        }
    }
    let plaintext = serde_json::to_vec(&bundle).map_err(anyhow::Error::from)?;
    Ok(crypto::seal_with_passphrase(passphrase, SECRETS_CONTEXT, &plaintext)?)
}
