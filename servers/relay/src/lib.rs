//! Servidor Relay ciego (zero-knowledge del payload) sobre UDP para XisDesk (`servers/relay`).
//!
//! El Relay verifica tickets efímeros firmados por `servers/signaling`, empareja controlador y host
//! por `session_id` y reenvía datagramas cifrados E2E sin capacidad de descifrarlos.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use chrono::Utc;
use thiserror::Error;
use tokio::net::UdpSocket;
use uuid::Uuid;
use xisdesk_security::SignedTicket;

pub const PKT_DATA: u8 = 0x00;
pub const PKT_REGISTER: u8 = 0x01;
pub const PKT_OK: u8 = 0x02;
pub const PKT_ERR: u8 = 0x03;

const MAX_DATAGRAM_LEN: usize = 65_507;
const SESSION_IDLE_TIMEOUT: Duration = Duration::from_secs(120);
const DEFAULT_MAX_BYTES_PER_SESSION: u64 = 10 * 1024 * 1024 * 1024; // 10 GiB

#[derive(Debug, Error)]
pub enum RelayError {
    #[error("error de E/S en socket UDP: {0}")]
    Io(#[from] std::io::Error),
}

struct RelaySession {
    controller: Option<SocketAddr>,
    host: Option<SocketAddr>,
    bytes_relayed: u64,
    last_activity: Instant,
}

impl RelaySession {
    fn new() -> Self {
        Self {
            controller: None,
            host: None,
            bytes_relayed: 0,
            last_activity: Instant::now(),
        }
    }
}

pub struct RelayConfig {
    pub issuer_pubkey_hex: String,
    pub max_bytes_per_session: u64,
}

impl RelayConfig {
    pub fn new(issuer_pubkey_hex: String) -> Self {
        Self {
            issuer_pubkey_hex,
            max_bytes_per_session: DEFAULT_MAX_BYTES_PER_SESSION,
        }
    }
}

/// Codifica un paquete de registro con ticket firmado.
pub fn encode_register_packet(compact_ticket: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + compact_ticket.len());
    out.push(PKT_REGISTER);
    out.extend_from_slice(compact_ticket.as_bytes());
    out
}

/// Codifica un datagrama opaco cifrado E2E para enrutar vía Relay.
pub fn encode_data_packet(session_id: Uuid, opaque_payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(17 + opaque_payload.len());
    out.push(PKT_DATA);
    out.extend_from_slice(session_id.as_bytes());
    out.extend_from_slice(opaque_payload);
    out
}

/// Ejecuta el bucle principal del Relay ciego UDP.
pub async fn run_relay(socket: UdpSocket, config: RelayConfig) -> Result<(), RelayError> {
    let mut buf = vec![0u8; MAX_DATAGRAM_LEN];
    let mut sessions: HashMap<Uuid, RelaySession> = HashMap::new();
    let mut used_nonces: HashSet<String> = HashSet::new();

    loop {
        let (len, src) = socket.recv_from(&mut buf).await?;
        if len == 0 {
            continue;
        }

        // Limpieza oportunista de sesiones inactivas.
        let now_inst = Instant::now();
        sessions.retain(|_, s| now_inst.duration_since(s.last_activity) < SESSION_IDLE_TIMEOUT);

        match buf[0] {
            PKT_REGISTER => {
                handle_register(
                    &socket,
                    src,
                    &buf[1..len],
                    &config.issuer_pubkey_hex,
                    &mut sessions,
                    &mut used_nonces,
                )
                .await;
            }
            PKT_DATA => {
                if len < 17 {
                    continue;
                }
                let Ok(uuid_bytes) = <[u8; 16]>::try_from(&buf[1..17]) else {
                    continue;
                };
                let session_id = Uuid::from_bytes(uuid_bytes);
                let Some(session) = sessions.get_mut(&session_id) else {
                    continue;
                };
                session.last_activity = now_inst;
                let payload_len = (len - 17) as u64;
                if session.bytes_relayed.saturating_add(payload_len) > config.max_bytes_per_session
                {
                    tracing::warn!(session_id = %session_id, "cuota de relay excedida");
                    continue;
                }

                let dst = if session.controller == Some(src) {
                    session.host
                } else if session.host == Some(src) {
                    session.controller
                } else {
                    None
                };

                if let Some(target_addr) = dst {
                    session.bytes_relayed = session.bytes_relayed.saturating_add(payload_len);
                    let _ = socket.send_to(&buf[..len], target_addr).await;
                }
            }
            _ => {}
        }
    }
}

