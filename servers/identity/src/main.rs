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

    let data_file = std::env::var("XISDESK_IDENTITY_DATA_FILE")
        .unwrap_or_else(|_| "xisdesk_accounts.json".to_string());
    let updates_dir =
        std::env::var("XISDESK_UPDATES_DIR").unwrap_or_else(|_| "updates".to_string());
    let issuer_keypair = DeviceKeypair::generate();
    let state = IdentityState::new_with_dirs(
        issuer_keypair,
        Some(data_file.clone().into()),
        updates_dir.clone().into(),
    );
    tracing::info!(
        addr = %bind_addr,
        data_file = %data_file,
        updates_dir = %updates_dir,
        issuer_pubkey = %state.issuer_pubkey_hex(),
        "iniciando xisdesk-identity"
    );

    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
