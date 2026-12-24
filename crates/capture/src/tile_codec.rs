//! Codificador JPEG por bloques sucios (*Dirty-Tile JPEG*) de ultra baja latencia para XisDesk.
//!
//! En lugar de recodificar y transmitir los 2 millones de píxeles de toda la pantalla en cada frame:
//! - Divide el escritorio en bloques de `160×160` píxeles.
//! - Calcula un hash FNV-1a rápido por bloque directamente sobre el buffer `BGRA`/`RGBA`.
//! - Codifica y envía **únicamente los bloques que cambiaron** (3–15 KB por frame típico),
//!   cabiendo cada bloque en un único datagrama UDP sin fragmentación ni reensamblado.
//! - Incluye refresco rotativo suave (2 bloques por frame con actividad) para auto-reparar
//!   cualquier paquete UDP perdido sin saturar nunca la red.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{ColorType, RgbImage};

use crate::{CaptureError, PixelFormat, RawFrame, Result};

/// Tag UDP en el Relay ciego para un bloque JPEG independiente (*Dirty Tile*).
pub const RELAY_MSG_VIDEO_TILE: u8 = 0x1A;
/// Tag UDP para un fragmento MTU-safe de un `RELAY_MSG_VIDEO_TILE` cuando supera 1180 bytes:
/// `[tag:1][tile_seq:4][chunk_idx:1][total_chunks:1][slice...]` = 7 bytes de cabecera.
pub const RELAY_MSG_VIDEO_TILE_CHUNK: u8 = 0x1D;
/// Tag UDP ligero (5 bytes) que marca el fin de los tiles de un frame para pintado atómico sin mosaicos.
pub const RELAY_MSG_VIDEO_FRAME_DONE: u8 = 0x1E;
pub const TILE_CHUNK_HEADER_LEN: usize = 7;
/// Tamaño máximo por datagrama UDP en WAN (1180 + 7 + 17 relay + 28 IP/UDP = 1232 B < MTU 1280/1500).
pub const TILE_UDP_MAX_PAYLOAD: usize = 1180;
/// Cabecera binaria del datagrama UDP:
/// `[tag:1][canvas_w:2][canvas_h:2][x:2][y:2][tile_w:2][tile_h:2]` = 13 bytes.
pub const TILE_HEADER_LEN: usize = 13;
/// Magic byte del paquete binario IPC `pull_latest_video_frame` para lotes de tiles JPEG.
pub const IPC_TILE_BATCH_MAGIC: u8 = b'T';
/// Tamaño de cada bloque cuadrado en píxeles (`160×160` ≈ 1.5–8 KB en JPEG calidad 85).
pub const TILE_SIZE: u32 = 160;
/// Tamaño máximo de payload JPEG por tile para evitar fragmentación excesiva.
const MAX_TILE_JPEG_BYTES: usize = 48_000;

/// Bloque JPEG recibido listo para entregar al `<canvas>` vía IPC binario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TilePacket {
    pub canvas_w: u16,
    pub canvas_h: u16,
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub jpeg: Vec<u8>,
}

/// Codificador con estado que rastrea el hash de cada tile para transmitir solo regiones modificadas.
#[derive(Debug, Default)]
pub struct TileEncoder {
    last_dims: (u32, u32),
    prev_hashes: Vec<u64>,
    rgb_scratch: Vec<u8>,
    jpeg_scratch: Vec<u8>,
    repair_cursor: usize,
    full_repair_remaining: usize,
}

