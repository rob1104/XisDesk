use std::net::SocketAddr;

use xisdesk_security::DeviceKeypair;
use xisdesk_signaling::{build_router, SignalingState};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init()
        .ok();

    let bind_addr: SocketAddr = std::env::var("XISDESK_SIGNALING_BIND")
        .unwrap_or_else(|_| "0.0.0.0:8444".to_string())
        .parse()?;
    let relay_addr =
        std::env::var("XISDESK_RELAY_ADDR").unwrap_or_else(|_| "127.0.0.1:4433".to_string());

    let state = SignalingState::new(DeviceKeypair::generate(), relay_addr);
    tracing::info!(
        addr = %bind_addr,
        issuer_pubkey = %state.issuer_pubkey_hex(),
        "iniciando xisdesk-signaling"
    );

    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
