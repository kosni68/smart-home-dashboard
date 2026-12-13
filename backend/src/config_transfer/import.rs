//! Import : lecture du fichier, contrôle de l'ensemble et aperçu, avant toute écriture.

use super::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportMode {
    /// Chaque section importée remplace la configuration existante.
    #[default]
    Replace,
    /// Ajout et mise à jour seulement : rien n'est supprimé.
    Merge,
}

/// Requête d'import. Volontairement sans `Debug` (phrase de passe).
#[derive(Deserialize)]
pub struct ImportRequest {
    pub file: Map<String, Value>,
    #[serde(default)]
    pub mode: ImportMode,
    /// Sections à importer ; à défaut, toutes celles du fichier.
    #[serde(default)]
    pub sections: Option<Vec<String>>,
    #[serde(default)]
    pub passphrase: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct SectionReport {
    pub created: usize,
    pub updated: usize,
    pub deleted: usize,
    /// Éléments supprimés (mode remplacement).
    pub deleted_names: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretsStatus {
    /// Le fichier ne contient aucun secret.
    None,
    /// Secrets chiffrés présents mais phrase de passe non fournie : ignorés.
    Locked,
    /// Secrets déchiffrés (importés, hors aperçu).
    Unlocked,
}

#[derive(Debug, Serialize)]
pub struct ImportReport {
    pub dry_run: bool,
    pub mode: ImportMode,
    pub exported_at: Option<String>,
    pub app_version: Option<String>,
    /// Sections présentes dans le fichier.
    pub available: Vec<&'static str>,
    /// Effet sur chaque section importée.
    pub sections: BTreeMap<&'static str, SectionReport>,
    /// Paramètres remplacés (section `settings`).
    pub settings_sections: Vec<&'static str>,
    pub secrets: SecretsStatus,
    pub warnings: Vec<String>,
}

/// Configuration actuelle (identifiants et noms) servant à la validation des
/// références et au bilan.
#[derive(Default)]
pub(super) struct Current {
    pub(super) rooms: HashMap<Uuid, String>,
    pub(super) devices: HashMap<Uuid, String>,
    /// Type et capacités de chaque équipement.
    pub(super) device_meta: HashMap<Uuid, (String, Value)>,
    pub(super) cameras: HashMap<Uuid, String>,
    pub(super) camera_features: HashMap<Uuid, CameraFeatures>,
    pub(super) alert_rules: HashMap<Uuid, String>,
    pub(super) automations: HashMap<Uuid, String>,
    pub(super) floor_plans: HashMap<Uuid, String>,
    pub(super) discovery_ignored: HashSet<String>,
    /// Téléphones suivis (hors export : liés à l'installation par leur jeton).
    pub(super) trackers: HashSet<Uuid>,
}

pub(super) async fn load_current(db: &PgPool) -> Result<Current, sqlx::Error> {
    let pairs = |sql: &'static str| async move {
        let rows: Vec<(Uuid, String)> = sqlx::query_as(sql).fetch_all(db).await?;
        Ok::<_, sqlx::Error>(rows.into_iter().collect::<HashMap<_, _>>())
    };
    let devices: Vec<(Uuid, String, String, Value)> =
        sqlx::query_as("SELECT id, name, kind, capabilities FROM devices")
            .fetch_all(db)
            .await?;
    let cams: Vec<(Uuid, String, bool, bool)> =
        sqlx::query_as("SELECT id, name, onvif_enabled, motion_detection FROM cameras")
            .fetch_all(db)
            .await?;
    let ignored: Vec<String> = sqlx::query_scalar("SELECT key FROM discovery_ignored")
        .fetch_all(db)
        .await?;
    let trackers: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM location_trackers")
        .fetch_all(db)
        .await?;
    Ok(Current {
        trackers: trackers.into_iter().collect(),
        rooms: pairs("SELECT id, name FROM rooms").await?,
        devices: devices.iter().map(|(id, name, ..)| (*id, name.clone())).collect(),
        device_meta: devices
            .into_iter()
            .map(|(id, _, kind, caps)| (id, (kind, caps)))
            .collect(),
        cameras: cams.iter().map(|(id, name, ..)| (*id, name.clone())).collect(),
        camera_features: cams
            .into_iter()
            .map(|(id, _, onvif, motion)| (id, CameraFeatures { onvif, motion }))
            .collect(),
        alert_rules: pairs("SELECT id, name FROM alert_rules").await?,
        automations: pairs("SELECT id, name FROM automation_rules").await?,
        floor_plans: pairs("SELECT id, name FROM floor_plans").await?,
        discovery_ignored: ignored.into_iter().collect(),
    })
}

/// Import validé, prêt à être appliqué.
#[derive(Default)]
pub(super) struct Plan {
    pub(super) settings: Option<(Settings, Vec<Section>)>,
    pub(super) rooms: Option<Vec<RoomEntry>>,
    pub(super) devices: Option<Vec<DeviceEntry>>,
    pub(super) cameras: Option<Vec<CameraEntry>>,
    /// Identifiants contenus dans les URL des caméras.
    pub(super) url_credentials: Vec<(Uuid, Credentials)>,
    pub(super) alert_rules: Option<Vec<AlertRuleEntry>>,
    pub(super) automations: Option<Vec<AutomationEntry>>,
    pub(super) floor_plans: Option<Vec<FloorPlanEntry>>,
    /// Images décodées : type vérifié d'après la signature, octets.
    pub(super) images: HashMap<Uuid, (&'static str, Vec<u8>)>,
    pub(super) discovery_ignored: Option<Vec<String>>,
    pub(super) secrets: Option<SecretBundle>,
}

/// Accumulateur des erreurs et avertissements de l'import.
#[derive(Default)]
pub(super) struct Checks {
    pub(super) errors: Vec<FieldError>,
    pub(super) warnings: Vec<String>,
}

impl Checks {
    pub(super) fn error(&mut self, field: impl Into<String>, message: impl Into<String>) {
        self.errors.push(FieldError::new(field, message));
    }

