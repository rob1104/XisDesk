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
        let (ws, _) =
            tokio::time::timeout(std::time::Duration::from_secs(10), connect_async(ws_url))
                .await
                .map_err(|_| {
                    NetworkError::ConnectFailed(
                        "tiempo de espera agotado al conectar WebSocket".to_string(),
                    )
                })?
                .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;
        Ok(Self { ws })
    }

    pub async fn send(&mut self, msg: &SignalingMessage) -> Result<()> {
        let raw = serde_json::to_string(msg).map_err(|e| NetworkError::Protocol(e.to_string()))?;
        tokio::time::timeout(
            std::time::Duration::from_secs(10),
            self.ws.send(Message::Text(raw.into())),
        )
        .await
        .map_err(|_| {
            NetworkError::ConnectFailed(
                "tiempo de espera agotado al enviar por WebSocket".to_string(),
            )
        })?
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

        match tokio::time::timeout(std::time::Duration::from_secs(10), self.recv())
            .await
            .map_err(|_| {
                NetworkError::ConnectFailed(
                    "tiempo de espera agotado esperando confirmación de presencia".to_string(),
                )
            })?? {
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

/// Convierte una URL WebSocket de señalización (`ws://host:8082/ws`) en su endpoint HTTP
/// `POST /v1/presence/check` y consulta qué dispositivos están en línea en este momento.
pub async fn check_devices_presence(
    signaling_ws_url: &str,
    device_ids: &[String],
) -> Result<std::collections::HashMap<String, bool>> {
    if device_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let http_base = signaling_ws_url
        .trim()
        .replacen("wss://", "https://", 1)
        .replacen("ws://", "http://", 1);
    let base = http_base
        .strip_suffix("/ws")
        .unwrap_or(&http_base)
        .trim_end_matches('/');
    let url = format!("{base}/v1/presence/check");

    #[derive(serde::Serialize)]
    struct Req<'a> {
        device_ids: &'a [String],
    }
    #[derive(serde::Deserialize)]
    struct Resp {
        online: std::collections::HashMap<String, bool>,
    }

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

    let resp = client
        .post(&url)
        .json(&Req { device_ids })
        .send()
        .await
        .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

    if !resp.status().is_success() {
        return Err(NetworkError::Protocol(format!(
            "presence check devolvió HTTP {}",
            resp.status()
        )));
    }

    let body: Resp = resp
        .json()
        .await
        .map_err(|e| NetworkError::Protocol(e.to_string()))?;
    Ok(body.online)
}
