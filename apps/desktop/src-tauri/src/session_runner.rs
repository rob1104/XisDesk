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
use xisdesk_capture::codec::H264EncoderSettings;
use xisdesk_capture::{
    encode_raw_frame_hq_jpeg, fast_frame_hash, split_encoded_video_into_chunks,
    split_video_into_chunks, unpack_relay_video_packet, CaptureBackend, EncodedFrameReassembler,
    EncodedVideoPacket, MonitorInfo, OpenH264Decoder, OpenH264Encoder, SessionControlCommand,
    VideoFrameReassembler, CODEC_TYPE_H264, RELAY_MSG_CHAT, RELAY_MSG_CLIPBOARD_TEXT,
    RELAY_MSG_FILE_BIN_CHUNK, RELAY_MSG_FILE_MSG, RELAY_MSG_INPUT_EVENT, RELAY_MSG_MONITOR_LIST,
    RELAY_MSG_SESSION_CONTROL, RELAY_MSG_VIDEO_CHUNK, RELAY_MSG_VIDEO_ENCODED_CHUNK,
    RELAY_MSG_VIDEO_JPEG,
};
use xisdesk_file_transfer::{sanitize_relative_path, FileTransferMessage, TransferReceiver};
use xisdesk_input::{InputBackend, InputEvent};
use xisdesk_network::RelayClient;
use xisdesk_platform_windows::{WindowsDxgiCapture, WindowsSendInput};
use xisdesk_protocol::{ChatMessage, PeerRole};
use xisdesk_security::sha256_hex;

const DEFAULT_MAX_JPEG_WIDTH: u32 = 0; // 0 = resolución nativa completa
const DEFAULT_JPEG_QUALITY: u8 = 85;
const DEFAULT_FPS: u8 = 30;
const KEYFRAME_INTERVAL: Duration = Duration::from_millis(2_500);
const UDP_FILE_CHUNK_SIZE: usize = 48_000; // Binario crudo sin expansión JSON
const FILE_BIN_HEADER_LEN: usize = 25; // [tag:1][transfer_id:16][offset:8]

/// Último frame `RGBA8` decodificado en el cliente (listo para enviarse en binario al `<canvas>`).
#[derive(Debug, Clone)]
pub struct LatestRgbaFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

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
    use_jpeg_fallback: bool,
}

impl HostStreamSettings {
    fn to_h264(&self) -> H264EncoderSettings {
        // Bitrates equilibrados para escritorio H.264 (ScreenContentRealTime): texto nítido con IDRs compactos.
        let bitrate_kbps = match (self.max_width, self.jpeg_quality) {
            (0, _) => 2_800,
            (w, _) if w >= 1920 => 2_200,
            (w, _) if w >= 1440 => 1_600,
            (_, q) if q >= 75 => 1_200,
            _ => 1_000,
        };
        H264EncoderSettings {
            max_width: self.max_width,
            bitrate_kbps,
            fps: self.fps.clamp(5, 60),
        }
    }
}

impl Default for HostStreamSettings {
    fn default() -> Self {
        Self {
            selected_monitor: 0,
            max_width: DEFAULT_MAX_JPEG_WIDTH,
            jpeg_quality: DEFAULT_JPEG_QUALITY,
            fps: DEFAULT_FPS,
            // Motor principal probado (JPEG HD por chunks): arranca al instante en cualquier Windows
            // sin riesgo de bloqueos o pérdidas de IDR de OpenH264 sobre UDP.
            use_jpeg_fallback: true,
        }
    }
}

struct PendingFile {
    relative_path: String,
    receiver: TransferReceiver,
}

