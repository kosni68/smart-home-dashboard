//! Contrôles d'un import, section par section (références, doublons, validation métier, secrets).

use super::*;

/// Contexte de validation des scénarios : équipements et caméras après
/// import, téléphones actuels (la position de la maison est renseignée
/// d'après les paramètres).
pub(super) fn context(
    current: &Current,
    plan: &Plan,
    final_devices: &HashSet<Uuid>,
    final_cameras: &HashSet<Uuid>,
) -> ValidationContext {
    let mut devices: HashMap<Uuid, (String, Value)> = current.device_meta.clone();
    for d in plan.devices.iter().flatten() {
        devices.insert(d.id, (d.kind.clone(), d.capabilities.clone()));
    }
    let mut cams = current.camera_features.clone();
    for c in plan.cameras.iter().flatten() {
        cams.insert(
            c.id,
            CameraFeatures {
                onvif: c.onvif_enabled,
                motion: c.motion_detection,
            },
        );
    }
    ValidationContext {
        location: None,
        devices: devices
            .into_iter()
            .filter(|(id, _)| final_devices.contains(id))
            .map(|(id, (kind, caps))| (id, (kind, serde_json::from_value(caps).unwrap_or_default())))
            .collect(),
        cameras: cams.into_iter().filter(|(id, _)| final_cameras.contains(id)).collect(),
        trackers: current.trackers.clone(),
    }
}

