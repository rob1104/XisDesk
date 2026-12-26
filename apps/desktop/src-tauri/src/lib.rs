#![forbid(unsafe_code)]

mod session_runner;
pub mod system_agent;
mod updater;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Position, State, WindowEvent};
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;
use xisdesk_capture::SessionControlCommand;
use xisdesk_core::{AppConfig, BrandConfig, SystemInfo};
use xisdesk_device::{normalize_device_id, DeviceIdentity};
use xisdesk_input::InputEvent;
use xisdesk_network::{
    check_devices_presence as net_check_presence, AccountAuthResponse, DevicePublicRecord,
    IdentityClient, RegisterDevicePayload, SavedDeviceRecord, SignalingClient,
    UpsertSavedDevicePayload,
};
use xisdesk_protocol::{ChatMessage, SignalingMessage, PROTOCOL_MAJOR, PROTOCOL_MINOR};
use xisdesk_security::{
    generate_nonce_hex, hash_password, sha256_hex, verify_password, DeviceKeypair,
};

use crate::session_runner::{
    send_bye_via_relay, send_chat_via_relay, send_clipboard_via_relay, send_control_via_relay,
    send_file_bytes_via_relay, send_file_via_relay, send_input_via_relay, start_relay_session,
    ActiveSession, SessionStatusEvent,
};

#[derive(Debug, Clone, Serialize)]
struct InstallStatus {
    is_portable: bool,
    minimize_to_tray: bool,
    device_alias: Option<String>,
    start_with_windows: bool,
}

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

