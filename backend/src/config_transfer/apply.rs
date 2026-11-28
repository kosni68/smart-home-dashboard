//! Application d'un import contrôlé, dans une seule transaction.

use super::*;

/// Supprime les lignes de `table` absentes de `ids` (mode remplacement).
pub(super) async fn delete_missing(
    tx: &mut Transaction<'_, Postgres>,
    table: &'static str,
    ids: Vec<Uuid>,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(&format!("DELETE FROM {table} WHERE NOT (id = ANY($1)) RETURNING id"))
        .bind(ids)
        .fetch_all(&mut **tx)
        .await
}

pub(super) fn ids<T>(items: &Option<Vec<T>>, id: impl Fn(&T) -> Uuid) -> Option<Vec<Uuid>> {
    items.as_ref().map(|v| v.iter().map(id).collect())
}

/// Applique l'import ; renvoie les caméras supprimées.
pub(super) async fn apply(state: &AppState, plan: &Plan, mode: ImportMode) -> AppResult<Vec<Uuid>> {
    let mut tx = state.db.begin().await?;
    let mut deleted_cameras = Vec::new();

    // Suppressions, des éléments dépendants vers les éléments de base.
    if mode == ImportMode::Replace {
        if let Some(keep) = ids(&plan.floor_plans, |p| p.id) {
            delete_missing(&mut tx, "floor_plans", keep).await?;
        }
        if let Some(keep) = ids(&plan.automations, |a| a.id) {
            delete_missing(&mut tx, "automation_rules", keep).await?;
        }
        if let Some(keep) = ids(&plan.alert_rules, |r| r.id) {
            delete_missing(&mut tx, "alert_rules", keep).await?;
        }
        if let Some(keep) = ids(&plan.cameras, |c| c.id) {
            deleted_cameras = delete_missing(&mut tx, "cameras", keep).await?;
            for id in &deleted_cameras {
                crypto::delete_secret(&mut *tx, &cameras::secret_key(*id)).await?;
            }
        }
        if let Some(keep) = ids(&plan.devices, |d| d.id) {
            delete_missing(&mut tx, "devices", keep).await?;
        }
        if let Some(keep) = ids(&plan.rooms, |r| r.id) {
            delete_missing(&mut tx, "rooms", keep).await?;
        }
        if let Some(keep) = &plan.discovery_ignored {
            sqlx::query("DELETE FROM discovery_ignored WHERE NOT (key = ANY($1))")
                .bind(keep)
                .execute(&mut *tx)
                .await?;
        }
    }

    if let Some(rooms) = &plan.rooms {
        // Noms provisoires : deux pièces peuvent échanger leurs noms.
        sqlx::query("UPDATE rooms SET name = id::text WHERE id = ANY($1)")
            .bind(rooms.iter().map(|r| r.id).collect::<Vec<_>>())
            .execute(&mut *tx)
            .await?;
        for r in rooms {
            sqlx::query(
                "INSERT INTO rooms (id, name, icon, sort_order) VALUES ($1, $2, $3, $4)
                 ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, icon = EXCLUDED.icon,
                    sort_order = EXCLUDED.sort_order, updated_at = now()",
            )
            .bind(r.id)
            .bind(&r.name)
            .bind(&r.icon)
            .bind(r.sort_order)
            .execute(&mut *tx)
            .await?;
        }
    }

    for d in plan.devices.iter().flatten() {
        // Le type n'est jamais modifié (vérifié à la validation).
        sqlx::query(
            "INSERT INTO devices (id, room_id, name, kind, enabled, capabilities, config) VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (id) DO UPDATE SET room_id = EXCLUDED.room_id, name = EXCLUDED.name, enabled = EXCLUDED.enabled,
                capabilities = EXCLUDED.capabilities, config = EXCLUDED.config, updated_at = now()",
        )
        .bind(d.id)
        .bind(d.room_id)
        .bind(&d.name)
        .bind(&d.kind)
        .bind(d.enabled)
        .bind(&d.capabilities)
        .bind(&d.config)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM mqtt_bindings WHERE device_id = $1 AND NOT (id = ANY($2))")
            .bind(d.id)
            .bind(d.bindings.iter().map(|b| b.id).collect::<Vec<_>>())
            .execute(&mut *tx)
            .await?;
        for b in &d.bindings {
            sqlx::query(
                "INSERT INTO mqtt_bindings (id, device_id, topic, include_subtopics, enabled, decoder, stale_after_seconds, offline_after_seconds)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                 ON CONFLICT (id) DO UPDATE SET device_id = EXCLUDED.device_id, topic = EXCLUDED.topic,
                    include_subtopics = EXCLUDED.include_subtopics, enabled = EXCLUDED.enabled, decoder = EXCLUDED.decoder,
                    stale_after_seconds = EXCLUDED.stale_after_seconds, offline_after_seconds = EXCLUDED.offline_after_seconds,
                    updated_at = now()",
            )
            .bind(b.id)
            .bind(d.id)
            .bind(&b.topic)
            .bind(b.include_subtopics)
            .bind(b.enabled)
            .bind(&b.decoder)
            .bind(b.stale_after_seconds)
            .bind(b.offline_after_seconds)
            .execute(&mut *tx)
            .await?;
        }
    }

    for c in plan.cameras.iter().flatten() {
        sqlx::query(
            "INSERT INTO cameras (id, name, location, room_id, stream_url, substream_url, enabled, protocol, transcode,
                always_on, sort_order, path_name, onvif_enabled, onvif_port, motion_detection, motion_sensitivity)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)
             ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, location = EXCLUDED.location, room_id = EXCLUDED.room_id,
                stream_url = EXCLUDED.stream_url, substream_url = EXCLUDED.substream_url, enabled = EXCLUDED.enabled,
                protocol = EXCLUDED.protocol, transcode = EXCLUDED.transcode, always_on = EXCLUDED.always_on,
                sort_order = EXCLUDED.sort_order, onvif_enabled = EXCLUDED.onvif_enabled, onvif_port = EXCLUDED.onvif_port,
                motion_detection = EXCLUDED.motion_detection, motion_sensitivity = EXCLUDED.motion_sensitivity,
                updated_at = now()",
        )
        .bind(c.id)
        .bind(&c.name)
        .bind(&c.location)
        .bind(c.room_id)
        .bind(&c.stream_url)
        .bind(&c.substream_url)
        .bind(c.enabled)
        .bind(&c.protocol)
        .bind(&c.transcode)
        .bind(c.always_on)
        .bind(c.sort_order)
        .bind(cameras::path_name_for(c.id))
        .bind(c.onvif_enabled)
        .bind(c.onvif_port)
        .bind(c.motion_detection)
        .bind(c.motion_sensitivity)
        .execute(&mut *tx)
        .await?;
    }

    for r in plan.alert_rules.iter().flatten() {
        sqlx::query(
            "INSERT INTO alert_rules (id, name, kind, enabled, device_id, camera_id, threshold, measurement_kind, hysteresis,
                delay_seconds, severity, renotify_after_seconds)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
             ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, kind = EXCLUDED.kind, enabled = EXCLUDED.enabled,
                device_id = EXCLUDED.device_id, camera_id = EXCLUDED.camera_id, threshold = EXCLUDED.threshold,
                measurement_kind = EXCLUDED.measurement_kind, hysteresis = EXCLUDED.hysteresis,
                delay_seconds = EXCLUDED.delay_seconds, severity = EXCLUDED.severity,
                renotify_after_seconds = EXCLUDED.renotify_after_seconds, updated_at = now()",
        )
        .bind(r.id)
        .bind(&r.name)
        .bind(&r.kind)
        .bind(r.enabled)
        .bind(r.device_id)
        .bind(r.camera_id)
        .bind(r.threshold)
        .bind(&r.measurement_kind)
        .bind(r.hysteresis.filter(|h| *h > 0.0))
        .bind(r.delay_seconds)
        .bind(&r.severity)
        .bind(r.renotify_after_seconds)
        .execute(&mut *tx)
        .await?;
    }

    for a in plan.automations.iter().flatten() {
        sqlx::query(
            "INSERT INTO automation_rules (id, name, description, enabled, definition, min_interval_seconds)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, description = EXCLUDED.description,
                enabled = EXCLUDED.enabled, definition = EXCLUDED.definition,
                min_interval_seconds = EXCLUDED.min_interval_seconds, updated_at = now()",
        )
        .bind(a.id)
        .bind(&a.name)
        .bind(&a.description)
        .bind(a.enabled)
        .bind(&a.definition)
        .bind(a.min_interval_seconds)
        .execute(&mut *tx)
        .await?;
    }

    for p in plan.floor_plans.iter().flatten() {
        let image = plan.images.get(&p.id);
        sqlx::query(
            "INSERT INTO floor_plans (id, name, sort_order, items, image, image_type) VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, sort_order = EXCLUDED.sort_order, items = EXCLUDED.items,
                image = EXCLUDED.image, image_type = EXCLUDED.image_type, updated_at = now()",
        )
        .bind(p.id)
        .bind(&p.name)
        .bind(p.sort_order)
        .bind(Json(&p.items))
        .bind(image.map(|(_, bytes)| bytes.as_slice()))
        .bind(image.map(|(content_type, _)| *content_type))
        .execute(&mut *tx)
        .await?;
    }

    for key in plan.discovery_ignored.iter().flatten() {
        sqlx::query("INSERT INTO discovery_ignored (key) VALUES ($1) ON CONFLICT DO NOTHING")
            .bind(key)
            .execute(&mut *tx)
            .await?;
    }

    if let Some((next, sections)) = &plan.settings {
        for section in sections {
            sqlx::query(
                "INSERT INTO settings (key, value, updated_at) VALUES ($1, $2, now())
                 ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = now()",
            )
            .bind(section.as_str())
            .bind(section_value(next, *section))
            .execute(&mut *tx)
            .await?;
        }
    }

    // Identifiants des URL, puis ceux du fichier (prioritaires).
    for (id, creds) in &plan.url_credentials {
        let json = serde_json::to_string(creds).map_err(anyhow::Error::from)?;
        crypto::put_secret(&mut *tx, &state.crypto, &cameras::secret_key(*id), &json).await?;
    }
    if let Some(bundle) = &plan.secrets {
        if let Some(password) = &bundle.mqtt_password {
            crypto::put_secret(&mut *tx, &state.crypto, PASSWORD_SECRET_KEY, password).await?;
        }
        if let Some(token) = &bundle.push_token {
            crypto::put_secret(&mut *tx, &state.crypto, push::TOKEN_SECRET_KEY, token).await?;
        }
        for (id, creds) in &bundle.cameras {
            let json = serde_json::to_string(creds).map_err(anyhow::Error::from)?;
            crypto::put_secret(&mut *tx, &state.crypto, &cameras::secret_key(*id), &json).await?;
        }
    }

    tx.commit().await?;
    Ok(deleted_cameras)
}

