#![forbid(unsafe_code)]

mod session_runner;

use std::path::PathBuf;
use std::sync::Mutex;

use chrono::Utc;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;
use xisdesk_core::{AppConfig, BrandConfig, SystemInfo};
use xisdesk_device::{normalize_device_id, DeviceIdentity};
use xisdesk_input::InputEvent;
use xisdesk_network::{
    DevicePublicRecord, IdentityClient, RegisterDevicePayload, SignalingClient,
};
use xisdesk_protocol::{SignalingMessage, PROTOCOL_MAJOR, PROTOCOL_MINOR};
use xisdesk_security::{generate_nonce_hex, DeviceKeypair};

use crate::session_runner::{
    send_input_via_relay, start_relay_session, ActiveSession, SessionStatusEvent,
};

#[derive(Debug, Clone, Serialize)]
struct IncomingSessionEvent {
    session_id: String,
    controller_device_id: String,
}

#[derive(Debug, Clone, Serialize)]
struct SessionRejectedEvent {
    session_id: String,
    reason: String,
}

pub struct AppState {
    pub brand: BrandConfig,
    pub config: AppConfig,
    pub identity: Mutex<DeviceIdentity>,
    pub keypair: DeviceKeypair,
    pub signaling_tx: AsyncMutex<Option<tokio::sync::mpsc::UnboundedSender<SignalingMessage>>>,
    pub active_session: AsyncMutex<Option<ActiveSession>>,
}

#[tauri::command]
fn get_brand_config(state: State<'_, AppState>) -> BrandConfig {
    state.brand.clone()
}

#[tauri::command]
fn get_device_info(state: State<'_, AppState>) -> Result<DeviceIdentity, String> {
    let guard = state
        .identity
        .lock()
        .map_err(|_| "no se pudo acceder al estado de identidad".to_string())?;
    Ok(guard.clone())
}

#[tauri::command]
fn get_system_info() -> SystemInfo {
    SystemInfo::collect()
}

#[tauri::command]
fn get_service_endpoints(state: State<'_, AppState>) -> AppConfig {
    state.config.clone()
}

#[tauri::command]
fn validate_remote_id(remote_id: String) -> Result<String, String> {
    normalize_device_id(&remote_id).map_err(|err| err.to_string())
}

#[tauri::command]
async fn register_device_online(
    state: State<'_, AppState>,
    identity_url: Option<String>,
) -> Result<DevicePublicRecord, String> {
    let (device_id, display_name, os_name, client_version) = {
        let guard = state
            .identity
            .lock()
            .map_err(|_| "no se pudo acceder al estado de identidad".to_string())?;
        (
            guard.device_id.clone(),
            guard.display_name.clone(),
            guard.system.os_name.clone(),
            guard.system.client_version.clone(),
        )
    };

    let url = identity_url.unwrap_or_else(|| state.config.endpoints.identity_url.clone());
    let client = IdentityClient::new(url);
    let payload = RegisterDevicePayload {
        device_id,
        display_name,
        public_key_hex: state.keypair.public_key_hex(),
        os_name,
        client_version,
    };

    client
        .register_device(&payload)
        .await
        .map_err(|err| err.to_string())
}

