//! Cliente UDP para el Relay ciego (`servers/relay`).

use std::net::SocketAddr;
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::time::timeout;
use uuid::Uuid;

use crate::{NetworkError, Result};

const PKT_DATA: u8 = 0x00;
const PKT_REGISTER: u8 = 0x01;
const PKT_OK: u8 = 0x02;

const MAX_DATAGRAM_LEN: usize = 65_507;

pub struct RelayClient {
    socket: UdpSocket,
    relay_addr: SocketAddr,
    session_id: Uuid,
}

impl RelayClient {
    /// Abre un socket UDP local, se registra en el Relay con el ticket firmado
    /// y espera confirmación `PKT_OK`.
    pub async fn connect(
        relay_addr: SocketAddr,
        session_id: Uuid,
        compact_ticket: &str,
        ack_timeout: Duration,
    ) -> Result<Self> {
        let bind_addr = if relay_addr.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        let socket = UdpSocket::bind(bind_addr)
            .await
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

        let mut packet = Vec::with_capacity(1 + compact_ticket.len());
        packet.push(PKT_REGISTER);
        packet.extend_from_slice(compact_ticket.as_bytes());

        socket
            .send_to(&packet, relay_addr)
            .await
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

        let mut ack = [0u8; 4];
        let (n, _) = timeout(ack_timeout, socket.recv_from(&mut ack))
            .await
            .map_err(|_| NetworkError::Timeout)?
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

        if n == 0 || ack[0] != PKT_OK {
            return Err(NetworkError::Protocol(
                "el relay rechazó el ticket de sesión".to_string(),
            ));
        }

        Ok(Self {
            socket,
            relay_addr,
            session_id,
        })
    }

    pub async fn send_opaque(&self, payload: &[u8]) -> Result<()> {
        let mut packet = Vec::with_capacity(17 + payload.len());
        packet.push(PKT_DATA);
        packet.extend_from_slice(self.session_id.as_bytes());
        packet.extend_from_slice(payload);

        self.socket
            .send_to(&packet, self.relay_addr)
            .await
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;
        Ok(())
    }

    pub async fn recv_opaque(&self, read_timeout: Duration) -> Result<Vec<u8>> {
        let mut buf = vec![0u8; MAX_DATAGRAM_LEN];
        let (n, _) = timeout(read_timeout, self.socket.recv_from(&mut buf))
            .await
            .map_err(|_| NetworkError::Timeout)?
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

        if n < 17 || buf[0] != PKT_DATA {
            return Err(NetworkError::Protocol(
                "datagrama de relay inválido o truncado".to_string(),
            ));
        }
        Ok(buf[17..n].to_vec())
    }
}
