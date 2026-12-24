//! Codificador/decodificador JPEG ligero en Rust puro para el MVP sobre Relay UDP.
//! Permite enviar un frame completo dentro de un datagrama UDP (<= 60 KB) sin dependencias C++.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::RgbImage;

use crate::{CaptureError, PixelFormat, RawFrame, Result};

/// Tamaño máximo seguro de datagrama para un frame JPEG sobre `servers/relay` UDP.
pub const MAX_UDP_JPEG_PACKET_LEN: usize = 60_000;
pub const RELAY_MSG_VIDEO_JPEG: u8 = 0x10;
pub const RELAY_MSG_INPUT_EVENT: u8 = 0x11;
pub const RELAY_MSG_MONITOR_LIST: u8 = 0x12;
pub const RELAY_MSG_SESSION_CONTROL: u8 = 0x13;
pub const RELAY_MSG_CLIPBOARD_TEXT: u8 = 0x14;
pub const RELAY_MSG_FILE_MSG: u8 = 0x15;
pub const RELAY_MSG_VIDEO_CHUNK: u8 = 0x16;
pub const RELAY_MSG_CHAT: u8 = 0x17;
pub const RELAY_MSG_FILE_BIN_CHUNK: u8 = 0x18;
pub const RELAY_MSG_SESSION_BYE: u8 = 0x1B;

/// ID virtual para capturar todos los monitores combinados (escritorio virtual completo).
pub const ALL_MONITORS_ID: u32 = 999;

/// Tamaño de cada fragmento de frame JPEG sobre Relay UDP (48 KB reduce datagramas a la mitad).
pub const VIDEO_CHUNK_SIZE: usize = 48_000;
/// Encabezado: [tag:1][frame_id:4][chunk_idx:2][total_chunks:2][orig_w:2][orig_h:2] = 13 bytes.
pub const VIDEO_CHUNK_HEADER_LEN: usize = 13;

/// Comandos de control de sesión en vivo enviados del controlador al host.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionControlCommand {
    SelectMonitor {
        monitor_id: u32,
    },
    SetQuality {
        max_width: u32,
        jpeg_quality: u8,
        fps: u8,
    },
    RequestMonitors,
    /// Solicita al emisor un keyframe (IDR) inmediato (conexión inicial o pérdida de paquetes).
    RequestKeyframe,
    /// Permite alternar el códec activo (`"h264"` o `"jpeg"`) para respaldo automático en redes con alta pérdida.
    SetVideoCodec {
        codec: String,
    },
    /// Notifica al controlador si el escritorio remoto está mostrando un diálogo protegido (UAC / Secure Desktop).
    UacStatus {
        active: bool,
    },
}

/// Hash rápido por muestreo para detectar frames idénticos y evitar recodificarlos.
pub fn fast_frame_hash(frame: &RawFrame) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    hash ^= (frame.width as u64) << 32 | (frame.height as u64);
    hash = hash.wrapping_mul(0x0100_0000_01b3);

    // Muestrear ~1024 posiciones distribuidas en el buffer para tardar solo unos microsegundos.
    let len = frame.data.len();
    if len == 0 {
        return hash;
    }
    let step = (len / 1024).max(16);
    let mut idx = 0usize;
    while idx < len {
        hash ^= u64::from(frame.data[idx]);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
        idx += step;
    }
    hash
}

