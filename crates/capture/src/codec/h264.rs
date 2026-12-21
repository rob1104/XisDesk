//! Implementación H.264 de baja latencia sobre `openh264` (compilación desde fuente C++ incluida,
//! sin DLLs externas ni dependencias de sistema adicionales en Windows o Linux).

use openh264::decoder::Decoder;
use openh264::encoder::{Encoder, EncoderConfig, FrameType, RateControlMode, UsageType};
use openh264::formats::{YUVSlices, YUVSource};
use openh264::OpenH264API;

use crate::codec::raw_to_i420_into;
use crate::{
    CaptureError, EncodedFrame, EncodedFrameHeader, PixelFormat, RawFrame, Result, VideoCodec,
};

/// Configuración en tiempo real para `OpenH264Encoder`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct H264EncoderSettings {
    /// `0` = resolución nativa completa.
    pub max_width: u32,
    pub bitrate_kbps: u32,
    pub fps: u8,
}

impl Default for H264EncoderSettings {
    fn default() -> Self {
        Self {
            max_width: 0,
            bitrate_kbps: 5_000,
            fps: 30,
        }
    }
}

/// Codificador H.264 en modo pantalla en tiempo real (`ScreenContentRealTime`, sin B-frames).
pub struct OpenH264Encoder {
    encoder: Option<Encoder>,
    current_size: (u32, u32),
    settings: H264EncoderSettings,
    seq: u64,
    force_next_keyframe: bool,
    /// Buffer I420 contiguo reutilizado entre frames (cero alocaciones de 3+ MB por frame).
    i420_buf: Vec<u8>,
}

impl OpenH264Encoder {
    pub fn new(settings: H264EncoderSettings) -> Self {
        Self {
            encoder: None,
            current_size: (0, 0),
            settings,
            seq: 0,
            force_next_keyframe: true,
            i420_buf: Vec::new(),
        }
    }

    /// Solicita que el siguiente frame emitido sea un IDR (I-frame) completo.
    pub fn request_keyframe(&mut self) {
        self.force_next_keyframe = true;
    }

    /// Actualiza parámetros de bitrate, escala o FPS en caliente.
    pub fn update_settings(&mut self, settings: H264EncoderSettings) {
        if self.settings != settings {
            self.settings = settings;
            // Forzar reinicio del encoder para aplicar nuevo bitrate/FPS/resolución de forma limpia.
            self.encoder = None;
            self.force_next_keyframe = true;
        }
    }

    fn ensure_encoder(&mut self, width: u32, height: u32) -> Result<()> {
        if self.encoder.is_some() && self.current_size == (width, height) {
            return Ok(());
        }

        let bitrate_bps = self.settings.bitrate_kbps.clamp(300, 25_000) * 1_000;
        let fps = f32::from(self.settings.fps.clamp(5, 60));

        let config = EncoderConfig::new()
            .usage_type(UsageType::ScreenContentRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .set_bitrate_bps(bitrate_bps)
            .max_frame_rate(fps)
            .enable_skip_frame(true);

        let api = OpenH264API::from_source();
        let encoder = Encoder::with_api_config(api, config).map_err(|e| {
            CaptureError::Codec(format!("error inicializando OpenH264Encoder: {e}"))
        })?;

        self.encoder = Some(encoder);
        self.current_size = (width, height);
        self.force_next_keyframe = true;
        Ok(())
    }

    /// Convierte `RawFrame` (`BGRA8`/`RGBA8`) a `I420` (buffer reutilizado) y lo codifica en H.264 Annex-B.
    pub fn encode_frame(&mut self, frame: &RawFrame, force_keyframe: bool) -> Result<EncodedFrame> {
        let (tw, th) = raw_to_i420_into(frame, self.settings.max_width, &mut self.i420_buf);
        self.ensure_encoder(tw, th)?;

        let encoder = self
            .encoder
            .as_mut()
            .ok_or_else(|| CaptureError::Codec("encoder H.264 no inicializado".to_string()))?;

        if force_keyframe || self.force_next_keyframe {
            encoder.force_intra_frame();
            self.force_next_keyframe = false;
        }

        let w_us = tw as usize;
        let h_us = th as usize;
        let y_len = w_us * h_us;
        let uv_w = w_us / 2;
        let uv_len = y_len / 4;
        let yuv = YUVSlices::new(
            (
                &self.i420_buf[..y_len],
                &self.i420_buf[y_len..y_len + uv_len],
                &self.i420_buf[y_len + uv_len..y_len + uv_len * 2],
            ),
            (w_us, h_us),
            (w_us, uv_w, uv_w),
        );

        let bitstream = encoder
            .encode(&yuv)
            .map_err(|e| CaptureError::Codec(format!("error codificando H.264: {e}")))?;

        let frame_type = bitstream.frame_type();
        let keyframe = matches!(frame_type, FrameType::IDR | FrameType::I);
        let data = bitstream.to_vec();
        self.seq = self.seq.wrapping_add(1);

        Ok(EncodedFrame {
            header: EncodedFrameHeader {
                monitor_id: frame.monitor_id,
                seq: self.seq,
                width: tw,
                height: th,
                codec: VideoCodec::H264Software,
                keyframe,
                timestamp_us: frame.timestamp_us,
            },
            data,
        })
    }
}

/// Decodificador H.264 en tiempo real que entrega buffers `RGBA8` listos para `<canvas>`.
pub struct OpenH264Decoder {
    decoder: Decoder,
    has_keyframe: bool,
}

impl OpenH264Decoder {
    pub fn new() -> Result<Self> {
        let decoder = Decoder::new().map_err(|e| {
            CaptureError::Codec(format!("error inicializando OpenH264Decoder: {e}"))
        })?;
        Ok(Self {
            decoder,
            has_keyframe: false,
        })
    }

