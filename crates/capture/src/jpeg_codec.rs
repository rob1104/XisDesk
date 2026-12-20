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
}

/// Convierte un `RawFrame` (`BGRA8` o `RGBA8`) a JPEG redimensionado que quepa en `MAX_UDP_JPEG_PACKET_LEN`.
/// Devuelve `(ancho_remoto_original, alto_remoto_original, bytes_jpeg)`.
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
}
