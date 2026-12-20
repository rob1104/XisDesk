//! Identidad persistente de dispositivo (sin basarse en datos sensibles de hardware).

use std::fs;
use std::path::Path;

use chrono::{DateTime, Utc};
use rand::Rng;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;
use xisdesk_core::SystemInfo;

pub type Result<T> = std::result::Result<T, DeviceError>;

#[derive(Debug, Error)]
pub enum DeviceError {
    #[error("error de E/S al acceder a la identidad del dispositivo: {0}")]
    Io(#[from] std::io::Error),

    #[error("error al serializar/deserializar la identidad: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("identificador de dispositivo inválido: {0}")]
    InvalidDeviceId(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceIdentity {
    /// Identificador interno único (UUIDv7).
    pub internal_id: Uuid,
    /// Identificador legible de 9 dígitos generado aleatoriamente (ej. "482910374").
    pub device_id: String,
    pub display_name: String,
    pub created_at: DateTime<Utc>,
    pub system: SystemInfo,
}

impl DeviceIdentity {
    /// Genera una nueva identidad de dispositivo usando aleatoriedad del SO.
    pub fn generate() -> Self {
        let mut rng = rand::rngs::OsRng;
        let num: u32 = rng.gen_range(100_000_000..=999_999_999);
        let system = SystemInfo::collect();

        Self {
            internal_id: Uuid::now_v7(),
            device_id: num.to_string(),
            display_name: system.hostname.clone(),
            created_at: Utc::now(),
            system,
        }
    }

    /// Formatea el ID de 9 dígitos como `XXX XXX XXX` para lectura rápida.
    pub fn formatted_id(&self) -> String {
        if self.device_id.len() == 9 {
            format!(
                "{} {} {}",
                &self.device_id[0..3],
                &self.device_id[3..6],
                &self.device_id[6..9]
            )
        } else {
            self.device_id.clone()
        }
    }

    /// Carga la identidad desde `path` o la crea y persiste si aún no existe.
    pub fn load_or_create(path: &Path) -> Result<Self> {
        if path.exists() {
            let raw = fs::read_to_string(path)?;
            let identity: Self = serde_json::from_str(&raw)?;
            validate_device_id(&identity.device_id)?;
            return Ok(identity);
        }

        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }

        let identity = Self::generate();
        let json = serde_json::to_string_pretty(&identity)?;
        fs::write(path, json)?;
        Ok(identity)
    }
}

/// Normaliza y valida un `device_id` de 9 dígitos (ignora espacios o guiones).
pub fn normalize_device_id(input: &str) -> Result<String> {
    let digits: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    validate_device_id(&digits)?;
    Ok(digits)
}

pub fn validate_device_id(id: &str) -> Result<()> {
    if id.len() != 9 || !id.chars().all(|c| c.is_ascii_digit()) {
        return Err(DeviceError::InvalidDeviceId(id.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_nine_digit_id() -> Result<()> {
        let id = DeviceIdentity::generate();
        validate_device_id(&id.device_id)?;
        assert_eq!(id.formatted_id().len(), 11);
        Ok(())
    }

    #[test]
    fn normalizes_spaced_and_hyphenated_ids() -> Result<()> {
        assert_eq!(normalize_device_id("482 910-374")?, "482910374");
        assert!(normalize_device_id("12345").is_err());
        assert!(normalize_device_id("12345678a").is_err());
        Ok(())
    }

    #[test]
    fn load_or_create_persists_identity() -> Result<()> {
        let temp_dir = std::env::temp_dir().join(format!("xisdesk-test-{}", Uuid::new_v4()));
        let file = temp_dir.join("device.json");
        let first = DeviceIdentity::load_or_create(&file)?;
        let second = DeviceIdentity::load_or_create(&file)?;
        assert_eq!(first.internal_id, second.internal_id);
        assert_eq!(first.device_id, second.device_id);
        let _ = fs::remove_dir_all(&temp_dir);
        Ok(())
    }
}
