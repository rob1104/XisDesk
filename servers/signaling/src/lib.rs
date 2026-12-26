//! Servidor de presencia y señalización WebSocket de XisDesk (`servers/signaling`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, RwLock};
use uuid::Uuid;
use xisdesk_protocol::{CandidateInfo, PeerRole, SignalingMessage, PROTOCOL_MAJOR};
use xisdesk_security::{DeviceKeypair, ReplayGuard, SignedTicket};

const RELAY_TICKET_TTL_SECS: i64 = 60;
const MAX_CLOCK_SKEW_SECS: i64 = 60;

type Tx = mpsc::UnboundedSender<SignalingMessage>;

struct PeerEntry {
    conn_id: u64,
    tx: Tx,
}

#[derive(Debug, Deserialize)]
struct PresenceCheckRequest {
    device_ids: Vec<String>,
}

#[derive(Debug, Serialize)]
struct PresenceCheckResponse {
    online: HashMap<String, bool>,
}

struct PendingSession {
    controller_device_id: String,
    host_device_id: String,
    controller_candidates: Vec<CandidateInfo>,
}

pub struct SignalingState {
    peers: RwLock<HashMap<String, PeerEntry>>,
    next_conn_id: AtomicU64,
    pending: RwLock<HashMap<Uuid, PendingSession>>,
    replay_guard: RwLock<ReplayGuard>,
    ticket_issuer: DeviceKeypair,
    relay_addr: String,
}

impl SignalingState {
    pub fn new(ticket_issuer: DeviceKeypair, relay_addr: String) -> Arc<Self> {
        Arc::new(Self {
            peers: RwLock::new(HashMap::new()),
            next_conn_id: AtomicU64::new(1),
            pending: RwLock::new(HashMap::new()),
            replay_guard: RwLock::new(ReplayGuard::new(MAX_CLOCK_SKEW_SECS)),
            ticket_issuer,
            relay_addr,
        })
    }

    pub fn next_conn_id(&self) -> u64 {
        self.next_conn_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn issuer_pubkey_hex(&self) -> String {
        self.ticket_issuer.public_key_hex()
    }
}

pub fn build_router(state: Arc<SignalingState>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/presence/check", post(check_presence))
        .route("/ws", get(ws_handler))
        .with_state(state)
}

async fn check_presence(
    State(state): State<Arc<SignalingState>>,
    Json(req): Json<PresenceCheckRequest>,
) -> impl IntoResponse {
    let peers = state.peers.read().await;
    let mut online = HashMap::with_capacity(req.device_ids.len());
    for raw in req.device_ids.into_iter().take(200) {
        let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
        let is_on = peers.contains_key(&digits) || peers.contains_key(&raw);
        online.insert(raw, is_on);
    }
    Json(PresenceCheckResponse { online })
}

async fn health(State(state): State<Arc<SignalingState>>) -> impl IntoResponse {
    let online_count = state.peers.read().await.len();
    Json(serde_json::json!({
        "status": "ok",
        "service": "xisdesk-signaling",
        "online_devices": online_count,
        "relay_addr": state.relay_addr,
        "issuer_pubkey_hex": state.issuer_pubkey_hex(),
    }))
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<SignalingState>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

async fn handle_socket(socket: WebSocket, state: Arc<SignalingState>) {
    let (mut ws_sender, mut ws_receiver) = socket.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<SignalingMessage>();

    let writer = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if let Ok(text) = serde_json::to_string(&msg) {
                if ws_sender.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
        }
    });

    let conn_id = state.next_conn_id();
    let mut current_device_id: Option<String> = None;

    while let Some(Ok(frame)) = ws_receiver.next().await {
        let Message::Text(text) = frame else {
            continue;
        };

        let Ok(msg) = serde_json::from_str::<SignalingMessage>(&text) else {
            let _ = tx.send(SignalingMessage::Error {
                code: "bad_message".to_string(),
                message: "mensaje JSON inválido".to_string(),
            });
            continue;
        };

        process_message(msg, conn_id, &tx, &mut current_device_id, &state).await;
    }

    if let Some(device_id) = current_device_id {
        let mut peers = state.peers.write().await;
        let is_current = peers
            .get(&device_id)
            .map(|entry| entry.conn_id == conn_id)
            .unwrap_or(false);
        if is_current {
            peers.remove(&device_id);
            tracing::info!(device_id = %device_id, conn_id, "dispositivo desconectado de señalización");
        } else {
            tracing::info!(
                device_id = %device_id,
                conn_id,
                "conexión anterior cerrada (dispositivo sigue en línea con nueva conexión)"
            );
        }
    }

    writer.abort();
}

