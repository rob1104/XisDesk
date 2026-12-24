//! Bucle en vivo de Host y Controlador sobre el Relay ciego UDP de XisDesk:
//! - Video JPEG en chunks de 48 KB con hash de cambios y codificación fuera del runtime async.
//! - Múltiples monitores (Monitor 1, Monitor 2, ... y Todas las pantallas) con offset de entrada real.
//! - Entrada remota (`SendInput`) sin bloqueo.
//! - Portapapeles bidireccional automático de texto mediante API nativa (`arboard`).
//! - Chat bidireccional en sesión (`ChatMessage`).
//! - Transferencia bidireccional de archivos (ruta o bytes arrastrados) con verificación SHA-256.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;
use xisdesk_capture::{
    split_tile_packet_for_udp, unpack_relay_video_packet, unpack_tile_packet, CaptureBackend,
    MonitorInfo, SessionControlCommand, TileChunkReassembler, TileEncoder, TilePacket,
    VideoFrameReassembler, RELAY_MSG_CHAT, RELAY_MSG_CLIPBOARD_TEXT, RELAY_MSG_FILE_BIN_CHUNK,
    RELAY_MSG_FILE_MSG, RELAY_MSG_INPUT_EVENT, RELAY_MSG_MONITOR_LIST, RELAY_MSG_SESSION_BYE,
    RELAY_MSG_SESSION_CONTROL, RELAY_MSG_VIDEO_CHUNK, RELAY_MSG_VIDEO_FRAME_DONE,
    RELAY_MSG_VIDEO_JPEG, RELAY_MSG_VIDEO_TILE, RELAY_MSG_VIDEO_TILE_CHUNK,
};
use xisdesk_file_transfer::{sanitize_relative_path, DiskTransferReceiver, FileTransferMessage};
use xisdesk_input::{InputBackend, InputEvent};
use xisdesk_network::RelayClient;
use xisdesk_platform_windows::{
    get_clipboard_files, get_clipboard_sequence_number, set_clipboard_files, WindowsDxgiCapture,
    WindowsSendInput,
};
use xisdesk_protocol::{ChatMessage, PeerRole};
use xisdesk_security::{sha256_file_hex, sha256_hex};

const DEFAULT_MAX_JPEG_WIDTH: u32 = 0; // 0 = resolución nativa completa
const DEFAULT_JPEG_QUALITY: u8 = 85;
const DEFAULT_FPS: u8 = 30;
const UDP_FILE_CHUNK_SIZE: usize = 32_768; // 32 KiB por datagrama UDP (seguro contra fragmentación)
const FILE_BIN_HEADER_LEN: usize = 25; // [tag:1][transfer_id:16][offset:8]
const RELAY_MSG_FILE_ACK: u8 = 0x1C; // [tag:1][transfer_id:16][committed_offset:8]
const FILE_WINDOW_CHUNKS: usize = 16; // 512 KiB por ventana antes de esperar ACK

