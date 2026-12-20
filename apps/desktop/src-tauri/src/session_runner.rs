//! Bucle en vivo de Host (captura + SendInput) y Controlador (recepción de frames + envío de entrada)
//! sobre el Relay ciego UDP de XisDesk.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use uuid::Uuid;
use xisdesk_capture::{
    encode_raw_frame_to_jpeg, pack_relay_video_packet, unpack_relay_video_packet, CaptureBackend,
    RELAY_MSG_INPUT_EVENT, RELAY_MSG_VIDEO_JPEG,
};
use xisdesk_input::{InputBackend, InputEvent};
use xisdesk_network::RelayClient;
use xisdesk_platform_windows::{WindowsDxgiCapture, WindowsSendInput};
use xisdesk_protocol::PeerRole;

const DEFAULT_MAX_JPEG_WIDTH: u32 = 960;
const DEFAULT_JPEG_QUALITY: u8 = 55;
const HOST_CAPTURE_INTERVAL_MS: u64 = 100; // ~10 FPS iniciales estables en LAN/Wi-Fi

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

/// Controla el ciclo de vida de la sesión activa en segundo plano.
pub struct ActiveSession {
    pub stop_flag: Arc<AtomicBool>,
    pub relay: Arc<RelayClient>,
    pub role: PeerRole,
}

impl ActiveSession {
    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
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
    let _ = app.emit(
        "session-status",
        SessionStatusEvent {
            state: "active".to_string(),
            role: Some(role),
            relay_addr: Some(relay_addr.to_string()),
            detail: None,
        },
    );

    match role {
        PeerRole::Host => {
            spawn_host_loops(app, relay.clone(), stop_flag.clone());
        }
        PeerRole::Controller => {
            spawn_controller_loop(app, relay.clone(), stop_flag.clone());
        }
    }

    Ok(ActiveSession {
        stop_flag,
        relay,
        role,
    })
}

fn spawn_host_loops(app: AppHandle, relay: Arc<RelayClient>, stop_flag: Arc<AtomicBool>) {
    // Tarea de captura y envío de frames JPEG al controlador.
    let relay_tx = relay.clone();
    let stop_tx = stop_flag.clone();
    let app_tx = app.clone();
    tokio::spawn(async move {
        let mut capture = WindowsDxgiCapture::new();
        while !stop_tx.load(Ordering::SeqCst) {
            let captured = tokio::task::spawn_blocking(move || {
                let res = capture.capture_frame();
                (capture, res)
            })
            .await;

            let Ok((cap_back, frame_res)) = captured else {
                break;
            };
            capture = cap_back;

            match frame_res {
                Ok(raw) => {
                    let orig_w = raw.width;
                    let orig_h = raw.height;
                    match encode_raw_frame_to_jpeg(
                        &raw,
                        DEFAULT_MAX_JPEG_WIDTH,
                        DEFAULT_JPEG_QUALITY,
                    ) {
                        Ok(jpeg) => {
                            let packet = pack_relay_video_packet(orig_w, orig_h, &jpeg);
                            if let Err(err) = relay_tx.send_opaque(&packet).await {
                                tracing::warn!(error = %err, "error al enviar frame por relay");
                            }
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "error al codificar frame JPEG");
                        }
                    }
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

            tokio::time::sleep(Duration::from_millis(HOST_CAPTURE_INTERVAL_MS)).await;
        }
    });

    // Tarea de recepción de eventos de entrada (mouse/teclado) -> SendInput.
    let stop_rx = stop_flag;
    tokio::spawn(async move {
        let mut input = WindowsSendInput::new();
        while !stop_rx.load(Ordering::SeqCst) {
            match relay.recv_opaque(Duration::from_millis(500)).await {
                Ok(packet) => {
                    if packet.len() > 1 && packet[0] == RELAY_MSG_INPUT_EVENT {
                        if let Ok(event) = serde_json::from_slice::<InputEvent>(&packet[1..]) {
                            if let Err(err) = input.inject(&event) {
                                tracing::warn!(error = %err, "error al inyectar evento SendInput");
                            }
                        }
                    }
                }
                Err(xisdesk_network::NetworkError::Timeout) => {}
                Err(err) => {
                    tracing::warn!(error = %err, "error recibiendo entrada desde relay");
                }
            }
        }
    });
}

fn spawn_controller_loop(app: AppHandle, relay: Arc<RelayClient>, stop_flag: Arc<AtomicBool>) {
    tokio::spawn(async move {
        while !stop_flag.load(Ordering::SeqCst) {
            match relay.recv_opaque(Duration::from_millis(500)).await {
                Ok(packet) => {
                    if !packet.is_empty() && packet[0] == RELAY_MSG_VIDEO_JPEG {
                        if let Ok((width, height, jpeg_bytes)) = unpack_relay_video_packet(&packet)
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
                }
                Err(xisdesk_network::NetworkError::Timeout) => {}
                Err(err) => {
                    tracing::warn!(error = %err, "error recibiendo frame desde relay");
                }
            }
        }
    });
}

/// Envía un `InputEvent` del controlador al host remoto por el Relay ciego.
pub async fn send_input_via_relay(relay: &RelayClient, event: &InputEvent) -> Result<(), String> {
    let json = serde_json::to_vec(event).map_err(|e| e.to_string())?;
    let mut packet = Vec::with_capacity(1 + json.len());
    packet.push(RELAY_MSG_INPUT_EVENT);
    packet.extend_from_slice(&json);
    relay.send_opaque(&packet).await.map_err(|e| e.to_string())
}