impl TileEncoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fuerza el envío completo de todos los tiles en el siguiente frame (conexión nueva o cambio de monitor).
    pub fn reset(&mut self) {
        self.prev_hashes.clear();
        self.last_dims = (0, 0);
        self.repair_cursor = 0;
        self.full_repair_remaining = 0;
    }

    /// Detecta qué tiles de `160×160` cambiaron respecto al frame anterior y devuelve
    /// un datagrama UDP `RELAY_MSG_VIDEO_TILE` por cada tile modificado.
    pub fn encode_dirty_tiles(
        &mut self,
        frame: &RawFrame,
        max_width: u32,
        quality: u8,
        force_full: bool,
    ) -> Result<Vec<Vec<u8>>> {
        if frame.width == 0 || frame.height == 0 {
            return Err(CaptureError::InvalidFrame(
                "dimensiones de frame inválidas (0)".to_string(),
            ));
        }

        // Si el usuario eligió una resolución máxima menor que la nativa, escalar primero con Triangle (nítido).
        if max_width > 0 && frame.width > max_width {
            let scaled = downscale_to_rgb(frame, max_width)?;
            let sw = scaled.width();
            let sh = scaled.height();
            return self.encode_from_buffer(
                scaled.as_raw(),
                sw,
                sh,
                (sw as usize) * 3,
                3,
                false,
                quality,
                force_full,
            );
        }

        let expected = frame.stride.saturating_mul(frame.height as usize);
        if frame.data.len() < expected {
            return Err(CaptureError::InvalidFrame(
                "buffer de píxeles más pequeño que stride * height".to_string(),
            ));
        }
        let is_bgra = matches!(frame.format, PixelFormat::Bgra8);
        self.encode_from_buffer(
            &frame.data,
            frame.width,
            frame.height,
            frame.stride,
            4,
            is_bgra,
            quality,
            force_full,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_from_buffer(
        &mut self,
        data: &[u8],
        width: u32,
        height: u32,
        stride: usize,
        bpp: usize,
        is_bgra: bool,
        quality: u8,
        force_full: bool,
    ) -> Result<Vec<Vec<u8>>> {
        let cols = width.div_ceil(TILE_SIZE) as usize;
        let rows = height.div_ceil(TILE_SIZE) as usize;
        let total_tiles = cols * rows;

        let dims_changed =
            self.last_dims != (width, height) || self.prev_hashes.len() != total_tiles;
        if dims_changed {
            self.last_dims = (width, height);
            self.prev_hashes = vec![0u64; total_tiles];
            self.repair_cursor = 0;
        }
        let send_all = force_full || dims_changed;
        if send_all {
            // Programar una segunda pasada progresiva suave tras cualquier cambio de monitor
            // o keyframe completo para garantizar 0 cuadros negros si se perdió algún datagrama UDP.
            self.full_repair_remaining = total_tiles;
        }

        let canvas_w = width.min(u32::from(u16::MAX)) as u16;
        let canvas_h = height.min(u32::from(u16::MAX)) as u16;
        let q = quality.clamp(45, 95);

        let mut dirty_indices = Vec::new();
        for ty in 0..rows {
            let y0 = (ty as u32) * TILE_SIZE;
            let th = (height - y0).min(TILE_SIZE);
            for tx in 0..cols {
                let x0 = (tx as u32) * TILE_SIZE;
                let tw = (width - x0).min(TILE_SIZE);
                let idx = ty * cols + tx;
                let h = hash_tile(
                    data,
                    stride,
                    bpp,
                    x0 as usize,
                    y0 as usize,
                    tw as usize,
                    th as usize,
                );
                if send_all || self.prev_hashes[idx] != h {
                    self.prev_hashes[idx] = h;
                    dirty_indices.push((tx, ty, x0, y0, tw, th));
                }
            }
        }

        let changed_count = dirty_indices.len();

        // Auto-reparación progresiva:
        // 1) Tras un cambio de monitor o keyframe completo (`full_repair_remaining > 0`),
        //    recorre toda la pantalla suavemente (12 tiles/frame) incluso sin mover el ratón
        //    para garantizar 0 cuadros negros por datagramas UDP perdidos.
        // 2) En operación normal con actividad, repara 2 tiles rotativos por frame; en reposo envía 0.
        if !send_all && total_tiles > 0 {
            let repair_count = if self.full_repair_remaining > 0 {
                let per_frame = if q <= 60 { 8 } else { 16 };
                let n = self.full_repair_remaining.min(per_frame);
                self.full_repair_remaining -= n;
                n
            } else if !dirty_indices.is_empty() {
                2
            } else {
                0
            };
            let stride_step = coprime_stride(total_tiles);
            for _ in 0..repair_count {
                let ridx = self.repair_cursor % total_tiles;
                self.repair_cursor = self.repair_cursor.wrapping_add(stride_step) % total_tiles;
                let ty = ridx / cols;
                let tx = ridx % cols;
                let x0 = (tx as u32) * TILE_SIZE;
                let y0 = (ty as u32) * TILE_SIZE;
                let tw = (width - x0).min(TILE_SIZE);
                let th = (height - y0).min(TILE_SIZE);
                if !dirty_indices
                    .iter()
                    .any(|&(cx, cy, ..)| cx == tx && cy == ty)
                {
                    dirty_indices.push((tx, ty, x0, y0, tw, th));
                }
            }
        }

        if dirty_indices.is_empty() {
            return Ok(Vec::new());
        }

        // Compresión dinámica de transición (estilo AnyDesk): si cambia >=30% de la pantalla
        // (ej. minimizar, maximizar o cerrar ventana), reducir temporalmente la calidad para que
        // casi cada tile quepa en un solo datagrama UDP sin fragmentación y el frame completo llegue
        // en un solo golpe atómico; luego la reparación progresiva devuelve la nitidez total.
        let is_big_transition =
            !send_all && total_tiles > 0 && changed_count * 100 / total_tiles >= 30;
        let encode_q = if is_big_transition {
            self.full_repair_remaining = self.full_repair_remaining.max(total_tiles);
            q.saturating_sub(24).max(38)
        } else {
            q
        };

        let mut packets = Vec::with_capacity(dirty_indices.len());
        for (_, _, x0, y0, tw, th) in dirty_indices {
            let rgb_len = (tw as usize) * (th as usize) * 3;
            if self.rgb_scratch.len() != rgb_len {
                self.rgb_scratch.resize(rgb_len, 0);
            }
            copy_tile_to_rgb(
                data,
                stride,
                bpp,
                is_bgra,
                x0 as usize,
                y0 as usize,
                tw as usize,
                th as usize,
                &mut self.rgb_scratch,
            );

            self.jpeg_scratch.clear();
            encode_rgb_tile_jpeg(&self.rgb_scratch, tw, th, encode_q, &mut self.jpeg_scratch)?;
            if self.jpeg_scratch.len() > MAX_TILE_JPEG_BYTES {
                self.jpeg_scratch.clear();
                encode_rgb_tile_jpeg(&self.rgb_scratch, tw, th, 68, &mut self.jpeg_scratch)?;
            }

            let mut pkt = Vec::with_capacity(TILE_HEADER_LEN + self.jpeg_scratch.len());
            pkt.push(RELAY_MSG_VIDEO_TILE);
            pkt.extend_from_slice(&canvas_w.to_be_bytes());
            pkt.extend_from_slice(&canvas_h.to_be_bytes());
            pkt.extend_from_slice(&(x0 as u16).to_be_bytes());
            pkt.extend_from_slice(&(y0 as u16).to_be_bytes());
            pkt.extend_from_slice(&(tw as u16).to_be_bytes());
            pkt.extend_from_slice(&(th as u16).to_be_bytes());
            pkt.extend_from_slice(&self.jpeg_scratch);
            packets.push(pkt);
        }

        Ok(packets)
    }
}

/// Decodifica la cabecera de un datagrama `RELAY_MSG_VIDEO_TILE`.
pub fn unpack_tile_packet(packet: &[u8]) -> Option<TilePacket> {
    if packet.len() <= TILE_HEADER_LEN || packet[0] != RELAY_MSG_VIDEO_TILE {
        return None;
    }
    let canvas_w = u16::from_be_bytes([packet[1], packet[2]]);
    let canvas_h = u16::from_be_bytes([packet[3], packet[4]]);
    let x = u16::from_be_bytes([packet[5], packet[6]]);
    let y = u16::from_be_bytes([packet[7], packet[8]]);
    let w = u16::from_be_bytes([packet[9], packet[10]]);
    let h = u16::from_be_bytes([packet[11], packet[12]]);
    if canvas_w == 0 || canvas_h == 0 || w == 0 || h == 0 {
        return None;
    }
    Some(TilePacket {
        canvas_w,
        canvas_h,
        x,
        y,
        w,
        h,
        jpeg: packet[TILE_HEADER_LEN..].to_vec(),
    })
}

/// Divide un `RELAY_MSG_VIDEO_TILE` en datagramas MTU-safe (`<= TILE_UDP_MAX_PAYLOAD`) para WAN.
/// Si el tile ya cabe en un solo datagrama seguro, se devuelve tal cual (cero overhead).
pub fn split_tile_packet_for_udp(tile_pkt: &[u8], tile_seq: u32) -> Vec<Vec<u8>> {
    if tile_pkt.len() <= TILE_UDP_MAX_PAYLOAD {
        return vec![tile_pkt.to_vec()];
    }
    let total = tile_pkt.len().div_ceil(TILE_UDP_MAX_PAYLOAD);
    if total == 0 || total > usize::from(u8::MAX) {
        return Vec::new();
    }
    let total_u8 = total as u8;
    let mut out = Vec::with_capacity(total);
    for (idx, slice) in tile_pkt.chunks(TILE_UDP_MAX_PAYLOAD).enumerate() {
        let mut buf = Vec::with_capacity(TILE_CHUNK_HEADER_LEN + slice.len());
        buf.push(RELAY_MSG_VIDEO_TILE_CHUNK);
        buf.extend_from_slice(&tile_seq.to_be_bytes());
        buf.push(idx as u8);
        buf.push(total_u8);
        buf.extend_from_slice(slice);
        out.push(buf);
    }
    out
}

#[derive(Debug)]
struct PendingTileChunks {
    tile_seq: u32,
    total_chunks: u8,
    received: u8,
    parts: Vec<Option<Vec<u8>>>,
}

/// Reensambla fragmentos `RELAY_MSG_VIDEO_TILE_CHUNK` tolerando desorden en Internet.
#[derive(Debug, Default)]
pub struct TileChunkReassembler {
    inflight: Vec<PendingTileChunks>,
}

impl TileChunkReassembler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_chunk(&mut self, packet: &[u8]) -> Option<TilePacket> {
        if packet.len() <= TILE_CHUNK_HEADER_LEN || packet[0] != RELAY_MSG_VIDEO_TILE_CHUNK {
            return None;
        }
        let tile_seq = u32::from_be_bytes([packet[1], packet[2], packet[3], packet[4]]);
        let chunk_idx = packet[5];
        let total_chunks = packet[6];
        if total_chunks == 0 || chunk_idx >= total_chunks {
            return None;
        }

        let pos = if let Some(p) = self.inflight.iter().position(|e| e.tile_seq == tile_seq) {
            p
        } else {
            if self.inflight.len() >= 256 {
                self.inflight.remove(0);
            }
            self.inflight.push(PendingTileChunks {
                tile_seq,
                total_chunks,
                received: 0,
                parts: vec![None; usize::from(total_chunks)],
            });
            self.inflight.len() - 1
        };

        let entry = &mut self.inflight[pos];
        if entry.total_chunks != total_chunks {
            self.inflight.remove(pos);
            return None;
        }
        let idx = usize::from(chunk_idx);
        if entry.parts[idx].is_none() {
            entry.parts[idx] = Some(packet[TILE_CHUNK_HEADER_LEN..].to_vec());
            entry.received = entry.received.saturating_add(1);
        }

        if entry.received == entry.total_chunks {
            let done = self.inflight.remove(pos);
            let total_len: usize = done.parts.iter().flatten().map(|p| p.len()).sum();
            let mut full = Vec::with_capacity(total_len);
            for part in done.parts.into_iter().flatten() {
                full.extend_from_slice(&part);
            }
            return unpack_tile_packet(&full);
        }

        None
    }
}