/// Convierte un `RawFrame` (`BGRA8` o `RGBA8`) a JPEG de alta calidad sin forzar compresión extrema.
/// Si `max_width == 0` o `>= frame.width`, mantiene la resolución nativa completa.
pub fn encode_raw_frame_hq_jpeg(frame: &RawFrame, max_width: u32, quality: u8) -> Result<Vec<u8>> {
    if frame.width == 0 || frame.height == 0 {
        return Err(CaptureError::InvalidFrame(
            "dimensiones de frame inválidas (0)".to_string(),
        ));
    }

    let expected_len = frame.stride.saturating_mul(frame.height as usize);
    if frame.data.len() < expected_len {
        return Err(CaptureError::InvalidFrame(
            "buffer de píxeles más pequeño que stride * height".to_string(),
        ));
    }

    let w = frame.width as usize;
    let h = frame.height as usize;
    let mut rgb = vec![0u8; w * h * 3];
    for y in 0..h {
        let row = &frame.data[y * frame.stride..y * frame.stride + w * 4];
        let dst_row = &mut rgb[y * w * 3..(y + 1) * w * 3];
        match frame.format {
            PixelFormat::Bgra8 => {
                for (px, out) in row.chunks_exact(4).zip(dst_row.chunks_exact_mut(3)) {
                    out[0] = px[2]; // R
                    out[1] = px[1]; // G
                    out[2] = px[0]; // B
                }
            }
            PixelFormat::Rgba8 => {
                for (px, out) in row.chunks_exact(4).zip(dst_row.chunks_exact_mut(3)) {
                    out[0] = px[0]; // R
                    out[1] = px[1]; // G
                    out[2] = px[2]; // B
                }
            }
        }
    }

    let img = RgbImage::from_raw(frame.width, frame.height, rgb)
        .ok_or_else(|| CaptureError::InvalidFrame("no se pudo construir RgbImage".to_string()))?;

    let resized = if max_width > 0 && frame.width > max_width {
        let new_h = ((u64::from(frame.height) * u64::from(max_width)) / u64::from(frame.width))
            .max(1) as u32;
        // Triangle (bilineal) evita el texto pixelado/borroso que produce Nearest al reducir.
        image::imageops::resize(&img, max_width, new_h, FilterType::Triangle)
    } else {
        img
    };

    let q = quality.clamp(35, 92);
    let mut out = Vec::new();
    let mut cursor = Cursor::new(&mut out);
    let mut encoder = JpegEncoder::new_with_quality(&mut cursor, q);
    encoder
        .encode_image(&resized)
        .map_err(|e| CaptureError::Codec(e.to_string()))?;
    Ok(out)
}

/// Divide un frame JPEG en paquetes UDP con encabezado `RELAY_MSG_VIDEO_CHUNK`.
pub fn split_video_into_chunks(
    frame_id: u32,
    orig_width: u32,
    orig_height: u32,
    jpeg: &[u8],
) -> Vec<Vec<u8>> {
    let total_chunks = jpeg.len().div_ceil(VIDEO_CHUNK_SIZE).max(1) as u16;
    let w = orig_width.min(u32::from(u16::MAX)) as u16;
    let h = orig_height.min(u32::from(u16::MAX)) as u16;

    let mut packets = Vec::with_capacity(total_chunks as usize);
    for (idx, slice) in jpeg.chunks(VIDEO_CHUNK_SIZE).enumerate() {
        let mut pkt = Vec::with_capacity(VIDEO_CHUNK_HEADER_LEN + slice.len());
        pkt.push(RELAY_MSG_VIDEO_CHUNK);
        pkt.extend_from_slice(&frame_id.to_be_bytes());
        pkt.extend_from_slice(&(idx as u16).to_be_bytes());
        pkt.extend_from_slice(&total_chunks.to_be_bytes());
        pkt.extend_from_slice(&w.to_be_bytes());
        pkt.extend_from_slice(&h.to_be_bytes());
        pkt.extend_from_slice(slice);
        packets.push(pkt);
    }
    packets
}

/// Reensambla fragmentos `RELAY_MSG_VIDEO_CHUNK` en un frame JPEG completo.
#[derive(Debug, Default)]
pub struct VideoFrameReassembler {
    current_frame_id: Option<u32>,
    orig_width: u32,
    orig_height: u32,
    total_chunks: u16,
    received_count: u16,
    chunks: Vec<Option<Vec<u8>>>,
}

