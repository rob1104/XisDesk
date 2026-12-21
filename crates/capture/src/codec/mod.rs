//! Módulo modular de códecs de video en tiempo real para XisDesk.
//! Encapsula codificación/decodificación H.264 (OpenH264), conversión `BGRA/RGBA -> YUV420p (I420)`
//! y empaquetado/reensamblado fragmentado para transporte UDP de baja latencia.

pub mod h264;

pub use h264::{H264EncoderSettings, OpenH264Decoder, OpenH264Encoder};

use crate::{PixelFormat, RawFrame};

/// Tag de mensaje en el Relay UDP para fragmentos de video comprimido (H.264).
pub const RELAY_MSG_VIDEO_ENCODED_CHUNK: u8 = 0x19;
/// Código de códec en el encabezado binario: `1 = H.264 (OpenH264)`.
pub const CODEC_TYPE_H264: u8 = 1;
/// Bandera en `flags` que indica frame clave (IDR / I-frame).
pub const ENCODED_FLAG_KEYFRAME: u8 = 0x01;
/// Tamaño máximo de carga útil por fragmento UDP de video comprimido.
/// `1200` bytes evita la fragmentación IP (MTU 1500 / PPPoE 1492) y reduce drásticamente pérdidas en Internet.
pub const ENCODED_VIDEO_CHUNK_SIZE: usize = 1_200;
/// Encabezado binario compacto:
/// `[tag:1][frame_id:4][chunk_idx:2][total_chunks:2][codec_type:1][flags:1][width:2][height:2][timestamp_ms:8]` = 23 bytes.
pub const ENCODED_CHUNK_HEADER_LEN: usize = 23;

/// Frame de video comprimido listo para fragmentar o ya reensamblado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedVideoPacket {
    pub frame_id: u32,
    pub codec_type: u8,
    pub is_keyframe: bool,
    pub width: u32,
    pub height: u32,
    pub timestamp_ms: u64,
    pub payload: Vec<u8>,
}

/// Divide un `EncodedVideoPacket` en datagramas UDP listos para `RelayClient::send_opaque`.
pub fn split_encoded_video_into_chunks(packet: &EncodedVideoPacket) -> Vec<Vec<u8>> {
    let total_chunks = packet
        .payload
        .len()
        .div_ceil(ENCODED_VIDEO_CHUNK_SIZE)
        .max(1) as u16;
    let flags = if packet.is_keyframe {
        ENCODED_FLAG_KEYFRAME
    } else {
        0
    };
    let w = packet.width.min(u32::from(u16::MAX)) as u16;
    let h = packet.height.min(u32::from(u16::MAX)) as u16;

    let mut out = Vec::with_capacity(total_chunks as usize);
    for (idx, slice) in packet.payload.chunks(ENCODED_VIDEO_CHUNK_SIZE).enumerate() {
        let mut buf = Vec::with_capacity(ENCODED_CHUNK_HEADER_LEN + slice.len());
        buf.push(RELAY_MSG_VIDEO_ENCODED_CHUNK);
        buf.extend_from_slice(&packet.frame_id.to_be_bytes());
        buf.extend_from_slice(&(idx as u16).to_be_bytes());
        buf.extend_from_slice(&total_chunks.to_be_bytes());
        buf.push(packet.codec_type);
        buf.push(flags);
        buf.extend_from_slice(&w.to_be_bytes());
        buf.extend_from_slice(&h.to_be_bytes());
        buf.extend_from_slice(&packet.timestamp_ms.to_be_bytes());
        buf.extend_from_slice(slice);
        out.push(buf);
    }
    out
}

/// Resultado de insertar un fragmento en `EncodedFrameReassembler`.
#[derive(Debug)]
pub struct ReassembleResult {
    /// Frame completo listo para decodificar (si ya llegaron todos sus fragmentos).
    pub completed: Option<EncodedVideoPacket>,
    /// `true` si se detectó un frame anterior incompleto/perdido y conviene pedir un keyframe (IDR).
    pub packet_loss_detected: bool,
}

/// Reensambla fragmentos `RELAY_MSG_VIDEO_ENCODED_CHUNK` tolerando paquetes fuera de orden
/// y reportando pérdidas para solicitar un IDR al emisor.
#[derive(Debug, Default)]
pub struct EncodedFrameReassembler {
    current_frame_id: Option<u32>,
    codec_type: u8,
    is_keyframe: bool,
    width: u32,
    height: u32,
    timestamp_ms: u64,
    total_chunks: u16,
    received_count: u16,
    chunks: Vec<Option<Vec<u8>>>,
}

impl EncodedFrameReassembler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_chunk(&mut self, packet: &[u8]) -> ReassembleResult {
        let empty = ReassembleResult {
            completed: None,
            packet_loss_detected: false,
        };
        if packet.len() < ENCODED_CHUNK_HEADER_LEN || packet[0] != RELAY_MSG_VIDEO_ENCODED_CHUNK {
            return empty;
        }

        let frame_id = u32::from_be_bytes([packet[1], packet[2], packet[3], packet[4]]);
        let chunk_idx = u16::from_be_bytes([packet[5], packet[6]]);
        let total_chunks = u16::from_be_bytes([packet[7], packet[8]]);
        let codec_type = packet[9];
        let is_keyframe = (packet[10] & ENCODED_FLAG_KEYFRAME) != 0;
        let width = u16::from_be_bytes([packet[11], packet[12]]) as u32;
        let height = u16::from_be_bytes([packet[13], packet[14]]) as u32;
        let timestamp_ms = u64::from_be_bytes([
            packet[15], packet[16], packet[17], packet[18], packet[19], packet[20], packet[21],
            packet[22],
        ]);