pub(super) async fn check_settings(
    state: &AppState,
    file: &Map<String, Value>,
    final_devices: &HashSet<Uuid>,
    ctx: &ValidationContext,
    checks: &mut Checks,
) -> AppResult<Option<(Settings, Vec<Section>)>> {
    let Some(map) = file.get("settings").and_then(Value::as_object) else {
        checks.error("settings", "objet attendu");
        return Ok(None);
    };
    let before = state.settings.get();
    let mut next = before.clone();
    let mut sections = Vec::new();
    for (key, value) in map {
        let Ok(section) = key.parse::<Section>() else {
            checks
                .warnings
                .push(format!("Paramètres « {key} » inconnus : ignorés."));
            continue;
        };
        match apply_section(&mut next, section, value.clone()) {
            Ok(()) => sections.push(section),
            Err(e) => checks.error(format!("settings.{key}"), format!("paramètres illisibles : {e}")),
        }
    }

    // Références vers des équipements absents après import : retirées.
    let kind = |id: &Uuid| ctx.devices.get(id).map(|(k, _)| k.as_str());
    if sections.contains(&Section::General) {
        if let Some(id) = next.general.outdoor_device_id.filter(|id| !final_devices.contains(id)) {
            checks
                .warnings
                .push(format!("Capteur extérieur introuvable ({id}) : à choisir de nouveau."));
            next.general.outdoor_device_id = None;
        }
    }
    if sections.contains(&Section::Babyphone) {
        let b = &mut next.babyphone;
        if let Some(id) = b.camera_id.filter(|id| !ctx.cameras.contains_key(id)) {
            checks
                .warnings
                .push(format!("Babyphone : caméra introuvable ({id}), à choisir de nouveau."));
            b.camera_id = None;
        }
        if let Some(id) = b.sensor_device_id.filter(|id| !final_devices.contains(id)) {
            checks
                .warnings
                .push(format!("Babyphone : capteur introuvable ({id}), à choisir de nouveau."));
            b.sensor_device_id = None;
        }
    }
    if sections.contains(&Section::Energy) {
        // Topics des liaisons disponibles après import (fichier planifié + base courante).
        let mut topics: HashMap<Uuid, HashSet<String>> = HashMap::new();
        if let Some(devs) = file.get("devices").and_then(Value::as_array) {
            for d in devs {
                let Some(id) = d
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|s| Uuid::parse_str(s).ok())
                else {
                    continue;
                };
                let set = topics.entry(id).or_default();
                if let Some(bindings) = d.get("bindings").and_then(Value::as_array) {
                    for b in bindings {
                        if let Some(t) = b.get("topic").and_then(Value::as_str) {
                            set.insert(t.to_string());
                        }
                    }
                }
            }
        }
        let current: Vec<(Uuid, String)> = sqlx::query_as("SELECT device_id, topic FROM mqtt_bindings")
            .fetch_all(&state.db)
            .await?;
        for (id, t) in current {
            topics.entry(id).or_default().insert(t);
        }
        for (role, metric) in next.energy.roles.entries_mut() {
            let Some(m) = metric.as_ref() else { continue };
            if validate_kind_name(&m.kind).is_err() {
                checks.error(format!("settings.energy.roles.{role}.kind"), "type de mesure invalide");
            }
            if !final_devices.contains(&m.device_id) {
                checks.warnings.push(format!(
                    "Énergie : équipement introuvable pour « {role} », rôle retiré."
                ));
                *metric = None;
                continue;
            }
            if let Some(t) = &m.topic {
                if !topics.get(&m.device_id).is_some_and(|s| s.contains(t)) {
                    checks.warnings.push(format!(
                        "Énergie : topic « {t} » introuvable pour « {role} », mesure conservée sans topic."
                    ));
                    if let Some(m) = metric.as_mut() {
                        m.topic = None;
                    }
                }
            }
        }
    }
    if sections.contains(&Section::Matter) {
        let before_count = next.matter.devices.len();
        next.matter
            .devices
            .retain(|id| kind(id).is_some_and(|k| k != "energy_meter" && !is_gate_kind(k)));
        let removed = before_count - next.matter.devices.len();
        if removed > 0 {
            checks.warnings.push(format!(
                "Commande vocale : {removed} équipement(s) introuvable(s) ou non exposable(s) retiré(s)."
            ));
        }
    }
    for section in &sections {
        checks.nest_section(*section, validate_section(&next, *section))?;
    }
    if !checks.errors.is_empty() {
        return Ok(None);
    }

    // Mêmes protections réseau (SSRF) que depuis l'interface.
    if sections.contains(&Section::Mqtt) {
        let host = next.mqtt.host.trim();
        if !host.is_empty() && host != state.config.mqtt.host {
            if let Err(e) = state.network.resolve_and_check(host, next.mqtt.port).await {
                checks.error("settings.mqtt.host", e);
            }
        }
    }
    if sections.contains(&Section::Notifications) {
        checks.nest_section(
            Section::Notifications,
            push::check_server(&state.network, &next.notifications.push).await,
        )?;
    }
    if sections.contains(&Section::Security) {
        if next.security.device_commands_enabled && !before.security.device_commands_enabled {
            checks
                .warnings
                .push("L'import autorise les commandes physiques (volets, prises, portails).".into());
        }
        if next.security.anonymous_read && !before.security.anonymous_read {
            checks
                .warnings
                .push("L'import active la consultation sans connexion (mode kiosque).".into());
        }
    }
    sections.sort_by_key(|s| Section::ALL.iter().position(|x| x == s));
    Ok(Some((next, sections)))
}

pub(super) fn check_rooms(
    rooms: &mut [RoomEntry],
    current: &Current,
    mode: ImportMode,
    checks: &mut Checks,
) -> AppResult<()> {
    checks.unique_ids("rooms", rooms.iter().map(|r| r.id));
    let ids: HashSet<Uuid> = rooms.iter().map(|r| r.id).collect();
    let mut names = HashSet::new();
    for (i, r) in rooms.iter_mut().enumerate() {
        r.name = r.name.trim().to_string();
        r.icon = r.icon.take().filter(|icon| !icon.is_empty());
        let input = RoomInput {
            name: r.name.clone(),
            icon: r.icon.clone(),
            sort_order: Some(r.sort_order),
        };
        checks.nest(&format!("rooms.{i}"), &r.name, rooms::validate(&input))?;
        if !names.insert(r.name.clone()) {
            checks.error(
                format!("rooms.{i}.name"),
                format!("« {} » : nom déjà utilisé dans le fichier", r.name),
            );
        }
        // Une pièce existante absente du fichier est conservée en fusion.
        let taken = current
            .rooms
            .iter()
            .any(|(id, name)| *name == r.name && *id != r.id && !ids.contains(id));
        if mode == ImportMode::Merge && taken {
            checks.error(
                format!("rooms.{i}.name"),
                format!(
                    "« {} » : une autre pièce porte déjà ce nom (choisissez le mode « Remplacer » ou renommez-la)",
                    r.name
                ),
            );
        }
    }
    Ok(())
}

