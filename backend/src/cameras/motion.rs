//! Détection de mouvement par analyse de l'image, pour les caméras sans
//! événements ONVIF.
//!
//! FFmpeg lit le flux relayé par MediaMTX (flux secondaire de préférence,
//! moins coûteux à décoder) et fournit [`ANALYSIS_FPS`] images par seconde,
//! réduites, au format PPM. Chaque image est ramenée à une grille de
//! luminance moyenne, ce qui atténue le bruit du capteur, puis comparée à un
//! modèle de l'arrière-plan qui s'adapte lentement (lumière du jour, objet
//! déplacé). Une variation d'exposition commune à toute l'image est
//! compensée ; un changement de presque toute l'image (bascule infrarouge,
//! éclairage allumé) réinitialise le modèle sans signaler de mouvement.
//!
//! La dernière image sert aussi de photo instantanée : vignettes de la
//! chronologie et photos jointes aux notifications.

use std::{
    io,
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use image::{ExtendedColorType, codecs::jpeg::JpegEncoder};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader},
    process::{Child, Command},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{
    CameraRow, detection,
    mediamtx::{MediaMtxClient, Transcode},
    onvif::{Detection, OnvifEvent},
    timeline,
};
use crate::state::AppState;

/// Source des événements dans le journal.
pub const SOURCE: &str = "motion";
pub const DEFAULT_SENSITIVITY: i32 = 50;
/// Images analysées par seconde.
pub const ANALYSIS_FPS: u32 = 2;
/// Largeur maximale des images analysées (pixels), suffisante pour une photo.
pub const FRAME_WIDTH: u32 = 640;
/// Cellules de la grille d'analyse sur la largeur de l'image.
const GRID_COLUMNS: usize = 64;
/// Images consacrées à l'apprentissage de l'arrière-plan.
const LEARNING_FRAMES: u32 = 4;
/// Part de l'image modifiée au-delà de laquelle toute la scène a changé
/// (éclairage, bascule jour/nuit) : ce n'est pas un mouvement.
const SCENE_CHANGE_RATIO: f32 = 0.6;
/// Adaptation de l'arrière-plan à chaque image : rapide dans les zones calmes,
/// lente dans celles en mouvement (un objet immobilisé finit par s'y fondre).
const BACKGROUND_RATE: f32 = 0.05;
const BACKGROUND_RATE_MOVING: f32 = 0.01;
/// Images consécutives en mouvement avant de signaler une détection.
const START_FRAMES: u32 = 2;
/// Durée sans mouvement qui clôt une détection (secondes).
const HOLD_SECONDS: i64 = 10;
/// Attente maximale d'une image (démarrage du flux à la demande compris).
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(40);
const FRAME_TIMEOUT: Duration = Duration::from_secs(20);
/// Âge maximal de la dernière image pour servir de photo.
const SNAPSHOT_MAX_AGE: Duration = Duration::from_secs(10);
/// Dimension maximale acceptée (garde-fou contre un en-tête corrompu).
const MAX_DIMENSION: u32 = 4096;

/// Image RVB 8 bits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Frame {
    pub fn to_jpeg(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 85)
            .encode(&self.rgb, self.width, self.height, ExtendedColorType::Rgb8)
            .map_err(|e| format!("encodage de la photo impossible : {e}"))?;
        Ok(out)
    }
}