/// Prévient les services et l'interface des changements appliqués.
pub(super) async fn after_apply(state: &AppState, plan: &Plan, deleted_cameras: &[Uuid]) -> AppResult<()> {
    if let Some((next, _)) = &plan.settings {
        state.settings.replace_stored(next.clone());
    }
    state.reload_registries().await?;
    state.automation.request_reload();
    for id in deleted_cameras {
        state.cameras.remove_status(*id);
    }
    state.cameras.request_sync();
    state.discovery.load_ignored(&state.db).await?;
    if plan.secrets.as_ref().is_some_and(|s| s.mqtt_password.is_some()) {
        state.mqtt.request_reconfigure();
    }
    let touched = [
        ("settings", plan.settings.is_some()),
        ("rooms", plan.rooms.is_some()),
        ("devices", plan.devices.is_some()),
        ("bindings", plan.devices.is_some()),
        ("cameras", plan.cameras.is_some()),
        ("alert_rules", plan.alert_rules.is_some()),
        ("automations", plan.automations.is_some()),
        ("floor_plans", plan.floor_plans.is_some()),
    ];
    for (entity, _) in touched.into_iter().filter(|(_, t)| *t) {
        state.hub.publish("config_changed", &json!({ "entity": entity }));
    }
    Ok(())
}