    /// Erreurs d'une validation existante, rattachées à l'élément `prefix`.
    pub(super) fn nest(&mut self, prefix: &str, name: &str, result: AppResult<()>) -> AppResult<()> {
        match result {
            Ok(()) => Ok(()),
            Err(AppError::Validation(fields)) => {
                self.nest_fields(prefix, name, fields);
                Ok(())
            }
            Err(other) => Err(other),
        }
    }

    pub(super) fn nest_fields(&mut self, prefix: &str, name: &str, fields: Vec<FieldError>) {
        for f in fields {
            self.error(format!("{prefix}.{}", f.field), format!("« {name} » : {}", f.message));
        }
    }

    /// Erreurs de validation d'une section de paramètres.
    pub(super) fn nest_section(&mut self, section: Section, result: AppResult<()>) -> AppResult<()> {
        match result {
            Ok(()) => Ok(()),
            Err(AppError::Validation(fields)) => {
                for f in fields {
                    self.error(format!("settings.{}.{}", section.as_str(), f.field), f.message);
                }
                Ok(())
            }
            Err(other) => Err(other),
        }
    }

    pub(super) fn unique_ids(&mut self, section: &str, ids: impl Iterator<Item = Uuid>) {
        let mut seen = HashSet::new();
        for (i, id) in ids.enumerate() {
            if !seen.insert(id) {
                self.error(format!("{section}.{i}.id"), format!("identifiant en double : {id}"));
            }
        }
    }
}

/// Section du fichier lue élément par élément (erreurs localisées).
pub(super) fn parse_list<T: DeserializeOwned>(
    file: &Map<String, Value>,
    key: &str,
    checks: &mut Checks,
) -> Option<Vec<T>> {
    let value = file.get(key).filter(|v| !v.is_null())?;
    let Some(items) = value.as_array() else {
        checks.error(key, "liste attendue");
        return None;
    };
    if items.len() > MAX_ENTRIES {
        checks.error(key, format!("{MAX_ENTRIES} éléments maximum"));
        return None;
    }
    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        match T::deserialize(item) {
            Ok(v) => out.push(v),
            Err(e) => {
                let name = item.get("name").and_then(Value::as_str).unwrap_or("élément");
                checks.error(format!("{key}.{i}"), format!("« {name} » illisible : {e}"));
            }
        }
    }
    Some(out)
}

/// Identifiants après import : ceux du fichier (remplacement), ou ceux du
/// fichier ajoutés aux existants (fusion), ou les existants (section non importée).
pub(super) fn final_ids<'a, V>(
    current: &HashMap<Uuid, V>,
    incoming: Option<impl Iterator<Item = &'a Uuid>>,
    mode: ImportMode,
) -> HashSet<Uuid> {
    match incoming {
        None => current.keys().copied().collect(),
        Some(ids) => {
            let mut out: HashSet<Uuid> = ids.copied().collect();
            if mode == ImportMode::Merge {
                out.extend(current.keys().copied());
            }
            out
        }
    }
}

