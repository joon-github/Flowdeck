use std::process::ExitCode;

use flowdeck_relay::Config;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> ExitCode {
    let config = match Config::parse(std::env::args().skip(1), |name| std::env::var(name).ok()) {
        Ok(config) => config,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .init();
    let relay = match flowdeck_relay::start(config).await {
        Ok(relay) => relay,
        Err(error) => {
            eprintln!("cannot start relay: {error}");
            return ExitCode::FAILURE;
        }
    };
    for (role, addr) in [
        ("web", relay.web),
        ("signal", relay.signal),
        ("preview", relay.preview),
    ] {
        if let Some(addr) = addr {
            info!(role, result = "listening", %addr);
        }
    }
    let _ = tokio::signal::ctrl_c().await;
    ExitCode::SUCCESS
}
