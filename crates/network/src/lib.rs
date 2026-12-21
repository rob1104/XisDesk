//! Clientes reales de red y tipos base de transporte P2P/Relay para XisDesk.

pub mod identity_client;
pub mod relay_client;
pub mod signaling_client;

use std::net::SocketAddr;

pub use identity_client::{
    AccountAuthResponse, AccountPublic, DevicePublicRecord, IdentityClient, IssuedToken,
    RegisterDevicePayload, SavedDeviceRecord, UpdateReleaseManifest, UpsertSavedDevicePayload,
};
pub use relay_client::RelayClient;
pub use signaling_client::{check_devices_presence, SignalingClient};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use xisdesk_protocol::ALPN_NAME;

pub type Result<T> = std::result::Result<T, NetworkError>;

#[derive(Debug, Error)]
pub enum NetworkError {
    #[error("no se pudo conectar al endpoint: {0}")]
    ConnectFailed(String),

    #[error("error de protocolo de red: {0}")]
    Protocol(String),

    #[error("tiempo de espera agotado al negociar transporte")]
    Timeout,

    #[error("candidato de red inválido: {0}")]
    InvalidCandidate(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportKind {
    DirectP2p,
    Relay,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkCandidate {
    pub addr: SocketAddr,
    pub kind: TransportKind,
    pub priority: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransportConfig {
    pub alpn: String,
    pub heartbeat_interval_secs: u64,
    pub idle_timeout_secs: u64,
    pub enable_relay_fallback: bool,
}

impl Default for TransportConfig {
    fn default() -> Self {
        Self {
            alpn: ALPN_NAME.to_string(),
            heartbeat_interval_secs: 5,
            idle_timeout_secs: 15,
            enable_relay_fallback: true,
        }
    }
}