        if total_chunks == 0 || chunk_idx >= total_chunks {
            return empty;
        }

        let mut loss = false;
        match self.current_frame_id {
            Some(cur) if frame_id < cur && cur.wrapping_sub(frame_id) < 10_000 => {
                // Fragmento atrasado de un frame viejo.
                return empty;
            }
            Some(cur) if frame_id != cur => {
                // Si el frame anterior no se completó antes de llegar el nuevo, hubo pérdida.
                if self.total_chunks > 0 && self.received_count < self.total_chunks {
                    loss = true;
                }
                self.reset(
                    frame_id,
                    codec_type,
                    is_keyframe,
                    width,
                    height,
                    timestamp_ms,
                    total_chunks,
                );
            }
            None => {
                self.reset(
                    frame_id,
                    codec_type,
                    is_keyframe,
                    width,
                    height,
                    timestamp_ms,
                    total_chunks,
                );
            }
            Some(_) => {}
        }

        let idx = chunk_idx as usize;
        if idx >= self.chunks.len() {
            return ReassembleResult {
                completed: None,
                packet_loss_detected: loss,
            };
        }
        if self.chunks[idx].is_none() {
            self.chunks[idx] = Some(packet[ENCODED_CHUNK_HEADER_LEN..].to_vec());
            self.received_count += 1;
        }

        if self.received_count == self.total_chunks {
            let mut payload = Vec::new();
            for part in self.chunks.drain(..).flatten() {
                payload.extend_from_slice(&part);
            }
            let completed = EncodedVideoPacket {
                frame_id,
                codec_type: self.codec_type,
                is_keyframe: self.is_keyframe,
                width: self.width,
                height: self.height,
                timestamp_ms: self.timestamp_ms,
                payload,
            };
            self.total_chunks = 0;
            self.received_count = 0;
            return ReassembleResult {
                completed: Some(completed),
                packet_loss_detected: loss,
            };
        }

        ReassembleResult {
            completed: None,
            packet_loss_detected: loss,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn reset(
        &mut self,
        frame_id: u32,
        codec_type: u8,
        is_keyframe: bool,
        width: u32,
        height: u32,
        timestamp_ms: u64,
        total_chunks: u16,
    ) {
        self.current_frame_id = Some(frame_id);
        self.codec_type = codec_type;
        self.is_keyframe = is_keyframe;
        self.width = width;
        self.height = height;
        self.timestamp_ms = timestamp_ms;
        self.total_chunks = total_chunks;
        self.received_count = 0;
        self.chunks = vec![None; total_chunks as usize];
    }
}

/// Convierte un `RawFrame` (`BGRA8` o `RGBA8`) a planos `YUV420p (I420)` usando aritmética entera BT.601.
/// Escala al tamaño par `(out_w, out_h)` cuando es menor que el original.
pub fn raw_to_i420(frame: &RawFrame, max_width: u32) -> (u32, u32, Vec<u8>, Vec<u8>, Vec<u8>) {
    let src_w = frame.width as usize;
    let src_h = frame.height as usize;

    let (target_w, target_h) = if max_width > 0 && frame.width > max_width {
        let h = ((u64::from(frame.height) * u64::from(max_width)) / u64::from(frame.width)).max(2);
        ((max_width & !1).max(2), ((h as u32) & !1).max(2))
    } else {
        ((frame.width & !1).max(2), (frame.height & !1).max(2))
    };

    let tw = target_w as usize;
    let th = target_h as usize;
    let uv_w = tw / 2;
    let uv_h = th / 2;

    let mut y_plane = vec![0u8; tw * th];
    let mut u_plane = vec![128u8; uv_w * uv_h];
    let mut v_plane = vec![128u8; uv_w * uv_h];

    let is_bgra = matches!(frame.format, PixelFormat::Bgra8);
    let stride = frame.stride;

    for dy in 0..th {
        let sy = (dy * src_h) / th;
        let row_offset = sy * stride;
        let y_row_offset = dy * tw;
        let sample_uv_y = (dy & 1) == 0;
        let uv_row_offset = (dy / 2) * uv_w;

        for dx in 0..tw {
            let sx = (dx * src_w) / tw;
            let px_idx = row_offset + sx * 4;
            if px_idx + 3 >= frame.data.len() {
                continue;
            }
            let (r, g, b) = if is_bgra {
                (
                    frame.data[px_idx + 2] as i32,
                    frame.data[px_idx + 1] as i32,
                    frame.data[px_idx] as i32,
                )
            } else {
                (
                    frame.data[px_idx] as i32,
                    frame.data[px_idx + 1] as i32,
                    frame.data[px_idx + 2] as i32,
                )
            };

            // BT.601 full-range integer math (rápido y sin punto flotante).
            let y_val = ((77 * r + 150 * g + 29 * b + 128) >> 8).clamp(0, 255) as u8;
            y_plane[y_row_offset + dx] = y_val;

            if sample_uv_y && (dx & 1) == 0 {
                let u_val = (((-43 * r - 84 * g + 127 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
                let v_val = (((127 * r - 106 * g - 21 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
                let uv_idx = uv_row_offset + (dx / 2);
                u_plane[uv_idx] = u_val;
                v_plane[uv_idx] = v_val;
            }
        }
    }

    (target_w, target_h, y_plane, u_plane, v_plane)
}
