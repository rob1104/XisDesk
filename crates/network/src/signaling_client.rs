//! Cliente WebSocket para `servers/signaling` (presencia y coordinación P2P/Relay).

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};
use xisdesk_protocol::{SignalingMessage, PROTOCOL_MAJOR, PROTOCOL_MINOR};

use crate::{NetworkError, Result};

pub struct SignalingClient {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
}

impl SignalingClient {
    pub async fn connect(ws_url: &str) -> Result<Self> {
        let (ws, _) = connect_async(ws_url)
            .await
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;
        Ok(Self { ws })
    }

    pub async fn send(&mut self, msg: &SignalingMessage) -> Result<()> {
        let raw = serde_json::to_string(msg).map_err(|e| NetworkError::Protocol(e.to_string()))?;
        self.ws
            .send(Message::Text(raw.into()))
            .await
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))
    }

    pub async fn recv(&mut self) -> Result<Option<SignalingMessage>> {
        while let Some(item) = self.ws.next().await {
            let msg = item.map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;
            match msg {
                Message::Text(text) => {
                    let parsed: SignalingMessage = serde_json::from_str(&text)
                        .map_err(|e| NetworkError::Protocol(e.to_string()))?;
                    return Ok(Some(parsed));
                }
                Message::Close(_) => return Ok(None),
                _ => {}
            }
        }
        Ok(None)
    }

    pub async fn register_presence(&mut self, device_id: &str, public_key_hex: &str) -> Result<()> {
        self.send(&SignalingMessage::PresenceRegister {
            device_id: device_id.to_string(),
            public_key_hex: public_key_hex.to_string(),
            protocol_major: PROTOCOL_MAJOR,
            protocol_minor: PROTOCOL_MINOR,
        })
        .await?;

        match self.recv().await? {
            Some(SignalingMessage::PresenceAck { online: true, .. }) => Ok(()),
            Some(other) => Err(NetworkError::Protocol(format!(
                "respuesta inesperada al registrar presencia: {other:?}"
            ))),
            None => Err(NetworkError::ConnectFailed(
                "el servidor cerró la conexión de señalización".to_string(),
            )),
        }
    }
}
