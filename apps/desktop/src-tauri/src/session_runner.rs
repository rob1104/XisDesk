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
    unpack_relay_video_packet, unpack_tile_packet, CaptureBackend, MonitorInfo,
    SessionControlCommand, TileEncoder, TilePacket, VideoFrameReassembler, RELAY_MSG_CHAT,
    RELAY_MSG_CLIPBOARD_TEXT, RELAY_MSG_FILE_BIN_CHUNK, RELAY_MSG_FILE_MSG, RELAY_MSG_INPUT_EVENT,
    RELAY_MSG_MONITOR_LIST, RELAY_MSG_SESSION_BYE, RELAY_MSG_SESSION_CONTROL,
    RELAY_MSG_VIDEO_CHUNK, RELAY_MSG_VIDEO_JPEG, RELAY_MSG_VIDEO_TILE,
};
use xisdesk_file_transfer::{sanitize_relative_path, FileTransferMessage, TransferReceiver};
use xisdesk_input::{InputBackend, InputEvent};
use xisdesk_network::RelayClient;
use xisdesk_platform_windows::{
    get_clipboard_files, get_clipboard_sequence_number, set_clipboard_files, WindowsDxgiCapture,
    WindowsSendInput,
};
use xisdesk_protocol::{ChatMessage, PeerRole};
use xisdesk_security::sha256_hex;

const DEFAULT_MAX_JPEG_WIDTH: u32 = 0; // 0 = resolución nativa completa
const DEFAULT_JPEG_QUALITY: u8 = 85;
const DEFAULT_FPS: u8 = 30;
const UDP_FILE_CHUNK_SIZE: usize = 48_000; // Binario crudo sin expansión JSON
const FILE_BIN_HEADER_LEN: usize = 25; // [tag:1][transfer_id:16][offset:8]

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
    relative_path: String,
    receiver: TransferReceiver,
}

/// Controla el ciclo de vida de la sesión activa en segundo plano.
pub struct ActiveSession {
    pub stop_flag: Arc<AtomicBool>,
    pub relay: Arc<RelayClient>,
    pub role: PeerRole,
    pub clipboard_enabled: Arc<AtomicBool>,
    pub pending_tiles: Arc<Mutex<Vec<TilePacket>>>,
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

const CLIPBOARD_FILE_PREFIX: &str = "__clip__/";
const MAX_CLIPBOARD_FILE_BYTES: u64 = 100 * 1024 * 1024; // 100 MiB por archivo copiado

fn save_clipboard_cached_file(
    app: &AppHandle,
    file_name: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    let safe_rel = sanitize_relative_path(file_name).map_err(|e| e.to_string())?;
    let base_dir = app
        .path()
        .app_cache_dir()
        .or_else(|_| app.path().app_data_dir())
        .or_else(|_| app.path().download_dir())
        .map_err(|e| format!("no se pudo resolver carpeta caché de portapapeles: {e}"))?
        .join("clipboard_cache");
    let target = base_dir.join(safe_rel);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&target, bytes).map_err(|e| e.to_string())?;
    Ok(target)
}

