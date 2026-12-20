//! Protocolo binario versionado v1.0 de XisDesk.
//!
//! Implementa el framing de 12 bytes documentado en `docs/PROTOCOL.md`.

pub mod messages;

pub use messages::{
    CandidateInfo, ChatMessage, ControlMessage, PeerRole, SessionNotification, SignalingMessage,
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const PROTOCOL_MAGIC: u16 = 0x4443;
pub const PROTOCOL_MAJOR: u8 = 1;
pub const PROTOCOL_MINOR: u8 = 0;
pub const FRAME_HEADER_LEN: usize = 12;
pub const DEFAULT_MAX_PAYLOAD_LEN: usize = 16 * 1024 * 1024; // 16 MiB
pub const ALPN_NAME: &str = "xisdesk/1";

pub type Result<T> = std::result::Result<T, ProtocolError>;

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("encabezado incompleto: se esperaban {expected} bytes, se recibieron {actual}")]
    HeaderTooShort { expected: usize, actual: usize },

    #[error("magic inválido: 0x{0:04X}")]
    InvalidMagic(u16),

    #[error("versión mayor incompatible: {found} (soportada: {supported})")]
    UnsupportedVersion { found: u8, supported: u8 },

    #[error("canal desconocido: 0x{0:02X}")]
    UnknownChannel(u8),

    #[error("payload excede el límite permitido: {length} > {max}")]
    PayloadTooLarge { length: usize, max: usize },

    #[error("longitud de payload insuficiente: se esperaban {expected} bytes, hay {actual}")]
    IncompletePayload { expected: usize, actual: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum ChannelId {
    Control = 0x01,
    Video = 0x02,
    Input = 0x03,
    Clipboard = 0x04,
    FileTransfer = 0x05,
    Chat = 0x06,
    Admin = 0x07,
}

impl TryFrom<u8> for ChannelId {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self> {
        match value {
            0x01 => Ok(Self::Control),
            0x02 => Ok(Self::Video),
            0x03 => Ok(Self::Input),
            0x04 => Ok(Self::Clipboard),
            0x05 => Ok(Self::FileTransfer),
            0x06 => Ok(Self::Chat),
            0x07 => Ok(Self::Admin),
            other => Err(ProtocolError::UnknownChannel(other)),
        }
    }
}

pub mod flags {
    pub const COMPRESSED: u8 = 0x01;
    pub const PRIORITY: u8 = 0x02;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    pub major: u8,
    pub minor: u8,
    pub channel: ChannelId,
    pub msg_type: u8,
    pub flags: u8,
    pub payload_len: u32,
}

impl FrameHeader {
    pub fn new(channel: ChannelId, msg_type: u8, flags: u8, payload_len: u32) -> Self {
        Self {
            major: PROTOCOL_MAJOR,
            minor: PROTOCOL_MINOR,
            channel,
            msg_type,
            flags,
            payload_len,
        }
    }

    pub fn encode(&self) -> [u8; FRAME_HEADER_LEN] {
        let mut buf = [0u8; FRAME_HEADER_LEN];
        buf[0..2].copy_from_slice(&PROTOCOL_MAGIC.to_be_bytes());
        buf[2] = self.major;
        buf[3] = self.minor;
        buf[4] = self.channel as u8;
        buf[5] = self.msg_type;
        buf[6] = self.flags;
        buf[7] = 0; // reservado
        buf[8..12].copy_from_slice(&self.payload_len.to_be_bytes());
        buf
    }

    pub fn decode(buf: &[u8]) -> Result<Self> {
        if buf.len() < FRAME_HEADER_LEN {
            return Err(ProtocolError::HeaderTooShort {
                expected: FRAME_HEADER_LEN,
                actual: buf.len(),
            });
        }

        let magic = u16::from_be_bytes([buf[0], buf[1]]);
        if magic != PROTOCOL_MAGIC {
            return Err(ProtocolError::InvalidMagic(magic));
        }

        let major = buf[2];
        if major != PROTOCOL_MAJOR {
            return Err(ProtocolError::UnsupportedVersion {
                found: major,
                supported: PROTOCOL_MAJOR,
            });
        }

        let minor = buf[3];
        let channel = ChannelId::try_from(buf[4])?;
        let msg_type = buf[5];
        let flags = buf[6];
        let payload_len = u32::from_be_bytes([buf[8], buf[9], buf[10], buf[11]]);

        Ok(Self {
            major,
            minor,
            channel,
            msg_type,
            flags,
            payload_len,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub header: FrameHeader,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn new(channel: ChannelId, msg_type: u8, flags: u8, payload: Vec<u8>) -> Result<Self> {
        if payload.len() > DEFAULT_MAX_PAYLOAD_LEN {
            return Err(ProtocolError::PayloadTooLarge {
                length: payload.len(),
                max: DEFAULT_MAX_PAYLOAD_LEN,
            });
        }
        let len = u32::try_from(payload.len()).map_err(|_| ProtocolError::PayloadTooLarge {
            length: payload.len(),
            max: DEFAULT_MAX_PAYLOAD_LEN,
        })?;
        Ok(Self {
            header: FrameHeader::new(channel, msg_type, flags, len),
            payload,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(FRAME_HEADER_LEN + self.payload.len());
        out.extend_from_slice(&self.header.encode());
        out.extend_from_slice(&self.payload);
        out
    }

    pub fn decode(bytes: &[u8], max_payload_len: usize) -> Result<Self> {
        let header = FrameHeader::decode(bytes)?;
        let expected_len = header.payload_len as usize;
        if expected_len > max_payload_len {
            return Err(ProtocolError::PayloadTooLarge {
                length: expected_len,
                max: max_payload_len,
            });
        }
        let available = bytes.len().saturating_sub(FRAME_HEADER_LEN);
        if available < expected_len {
            return Err(ProtocolError::IncompletePayload {
                expected: expected_len,
                actual: available,
            });
        }
        let payload = bytes[FRAME_HEADER_LEN..FRAME_HEADER_LEN + expected_len].to_vec();
        Ok(Self { header, payload })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_roundtrip() -> Result<()> {
        let original = Frame::new(ChannelId::Control, 1, flags::PRIORITY, b"ping".to_vec())?;
        let encoded = original.encode();
        let decoded = Frame::decode(&encoded, DEFAULT_MAX_PAYLOAD_LEN)?;
        assert_eq!(decoded, original);
        Ok(())
    }

    #[test]
    fn rejects_bad_magic_and_version() {
        let mut bytes = FrameHeader::new(ChannelId::Control, 1, 0, 0).encode();
        bytes[0] = 0xFF;
        assert!(matches!(
            FrameHeader::decode(&bytes),
            Err(ProtocolError::InvalidMagic(_))
        ));

        let mut bytes = FrameHeader::new(ChannelId::Control, 1, 0, 0).encode();
        bytes[2] = 99;
        assert!(matches!(
            FrameHeader::decode(&bytes),
            Err(ProtocolError::UnsupportedVersion {
                found: 99,
                supported: 1
            })
        ));
    }

    #[test]
    fn rejects_oversized_payload() {
        let header = FrameHeader::new(ChannelId::FileTransfer, 2, 0, 1024).encode();
        assert!(matches!(
            Frame::decode(&header, 64),
            Err(ProtocolError::PayloadTooLarge {
                length: 1024,
                max: 64
            })
        ));
    }
}
