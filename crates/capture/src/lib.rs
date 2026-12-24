//! Abstracciones multiplataforma de captura de pantalla, codificación de video
//! y control adaptativo de calidad/bitrate para XisDesk.

pub mod codec;
pub mod jpeg_codec;
pub mod tile_codec;

pub use codec::{
    raw_to_i420, split_encoded_video_into_chunks, EncodedFrameReassembler, EncodedVideoPacket,
    OpenH264Decoder, OpenH264Encoder, ReassembleResult, CODEC_TYPE_H264, ENCODED_CHUNK_HEADER_LEN,
    ENCODED_FLAG_KEYFRAME, ENCODED_VIDEO_CHUNK_SIZE, RELAY_MSG_VIDEO_ENCODED_CHUNK,
};
pub use jpeg_codec::{
    encode_raw_frame_hq_jpeg, encode_raw_frame_to_jpeg, fast_frame_hash, pack_relay_video_packet,
    split_video_into_chunks, unpack_relay_video_packet, SessionControlCommand,
    VideoFrameReassembler, ALL_MONITORS_ID, MAX_UDP_JPEG_PACKET_LEN, RELAY_MSG_CHAT,
    RELAY_MSG_CLIPBOARD_TEXT, RELAY_MSG_FILE_BIN_CHUNK, RELAY_MSG_FILE_MSG, RELAY_MSG_INPUT_EVENT,
    RELAY_MSG_MONITOR_LIST, RELAY_MSG_SESSION_BYE, RELAY_MSG_SESSION_CONTROL,
    RELAY_MSG_VIDEO_CHUNK, RELAY_MSG_VIDEO_JPEG,
};
pub use tile_codec::{
    pack_tiles_for_ipc, split_tile_packet_for_udp, unpack_tile_packet, TileChunkReassembler,
    TileEncoder, TilePacket, IPC_TILE_BATCH_MAGIC, RELAY_MSG_VIDEO_FRAME_DONE,
    RELAY_MSG_VIDEO_TILE, RELAY_MSG_VIDEO_TILE_CHUNK, TILE_CHUNK_HEADER_LEN, TILE_HEADER_LEN,
    TILE_SIZE, TILE_UDP_MAX_PAYLOAD,
};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use xisdesk_protocol::{flags, ChannelId, Frame, ProtocolError};

pub const MSG_VIDEO_FRAME: u8 = 0x01;

pub type Result<T> = std::result::Result<T, CaptureError>;