/// Empaqueta un lote de `TilePacket` en binario crudo para `pull_latest_video_frame` (cero Base64/JSON):
/// `[magic:1 = b'T'][canvas_w:2 LE][canvas_h:2 LE][count:2 LE]`
/// seguido de `count` entradas `[x:2 LE][y:2 LE][w:2 LE][h:2 LE][jpeg_len:4 LE][jpeg...]`.
pub fn pack_tiles_for_ipc(tiles: &[TilePacket]) -> Vec<u8> {
    if tiles.is_empty() {
        return Vec::new();
    }
    let Some(last) = tiles.last() else {
        return Vec::new();
    };
    let canvas_w = last.canvas_w;
    let canvas_h = last.canvas_h;

    let total_jpeg: usize = tiles
        .iter()
        .filter(|t| t.canvas_w == canvas_w && t.canvas_h == canvas_h)
        .map(|t| 12 + t.jpeg.len())
        .sum();
    let count = tiles
        .iter()
        .filter(|t| t.canvas_w == canvas_w && t.canvas_h == canvas_h)
        .count()
        .min(usize::from(u16::MAX)) as u16;

    let mut out = Vec::with_capacity(7 + total_jpeg);
    out.push(IPC_TILE_BATCH_MAGIC);
    out.extend_from_slice(&canvas_w.to_le_bytes());
    out.extend_from_slice(&canvas_h.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());

    for t in tiles
        .iter()
        .filter(|t| t.canvas_w == canvas_w && t.canvas_h == canvas_h)
        .take(usize::from(count))
    {
        out.extend_from_slice(&t.x.to_le_bytes());
        out.extend_from_slice(&t.y.to_le_bytes());
        out.extend_from_slice(&t.w.to_le_bytes());
        out.extend_from_slice(&t.h.to_le_bytes());
        out.extend_from_slice(&(t.jpeg.len() as u32).to_le_bytes());
        out.extend_from_slice(&t.jpeg);
    }
    out
}

