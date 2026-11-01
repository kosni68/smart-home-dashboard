//! Écoute du son d'une caméra : niveau sonore mesuré en continu (babyphone).
//!
//! FFmpeg lit la seule piste audio du flux relayé par MediaMTX (le flux vidéo
//! n'est pas transmis : `-allowed_media_types audio`) et la convertit en PCM
//! 16 bits mono à [`SAMPLE_RATE`] Hz. Le niveau de chaque bloc de
//! [`BLOCK_MS`] ms est exprimé en dBFS (0 : pleine échelle, [`SILENCE_DB`] :
//! silence numérique) ; [`NoiseTracker`] en déduit le début et la fin d'un
//! épisode de bruit (pleurs).

use std::{io, process::Stdio, time::Duration};

use chrono::{DateTime, Utc};
use tokio::{
    io::{AsyncReadExt, BufReader},
    process::Command,
};
use tokio_util::sync::CancellationToken;

use super::{
    CameraRow, mediamtx,
    motion::{analysis_path, capture_errors, path_served, stopped},
};
use crate::state::AppState;

pub const SAMPLE_RATE: u32 = 8000;
/// Durée d'un bloc mesuré (millisecondes).
pub const BLOCK_MS: u32 = 250;
pub const BLOCK_SECONDS: f64 = BLOCK_MS as f64 / 1000.0;
const BLOCK_BYTES: usize = (SAMPLE_RATE * BLOCK_MS / 1000) as usize * 2;
/// Niveau plancher (silence numérique).
pub const SILENCE_DB: f64 = -96.0;
/// Pause tolérée entre deux bruits d'un épisode en formation (respiration
/// entre deux pleurs), en secondes.
const GAP_SECONDS: f64 = 2.0;
/// Attente maximale du premier bloc (démarrage du flux à la demande compris).
const FIRST_BLOCK_TIMEOUT: Duration = Duration::from_secs(40);
const BLOCK_TIMEOUT: Duration = Duration::from_secs(20);

/// Niveau RMS d'échantillons 16 bits, en dBFS.
pub fn level_db(samples: &[i16]) -> f64 {
    if samples.is_empty() {
        return SILENCE_DB;
    }
    let energy: f64 = samples.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / samples.len() as f64;
    let rms = energy.sqrt();
    if rms <= 0.0 {
        return SILENCE_DB;
    }
    (20.0 * (rms / 32768.0).log10()).max(SILENCE_DB)
}

/// Échantillons PCM 16 bits petit-boutiste.
pub fn decode_s16le(bytes: &[u8]) -> Vec<i16> {
    bytes
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect()
}

/// Réglages de détection d'un épisode de bruit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoiseRule {
    /// Niveau (dBFS) à partir duquel un bloc est bruyant.
    pub threshold_db: f64,
    /// Durée de bruit cumulée (pauses courtes comprises) avant le signalement.
    pub trigger_seconds: u32,
    /// Durée de calme qui clôt l'épisode.
    pub calm_seconds: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NoiseChange {
    Started {
        at: DateTime<Utc>,
    },
    Ended {
        started_at: DateTime<Utc>,
        seconds: u32,
        peak_db: f64,
    },
}

/// Début et fin des épisodes de bruit d'après le niveau de chaque bloc.
#[derive(Debug, Default)]
pub struct NoiseTracker {
    pub active: bool,
    /// Durée de bruit cumulée de l'épisode en formation.
    loud_seconds: f64,
    burst_start: Option<DateTime<Utc>>,
    last_loud: Option<DateTime<Utc>>,
    peak_db: f64,
}

impl NoiseTracker {
    pub fn update(&mut self, level: f64, rule: &NoiseRule, now: DateTime<Utc>) -> Option<NoiseChange> {
        let since_loud = self.last_loud.map(|t| (now - t).num_milliseconds() as f64 / 1000.0);
        if level >= rule.threshold_db {
            if !self.active && since_loud.is_none_or(|s| s > GAP_SECONDS) {
                self.loud_seconds = 0.0;
                self.burst_start = Some(now);
                self.peak_db = level;
            }
            self.loud_seconds += BLOCK_SECONDS;
            self.last_loud = Some(now);
            self.peak_db = self.peak_db.max(level);
            if !self.active && self.loud_seconds >= f64::from(rule.trigger_seconds) {
                self.active = true;
                return Some(NoiseChange::Started {
                    at: self.burst_start.unwrap_or(now),
                });
            }
        } else if self.active && since_loud.is_none_or(|s| s >= f64::from(rule.calm_seconds)) {
            self.active = false;
            self.loud_seconds = 0.0;
            let started_at = self.burst_start.unwrap_or(now);
            let last = self.last_loud.unwrap_or(now);
            let seconds = ((last - started_at).num_milliseconds() as f64 / 1000.0 + BLOCK_SECONDS).round();
            return Some(NoiseChange::Ended {
                started_at,
                seconds: seconds.max(0.0) as u32,
                peak_db: self.peak_db,
            });
        }
        None
    }
}