#[derive(Debug, Error)]
pub enum CaptureError {
    #[error("plataforma no soportada para captura nativa: {0}")]
    UnsupportedPlatform(&'static str),

    #[error("monitor no encontrado: {0}")]
    MonitorNotFound(u32),

    #[error("error de codificación/decodificación de video: {0}")]
    Codec(String),

    #[error("error de protocolo de video: {0}")]
    Protocol(#[from] ProtocolError),

    #[error("error de serialización de metadatos de video: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("frame de video inválido: {0}")]
    InvalidFrame(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub id: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub offset_x: i32,
    pub offset_y: i32,
    pub is_primary: bool,
    pub refresh_rate_hz: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PixelFormat {
    Bgra8,
    Rgba8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawFrame {
    pub monitor_id: u32,
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub format: PixelFormat,
    pub timestamp_us: u64,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoCodec {
    H264Hardware,
    H264Software,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncodedFrameHeader {
    pub monitor_id: u32,
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub codec: VideoCodec,
    pub keyframe: bool,
    pub timestamp_us: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedFrame {
    pub header: EncodedFrameHeader,
    pub data: Vec<u8>,
}

/// Codifica un `EncodedFrame` en un `xisdesk_protocol::Frame` del canal `ChannelId::Video`.
pub fn encode_video_frame(frame: &EncodedFrame) -> Result<Frame> {
    let header_json = serde_json::to_vec(&frame.header)?;
    let header_len = u32::try_from(header_json.len())
        .map_err(|_| CaptureError::InvalidFrame("encabezado demasiado grande".to_string()))?;

    let mut payload = Vec::with_capacity(4 + header_json.len() + frame.data.len());
    payload.extend_from_slice(&header_len.to_be_bytes());
    payload.extend_from_slice(&header_json);
    payload.extend_from_slice(&frame.data);

    let frame_flags = if frame.header.keyframe {
        flags::PRIORITY
    } else {
        0
    };

    Ok(Frame::new(
        ChannelId::Video,
        MSG_VIDEO_FRAME,
        frame_flags,
        payload,
    )?)
}

/// Decodifica un `xisdesk_protocol::Frame` del canal `ChannelId::Video`.
pub fn decode_video_frame(frame: &Frame) -> Result<EncodedFrame> {
    if frame.header.channel != ChannelId::Video {
        return Err(CaptureError::InvalidFrame(format!(
            "canal inesperado: {:?}",
            frame.header.channel
        )));
    }
    if frame.payload.len() < 4 {
        return Err(CaptureError::InvalidFrame(
            "payload truncado antes del tamaño de metadata".to_string(),
        ));
    }
    let header_len = u32::from_be_bytes([
        frame.payload[0],
        frame.payload[1],
        frame.payload[2],
        frame.payload[3],
    ]) as usize;
    if frame.payload.len() < 4 + header_len {
        return Err(CaptureError::InvalidFrame(
            "payload truncado dentro de la metadata".to_string(),
        ));
    }

    let header: EncodedFrameHeader = serde_json::from_slice(&frame.payload[4..4 + header_len])?;
    let data = frame.payload[4 + header_len..].to_vec();
    Ok(EncodedFrame { header, data })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityPreset {
    Auto,
    LowBandwidth,
    Balanced,
    HighQuality,
}

/// Controlador adaptativo de bitrate, FPS y escala según métricas de red.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdaptiveBitrateController {
    pub preset: QualityPreset,
    pub target_bitrate_kbps: u32,
    pub target_fps: u8,
    pub scale_percent: u8,
    min_bitrate_kbps: u32,
    max_bitrate_kbps: u32,
}

impl AdaptiveBitrateController {
    pub fn new(preset: QualityPreset) -> Self {
        let (target, min, max, fps, scale) = match preset {
            QualityPreset::LowBandwidth => (800, 300, 1_500, 15, 75),
            QualityPreset::Balanced | QualityPreset::Auto => (3_000, 500, 8_000, 30, 100),
            QualityPreset::HighQuality => (6_000, 2_000, 15_000, 60, 100),
        };
        Self {
            preset,
            target_bitrate_kbps: target,
            target_fps: fps,
            scale_percent: scale,
            min_bitrate_kbps: min,
            max_bitrate_kbps: max,
        }
    }

    /// Ajusta calidad en función de pérdida de paquetes (0.0..=1.0) y RTT en ms.
    pub fn update_metrics(&mut self, packet_loss_ratio: f32, rtt_ms: u32) {
        if self.preset != QualityPreset::Auto {
            return;
        }

        if packet_loss_ratio > 0.05 || rtt_ms > 200 {
            self.target_bitrate_kbps =
                (self.target_bitrate_kbps.saturating_mul(75) / 100).max(self.min_bitrate_kbps);
            self.target_fps = (self.target_fps.saturating_sub(5)).max(15);
            self.scale_percent = if self.target_bitrate_kbps < 1_000 {
                75
            } else {
                90
            };
        } else if packet_loss_ratio < 0.01 && rtt_ms < 60 {
            self.target_bitrate_kbps =
                (self.target_bitrate_kbps.saturating_mul(110) / 100).min(self.max_bitrate_kbps);
            self.target_fps = (self.target_fps.saturating_add(5)).min(60);
            if self.target_bitrate_kbps >= 2_000 {
                self.scale_percent = 100;
            }
        }
    }
}

/// Interfaz de captura de pantalla implementada por cada sistema operativo.
pub trait CaptureBackend: Send {
    fn list_monitors(&self) -> Result<Vec<MonitorInfo>>;
    fn select_monitor(&mut self, monitor_id: u32) -> Result<()>;
    fn capture_frame(&mut self) -> Result<RawFrame>;
}

/// Interfaz de codificación de video (Media Foundation HW o OpenH264 SW).
pub trait VideoEncoder: Send {
    fn codec(&self) -> VideoCodec;
    fn encode(&mut self, frame: &RawFrame, target_bitrate_kbps: u32) -> Result<EncodedFrame>;
}

/// Interfaz de decodificación de video.
pub trait VideoDecoder: Send {
    fn decode(&mut self, frame: &EncodedFrame) -> Result<RawFrame>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_frame_wire_roundtrip() -> Result<()> {
        let original = EncodedFrame {
            header: EncodedFrameHeader {
                monitor_id: 0,
                seq: 42,
                width: 1920,
                height: 1080,
                codec: VideoCodec::H264Hardware,
                keyframe: true,
                timestamp_us: 123_456,
            },
            data: vec![0, 0, 0, 1, 0x67, 0x42],
        };

        let wire = encode_video_frame(&original)?;
        assert_eq!(wire.header.flags & flags::PRIORITY, flags::PRIORITY);
        let decoded = decode_video_frame(&wire)?;
        assert_eq!(decoded, original);
        Ok(())
    }

    #[test]
    fn adaptive_controller_scales_down_and_up() {
        let mut ctrl = AdaptiveBitrateController::new(QualityPreset::Auto);
        let initial = ctrl.target_bitrate_kbps;
        ctrl.update_metrics(0.10, 260);
        assert!(ctrl.target_bitrate_kbps < initial);

        let degraded = ctrl.target_bitrate_kbps;
        ctrl.update_metrics(0.0, 20);
        assert!(ctrl.target_bitrate_kbps > degraded);
    }
}