fn gcd_usize(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn coprime_stride(total: usize) -> usize {
    if total <= 2 {
        return 1;
    }
    let mut step = (total * 37) / 100;
    if step < 3 {
        step = 3;
    }
    while step < total && gcd_usize(step, total) != 1 {
        step += 1;
    }
    if step >= total {
        1
    } else {
        step
    }
}

fn encode_rgb_tile_jpeg(rgb: &[u8], w: u32, h: u32, quality: u8, out: &mut Vec<u8>) -> Result<()> {
    let mut cursor = Cursor::new(out);
    let mut enc = JpegEncoder::new_with_quality(&mut cursor, quality);
    enc.encode(rgb, w, h, ColorType::Rgb8.into())
        .map_err(|e| CaptureError::Codec(format!("error codificando tile JPEG: {e}")))?;
    Ok(())
}

fn hash_tile(
    data: &[u8],
    stride: usize,
    bpp: usize,
    x0: usize,
    y0: usize,
    tw: usize,
    th: usize,
) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    // Muestrear cada 2 filas y cada 4 píxeles: detecta cambios de texto/cursor en microsegundos.
    let mut dy = 0usize;
    while dy < th {
        let row_start = (y0 + dy) * stride + x0 * bpp;
        let row_end = row_start + tw * bpp;
        if row_end <= data.len() {
            let row = &data[row_start..row_end];
            let mut off = 0usize;
            let step = bpp * 4;
            while off + 3 <= row.len() {
                let sample = (u64::from(row[off]) << 16)
                    | (u64::from(row[off + 1]) << 8)
                    | u64::from(row[off + 2]);
                hash ^= sample;
                hash = hash.wrapping_mul(0x0100_0000_01b3);
                off += step;
            }
        }
        dy += 2;
    }
    hash
}