pub(super) fn summarize<'a>(
    current: &HashMap<Uuid, String>,
    incoming: impl Iterator<Item = &'a Uuid>,
    mode: ImportMode,
) -> SectionReport {
    let ids: HashSet<Uuid> = incoming.copied().collect();
    let updated = ids.iter().filter(|id| current.contains_key(id)).count();
    let mut deleted_names: Vec<String> = match mode {
        ImportMode::Merge => Vec::new(),
        ImportMode::Replace => current
            .iter()
            .filter(|(id, _)| !ids.contains(id))
            .map(|(_, name)| name.clone())
            .collect(),
    };
    deleted_names.sort();
    SectionReport {
        created: ids.len() - updated,
        updated,
        deleted: deleted_names.len(),
        deleted_names,
    }
}

pub async fn import(state: &AppState, req: ImportRequest, username: &str) -> AppResult<ImportReport> {
    let file = &req.file;
    if file.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(AppError::BadRequest(
            "ce fichier n'est pas une configuration exportée par le tableau de bord".into(),
        ));
    }
    match file.get("version").and_then(Value::as_u64) {
        Some(v) if (1..=FORMAT_VERSION).contains(&v) => {}
        Some(v) if v > FORMAT_VERSION => {
            return Err(AppError::BadRequest(
                "fichier produit par une version plus récente du tableau de bord : mettez-le à jour avant d'importer"
                    .into(),
            ));
        }
        _ => return Err(AppError::BadRequest("version du fichier invalide".into())),
    }
    let available: Vec<&'static str> = SECTIONS
        .into_iter()
        .filter(|s| file.get(*s).is_some_and(|v| !v.is_null()))
        .collect();
    let selected: Vec<&'static str> = match &req.sections {
        None => available.clone(),
        Some(names) => {
            if let Some(unknown) = names.iter().find(|n| !SECTIONS.contains(&n.as_str())) {
                return Err(AppError::field("sections", format!("section inconnue : {unknown}")));
            }
            available
                .iter()
                .copied()
                .filter(|s| names.iter().any(|n| n == s))
                .collect()
        }
    };
    let wants = |s: &str| selected.contains(&s);
    let mode = req.mode;
    let mut checks = Checks::default();
    let current = load_current(&state.db).await?;

    let mut plan = Plan {
        rooms: wants("rooms").then(|| parse_list(file, "rooms", &mut checks)).flatten(),
        devices: wants("devices")
            .then(|| parse_list(file, "devices", &mut checks))
            .flatten(),
        cameras: wants("cameras")
            .then(|| parse_list(file, "cameras", &mut checks))
            .flatten(),
        alert_rules: wants("alert_rules")
            .then(|| parse_list(file, "alert_rules", &mut checks))
            .flatten(),
        automations: wants("automations")
            .then(|| parse_list(file, "automations", &mut checks))
            .flatten(),
        floor_plans: wants("floor_plans")
            .then(|| parse_list(file, "floor_plans", &mut checks))
            .flatten(),
        discovery_ignored: wants("discovery_ignored")
            .then(|| parse_list(file, "discovery_ignored", &mut checks))
            .flatten(),
        ..Plan::default()
    };
    if !checks.errors.is_empty() {
        return Err(AppError::Validation(checks.errors));
    }

    let final_rooms = final_ids(
        &current.rooms,
        plan.rooms.as_ref().map(|v| v.iter().map(|r| &r.id)),
        mode,
    );
    let final_devices = final_ids(
        &current.devices,
        plan.devices.as_ref().map(|v| v.iter().map(|d| &d.id)),
        mode,
    );
    let final_cameras = final_ids(
        &current.cameras,
        plan.cameras.as_ref().map(|v| v.iter().map(|c| &c.id)),
        mode,
    );
    let mut ctx = context(&current, &plan, &final_devices, &final_cameras);

    if wants("settings") {
        plan.settings = check_settings(state, file, &final_devices, &ctx, &mut checks).await?;
    }
    // Position de la maison après import (scénarios liés au soleil).
    let weather = match &plan.settings {
        Some((next, _)) => next.weather.clone(),
        None => state.settings.get().weather,
    };
    ctx.location = sun::Location::from_settings(&weather);
    if let Some(rooms) = &mut plan.rooms {
        check_rooms(rooms, &current, mode, &mut checks)?;
    }
    if let Some(devices) = &mut plan.devices {
        check_devices(devices, &current, &final_rooms, &mut checks)?;
    }
    if let Some(cams) = &mut plan.cameras {
        plan.url_credentials = check_cameras(state, cams, &final_rooms, &mut checks).await?;
    }
    if let Some(rules) = &mut plan.alert_rules {
        check_alert_rules(rules, &final_devices, &final_cameras, &mut checks)?;
    }
    if let Some(rules) = &mut plan.automations {
        check_automations(rules, &ctx, &mut checks);
    }
    if let Some(plans) = &mut plan.floor_plans {
        plan.images = check_floor_plans(plans, &final_devices, &final_cameras, &mut checks)?;
    }
    if let Some(keys) = &mut plan.discovery_ignored {
        check_discovery(keys, &mut checks);
    }
    let passphrase = req.passphrase.as_deref().filter(|p| !p.is_empty());
    let secrets = match file.get("secrets").filter(|v| !v.is_null()) {
        None => SecretsStatus::None,
        Some(_) if passphrase.is_none() => {
            checks.warnings.push(
                "Le fichier contient des mots de passe chiffrés : ils ne sont importés qu'avec la phrase de passe choisie à l'export."
                    .into(),
            );
            SecretsStatus::Locked
        }
        Some(sealed) => {
            plan.secrets = open_secrets(sealed, passphrase.unwrap_or_default(), &final_cameras, &mut checks);
            SecretsStatus::Unlocked
        }
    };
    if !checks.errors.is_empty() {
        return Err(AppError::Validation(checks.errors));
    }

    let mut sections = BTreeMap::new();
    if let Some(r) = &plan.rooms {
        sections.insert("rooms", summarize(&current.rooms, r.iter().map(|x| &x.id), mode));
    }
    if let Some(d) = &plan.devices {
        sections.insert("devices", summarize(&current.devices, d.iter().map(|x| &x.id), mode));
    }
    if let Some(c) = &plan.cameras {
        sections.insert("cameras", summarize(&current.cameras, c.iter().map(|x| &x.id), mode));
    }
    if let Some(r) = &plan.alert_rules {
        sections.insert(
            "alert_rules",
            summarize(&current.alert_rules, r.iter().map(|x| &x.id), mode),
        );
    }
    if let Some(a) = &plan.automations {
        sections.insert(
            "automations",
            summarize(&current.automations, a.iter().map(|x| &x.id), mode),
        );
    }
    if let Some(p) = &plan.floor_plans {
        sections.insert(
            "floor_plans",
            summarize(&current.floor_plans, p.iter().map(|x| &x.id), mode),
        );
    }
    if let Some(keys) = &plan.discovery_ignored {
        let created = keys.iter().filter(|k| !current.discovery_ignored.contains(*k)).count();
        let deleted = match mode {
            ImportMode::Merge => 0,
            ImportMode::Replace => current.discovery_ignored.iter().filter(|k| !keys.contains(k)).count(),
        };
        sections.insert(
            "discovery_ignored",
            SectionReport {
                created,
                updated: keys.len() - created,
                deleted,
                deleted_names: Vec::new(),
            },
        );
    }
    let report = ImportReport {
        dry_run: req.dry_run,
        mode,
        exported_at: file.get("exported_at").and_then(Value::as_str).map(str::to_string),
        app_version: file.get("app_version").and_then(Value::as_str).map(str::to_string),
        available,
        settings_sections: plan
            .settings
            .as_ref()
            .map(|(_, s)| s.iter().map(|x| x.as_str()).collect())
            .unwrap_or_default(),
        sections,
        secrets,
        warnings: checks.warnings,
    };
    if req.dry_run {
        return Ok(report);
    }

    let deleted_cameras = apply(state, &plan, mode).await?;
    after_apply(state, &plan, &deleted_cameras).await?;
    let mut imported: Vec<&str> = report.sections.keys().copied().collect();
    if plan.settings.is_some() {
        imported.insert(0, "settings");
    }
    state.events.emit(NewEvent::new(
        Category::Config,
        Severity::Info,
        format!("user:{username}"),
        format!(
            "Configuration importée ({}) : {}",
            match mode {
                ImportMode::Replace => "remplacement",
                ImportMode::Merge => "fusion",
            },
            imported.join(", ")
        ),
    ));
    if plan.secrets.is_some() {
        state.events.emit(NewEvent::new(
            Category::Security,
            Severity::Info,
            format!("user:{username}"),
            "Mots de passe et jetons importés depuis un fichier de configuration",
        ));
    }
    Ok(report)
}