pub(super) fn check_devices(
    devices: &mut [DeviceEntry],
    current: &Current,
    final_rooms: &HashSet<Uuid>,
    checks: &mut Checks,
) -> AppResult<()> {
    checks.unique_ids("devices", devices.iter().map(|d| d.id));
    let mut binding_ids = HashSet::new();
    for (i, d) in devices.iter_mut().enumerate() {
        d.name = d.name.trim().to_string();
        let prefix = format!("devices.{i}");
        let input = DeviceInput {
            name: d.name.clone(),
            room_id: d.room_id,
            kind: d.kind.clone(),
            enabled: d.enabled,
            capabilities: Some(d.capabilities.clone()),
            config: Some(d.config.clone()),
        };
        checks.nest(&prefix, &d.name, devices::validate_device(&input))?;
        for value in [&mut d.capabilities, &mut d.config] {
            if !value.is_object() {
                *value = json!({});
            }
        }
        if current.device_meta.get(&d.id).is_some_and(|(kind, _)| *kind != d.kind) {
            checks.error(
                format!("{prefix}.kind"),
                format!(
                    "« {} » : le type d'un équipement existant ne peut pas être modifié",
                    d.name
                ),
            );
        }
        if let Some(room) = d.room_id.filter(|r| !final_rooms.contains(r)) {
            checks.warnings.push(format!(
                "Équipement « {} » : pièce introuvable ({room}), importé sans pièce.",
                d.name
            ));
            d.room_id = None;
        }
        for (j, b) in d.bindings.iter_mut().enumerate() {
            let field = format!("{prefix}.bindings.{j}");
            if !binding_ids.insert(b.id) {
                checks.error(
                    format!("{field}.id"),
                    format!("identifiant de liaison en double : {}", b.id),
                );
            }
            b.topic = b.topic.trim().to_string();
            let decoder: DecoderConfig = match serde_json::from_value(b.decoder.clone()) {
                Ok(dec) => dec,
                Err(e) => {
                    checks.error(
                        format!("{field}.decoder"),
                        format!("« {} » : décodeur illisible : {e}", d.name),
                    );
                    continue;
                }
            };
            let input = BindingInput {
                topic: b.topic.clone(),
                include_subtopics: b.include_subtopics,
                enabled: b.enabled,
                decoder: decoder.clone(),
                stale_after_seconds: b.stale_after_seconds,
                offline_after_seconds: b.offline_after_seconds,
            };
            checks.nest(&field, &d.name, devices::validate_binding(&input))?;
            let stale = b.stale_after_seconds.unwrap_or(7200);
            b.stale_after_seconds = Some(stale);
            b.offline_after_seconds = Some(b.offline_after_seconds.unwrap_or(stale * 3));
            b.decoder = serde_json::to_value(&decoder).map_err(anyhow::Error::from)?;
        }
    }
    Ok(())
}