#[tauri::command]
async fn connect_signaling(
    app: AppHandle,
    state: State<'_, AppState>,
    signaling_url: Option<String>,
) -> Result<(), String> {
    let device_id = {
        let guard = state
            .identity
            .lock()
            .map_err(|_| "no se pudo acceder al estado de identidad".to_string())?;
        guard.device_id.clone()
    };
    let pubkey_hex = state.keypair.public_key_hex();
    let url = signaling_url.unwrap_or_else(|| state.config.endpoints.signaling_url.clone());

    let mut ws = SignalingClient::connect(&url)
        .await
        .map_err(|err| err.to_string())?;
    ws.register_presence(&device_id, &pubkey_hex)
        .await
        .map_err(|err| err.to_string())?;

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<SignalingMessage>();
    *state.signaling_tx.lock().await = Some(tx);

    let app_loop = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                outgoing = rx.recv() => {
                    match outgoing {
                        Some(msg) => {
                            if let Err(err) = ws.send(&msg).await {
                                tracing::warn!(error = %err, "error enviando por señalización");
                                break;
                            }
                        }
                        None => break,
                    }
                }
                incoming = ws.recv() => {
                    match incoming {
                        Ok(Some(msg)) => handle_signaling_event(&app_loop, msg).await,
                        Ok(None) => break,
                        Err(err) => {
                            tracing::warn!(error = %err, "error recibiendo de señalización");
                            break;
                        }
                    }
                }
            }
        }
        let _ = app_loop.emit(
            "session-status",
            SessionStatusEvent {
                state: "signaling_disconnected".to_string(),
                role: None,
                relay_addr: None,
                detail: Some("conexión de señalización cerrada".to_string()),
            },
        );
    });

    Ok(())
}

async fn handle_signaling_event(app: &AppHandle, msg: SignalingMessage) {
    match msg {
        SignalingMessage::IncomingSession {
            session_id,
            controller_device_id,
            ..
        } => {
            let _ = app.emit(
                "signaling-incoming-session",
                IncomingSessionEvent {
                    session_id: session_id.to_string(),
                    controller_device_id,
                },
            );
        }
        SignalingMessage::SessionReject { session_id, reason } => {
            let _ = app.emit(
                "signaling-session-rejected",
                SessionRejectedEvent {
                    session_id: session_id.to_string(),
                    reason,
                },
            );
        }
        SignalingMessage::SessionReady {
            session_id,
            relay_addr,
            relay_ticket,
            role,
            ..
        } => {
            match start_relay_session(app.clone(), session_id, relay_addr, relay_ticket, role).await
            {
                Ok(active) => {
                    let state = app.state::<AppState>();
                    let mut guard = state.active_session.lock().await;
                    if let Some(prev) = guard.take() {
                        prev.stop();
                    }
                    *guard = Some(active);
                }
                Err(err) => {
                    let _ = app.emit(
                        "session-status",
                        SessionStatusEvent {
                            state: "error".to_string(),
                            role: Some(role),
                            relay_addr: None,
                            detail: Some(err),
                        },
                    );
                }
            }
        }
        SignalingMessage::Error { message, .. } => {
            let _ = app.emit(
                "session-status",
                SessionStatusEvent {
                    state: "error".to_string(),
                    role: None,
                    relay_addr: None,
                    detail: Some(message),
                },
            );
        }
        _ => {}
    }
}

#[tauri::command]
async fn request_remote_session(
    state: State<'_, AppState>,
    target_device_id: String,
) -> Result<String, String> {
    let target = normalize_device_id(&target_device_id).map_err(|err| err.to_string())?;
    let controller_device_id = {
        let guard = state
            .identity
            .lock()
            .map_err(|_| "no se pudo acceder al estado de identidad".to_string())?;
        guard.device_id.clone()
    };

    let tx_guard = state.signaling_tx.lock().await;
    let Some(tx) = tx_guard.as_ref() else {
        return Err("primero conéctate al servidor de señalización".to_string());
    };

    let session_id = Uuid::now_v7();
    tx.send(SignalingMessage::SessionRequest {
        session_id,
        target_device_id: target,
        controller_device_id,
        controller_pubkey_hex: state.keypair.public_key_hex(),
        nonce_hex: generate_nonce_hex(),
        timestamp_unix: Utc::now().timestamp(),
        candidates: vec![],
        protocol_major: PROTOCOL_MAJOR,
        protocol_minor: PROTOCOL_MINOR,
    })
    .map_err(|_| "no se pudo enviar la solicitud de sesión".to_string())?;

    Ok(session_id.to_string())
}

