use smart_home::{app, config::AppConfig};

#[tokio::main]
async fn main() {
    let config = match AppConfig::from_env() {
        Ok(config) => config,
        Err(err) => {
            eprintln!("Configuration invalide : {err}");
            std::process::exit(2);
        }
    };
    app::init_tracing(&config);
    if let Err(err) = app::run(config).await {
        tracing::error!(error = %format!("{err:#}"), "arrêt du backend sur erreur");
        std::process::exit(1);
    }
}