/// Lit une image PPM binaire (P6, 8 bits) ; `None` en fin de flux.
pub async fn read_ppm<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Option<Frame>> {
    let mut magic = [0u8; 2];
    match r.read_exact(&mut magic).await {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    if &magic != b"P6" {
        return Err(invalid("en-tête PPM (P6) attendu"));
    }
    let width = header_number(r).await?;
    let height = header_number(r).await?;
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(invalid("dimensions d'image invalides"));
    }
    if header_number(r).await? != 255 {
        return Err(invalid("seules les images 8 bits sont prises en charge"));
    }
    let mut rgb = vec![0u8; width as usize * height as usize * 3];
    r.read_exact(&mut rgb).await?;
    Ok(Some(Frame { width, height, rgb }))
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

/// Nombre de l'en-tête PPM, espaces et commentaires ignorés ; le séparateur
/// qui le suit est consommé.
async fn header_number<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<u32> {
    let mut byte = r.read_u8().await?;
    while byte.is_ascii_whitespace() || byte == b'#' {
        if byte == b'#' {
            while byte != b'\n' {
                byte = r.read_u8().await?;
            }
        }
        byte = r.read_u8().await?;
    }
    let mut value: u32 = 0;
    let mut digits = 0;
    while byte.is_ascii_digit() {
        value = value
            .checked_mul(10)
            .and_then(|v| v.checked_add(u32::from(byte - b'0')))
            .ok_or_else(|| invalid("en-tête PPM invalide"))?;
        digits += 1;
        byte = r.read_u8().await?;
    }
    if digits == 0 || !byte.is_ascii_whitespace() {
        return Err(invalid("en-tête PPM invalide"));
    }
    Ok(value)
}

/// Luminance moyenne de chaque cellule (carrés de pixels) ; renvoie le nombre
/// de colonnes de la grille et ses cellules, ligne par ligne.
fn luminance_grid(frame: &Frame) -> (usize, Vec<f32>) {
    let (width, height) = (frame.width as usize, frame.height as usize);
    let cell = width.div_ceil(GRID_COLUMNS).max(1);
    let (columns, rows) = (width.div_ceil(cell), height.div_ceil(cell));
    let mut sums = vec![0u32; columns * rows];
    let mut counts = vec![0u32; columns * rows];
    for (y, line) in frame.rgb.chunks_exact(width * 3).enumerate() {
        let row = (y / cell) * columns;
        for (x, px) in line.chunks_exact(3).enumerate() {
            let luma = (77 * u32::from(px[0]) + 150 * u32::from(px[1]) + 29 * u32::from(px[2])) >> 8;
            sums[row + x / cell] += luma;
            counts[row + x / cell] += 1;
        }
    }
    let cells = sums
        .iter()
        .zip(&counts)
        .map(|(s, n)| *s as f32 / (*n).max(1) as f32)
        .collect();
    (columns, cells)
}

fn median(mut values: Vec<f32>) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mid = values.len() / 2;
    *values.select_nth_unstable_by(mid, f32::total_cmp).1
}

fn has_changed_neighbour(changed: &[bool], i: usize, columns: usize) -> bool {
    let x = i % columns;
    (x > 0 && changed[i - 1])
        || (x + 1 < columns && changed[i + 1])
        || (i >= columns && changed[i - columns])
        || changed.get(i + columns).copied().unwrap_or(false)
}

/// Modèle de l'arrière-plan et seuils de détection d'une caméra.
#[derive(Debug)]
pub struct MotionDetector {
    /// Écart de luminance (0–255) à partir duquel une cellule a changé.
    cell_threshold: f32,
    /// Part de l'image en mouvement à partir de laquelle un mouvement est signalé.
    area_threshold: f32,
    columns: usize,
    background: Vec<f32>,
    learned: u32,
}

impl MotionDetector {
    /// Sensibilité de 1 (seuls les grands mouvements francs) à 100.
    pub fn new(sensitivity: i32) -> Self {
        let t = (sensitivity.clamp(1, 100) - 1) as f32 / 99.0;
        Self {
            cell_threshold: 35.0 - 25.0 * t,
            // 4 % de l'image à 1, 0,2 % à 100 (progression géométrique).
            area_threshold: 0.04 * 0.05f32.powf(t),
            columns: 0,
            background: Vec::new(),
            learned: 0,
        }
    }

    /// Part de l'image en mouvement (0 à 1), ou `None` pendant l'apprentissage
    /// de l'arrière-plan et après un changement de toute la scène.
    pub fn analyze(&mut self, frame: &Frame) -> Option<f32> {
        let (columns, cells) = luminance_grid(frame);
        if columns != self.columns || cells.len() != self.background.len() {
            self.restart(columns, cells);
            return None;
        }
        let diffs: Vec<f32> = cells.iter().zip(&self.background).map(|(c, b)| c - b).collect();
        // Variation d'exposition commune à toute l'image.
        let shift = median(diffs.clone());
        let changed: Vec<bool> = diffs.iter().map(|d| (d - shift).abs() > self.cell_threshold).collect();
        let total = cells.len() as f32;
        if changed.iter().filter(|c| **c).count() as f32 / total > SCENE_CHANGE_RATIO {
            self.restart(columns, cells);
            return None;
        }
        // Cellules isolées ignorées : bruit, pluie, neige.
        let moving = (0..changed.len())
            .filter(|&i| changed[i] && has_changed_neighbour(&changed, i, columns))
            .count();
        for ((bg, cell), changed) in self.background.iter_mut().zip(&cells).zip(&changed) {
            let rate = if *changed {
                BACKGROUND_RATE_MOVING
            } else {
                BACKGROUND_RATE
            };
            *bg += rate * (cell - *bg);
        }
        if self.learned < LEARNING_FRAMES {
            self.learned += 1;
            return None;
        }
        Some(moving as f32 / total)
    }