async fn process_message(
    msg: SignalingMessage,
    conn_id: u64,
    tx: &Tx,
    current_device_id: &mut Option<String>,
    state: &Arc<SignalingState>,
) {
    match msg {
        SignalingMessage::PresenceRegister {
            device_id,
            protocol_major,
            ..
        } => {
            if protocol_major != PROTOCOL_MAJOR {
                let _ = tx.send(SignalingMessage::Error {
                    code: "unsupported_version".to_string(),
                    message: format!(
                        "versión mayor no soportada: {protocol_major} (esperada: {PROTOCOL_MAJOR})"
                    ),
                });
                return;
            }
            state.peers.write().await.insert(
                device_id.clone(),
                PeerEntry {
                    conn_id,
                    tx: tx.clone(),
                },
            );
            *current_device_id = Some(device_id.clone());
            tracing::info!(device_id = %device_id, conn_id, "dispositivo en línea");
            let _ = tx.send(SignalingMessage::PresenceAck {
                device_id,
                online: true,
            });
        }
        SignalingMessage::SessionRequest {
            session_id,
            target_device_id,
            controller_device_id,
            controller_pubkey_hex,
            nonce_hex,
            timestamp_unix,
            candidates,
            protocol_major,
            password,
            ..
        } => {
            if protocol_major != PROTOCOL_MAJOR {
                let _ = tx.send(SignalingMessage::SessionReject {
                    session_id,
                    reason: "versión de protocolo incompatible".to_string(),
                });
                return;
            }

            let now = Utc::now().timestamp();
            if let Err(err) =
                state
                    .replay_guard
                    .write()
                    .await
                    .check_and_record(&nonce_hex, timestamp_unix, now)
            {
                let _ = tx.send(SignalingMessage::SessionReject {
                    session_id,
                    reason: err.to_string(),
                });
                return;
            }

            let target_tx = state
                .peers
                .read()
                .await
                .get(&target_device_id)
                .map(|e| e.tx.clone());
            let Some(host_tx) = target_tx else {
                let _ = tx.send(SignalingMessage::SessionReject {
                    session_id,
                    reason: "el equipo destino no está conectado".to_string(),
                });
                return;
            };

            state.pending.write().await.insert(
                session_id,
                PendingSession {
                    controller_device_id: controller_device_id.clone(),
                    host_device_id: target_device_id,
                    controller_candidates: candidates.clone(),
                },
            );

            let _ = host_tx.send(SignalingMessage::IncomingSession {
                session_id,
                controller_device_id,
                controller_pubkey_hex,
                nonce_hex,
                timestamp_unix,
                controller_candidates: candidates,
                password,
            });
        }
        SignalingMessage::SessionAuthRequired {
            session_id,
            host_device_id,
        } => {
            let controller_id = state
                .pending
                .read()
                .await
                .get(&session_id)
                .map(|s| s.controller_device_id.clone());
            if let Some(ctrl_id) = controller_id {
                if let Some(ctrl) = state.peers.read().await.get(&ctrl_id) {
                    let _ = ctrl.tx.send(SignalingMessage::SessionAuthRequired {
                        session_id,
                        host_device_id,
                    });
                }
            }
        }
        SignalingMessage::SessionAccept {
            session_id,
            host_candidates,
            ..
        } => {
            let pending = state.pending.write().await.remove(&session_id);
            let Some(session) = pending else {
                let _ = tx.send(SignalingMessage::Error {
                    code: "session_not_found".to_string(),
                    message: "sesión pendiente no encontrada".to_string(),
                });
                return;
            };

            let controller_ticket = SignedTicket::issue(
                &state.ticket_issuer,
                session_id,
                session.controller_device_id.clone(),
                "controller".to_string(),
                RELAY_TICKET_TTL_SECS,
            )
            .and_then(|t| t.to_compact_string());

            let host_ticket = SignedTicket::issue(
                &state.ticket_issuer,
                session_id,
                session.host_device_id.clone(),
                "host".to_string(),
                RELAY_TICKET_TTL_SECS,
            )
            .and_then(|t| t.to_compact_string());

            let (Ok(ctrl_t), Ok(host_t)) = (controller_ticket, host_ticket) else {
                let _ = tx.send(SignalingMessage::Error {
                    code: "ticket_error".to_string(),
                    message: "no se pudieron emitir los tickets de relay".to_string(),
                });
                return;
            };

            let peers = state.peers.read().await;
            if let Some(ctrl) = peers.get(&session.controller_device_id) {
                let _ = ctrl.tx.send(SignalingMessage::SessionReady {
                    session_id,
                    peer_candidates: host_candidates,
                    relay_addr: state.relay_addr.clone(),
                    relay_ticket: ctrl_t,
                    role: PeerRole::Controller,
                });
            }
            if let Some(host) = peers.get(&session.host_device_id) {
                let _ = host.tx.send(SignalingMessage::SessionReady {
                    session_id,
                    peer_candidates: session.controller_candidates,
                    relay_addr: state.relay_addr.clone(),
                    relay_ticket: host_t,
                    role: PeerRole::Host,
                });
            }
        }
        SignalingMessage::SessionReject { session_id, reason } => {
            if let Some(session) = state.pending.write().await.remove(&session_id) {
                if let Some(ctrl) = state.peers.read().await.get(&session.controller_device_id) {
                    let _ = ctrl
                        .tx
                        .send(SignalingMessage::SessionReject { session_id, reason });
                }
            }
        }
        SignalingMessage::Ping { timestamp_unix } => {
            // Auto-sanar presencia si el dispositivo sigue activo y por cualquier motivo no figura en el mapa.
            if let Some(device_id) = current_device_id.as_ref() {
                let missing = !state.peers.read().await.contains_key(device_id);
                if missing {
                    state.peers.write().await.insert(
                        device_id.clone(),
                        PeerEntry {
                            conn_id,
                            tx: tx.clone(),
                        },
                    );
                }
            }
            let _ = tx.send(SignalingMessage::Pong { timestamp_unix });
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xisdesk_security::generate_nonce_hex;

    #[tokio::test]
    async fn full_signaling_pair_issues_relay_tickets() -> Result<(), Box<dyn std::error::Error>> {
        let state = SignalingState::new(DeviceKeypair::generate(), "127.0.0.1:4433".to_string());
        let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel();
        let (host_tx, mut host_rx) = mpsc::unbounded_channel();
        let mut ctrl_id = None;
        let mut host_id = None;

        process_message(
            SignalingMessage::PresenceRegister {
                device_id: "111111111".to_string(),
                public_key_hex: "aa".repeat(32),
                protocol_major: 1,
                protocol_minor: 0,
            },
            state.next_conn_id(),
            &ctrl_tx,
            &mut ctrl_id,
            &state,
        )
        .await;
        process_message(
            SignalingMessage::PresenceRegister {
                device_id: "222222222".to_string(),
                public_key_hex: "bb".repeat(32),
                protocol_major: 1,
                protocol_minor: 0,
            },
            state.next_conn_id(),
            &host_tx,
            &mut host_id,
            &state,
        )
        .await;

        let _ = ctrl_rx.recv().await;
        let _ = host_rx.recv().await;

        let session_id = Uuid::now_v7();
        process_message(
            SignalingMessage::SessionRequest {
                session_id,
                target_device_id: "222222222".to_string(),
                controller_device_id: "111111111".to_string(),
                controller_pubkey_hex: "aa".repeat(32),
                nonce_hex: generate_nonce_hex(),
                timestamp_unix: Utc::now().timestamp(),
                candidates: vec![],
                protocol_major: 1,
                protocol_minor: 0,
                password: None,
            },
            1,
            &ctrl_tx,
            &mut ctrl_id,
            &state,
        )
        .await;

        assert!(matches!(
            host_rx.recv().await,
            Some(SignalingMessage::IncomingSession { .. })
        ));

        process_message(
            SignalingMessage::SessionAccept {
                session_id,
                host_device_id: "222222222".to_string(),
                host_candidates: vec![],
            },
            2,
            &host_tx,
            &mut host_id,
            &state,
        )
        .await;

        let Some(SignalingMessage::SessionReady {
            relay_ticket,
            role: PeerRole::Controller,
            ..
        }) = ctrl_rx.recv().await
        else {
            return Err("no se recibió SessionReady para el controlador".into());
        };

        let parsed = SignedTicket::from_compact_string(&relay_ticket)?;
        parsed.verify(&state.issuer_pubkey_hex(), Utc::now().timestamp())?;
        assert!(matches!(
            host_rx.recv().await,
            Some(SignalingMessage::SessionReady {
                role: PeerRole::Host,
                ..
            })
        ));
        Ok(())
    }

    #[tokio::test]
    async fn stale_socket_and_ping_self_heal() {
        let state = SignalingState::new(DeviceKeypair::generate(), "127.0.0.1:4433".to_string());
        let (tx1, _rx1) = mpsc::unbounded_channel();
        let (tx2, mut rx2) = mpsc::unbounded_channel();
        let mut id1 = None;
        let mut id2 = None;
        let c1 = state.next_conn_id();
        let c2 = state.next_conn_id();

        process_message(
            SignalingMessage::PresenceRegister {
                device_id: "333333333".to_string(),
                public_key_hex: "cc".repeat(32),
                protocol_major: 1,
                protocol_minor: 0,
            },
            c1,
            &tx1,
            &mut id1,
            &state,
        )
        .await;
        process_message(
            SignalingMessage::PresenceRegister {
                device_id: "333333333".to_string(),
                public_key_hex: "cc".repeat(32),
                protocol_major: 1,
                protocol_minor: 0,
            },
            c2,
            &tx2,
            &mut id2,
            &state,
        )
        .await;

        // Simular cierre tardío de la conexión vieja c1: NO debe expulsar a c2.
        {
            let mut peers = state.peers.write().await;
            if peers
                .get("333333333")
                .map(|e| e.conn_id == c1)
                .unwrap_or(false)
            {
                peers.remove("333333333");
            }
        }
        assert!(state.peers.read().await.contains_key("333333333"));

        // Simular ausencia en el mapa: un Ping debe auto-sanar el registro.
        state.peers.write().await.remove("333333333");
        let _ = rx2.recv().await;
        process_message(
            SignalingMessage::Ping {
                timestamp_unix: Utc::now().timestamp(),
            },
            c2,
            &tx2,
            &mut id2,
            &state,
        )
        .await;
        assert!(state.peers.read().await.contains_key("333333333"));
        assert!(matches!(
            rx2.recv().await,
            Some(SignalingMessage::Pong { .. })
        ));
    }
}
