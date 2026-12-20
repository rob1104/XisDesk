//! Servidor de identidad y registro de dispositivos de XisDesk (`servers/identity`).

pub mod accounts;
pub mod updates;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use accounts::{account_router, AccountStore};
use updates::{updates_router, UpdatesState};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use uuid::Uuid;
use xisdesk_device::validate_device_id;
use xisdesk_security::{hex_decode, DeviceKeypair, ReplayGuard, SignedTicket};

const TOKEN_TTL_SECS: i64 = 900; // 15 min
const MAX_CLOCK_SKEW_SECS: i64 = 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceRecord {
    pub internal_id: Uuid,
    pub device_id: String,
    pub display_name: String,
    pub public_key_hex: String,
    pub os_name: String,
    pub client_version: String,
    pub revoked: bool,
    pub registered_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct RegisterDeviceRequest {
    pub device_id: String,
    pub display_name: String,
    pub public_key_hex: String,
    pub os_name: String,
    pub client_version: String,
}

#[derive(Debug, Serialize)]
pub struct RegisterDeviceResponse {
    pub device: DeviceRecord,
}

#[derive(Debug, Deserialize)]
pub struct IssueTokenRequest {
    pub device_id: String,
    pub nonce_hex: String,
    pub timestamp_unix: i64,
    pub signature_hex: String,
}

#[derive(Debug, Serialize)]
pub struct IssueTokenResponse {
    pub access_token: String,
    pub expires_in_secs: i64,
    pub issuer_pubkey_hex: String,
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    error: String,
}

pub struct IdentityState {
    devices: RwLock<HashMap<String, DeviceRecord>>,
    replay_guard: RwLock<ReplayGuard>,
    issuer_keypair: DeviceKeypair,
    pub accounts: Arc<AccountStore>,
    pub updates: Arc<UpdatesState>,
}

impl IdentityState {
    pub fn new(issuer_keypair: DeviceKeypair) -> Arc<Self> {
        Self::new_with_storage(issuer_keypair, None)
    }

    pub fn new_with_storage(
        issuer_keypair: DeviceKeypair,
        accounts_file: Option<PathBuf>,
    ) -> Arc<Self> {
        Self::new_with_dirs(issuer_keypair, accounts_file, PathBuf::from("updates"))
    }

    pub fn new_with_dirs(
        issuer_keypair: DeviceKeypair,
        accounts_file: Option<PathBuf>,
        updates_dir: PathBuf,
    ) -> Arc<Self> {
        Arc::new(Self {
            devices: RwLock::new(HashMap::new()),
            replay_guard: RwLock::new(ReplayGuard::new(MAX_CLOCK_SKEW_SECS)),
            issuer_keypair,
            accounts: AccountStore::new(accounts_file),
            updates: UpdatesState::new(updates_dir),
        })
    }

    pub fn issuer_pubkey_hex(&self) -> String {
        self.issuer_keypair.public_key_hex()
    }
}

pub fn build_router(state: Arc<IdentityState>) -> Router {
    let accounts_routes = account_router(state.accounts.clone());
    let updates_routes = updates_router(state.updates.clone());
    Router::new()
        .route("/health", get(health))
        .route("/v1/devices/register", post(register_device))
        .route("/v1/devices/{device_id}", get(get_device))
        .route("/v1/tokens/issue", post(issue_token))
        .with_state(state)
        .merge(accounts_routes)
        .merge(updates_routes)
}

async fn health(State(state): State<Arc<IdentityState>>) -> impl IntoResponse {
    Json(serde_json::json!({
        "status": "ok",
        "service": "xisdesk-identity",
        "issuer_pubkey_hex": state.issuer_pubkey_hex(),
    }))
}

async fn register_device(
    State(state): State<Arc<IdentityState>>,
    Json(req): Json<RegisterDeviceRequest>,
) -> impl IntoResponse {
    if let Err(err) = validate_device_id(&req.device_id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody {
                error: err.to_string(),
            }),
        )
            .into_response();
    }

    match hex_decode(&req.public_key_hex) {
        Ok(bytes) if bytes.len() == 32 => {}
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(ErrorBody {
                    error: "public_key_hex debe ser una clave Ed25519 válida de 32 bytes"
                        .to_string(),
                }),
            )
                .into_response();
        }
    }

    let mut devices = state.devices.write().await;
    if let Some(existing) = devices.get(&req.device_id) {
        if existing.public_key_hex != req.public_key_hex {
            return (
                StatusCode::CONFLICT,
                Json(ErrorBody {
                    error: "el device_id ya está registrado con otra clave pública".to_string(),
                }),
            )
                .into_response();
        }
        return (
            StatusCode::OK,
            Json(RegisterDeviceResponse {
                device: existing.clone(),
            }),
        )
            .into_response();
    }

    let record = DeviceRecord {
        internal_id: Uuid::now_v7(),
        device_id: req.device_id.clone(),
        display_name: req.display_name,
        public_key_hex: req.public_key_hex,
        os_name: req.os_name,
        client_version: req.client_version,
        revoked: false,
        registered_at: Utc::now(),
    };

    tracing::info!(device_id = %record.device_id, "dispositivo registrado");
    devices.insert(req.device_id, record.clone());

    (
        StatusCode::CREATED,
        Json(RegisterDeviceResponse { device: record }),
    )
        .into_response()
}

