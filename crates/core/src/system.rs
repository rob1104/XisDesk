//! Información básica del sistema operativo (sin datos sensibles de hardware).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemInfo {
    pub os_name: String,
    pub os_family: String,
    pub arch: String,
    pub hostname: String,
    pub client_version: String,
}

impl SystemInfo {
    pub fn collect() -> Self {
        let hostname = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "unknown-host".to_string());

        Self {
            os_name: std::env::consts::OS.to_string(),
            os_family: std::env::consts::FAMILY.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            hostname,
            client_version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }
}