pub(super) async fn check_cameras(
    state: &AppState,
    cams: &mut [CameraEntry],
    final_rooms: &HashSet<Uuid>,
    checks: &mut Checks,
) -> AppResult<Vec<(Uuid, Credentials)>> {
    checks.unique_ids("cameras", cams.iter().map(|c| c.id));
    let mut credentials = Vec::new();
    for (i, c) in cams.iter_mut().enumerate() {
        c.name = c.name.trim().to_string();
        c.location = c
            .location
            .take()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty());
        if let Some(room) = c.room_id.filter(|r| !final_rooms.contains(r)) {
            checks.warnings.push(format!(
                "Caméra « {} » : pièce introuvable ({room}), importée sans pièce.",
                c.name
            ));
            c.room_id = None;
        }
        let input = CameraInput {
            name: c.name.clone(),
            location: c.location.clone(),
            room_id: c.room_id,
            stream_url: c.stream_url.clone(),
            substream_url: c.substream_url.clone(),
            enabled: c.enabled,
            protocol: c.protocol.clone(),
            transcode: c.transcode.clone(),
            always_on: c.always_on,
            sort_order: Some(c.sort_order),
            onvif_enabled: c.onvif_enabled,
            onvif_port: c.onvif_port,
            motion_detection: c.motion_detection,
            motion_sensitivity: c.motion_sensitivity,
            username: None,
            password: None,
            clear_credentials: false,
        };
        match cameras::validate_input(input, &state.network).await {
            Ok(valid) => {
                c.stream_url = valid.stream_url;
                c.substream_url = valid.substream_url;
                if let Some((username, password)) = valid.credentials {
                    credentials.push((c.id, Credentials { username, password }));
                }
            }
            Err(e) => {
                let name = c.name.clone();
                checks.nest(&format!("cameras.{i}"), &name, Err(e))?;
            }
        }
    }
    Ok(credentials)
}

pub(super) fn check_alert_rules(
    rules: &mut Vec<AlertRuleEntry>,
    final_devices: &HashSet<Uuid>,
    final_cameras: &HashSet<Uuid>,
    checks: &mut Checks,
) -> AppResult<()> {
    checks.unique_ids("alert_rules", rules.iter().map(|r| r.id));
    for (i, r) in rules.iter_mut().enumerate() {
        r.name = r.name.trim().to_string();
        let input = AlertRuleInput {
            name: r.name.clone(),
            kind: r.kind.clone(),
            enabled: r.enabled,
            device_id: r.device_id,
            camera_id: r.camera_id,
            threshold: r.threshold,
            measurement_kind: r.measurement_kind.clone(),
            hysteresis: r.hysteresis,
            delay_seconds: r.delay_seconds,
            severity: r.severity.clone(),
            renotify_after_seconds: r.renotify_after_seconds,
        };
        checks.nest(&format!("alert_rules.{i}"), &r.name, alerts::validate_rule(&input))?;
    }
    // Une règle limitée à un équipement ou une caméra absents n'est pas
    // élargie à tous : elle est écartée.
    rules.retain(|r| {
        let missing = r.device_id.is_some_and(|id| !final_devices.contains(&id))
            || r.camera_id.is_some_and(|id| !final_cameras.contains(&id));
        if missing {
            checks.warnings.push(format!(
                "Règle d'alerte « {} » écartée : équipement ou caméra introuvable.",
                r.name
            ));
        }
        !missing
    });
    Ok(())
}

pub(super) fn check_automations(rules: &mut [AutomationEntry], ctx: &ValidationContext, checks: &mut Checks) {
    checks.unique_ids("automations", rules.iter().map(|r| r.id));
    for (i, r) in rules.iter_mut().enumerate() {
        r.name = r.name.trim().to_string();
        r.description = r
            .description
            .take()
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty());
        let prefix = format!("automations.{i}");
        let fields = automation::validate_fields(&r.name, r.description.as_deref(), r.min_interval_seconds);
        checks.nest_fields(&prefix, &r.name, fields);
        let definition: Definition = match serde_json::from_value(r.definition.clone()) {
            Ok(def) => def,
            Err(e) => {
                checks.error(
                    format!("{prefix}.definition"),
                    format!("« {} » : définition illisible : {e}", r.name),
                );
                continue;
            }
        };
        // Équipement ou caméra introuvable : importé désactivé, à corriger.
        if let Some(problem) = automation::validate_definition(&definition, ctx).first() {
            checks.warnings.push(format!(
                "Scénario « {} » importé désactivé : {} ({}).",
                r.name, problem.message, problem.field
            ));
            r.enabled = false;
        }
        r.definition = serde_json::to_value(&definition).unwrap_or(Value::Null);
    }
}

