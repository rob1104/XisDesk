//! Sincronización bidireccional de portapapeles (texto e imagen PNG)
//! habilitable/deshabilitable por sesión y con deduplicación SHA-256 para evitar bucles.

use serde::{Deserialize, Serialize};
use thiserror::Error;
use xisdesk_protocol::{ChannelId, Frame, ProtocolError};
use xisdesk_security::sha256_hex;

pub const DEFAULT_MAX_CLIPBOARD_BYTES: usize = 8 * 1024 * 1024; // 8 MiB
pub const MSG_CLIPBOARD_SYNC: u8 = 0x01;

pub type Result<T> = std::result::Result<T, ClipboardError>;

#[derive(Debug, Error)]
pub enum ClipboardError {
    #[error("sincronización de portapapeles deshabilitada en esta sesión")]
    Disabled,

    #[error("contenido excede el límite permitido: {size} > {max} bytes")]
    PayloadTooLarge { size: usize, max: usize },

    #[error("error de protocolo de portapapeles: {0}")]
    Protocol(#[from] ProtocolError),

    #[error("error de serialización: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("mensaje de portapapeles inválido: {0}")]
    InvalidMessage(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum ClipboardContent {
    Text(String),
    ImagePng(Vec<u8>),
}

impl ClipboardContent {
    pub fn byte_len(&self) -> usize {
        match self {
            Self::Text(s) => s.len(),
            Self::ImagePng(b) => b.len(),
        }
    }

    pub fn digest_hex(&self) -> String {
        match self {
            Self::Text(s) => sha256_hex(s.as_bytes()),
            Self::ImagePng(b) => sha256_hex(b),
        }
    }
}

/// Controla si la sincronización está activa en la sesión y evita reenviar duplicados.
#[derive(Debug)]
pub struct ClipboardSyncGuard {
    enabled: bool,
    max_bytes: usize,
    last_hash_hex: Option<String>,
}

impl ClipboardSyncGuard {
    pub fn new(enabled: bool, max_bytes: usize) -> Self {
        Self {
            enabled,
            max_bytes,
            last_hash_hex: None,
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Determina si un cambio local debe propagarse al equipo remoto.
    pub fn should_sync(&mut self, content: &ClipboardContent) -> Result<bool> {
        if !self.enabled {
            return Err(ClipboardError::Disabled);
        }
        let size = content.byte_len();
        if size > self.max_bytes {
            return Err(ClipboardError::PayloadTooLarge {
                size,
                max: self.max_bytes,
            });
        }
        let hash = content.digest_hex();
        if self.last_hash_hex.as_deref() == Some(hash.as_str()) {
            return Ok(false);
        }
        self.last_hash_hex = Some(hash);
        Ok(true)
    }
}

pub fn encode_clipboard_content(content: &ClipboardContent) -> Result<Frame> {
    let payload = serde_json::to_vec(content)?;
    Ok(Frame::new(
        ChannelId::Clipboard,
        MSG_CLIPBOARD_SYNC,
        0,
        payload,
    )?)
}

pub fn decode_clipboard_content(frame: &Frame) -> Result<ClipboardContent> {
    if frame.header.channel != ChannelId::Clipboard {
        return Err(ClipboardError::InvalidMessage(format!(
            "canal inesperado: {:?}",
            frame.header.channel
        )));
    }
    Ok(serde_json::from_slice(&frame.payload)?)
}

/// Interfaz nativa de acceso al portapapeles del sistema operativo.
pub trait ClipboardBackend: Send {
    fn read(&self) -> Result<Option<ClipboardContent>>;
    fn write(&mut self, content: &ClipboardContent) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_respects_enabled_flag_and_deduplicates() -> Result<()> {
        let mut guard = ClipboardSyncGuard::new(false, DEFAULT_MAX_CLIPBOARD_BYTES);
        let item = ClipboardContent::Text("soporte-xisdesk".to_string());
        assert!(matches!(
            guard.should_sync(&item),
            Err(ClipboardError::Disabled)
        ));

        guard.set_enabled(true);
        assert!(guard.should_sync(&item)?);
        assert!(!guard.should_sync(&item)?);
        Ok(())
    }

    #[test]
    fn clipboard_wire_roundtrip() -> Result<()> {
        let item = ClipboardContent::Text("hola mundo".to_string());
        let frame = encode_clipboard_content(&item)?;
        assert_eq!(decode_clipboard_content(&frame)?, item);
        Ok(())
    }
}