/// Controla el ciclo de vida de la sesión activa en segundo plano.
pub struct ActiveSession {
    pub stop_flag: Arc<AtomicBool>,
    pub relay: Arc<RelayClient>,
    pub role: PeerRole,
    pub clipboard_enabled: Arc<AtomicBool>,
    pub latest_rgba: Arc<Mutex<Option<LatestRgbaFrame>>>,
    pub video_stats: Arc<Mutex<VideoStats>>,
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

fn save_received_file(
    app: &AppHandle,
    relative_path: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    let safe_rel = sanitize_relative_path(relative_path).map_err(|e| e.to_string())?;
    // Guardar directamente en el Escritorio visible (como AnyDesk al soltar en pantalla).
    let base_dir = app
        .path()
        .desktop_dir()
        .or_else(|_| app.path().download_dir())
        .or_else(|_| app.path().app_data_dir())
        .map_err(|e| format!("no se pudo resolver carpeta destino (Escritorio/Descargas): {e}"))?;
    let target = base_dir.join(safe_rel);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&target, bytes).map_err(|e| e.to_string())?;
    Ok(target)
}

fn handle_incoming_file_bin_chunk(
    app: &AppHandle,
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

    if let Some(entry) = pending.get_mut(&transfer_id) {
        if let Ok(progress) = entry.receiver.push_chunk(offset, data) {
            let _ = app.emit(
                "file-transfer-progress",
                FileTransferProgressEvent {
                    transfer_id: transfer_id.to_string(),
                    file_name: entry.relative_path.clone(),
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

fn handle_incoming_file_msg(
    app: &AppHandle,
    pending: &mut HashMap<Uuid, PendingFile>,
    msg: FileTransferMessage,
) {
    match msg {
        FileTransferMessage::Offer {
            transfer_id,
            relative_path,
            total_bytes,
            sha256_hex: expected_hash,
            ..
        } => {
            let receiver = TransferReceiver::new(transfer_id, total_bytes, expected_hash);
            pending.insert(
                transfer_id,
                PendingFile {
                    relative_path: relative_path.clone(),
                    receiver,
                },
            );
            let _ = app.emit(
                "file-transfer-progress",
                FileTransferProgressEvent {
                    transfer_id: transfer_id.to_string(),
                    file_name: relative_path,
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
                            file_name: entry.relative_path.clone(),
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
            if let Some(entry) = pending.remove(&transfer_id) {
                let total = entry.receiver.expected_bytes;
                match entry
                    .receiver
                    .finalize_and_verify()
                    .map_err(|e| e.to_string())
                    .and_then(|bytes| save_received_file(app, &entry.relative_path, &bytes))
                {
                    Ok(saved_path) => {
                        let _ = app.emit(
                            "file-transfer-progress",
                            FileTransferProgressEvent {
                                transfer_id: transfer_id.to_string(),
                                file_name: entry.relative_path,
                                direction: "receive".to_string(),
                                bytes_transferred: total,
                                total_bytes: total,
                                percent: 100.0,
                                status: "completed".to_string(),
                                detail: Some(saved_path.display().to_string()),
                            },
                        );
                    }
                    Err(err) => {
                        let _ = app.emit(
                            "file-transfer-progress",
                            FileTransferProgressEvent {
                                transfer_id: transfer_id.to_string(),
                                file_name: entry.relative_path,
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
                        file_name: entry.relative_path,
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

fn spawn_clipboard_watcher(
    relay: Arc<RelayClient>,
    stop_flag: Arc<AtomicBool>,
    clipboard_enabled: Arc<AtomicBool>,
    last_hash: Arc<Mutex<String>>,
) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();

    // Hilo bloqueante dedicado que mantiene vivo el handle nativo de `arboard::Clipboard`.
    let stop_thread = stop_flag.clone();
    let enabled_thread = clipboard_enabled.clone();
    let hash_thread = last_hash.clone();
    std::thread::spawn(move || {
        let mut cb_opt = arboard::Clipboard::new().ok();
        if let Some(ref mut cb) = cb_opt {
            if let Ok(initial) = cb.get_text() {
                if let Ok(mut g) = hash_thread.lock() {
                    *g = sha256_hex(initial.as_bytes());
                }
            }
        }

        while !stop_thread.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(300));
            if !enabled_thread.load(Ordering::SeqCst) {
                continue;
            }
            if cb_opt.is_none() {
                cb_opt = arboard::Clipboard::new().ok();
                continue;
            }
            let Some(ref mut cb) = cb_opt else {
                continue;
            };
            match cb.get_text() {
                Ok(text) => {
                    if text.is_empty() || text.len() > 50_000 {
                        continue;
                    }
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
                    if changed && tx.send(text).is_err() {
                        break;
                    }
                }
                Err(_) => {
                    // En Windows el portapapeles puede estar ocupado brevemente por otra app.
                }
            }
        }
    });

    tokio::spawn(async move {
        while let Some(text) = rx.recv().await {
            if stop_flag.load(Ordering::SeqCst) {
                break;
            }
            if let Err(err) = send_clipboard_via_relay(&relay, text).await {
                tracing::warn!(error = %err, "error enviando portapapeles por relay");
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
        if let Ok(mut cb) = arboard::Clipboard::new() {
            let _ = cb.set_text(text_for_os);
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
    let relay_addr: SocketAddr = tokio::net::lookup_host(&relay_addr_str)
        .await
        .map_err(|e| format!("no se pudo resolver relay '{relay_addr_str}': {e}"))?
        .next()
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
    let latest_rgba = Arc::new(Mutex::new(None));
    let video_stats = Arc::new(Mutex::new(VideoStats::default()));

    let _ = app.emit(
        "session-status",
        SessionStatusEvent {
            state: "active".to_string(),
            role: Some(role),
            relay_addr: Some(relay_addr.to_string()),
            detail: None,
        },
    );

    spawn_clipboard_watcher(
        relay.clone(),
        stop_flag.clone(),
        clipboard_enabled.clone(),
        last_clip_hash.clone(),
    );

    match role {
        PeerRole::Host => {
            spawn_host_loops(
                app,
                relay.clone(),
                stop_flag.clone(),
                clipboard_enabled.clone(),
                last_clip_hash,
            );
        }
        PeerRole::Controller => {
            spawn_controller_loop(
                app,
                relay.clone(),
                stop_flag.clone(),
                clipboard_enabled.clone(),
                last_clip_hash,
                latest_rgba.clone(),
                video_stats.clone(),
            );
        }
    }

    Ok(ActiveSession {
        stop_flag,
        relay,
        role,
        clipboard_enabled,
        latest_rgba,
        video_stats,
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

fn spawn_host_loops(
    app: AppHandle,
    relay: Arc<RelayClient>,
    stop_flag: Arc<AtomicBool>,
    clipboard_enabled: Arc<AtomicBool>,
    last_clip_hash: Arc<Mutex<String>>,
) {
    let settings = Arc::new(Mutex::new(HostStreamSettings::default()));
    let monitors_cache = Arc::new(Mutex::new(Vec::<MonitorInfo>::new()));
    let keyframe_requested = Arc::new(AtomicBool::new(true));

    // Enviar lista inicial de monitores al controlador.
    let relay_mon = relay.clone();
    let cache_init = monitors_cache.clone();
    tokio::spawn(async move {
        let list = send_monitor_list(&relay_mon).await;
        if let Ok(mut g) = cache_init.lock() {
            *g = list;
        }
    });

    // Tarea de captura y codificación H.264 (OpenH264 ScreenContentRealTime) fuera del runtime async.
    // El canal de ratón y teclado corre en una tarea independiente para nunca bloquearse detrás del video.
    let relay_tx = relay.clone();
    let stop_tx = stop_flag.clone();
    let app_tx = app.clone();
    let settings_tx = settings.clone();
    let kf_tx = keyframe_requested.clone();
    tokio::spawn(async move {
        let mut capture = WindowsDxgiCapture::new();
        let mut encoder = OpenH264Encoder::new(HostStreamSettings::default().to_h264());
        let mut frame_id: u32 = 0;
        let mut last_hash: u64 = 0;
        let mut last_keyframe = std::time::Instant::now() - Duration::from_secs(10);

        enum HostEncodedOutput {
            H264 {
                hash: u64,
                is_kf: bool,
                width: u32,
                height: u32,
                timestamp_ms: u64,
                data: Vec<u8>,
            },
            Jpeg {
                hash: u64,
                width: u32,
                height: u32,
                jpeg: Vec<u8>,
            },
        }

        while !stop_tx.load(Ordering::SeqCst) {
            let tick_start = std::time::Instant::now();
            let current = settings_tx.lock().map(|g| g.clone()).unwrap_or_default();
            let target_fps = current.fps.clamp(5, 60);
            let prev_hash = last_hash;
            let refresh_interval = if current.use_jpeg_fallback {
                Duration::from_millis(900)
            } else {
                KEYFRAME_INTERVAL
            };
            let periodic_idr = last_keyframe.elapsed() >= refresh_interval;
            let want_idr = kf_tx.swap(false, Ordering::SeqCst) || periodic_idr;

            let work = tokio::task::spawn_blocking(move || {
                let _ = capture.select_monitor(current.selected_monitor);
                let res = capture.capture_frame().map(|raw| {
                    let hash = fast_frame_hash(&raw);
                    if !want_idr && hash == prev_hash {
                        return Ok(None);
                    }
                    if current.use_jpeg_fallback {
                        return encode_raw_frame_hq_jpeg(&raw, current.max_width, current.jpeg_quality)
                            .map(|jpeg| {
                                Some(HostEncodedOutput::Jpeg {
                                    hash,
                                    width: raw.width,
                                    height: raw.height,
                                    jpeg,
                                })
                            });
                    }
                    encoder.update_settings(current.to_h264());
                    match encoder.encode_frame(&raw, want_idr) {
                        Ok(encoded) => Ok(Some(HostEncodedOutput::H264 {
                            hash,
                            is_kf: encoded.header.keyframe,
                            width: encoded.header.width,
                            height: encoded.header.height,
                            timestamp_ms: encoded.header.timestamp_us / 1_000,
                            data: encoded.data,
                        })),
                        Err(err) => {
                            tracing::warn!(error = %err, "OpenH264 falló, usando respaldo JPEG HD");
                            encode_raw_frame_hq_jpeg(&raw, current.max_width, current.jpeg_quality)
                                .map(|jpeg| {
                                    Some(HostEncodedOutput::Jpeg {
                                        hash,
                                        width: raw.width,
                                        height: raw.height,
                                        jpeg,
                                    })
                                })
                        }
                    }
                });
                (capture, encoder, res)
            })
            .await;

            let Ok((cap_back, enc_back, frame_res)) = work else {
                break;
            };
            capture = cap_back;
            encoder = enc_back;

            let mut sent_keyframe = false;
            match frame_res {
                Ok(Ok(Some(HostEncodedOutput::H264 {
                    hash,
                    is_kf,
                    width,
                    height,
                    timestamp_ms,
                    data,
                }))) => {
                    if data.is_empty() {
                        continue;
                    }
                    last_hash = hash;
                    if is_kf {
                        last_keyframe = std::time::Instant::now();
                        sent_keyframe = true;
                    }
                    frame_id = frame_id.wrapping_add(1);
                    let video_pkt = EncodedVideoPacket {
                        frame_id,
                        codec_type: CODEC_TYPE_H264,
                        is_keyframe: is_kf,
                        width,
                        height,
                        timestamp_ms,
                        payload: data,
                    };
                    let chunks = split_encoded_video_into_chunks(&video_pkt);
                    if is_kf {
                        tracing::info!(
                            frame_id,
                            w = video_pkt.width,
                            h = video_pkt.height,
                            bytes = video_pkt.payload.len(),
                            chunks = chunks.len(),
                            "enviando keyframe H.264 IDR"
                        );
                    }
                    for (idx, chunk) in chunks.iter().enumerate() {
                        if let Err(err) = relay_tx.send_opaque(chunk).await {
                            tracing::warn!(error = %err, "error al enviar chunk H.264 por relay");
                            break;
                        }
                        if idx % 16 == 15 {
                            tokio::task::yield_now().await;
                        }
                    }
                }
                Ok(Ok(Some(HostEncodedOutput::Jpeg {
                    hash,
                    width,
                    height,
                    jpeg,
                }))) => {
                    last_hash = hash;
                    last_keyframe = std::time::Instant::now();
                    frame_id = frame_id.wrapping_add(1);
                    let chunks = split_video_into_chunks(frame_id, width, height, &jpeg);
                    for chunk in &chunks {
                        if let Err(err) = relay_tx.send_opaque(chunk).await {
                            tracing::warn!(error = %err, "error al enviar chunk JPEG por relay");
                            break;
                        }
                    }
                }
                Ok(Ok(None)) => {}
                Ok(Err(err)) => {
                    tracing::warn!(error = %err, "error al codificar frame de video");
                }
                Err(err) => {
                    let _ = app_tx.emit(
                        "session-status",
                        SessionStatusEvent {
                            state: "error".to_string(),
                            role: Some(PeerRole::Host),
                            relay_addr: None,
                            detail: Some(err.to_string()),
                        },
                    );
                    break;
                }
            }

            let target_interval = if sent_keyframe {
                // Dar 35 ms de respiro tras un IDR para que todos sus chunks lleguen antes del siguiente P-frame.
                Duration::from_millis((1000u64 / u64::from(target_fps)).max(35))
            } else {
                Duration::from_millis((1000u64 / u64::from(target_fps)).max(16))
            };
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
                                if let InputEvent::MouseMove {
                                    ref mut x,
                                    ref mut y,
                                    monitor_id,
                                } = event
                                {
                                    if let Ok(cache) = monitors_cache.lock() {
                                        if let Some(m) = cache.iter().find(|m| m.id == monitor_id) {
                                            *x += m.offset_x;
                                            *y += m.offset_y;
                                        }
                                    }
                                }
                                if let Err(err) = input.inject(&event) {
                                    tracing::warn!(error = %err, "error al inyectar evento SendInput");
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
                                        keyframe_requested.store(true, Ordering::SeqCst);
                                    }
                                    SessionControlCommand::SetQuality {
                                        max_width,
                                        jpeg_quality,
                                        fps,
                                    } => {
                                        if let Ok(mut g) = settings.lock() {
                                            g.max_width = max_width.clamp(0, 3840);
                                            g.jpeg_quality = jpeg_quality.clamp(35, 92);
                                            g.fps = fps.clamp(5, 60);
                                        }
                                        keyframe_requested.store(true, Ordering::SeqCst);
                                    }
                                    SessionControlCommand::RequestMonitors => {
                                        let list = send_monitor_list(&relay_rx).await;
                                        if let Ok(mut g) = monitors_cache.lock() {
                                            *g = list;
                                        }
                                        keyframe_requested.store(true, Ordering::SeqCst);
                                    }
                                    SessionControlCommand::RequestKeyframe => {
                                        keyframe_requested.store(true, Ordering::SeqCst);
                                    }
                                    SessionControlCommand::SetVideoCodec { codec } => {
                                        if let Ok(mut g) = settings.lock() {
                                            g.use_jpeg_fallback =
                                                codec.eq_ignore_ascii_case("jpeg");
                                        }
                                        keyframe_requested.store(true, Ordering::SeqCst);
                                    }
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
                                handle_incoming_file_msg(&app_rx, &mut pending_files, msg);
                            }
                        }
                        RELAY_MSG_FILE_BIN_CHUNK => {
                            handle_incoming_file_bin_chunk(&app_rx, &mut pending_files, &packet);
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

fn spawn_controller_loop(
    app: AppHandle,
    relay: Arc<RelayClient>,
    stop_flag: Arc<AtomicBool>,
    clipboard_enabled: Arc<AtomicBool>,
    last_clip_hash: Arc<Mutex<String>>,
    latest_rgba: Arc<Mutex<Option<LatestRgbaFrame>>>,
    video_stats: Arc<Mutex<VideoStats>>,
) {
    tokio::spawn(async move {
        let mut pending_files: HashMap<Uuid, PendingFile> = HashMap::new();
        let mut reassembler = EncodedFrameReassembler::new();
        let mut jpeg_reassembler = VideoFrameReassembler::new();
        // Lazy: solo se instancia OpenH264Decoder si realmente llegan paquetes H.264 (0x19).
        let mut decoder_opt: Option<OpenH264Decoder> = None;
        let mut last_kf_req = std::time::Instant::now() - Duration::from_secs(5);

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

        // Segundo intento rápido (450 ms) por si el Host terminó de registrarse en el Relay justo después.
        let relay_kf_warmup = relay.clone();
        let stop_kf_warmup = stop_flag.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(450)).await;
            if stop_kf_warmup.load(Ordering::SeqCst) {
                return;
            }
            if let Ok(kf) = encode_tagged_json(
                RELAY_MSG_SESSION_CONTROL,
                &SessionControlCommand::RequestKeyframe,
            ) {
                let _ = relay_kf_warmup.send_opaque(&kf).await;
            }
        });

        while !stop_flag.load(Ordering::SeqCst) {
            match relay.recv_opaque(Duration::from_millis(500)).await {
                Ok(packet) => {
                    if packet.is_empty() {
                        continue;
                    }
                    match packet[0] {
                        RELAY_MSG_VIDEO_ENCODED_CHUNK => {
                            let res = reassembler.push_chunk(&packet);
                            if let Ok(mut st) = video_stats.lock() {
                                st.chunks_rx += 1;
                                if res.packet_loss_detected {
                                    st.frames_lost += 1;
                                }
                                if let Some(ref p) = res.completed {
                                    st.frames_completed += 1;
                                    st.last_res = format!("{}x{}", p.width, p.height);
                                }
                            }
                            if res.packet_loss_detected
                                && last_kf_req.elapsed() >= Duration::from_millis(500)
                            {
                                last_kf_req = std::time::Instant::now();
                                if let Ok(kf) = encode_tagged_json(
                                    RELAY_MSG_SESSION_CONTROL,
                                    &SessionControlCommand::RequestKeyframe,
                                ) {
                                    let _ = relay.send_opaque(&kf).await;
                                }
                            }
                            if let Some(encoded_pkt) = res.completed {
                                if decoder_opt.is_none() {
                                    match OpenH264Decoder::new() {
                                        Ok(dec) => decoder_opt = Some(dec),
                                        Err(err) => {
                                            if let Ok(mut st) = video_stats.lock() {
                                                st.last_error = err.to_string();
                                            }
                                        }
                                    }
                                }
                                if let Some(mut decoder) = decoder_opt.take() {
                                    let is_kf = encoded_pkt.is_keyframe;
                                    let ts_us = encoded_pkt.timestamp_ms * 1_000;
                                    let payload = encoded_pkt.payload;
                                    let decoded_res = tokio::task::spawn_blocking(move || {
                                        let out = decoder.decode_to_rgba(&payload, is_kf, ts_us);
                                        (decoder, out)
                                    })
                                    .await;

                                    if let Ok((dec_back, out)) = decoded_res {
                                        let need_kf =
                                            matches!(out, Err(_)) || !dec_back.has_keyframe();
                                        match out {
                                            Ok(Some(rgba_frame)) => {
                                                if let Ok(mut st) = video_stats.lock() {
                                                    st.frames_decoded += 1;
                                                    st.last_error.clear();
                                                }
                                                if let Ok(mut g) = latest_rgba.lock() {
                                                    *g = Some(LatestRgbaFrame {
                                                        width: rgba_frame.width,
                                                        height: rgba_frame.height,
                                                        rgba: rgba_frame.data,
                                                    });
                                                }
                                            }
                                            Ok(None) => {}
                                            Err(err) => {
                                                tracing::warn!(error = %err, "error decodificando H.264, pidiendo IDR");
                                                if let Ok(mut st) = video_stats.lock() {
                                                    st.last_error = err.to_string();
                                                }
                                            }
                                        }
                                        decoder_opt = Some(dec_back);
                                        if need_kf
                                            && last_kf_req.elapsed() >= Duration::from_millis(500)
                                        {
                                            last_kf_req = std::time::Instant::now();
                                            if let Ok(kf) = encode_tagged_json(
                                                RELAY_MSG_SESSION_CONTROL,
                                                &SessionControlCommand::RequestKeyframe,
                                            ) {
                                                let _ = relay.send_opaque(&kf).await;
                                            }
                                        }
                                    } else {
                                        decoder_opt = OpenH264Decoder::new().ok();
                                    }
                                }
                            }
                        }
                        RELAY_MSG_VIDEO_CHUNK => {
                            if let Ok(mut st) = video_stats.lock() {
                                st.chunks_rx += 1;
                            }
                            if let Some((width, height, jpeg_bytes)) =
                                jpeg_reassembler.push_chunk(&packet)
                            {
                                if let Ok(mut st) = video_stats.lock() {
                                    st.frames_completed += 1;
                                    st.frames_decoded += 1;
                                    st.last_res = format!("{width}x{height} JPEG");
                                }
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
                                if let Ok(mut st) = video_stats.lock() {
                                    st.frames_completed += 1;
                                    st.frames_decoded += 1;
                                    st.last_res = format!("{width}x{height} JPEG");
                                }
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
                                handle_incoming_file_msg(&app, &mut pending_files, msg);
                            }
                        }
                        RELAY_MSG_FILE_BIN_CHUNK => {
                            handle_incoming_file_bin_chunk(&app, &mut pending_files, &packet);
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

/// Envía un archivo desde ruta local por chunks de `32 KB` con verificación SHA-256 al final.
pub async fn send_file_via_relay(
    app: &AppHandle,
    relay: &RelayClient,
    file_path: &str,
) -> Result<String, String> {
    let path = PathBuf::from(file_path);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "nombre de archivo inválido".to_string())?
        .to_string();

    let data = std::fs::read(&path).map_err(|e| format!("no se pudo leer archivo: {e}"))?;
    send_file_bytes_via_relay(app, relay, file_name, data).await
}

/// Envía un archivo desde bytes en memoria (útil para arrastrar y soltar en la pantalla remota).
pub async fn send_file_bytes_via_relay(
    app: &AppHandle,
    relay: &RelayClient,
    file_name: String,
    data: Vec<u8>,
) -> Result<String, String> {
    let safe_name = sanitize_relative_path(&file_name)
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .to_string();
    let total_bytes = data.len() as u64;
    let hash = sha256_hex(&data);
    let transfer_id = Uuid::now_v7();

    let offer = FileTransferMessage::Offer {
        transfer_id,
        relative_path: safe_name.clone(),
        total_bytes,
        sha256_hex: hash.clone(),
        is_sensitive: false,
    };
    relay
        .send_opaque(&encode_tagged_json(RELAY_MSG_FILE_MSG, &offer)?)
        .await
        .map_err(|e| e.to_string())?;

    let mut offset = 0usize;
    let id_bytes = transfer_id.as_bytes();
    while offset < data.len() {
        let end = (offset + UDP_FILE_CHUNK_SIZE).min(data.len());
        let slice = &data[offset..end];
        let mut packet = Vec::with_capacity(FILE_BIN_HEADER_LEN + slice.len());
        packet.push(RELAY_MSG_FILE_BIN_CHUNK);
        packet.extend_from_slice(id_bytes);
        packet.extend_from_slice(&(offset as u64).to_be_bytes());
        packet.extend_from_slice(slice);

        relay
            .send_opaque(&packet)
            .await
            .map_err(|e| e.to_string())?;

        offset = end;
        let percent = if total_bytes == 0 {
            100.0
        } else {
            ((offset as f64 / total_bytes as f64) * 100.0) as f32
        };
        let _ = app.emit(
            "file-transfer-progress",
            FileTransferProgressEvent {
                transfer_id: transfer_id.to_string(),
                file_name: safe_name.clone(),
                direction: "send".to_string(),
                bytes_transferred: offset as u64,
                total_bytes,
                percent,
                status: "in_progress".to_string(),
                detail: None,
            },
        );
        // Ceder turno brevemente sin dormir 15ms en Windows.
        tokio::task::yield_now().await;
    }

    let complete = FileTransferMessage::Complete {
        transfer_id,
        verified_sha256_hex: hash,
    };
    relay
        .send_opaque(&encode_tagged_json(RELAY_MSG_FILE_MSG, &complete)?)
        .await
        .map_err(|e| e.to_string())?;

    let _ = app.emit(
        "file-transfer-progress",
        FileTransferProgressEvent {
            transfer_id: transfer_id.to_string(),
            file_name: safe_name,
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
