//! Test de joignabilité d'une caméra : connexion TCP puis requête RTSP
//! DESCRIBE (sans authentification Digest) afin d'identifier les codecs.

use std::time::Duration;

use serde::Serialize;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

#[derive(Debug, Clone, Serialize, Default)]
pub struct ProbeResult {
    pub tcp_reachable: bool,
    pub rtsp_status: Option<u16>,
    pub codecs: Vec<String>,
    pub message: String,
}

pub async fn tcp_reachable(host: &str, port: u16, timeout: Duration) -> bool {
    matches!(
        tokio::time::timeout(timeout, TcpStream::connect((host, port))).await,
        Ok(Ok(_))
    )
}

pub async fn probe_rtsp(url: &str, host: &str, port: u16) -> ProbeResult {
    let mut result = ProbeResult::default();
    let mut stream = match tokio::time::timeout(Duration::from_secs(3), TcpStream::connect((host, port))).await {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            result.message = format!("connexion TCP impossible vers {host}:{port} : {e}");
            return result;
        }
        Err(_) => {
            result.message = format!("délai de connexion dépassé vers {host}:{port}");
            return result;
        }
    };
    result.tcp_reachable = true;
    let request = format!(
        "DESCRIBE {url} RTSP/1.0\r\nCSeq: 2\r\nAccept: application/sdp\r\nUser-Agent: smart-home-dashboard\r\n\r\n"
    );
    if stream.write_all(request.as_bytes()).await.is_err() {
        result.message = "port ouvert mais envoi RTSP impossible".into();
        return result;
    }
    let mut buf = Vec::with_capacity(4096);
    let read = tokio::time::timeout(Duration::from_secs(4), async {
        let mut chunk = [0u8; 2048];
        loop {
            match stream.read(&mut chunk).await {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if response_complete(&buf) || buf.len() > 64 * 1024 {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    })
    .await;
    if read.is_err() && buf.is_empty() {
        result.message = "port ouvert mais aucune réponse RTSP".into();
        return result;
    }
    let text = String::from_utf8_lossy(&buf);
    result.rtsp_status = parse_status(&text);
    result.codecs = parse_sdp_codecs(&text);
    result.message = match result.rtsp_status {
        Some(200) if !result.codecs.is_empty() => format!("flux disponible ({})", result.codecs.join(", ")),
        Some(200) => "flux disponible".into(),
        Some(401) => {
            "la caméra exige une authentification : renseignez les identifiants (le test ne gère pas Digest)".into()
        }
        Some(404) => "chemin du flux introuvable sur la caméra".into(),
        Some(code) => format!("réponse RTSP inattendue ({code})"),
        None => "réponse non RTSP".into(),
    };
    result
}

fn response_complete(buf: &[u8]) -> bool {
    let text = String::from_utf8_lossy(buf);
    let Some(header_end) = text.find("\r\n\r\n") else {
        return false;
    };
    let length = text[..header_end]
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
        })
        .unwrap_or(0);
    buf.len() >= header_end + 4 + length
}

fn parse_status(text: &str) -> Option<u16> {
    let line = text.lines().next()?;
    let mut parts = line.split_whitespace();
    if !parts.next()?.starts_with("RTSP/") {
        return None;
    }
    parts.next()?.parse().ok()
}

/// Extrait les codecs des lignes `a=rtpmap:<pt> <codec>/<horloge>`.
pub fn parse_sdp_codecs(text: &str) -> Vec<String> {
    let mut codecs: Vec<String> = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("a=rtpmap:"))
        .filter_map(|rest| rest.split_whitespace().nth(1))
        .filter_map(|c| c.split('/').next())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    codecs.dedup();
    codecs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rtsp_status_and_codecs() {
        let resp = "RTSP/1.0 200 OK\r\nCSeq: 2\r\nContent-Length: 10\r\n\r\nv=0\r\nm=video 0 RTP/AVP 96\r\na=rtpmap:96 H265/90000\r\nm=audio 0 RTP/AVP 0\r\na=rtpmap:0 PCMU/8000\r\n";
        assert_eq!(parse_status(resp), Some(200));
        assert_eq!(parse_sdp_codecs(resp), vec!["H265", "PCMU"]);
        assert_eq!(parse_status("HTTP/1.1 400 Bad"), None);
    }

    #[test]
    fn detects_complete_responses() {
        assert!(response_complete(b"RTSP/1.0 401 Unauthorized\r\nCSeq: 2\r\n\r\n"));
        assert!(!response_complete(b"RTSP/1.0 200 OK\r\nContent-Length: 50\r\n\r\nv=0"));
    }

    #[tokio::test]
    async fn closed_port_is_reported() {
        let r = probe_rtsp("rtsp://127.0.0.1:1/x", "127.0.0.1", 1).await;
        assert!(!r.tcp_reachable);
        assert!(!r.message.is_empty());
    }
}