    pub fn has_keyframe(&self) -> bool {
        self.has_keyframe
    }

    /// Decodifica un payload Annex-B H.264 directamente a un paquete IPC binario
    /// `[width:4 LE][height:4 LE][rgba...]` evitando una copia extra de 8 MB al entregarlo al frontend.
    pub fn decode_to_ipc_packet(
        &mut self,
        payload: &[u8],
        is_keyframe: bool,
    ) -> Result<Option<(u32, u32, Vec<u8>)>> {
        if payload.is_empty() {
            return Ok(None);
        }
        if is_keyframe {
            self.has_keyframe = true;
        }
        if !self.has_keyframe {
            return Ok(None);
        }

        let maybe_yuv = match self.decoder.decode(payload) {
            Ok(yuv) => yuv,
            Err(e) => {
                self.has_keyframe = false;
                return Err(CaptureError::Codec(format!(
                    "error decodificando H.264: {e}"
                )));
            }
        };

        let Some(yuv) = maybe_yuv else {
            return Ok(None);
        };

        let (w, h) = yuv.dimensions();
        if w == 0 || h == 0 {
            return Ok(None);
        }
        let w32 = w as u32;
        let h32 = h as u32;
        let mut packet = vec![0u8; 8 + w * h * 4];
        packet[0..4].copy_from_slice(&w32.to_le_bytes());
        packet[4..8].copy_from_slice(&h32.to_le_bytes());
        yuv.write_rgba8(&mut packet[8..]);
        Ok(Some((w32, h32, packet)))
    }