async fn get_device(
    State(state): State<Arc<IdentityState>>,
    Path(device_id): Path<String>,
) -> impl IntoResponse {
    let devices = state.devices.read().await;
    match devices.get(&device_id) {
        Some(record) => (StatusCode::OK, Json(record.clone())).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(ErrorBody {
                error: "dispositivo no encontrado".to_string(),
            }),
        )
            .into_response(),
    }
}

async fn issue_token(
    State(state): State<Arc<IdentityState>>,
    Json(req): Json<IssueTokenRequest>,
) -> impl IntoResponse {
    let now = Utc::now().timestamp();
    if let Err(err) =
        state
            .replay_guard
            .write()
            .await
            .check_and_record(&req.nonce_hex, req.timestamp_unix, now)
    {
        return (
            StatusCode::UNAUTHORIZED,
            Json(ErrorBody {
                error: err.to_string(),
            }),
        )
            .into_response();
    }

    let device = {
        let devices = state.devices.read().await;
        devices.get(&req.device_id).cloned()
    };

    let Some(record) = device else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorBody {
                error: "dispositivo no registrado".to_string(),
            }),
        )
            .into_response();
    };

    if record.revoked {
        return (
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "dispositivo revocado".to_string(),
            }),
        )
            .into_response();
    }

    let challenge = format!("{}:{}:{}", req.device_id, req.nonce_hex, req.timestamp_unix);
    if let Err(err) = DeviceKeypair::verify_hex(
        &record.public_key_hex,
        challenge.as_bytes(),
        &req.signature_hex,
    ) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(ErrorBody {
                error: err.to_string(),
            }),
        )
            .into_response();
    }

    match SignedTicket::issue(
        &state.issuer_keypair,
        Uuid::now_v7(),
        record.device_id,
        "device".to_string(),
        TOKEN_TTL_SECS,
    )
    .and_then(|ticket| ticket.to_compact_string())
    {
        Ok(access_token) => (
            StatusCode::OK,
            Json(IssueTokenResponse {
                access_token,
                expires_in_secs: TOKEN_TTL_SECS,
                issuer_pubkey_hex: state.issuer_pubkey_hex(),
            }),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorBody {
                error: err.to_string(),
            }),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xisdesk_security::generate_nonce_hex;

    #[tokio::test]
    async fn register_and_verify_token_flow() -> Result<(), Box<dyn std::error::Error>> {
        let state = IdentityState::new(DeviceKeypair::generate());
        let device_kp = DeviceKeypair::generate();
        let req_payload = RegisterDeviceRequest {
            device_id: "482910374".to_string(),
            display_name: "LAPTOP-WIN11".to_string(),
            public_key_hex: device_kp.public_key_hex(),
            os_name: "windows".to_string(),
            client_version: "0.3.0".to_string(),
        };

        let reg_resp = register_device(State(state.clone()), Json(req_payload))
            .await
            .into_response();
        assert_eq!(reg_resp.status(), StatusCode::CREATED);

        let nonce = generate_nonce_hex();
        let ts = Utc::now().timestamp();
        let challenge = format!("482910374:{nonce}:{ts}");
        let sig = device_kp.sign_hex(challenge.as_bytes());

        let token_resp = issue_token(
            State(state.clone()),
            Json(IssueTokenRequest {
                device_id: "482910374".to_string(),
                nonce_hex: nonce.clone(),
                timestamp_unix: ts,
                signature_hex: sig.clone(),
            }),
        )
        .await
        .into_response();
        assert_eq!(token_resp.status(), StatusCode::OK);

        // Replay del mismo nonce debe ser rechazado con 401.
        let replay_resp = issue_token(
            State(state),
            Json(IssueTokenRequest {
                device_id: "482910374".to_string(),
                nonce_hex: nonce,
                timestamp_unix: ts,
                signature_hex: sig,
            }),
        )
        .await
        .into_response();
        assert_eq!(replay_resp.status(), StatusCode::UNAUTHORIZED);
        Ok(())
    }
}
