//! Prueba de integración real extremo a extremo:
//! Identity (HTTP) + Signaling (WebSocket) + Relay ciego (UDP) + clientes reales de `xisdesk-network`.

use std::time::Duration;

use chrono::Utc;
use tokio::net::{TcpListener, UdpSocket};
use uuid::Uuid;
use xisdesk_identity::{build_router as build_identity_router, IdentityState};
use xisdesk_network::{IdentityClient, RegisterDevicePayload, RelayClient, SignalingClient};
use xisdesk_protocol::{PeerRole, SignalingMessage, PROTOCOL_MAJOR, PROTOCOL_MINOR};
use xisdesk_relay::{run_relay, RelayConfig};
use xisdesk_security::{generate_nonce_hex, DeviceKeypair};
use xisdesk_signaling::{build_router as build_signaling_router, SignalingState};

#[tokio::test]
async fn real_e2e_identity_signaling_and_blind_relay() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Levantar servidor de identidad en puerto efímero
    let id_state = IdentityState::new(DeviceKeypair::generate());
    let id_listener = TcpListener::bind("127.0.0.1:0").await?;
    let id_addr = id_listener.local_addr()?;
    let id_task = tokio::spawn(async move {
        let _ = axum::serve(id_listener, build_identity_router(id_state)).await;
    });

    // 2. Levantar servidor Relay ciego UDP en puerto efímero
    let sig_issuer = DeviceKeypair::generate();
    let sig_pubkey_hex = sig_issuer.public_key_hex();
    let relay_socket = UdpSocket::bind("127.0.0.1:0").await?;
    let relay_addr = relay_socket.local_addr()?;
    let relay_cfg = RelayConfig::new(sig_pubkey_hex);
    let relay_task = tokio::spawn(async move {
        let _ = run_relay(relay_socket, relay_cfg).await;
    });

    // 3. Levantar servidor de señalización WebSocket en puerto efímero
    let sig_state = SignalingState::new(sig_issuer, relay_addr.to_string());
    let sig_listener = TcpListener::bind("127.0.0.1:0").await?;
    let sig_addr = sig_listener.local_addr()?;
    let sig_task = tokio::spawn(async move {
        let _ = axum::serve(sig_listener, build_signaling_router(sig_state)).await;
    });

    // 4. Registrar dos dispositivos reales mediante IdentityClient (HTTP)
    let id_client = IdentityClient::new(format!("http://{id_addr}"));
    let ctrl_kp = DeviceKeypair::generate();
    let host_kp = DeviceKeypair::generate();

    let ctrl_reg = id_client
        .register_device(&RegisterDevicePayload {
            device_id: "111111111".to_string(),
            display_name: "LAPTOP-CASA".to_string(),
            public_key_hex: ctrl_kp.public_key_hex(),
            os_name: "windows".to_string(),
            client_version: "0.8.0".to_string(),
        })
        .await?;
    assert_eq!(ctrl_reg.device_id, "111111111");

    let host_reg = id_client
        .register_device(&RegisterDevicePayload {
            device_id: "222222222".to_string(),
            display_name: "PC-TRABAJO".to_string(),
            public_key_hex: host_kp.public_key_hex(),
            os_name: "windows".to_string(),
            client_version: "0.8.0".to_string(),
        })
        .await?;
    assert_eq!(host_reg.device_id, "222222222");

    // Verificar emisión de token challenge-response Ed25519
    let token = id_client.issue_token("111111111", &ctrl_kp).await?;
    assert!(!token.access_token.is_empty());

    // 5. Conectar ambos clientes al servidor de señalización vía WebSocket real
    let ws_url = format!("ws://{sig_addr}/ws");
    let mut ctrl_ws = SignalingClient::connect(&ws_url).await?;
    let mut host_ws = SignalingClient::connect(&ws_url).await?;

    ctrl_ws
        .register_presence("111111111", &ctrl_kp.public_key_hex())
        .await?;
    host_ws
        .register_presence("222222222", &host_kp.public_key_hex())
        .await?;

    // 6. Controlador solicita sesión al Host
    let session_id = Uuid::now_v7();
    ctrl_ws
        .send(&SignalingMessage::SessionRequest {
            session_id,
            target_device_id: "222222222".to_string(),
            controller_device_id: "111111111".to_string(),
            controller_pubkey_hex: ctrl_kp.public_key_hex(),
            nonce_hex: generate_nonce_hex(),
            timestamp_unix: Utc::now().timestamp(),
            candidates: vec![],
            protocol_major: PROTOCOL_MAJOR,
            protocol_minor: PROTOCOL_MINOR,
            password: None,
        })
        .await?;

    // Host recibe notificación entrante y acepta
    match host_ws.recv().await? {
        Some(SignalingMessage::IncomingSession {
            session_id: incoming_id,
            ..
        }) => {
            assert_eq!(incoming_id, session_id);
        }
        other => return Err(format!("esperaba IncomingSession, recibí: {other:?}").into()),
    }

    host_ws
        .send(&SignalingMessage::SessionAccept {
            session_id,
            host_device_id: "222222222".to_string(),
            host_candidates: vec![],
        })
        .await?;

    // Ambos reciben SessionReady con tickets de relay firmados
    let ctrl_ticket = match ctrl_ws.recv().await? {
        Some(SignalingMessage::SessionReady {
            relay_ticket,
            role: PeerRole::Controller,
            ..
        }) => relay_ticket,
        other => {
            return Err(format!("esperaba SessionReady controlador, recibí: {other:?}").into())
        }
    };

    let host_ticket = match host_ws.recv().await? {
        Some(SignalingMessage::SessionReady {
            relay_ticket,
            role: PeerRole::Host,
            ..
        }) => relay_ticket,
        other => return Err(format!("esperaba SessionReady host, recibí: {other:?}").into()),
    };

    // 7. Emparejamiento real sobre Relay ciego UDP e intercambio de bytes opacos E2E
    let io_timeout = Duration::from_secs(3);
    let ctrl_relay = RelayClient::connect(relay_addr, session_id, &ctrl_ticket, io_timeout).await?;
    let host_relay = RelayClient::connect(relay_addr, session_id, &host_ticket, io_timeout).await?;

    let payload = b"hola-desde-laptop-casa-via-relay-ciego";
    ctrl_relay.send_opaque(payload).await?;
    let received = host_relay.recv_opaque(io_timeout).await?;
    assert_eq!(received.as_slice(), payload);

    // Respuesta en sentido inverso (Host -> Controller)
    let reply = b"ack-desde-pc-trabajo";
    host_relay.send_opaque(reply).await?;
    let received_reply = ctrl_relay.recv_opaque(io_timeout).await?;
    assert_eq!(received_reply.as_slice(), reply);

    id_task.abort();
    sig_task.abort();
    relay_task.abort();
    Ok(())
}
