//! Mensajes tipados de control y señalización (plano WSS/HTTPS y canal QUIC Control).

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeerRole {
    Controller,
    Host,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateInfo {
    pub addr: String,
    pub kind: String,
    pub priority: u32,
}

/// Mensajes del plano de señalización (WebSocket TLS 1.3 entre cliente y `servers/signaling`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SignalingMessage {
    /// Registro de presencia de un dispositivo al abrir el WebSocket.
    PresenceRegister {
        device_id: String,
        public_key_hex: String,
        protocol_major: u8,
        protocol_minor: u8,
    },
    /// Confirmación de registro de presencia por el servidor.
    PresenceAck {
        device_id: String,
        online: bool,
    },
    /// Solicitud de sesión remota enviada por el controlador.
    SessionRequest {
        session_id: Uuid,
        target_device_id: String,
        controller_device_id: String,
        controller_pubkey_hex: String,
        nonce_hex: String,
        timestamp_unix: i64,
        candidates: Vec<CandidateInfo>,
        protocol_major: u8,
        protocol_minor: u8,
        #[serde(default)]
        password: Option<String>,
    },
    /// Notificación de sesión entrante enviada por el servidor al host.
    IncomingSession {
        session_id: Uuid,
        controller_device_id: String,
        controller_pubkey_hex: String,
        nonce_hex: String,
        timestamp_unix: i64,
        controller_candidates: Vec<CandidateInfo>,
        #[serde(default)]
        password: Option<String>,
    },
    /// Aviso opcional enviado por el host al controlador indicando que puede introducir contraseña desatendida mientras espera aceptación.
    SessionAuthRequired {
        session_id: Uuid,
        host_device_id: String,
    },
    /// Aceptación de sesión por el host.
    SessionAccept {
        session_id: Uuid,
        host_device_id: String,
        host_candidates: Vec<CandidateInfo>,
    },
    /// Rechazo de sesión por el host o el servidor.
    SessionReject {
        session_id: Uuid,
        reason: String,
    },
    /// Datos finales de emparejamiento enviados por el servidor a ambos pares.
    SessionReady {
        session_id: Uuid,
        peer_candidates: Vec<CandidateInfo>,
        relay_addr: String,
        relay_ticket: String,
        role: PeerRole,
    },
    /// Keepalive de señalización.
    Ping {
        timestamp_unix: i64,
    },
    Pong {
        timestamp_unix: i64,
    },
    /// Error reportado por el servidor de señalización.
    Error {
        code: String,
        message: String,
    },
}

/// Mensajes del canal QUIC `0x01` (Control E2E).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlMessage {
    Handshake {
        protocol_major: u8,
        protocol_minor: u8,
        device_id: String,
        allow_clipboard: bool,
        allow_file_transfer: bool,
        monitor_count: u8,
    },
    HandshakeAck {
        accepted: bool,
        protocol_major: u8,
        protocol_minor: u8,
        reason: Option<String>,
    },
    Heartbeat {
        seq: u64,
    },
    Close {
        reason: String,
    },
}

/// Mensaje de chat de sesión enviado por `ChannelId::Chat` (0x06).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: Uuid,
    pub sender_device_id: String,
    pub sender_name: String,
    pub text: String,
    pub timestamp_unix: i64,
}

/// Notificaciones de sesión mostradas al usuario local/remoto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SessionNotification {
    IncomingConnection {
        from_device_id: String,
        from_name: String,
    },
    SessionStarted {
        session_id: Uuid,
        peer_device_id: String,
    },
    SessionEnded {
        session_id: Uuid,
        reason: String,
    },
    ReconnectAttempt {
        attempt: u32,
        max_attempts: u32,
    },
    FileTransferCompleted {
        relative_path: String,
        verified: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signaling_message_json_roundtrip() -> Result<(), serde_json::Error> {
        let msg = SignalingMessage::SessionRequest {
            session_id: Uuid::now_v7(),
            target_device_id: "482910374".to_string(),
            controller_device_id: "123456789".to_string(),
            controller_pubkey_hex: "aa".repeat(32),
            nonce_hex: "bb".repeat(32),
            timestamp_unix: 1_700_000_000,
            candidates: vec![CandidateInfo {
                addr: "127.0.0.1:40000".to_string(),
                kind: "direct_p2p".to_string(),
                priority: 100,
            }],
            protocol_major: 1,
            protocol_minor: 0,
            password: None,
        };
        let raw = serde_json::to_string(&msg)?;
        let decoded: SignalingMessage = serde_json::from_str(&raw)?;
        assert_eq!(decoded, msg);
        Ok(())
    }
}
