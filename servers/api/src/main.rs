use std::net::SocketAddr;

use xisdesk_api::{build_router, ApiState};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init()
        .ok();

    let bind_addr: SocketAddr = std::env::var("XISDESK_API_BIND")
        .unwrap_or_else(|_| "0.0.0.0:8445".to_string())
        .parse()?;

    let state = ApiState::new();
    tracing::info!(addr = %bind_addr, "iniciando xisdesk-api");
    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