async fn handle_register(
    socket: &UdpSocket,
    src: SocketAddr,
    ticket_bytes: &[u8],
    issuer_pubkey_hex: &str,
    sessions: &mut HashMap<Uuid, RelaySession>,
    used_nonces: &mut HashSet<String>,
) {
    let Ok(compact) = std::str::from_utf8(ticket_bytes) else {
        let _ = socket.send_to(&[PKT_ERR], src).await;
        return;
    };
    let Ok(ticket) = SignedTicket::from_compact_string(compact) else {
        let _ = socket.send_to(&[PKT_ERR], src).await;
        return;
    };
    if ticket
        .verify(issuer_pubkey_hex, Utc::now().timestamp())
        .is_err()
    {
        let _ = socket.send_to(&[PKT_ERR], src).await;
        return;
    }
    if !used_nonces.insert(ticket.claims.nonce_hex.clone()) {
        tracing::warn!(session_id = %ticket.claims.session_id, "ticket reutilizado rechazado");
        let _ = socket.send_to(&[PKT_ERR], src).await;
        return;
    }

    let session = sessions
        .entry(ticket.claims.session_id)
        .or_insert_with(RelaySession::new);
    session.last_activity = Instant::now();

    match ticket.claims.role.as_str() {
        "controller" => session.controller = Some(src),
        "host" => session.host = Some(src),
        _ => {
            let _ = socket.send_to(&[PKT_ERR], src).await;
            return;
        }
    }

    tracing::info!(
        session_id = %ticket.claims.session_id,
        role = %ticket.claims.role,
        "par registrado en relay ciego"
    );
    let _ = socket.send_to(&[PKT_OK], src).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use xisdesk_security::DeviceKeypair;

    #[tokio::test]
    async fn blind_relay_forwards_opaque_payload_and_blocks_replay(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let issuer = DeviceKeypair::generate();
        let relay_socket = UdpSocket::bind("127.0.0.1:0").await?;
        let relay_addr = relay_socket.local_addr()?;

        let config = RelayConfig::new(issuer.public_key_hex());
        let relay_task = tokio::spawn(async move {
            let _ = run_relay(relay_socket, config).await;
        });

        let session_id = Uuid::now_v7();
        let ctrl_ticket = SignedTicket::issue(
            &issuer,
            session_id,
            "111111111".to_string(),
            "controller".to_string(),
            60,
        )?
        .to_compact_string()?;
        let host_ticket = SignedTicket::issue(
            &issuer,
            session_id,
            "222222222".to_string(),
            "host".to_string(),
            60,
        )?
        .to_compact_string()?;

        let ctrl = UdpSocket::bind("127.0.0.1:0").await?;
        let host = UdpSocket::bind("127.0.0.1:0").await?;

        let mut ack = [0u8; 4];
        ctrl.send_to(&encode_register_packet(&ctrl_ticket), relay_addr)
            .await?;
        let (n, _) = ctrl.recv_from(&mut ack).await?;
        assert_eq!(&ack[..n], &[PKT_OK]);

        host.send_to(&encode_register_packet(&host_ticket), relay_addr)
            .await?;
        let (n, _) = host.recv_from(&mut ack).await?;
        assert_eq!(&ack[..n], &[PKT_OK]);

        // Reutilización del mismo ticket debe ser rechazada.
        ctrl.send_to(&encode_register_packet(&ctrl_ticket), relay_addr)
            .await?;
        let (n, _) = ctrl.recv_from(&mut ack).await?;
        assert_eq!(&ack[..n], &[PKT_ERR]);

        // Reenvío de bytes opacos cifrados E2E (controlador -> host).
        let opaque_ciphertext = b"\xde\xad\xbe\xef-e2e-encrypted-frame";
        ctrl.send_to(
            &encode_data_packet(session_id, opaque_ciphertext),
            relay_addr,
        )
        .await?;

        let mut recv_buf = [0u8; 256];
        let (n, _) = host.recv_from(&mut recv_buf).await?;
        assert_eq!(recv_buf[0], PKT_DATA);
        assert_eq!(&recv_buf[1..17], session_id.as_bytes());
        assert_eq!(&recv_buf[17..n], opaque_ciphertext);

        relay_task.abort();
        Ok(())
    }
}