impl VideoFrameReassembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserta un paquete `RELAY_MSG_VIDEO_CHUNK`. Cuando el frame se completa, devuelve `(width, height, jpeg)`.
    pub fn push_chunk(&mut self, packet: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
        if packet.len() < VIDEO_CHUNK_HEADER_LEN || packet[0] != RELAY_MSG_VIDEO_CHUNK {
            return None;
        }
        let frame_id = u32::from_be_bytes([packet[1], packet[2], packet[3], packet[4]]);
        let chunk_idx = u16::from_be_bytes([packet[5], packet[6]]);
        let total_chunks = u16::from_be_bytes([packet[7], packet[8]]);
        let width = u16::from_be_bytes([packet[9], packet[10]]) as u32;
        let height = u16::from_be_bytes([packet[11], packet[12]]) as u32;

        if total_chunks == 0 || chunk_idx >= total_chunks {
            return None;
        }

        // Descartar frames anteriores si llega uno más nuevo.
        if let Some(cur) = self.current_frame_id {
            if frame_id < cur && cur.wrapping_sub(frame_id) < 10_000 {
                return None;
            }
            if frame_id != cur {
                self.reset(frame_id, width, height, total_chunks);
            }
        } else {
            self.reset(frame_id, width, height, total_chunks);
        }

        let idx = chunk_idx as usize;
        if idx >= self.chunks.len() {
            return None;
        }
        if self.chunks[idx].is_none() {
            self.chunks[idx] = Some(packet[VIDEO_CHUNK_HEADER_LEN..].to_vec());
            self.received_count += 1;
        }

        if self.received_count == self.total_chunks {
            let mut full = Vec::new();
            for part in self.chunks.drain(..).flatten() {
                full.extend_from_slice(&part);
            }
            let w = self.orig_width;
            let h = self.orig_height;
            self.current_frame_id = Some(frame_id);
            self.total_chunks = 0;
            self.received_count = 0;
            return Some((w, h, full));
        }

        None
    }

    fn reset(&mut self, frame_id: u32, width: u32, height: u32, total_chunks: u16) {
        self.current_frame_id = Some(frame_id);
        self.orig_width = width;
        self.orig_height = height;
        self.total_chunks = total_chunks;
        self.received_count = 0;
        self.chunks = vec![None; total_chunks as usize];
    }
}

/// Convierte un `RawFrame` (`BGRA8` o `RGBA8`) a JPEG redimensionado que quepa en `MAX_UDP_JPEG_PACKET_LEN`.
/// Devuelve `(bytes_jpeg)`.
pub fn encode_raw_frame_to_jpeg(
    frame: &RawFrame,
    max_width: u32,
    initial_quality: u8,
) -> Result<Vec<u8>> {
    if frame.width == 0 || frame.height == 0 {
        return Err(CaptureError::InvalidFrame(
            "dimensiones de frame inválidas (0)".to_string(),
        ));
    }

    let expected_len = frame.stride.saturating_mul(frame.height as usize);
    if frame.data.len() < expected_len {
        return Err(CaptureError::InvalidFrame(
            "buffer de píxeles más pequeño que stride * height".to_string(),
        ));
    }

    // Convertir BGRA8 / RGBA8 -> RGB8.
    let w = frame.width as usize;
    let h = frame.height as usize;
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        let row = &frame.data[y * frame.stride..y * frame.stride + w * 4];
        match frame.format {
            PixelFormat::Bgra8 => {
                for px in row.chunks_exact(4) {
                    rgb.push(px[2]); // R
                    rgb.push(px[1]); // G
                    rgb.push(px[0]); // B
                }
            }
            PixelFormat::Rgba8 => {
                for px in row.chunks_exact(4) {
                    rgb.push(px[0]); // R
                    rgb.push(px[1]); // G
                    rgb.push(px[2]); // B
                }
            }
        }
    }

    let img = RgbImage::from_raw(frame.width, frame.height, rgb)
        .ok_or_else(|| CaptureError::InvalidFrame("no se pudo construir RgbImage".to_string()))?;

    let resized = if frame.width > max_width {
        let new_h = ((u64::from(frame.height) * u64::from(max_width)) / u64::from(frame.width))
            .max(1) as u32;
        image::imageops::resize(&img, max_width, new_h, FilterType::Triangle)
    } else {
        img
    };

    // Si supera el límite UDP, reduce calidad automáticamente en pasos hasta caber.
    let mut quality = initial_quality.clamp(20, 85);
    loop {
        let mut out = Vec::new();
        let mut cursor = Cursor::new(&mut out);
        let mut encoder = JpegEncoder::new_with_quality(&mut cursor, quality);
        encoder
            .encode_image(&resized)
            .map_err(|e| CaptureError::Codec(e.to_string()))?;

        if out.len() + 5 <= MAX_UDP_JPEG_PACKET_LEN || quality <= 20 {
            return Ok(out);
        }
        quality = quality.saturating_sub(15).max(20);
    }
}