    pub fn is_motion(&self, level: f32) -> bool {
        level >= self.area_threshold
    }

    fn restart(&mut self, columns: usize, cells: Vec<f32>) {
        self.columns = columns;
        self.background = cells;
        self.learned = 0;
    }
}

/// Début et fin des détections d'après le verdict de chaque image.
#[derive(Debug, Default)]
pub struct MotionTracker {
    active: bool,
    streak: u32,
    last_motion: Option<DateTime<Utc>>,
}

impl MotionTracker {
    /// Prend en compte une image : `Some(true)` au début d'une détection,
    /// `Some(false)` à sa fin.
    pub fn update(&mut self, motion: bool, now: DateTime<Utc>) -> Option<bool> {
        if motion {
            self.streak += 1;
            self.last_motion = Some(now);
            if !self.active && self.streak >= START_FRAMES {
                self.active = true;
                return Some(true);
            }
        } else {
            self.streak = 0;
            if self.active && self.last_motion.is_none_or(|t| (now - t).num_seconds() >= HOLD_SECONDS) {
                self.active = false;
                return Some(false);
            }
        }
        None
    }
}

/// Chemin MediaMTX analysé : flux secondaire de préférence, et source
/// d'origine plutôt que le flux transcodé (FFmpeg décode aussi le H.265).
pub fn analysis_path(path_name: &str, has_substream: bool, transcode: &str) -> String {
    let base = if has_substream {
        format!("{path_name}-sub")
    } else {
        path_name.to_string()
    };
    match Transcode::parse(transcode) {
        Some(Transcode::None) | None => base,
        Some(_) => format!("{base}-src"),
    }
}

