use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    time::Duration,
};

use smart_home::{app, config::AppConfig};

/// `smart-home-backend healthcheck` : interroge `/health` en local (utilisé
/// par le healthcheck Docker, l'image d'exécution n'ayant ni shell ni curl).
fn healthcheck() -> ! {
    let port = std::env::var("BIND_ADDR")
        .ok()
        .and_then(|a| a.parse::<SocketAddr>().ok())
        .map(|a| a.port())
        .unwrap_or(8080);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let ok = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .and_then(|mut stream| {
            stream.set_read_timeout(Some(Duration::from_secs(3)))?;
            stream.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
            let mut response = String::new();
            stream.read_to_string(&mut response)?;
            Ok(response.starts_with("HTTP/1.1 200"))
        })
        .unwrap_or(false);
    std::process::exit(if ok { 0 } else { 1 });
}

#[tokio::main]
async fn main() {
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        healthcheck();
    }
    let config = match AppConfig::from_env() {
        Ok(config) => config,
        Err(err) => {
            eprintln!("Configuration invalide : {err}");
            std::process::exit(2);
        }
    };
    app::init_tracing(&config);
    // `smart-home-backend migrate` : applique les migrations puis s'arrête
    // (elles sont aussi appliquées automatiquement à chaque démarrage).
    if std::env::args().nth(1).as_deref() == Some("migrate") {
        let result = async {
            let db = smart_home::storage::connect(&config.database_url, 2).await?;
            smart_home::storage::MIGRATOR.run(&db).await?;
            anyhow::Ok(())
        }
        .await;
        match result {
            Ok(()) => {
                tracing::info!("migrations appliquées");
                std::process::exit(0);
            }
            Err(err) => {
                tracing::error!(error = %format!("{err:#}"), "échec des migrations");
                std::process::exit(1);
            }
        }
    }
    if let Err(err) = app::run(config).await {
        tracing::error!(error = %format!("{err:#}"), "arrêt du backend sur erreur");
        std::process::exit(1);
    }
}