/// Empaqueta `(width, height, jpeg_bytes)` para enviarse por `RelayClient::send_opaque`.
pub fn pack_relay_video_packet(orig_width: u32, orig_height: u32, jpeg: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(5 + jpeg.len());
    packet.push(RELAY_MSG_VIDEO_JPEG);
    packet.extend_from_slice(&(orig_width.min(u32::from(u16::MAX)) as u16).to_be_bytes());
    packet.extend_from_slice(&(orig_height.min(u32::from(u16::MAX)) as u16).to_be_bytes());
    packet.extend_from_slice(jpeg);
    packet
}

/// Desempaqueta un paquete de video recibido por `RelayClient::recv_opaque`.
pub fn unpack_relay_video_packet(packet: &[u8]) -> Result<(u32, u32, &[u8])> {
    if packet.len() < 5 || packet[0] != RELAY_MSG_VIDEO_JPEG {
        return Err(CaptureError::InvalidFrame(
            "paquete de video relay inválido o truncado".to_string(),
        ));
    }
    let width = u16::from_be_bytes([packet[1], packet[2]]) as u32;
    let height = u16::from_be_bytes([packet[3], packet[4]]) as u32;
    Ok((width, height, &packet[5..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_bgra_frame_to_jpeg_and_packs_for_udp_relay() -> Result<()> {
        let w = 640u32;
        let h = 360u32;
        let stride = (w * 4) as usize;
        let mut data = vec![0u8; stride * (h as usize)];
        for px in data.chunks_exact_mut(4) {
            px[0] = 235; // B
            px[1] = 99; // G
            px[2] = 37; // R
            px[3] = 255; // A
        }
        let raw = RawFrame {
            monitor_id: 0,
            width: w,
            height: h,
            stride,
            format: PixelFormat::Bgra8,
            timestamp_us: 1,
            data,
        };

        let jpeg = encode_raw_frame_to_jpeg(&raw, 480, 60)?;
        assert!(jpeg.starts_with(&[0xFF, 0xD8]));
        let packet = pack_relay_video_packet(w, h, &jpeg);
        assert!(packet.len() <= MAX_UDP_JPEG_PACKET_LEN);

        let (rw, rh, unpacked) = unpack_relay_video_packet(&packet)?;
        assert_eq!((rw, rh), (w, h));
        assert_eq!(unpacked, jpeg.as_slice());
        Ok(())
    }

    #[test]
    fn splits_and_reassembles_large_hq_frame_out_of_order() {
        let fake_jpeg: Vec<u8> = (0..(VIDEO_CHUNK_SIZE * 3 + 1234))
            .map(|i| (i % 251) as u8)
            .collect();
        let packets = split_video_into_chunks(7, 1920, 1080, &fake_jpeg);
        assert_eq!(packets.len(), 4);

        let mut reassembler = VideoFrameReassembler::new();
        assert!(reassembler.push_chunk(&packets[2]).is_none());
        assert!(reassembler.push_chunk(&packets[0]).is_none());
        assert!(reassembler.push_chunk(&packets[3]).is_none());
        let done = reassembler.push_chunk(&packets[1]);
        assert_eq!(done, Some((1920, 1080, fake_jpeg)));
    }
}