#[tauri::command]
async fn accept_incoming_session(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<(), String> {
    let parsed_id = Uuid::parse_str(&session_id).map_err(|e| format!("session_id inválido: {e}"))?;
    let host_device_id = {
        let guard = state
            .identity
            .lock()
            .map_err(|_| "no se pudo acceder al estado de identidad".to_string())?;
        guard.device_id.clone()
    };

    let tx_guard = state.signaling_tx.lock().await;
    let Some(tx) = tx_guard.as_ref() else {
        return Err("señalización no conectada".to_string());
    };

    tx.send(SignalingMessage::SessionAccept {
        session_id: parsed_id,
        host_device_id,
        host_candidates: vec![],
    })
    .map_err(|_| "no se pudo aceptar la sesión".to_string())
}

#[tauri::command]
async fn reject_incoming_session(
    state: State<'_, AppState>,
    session_id: String,
    reason: Option<String>,
) -> Result<(), String> {
    let parsed_id = Uuid::parse_str(&session_id).map_err(|e| format!("session_id inválido: {e}"))?;
    let tx_guard = state.signaling_tx.lock().await;
    let Some(tx) = tx_guard.as_ref() else {
        return Err("señalización no conectada".to_string());
    };

    tx.send(SignalingMessage::SessionReject {
        session_id: parsed_id,
        reason: reason.unwrap_or_else(|| "rechazada por el usuario".to_string()),
    })
    .map_err(|_| "no se pudo rechazar la sesión".to_string())
}

#[tauri::command]
async fn send_input_event(state: State<'_, AppState>, event: InputEvent) -> Result<(), String> {
    let relay = {
        let guard = state.active_session.lock().await;
        match guard.as_ref() {
            Some(session) => session.relay.clone(),
            None => return Err("no hay sesión remota activa".to_string()),
        }
    };
    send_input_via_relay(&relay, &event).await
}

#[tauri::command]
async fn disconnect_session(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.active_session.lock().await;
    if let Some(session) = guard.take() {
        session.stop();
    }
    let _ = app.emit(
        "session-status",
        SessionStatusEvent {
            state: "closed".to_string(),
            role: None,
            relay_addr: None,
            detail: None,
        },
    );
    Ok(())
}

fn identity_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|err| format!("no se pudo resolver el directorio de configuración: {err}"))?;
    Ok(dir.join("device_identity.json"))
}

fn keypair_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|err| format!("no se pudo resolver el directorio de configuración: {err}"))?;
    Ok(dir.join("device_keypair.hex"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();

    let result = tauri::Builder::default()
        .setup(|app| {
            let brand = BrandConfig::default();
            let config = AppConfig::from_env().unwrap_or_default();
            let path = identity_path(app.handle())?;
            let identity = DeviceIdentity::load_or_create(&path)
                .map_err(|err| format!("error al inicializar identidad de dispositivo: {err}"))?;
            let kp_path = keypair_path(app.handle())?;
            let keypair = DeviceKeypair::load_or_create(&kp_path)
                .map_err(|err| format!("error al inicializar clave del dispositivo: {err}"))?;

            tracing::info!(
                product = %brand.product_name,
                device_id = %identity.device_id,
                pubkey = %keypair.public_key_hex(),
                "XisDesk iniciado"
            );

            app.manage(AppState {
                brand,
                config,
                identity: Mutex::new(identity),
                keypair,
                signaling_tx: AsyncMutex::new(None),
                active_session: AsyncMutex::new(None),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_brand_config,
            get_device_info,
            get_system_info,
            get_service_endpoints,
            validate_remote_id,
            register_device_online,
            connect_signaling,
            request_remote_session,
            accept_incoming_session,
            reject_incoming_session,
            send_input_event,
            disconnect_session
        ])
        .run(tauri::generate_context!());

    if let Err(err) = result {
        tracing::error!(error = %err, "error fatal al ejecutar XisDesk");
    }
}
