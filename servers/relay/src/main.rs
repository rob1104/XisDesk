use std::net::SocketAddr;

use tokio::net::UdpSocket;
use xisdesk_relay::{run_relay, RelayConfig};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init()
        .ok();

    let bind_addr: SocketAddr = std::env::var("XISDESK_RELAY_BIND")
        .unwrap_or_else(|_| "0.0.0.0:4433".to_string())
        .parse()?;
    let issuer_pubkey_hex = std::env::var("XISDESK_SIGNALING_PUBKEY_HEX")
        .map_err(|_| "falta la variable de entorno XISDESK_SIGNALING_PUBKEY_HEX")?;

    let socket = UdpSocket::bind(bind_addr).await?;
    tracing::info!(addr = %bind_addr, "iniciando xisdesk-relay (blind UDP)");
    run_relay(socket, RelayConfig::new(issuer_pubkey_hex)).await?;
    Ok(())
}