/// Arguments FFmpeg : images RVB réduites, au format PPM, sur la sortie standard.
fn ffmpeg_args(url: &str) -> Vec<String> {
    let filters = format!("fps={ANALYSIS_FPS},scale='min({FRAME_WIDTH},iw)':-2,format=rgb24");
    [
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-rtsp_transport",
        "tcp",
        "-timeout",
        "15000000",
        "-i",
        url,
        "-an",
        "-sn",
        "-dn",
        "-vf",
        filters.as_str(),
        "-f",
        "image2pipe",
        "-c:v",
        "ppm",
        "-",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

/// Message d'erreur FFmpeg sans le préfixe technique « [module @ adresse] ».
fn clean_error(line: &str) -> String {
    let line = line.trim();
    let line = match (line.starts_with('['), line.find("] ")) {
        (true, Some(end)) => &line[end + 2..],
        _ => line,
    };
    line.chars().take(200).collect()
}

/// Lit les erreurs de FFmpeg ; renvoie la dernière à la fermeture du flux.
pub(super) fn capture_errors(child: &mut Child) -> JoinHandle<Option<String>> {
    let stderr = child.stderr.take();
    tokio::spawn(async move {
        let mut last = None;
        if let Some(stderr) = stderr {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if !line.trim().is_empty() {
                    last = Some(line);
                }
            }
        }
        last
    })
}

/// Motif de l'arrêt de FFmpeg (dernière erreur affichée).
pub(super) async fn stopped(child: &mut Child, errors: JoinHandle<Option<String>>) -> String {
    let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
    match tokio::time::timeout(Duration::from_secs(2), errors).await {
        Ok(Ok(Some(line))) => format!("lecture du flux impossible : {}", clean_error(&line)),
        _ => "flux vidéo interrompu".into(),
    }
}

/// Photo instantanée : dernière image analysée, encodée en JPEG.
pub async fn snapshot(app: &AppState, camera_id: Uuid) -> Result<Vec<u8>, String> {
    let frame = app
        .cameras
        .latest_frame(camera_id, SNAPSHOT_MAX_AGE)
        .ok_or("aucune image récente : analyse de l'image interrompue ou en cours de démarrage")?;
    tokio::task::spawn_blocking(move || frame.to_jpeg())
        .await
        .map_err(|e| e.to_string())?
}

/// Arguments FFmpeg : une seule image du flux, encodée en JPEG sur la sortie standard.
fn grab_args(url: &str) -> Vec<String> {
    [
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-rtsp_transport",
        "tcp",
        "-timeout",
        "15000000",
        "-i",
        url,
        "-an",
        "-sn",
        "-dn",
        "-frames:v",
        "1",
        "-vf",
        "scale='min(1280,iw)':-2",
        "-f",
        "image2pipe",
        "-c:v",
        "mjpeg",
        "-q:v",
        "4",
        "-",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

/// Photo prise directement sur le flux relayé, pour une caméra sans ONVIF ni
/// analyse de l'image (flux secondaire de préférence).
pub async fn grab_jpeg(app: &AppState, cam: &CameraRow) -> Result<Vec<u8>, String> {
    let client = app
        .cameras
        .client
        .clone()
        .ok_or("passerelle vidéo désactivée : photo impossible")?;
    let path = analysis_path(&cam.path_name, cam.substream_url.is_some(), &cam.transcode);
    let ffmpeg = &app.config.ffmpeg_path;
    let output = Command::new(ffmpeg)
        .args(grab_args(&client.rtsp_url(&path)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(Duration::from_secs(30), output)
        .await
        .map_err(|_| "la caméra n'a pas fourni d'image à temps".to_string())?
        .map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => format!("FFmpeg introuvable ({ffmpeg})"),
            _ => format!("lancement de FFmpeg impossible : {e}"),
        })?;
    if output.status.success() && !output.stdout.is_empty() {
        return Ok(output.stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(match stderr.lines().rev().find(|l| !l.trim().is_empty()) {
        Some(line) => format!("photo impossible : {}", clean_error(line)),
        None => "photo impossible : flux vidéo indisponible".into(),
    })
}

/// Attend que la passerelle serve le chemin analysé ; faux si l'arrêt est
/// demandé entre-temps. Avec `fresh_sync`, attend aussi une synchronisation
/// postérieure à l'appel : celle qui suit l'ajout ou la modification de la
/// caméra, sans quoi FFmpeg lirait un chemin absent ou sur le point d'être
/// reconfiguré.
pub(super) async fn path_served(
    app: &AppState,
    client: &MediaMtxClient,
    path: &str,
    fresh_sync: bool,
    token: &CancellationToken,
) -> Result<bool, String> {
    let since = Utc::now();
    if fresh_sync {
        // Sans attendre le passage périodique de la surveillance.
        app.cameras.sync_requested.notify_one();
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let gateway = app.cameras.gateway();
        let problem = if !gateway.last_sync_at.is_some_and(|t| !fresh_sync || t >= since) {
            gateway
                .last_error
                .unwrap_or_else(|| "passerelle vidéo en cours de synchronisation".into())
        } else {
            match client.list_paths().await {
                Ok(paths) if paths.iter().any(|p| p.name == path) => return Ok(true),
                Ok(_) => format!("chemin vidéo « {path} » absent de la passerelle"),
                Err(e) => e,
            }
        };
        if Instant::now() >= deadline {
            return Err(problem);
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            _ = token.cancelled() => return Ok(false),
        }
    }
}

/// Lecture et analyse continues du flux ; `Ok` uniquement à l'arrêt demandé.
pub(super) async fn session(
    app: &AppState,
    cam: &CameraRow,
    token: &CancellationToken,
    failures: &mut u32,
) -> Result<(), String> {
    let client = app
        .cameras
        .client
        .clone()
        .ok_or("passerelle vidéo désactivée : analyse de l'image impossible")?;
    let path = analysis_path(&cam.path_name, cam.substream_url.is_some(), &cam.transcode);
    if !path_served(app, &client, &path, *failures == 0, token).await? {
        return Ok(());
    }
    let url = client.rtsp_url(&path);
    let ffmpeg = &app.config.ffmpeg_path;
    let mut child = Command::new(ffmpeg)
        .args(ffmpeg_args(&url))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => format!("FFmpeg introuvable ({ffmpeg})"),
            _ => format!("lancement de FFmpeg impossible : {e}"),
        })?;
    let errors = capture_errors(&mut child);
    let stdout = child.stdout.take().ok_or("sortie de FFmpeg indisponible")?;
    let mut frames = BufReader::with_capacity(1 << 20, stdout);
    let mut detector = MotionDetector::new(cam.motion_sensitivity);
    let mut tracker = MotionTracker::default();
    let mut receiving = false;
    loop {
        let wait = if receiving { FRAME_TIMEOUT } else { FIRST_FRAME_TIMEOUT };
        let read = tokio::select! {
            r = tokio::time::timeout(wait, read_ppm(&mut frames)) => r,
            _ = token.cancelled() => {
                if tracker.active {
                    timeline::record_end(app.db.clone(), cam.id, Some(Detection::Motion), Utc::now()).await;
                }
                return Ok(());
            }
        };
        let frame = match read {
            Ok(Ok(Some(frame))) => Arc::new(frame),
            Ok(Ok(None)) => return Err(stopped(&mut child, errors).await),
            Ok(Err(e)) => return Err(format!("image illisible : {e}")),
            Err(_) => return Err(format!("aucune image reçue depuis {} s", wait.as_secs())),
        };
        if !receiving {
            receiving = true;
            *failures = 0;
            detection::listening_started(app, cam, SOURCE);
            tracing::info!(camera = %cam.name, "analyse de l'image démarrée");
        }
        let now = Utc::now();
        let motion = detector.analyze(&frame).is_some_and(|level| detector.is_motion(level));
        // Avant le signalement : la vignette de la détection est cette image.
        app.cameras.store_frame(cam.id, frame);
        let change = tracker.update(motion, now);
        if motion || change.is_some() {
            // Même représentation que les événements ONVIF : la dernière
            // activité suit le mouvement tant qu'il dure.
            let event = OnvifEvent {
                detection: Detection::Motion,
                active: tracker.active,
                initial: false,
            };
            app.cameras.update_activity(cam.id, |a| a.apply(&event, now));
        }
        match change {
            Some(true) => {
                detection::publish_status(app, cam.id);
                detection::detection_started(app, cam, Detection::Motion, now, SOURCE);
            }
            Some(false) => {
                detection::publish_status(app, cam.id);
                tokio::spawn(timeline::record_end(
                    app.db.clone(),
                    cam.id,
                    Some(Detection::Motion),
                    now,
                ));
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 320;
    const H: u32 = 180;

    /// Image en niveaux de gris décrite pixel par pixel.
    fn frame(f: impl Fn(u32, u32) -> u8) -> Frame {
        let mut rgb = Vec::with_capacity((W * H * 3) as usize);
        for y in 0..H {
            for x in 0..W {
                let v = f(x, y);
                rgb.extend([v, v, v]);
            }
        }
        Frame {
            width: W,
            height: H,
            rgb,
        }
    }

    /// Décor fixe, texturé.
    fn scene(x: u32, y: u32) -> u8 {
        (40 + (x * 7 + y * 3) % 50) as u8
    }

    /// Décor avec un carré clair de 40 pixels en (`left`, `top`).
    fn with_square(left: u32, top: u32) -> Frame {
        frame(|x, y| {
            if (left..left + 40).contains(&x) && (top..top + 40).contains(&y) {
                220
            } else {
                scene(x, y)
            }
        })
    }

    /// Détecteur ayant appris le décor.
    fn trained(sensitivity: i32) -> MotionDetector {
        let mut d = MotionDetector::new(sensitivity);
        let background = frame(scene);
        for _ in 0..=LEARNING_FRAMES {
            assert_eq!(d.analyze(&background), None, "apprentissage");
        }
        assert_eq!(d.analyze(&background), Some(0.0));
        d
    }

    #[test]
    fn moving_object_is_detected() {
        let mut d = trained(DEFAULT_SENSITIVITY);
        let level = d.analyze(&with_square(100, 60)).unwrap();
        assert!(d.is_motion(level), "niveau {level}");
        let level = d.analyze(&with_square(140, 60)).unwrap();
        assert!(d.is_motion(level), "niveau {level}");
        // Un petit objet n'est signalé qu'aux sensibilités élevées.
        let small = frame(|x, y| {
            if (100..112).contains(&x) && (60..72).contains(&y) {
                220
            } else {
                scene(x, y)
            }
        });
        let mut calm = trained(10);
        let level = calm.analyze(&small).unwrap();
        assert!(!calm.is_motion(level), "niveau {level}");
        let mut sensitive = trained(100);
        let level = sensitive.analyze(&small).unwrap();
        assert!(sensitive.is_motion(level), "niveau {level}");
    }

    #[test]
    fn exposure_change_is_not_motion() {
        let mut d = trained(DEFAULT_SENSITIVITY);
        let brighter = frame(|x, y| scene(x, y) + 30);
        assert_eq!(d.analyze(&brighter), Some(0.0));
    }

    #[test]
    fn whole_scene_change_restarts_learning() {
        let mut d = trained(DEFAULT_SENSITIVITY);
        // Autre décor (bascule infrarouge) : une luminance par cellule de 5 pixels.
        let night = frame(|x, y| ((x / 5 * 37 + y / 5 * 91) % 200 + 20) as u8);
        assert_eq!(d.analyze(&night), None);
        for _ in 0..LEARNING_FRAMES {
            assert_eq!(d.analyze(&night), None);
        }
        assert_eq!(d.analyze(&night), Some(0.0));
    }

    #[test]
    fn isolated_cells_are_noise() {
        // Une cellule de 5 × 5 pixels modifiée sur quatre en largeur et en
        // hauteur : 6 % de l'image, mais aucune cellule voisine.
        let mut d = trained(100);
        let speckled = frame(|x, y| {
            if (x / 5) % 4 == 0 && (y / 5) % 4 == 0 {
                250
            } else {
                scene(x, y)
            }
        });
        assert_eq!(d.analyze(&speckled), Some(0.0));
    }

    #[test]
    fn resolution_change_restarts_learning() {
        let mut d = trained(DEFAULT_SENSITIVITY);
        let small = Frame {
            width: 160,
            height: 90,
            rgb: vec![80; 160 * 90 * 3],
        };
        assert_eq!(d.analyze(&small), None);
    }

    #[test]
    fn detections_need_consecutive_frames_and_end_after_calm() {
        let t0 = Utc::now();
        let at = |half_seconds: i64| t0 + chrono::Duration::milliseconds(500 * half_seconds);
        let mut t = MotionTracker::default();
        assert_eq!(t.update(true, at(0)), None);
        assert_eq!(t.update(false, at(1)), None, "image isolée");
        assert_eq!(t.update(true, at(2)), None);
        assert_eq!(t.update(true, at(3)), Some(true));
        assert_eq!(t.update(true, at(4)), None);
        assert_eq!(t.update(false, at(10)), None, "calme depuis 3 s seulement");
        assert_eq!(t.update(true, at(11)), None, "toujours la même détection");
        assert_eq!(t.update(false, at(30)), None);
        assert_eq!(t.update(false, at(31)), Some(false));
        assert_eq!(t.update(false, at(40)), None);
    }

    #[tokio::test]
    async fn ppm_stream_is_split_into_frames() {
        let mut data = b"P6\n2 1\n255\n".to_vec();
        data.extend([1, 2, 3, 4, 5, 6]);
        data.extend(b"P6 # commentaire\n1 1 255\n");
        data.extend([7, 8, 9]);
        let mut r = data.as_slice();
        let first = read_ppm(&mut r).await.unwrap().unwrap();
        assert_eq!((first.width, first.height, first.rgb), (2, 1, vec![1, 2, 3, 4, 5, 6]));
        let second = read_ppm(&mut r).await.unwrap().unwrap();
        assert_eq!(second.rgb, vec![7, 8, 9]);
        assert_eq!(read_ppm(&mut r).await.unwrap(), None);

        for bad in [
            &b"P5\n1 1\n255\n\0"[..],
            b"P6\n0 1\n255\n",
            b"P6\n1 1\n65535\n\0\0\0\0\0\0",
            b"P6\nx",
        ] {
            assert!(read_ppm(&mut &bad[..]).await.is_err(), "{bad:?}");
        }
        // Image tronquée : flux interrompu en cours de lecture.
        assert!(read_ppm(&mut &b"P6\n2 2\n255\n\x01\x02"[..]).await.is_err());
    }

    #[test]
    fn frames_are_encoded_as_jpeg() {
        let jpeg = with_square(10, 10).to_jpeg().unwrap();
        let img = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((img.width(), img.height()), (W, H));
    }

    #[test]
    fn substream_and_original_source_are_preferred() {
        assert_eq!(analysis_path("cam-a", false, "none"), "cam-a");
        assert_eq!(analysis_path("cam-a", true, "none"), "cam-a-sub");
        assert_eq!(analysis_path("cam-a", false, "h264_720p"), "cam-a-src");
        assert_eq!(analysis_path("cam-a", true, "h264_1080p"), "cam-a-sub-src");
    }

    #[test]
    fn ffmpeg_errors_are_readable() {
        assert_eq!(
            clean_error("[in#0 @ 0x7db8c184c080] Error opening input: Server returned 404 Not Found"),
            "Error opening input: Server returned 404 Not Found"
        );
        assert_eq!(clean_error("  Conversion failed!  "), "Conversion failed!");
        let args = ffmpeg_args("rtsp://mediamtx:8554/cam-a-sub");
        let input = args.iter().position(|a| a == "-i").unwrap();
        assert_eq!(args[input + 1], "rtsp://mediamtx:8554/cam-a-sub");
        assert_eq!(args.last().map(String::as_str), Some("-"));
    }
}