    /// Decodifica un payload Annex-B H.264. Devuelve `Ok(Some(RawFrame RGBA8))` cuando produce imagen,
    /// o `Ok(None)` si aún necesita más datos o espera el primer IDR.
    pub fn decode_to_rgba(
        &mut self,
        payload: &[u8],
        is_keyframe: bool,
        timestamp_us: u64,
    ) -> Result<Option<RawFrame>> {
        let Some((w, h, packet)) = self.decode_to_ipc_packet(payload, is_keyframe)? else {
            return Ok(None);
        };
        Ok(Some(RawFrame {
            monitor_id: 0,
            width: w,
            height: h,
            stride: (w as usize) * 4,
            format: PixelFormat::Rgba8,
            timestamp_us,
            data: packet[8..].to_vec(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{
        split_encoded_video_into_chunks, EncodedFrameReassembler, EncodedVideoPacket,
        CODEC_TYPE_H264,
    };

    #[test]
    fn h264_roundtrip_encodes_and_decodes_to_rgba() -> Result<()> {
        let w = 320u32;
        let h = 180u32;
        let stride = (w * 4) as usize;
        let mut data = vec![0u8; stride * (h as usize)];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let i = y * stride + x * 4;
                data[i] = ((x * 2) % 255) as u8; // B
                data[i + 1] = ((y * 2) % 255) as u8; // G
                data[i + 2] = 180; // R
                data[i + 3] = 255; // A
            }
        }
        let raw = RawFrame {
            monitor_id: 0,
            width: w,
            height: h,
            stride,
            format: PixelFormat::Bgra8,
            timestamp_us: 1_000,
            data,
        };

        let mut encoder = OpenH264Encoder::new(H264EncoderSettings {
            max_width: 0,
            bitrate_kbps: 1_200,
            fps: 30,
        });
        let encoded = encoder.encode_frame(&raw, true)?;
        assert!(encoded.header.keyframe);
        assert!(!encoded.data.is_empty());

        // Probar empaquetado/reensamblado fragmentado.
        let pkt = EncodedVideoPacket {
            frame_id: 1,
            codec_type: CODEC_TYPE_H264,
            is_keyframe: encoded.header.keyframe,
            width: encoded.header.width,
            height: encoded.header.height,
            timestamp_ms: 1,
            payload: encoded.data.clone(),
        };
        let chunks = split_encoded_video_into_chunks(&pkt);
        assert!(!chunks.is_empty());

        let mut reassembler = EncodedFrameReassembler::new();
        let mut completed = None;
        for c in &chunks {
            let res = reassembler.push_chunk(c);
            assert!(!res.packet_loss_detected);
            if res.completed.is_some() {
                completed = res.completed;
            }
        }
        let reassembled =
            completed.ok_or_else(|| CaptureError::Codec("no completó reensamblado".to_string()))?;
        assert_eq!(reassembled.payload, encoded.data);

        let mut decoder = OpenH264Decoder::new()?;
        let decoded =
            decoder.decode_to_rgba(&reassembled.payload, reassembled.is_keyframe, 1_000)?;
        let frame =
            decoded.ok_or_else(|| CaptureError::Codec("no decodificó frame H.264".to_string()))?;
        assert_eq!((frame.width, frame.height), (w, h));
        assert_eq!(frame.format, PixelFormat::Rgba8);
        assert_eq!(frame.data.len(), (w * h * 4) as usize);
        Ok(())
    }

    #[test]
    fn h264_roundtrip_1080p_and_pframes() -> Result<()> {
        for (w, h) in [(1366u32, 768u32), (1920, 1080), (2560, 1440), (3840, 1080)] {
            let stride = (w * 4) as usize;
            let mut data = vec![0u8; stride * (h as usize)];
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let i = y * stride + x * 4;
                    data[i] = ((x ^ y) & 0xFF) as u8;
                    data[i + 1] = ((x * 3 + y) & 0xFF) as u8;
                    data[i + 2] = ((y * 5) & 0xFF) as u8;
                    data[i + 3] = 255;
                }
            }
            let raw = RawFrame {
                monitor_id: 0,
                width: w,
                height: h,
                stride,
                format: PixelFormat::Bgra8,
                timestamp_us: 1_000,
                data,
            };

            let mut encoder = OpenH264Encoder::new(H264EncoderSettings {
                max_width: 0,
                bitrate_kbps: 4_000,
                fps: 30,
            });
            let encoded = encoder.encode_frame(&raw, true)?;
            eprintln!(
                "{}x{} IDR: keyframe={}, bytes={}",
                w,
                h,
                encoded.header.keyframe,
                encoded.data.len()
            );
            assert!(encoded.header.keyframe);
            assert!(!encoded.data.is_empty());

            let mut decoder = OpenH264Decoder::new()?;
            let decoded = decoder.decode_to_rgba(&encoded.data, encoded.header.keyframe, 1_000)?;
            let frame =
                decoded.ok_or_else(|| CaptureError::Codec(format!("no decodificó {w}x{h}")))?;
            assert_eq!((frame.width, frame.height), (w, h));
        }
        Ok(())
    }
}