#[derive(Debug, Clone, Serialize)]
struct SessionAuthRequiredEvent {
    session_id: String,
    host_device_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoredUnattendedAuth {
    password_hash: Option<String>,
    allow_interactive: bool,
}

impl StoredUnattendedAuth {
    fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .unwrap_or(Self {
                password_hash: None,
                allow_interactive: true,
            })
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| e.to_string())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredAppSettings {
    #[serde(default = "default_true")]
    minimize_to_tray: bool,
    #[serde(default)]
    device_alias: Option<String>,
    #[serde(default)]
    start_with_windows: bool,
}

fn default_true() -> bool {
    true
}

impl Default for StoredAppSettings {
    fn default() -> Self {
        Self {
            minimize_to_tray: true,
            device_alias: None,
            start_with_windows: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionHistoryEntry {
    id: String,
    session_id: String,
    device_id: String,
    label: String,
    direction: String,
    started_at: String,
    ended_at: String,
    duration_secs: u64,
    end_reason: String,
}

impl StoredAppSettings {
    fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .unwrap_or_default()
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| e.to_string())
    }
}

#[derive(Debug, Clone, Serialize)]
struct UnattendedSecurityStatus {
    password_configured: bool,
    allow_interactive: bool,
}

pub struct AppState {
    pub brand: BrandConfig,
    pub config: AppConfig,
    pub identity: Mutex<DeviceIdentity>,
    pub keypair: DeviceKeypair,
    pub(crate) unattended_auth: Mutex<StoredUnattendedAuth>,
    pub unattended_auth_path: PathBuf,
    pub(crate) app_settings: Mutex<StoredAppSettings>,
    pub settings_path: PathBuf,
    pub preferences_path: PathBuf,
    pub recent_hosts_path: PathBuf,
    pub device_thumbnails_path: PathBuf,
    pub history_path: PathBuf,
    pub saved_passwords_path: PathBuf,
    pub signaling_tx: AsyncMutex<Option<tokio::sync::mpsc::UnboundedSender<SignalingMessage>>>,
    pub signaling_generation: AtomicU64,
    pub active_signaling_host: Mutex<Option<String>>,
    pub sessions: AsyncMutex<HashMap<String, ActiveSession>>,
    pub focused_session_id: Mutex<Option<String>>,
    pub minimize_to_tray: Arc<AtomicBool>,
}

async fn get_focused_session_relay(
    state: &State<'_, AppState>,
) -> Result<
    (
        Arc<xisdesk_network::RelayClient>,
        Arc<Mutex<HashMap<Uuid, u64>>>,
    ),
    String,
> {
    let focused = state.focused_session_id.lock().ok().and_then(|g| g.clone());
    let guard = state.sessions.lock().await;
    if let Some(fid) = focused {
        if let Some(s) = guard.get(&fid) {
            return Ok((s.relay.clone(), s.file_acks.clone()));
        }
    }
    if let Some(s) = guard.values().next() {
        return Ok((s.relay.clone(), s.file_acks.clone()));
    }
    Err("no hay sesión remota activa".to_string())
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
fn get_unattended_security_status(
    state: State<'_, AppState>,
) -> Result<UnattendedSecurityStatus, String> {
    let guard = state
        .unattended_auth
        .lock()
        .map_err(|_| "no se pudo leer configuración de seguridad".to_string())?;
    Ok(UnattendedSecurityStatus {
        password_configured: guard.password_hash.is_some(),
        allow_interactive: guard.allow_interactive,
    })
}

#[tauri::command]
fn set_unattended_password(
    state: State<'_, AppState>,
    password: String,
    allow_interactive: bool,
) -> Result<UnattendedSecurityStatus, String> {
    if password.len() < 6 {
        return Err(
            "la contraseña de acceso desatendido debe tener al menos 6 caracteres".to_string(),
        );
    }
    let hash = hash_password(&password).map_err(|e| e.to_string())?;
    let mut guard = state
        .unattended_auth
        .lock()
        .map_err(|_| "no se pudo actualizar configuración de seguridad".to_string())?;
    guard.password_hash = Some(hash);
    guard.allow_interactive = allow_interactive;
    guard.save(&state.unattended_auth_path)?;
    Ok(UnattendedSecurityStatus {
        password_configured: true,
        allow_interactive,
    })
}

#[tauri::command]
fn clear_unattended_password(
    state: State<'_, AppState>,
) -> Result<UnattendedSecurityStatus, String> {
    let mut guard = state
        .unattended_auth
        .lock()
        .map_err(|_| "no se pudo actualizar configuración de seguridad".to_string())?;
    guard.password_hash = None;
    guard.allow_interactive = true;
    guard.save(&state.unattended_auth_path)?;
    Ok(UnattendedSecurityStatus {
        password_configured: false,
        allow_interactive: true,
    })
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
async fn account_register(
    state: State<'_, AppState>,
    identity_url: Option<String>,
    email: String,
    display_name: String,
    password: String,
) -> Result<AccountAuthResponse, String> {
    let url = identity_url.unwrap_or_else(|| state.config.endpoints.identity_url.clone());
    IdentityClient::new(url)
        .account_register(&email, &display_name, &password)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn account_login(
    state: State<'_, AppState>,
    identity_url: Option<String>,
    email: String,
    password: String,
) -> Result<AccountAuthResponse, String> {
    let url = identity_url.unwrap_or_else(|| state.config.endpoints.identity_url.clone());
    IdentityClient::new(url)
        .account_login(&email, &password)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn account_list_devices(
    state: State<'_, AppState>,
    identity_url: Option<String>,
    token: String,
) -> Result<Vec<SavedDeviceRecord>, String> {
    let url = identity_url.unwrap_or_else(|| state.config.endpoints.identity_url.clone());
    IdentityClient::new(url)
        .list_saved_devices(&token)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn account_upsert_device(
    state: State<'_, AppState>,
    identity_url: Option<String>,
    token: String,
    device_id: String,
    custom_name: String,
    group_name: String,
    favorite: bool,
    notes: String,
) -> Result<SavedDeviceRecord, String> {
    let normalized = normalize_device_id(&device_id).map_err(|e| e.to_string())?;
    let url = identity_url.unwrap_or_else(|| state.config.endpoints.identity_url.clone());
    IdentityClient::new(url)
        .upsert_saved_device(
            &token,
            &normalized,
            &UpsertSavedDevicePayload {
                custom_name,
                group_name,
                favorite,
                notes,
            },
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn account_delete_device(
    state: State<'_, AppState>,
    identity_url: Option<String>,
    token: String,
    device_id: String,
) -> Result<(), String> {
    let normalized = normalize_device_id(&device_id).map_err(|e| e.to_string())?;
    let url = identity_url.unwrap_or_else(|| state.config.endpoints.identity_url.clone());
    IdentityClient::new(url)
        .delete_saved_device(&token, &normalized)
        .await
        .map_err(|e| e.to_string())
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

    if let Ok(mut host_guard) = state.active_signaling_host.lock() {
        *host_guard = extract_host_from_url(&url);
    }

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<SignalingMessage>();
    *state.signaling_tx.lock().await = Some(tx);
    let my_gen = state
        .signaling_generation
        .fetch_add(1, Ordering::SeqCst)
        .wrapping_add(1);

    let app_loop = app.clone();
    tokio::spawn(async move {
        let mut heartbeat = tokio::time::interval(std::time::Duration::from_secs(20));
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Saltar el tick inmediato al conectar; el primer Ping sale a los 20 s.
        heartbeat.tick().await;
        let mut last_activity = tokio::time::Instant::now();
        let mut tick_count: u64 = 0;

        loop {
            tokio::select! {
                _ = heartbeat.tick() => {
                    if last_activity.elapsed() >= std::time::Duration::from_secs(55) {
                        tracing::warn!("señalización sin respuesta (Pong) durante 55 s; forzando reconexión");
                        break;
                    }
                    tick_count = tick_count.wrapping_add(1);
                    let keepalive = if tick_count % 3 == 0 {
                        SignalingMessage::PresenceRegister {
                            device_id: device_id.clone(),
                            public_key_hex: pubkey_hex.clone(),
                            protocol_major: PROTOCOL_MAJOR,
                            protocol_minor: PROTOCOL_MINOR,
                        }
                    } else {
                        SignalingMessage::Ping {
                            timestamp_unix: Utc::now().timestamp(),
                        }
                    };
                    if let Err(err) = ws.send(&keepalive).await {
                        tracing::warn!(error = %err, "error enviando keepalive por señalización");
                        break;
                    }
                }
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
                        Ok(Some(msg)) => {
                            last_activity = tokio::time::Instant::now();
                            handle_signaling_event(&app_loop, msg).await;
                        }
                        Ok(None) => break,
                        Err(err) => {
                            tracing::warn!(error = %err, "error recibiendo de señalización");
                            break;
                        }
                    }
                }
            }
        }
        let is_current = app_loop
            .state::<AppState>()
            .signaling_generation
            .load(Ordering::SeqCst)
            == my_gen;
        if is_current {
            let _ = app_loop.emit(
                "session-status",
                SessionStatusEvent {
                    session_id: None,
                    state: "signaling_disconnected".to_string(),
                    role: None,
                    relay_addr: None,
                    detail: Some("conexión de señalización cerrada".to_string()),
                },
            );
        }
    });

    Ok(())
}

async fn handle_signaling_event(app: &AppHandle, msg: SignalingMessage) {
    match msg {
        SignalingMessage::IncomingSession {
            session_id,
            controller_device_id,
            password,
            ..
        } => {
            let state = app.state::<AppState>();
            let (hash_opt, allow_interactive, host_device_id) = {
                let auth = state.unattended_auth.lock().ok();
                let id = state
                    .identity
                    .lock()
                    .ok()
                    .map(|g| g.device_id.clone())
                    .unwrap_or_default();
                (
                    auth.as_ref().and_then(|a| a.password_hash.clone()),
                    auth.as_ref().map(|a| a.allow_interactive).unwrap_or(true),
                    id,
                )
            };

            if let (Some(stored_hash), Some(incoming_pwd)) =
                (hash_opt.as_ref(), password.as_deref())
            {
                if verify_password(incoming_pwd, stored_hash) {
                    if let Some(tx) = state.signaling_tx.lock().await.as_ref() {
                        let _ = tx.send(SignalingMessage::SessionAccept {
                            session_id,
                            host_device_id,
                            host_candidates: vec![],
                        });
                        let _ = app.emit("signaling-incoming-cleared", session_id.to_string());
                        tracing::info!(
                            session_id = %session_id,
                            from = %controller_device_id,
                            "sesión desatendida autorizada mediante contraseña Argon2id"
                        );
                        return;
                    }
                } else {
                    if let Some(tx) = state.signaling_tx.lock().await.as_ref() {
                        let _ = tx.send(SignalingMessage::SessionReject {
                            session_id,
                            reason: "contraseña de acceso desatendido incorrecta".to_string(),
                        });
                    }
                    return;
                }
            }

            // Si el host tiene contraseña configurada y aún no la enviaron, avisar al controlador
            // para que pueda introducirla MIENTRAS espera aceptación manual en pantalla.
            if hash_opt.is_some() && password.is_none() {
                if let Some(tx) = state.signaling_tx.lock().await.as_ref() {
                    let _ = tx.send(SignalingMessage::SessionAuthRequired {
                        session_id,
                        host_device_id,
                    });
                }
            }

            if !allow_interactive && hash_opt.is_none() {
                if let Some(tx) = state.signaling_tx.lock().await.as_ref() {
                    let _ = tx.send(SignalingMessage::SessionReject {
                        session_id,
                        reason: "este equipo no permite conexiones interactivas".to_string(),
                    });
                }
                return;
            }

            if allow_interactive {
                let _ = app.emit(
                    "signaling-incoming-session",
                    IncomingSessionEvent {
                        session_id: session_id.to_string(),
                        controller_device_id,
                    },
                );
            }
        }
        SignalingMessage::SessionAuthRequired {
            session_id,
            host_device_id,
        } => {
            let _ = app.emit(
                "signaling-session-auth-required",
                SessionAuthRequiredEvent {
                    session_id: session_id.to_string(),
                    host_device_id,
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
            let sid_str = session_id.to_string();
            let sig_host = {
                let state = app.state::<AppState>();
                state
                    .active_signaling_host
                    .lock()
                    .ok()
                    .and_then(|g| g.clone())
            };
            let effective_relay = resolve_effective_relay_addr(&relay_addr, sig_host.as_deref());
            if effective_relay != relay_addr {
                tracing::info!(
                    announced = %relay_addr,
                    effective = %effective_relay,
                    "relay_addr privado sustituido por host público de signaling"
                );
            }
            match start_relay_session(app.clone(), session_id, effective_relay, relay_ticket, role)
                .await
            {
                Ok(active) => {
                    let state = app.state::<AppState>();
                    let mut guard = state.sessions.lock().await;
                    guard.insert(sid_str.clone(), active);
                    if role == xisdesk_protocol::PeerRole::Controller {
                        if let Ok(mut f) = state.focused_session_id.lock() {
                            *f = Some(sid_str);
                        }
                    }
                }
                Err(err) => {
                    let _ = app.emit(
                        "session-status",
                        SessionStatusEvent {
                            session_id: Some(sid_str),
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
                    session_id: None,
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
    password: Option<String>,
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
        password: password.filter(|p| !p.is_empty()),
    })
    .map_err(|_| "no se pudo enviar la solicitud de sesión".to_string())?;

    Ok(session_id.to_string())
}

#[tauri::command]
async fn accept_incoming_session(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<(), String> {
    let parsed_id =
        Uuid::parse_str(&session_id).map_err(|e| format!("session_id inválido: {e}"))?;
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
    let parsed_id =
        Uuid::parse_str(&session_id).map_err(|e| format!("session_id inválido: {e}"))?;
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
    let (relay, _) = get_focused_session_relay(&state).await?;
    send_input_via_relay(&relay, &event).await
}

#[tauri::command]
fn set_remote_hotkey_grab(enabled: bool) {
    xisdesk_platform_windows::set_system_hotkey_grab_enabled(enabled);
}

#[tauri::command]
async fn select_remote_monitor(state: State<'_, AppState>, monitor_id: u32) -> Result<(), String> {
    let (relay, _) = get_focused_session_relay(&state).await?;
    send_control_via_relay(&relay, &SessionControlCommand::SelectMonitor { monitor_id }).await
}

#[tauri::command]
async fn set_stream_quality(
    state: State<'_, AppState>,
    max_width: u32,
    jpeg_quality: u8,
    fps: u8,
) -> Result<(), String> {
    let (relay, _) = get_focused_session_relay(&state).await?;
    send_control_via_relay(
        &relay,
        &SessionControlCommand::SetQuality {
            max_width,
            jpeg_quality,
            fps,
        },
    )
    .await
}

#[tauri::command]
async fn send_clipboard_text(state: State<'_, AppState>, text: String) -> Result<(), String> {
    let (relay, _) = get_focused_session_relay(&state).await?;
    send_clipboard_via_relay(&relay, text).await
}

#[tauri::command]
async fn send_file_over_session(
    app: AppHandle,
    state: State<'_, AppState>,
    file_path: String,
) -> Result<String, String> {
    let (relay, file_acks) = get_focused_session_relay(&state).await?;
    send_file_via_relay(&app, &relay, &file_acks, &file_path).await
}

#[tauri::command]
async fn request_remote_monitors(state: State<'_, AppState>) -> Result<(), String> {
    let (relay, _) = get_focused_session_relay(&state).await?;
    send_control_via_relay(&relay, &SessionControlCommand::RequestMonitors).await
}

#[tauri::command]
async fn request_remote_keyframe(state: State<'_, AppState>) -> Result<(), String> {
    let (relay, _) = get_focused_session_relay(&state).await?;
    send_control_via_relay(&relay, &SessionControlCommand::RequestKeyframe).await
}

/// Devuelve el lote pendiente de tiles JPEG (`magic = 'T'`) en binario crudo sin Base64 ni JSON.
/// Si no hay cambios pendientes, devuelve un buffer vacío (0 bytes) sin bloquear el hilo de UI.
#[tauri::command]
async fn pull_latest_video_frame(
    state: State<'_, AppState>,
) -> Result<tauri::ipc::Response, String> {
    let focused = state.focused_session_id.lock().ok().and_then(|g| g.clone());
    let tiles = {
        let guard = state.sessions.lock().await;
        let session = focused
            .as_deref()
            .and_then(|id| guard.get(id))
            .or_else(|| guard.values().next());
        session
            .and_then(|s| s.pending_tiles.lock().ok().map(|mut g| g.take_ready()))
            .unwrap_or_default()
    };
    if tiles.is_empty() {
        return Ok(tauri::ipc::Response::new(Vec::<u8>::new()));
    }
    Ok(tauri::ipc::Response::new(
        xisdesk_capture::pack_tiles_for_ipc(&tiles),
    ))
}

#[tauri::command]
async fn get_video_stats(state: State<'_, AppState>) -> Result<session_runner::VideoStats, String> {
    let focused = state.focused_session_id.lock().ok().and_then(|g| g.clone());
    let guard = state.sessions.lock().await;
    let session = focused
        .as_deref()
        .and_then(|id| guard.get(id))
        .or_else(|| guard.values().next());
    Ok(session
        .and_then(|s| s.video_stats.lock().ok().map(|v| v.clone()))
        .unwrap_or_default())
}

#[tauri::command]
async fn set_clipboard_sync_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    let focused = state.focused_session_id.lock().ok().and_then(|g| g.clone());
    let guard = state.sessions.lock().await;
    if let Some(session) = focused
        .as_deref()
        .and_then(|id| guard.get(id))
        .or_else(|| guard.values().next())
    {
        session
            .clipboard_enabled
            .store(enabled, std::sync::atomic::Ordering::SeqCst);
    }
    Ok(())
}

#[tauri::command]
async fn set_focused_session(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    if let Ok(mut f) = state.focused_session_id.lock() {
        *f = Some(session_id.clone());
    }
    let guard = state.sessions.lock().await;
    if let Some(session) = guard.get(&session_id) {
        let _ =
            send_control_via_relay(&session.relay, &SessionControlCommand::RequestMonitors).await;
        let _ =
            send_control_via_relay(&session.relay, &SessionControlCommand::RequestKeyframe).await;
    }
    Ok(())
}

#[tauri::command]
async fn send_chat_message(
    state: State<'_, AppState>,
    text: String,
) -> Result<ChatMessage, String> {
    let trimmed = text.trim().to_string();
    if trimmed.is_empty() {
        return Err("el mensaje no puede estar vacío".to_string());
    }
    let (sender_id, sender_name) = {
        let guard = state
            .identity
            .lock()
            .map_err(|_| "no se pudo acceder al estado de identidad".to_string())?;
        (guard.device_id.clone(), guard.display_name.clone())
    };
    let (relay, _) = get_focused_session_relay(&state).await?;
    send_chat_via_relay(&relay, sender_id, sender_name, trimmed).await
}

#[tauri::command]
async fn send_file_bytes_over_session(
    app: AppHandle,
    state: State<'_, AppState>,
    file_name: String,
    data_base64: String,
) -> Result<String, String> {
    let data = BASE64_STANDARD
        .decode(data_base64.as_bytes())
        .map_err(|e| format!("archivo codificado inválido: {e}"))?;
    let (relay, file_acks) = get_focused_session_relay(&state).await?;
    send_file_bytes_via_relay(&app, &relay, &file_acks, file_name, data).await
}

#[derive(Debug, Clone, Serialize)]
struct DefaultPaths {
    videos_dir: String,
    pictures_dir: String,
    chat_dir: String,
}

fn resolve_xisdesk_media_dir(
    app: &AppHandle,
    kind: &str,
    custom_dir: Option<&str>,
) -> Result<PathBuf, String> {
    if let Some(custom) = custom_dir {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    let base = match kind {
        "videos" => app
            .path()
            .video_dir()
            .or_else(|_| app.path().document_dir())
            .or_else(|_| app.path().app_data_dir())
            .map_err(|e| e.to_string())?
            .join("XisDesk"),
        "pictures" => app
            .path()
            .picture_dir()
            .or_else(|_| app.path().document_dir())
            .or_else(|_| app.path().app_data_dir())
            .map_err(|e| e.to_string())?
            .join("XisDesk"),
        _ => app
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join("chat"),
    };
    Ok(base)
}

#[tauri::command]
fn get_default_paths(app: AppHandle) -> Result<DefaultPaths, String> {
    Ok(DefaultPaths {
        videos_dir: resolve_xisdesk_media_dir(&app, "videos", None)?
            .display()
            .to_string(),
        pictures_dir: resolve_xisdesk_media_dir(&app, "pictures", None)?
            .display()
            .to_string(),
        chat_dir: resolve_xisdesk_media_dir(&app, "chat", None)?
            .display()
            .to_string(),
    })
}

#[tauri::command]
fn save_recording_file(
    app: AppHandle,
    custom_dir: Option<String>,
    file_name: String,
    data_base64: String,
) -> Result<String, String> {
    let safe =
        xisdesk_file_transfer::sanitize_relative_path(&file_name).map_err(|e| e.to_string())?;
    let dir = resolve_xisdesk_media_dir(&app, "videos", custom_dir.as_deref())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.join(safe);
    let bytes = BASE64_STANDARD
        .decode(data_base64.as_bytes())
        .map_err(|e| format!("grabación base64 inválida: {e}"))?;
    std::fs::write(&target, &bytes).map_err(|e| format!("no se pudo guardar grabación: {e}"))?;
    Ok(target.display().to_string())
}

#[tauri::command]
fn save_screenshot_file(
    app: AppHandle,
    custom_dir: Option<String>,
    file_name: String,
    data_base64: String,
) -> Result<String, String> {
    let safe =
        xisdesk_file_transfer::sanitize_relative_path(&file_name).map_err(|e| e.to_string())?;
    let dir = resolve_xisdesk_media_dir(&app, "pictures", custom_dir.as_deref())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.join(safe);
    let bytes = BASE64_STANDARD
        .decode(data_base64.as_bytes())
        .map_err(|e| format!("captura base64 inválida: {e}"))?;
    std::fs::write(&target, &bytes).map_err(|e| format!("no se pudo guardar captura: {e}"))?;
    Ok(target.display().to_string())
}

#[tauri::command]
fn append_chat_history(
    app: AppHandle,
    custom_dir: Option<String>,
    session_label: String,
    line: String,
) -> Result<String, String> {
    use std::io::Write;
    let clean_label: String = session_label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dir = resolve_xisdesk_media_dir(&app, "chat", custom_dir.as_deref())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.join(format!("chat_{clean_label}.txt"));
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&target)
        .map_err(|e| e.to_string())?;
    writeln!(file, "{line}").map_err(|e| e.to_string())?;
    Ok(target.display().to_string())
}

#[tauri::command]
fn open_folder_in_explorer(path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    let _ = std::fs::create_dir_all(&p);
    #[cfg(windows)]
    {
        std::process::Command::new("explorer")
            .arg(&p)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(windows))]
    {
        let _ = p;
    }
    Ok(())
}

#[tauri::command]
async fn disconnect_session(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: Option<String>,
) -> Result<(), String> {
    let target_id =
        session_id.or_else(|| state.focused_session_id.lock().ok().and_then(|g| g.clone()));
    let session_opt = {
        let mut guard = state.sessions.lock().await;
        if let Some(ref tid) = target_id {
            guard.remove(tid)
        } else if let Some(first_key) = guard.keys().next().cloned() {
            guard.remove(&first_key)
        } else {
            None
        }
    };
    let closed_id = session_opt
        .as_ref()
        .map(|s| s.session_id.clone())
        .or(target_id);
    if let Some(session) = session_opt {
        send_bye_via_relay(&session.relay).await;
        session.stop();
    }
    if let Ok(mut f) = state.focused_session_id.lock() {
        if *f == closed_id {
            *f = None;
        }
    }
    let _ = app.emit(
        "session-status",
        SessionStatusEvent {
            session_id: closed_id,
            state: "closed".to_string(),
            role: None,
            relay_addr: None,
            detail: None,
        },
    );
    Ok(())
}

#[tauri::command]
async fn check_devices_presence(
    state: State<'_, AppState>,
    signaling_url: Option<String>,
    device_ids: Vec<String>,
) -> Result<HashMap<String, bool>, String> {
    let url = signaling_url.unwrap_or_else(|| state.config.endpoints.signaling_url.clone());
    net_check_presence(&url, &device_ids)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn move_window_next_monitor(window: tauri::WebviewWindow) -> Result<(), String> {
    let monitors = window.available_monitors().map_err(|e| e.to_string())?;
    if monitors.len() <= 1 {
        return Ok(());
    }
    let current = window.current_monitor().map_err(|e| e.to_string())?;
    let next_idx = if let Some(cur) = current {
        let cur_pos = cur.position();
        let idx = monitors
            .iter()
            .position(|m| m.position().x == cur_pos.x && m.position().y == cur_pos.y)
            .unwrap_or(0);
        (idx + 1) % monitors.len()
    } else {
        0
    };

    let was_fullscreen = window.is_fullscreen().unwrap_or(false);
    if was_fullscreen {
        let _ = window.set_fullscreen(false);
    }
    let target = &monitors[next_idx];
    let pos = target.position();
    window
        .set_position(Position::Physical(tauri::PhysicalPosition::new(
            pos.x + 24,
            pos.y + 24,
        )))
        .map_err(|e| e.to_string())?;
    if was_fullscreen {
        let _ = window.set_fullscreen(true);
    }
    Ok(())
}

fn write_text_file_with_parent(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    std::fs::write(path, content).map_err(|e| e.to_string())
}

#[cfg(windows)]
fn apply_windows_autostart(enabled: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE_NAME: &str = "XisDesk";

    // Como XisDesk ahora inicia como `asInvoker` (la elevación UAC la provee XisDeskService),
    // HKCU\Run funciona sin pedir privilegios ni fallar con acceso denegado.
    // Además, intentamos limpiar cualquier tarea programada antigua para evitar doble arranque.
    let _ = std::process::Command::new("schtasks")
        .args(["/Delete", "/TN", VALUE_NAME, "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .status();

    if enabled {
        let exe = std::env::current_exe().map_err(|e| format!("no se pudo obtener exe: {e}"))?;
        let value = format!("\"{}\" --minimized", exe.display());
        let status = std::process::Command::new("reg")
            .args([
                "add", RUN_KEY, "/v", VALUE_NAME, "/t", "REG_SZ", "/d", &value, "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|e| format!("no se pudo ejecutar reg.exe: {e}"))?;
        if !status.success() {
            return Err("Windows rechazó registrar el inicio automático".to_string());
        }
    } else {
        let _ = std::process::Command::new("reg")
            .args(["delete", RUN_KEY, "/v", VALUE_NAME, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    Ok(())
}

#[cfg(not(windows))]
fn apply_windows_autostart(_enabled: bool) -> Result<(), String> {
    Ok(())
}

#[tauri::command]
fn get_install_status(state: State<'_, AppState>) -> InstallStatus {
    let settings = state
        .app_settings
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    InstallStatus {
        is_portable: updater::detect_is_portable(),
        minimize_to_tray: state.minimize_to_tray.load(Ordering::SeqCst),
        device_alias: settings.device_alias,
        start_with_windows: settings.start_with_windows,
    }
}

#[tauri::command]
fn set_minimize_to_tray(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    state.minimize_to_tray.store(enabled, Ordering::SeqCst);
    let mut guard = state
        .app_settings
        .lock()
        .map_err(|_| "no se pudo bloquear configuración".to_string())?;
    guard.minimize_to_tray = enabled;
    guard.save(&state.settings_path)
}

#[tauri::command]
fn set_device_alias(
    state: State<'_, AppState>,
    alias: Option<String>,
) -> Result<Option<String>, String> {
    let normalized = match alias {
        Some(raw) => {
            let trimmed = raw.trim().to_lowercase();
            if trimmed.is_empty() {
                None
            } else {
                if trimmed.len() < 3 || trimmed.len() > 32 {
                    return Err("El alias debe tener entre 3 y 32 caracteres.".to_string());
                }
                if !trimmed
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
                {
                    return Err(
                        "El alias solo puede contener letras, números, punto (.), guion (-) o guion bajo (_)."
                            .to_string(),
                    );
                }
                Some(trimmed)
            }
        }
        None => None,
    };
    let mut guard = state
        .app_settings
        .lock()
        .map_err(|_| "no se pudo bloquear configuración".to_string())?;
    guard.device_alias = normalized.clone();
    guard.save(&state.settings_path)?;
    Ok(normalized)
}

#[tauri::command]
fn set_start_with_windows(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    apply_windows_autostart(enabled)?;
    let mut guard = state
        .app_settings
        .lock()
        .map_err(|_| "no se pudo bloquear configuración".to_string())?;
    guard.start_with_windows = enabled;
    guard.save(&state.settings_path)
}

#[derive(Debug, Clone, Serialize)]
struct WindowsServiceStatus {
    installed: bool,
    running: bool,
    agent_ready: bool,
    elevated: bool,
}

#[tauri::command]
fn get_windows_service_status() -> WindowsServiceStatus {
    WindowsServiceStatus {
        installed: xisdesk_platform_windows::is_service_installed(),
        running: xisdesk_platform_windows::is_service_running(),
        agent_ready: crate::system_agent::SystemAgentClient::ping(),
        elevated: xisdesk_platform_windows::is_process_elevated(),
    }
}

#[tauri::command]
fn install_windows_service() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("no se pudo obtener exe: {e}"))?;
    if xisdesk_platform_windows::is_process_elevated() {
        xisdesk_platform_windows::install_service(&exe)
    } else {
        xisdesk_platform_windows::launch_service_admin_action(&exe, false)
    }
}

#[tauri::command]
fn uninstall_windows_service() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("no se pudo obtener exe: {e}"))?;
    if xisdesk_platform_windows::is_process_elevated() {
        xisdesk_platform_windows::uninstall_service()
    } else {
        xisdesk_platform_windows::launch_service_admin_action(&exe, true)
    }
}

#[tauri::command]
fn load_user_preferences(state: State<'_, AppState>) -> Option<String> {
    std::fs::read_to_string(&state.preferences_path).ok()
}

#[tauri::command]
fn save_user_preferences(state: State<'_, AppState>, json: String) -> Result<(), String> {
    write_text_file_with_parent(&state.preferences_path, &json)
}

#[tauri::command]
fn load_recent_hosts(state: State<'_, AppState>) -> Option<String> {
    std::fs::read_to_string(&state.recent_hosts_path).ok()
}

#[tauri::command]
fn save_recent_hosts(state: State<'_, AppState>, json: String) -> Result<(), String> {
    write_text_file_with_parent(&state.recent_hosts_path, &json)
}

#[tauri::command]
fn load_device_thumbnails(state: State<'_, AppState>) -> Option<String> {
    std::fs::read_to_string(&state.device_thumbnails_path).ok()
}

#[tauri::command]
fn save_device_thumbnails(state: State<'_, AppState>, json: String) -> Result<(), String> {
    write_text_file_with_parent(&state.device_thumbnails_path, &json)
}

#[tauri::command]
fn load_session_history(state: State<'_, AppState>) -> Vec<SessionHistoryEntry> {
    std::fs::read_to_string(&state.history_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<SessionHistoryEntry>>(&raw).ok())
        .unwrap_or_default()
}

#[tauri::command]
fn append_session_history(
    state: State<'_, AppState>,
    entry: SessionHistoryEntry,
) -> Result<(), String> {
    let mut items = load_session_history(state.clone());
    items.retain(|existing| {
        existing.session_id != entry.session_id || existing.direction != entry.direction
    });
    items.insert(0, entry);
    items.truncate(200);
    let json = serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?;
    write_text_file_with_parent(&state.history_path, &json)
}

#[tauri::command]
fn clear_session_history(state: State<'_, AppState>) -> Result<(), String> {
    write_text_file_with_parent(&state.history_path, "[]")
}

fn xor_device_keystream(device_key_hex: &str, device_id: &str, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut block_idx: u32 = 0;
    let mut keystream = Vec::new();
    while keystream.len() < data.len() {
        let material = format!("xisdesk-pw-v1:{device_key_hex}:{device_id}:{block_idx}");
        let digest = sha256_hex(material.as_bytes());
        keystream.extend_from_slice(digest.as_bytes());
        block_idx = block_idx.wrapping_add(1);
    }
    for (b, k) in data.iter().zip(keystream.iter()) {
        out.push(b ^ k);
    }
    out
}

fn read_saved_passwords_map(path: &Path) -> HashMap<String, String> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<HashMap<String, String>>(&raw).ok())
        .unwrap_or_default()
}

#[tauri::command]
fn list_saved_password_hosts(state: State<'_, AppState>) -> Vec<String> {
    let map = read_saved_passwords_map(&state.saved_passwords_path);
    let mut keys: Vec<String> = map.into_keys().collect();
    keys.sort();
    keys
}

#[tauri::command]
fn get_saved_host_password(state: State<'_, AppState>, device_id: String) -> Option<String> {
    let normalized = normalize_device_id(&device_id).ok()?;
    let map = read_saved_passwords_map(&state.saved_passwords_path);
    let encoded = map.get(&normalized)?;
    let cipher = BASE64_STANDARD.decode(encoded.as_bytes()).ok()?;
    let plain = xor_device_keystream(&state.keypair.public_key_hex(), &normalized, &cipher);
    String::from_utf8(plain).ok()
}

#[tauri::command]
fn save_host_password(
    state: State<'_, AppState>,
    device_id: String,
    password: String,
) -> Result<(), String> {
    let normalized = normalize_device_id(&device_id).map_err(|e| e.to_string())?;
    let mut map = read_saved_passwords_map(&state.saved_passwords_path);
    if password.is_empty() {
        map.remove(&normalized);
    } else {
        let cipher = xor_device_keystream(
            &state.keypair.public_key_hex(),
            &normalized,
            password.as_bytes(),
        );
        map.insert(normalized, BASE64_STANDARD.encode(&cipher));
    }
    let json = serde_json::to_string_pretty(&map).map_err(|e| e.to_string())?;
    write_text_file_with_parent(&state.saved_passwords_path, &json)
}

#[tauri::command]
fn delete_saved_host_password(state: State<'_, AppState>, device_id: String) -> Result<(), String> {
    let normalized = normalize_device_id(&device_id).map_err(|e| e.to_string())?;
    let mut map = read_saved_passwords_map(&state.saved_passwords_path);
    map.remove(&normalized);
    let json = serde_json::to_string_pretty(&map).map_err(|e| e.to_string())?;
    write_text_file_with_parent(&state.saved_passwords_path, &json)
}

#[tauri::command]
async fn install_from_server(
    app: AppHandle,
    state: State<'_, AppState>,
    identity_url: Option<String>,
) -> Result<(), String> {
    let url = identity_url.unwrap_or_else(|| state.config.endpoints.identity_url.clone());
    let client = IdentityClient::new(url.clone());
    let manifest = client
        .fetch_latest_update()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "no hay instalador disponible en el servidor".to_string())?;
    let installer_url = manifest
        .installer_url
        .ok_or_else(|| "el servidor no publicó un instalador NSIS".to_string())?;
    updater::install_update_impl(
        &app,
        &url,
        &installer_url,
        manifest.sha256_installer.as_deref(),
        &manifest.version,
        false,
    )
    .await
}

#[tauri::command]
async fn check_for_update(
    state: State<'_, AppState>,
    identity_url: Option<String>,
) -> Result<updater::UpdateCheckResult, String> {
    let url = identity_url.unwrap_or_else(|| state.config.endpoints.identity_url.clone());
    let current_version = env!("CARGO_PKG_VERSION");
    updater::check_for_update_impl(&url, current_version).await
}

#[tauri::command]
async fn install_update(
    app: AppHandle,
    state: State<'_, AppState>,
    identity_url: Option<String>,
    download_url: String,
    expected_sha256: Option<String>,
    latest_version: String,
    is_portable: bool,
) -> Result<(), String> {
    let url = identity_url.unwrap_or_else(|| state.config.endpoints.identity_url.clone());
    updater::install_update_impl(
        &app,
        &url,
        &download_url,
        expected_sha256.as_deref(),
        &latest_version,
        is_portable,
    )
    .await
}

fn extract_host_from_url(url: &str) -> Option<String> {
    let rest = url.split_once("://").map(|(_, after)| after).unwrap_or(url);
    let authority = rest.split('/').next()?.trim();
    if authority.is_empty() {
        return None;
    }
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(bracketed) = host_port.strip_prefix('[') {
        bracketed.split(']').next()?
    } else {
        host_port.split(':').next()?
    };
    if host.is_empty() {
        None
    } else {
        Some(host.to_string())
    }
}

fn is_private_or_loopback_host(host: &str) -> bool {
    let lower = host.trim().to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".local") {
        return true;
    }
    match lower.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => {
            ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified()
        }
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Err(_) => false,
    }
}

fn resolve_effective_relay_addr(relay_addr: &str, signaling_host: Option<&str>) -> String {
    let Some(sig_host) = signaling_host else {
        return relay_addr.to_string();
    };
    if is_private_or_loopback_host(sig_host) {
        return relay_addr.to_string();
    }
    let (relay_host, relay_port) = match relay_addr.rsplit_once(':') {
        Some((h, p)) => (h.trim_matches(&['[', ']'][..]), p),
        None => (relay_addr, "4433"),
    };
    if is_private_or_loopback_host(relay_host) {
        format!("{sig_host}:{relay_port}")
    } else {
        relay_addr.to_string()
    }
}

fn config_file(app: &tauri::AppHandle, filename: &str) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|err| format!("no se pudo resolver el directorio de configuración: {err}"))?;
    Ok(dir.join(filename))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();

    // Tras una actualización portable in-place, dar un breve margen para que
    // el proceso anterior termine y libere el bloqueo de instancia única.
    if std::env::args().any(|a| a == "--updated") {
        std::thread::sleep(std::time::Duration::from_millis(800));
    }

    let result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.unminimize();
                let _ = win.show();
                let _ = win.set_focus();
            }
        }))
        .setup(|app| {
            updater::cleanup_old_portable_exe();
            let brand = BrandConfig::default();
            let config = AppConfig::from_env().unwrap_or_default();
            let id_path = config_file(app.handle(), "device_identity.json")?;
            let identity = DeviceIdentity::load_or_create(&id_path)
                .map_err(|err| format!("error al inicializar identidad de dispositivo: {err}"))?;
            let kp_path = config_file(app.handle(), "device_keypair.hex")?;
            let keypair = DeviceKeypair::load_or_create(&kp_path)
                .map_err(|err| format!("error al inicializar clave del dispositivo: {err}"))?;
            let auth_path = config_file(app.handle(), "unattended_auth.json")?;
            let unattended_auth = StoredUnattendedAuth::load(&auth_path);
            let settings_path = config_file(app.handle(), "app_settings.json")?;
            let stored_settings = StoredAppSettings::load(&settings_path);
            let preferences_path = config_file(app.handle(), "user_preferences.json")?;
            let recent_hosts_path = config_file(app.handle(), "recent_hosts.json")?;
            let device_thumbnails_path = config_file(app.handle(), "device_thumbnails.json")?;
            let history_path = config_file(app.handle(), "session_history.json")?;
            let saved_passwords_path = config_file(app.handle(), "saved_passwords.json")?;
            let minimize_to_tray = Arc::new(AtomicBool::new(stored_settings.minimize_to_tray));

            tracing::info!(
                product = %brand.product_name,
                device_id = %identity.device_id,
                pubkey = %keypair.public_key_hex(),
                "XisDesk iniciado"
            );

            // Configurar ícono en la bandeja del sistema (funciona tanto instalado como portable).
            let show_item =
                MenuItem::with_id(app, "tray_show", "Abrir XisDesk", true, None::<&str>)?;
            let quit_item =
                MenuItem::with_id(app, "tray_quit", "Salir de XisDesk", true, None::<&str>)?;
            let tray_menu = Menu::with_items(app, &[&show_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::new()
                .tooltip(format!(
                    "{} — ID {}",
                    brand.product_name, identity.device_id
                ))
                .menu(&tray_menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app_handle, event| match event.id.as_ref() {
                    "tray_show" => {
                        if let Some(win) = app_handle.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.unminimize();
                            let _ = win.set_focus();
                        }
                    }
                    "tray_quit" => {
                        app_handle.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        if let Some(win) = tray.app_handle().get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.unminimize();
                            let _ = win.set_focus();
                        }
                    }
                });
            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _ = tray_builder.build(app);

            if std::env::args().any(|a| a == "--minimized") {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                }
            }

            app.manage(AppState {
                brand,
                config,
                identity: Mutex::new(identity),
                keypair,
                unattended_auth: Mutex::new(unattended_auth),
                unattended_auth_path: auth_path,
                app_settings: Mutex::new(stored_settings),
                settings_path,
                preferences_path,
                recent_hosts_path,
                device_thumbnails_path,
                history_path,
                saved_passwords_path,
                signaling_tx: AsyncMutex::new(None),
                signaling_generation: AtomicU64::new(0),
                active_signaling_host: Mutex::new(None),
                sessions: AsyncMutex::new(HashMap::new()),
                focused_session_id: Mutex::new(None),
                minimize_to_tray,
            });
            let hook_app = app.handle().clone();
            xisdesk_platform_windows::start_system_hotkey_hook(move |scan_code, pressed| {
                let app_clone = hook_app.clone();
                tauri::async_runtime::spawn(async move {
                    let state = app_clone.state::<AppState>();
                    let focused = state.focused_session_id.lock().ok().and_then(|g| g.clone());
                    let relay_opt = {
                        let guard = state.sessions.lock().await;
                        focused
                            .and_then(|fid| guard.get(&fid).map(|s| s.relay.clone()))
                            .or_else(|| guard.values().next().map(|s| s.relay.clone()))
                    };
                    if let Some(relay) = relay_opt {
                        let _ =
                            send_input_via_relay(&relay, &InputEvent::Key { scan_code, pressed })
                                .await;
                    }
                });
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                if state.minimize_to_tray.load(Ordering::SeqCst) {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_brand_config,
            get_device_info,
            get_system_info,
            get_service_endpoints,
            validate_remote_id,
            get_unattended_security_status,
            set_unattended_password,
            clear_unattended_password,
            register_device_online,
            account_register,
            account_login,
            account_list_devices,
            account_upsert_device,
            account_delete_device,
            connect_signaling,
            request_remote_session,
            accept_incoming_session,
            reject_incoming_session,
            send_input_event,
            set_remote_hotkey_grab,
            select_remote_monitor,
            request_remote_monitors,
            request_remote_keyframe,
            pull_latest_video_frame,
            get_video_stats,
            set_stream_quality,
            set_clipboard_sync_enabled,
            send_clipboard_text,
            send_chat_message,
            send_file_over_session,
            send_file_bytes_over_session,
            disconnect_session,
            check_devices_presence,
            move_window_next_monitor,
            get_install_status,
            set_minimize_to_tray,
            set_device_alias,
            set_start_with_windows,
            get_windows_service_status,
            install_windows_service,
            uninstall_windows_service,
            load_user_preferences,
            save_user_preferences,
            load_recent_hosts,
            save_recent_hosts,
            load_device_thumbnails,
            save_device_thumbnails,
            load_session_history,
            append_session_history,
            clear_session_history,
            list_saved_password_hosts,
            get_saved_host_password,
            save_host_password,
            delete_saved_host_password,
            install_from_server,
            check_for_update,
            install_update,
            set_focused_session,
            get_default_paths,
            save_recording_file,
            save_screenshot_file,
            append_chat_history,
            open_folder_in_explorer
        ])
        .run(tauri::generate_context!());

    if let Err(err) = result {
        tracing::error!(error = %err, "error fatal al ejecutar XisDesk");
    }
}
