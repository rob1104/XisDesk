//! Transferencia bidireccional de archivos en chunks con reanudación,
//! sanitización de rutas y verificación de integridad SHA-256.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;
use xisdesk_protocol::{ChannelId, Frame, ProtocolError};
use xisdesk_security::sha256_hex;

pub const DEFAULT_CHUNK_SIZE: usize = 256 * 1024; // 256 KiB
pub const MSG_FILE_TRANSFER: u8 = 0x01;

pub type Result<T> = std::result::Result<T, FileTransferError>;

#[derive(Debug, Error)]
pub enum FileTransferError {
    #[error("ruta insegura rechazada (posible path traversal): {0}")]
    UnsafePath(String),

    #[error("offset de chunk inválido: esperado {expected}, recibido {actual}")]
    UnexpectedOffset { expected: u64, actual: u64 },

    #[error("verificación de integridad fallida: hash esperado {expected}, actual {actual}")]
    IntegrityMismatch { expected: String, actual: String },

    #[error("error de protocolo: {0}")]
    Protocol(#[from] ProtocolError),

    #[error("error de serialización: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("mensaje de transferencia inválido: {0}")]
    InvalidMessage(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FileTransferMessage {
    Offer {
        transfer_id: Uuid,
        relative_path: String,
        total_bytes: u64,
        sha256_hex: String,
        is_sensitive: bool,
    },
    ResumeRequest {
        transfer_id: Uuid,
        offset: u64,
    },
    Chunk {
        transfer_id: Uuid,
        offset: u64,
        data: Vec<u8>,
    },
    Cancel {
        transfer_id: Uuid,
        reason: String,
    },
    Complete {
        transfer_id: Uuid,
        verified_sha256_hex: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct TransferProgress {
    pub transfer_id: Uuid,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub percent: f32,
}

impl TransferProgress {
    pub fn compute(transfer_id: Uuid, bytes_transferred: u64, total_bytes: u64) -> Self {
        let percent = if total_bytes == 0 {
            100.0
        } else {
            ((bytes_transferred.min(total_bytes) as f64 / total_bytes as f64) * 100.0) as f32
        };
        Self {
            transfer_id,
            bytes_transferred,
            total_bytes,
            percent,
        }
    }
}

/// Sanitiza una ruta relativa recibida de un par remoto para impedir path traversal.
pub fn sanitize_relative_path(raw: &str) -> Result<PathBuf> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(FileTransferError::UnsafePath(raw.to_string()));
    }
    let path = Path::new(raw);
    if path.is_absolute() {
        return Err(FileTransferError::UnsafePath(raw.to_string()));
    }

    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(FileTransferError::UnsafePath(raw.to_string()));
            }
        }
    }

    if clean.as_os_str().is_empty() {
        return Err(FileTransferError::UnsafePath(raw.to_string()));
    }
    Ok(clean)
}

/// Acumulador en memoria para reconstruir un archivo en chunks y validar SHA-256.
#[derive(Debug)]
pub struct TransferReceiver {
    pub transfer_id: Uuid,
    pub expected_bytes: u64,
    pub expected_sha256: String,
    buffer: Vec<u8>,
}

impl TransferReceiver {
    pub fn new(transfer_id: Uuid, expected_bytes: u64, expected_sha256: String) -> Self {
        Self {
            transfer_id,
            expected_bytes,
            expected_sha256,
            buffer: Vec::new(),
        }
    }

    pub fn received_bytes(&self) -> u64 {
        self.buffer.len() as u64
    }

    pub fn push_chunk(&mut self, offset: u64, data: &[u8]) -> Result<TransferProgress> {
        let expected = self.received_bytes();
        if offset != expected {
            return Err(FileTransferError::UnexpectedOffset {
                expected,
                actual: offset,
            });
        }
        self.buffer.extend_from_slice(data);
        Ok(TransferProgress::compute(
            self.transfer_id,
            self.received_bytes(),
            self.expected_bytes,
        ))
    }

    pub fn finalize_and_verify(self) -> Result<Vec<u8>> {
        let actual_hash = sha256_hex(&self.buffer);
        if actual_hash != self.expected_sha256 {
            return Err(FileTransferError::IntegrityMismatch {
                expected: self.expected_sha256,
                actual: actual_hash,
            });
        }
        Ok(self.buffer)
    }
}

/// Receptor en disco en streaming con buffer de reordenamiento para UDP y validación SHA-256.
/// Soporta archivos de cualquier tamaño (incluso varios GB) usando memoria constante (< 2 MiB).
pub struct DiskTransferReceiver {
    pub transfer_id: Uuid,
    pub expected_bytes: u64,
    pub expected_sha256: String,
    pub target_path: PathBuf,
    file: std::fs::File,
    committed_bytes: u64,
    hasher: xisdesk_security::StreamingSha256,
    ooo_chunks: std::collections::BTreeMap<u64, Vec<u8>>,
}