/// Estadísticas en vivo del flujo H.264 para diagnóstico inmediato en pantalla.
#[derive(Debug, Clone, Default, Serialize)]
pub struct VideoStats {
    pub chunks_rx: u64,
    pub frames_completed: u64,
    pub frames_lost: u64,
    pub frames_decoded: u64,
    pub last_error: String,
    pub last_res: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RemoteFrameEvent {
    pub jpeg_base64: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionStatusEvent {
    pub session_id: Option<String>,
    pub state: String,
    pub role: Option<PeerRole>,
    pub relay_addr: Option<String>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardTextPayload {
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileTransferProgressEvent {
    pub transfer_id: String,
    pub file_name: String,
    pub direction: String, // "send" | "receive"
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub percent: f32,
    pub status: String, // "in_progress" | "completed" | "error"
    pub detail: Option<String>,
}

#[derive(Debug, Clone)]
struct HostStreamSettings {
    selected_monitor: u32,
    max_width: u32,
    jpeg_quality: u8,
    fps: u8,
}

impl Default for HostStreamSettings {
    fn default() -> Self {
        Self {
            selected_monitor: 0,
            max_width: DEFAULT_MAX_JPEG_WIDTH,
            jpeg_quality: DEFAULT_JPEG_QUALITY,
            fps: DEFAULT_FPS,
        }
    }
}

struct PendingFile {
    display_name: String,
    is_clip_file: bool,
    receiver: DiskTransferReceiver,
    chunks_since_ack: u32,
    last_emit: std::time::Instant,
}

/// Doble buffer de tiles en Rust: acumula los tiles de un frame en `staging` y los promueve
/// atómicamente a `ready` cuando llega `RELAY_MSG_VIDEO_FRAME_DONE` (deduplicado por `frame_id`)
/// o tras un breve hueco sin tráfico si se perdió el paquete de cierre, evitando por completo
/// el barrido fila por fila y los mosaicos al minimizar/cerrar ventanas.
#[derive(Default)]
pub struct TileFrameBuffer {
    staging: Vec<TilePacket>,
    ready: Vec<TilePacket>,
    staging_started_at: Option<std::time::Instant>,
    last_tile_at: Option<std::time::Instant>,
    last_committed_frame_id: u32,
}

impl TileFrameBuffer {
    fn upsert_into(list: &mut Vec<TilePacket>, tile: TilePacket) {
        if let Some(first) = list.first() {
            if first.canvas_w != tile.canvas_w || first.canvas_h != tile.canvas_h {
                list.clear();
            }
        }
        if let Some(existing) = list.iter_mut().find(|t| t.x == tile.x && t.y == tile.y) {
            *existing = tile;
        } else {
            list.push(tile);
        }
    }

    pub fn push_tile(&mut self, tile: TilePacket) {
        let now = std::time::Instant::now();
        if self.staging_started_at.is_none() {
            self.staging_started_at = Some(now);
        }
        self.last_tile_at = Some(now);
        Self::upsert_into(&mut self.staging, tile);
    }

    pub fn commit_frame(&mut self) {
        let batch = std::mem::take(&mut self.staging);
        self.staging_started_at = None;
        self.last_tile_at = None;
        for tile in batch {
            Self::upsert_into(&mut self.ready, tile);
        }
    }

    pub fn commit_frame_id(&mut self, frame_id: u32) {
        if frame_id != 0 && frame_id == self.last_committed_frame_id {
            return;
        }
        if frame_id != 0 {
            self.last_committed_frame_id = frame_id;
        }
        self.commit_frame();
    }

    pub fn take_ready(&mut self) -> Vec<TilePacket> {
        if !self.staging.is_empty() {
            let idle_gap = self
                .last_tile_at
                .map(|t| t.elapsed() >= Duration::from_millis(45))
                .unwrap_or(false);
            let max_wait = self
                .staging_started_at
                .map(|t| t.elapsed() >= Duration::from_millis(220))
                .unwrap_or(false);
            if idle_gap || max_wait {
                self.commit_frame();
            }
        }
        std::mem::take(&mut self.ready)
    }
}

/// Controla el ciclo de vida de la sesión activa en segundo plano.
pub struct ActiveSession {
    pub session_id: String,
    pub stop_flag: Arc<AtomicBool>,
    pub relay: Arc<RelayClient>,
    pub role: PeerRole,
    pub clipboard_enabled: Arc<AtomicBool>,
    pub pending_tiles: Arc<Mutex<TileFrameBuffer>>,
    pub video_stats: Arc<Mutex<VideoStats>>,
    pub file_acks: Arc<Mutex<HashMap<Uuid, u64>>>,
}

impl ActiveSession {
    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
}

fn encode_tagged_json<T: Serialize>(tag: u8, value: &T) -> Result<Vec<u8>, String> {
    let json = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    let mut packet = Vec::with_capacity(1 + json.len());
    packet.push(tag);
    packet.extend_from_slice(&json);
    Ok(packet)
}

const CLIPBOARD_FILE_PREFIX: &str = "__xisclip__";

fn encode_file_ack_packet(transfer_id: Uuid, committed_offset: u64) -> [u8; FILE_BIN_HEADER_LEN] {
    let mut pkt = [0u8; FILE_BIN_HEADER_LEN];
    pkt[0] = RELAY_MSG_FILE_ACK;
    pkt[1..17].copy_from_slice(transfer_id.as_bytes());
    pkt[17..25].copy_from_slice(&committed_offset.to_be_bytes());
    pkt
}

fn handle_incoming_file_ack(file_acks: &Arc<Mutex<HashMap<Uuid, u64>>>, packet: &[u8]) {
    if packet.len() < FILE_BIN_HEADER_LEN || packet[0] != RELAY_MSG_FILE_ACK {
        return;
    }
    let Ok(id_bytes) = <[u8; 16]>::try_from(&packet[1..17]) else {
        return;
    };
    let Ok(off_bytes) = <[u8; 8]>::try_from(&packet[17..25]) else {
        return;
    };
    let transfer_id = Uuid::from_bytes(id_bytes);
    let offset = u64::from_be_bytes(off_bytes);
    if let Ok(mut map) = file_acks.lock() {
        let entry = map.entry(transfer_id).or_insert(0);
        if offset > *entry {
            *entry = offset;
        }
    }
}

fn resolve_target_path(
    app: &AppHandle,
    file_name: &str,
    is_clip_file: bool,
) -> Result<PathBuf, String> {
    let safe_rel = sanitize_relative_path(file_name).map_err(|e| e.to_string())?;
    let base_dir = if is_clip_file {
        app.path()
            .app_cache_dir()
            .or_else(|_| app.path().app_data_dir())
            .or_else(|_| app.path().download_dir())
            .map_err(|e| format!("no se pudo resolver carpeta caché de portapapeles: {e}"))?
            .join("clipboard_cache")
    } else {
        app.path()
            .desktop_dir()
            .or_else(|_| app.path().download_dir())
            .or_else(|_| app.path().app_data_dir())
            .map_err(|e| {
                format!("no se pudo resolver carpeta destino (Escritorio/Descargas): {e}")
            })?
    };
    Ok(base_dir.join(safe_rel))
}

async fn handle_incoming_file_bin_chunk(
    app: &AppHandle,
    relay: &RelayClient,
    pending: &mut HashMap<Uuid, PendingFile>,
    packet: &[u8],
) {
    if packet.len() < FILE_BIN_HEADER_LEN || packet[0] != RELAY_MSG_FILE_BIN_CHUNK {
        return;
    }
    let Ok(id_bytes) = <[u8; 16]>::try_from(&packet[1..17]) else {
        return;
    };
    let transfer_id = Uuid::from_bytes(id_bytes);
    let Ok(off_bytes) = <[u8; 8]>::try_from(&packet[17..25]) else {
        return;
    };
    let offset = u64::from_be_bytes(off_bytes);
    let data = &packet[FILE_BIN_HEADER_LEN..];

    let mut ack_to_send: Option<u64> = None;
    if let Some(entry) = pending.get_mut(&transfer_id) {
        if let Ok(progress) = entry.receiver.push_chunk(offset, data) {
            entry.chunks_since_ack += 1;
            let committed = entry.receiver.committed_bytes();
            if entry.chunks_since_ack >= 8 || committed >= entry.receiver.expected_bytes {
                entry.chunks_since_ack = 0;
                ack_to_send = Some(committed);
            }
            if entry.last_emit.elapsed() >= Duration::from_millis(120)
                || committed >= entry.receiver.expected_bytes
            {
                entry.last_emit = std::time::Instant::now();
                let _ = app.emit(
                    "file-transfer-progress",
                    FileTransferProgressEvent {
                        transfer_id: transfer_id.to_string(),
                        file_name: entry.display_name.clone(),
                        direction: "receive".to_string(),
                        bytes_transferred: progress.bytes_transferred,
                        total_bytes: progress.total_bytes,
                        percent: progress.percent,
                        status: "in_progress".to_string(),
                        detail: None,
                    },
                );
            }
        }
    }

    if let Some(committed) = ack_to_send {
        let ack = encode_file_ack_packet(transfer_id, committed);
        let _ = relay.send_opaque(&ack).await;
    }
}

async fn handle_incoming_file_msg(
    app: &AppHandle,
    relay: &RelayClient,
    pending: &mut HashMap<Uuid, PendingFile>,
    msg: FileTransferMessage,
    last_clip_hash: &Arc<Mutex<String>>,
) {
    match msg {
        FileTransferMessage::Offer {
            transfer_id,
            relative_path,
            total_bytes,
            sha256_hex: expected_hash,
            ..
        } => {
            // Si ya existe (reintento de Offer), solo reenviar ACK con el offset actual.
            if let Some(existing) = pending.get(&transfer_id) {
                let ack = encode_file_ack_packet(transfer_id, existing.receiver.committed_bytes());
                let _ = relay.send_opaque(&ack).await;
                return;
            }

            let is_clip_file = relative_path.starts_with(CLIPBOARD_FILE_PREFIX);
            let display_name = relative_path
                .strip_prefix(CLIPBOARD_FILE_PREFIX)
                .unwrap_or(&relative_path)
                .to_string();

            let target_path = match resolve_target_path(app, &display_name, is_clip_file) {
                Ok(p) => p,
                Err(err) => {
                    tracing::warn!(error = %err, "ruta inválida para archivo entrante");
                    return;
                }
            };
            let receiver = match DiskTransferReceiver::create(
                transfer_id,
                total_bytes,
                expected_hash,
                target_path,
            ) {
                Ok(r) => r,
                Err(err) => {
                    tracing::warn!(error = %err, "no se pudo crear archivo receptor en disco");
                    return;
                }
            };

            pending.insert(
                transfer_id,
                PendingFile {
                    display_name: display_name.clone(),
                    is_clip_file,
                    receiver,
                    chunks_since_ack: 0,
                    last_emit: std::time::Instant::now(),
                },
            );
            let ack = encode_file_ack_packet(transfer_id, 0);
            let _ = relay.send_opaque(&ack).await;

            let _ = app.emit(
                "file-transfer-progress",
                FileTransferProgressEvent {
                    transfer_id: transfer_id.to_string(),
                    file_name: display_name,
                    direction: "receive".to_string(),
                    bytes_transferred: 0,
                    total_bytes,
                    percent: 0.0,
                    status: "in_progress".to_string(),
                    detail: None,
                },
            );
        }
        FileTransferMessage::Chunk {
            transfer_id,
            offset,
            data,
        } => {
            if let Some(entry) = pending.get_mut(&transfer_id) {
                if let Ok(progress) = entry.receiver.push_chunk(offset, &data) {
                    let _ = app.emit(
                        "file-transfer-progress",
                        FileTransferProgressEvent {
                            transfer_id: transfer_id.to_string(),
                            file_name: entry.display_name.clone(),
                            direction: "receive".to_string(),
                            bytes_transferred: progress.bytes_transferred,
                            total_bytes: progress.total_bytes,
                            percent: progress.percent,
                            status: "in_progress".to_string(),
                            detail: None,
                        },
                    );
                }
            }
        }
        FileTransferMessage::Complete { transfer_id, .. } => {
            // Si aún faltan bytes por pérdida de paquetes, responder con el offset exacto para que el emisor retransmita.
            if let Some(entry) = pending.get(&transfer_id) {
                let committed = entry.receiver.committed_bytes();
                if committed < entry.receiver.expected_bytes {
                    let ack = encode_file_ack_packet(transfer_id, committed);
                    let _ = relay.send_opaque(&ack).await;
                    return;
                }
            }

            if let Some(entry) = pending.remove(&transfer_id) {
                let total = entry.receiver.expected_bytes;
                let is_clip_file = entry.is_clip_file;
                let real_name = entry.display_name;

                let save_result = entry
                    .receiver
                    .finalize_and_verify()
                    .map_err(|e| e.to_string());
                let ack = encode_file_ack_packet(transfer_id, u64::MAX);
                let _ = relay.send_opaque(&ack).await;

                match save_result {
                    Ok(saved_path) => {
                        if is_clip_file {
                            // Registrar en el portapapeles nativo de Windows (`CF_HDROP`) para pegar con Ctrl+V
                            // directamente en cualquier carpeta o Escritorio.
                            let path_hash = sha256_hex(
                                format!("file:{}", saved_path.to_string_lossy()).as_bytes(),
                            );
                            if let Ok(mut g) = last_clip_hash.lock() {
                                *g = path_hash;
                            }
                            let p_clone = saved_path.clone();
                            tokio::task::spawn_blocking(move || {
                                if let Err(err) = set_clipboard_files(&[p_clone]) {
                                    tracing::warn!(error = %err, "no se pudo escribir archivo en portapapeles CF_HDROP");
                                }
                            });
                        }
                        let _ = app.emit(
                            "file-transfer-progress",
                            FileTransferProgressEvent {
                                transfer_id: transfer_id.to_string(),
                                file_name: real_name,
                                direction: "receive".to_string(),
                                bytes_transferred: total,
                                total_bytes: total,
                                percent: 100.0,
                                status: "completed".to_string(),
                                detail: Some(if is_clip_file {
                                    "Listo para pegar (Ctrl+V)".to_string()
                                } else {
                                    saved_path.display().to_string()
                                }),
                            },
                        );
                    }
                    Err(err) => {
                        let _ = app.emit(
                            "file-transfer-progress",
                            FileTransferProgressEvent {
                                transfer_id: transfer_id.to_string(),
                                file_name: real_name,
                                direction: "receive".to_string(),
                                bytes_transferred: 0,
                                total_bytes: total,
                                percent: 0.0,
                                status: "error".to_string(),
                                detail: Some(err),
                            },
                        );
                    }
                }
            } else {
                // Reintento de Complete después de haber finalizado: reconfirmar ACK final.
                let ack = encode_file_ack_packet(transfer_id, u64::MAX);
                let _ = relay.send_opaque(&ack).await;
            }
        }
        FileTransferMessage::Cancel {
            transfer_id,
            reason,
        } => {
            if let Some(entry) = pending.remove(&transfer_id) {
                let _ = app.emit(
                    "file-transfer-progress",
                    FileTransferProgressEvent {
                        transfer_id: transfer_id.to_string(),
                        file_name: entry.display_name,
                        direction: "receive".to_string(),
                        bytes_transferred: 0,
                        total_bytes: entry.receiver.expected_bytes,
                        percent: 0.0,
                        status: "error".to_string(),
                        detail: Some(reason),
                    },
                );
            }
        }
        FileTransferMessage::ResumeRequest { .. } => {}
    }
}

enum LocalClipboardItem {
    Text(String),
    Files(Vec<PathBuf>),
}

fn spawn_clipboard_watcher(
    app: AppHandle,
    relay: Arc<RelayClient>,
    stop_flag: Arc<AtomicBool>,
    clipboard_enabled: Arc<AtomicBool>,
    last_hash: Arc<Mutex<String>>,
    file_acks: Arc<Mutex<HashMap<Uuid, u64>>>,
) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<LocalClipboardItem>();

    // Hilo bloqueante dedicado que vigila tanto texto (`arboard`) como archivos (`CF_HDROP` en Windows)
    // usando `GetClipboardSequenceNumber()` para no competir por `OpenClipboard` con otras apps.
    let stop_thread = stop_flag.clone();
    let enabled_thread = clipboard_enabled.clone();
    let hash_thread = last_hash.clone();
    std::thread::spawn(move || {
        let mut last_seq = get_clipboard_sequence_number();
        let initial_files = get_clipboard_files();
        if !initial_files.is_empty() {
            let joined = initial_files
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("|");
            if let Ok(mut g) = hash_thread.lock() {
                *g = sha256_hex(format!("file:{joined}").as_bytes());
            }
        } else if let Ok(mut cb) = arboard::Clipboard::new() {
            if let Ok(initial) = cb.get_text() {
                if let Ok(mut g) = hash_thread.lock() {
                    *g = sha256_hex(initial.as_bytes());
                }
            }
        }

        while !stop_thread.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(220));
            if !enabled_thread.load(Ordering::SeqCst) {
                continue;
            }
            let seq = get_clipboard_sequence_number();
            if seq != 0 && seq == last_seq {
                continue;
            }
            last_seq = seq;

            // 1. Verificar primero si el usuario copió archivo(s) en el Explorador de Windows (`CF_HDROP`).
            let files: Vec<PathBuf> = get_clipboard_files()
                .into_iter()
                .filter(|p| {
                    // Nunca reenviar un archivo recién recibido desde clipboard_cache (evitar eco).
                    !p.to_string_lossy().contains("clipboard_cache")
                })
                .collect();
            if !files.is_empty() {
                let joined = files
                    .iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join("|");
                let h = sha256_hex(format!("file:{joined}").as_bytes());
                let changed = if let Ok(mut g) = hash_thread.lock() {
                    if *g != h {
                        *g = h;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if changed && tx.send(LocalClipboardItem::Files(files)).is_err() {
                    break;
                }
                continue;
            }

            // 2. Si no hay archivos, leer texto con reintento breve.
            for _ in 0..3 {
                if let Ok(mut cb) = arboard::Clipboard::new() {
                    if let Ok(text) = cb.get_text() {
                        if !text.is_empty() && text.len() <= 500_000 {
                            let h = sha256_hex(text.as_bytes());
                            let changed = if let Ok(mut g) = hash_thread.lock() {
                                if *g != h {
                                    *g = h;
                                    true
                                } else {
                                    false
                                }
                            } else {
                                false
                            };
                            if changed && tx.send(LocalClipboardItem::Text(text)).is_err() {
                                return;
                            }
                        }
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    });

    tokio::spawn(async move {
        while let Some(item) = rx.recv().await {
            if stop_flag.load(Ordering::SeqCst) {
                break;
            }
            match item {
                LocalClipboardItem::Text(text) => {
                    if let Err(err) = send_clipboard_via_relay(&relay, text).await {
                        tracing::warn!(error = %err, "error enviando texto de portapapeles");
                    }
                }
                LocalClipboardItem::Files(paths) => {
                    // Sin límite de tamaño: streaming directo desde disco con ventanas y ACK confiable.
                    for path in paths.into_iter().take(20) {
                        let Ok(meta) = std::fs::metadata(&path) else {
                            continue;
                        };
                        if !meta.is_file() {
                            continue;
                        }
                        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                            continue;
                        };
                        let clip_name = format!("{CLIPBOARD_FILE_PREFIX}{name}");
                        if let Err(err) = send_file_path_via_relay(
                            &app,
                            &relay,
                            &file_acks,
                            &path,
                            Some(clip_name),
                        )
                        .await
                        {
                            tracing::warn!(error = %err, "error enviando archivo de portapapeles");
                        }
                    }
                }
            }
        }
    });
}

fn apply_remote_clipboard(
    app: &AppHandle,
    clipboard_enabled: &AtomicBool,
    last_hash: &Arc<Mutex<String>>,
    clip: ClipboardTextPayload,
) {
    if !clipboard_enabled.load(Ordering::SeqCst) {
        return;
    }
    let h = sha256_hex(clip.text.as_bytes());
    if let Ok(mut g) = last_hash.lock() {
        *g = h;
    }
    let text_for_os = clip.text.clone();
    tokio::task::spawn_blocking(move || {
        for _ in 0..5 {
            if let Ok(mut cb) = arboard::Clipboard::new() {
                if cb.set_text(text_for_os.clone()).is_ok() {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    });
    let _ = app.emit("remote-clipboard", clip);
}

/// Conecta al Relay ciego UDP e inicia el bucle de **Host** o **Controlador**.
pub async fn start_relay_session(
    app: AppHandle,
    session_id: Uuid,
    relay_addr_str: String,
    compact_ticket: String,
    role: PeerRole,
) -> Result<ActiveSession, String> {
    let resolved: Vec<SocketAddr> = tokio::net::lookup_host(&relay_addr_str)
        .await
        .map_err(|e| format!("no se pudo resolver relay '{relay_addr_str}': {e}"))?
        .collect();
    let relay_addr: SocketAddr = resolved
        .iter()
        .copied()
        .find(|a| a.is_ipv4())
        .or_else(|| resolved.first().copied())
        .ok_or_else(|| format!("dirección de relay vacía para '{relay_addr_str}'"))?;

    let relay = Arc::new(
        RelayClient::connect(
            relay_addr,
            session_id,
            &compact_ticket,
            Duration::from_secs(5),
        )
        .await
        .map_err(|e| e.to_string())?,
    );

    let stop_flag = Arc::new(AtomicBool::new(false));
    let clipboard_enabled = Arc::new(AtomicBool::new(true));
    let last_clip_hash = Arc::new(Mutex::new(String::new()));
    let pending_tiles = Arc::new(Mutex::new(TileFrameBuffer::default()));
    let video_stats = Arc::new(Mutex::new(VideoStats::default()));
    let file_acks = Arc::new(Mutex::new(HashMap::<Uuid, u64>::new()));

    let session_id_str = session_id.to_string();
    let _ = app.emit(
        "session-status",
        SessionStatusEvent {
            session_id: Some(session_id_str.clone()),
            state: "active".to_string(),
            role: Some(role),
            relay_addr: Some(relay_addr.to_string()),
            detail: None,
        },
    );

    spawn_clipboard_watcher(
        app.clone(),
        relay.clone(),
        stop_flag.clone(),
        clipboard_enabled.clone(),
        last_clip_hash.clone(),
        file_acks.clone(),
    );

    match role {
        PeerRole::Host => {
            spawn_host_loops(
                app,
                session_id_str.clone(),
                relay.clone(),
                stop_flag.clone(),
                clipboard_enabled.clone(),
                last_clip_hash,
                file_acks.clone(),
            );
        }
        PeerRole::Controller => {
            spawn_controller_loop(
                app,
                session_id_str.clone(),
                relay.clone(),
                stop_flag.clone(),
                clipboard_enabled.clone(),
                last_clip_hash,
                pending_tiles.clone(),
                video_stats.clone(),
                file_acks.clone(),
            );
        }
    }

    Ok(ActiveSession {
        session_id: session_id_str,
        stop_flag,
        relay,
        role,
        clipboard_enabled,
        pending_tiles,
        video_stats,
        file_acks,
    })
}

async fn send_monitor_list(relay: &RelayClient) -> Vec<MonitorInfo> {
    let monitors: Vec<MonitorInfo> = tokio::task::spawn_blocking(|| {
        WindowsDxgiCapture::new()
            .list_monitors()
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default();
    if let Ok(packet) = encode_tagged_json(RELAY_MSG_MONITOR_LIST, &monitors) {
        let _ = relay.send_opaque(&packet).await;
    }
    monitors
}

#[allow(clippy::too_many_arguments)]
fn spawn_host_loops(
    app: AppHandle,
    session_id: String,
    relay: Arc<RelayClient>,
    stop_flag: Arc<AtomicBool>,
    clipboard_enabled: Arc<AtomicBool>,
    last_clip_hash: Arc<Mutex<String>>,
    file_acks: Arc<Mutex<HashMap<Uuid, u64>>>,
) {
    let settings = Arc::new(Mutex::new(HostStreamSettings::default()));
    let monitors_cache = Arc::new(Mutex::new(Vec::<MonitorInfo>::new()));
    let keyframe_requested = Arc::new(AtomicBool::new(true));
    let force_immediate_full = Arc::new(AtomicBool::new(true));

    // Enviar lista inicial de monitores al controlador (y repetir a los 800 ms por si aún estaba montando).
    let relay_mon = relay.clone();
    let cache_init = monitors_cache.clone();
    let stop_mon = stop_flag.clone();
    tokio::spawn(async move {
        let list = send_monitor_list(&relay_mon).await;
        if let Ok(mut g) = cache_init.lock() {
            *g = list;
        }
        tokio::time::sleep(Duration::from_millis(800)).await;
        if !stop_mon.load(Ordering::SeqCst) {
            let list = send_monitor_list(&relay_mon).await;
            if let Ok(mut g) = cache_init.lock() {
                *g = list;
            }
        }
    });

    // Tarea de captura y codificación Dirty-Tile JPEG (`160×160`) fuera del runtime async.
    // Solo se codifican y transmiten los bloques que cambiaron (3-15 KB por frame típico),
    // manteniendo el canal de ratón y teclado en una tarea totalmente independiente.
    let relay_tx = relay.clone();
    let stop_tx = stop_flag.clone();
    let settings_tx = settings.clone();
    let kf_tx = keyframe_requested.clone();
    let force_full_tx = force_immediate_full.clone();
    let sid_tx = session_id.clone();
    tokio::spawn(async move {
        let mut capture = WindowsDxgiCapture::new();
        let mut agent_cap = crate::system_agent::SystemAgentClient::new();
        let mut tile_encoder = TileEncoder::new();
        let mut tile_seq: u32 = 1;
        let mut frame_id: u32 = 0;
        let mut uac_active_notified = false;
        let mut consecutive_capture_errs: u32 = 0;
        let mut last_full_frame_at: Option<std::time::Instant> = None;

        while !stop_tx.load(Ordering::SeqCst) {
            let tick_start = std::time::Instant::now();
            let current = settings_tx.lock().map(|g| g.clone()).unwrap_or_default();
            let target_fps = current.fps.clamp(5, 60);
            let immediate = force_full_tx.swap(false, Ordering::SeqCst);
            let requested = kf_tx.swap(false, Ordering::SeqCst);
            let cooldown_ok = last_full_frame_at
                .map(|t| t.elapsed() >= Duration::from_millis(1200))
                .unwrap_or(true);
            let want_full = immediate || (requested && cooldown_ok);
            if want_full {
                last_full_frame_at = Some(std::time::Instant::now());
            }

            let work = tokio::task::spawn_blocking(move || {
                let _ = capture.select_monitor(current.selected_monitor);
                let frame_attempt = match capture.capture_frame() {
                    Ok(raw) => Ok(raw),
                    Err(local_err) => {
                        // Si el escritorio local está bloqueado por UAC / Winlogon, usar el agente SYSTEM.
                        if let Some(raw) = agent_cap.capture_frame(current.selected_monitor) {
                            Ok(raw)
                        } else {
                            Err(local_err)
                        }
                    }
                };
                let res = frame_attempt.map(|raw| {
                    tile_encoder.encode_dirty_tiles(
                        &raw,
                        current.max_width,
                        current.jpeg_quality,
                        want_full,
                    )
                });
                (capture, agent_cap, tile_encoder, res)
            })
            .await;

            let Ok((cap_back, agent_back, enc_back, frame_res)) = work else {
                break;
            };
            capture = cap_back;
            agent_cap = agent_back;
            tile_encoder = enc_back;

            match frame_res {
                Ok(Ok(tiles)) => {
                    if uac_active_notified || consecutive_capture_errs > 0 {
                        consecutive_capture_errs = 0;
                        if uac_active_notified {
                            uac_active_notified = false;
                            let _ = send_control_via_relay(
                                &relay_tx,
                                &SessionControlCommand::UacStatus { active: false },
                            )
                            .await;
                        }
                        tile_encoder.reset();
                        force_full_tx.store(true, Ordering::SeqCst);
                    }
                    let mut sent_dgrams: usize = 0;
                    'tiles_loop: for tile_pkt in &tiles {
                        let seq = tile_seq;
                        tile_seq = tile_seq.wrapping_add(1);
                        let dgrams = split_tile_packet_for_udp(tile_pkt, seq);
                        for dgram in &dgrams {
                            if let Err(err) = relay_tx.send_opaque(dgram).await {
                                tracing::warn!(error = %err, "error al enviar tile JPEG por relay");
                                break 'tiles_loop;
                            }
                            sent_dgrams += 1;
                            // Evitar `sleep(1ms)` repetido en Windows (el timer default duerme ~15.6 ms
                            // por llamada y provocaba barridos de >200 ms por frame). Ceder el executor
                            // mantiene el ratón/teclado fluido y solo pausar 1 vez cada 72 datagramas en
                            // ráfagas masivas (>120 datagramas).
                            if sent_dgrams % 72 == 0 && tiles.len() > 60 {
                                tokio::time::sleep(Duration::from_millis(1)).await;
                            } else if sent_dgrams % 16 == 0 {
                                tokio::task::yield_now().await;
                            }
                        }
                    }
                    if !tiles.is_empty() {
                        frame_id = frame_id.wrapping_add(1);
                        if frame_id == 0 {
                            frame_id = 1;
                        }
                        let mut done_pkt = [0u8; 5];
                        done_pkt[0] = RELAY_MSG_VIDEO_FRAME_DONE;
                        done_pkt[1..5].copy_from_slice(&frame_id.to_be_bytes());
                        let _ = relay_tx.send_opaque(&done_pkt).await;
                        if tiles.len() > 6 {
                            tokio::task::yield_now().await;
                            let _ = relay_tx.send_opaque(&done_pkt).await;
                        }
                    }
                }
                Ok(Err(err)) => {
                    tracing::warn!(error = %err, "error al codificar tiles JPEG");
                }
                Err(err) => {
                    // En Windows, al aparecer UAC o cambiar al escritorio seguro (Winlogon),
                    // BitBlt falla temporalmente. No cerrar la sesión: avisar al controlador y
                    // reintentar hasta recuperar el escritorio automáticamente.
                    consecutive_capture_errs = consecutive_capture_errs.saturating_add(1);
                    if consecutive_capture_errs == 2 && !uac_active_notified {
                        uac_active_notified = true;
                        tracing::info!(
                            error = %err,
                            session_id = %sid_tx,
                            "escritorio seguro/UAC detectado; pausando captura hasta recuperar acceso"
                        );
                        let _ = send_control_via_relay(
                            &relay_tx,
                            &SessionControlCommand::UacStatus { active: true },
                        )
                        .await;
                    }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    continue;
                }
            }

            let target_interval = Duration::from_millis((1000u64 / u64::from(target_fps)).max(10));
            let elapsed = tick_start.elapsed();
            if let Some(remaining) = target_interval.checked_sub(elapsed) {
                tokio::time::sleep(remaining).await;
            }
        }
    });

    // Tarea de recepción independiente: entrada (`SendInput`), control de calidad/monitor/IDR, portapapeles, chat y archivos.
    let stop_rx = stop_flag;
    let app_rx = app;
    let relay_rx = relay;
    tokio::spawn(async move {
        let mut input = WindowsSendInput::new();
        let mut agent_input = crate::system_agent::SystemAgentClient::new();
        let mut use_agent_input = crate::system_agent::SystemAgentClient::ping();
        let mut last_agent_check = std::time::Instant::now();
        let mut pending_files: HashMap<Uuid, PendingFile> = HashMap::new();
        while !stop_rx.load(Ordering::SeqCst) {
            match relay_rx.recv_opaque(Duration::from_millis(500)).await {
                Ok(packet) => {
                    if packet.len() <= 1 {
                        continue;
                    }
                    match packet[0] {
                        RELAY_MSG_INPUT_EVENT => {
                            if let Ok(mut event) =
                                serde_json::from_slice::<InputEvent>(&packet[1..])
                            {
                                match event {
                                    InputEvent::MouseMove {
                                        ref mut x,
                                        ref mut y,
                                        monitor_id,
                                    } => {
                                        if let Ok(cache) = monitors_cache.lock() {
                                            if let Some(m) =
                                                cache.iter().find(|m| m.id == monitor_id)
                                            {
                                                *x += m.offset_x;
                                                *y += m.offset_y;
                                            }
                                        }
                                    }
                                    InputEvent::MouseButton {
                                        x: Some(ref mut x),
                                        y: Some(ref mut y),
                                        monitor_id: Some(monitor_id),
                                        ..
                                    } => {
                                        if let Ok(cache) = monitors_cache.lock() {
                                            if let Some(m) =
                                                cache.iter().find(|m| m.id == monitor_id)
                                            {
                                                *x += m.offset_x;
                                                *y += m.offset_y;
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                                if !use_agent_input
                                    && last_agent_check.elapsed() >= Duration::from_secs(5)
                                {
                                    last_agent_check = std::time::Instant::now();
                                    use_agent_input =
                                        crate::system_agent::SystemAgentClient::ping();
                                }
                                let injected_by_agent =
                                    use_agent_input && agent_input.inject_input(&event);
                                if use_agent_input && !injected_by_agent {
                                    use_agent_input = false;
                                    last_agent_check = std::time::Instant::now();
                                }
                                if !injected_by_agent {
                                    if let Err(err) = input.inject(&event) {
                                        tracing::warn!(error = %err, "error al inyectar evento SendInput");
                                    }
                                }
                            }
                        }
                        RELAY_MSG_SESSION_CONTROL => {
                            if let Ok(cmd) =
                                serde_json::from_slice::<SessionControlCommand>(&packet[1..])
                            {
                                match cmd {
                                    SessionControlCommand::SelectMonitor { monitor_id } => {
                                        if let Ok(mut g) = settings.lock() {
                                            g.selected_monitor = monitor_id;
                                        }
                                        force_immediate_full.store(true, Ordering::SeqCst);
                                    }
                                    SessionControlCommand::SetQuality {
                                        max_width,
                                        jpeg_quality,
                                        fps,
                                    } => {
                                        let new_w = max_width.clamp(0, 3840);
                                        let new_q = jpeg_quality.clamp(35, 92);
                                        let new_fps = fps.clamp(5, 60);
                                        let mut visual_changed = false;
                                        if let Ok(mut g) = settings.lock() {
                                            if g.max_width != new_w
                                                || g.jpeg_quality.abs_diff(new_q) >= 6
                                            {
                                                visual_changed = true;
                                            }
                                            g.max_width = new_w;
                                            g.jpeg_quality = new_q;
                                            g.fps = new_fps;
                                        }
                                        if visual_changed {
                                            force_immediate_full.store(true, Ordering::SeqCst);
                                        }
                                    }
                                    SessionControlCommand::RequestMonitors => {
                                        let list = send_monitor_list(&relay_rx).await;
                                        if let Ok(mut g) = monitors_cache.lock() {
                                            *g = list;
                                        }
                                    }
                                    SessionControlCommand::RequestKeyframe
                                    | SessionControlCommand::SetVideoCodec { .. } => {
                                        keyframe_requested.store(true, Ordering::SeqCst);
                                    }
                                    SessionControlCommand::UacStatus { .. } => {}
                                }
                            }
                        }
                        RELAY_MSG_CLIPBOARD_TEXT => {
                            if let Ok(clip) =
                                serde_json::from_slice::<ClipboardTextPayload>(&packet[1..])
                            {
                                apply_remote_clipboard(
                                    &app_rx,
                                    &clipboard_enabled,
                                    &last_clip_hash,
                                    clip,
                                );
                            }
                        }
                        RELAY_MSG_CHAT => {
                            if let Ok(chat) = serde_json::from_slice::<ChatMessage>(&packet[1..]) {
                                let _ = app_rx.emit("remote-chat", chat);
                            }
                        }
                        RELAY_MSG_FILE_MSG => {
                            if let Ok(msg) =
                                serde_json::from_slice::<FileTransferMessage>(&packet[1..])
                            {
                                handle_incoming_file_msg(
                                    &app_rx,
                                    &relay_rx,
                                    &mut pending_files,
                                    msg,
                                    &last_clip_hash,
                                )
                                .await;
                            }
                        }
                        RELAY_MSG_FILE_BIN_CHUNK => {
                            handle_incoming_file_bin_chunk(
                                &app_rx,
                                &relay_rx,
                                &mut pending_files,
                                &packet,
                            )
                            .await;
                        }
                        RELAY_MSG_FILE_ACK => {
                            handle_incoming_file_ack(&file_acks, &packet);
                        }
                        RELAY_MSG_SESSION_BYE => {
                            stop_rx.store(true, Ordering::SeqCst);
                            {
                                let state = app_rx.state::<crate::AppState>();
                                let mut guard = state.sessions.lock().await;
                                guard.remove(&session_id);
                                drop(guard);
                                if let Ok(mut f) = state.focused_session_id.lock() {
                                    if f.as_deref() == Some(session_id.as_str()) {
                                        *f = None;
                                    }
                                };
                            }
                            let _ = app_rx.emit(
                                "session-status",
                                SessionStatusEvent {
                                    session_id: Some(session_id.clone()),
                                    state: "remote_disconnected".to_string(),
                                    role: Some(PeerRole::Host),
                                    relay_addr: None,
                                    detail: Some(
                                        "El cliente remoto se desconectó y finalizó la sesión."
                                            .to_string(),
                                    ),
                                },
                            );
                            break;
                        }
                        _ => {}
                    }
                }
                Err(xisdesk_network::NetworkError::Timeout) => {}
                Err(err) => {
                    tracing::warn!(error = %err, "error recibiendo desde relay");
                }
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn spawn_controller_loop(
    app: AppHandle,
    session_id: String,
    relay: Arc<RelayClient>,
    stop_flag: Arc<AtomicBool>,
    clipboard_enabled: Arc<AtomicBool>,
    last_clip_hash: Arc<Mutex<String>>,
    pending_tiles: Arc<Mutex<TileFrameBuffer>>,
    video_stats: Arc<Mutex<VideoStats>>,
    file_acks: Arc<Mutex<HashMap<Uuid, u64>>>,
) {
    tokio::spawn(async move {
        let mut pending_files: HashMap<Uuid, PendingFile> = HashMap::new();
        let mut jpeg_reassembler = VideoFrameReassembler::new();
        let mut tile_reassembler = TileChunkReassembler::new();
        let got_first_frame = Arc::new(AtomicBool::new(false));

        if let Ok(req) = encode_tagged_json(
            RELAY_MSG_SESSION_CONTROL,
            &SessionControlCommand::RequestMonitors,
        ) {
            let _ = relay.send_opaque(&req).await;
        }
        if let Ok(kf) = encode_tagged_json(
            RELAY_MSG_SESSION_CONTROL,
            &SessionControlCommand::RequestKeyframe,
        ) {
            let _ = relay.send_opaque(&kf).await;
        }

        // Reintentar solicitud inicial cada 1.2 s hasta recibir la primera imagen (evita deadlocks
        // en WAN si el anfitrión tarda más en registrarse en el Relay que el controlador).
        let relay_kf_warmup = relay.clone();
        let stop_kf_warmup = stop_flag.clone();
        let got_frame_warmup = got_first_frame.clone();
        tokio::spawn(async move {
            for attempt in 0..12u8 {
                let wait_ms = if attempt == 0 { 800 } else { 1600 };
                tokio::time::sleep(Duration::from_millis(wait_ms)).await;
                if stop_kf_warmup.load(Ordering::SeqCst) || got_frame_warmup.load(Ordering::SeqCst)
                {
                    return;
                }
                if let Ok(req) = encode_tagged_json(
                    RELAY_MSG_SESSION_CONTROL,
                    &SessionControlCommand::RequestMonitors,
                ) {
                    let _ = relay_kf_warmup.send_opaque(&req).await;
                }
                if let Ok(kf) = encode_tagged_json(
                    RELAY_MSG_SESSION_CONTROL,
                    &SessionControlCommand::RequestKeyframe,
                ) {
                    let _ = relay_kf_warmup.send_opaque(&kf).await;
                }
            }
        });

        while !stop_flag.load(Ordering::SeqCst) {
            match relay.recv_opaque(Duration::from_millis(250)).await {
                Ok(packet) => {
                    if packet.is_empty() {
                        continue;
                    }
                    match packet[0] {
                        RELAY_MSG_VIDEO_TILE | RELAY_MSG_VIDEO_TILE_CHUNK => {
                            let maybe_tile = if packet[0] == RELAY_MSG_VIDEO_TILE {
                                unpack_tile_packet(&packet)
                            } else {
                                tile_reassembler.push_chunk(&packet)
                            };
                            if let Some(tile) = maybe_tile {
                                got_first_frame.store(true, Ordering::SeqCst);
                                if let Ok(mut st) = video_stats.lock() {
                                    st.chunks_rx += 1;
                                    st.frames_completed += 1;
                                    st.frames_decoded += 1;
                                    st.last_res =
                                        format!("{}x{} Tiles", tile.canvas_w, tile.canvas_h);
                                }
                                if let Ok(mut q) = pending_tiles.lock() {
                                    q.push_tile(tile);
                                }
                            }
                        }
                        RELAY_MSG_VIDEO_FRAME_DONE => {
                            let fid = if packet.len() >= 5 {
                                u32::from_be_bytes([packet[1], packet[2], packet[3], packet[4]])
                            } else {
                                0
                            };
                            if let Ok(mut q) = pending_tiles.lock() {
                                q.commit_frame_id(fid);
                            }
                        }
                        RELAY_MSG_VIDEO_CHUNK => {
                            if let Some((width, height, jpeg_bytes)) =
                                jpeg_reassembler.push_chunk(&packet)
                            {
                                got_first_frame.store(true, Ordering::SeqCst);
                                let jpeg_base64 = BASE64_STANDARD.encode(jpeg_bytes);
                                let _ = app.emit(
                                    "remote-frame",
                                    RemoteFrameEvent {
                                        jpeg_base64,
                                        width,
                                        height,
                                    },
                                );
                            }
                        }
                        RELAY_MSG_VIDEO_JPEG => {
                            if let Ok((width, height, jpeg_bytes)) =
                                unpack_relay_video_packet(&packet)
                            {
                                let jpeg_base64 = BASE64_STANDARD.encode(jpeg_bytes);
                                let _ = app.emit(
                                    "remote-frame",
                                    RemoteFrameEvent {
                                        jpeg_base64,
                                        width,
                                        height,
                                    },
                                );
                            }
                        }
                        RELAY_MSG_MONITOR_LIST => {
                            if let Ok(monitors) =
                                serde_json::from_slice::<Vec<MonitorInfo>>(&packet[1..])
                            {
                                let _ = app.emit("remote-monitors", monitors);
                            }
                        }
                        RELAY_MSG_SESSION_CONTROL => {
                            if let Ok(SessionControlCommand::UacStatus { active }) =
                                serde_json::from_slice::<SessionControlCommand>(&packet[1..])
                            {
                                let _ = app.emit(
                                    "session-status",
                                    SessionStatusEvent {
                                        session_id: Some(session_id.clone()),
                                        state: if active {
                                            "uac_active".to_string()
                                        } else {
                                            "uac_cleared".to_string()
                                        },
                                        role: Some(PeerRole::Controller),
                                        relay_addr: None,
                                        detail: if active {
                                            Some(
                                                "El equipo remoto muestra un diálogo protegido de Windows (UAC)."
                                                    .to_string(),
                                            )
                                        } else {
                                            None
                                        },
                                    },
                                );
                            }
                        }
                        RELAY_MSG_CLIPBOARD_TEXT => {
                            if let Ok(clip) =
                                serde_json::from_slice::<ClipboardTextPayload>(&packet[1..])
                            {
                                apply_remote_clipboard(
                                    &app,
                                    &clipboard_enabled,
                                    &last_clip_hash,
                                    clip,
                                );
                            }
                        }
                        RELAY_MSG_CHAT => {
                            if let Ok(chat) = serde_json::from_slice::<ChatMessage>(&packet[1..]) {
                                let _ = app.emit("remote-chat", chat);
                            }
                        }
                        RELAY_MSG_FILE_MSG => {
                            if let Ok(msg) =
                                serde_json::from_slice::<FileTransferMessage>(&packet[1..])
                            {
                                handle_incoming_file_msg(
                                    &app,
                                    &relay,
                                    &mut pending_files,
                                    msg,
                                    &last_clip_hash,
                                )
                                .await;
                            }
                        }
                        RELAY_MSG_FILE_BIN_CHUNK => {
                            handle_incoming_file_bin_chunk(
                                &app,
                                &relay,
                                &mut pending_files,
                                &packet,
                            )
                            .await;
                        }
                        RELAY_MSG_FILE_ACK => {
                            handle_incoming_file_ack(&file_acks, &packet);
                        }
                        RELAY_MSG_SESSION_BYE => {
                            stop_flag.store(true, Ordering::SeqCst);
                            {
                                let state = app.state::<crate::AppState>();
                                let mut guard = state.sessions.lock().await;
                                guard.remove(&session_id);
                                drop(guard);
                                if let Ok(mut f) = state.focused_session_id.lock() {
                                    if f.as_deref() == Some(session_id.as_str()) {
                                        *f = None;
                                    }
                                };
                            }
                            let _ = app.emit(
                                "session-status",
                                SessionStatusEvent {
                                    session_id: Some(session_id.clone()),
                                    state: "remote_disconnected".to_string(),
                                    role: Some(PeerRole::Controller),
                                    relay_addr: None,
                                    detail: Some(
                                        "El equipo anfitrión finalizó la sesión.".to_string(),
                                    ),
                                },
                            );
                            break;
                        }
                        _ => {}
                    }
                }
                Err(xisdesk_network::NetworkError::Timeout) => {}
                Err(err) => {
                    tracing::warn!(error = %err, "error recibiendo desde relay");
                }
            }
        }
    });
}

/// Avisa explícitamente al par remoto que la sesión fue finalizada.
pub async fn send_bye_via_relay(relay: &RelayClient) {
    let _ = relay.send_opaque(&[RELAY_MSG_SESSION_BYE, 1]).await;
}

/// Envía un `InputEvent` del controlador al host remoto por el Relay ciego.
pub async fn send_input_via_relay(relay: &RelayClient, event: &InputEvent) -> Result<(), String> {
    let packet = encode_tagged_json(RELAY_MSG_INPUT_EVENT, event)?;
    relay.send_opaque(&packet).await.map_err(|e| e.to_string())
}

/// Envía un comando de control en vivo (`SelectMonitor`, `SetQuality`, `RequestMonitors`).
pub async fn send_control_via_relay(
    relay: &RelayClient,
    cmd: &SessionControlCommand,
) -> Result<(), String> {
    let packet = encode_tagged_json(RELAY_MSG_SESSION_CONTROL, cmd)?;
    relay.send_opaque(&packet).await.map_err(|e| e.to_string())
}

/// Envía texto de portapapeles al par remoto.
pub async fn send_clipboard_via_relay(relay: &RelayClient, text: String) -> Result<(), String> {
    let packet = encode_tagged_json(RELAY_MSG_CLIPBOARD_TEXT, &ClipboardTextPayload { text })?;
    relay.send_opaque(&packet).await.map_err(|e| e.to_string())
}

/// Envía un mensaje de chat al par remoto y devuelve la estructura para mostrarla localmente.
pub async fn send_chat_via_relay(
    relay: &RelayClient,
    sender_device_id: String,
    sender_name: String,
    text: String,
) -> Result<ChatMessage, String> {
    let msg = ChatMessage {
        id: Uuid::now_v7(),
        sender_device_id,
        sender_name,
        text,
        timestamp_unix: Utc::now().timestamp(),
    };
    let packet = encode_tagged_json(RELAY_MSG_CHAT, &msg)?;
    relay
        .send_opaque(&packet)
        .await
        .map_err(|e| e.to_string())?;
    Ok(msg)
}

fn current_file_ack(file_acks: &Arc<Mutex<HashMap<Uuid, u64>>>, transfer_id: Uuid) -> Option<u64> {
    file_acks
        .lock()
        .ok()
        .and_then(|m| m.get(&transfer_id).copied())
}

/// Envía un archivo desde disco en streaming (sin límite de tamaño, < 2 MiB RAM) con ventanas y ACK confiable.
pub async fn send_file_path_via_relay(
    app: &AppHandle,
    relay: &RelayClient,
    file_acks: &Arc<Mutex<HashMap<Uuid, u64>>>,
    path: &std::path::Path,
    override_name: Option<String>,
) -> Result<String, String> {
    use std::io::{Read, Seek, SeekFrom};

    let raw_name = match override_name {
        Some(n) => n,
        None => path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| "nombre de archivo inválido".to_string())?
            .to_string(),
    };
    let safe_name = sanitize_relative_path(&raw_name)
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .to_string();
    let display_name = safe_name
        .strip_prefix(CLIPBOARD_FILE_PREFIX)
        .unwrap_or(&safe_name)
        .to_string();

    let meta = std::fs::metadata(path).map_err(|e| format!("no se pudo leer archivo: {e}"))?;
    let total_bytes = meta.len();

    let path_for_hash = path.to_path_buf();
    let hash = tokio::task::spawn_blocking(move || sha256_file_hex(&path_for_hash))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("error calculando SHA-256: {e}"))?;

    let transfer_id = Uuid::now_v7();
    let offer = FileTransferMessage::Offer {
        transfer_id,
        relative_path: safe_name.clone(),
        total_bytes,
        sha256_hex: hash.clone(),
        is_sensitive: false,
    };
    let offer_pkt = encode_tagged_json(RELAY_MSG_FILE_MSG, &offer)?;

    // Enviar Offer con reintentos hasta recibir el primer ACK (0) del receptor.
    let mut offer_acked = false;
    for _ in 0..8 {
        relay
            .send_opaque(&offer_pkt)
            .await
            .map_err(|e| e.to_string())?;
        for _ in 0..15 {
            if current_file_ack(file_acks, transfer_id).is_some() {
                offer_acked = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        if offer_acked {
            break;
        }
    }
    if !offer_acked {
        return Err("el equipo remoto no respondió al inicio de transferencia".to_string());
    }

    let mut file =
        std::fs::File::open(path).map_err(|e| format!("no se pudo abrir archivo: {e}"))?;
    let mut buf = vec![0u8; UDP_FILE_CHUNK_SIZE];
    let id_bytes = transfer_id.as_bytes();
    let mut offset: u64 = 0;
    let mut last_emit = std::time::Instant::now();
    let mut stalls: u32 = 0;

    while offset < total_bytes {
        let mut window_end = offset;
        for chunk_idx in 0..FILE_WINDOW_CHUNKS {
            if window_end >= total_bytes {
                break;
            }
            file.seek(SeekFrom::Start(window_end))
                .map_err(|e| format!("error seek archivo: {e}"))?;
            let n = file
                .read(&mut buf)
                .map_err(|e| format!("error leyendo archivo: {e}"))?;
            if n == 0 {
                break;
            }
            let mut packet = Vec::with_capacity(FILE_BIN_HEADER_LEN + n);
            packet.push(RELAY_MSG_FILE_BIN_CHUNK);
            packet.extend_from_slice(id_bytes);
            packet.extend_from_slice(&window_end.to_be_bytes());
            packet.extend_from_slice(&buf[..n]);

            relay
                .send_opaque(&packet)
                .await
                .map_err(|e| e.to_string())?;
            window_end += n as u64;

            if chunk_idx % 4 == 3 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }

        // Esperar ACK del receptor hasta cubrir window_end (máx 220 ms por ventana).
        let wait_start = std::time::Instant::now();
        let mut acked = current_file_ack(file_acks, transfer_id).unwrap_or(0);
        while acked < window_end && wait_start.elapsed() < Duration::from_millis(220) {
            tokio::time::sleep(Duration::from_millis(8)).await;
            acked = current_file_ack(file_acks, transfer_id).unwrap_or(0);
        }

        if acked > offset {
            offset = acked.min(total_bytes);
            stalls = 0;
        } else {
            stalls += 1;
            if stalls > 30 {
                return Err("transferencia interrumpida por pérdida de conexión".to_string());
            }
        }

        if last_emit.elapsed() >= Duration::from_millis(120) || offset >= total_bytes {
            last_emit = std::time::Instant::now();
            let percent = if total_bytes == 0 {
                100.0
            } else {
                ((offset as f64 / total_bytes as f64) * 100.0) as f32
            };
            let _ = app.emit(
                "file-transfer-progress",
                FileTransferProgressEvent {
                    transfer_id: transfer_id.to_string(),
                    file_name: display_name.clone(),
                    direction: "send".to_string(),
                    bytes_transferred: offset,
                    total_bytes,
                    percent,
                    status: "in_progress".to_string(),
                    detail: None,
                },
            );
        }
    }

    let complete = FileTransferMessage::Complete {
        transfer_id,
        verified_sha256_hex: hash,
    };
    let complete_pkt = encode_tagged_json(RELAY_MSG_FILE_MSG, &complete)?;
    for _ in 0..8 {
        relay
            .send_opaque(&complete_pkt)
            .await
            .map_err(|e| e.to_string())?;
        for _ in 0..15 {
            if current_file_ack(file_acks, transfer_id) == Some(u64::MAX) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        if current_file_ack(file_acks, transfer_id) == Some(u64::MAX) {
            break;
        }
    }

    if let Ok(mut map) = file_acks.lock() {
        map.remove(&transfer_id);
    }

    let _ = app.emit(
        "file-transfer-progress",
        FileTransferProgressEvent {
            transfer_id: transfer_id.to_string(),
            file_name: display_name,
            direction: "send".to_string(),
            bytes_transferred: total_bytes,
            total_bytes,
            percent: 100.0,
            status: "completed".to_string(),
            detail: None,
        },
    );

    Ok(transfer_id.to_string())
}

/// Envía un archivo desde ruta local por streaming confiable sin límite de tamaño.
pub async fn send_file_via_relay(
    app: &AppHandle,
    relay: &RelayClient,
    file_acks: &Arc<Mutex<HashMap<Uuid, u64>>>,
    file_path: &str,
) -> Result<String, String> {
    let path = PathBuf::from(file_path);
    send_file_path_via_relay(app, relay, file_acks, &path, None).await
}

/// Envía un archivo desde bytes en memoria (útil para arrastrar y soltar desde el navegador).
pub async fn send_file_bytes_via_relay(
    app: &AppHandle,
    relay: &RelayClient,
    file_acks: &Arc<Mutex<HashMap<Uuid, u64>>>,
    file_name: String,
    data: Vec<u8>,
) -> Result<String, String> {
    // Guardar brevemente en caché temporal para reutilizar exactamente el mismo canal streaming confiable.
    let tmp_dir = app
        .path()
        .app_cache_dir()
        .or_else(|_| app.path().app_data_dir())
        .map_err(|e| e.to_string())?
        .join("send_tmp");
    std::fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;
    let tmp_path = tmp_dir.join(format!("{}.bin", Uuid::now_v7()));
    std::fs::write(&tmp_path, &data).map_err(|e| e.to_string())?;
    let res = send_file_path_via_relay(app, relay, file_acks, &tmp_path, Some(file_name)).await;
    let _ = std::fs::remove_file(&tmp_path);
    res
}
