use std::net::SocketAddr;

use xisdesk_identity::{build_router, IdentityState};
use xisdesk_security::DeviceKeypair;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init()
        .ok();

    let bind_addr: SocketAddr = std::env::var("XISDESK_IDENTITY_BIND")
        .unwrap_or_else(|_| "0.0.0.0:8443".to_string())
        .parse()?;

    let issuer_keypair = DeviceKeypair::generate();
    let state = IdentityState::new(issuer_keypair);
    tracing::info!(
        addr = %bind_addr,
        issuer_pubkey = %state.issuer_pubkey_hex(),
        "iniciando xisdesk-identity"
    );

    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