impl DiskTransferReceiver {
    pub fn create(
        transfer_id: Uuid,
        expected_bytes: u64,
        expected_sha256: String,
        target_path: PathBuf,
    ) -> std::io::Result<Self> {
        if let Some(parent) = target_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = std::fs::File::create(&target_path)?;
        Ok(Self {
            transfer_id,
            expected_bytes,
            expected_sha256,
            target_path,
            file,
            committed_bytes: 0,
            hasher: xisdesk_security::StreamingSha256::new(),
            ooo_chunks: std::collections::BTreeMap::new(),
        })
    }

    pub fn committed_bytes(&self) -> u64 {
        self.committed_bytes
    }

    /// Inserta un chunk (en orden o desordenado), vuelca a disco todo lo contiguo y devuelve el progreso.
    pub fn push_chunk(&mut self, offset: u64, data: &[u8]) -> std::io::Result<TransferProgress> {
        use std::io::Write;
        if data.is_empty() || offset + (data.len() as u64) <= self.committed_bytes {
            return Ok(TransferProgress::compute(
                self.transfer_id,
                self.committed_bytes,
                self.expected_bytes,
            ));
        }

        if offset == self.committed_bytes {
            self.file.write_all(data)?;
            self.hasher.update(data);
            self.committed_bytes += data.len() as u64;
        } else if offset > self.committed_bytes && self.ooo_chunks.len() < 64 {
            self.ooo_chunks
                .entry(offset)
                .or_insert_with(|| data.to_vec());
        }

        // Volcar a disco cualquier chunk futuro que ahora ya sea contiguo.
        while let Some(next) = self.ooo_chunks.remove(&self.committed_bytes) {
            self.file.write_all(&next)?;
            self.hasher.update(&next);
            self.committed_bytes += next.len() as u64;
        }

        Ok(TransferProgress::compute(
            self.transfer_id,
            self.committed_bytes,
            self.expected_bytes,
        ))
    }

    pub fn finalize_and_verify(mut self) -> Result<PathBuf> {
        use std::io::Write;
        let _ = self.file.flush();
        drop(self.file);
        let actual_hash = self.hasher.finalize_hex();
        if actual_hash != self.expected_sha256 {
            let _ = std::fs::remove_file(&self.target_path);
            return Err(FileTransferError::IntegrityMismatch {
                expected: self.expected_sha256,
                actual: actual_hash,
            });
        }
        Ok(self.target_path)
    }
}

pub fn encode_file_message(msg: &FileTransferMessage) -> Result<Frame> {
    let payload = serde_json::to_vec(msg)?;
    Ok(Frame::new(
        ChannelId::FileTransfer,
        MSG_FILE_TRANSFER,
        0,
        payload,
    )?)
}

pub fn decode_file_message(frame: &Frame) -> Result<FileTransferMessage> {
    if frame.header.channel != ChannelId::FileTransfer {
        return Err(FileTransferError::InvalidMessage(format!(
            "canal inesperado: {:?}",
            frame.header.channel
        )));
    }
    Ok(serde_json::from_slice(&frame.payload)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_path_traversal_and_absolute_paths() {
        assert!(sanitize_relative_path("../secret.txt").is_err());
        assert!(sanitize_relative_path("a/../../b.txt").is_err());
        assert!(sanitize_relative_path("/etc/passwd").is_err());
        assert!(sanitize_relative_path("reports/2026/summary.pdf").is_ok());
    }

    #[test]
    fn chunked_transfer_verifies_sha256() -> Result<()> {
        let data = b"XisDesk enterprise file transfer payload";
        let hash = sha256_hex(data);
        let id = Uuid::now_v7();
        let mut rx = TransferReceiver::new(id, data.len() as u64, hash.clone());

        let mid = 12;
        let p1 = rx.push_chunk(0, &data[..mid])?;
        assert!(p1.percent > 0.0 && p1.percent < 100.0);
        let p2 = rx.push_chunk(mid as u64, &data[mid..])?;
        assert_eq!(p2.percent, 100.0);

        let result = rx.finalize_and_verify()?;
        assert_eq!(result, data);
        Ok(())
    }

    #[test]
    fn detects_corrupted_transfer() {
        let id = Uuid::now_v7();
        let mut rx = TransferReceiver::new(id, 5, "00".repeat(32));
        assert!(rx.push_chunk(0, b"hello").is_ok());
        assert!(matches!(
            rx.finalize_and_verify(),
            Err(FileTransferError::IntegrityMismatch { .. })
        ));
    }

    #[test]
    fn wire_roundtrip_offer() -> Result<()> {
        let msg = FileTransferMessage::Offer {
            transfer_id: Uuid::now_v7(),
            relative_path: "docs/manual.pdf".to_string(),
            total_bytes: 1024,
            sha256_hex: sha256_hex(b"manual"),
            is_sensitive: false,
        };
        let frame = encode_file_message(&msg)?;
        assert_eq!(decode_file_message(&frame)?, msg);
        Ok(())
    }
}