#[allow(clippy::too_many_arguments)]
fn copy_tile_to_rgb(
    data: &[u8],
    stride: usize,
    bpp: usize,
    is_bgra: bool,
    x0: usize,
    y0: usize,
    tw: usize,
    th: usize,
    dst: &mut [u8],
) {
    for dy in 0..th {
        let src_start = (y0 + dy) * stride + x0 * bpp;
        let src_end = src_start + tw * bpp;
        let dst_start = dy * tw * 3;
        let dst_end = dst_start + tw * 3;
        if src_end > data.len() || dst_end > dst.len() {
            continue;
        }
        let src_row = &data[src_start..src_end];
        let dst_row = &mut dst[dst_start..dst_end];
        if bpp == 3 {
            dst_row.copy_from_slice(src_row);
        } else if is_bgra {
            for (px, out) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(3)) {
                out[0] = px[2];
                out[1] = px[1];
                out[2] = px[0];
            }
        } else {
            for (px, out) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(3)) {
                out[0] = px[0];
                out[1] = px[1];
                out[2] = px[2];
            }
        }
    }
}

fn downscale_to_rgb(frame: &RawFrame, max_width: u32) -> Result<RgbImage> {
    let w = frame.width as usize;
    let h = frame.height as usize;
    let mut rgb = vec![0u8; w * h * 3];
    let is_bgra = matches!(frame.format, PixelFormat::Bgra8);
    copy_tile_to_rgb(&frame.data, frame.stride, 4, is_bgra, 0, 0, w, h, &mut rgb);
    let img = RgbImage::from_raw(frame.width, frame.height, rgb)
        .ok_or_else(|| CaptureError::InvalidFrame("no se pudo construir RgbImage".to_string()))?;
    let target_h =
        ((u64::from(frame.height) * u64::from(max_width)) / u64::from(frame.width)).max(1) as u32;
    Ok(image::imageops::resize(
        &img,
        max_width,
        target_h,
        FilterType::Triangle,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_frame(w: u32, h: u32, fill: u8) -> RawFrame {
        RawFrame {
            monitor_id: 0,
            width: w,
            height: h,
            stride: (w as usize) * 4,
            format: PixelFormat::Bgra8,
            timestamp_us: 1,
            data: vec![fill; (w as usize) * (h as usize) * 4],
        }
    }

    #[test]
    fn dirty_tiles_send_only_changed_region_and_roundtrip_ipc() -> Result<()> {
        let mut enc = TileEncoder::new();
        let mut frame = make_frame(640, 320, 40);

        // Primer frame: 4x2 = 8 tiles.
        let initial = enc.encode_dirty_tiles(&frame, 0, 85, false)?;
        assert_eq!(initial.len(), 8);

        // Segunda pasada automática de reparación (cubre los 8 tiles para eliminar cuadros negros).
        let repair_pass = enc.encode_dirty_tiles(&frame, 0, 85, false)?;
        assert_eq!(repair_pass.len(), 8);

        // Frame idéntico tras completar la pasada de reparación: 0 tiles enviados.
        let idle = enc.encode_dirty_tiles(&frame, 0, 85, false)?;
        assert!(idle.is_empty());

        // Modificar una pequeña región en el tile (0, 0).
        for y in 10..40 {
            for x in 10..40 {
                let off = (y * 640 + x) * 4;
                frame.data[off] = 250;
                frame.data[off + 1] = 120;
                frame.data[off + 2] = 30;
            }
        }
        let delta = enc.encode_dirty_tiles(&frame, 0, 85, false)?;
        // 1 tile sucio + hasta 2 tiles de auto-reparación (mucho menos que los 8 totales).
        assert!(!delta.is_empty() && delta.len() <= 3);

        let unpacked: Vec<TilePacket> =
            delta.iter().filter_map(|p| unpack_tile_packet(p)).collect();
        assert_eq!(unpacked.len(), delta.len());
        assert_eq!(unpacked[0].x, 0);
        assert_eq!(unpacked[0].y, 0);
        assert_eq!(unpacked[0].w, TILE_SIZE as u16);

        let ipc = pack_tiles_for_ipc(&unpacked);
        assert_eq!(ipc[0], IPC_TILE_BATCH_MAGIC);
        let cw = u16::from_le_bytes([ipc[1], ipc[2]]);
        let ch = u16::from_le_bytes([ipc[3], ipc[4]]);
        let count = u16::from_le_bytes([ipc[5], ipc[6]]);
        assert_eq!((cw, ch, count), (640, 320, unpacked.len() as u16));
        Ok(())
    }

    #[test]
    fn tile_chunk_split_and_reassemble_out_of_order() {
        let mut raw_tile = vec![RELAY_MSG_VIDEO_TILE];
        raw_tile.extend_from_slice(&1920u16.to_be_bytes());
        raw_tile.extend_from_slice(&1080u16.to_be_bytes());
        raw_tile.extend_from_slice(&320u16.to_be_bytes());
        raw_tile.extend_from_slice(&160u16.to_be_bytes());
        raw_tile.extend_from_slice(&160u16.to_be_bytes());
        raw_tile.extend_from_slice(&160u16.to_be_bytes());
        raw_tile.extend(vec![0xABu8; 3100]);

        let chunks = split_tile_packet_for_udp(&raw_tile, 42);
        assert_eq!(chunks.len(), 3);
        for c in &chunks {
            assert!(c.len() <= TILE_UDP_MAX_PAYLOAD + TILE_CHUNK_HEADER_LEN);
        }

        let mut reasm = TileChunkReassembler::new();
        assert!(reasm.push_chunk(&chunks[2]).is_none());
        assert!(reasm.push_chunk(&chunks[0]).is_none());
        let done = reasm.push_chunk(&chunks[1]).expect("tile reensamblado");
        assert_eq!(
            (done.canvas_w, done.canvas_h, done.x, done.y),
            (1920, 1080, 320, 160)
        );
        assert_eq!(done.jpeg.len(), 3100);
    }
}