pub(super) fn check_floor_plans(
    plans: &mut [FloorPlanEntry],
    final_devices: &HashSet<Uuid>,
    final_cameras: &HashSet<Uuid>,
    checks: &mut Checks,
) -> AppResult<HashMap<Uuid, (&'static str, Vec<u8>)>> {
    checks.unique_ids("floor_plans", plans.iter().map(|p| p.id));
    let known: HashSet<(ItemKind, Uuid)> = final_devices
        .iter()
        .map(|id| (ItemKind::Device, *id))
        .chain(final_cameras.iter().map(|id| (ItemKind::Camera, *id)))
        .collect();
    let mut images = HashMap::new();
    for (i, p) in plans.iter_mut().enumerate() {
        p.name = p.name.trim().to_string();
        let prefix = format!("floor_plans.{i}");
        let before = p.items.len();
        p.items.retain(|item| known.contains(&(item.kind, item.id)));
        if p.items.len() < before {
            checks.warnings.push(format!(
                "Plan « {} » : {} élément(s) introuvable(s) retiré(s).",
                p.name,
                before - p.items.len()
            ));
        }
        let input = PlanInput {
            name: p.name.clone(),
            sort_order: Some(p.sort_order),
            items: Some(p.items.clone()),
        };
        checks.nest(&prefix, &p.name, floor_plans::validate(&input, &known))?;
        if let Some(image) = &p.image {
            let field = format!("{prefix}.image");
            let Some(bytes) = crypto::base64_decode(&image.data) else {
                checks.error(field, format!("« {} » : image illisible (Base64 attendu)", p.name));
                continue;
            };
            if bytes.len() > floor_plans::MAX_IMAGE_BYTES {
                checks.error(field, format!("« {} » : image trop volumineuse", p.name));
                continue;
            }
            match floor_plans::sniff_image(&bytes) {
                Some(content_type) => {
                    images.insert(p.id, (content_type, bytes));
                }
                None => checks.error(field, format!("« {} » : format d'image non pris en charge", p.name)),
            }
        }
    }
    Ok(images)
}

pub(super) fn check_discovery(keys: &mut Vec<String>, checks: &mut Checks) {
    for (i, key) in keys.iter().enumerate() {
        if key.len() != 16 || !key.chars().all(|c| c.is_ascii_hexdigit()) {
            checks.error(format!("discovery_ignored.{i}"), "clé de découverte invalide");
        }
    }
    keys.sort();
    keys.dedup();
}

pub(super) fn open_secrets(
    sealed: &Value,
    passphrase: &str,
    final_cameras: &HashSet<Uuid>,
    checks: &mut Checks,
) -> Option<SecretBundle> {
    let Ok(sealed) = serde_json::from_value::<Sealed>(sealed.clone()) else {
        checks.error("secrets", "données chiffrées illisibles");
        return None;
    };
    let plaintext = match crypto::open_with_passphrase(&sealed, passphrase, SECRETS_CONTEXT) {
        Ok(p) => p,
        Err(e) => {
            checks.error("passphrase", e);
            return None;
        }
    };
    let Ok(mut bundle) = serde_json::from_slice::<SecretBundle>(&plaintext) else {
        checks.error("secrets", "contenu chiffré illisible");
        return None;
    };
    let printable = |s: &str, max: usize| !s.is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control);
    if bundle.mqtt_password.as_deref().is_some_and(|p| !printable(p, 256)) {
        checks.error("secrets.mqtt_password", "mot de passe MQTT invalide");
    }
    if bundle.push_token.as_deref().is_some_and(|t| !printable(t, 512)) {
        checks.error("secrets.push_token", "jeton des notifications push invalide");
    }
    for (id, creds) in &bundle.cameras {
        if !printable(&creds.username, 128) || creds.password.as_deref().is_some_and(|p| p.chars().count() > 256) {
            checks.error(format!("secrets.cameras.{id}"), "identifiants de caméra invalides");
        }
    }
    let before = bundle.cameras.len();
    bundle.cameras.retain(|id, _| final_cameras.contains(id));
    if bundle.cameras.len() < before {
        checks.warnings.push(format!(
            "{} identifiant(s) de caméra sans caméra correspondante : ignoré(s).",
            before - bundle.cameras.len()
        ));
    }
    Some(bundle)
}