/// Événements d'une écoute.
pub enum SoundEvent {
    /// Premier bloc reçu : écoute établie.
    Listening,
    /// Niveau d'un bloc de [`BLOCK_MS`] ms.
    Level(f64),
}

/// Chemin écouté : flux secondaire s'il est demandé et existe, et source
/// d'origine plutôt que le flux transcodé.
pub fn listen_path(cam: &CameraRow, prefer_substream: bool) -> String {
    analysis_path(
        &cam.path_name,
        prefer_substream && cam.substream_url.is_some(),
        &cam.transcode,
    )
}

/// Arguments FFmpeg : piste audio seule, en PCM 16 bits mono, sur la sortie standard.
fn ffmpeg_args(url: &str) -> Vec<String> {
    let rate = SAMPLE_RATE.to_string();
    [
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-rtsp_transport",
        "tcp",
        "-timeout",
        "15000000",
        "-allowed_media_types",
        "audio",
        "-i",
        url,
        "-vn",
        "-sn",
        "-dn",
        "-ac",
        "1",
        "-ar",
        rate.as_str(),
        "-f",
        "s16le",
        "-",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

/// Lecture et mesure continues du son ; `Ok` uniquement à l'arrêt demandé.
pub async fn listen(
    app: &AppState,
    cam: &CameraRow,
    prefer_substream: bool,
    token: &CancellationToken,
    failures: &mut u32,
    mut on_event: impl FnMut(SoundEvent),
) -> Result<(), String> {
    let client = app
        .cameras
        .client
        .clone()
        .ok_or("passerelle vidéo désactivée : écoute impossible")?;
    let tracks = app.cameras.status(cam.id).source_tracks;
    if !tracks.is_empty() && tracks.iter().all(|t| mediamtx::is_video_codec(t)) {
        return Err("la caméra ne transmet pas de son (aucune piste audio)".into());
    }
    let path = listen_path(cam, prefer_substream);
    if !path_served(app, &client, &path, *failures == 0, token).await? {
        return Ok(());
    }
    let ffmpeg = &app.config.ffmpeg_path;
    let mut child = Command::new(ffmpeg)
        .args(ffmpeg_args(&client.rtsp_url(&path)))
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
    let mut audio = BufReader::with_capacity(BLOCK_BYTES * 8, stdout);
    let mut block = vec![0u8; BLOCK_BYTES];
    let mut receiving = false;
    loop {
        let wait = if receiving { BLOCK_TIMEOUT } else { FIRST_BLOCK_TIMEOUT };
        let read = tokio::select! {
            r = tokio::time::timeout(wait, audio.read_exact(&mut block)) => r,
            _ = token.cancelled() => return Ok(()),
        };
        match read {
            Ok(Ok(_)) => {}
            Ok(Err(e)) if e.kind() == io::ErrorKind::UnexpectedEof => return Err(stopped(&mut child, errors).await),
            Ok(Err(e)) => return Err(format!("son illisible : {e}")),
            Err(_) => return Err(format!("aucun son reçu depuis {} s", wait.as_secs())),
        }
        if !receiving {
            receiving = true;
            *failures = 0;
            tracing::info!(camera = %cam.name, "écoute du son démarrée");
            on_event(SoundEvent::Listening);
        }
        on_event(SoundEvent::Level(level_db(&decode_s16le(&block))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULE: NoiseRule = NoiseRule {
        threshold_db: -40.0,
        trigger_seconds: 2,
        calm_seconds: 10,
    };

    #[test]
    fn levels_are_expressed_in_dbfs() {
        assert_eq!(level_db(&[]), SILENCE_DB);
        assert_eq!(level_db(&[0; 100]), SILENCE_DB);
        // Signal carré pleine échelle : 0 dBFS.
        let full: Vec<i16> = (0..100)
            .map(|i| if i % 2 == 0 { i16::MAX } else { -i16::MAX })
            .collect();
        assert!(level_db(&full).abs() < 0.01, "{}", level_db(&full));
        // Amplitude divisée par 10 : -20 dB.
        let tenth: Vec<i16> = full.iter().map(|s| s / 10).collect();
        assert!((level_db(&tenth) + 20.0).abs() < 0.05, "{}", level_db(&tenth));
    }

    #[test]
    fn pcm_is_little_endian() {
        assert_eq!(
            decode_s16le(&[0x01, 0x00, 0xff, 0xff, 0x00, 0x80, 0x07]),
            vec![1, -1, i16::MIN]
        );
    }

    fn at(t0: DateTime<Utc>, block: i64) -> DateTime<Utc> {
        t0 + chrono::Duration::milliseconds(i64::from(BLOCK_MS) * block)
    }

    #[test]
    fn short_noises_are_ignored() {
        let t0 = Utc::now();
        let mut t = NoiseTracker::default();
        // Porte qui claque : 1 s de bruit, puis calme.
        for b in 0..4 {
            assert_eq!(t.update(-20.0, &RULE, at(t0, b)), None);
        }
        for b in 4..40 {
            assert_eq!(t.update(-60.0, &RULE, at(t0, b)), None);
        }
        // Nouveau bruit d'1 s bien plus tard : le cumul est reparti de zéro.
        for b in 40..44 {
            assert_eq!(t.update(-20.0, &RULE, at(t0, b)), None);
        }
        assert!(!t.active);
    }

    #[test]
    fn crying_with_pauses_starts_then_ends_after_calm() {
        let t0 = Utc::now();
        let mut t = NoiseTracker::default();
        // Pleurs de 1 s séparés de pauses de 1 s (respiration) : 2 s cumulées
        // au 2e pleur.
        let mut started = None;
        for b in 0..12 {
            let loud = (b / 4) % 2 == 0;
            if let Some(change) = t.update(if loud { -25.0 } else { -60.0 }, &RULE, at(t0, b)) {
                started = Some((b, change));
            }
        }
        assert_eq!(started, Some((11, NoiseChange::Started { at: t0 })));
        assert!(t.active);
        // Calme : l'épisode se termine 10 s après le dernier bruit (bloc 11).
        for b in 12..51 {
            assert_eq!(t.update(-60.0, &RULE, at(t0, b)), None, "bloc {b}");
        }
        match t.update(-60.0, &RULE, at(t0, 51)) {
            Some(NoiseChange::Ended {
                started_at,
                seconds,
                peak_db,
            }) => {
                assert_eq!(started_at, t0);
                assert_eq!(seconds, 3);
                assert_eq!(peak_db, -25.0);
            }
            other => panic!("fin attendue, obtenu {other:?}"),
        }
        assert!(!t.active);
    }

    #[test]
    fn noise_during_episode_extends_it() {
        let t0 = Utc::now();
        let mut t = NoiseTracker::default();
        for b in 0..8 {
            t.update(-30.0, &RULE, at(t0, b));
        }
        assert!(t.active);
        // 8 s de calme, puis un nouveau pleur : toujours le même épisode.
        for b in 8..40 {
            assert_eq!(t.update(-60.0, &RULE, at(t0, b)), None);
        }
        assert_eq!(t.update(-10.0, &RULE, at(t0, 40)), None);
        for b in 41..80 {
            assert_eq!(t.update(-60.0, &RULE, at(t0, b)), None, "bloc {b}");
        }
        match t.update(-60.0, &RULE, at(t0, 80)) {
            Some(NoiseChange::Ended { seconds, peak_db, .. }) => {
                assert_eq!(seconds, 10);
                assert_eq!(peak_db, -10.0);
            }
            other => panic!("fin attendue, obtenu {other:?}"),
        }
    }

    #[test]
    fn ffmpeg_reads_audio_only() {
        let args = ffmpeg_args("rtsp://mediamtx:8554/cam-a-sub");
        let input = args.iter().position(|a| a == "-i").unwrap();
        assert_eq!(args[input + 1], "rtsp://mediamtx:8554/cam-a-sub");
        let allowed = args.iter().position(|a| a == "-allowed_media_types").unwrap();
        assert!(allowed < input, "option d'entrée");
        assert_eq!(args[allowed + 1], "audio");
        assert!(args.contains(&"s16le".to_string()));
        assert_eq!(args.last().map(String::as_str), Some("-"));
    }
}