fn handle_incoming_file_msg(
    app: &AppHandle,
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
            let receiver = TransferReceiver::new(transfer_id, total_bytes, expected_hash);
            pending.insert(
                transfer_id,
                PendingFile {
                    relative_path: relative_path.clone(),
                    receiver,
                },
            );
            let display_name = relative_path
                .strip_prefix(CLIPBOARD_FILE_PREFIX)
                .unwrap_or(&relative_path)
                .to_string();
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
                    let display_name = entry
                        .relative_path
                        .strip_prefix(CLIPBOARD_FILE_PREFIX)
                        .unwrap_or(&entry.relative_path)
                        .to_string();
                    let _ = app.emit(
                        "file-transfer-progress",
                        FileTransferProgressEvent {
                            transfer_id: transfer_id.to_string(),
                            file_name: display_name,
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
                let is_clip_file = entry.relative_path.starts_with(CLIPBOARD_FILE_PREFIX);
                let real_name = entry
                    .relative_path
                    .strip_prefix(CLIPBOARD_FILE_PREFIX)
                    .unwrap_or(&entry.relative_path)
                    .to_string();

                let save_result = entry
                    .receiver
                    .finalize_and_verify()
                    .map_err(|e| e.to_string())
                    .and_then(|bytes| {
                        if is_clip_file {
                            save_clipboard_cached_file(app, &real_name, &bytes)
                        } else {
                            save_received_file(app, &real_name, &bytes)
                        }
                    });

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
            let files = get_clipboard_files();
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
                    for path in paths.into_iter().take(10) {
                        let Ok(meta) = std::fs::metadata(&path) else {
                            continue;
                        };
                        if !meta.is_file() || meta.len() > MAX_CLIPBOARD_FILE_BYTES {
                            continue;
                        }
                        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                            continue;
                        };
                        let Ok(bytes) = std::fs::read(&path) else {
                            continue;
                        };
                        let clip_name = format!("{CLIPBOARD_FILE_PREFIX}{name}");
                        if let Err(err) =
                            send_file_bytes_via_relay(&app, &relay, clip_name, bytes).await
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
    let pending_tiles = Arc::new(Mutex::new(Vec::<TilePacket>::new()));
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
        app.clone(),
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
                pending_tiles.clone(),
                video_stats.clone(),
            );
        }
    }

    Ok(ActiveSession {
        stop_flag,
        relay,
        role,
        clipboard_enabled,
        pending_tiles,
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

    // Enviar lista inicial de monitores al controlador (y repetir a los 600 ms por si aún estaba montando).
    let relay_mon = relay.clone();
    let cache_init = monitors_cache.clone();
    let stop_mon = stop_flag.clone();
    tokio::spawn(async move {
        let list = send_monitor_list(&relay_mon).await;
        if let Ok(mut g) = cache_init.lock() {
            *g = list;
        }
        tokio::time::sleep(Duration::from_millis(600)).await;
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
    let app_tx = app.clone();
    let settings_tx = settings.clone();
    let kf_tx = keyframe_requested.clone();
    tokio::spawn(async move {
        let mut capture = WindowsDxgiCapture::new();
        let mut tile_encoder = TileEncoder::new();

        while !stop_tx.load(Ordering::SeqCst) {
            let tick_start = std::time::Instant::now();
            let current = settings_tx.lock().map(|g| g.clone()).unwrap_or_default();
            let target_fps = current.fps.clamp(5, 60);
            let want_full = kf_tx.swap(false, Ordering::SeqCst);

            let work = tokio::task::spawn_blocking(move || {
                let _ = capture.select_monitor(current.selected_monitor);
                let res = capture.capture_frame().map(|raw| {
                    tile_encoder.encode_dirty_tiles(
                        &raw,
                        current.max_width,
                        current.jpeg_quality,
                        want_full,
                    )
                });
                (capture, tile_encoder, res)
            })
            .await;

            let Ok((cap_back, enc_back, frame_res)) = work else {
                break;
            };
            capture = cap_back;
            tile_encoder = enc_back;

            match frame_res {
                Ok(Ok(tiles)) => {
                    for (idx, tile_pkt) in tiles.iter().enumerate() {
                        if let Err(err) = relay_tx.send_opaque(tile_pkt).await {
                            tracing::warn!(error = %err, "error al enviar tile JPEG por relay");
                            break;
                        }
                        if idx % 8 == 7 {
                            tokio::task::yield_now().await;
                        }
                    }
                }
                Ok(Err(err)) => {
                    tracing::warn!(error = %err, "error al codificar tiles JPEG");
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

            let target_interval =
                Duration::from_millis((1000u64 / u64::from(target_fps)).max(10));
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
                                    SessionControlCommand::RequestKeyframe
                                    | SessionControlCommand::SetVideoCodec { .. } => {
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
                                handle_incoming_file_msg(
                                    &app_rx,
                                    &mut pending_files,
                                    msg,
                                    &last_clip_hash,
                                );
                            }
                        }
                        RELAY_MSG_FILE_BIN_CHUNK => {
                            handle_incoming_file_bin_chunk(&app_rx, &mut pending_files, &packet);
                        }
                        RELAY_MSG_SESSION_BYE => {
                            stop_rx.store(true, Ordering::SeqCst);
                            let _ = app_rx.emit(
                                "session-status",
                                SessionStatusEvent {
                                    state: "remote_disconnected".to_string(),
                                    role: Some(PeerRole::Host),
                                    relay_addr: None,
                                    detail: Some("El técnico cerró la sesión remota.".to_string()),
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

fn spawn_controller_loop(
    app: AppHandle,
    relay: Arc<RelayClient>,
    stop_flag: Arc<AtomicBool>,
    clipboard_enabled: Arc<AtomicBool>,
    last_clip_hash: Arc<Mutex<String>>,
    pending_tiles: Arc<Mutex<Vec<TilePacket>>>,
    video_stats: Arc<Mutex<VideoStats>>,
) {
    tokio::spawn(async move {
        let mut pending_files: HashMap<Uuid, PendingFile> = HashMap::new();
        let mut jpeg_reassembler = VideoFrameReassembler::new();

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
        });

        while !stop_flag.load(Ordering::SeqCst) {
            match relay.recv_opaque(Duration::from_millis(250)).await {
                Ok(packet) => {
                    if packet.is_empty() {
                        continue;
                    }
                    match packet[0] {
                        RELAY_MSG_VIDEO_TILE => {
                            if let Some(tile) = unpack_tile_packet(&packet) {
                                if let Ok(mut st) = video_stats.lock() {
                                    st.chunks_rx += 1;
                                    st.frames_completed += 1;
                                    st.frames_decoded += 1;
                                    st.last_res = format!("{}x{} Tiles", tile.canvas_w, tile.canvas_h);
                                }
                                if let Ok(mut q) = pending_tiles.lock() {
                                    // Si cambió la resolución (ej. cambio de monitor), descartar tiles previos.
                                    if let Some(first) = q.first() {
                                        if first.canvas_w != tile.canvas_w
                                            || first.canvas_h != tile.canvas_h
                                        {
                                            q.clear();
                                        }
                                    }
                                    // Deduplicar por (x, y) para que nunca se acumulen tiles obsoletos.
                                    if let Some(existing) =
                                        q.iter_mut().find(|t| t.x == tile.x && t.y == tile.y)
                                    {
                                        *existing = tile;
                                    } else {
                                        q.push(tile);
                                    }
                                }
                            }
                        }
                        RELAY_MSG_VIDEO_CHUNK => {
                            if let Some((width, height, jpeg_bytes)) =
                                jpeg_reassembler.push_chunk(&packet)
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
                                    &mut pending_files,
                                    msg,
                                    &last_clip_hash,
                                );
                            }
                        }
                        RELAY_MSG_FILE_BIN_CHUNK => {
                            handle_incoming_file_bin_chunk(&app, &mut pending_files, &packet);
                        }
                        RELAY_MSG_SESSION_BYE => {
                            stop_flag.store(true, Ordering::SeqCst);
                            let _ = app.emit(
                                "session-status",
                                SessionStatusEvent {
                                    state: "remote_disconnected".to_string(),
                                    role: Some(PeerRole::Controller),
                                    relay_addr: None,
                                    detail: Some("El equipo anfitrión finalizó la sesión.".to_string()),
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
