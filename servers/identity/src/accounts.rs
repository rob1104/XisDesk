//! Cuentas de usuario, autenticación Argon2id y dispositivos guardados por grupo
//! para `servers/identity` (persistidos en archivo JSON configurable).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use uuid::Uuid;
use xisdesk_device::validate_device_id;
use xisdesk_security::{generate_nonce_hex, hash_password, verify_password};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountPublic {
    pub user_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedDevice {
    pub device_id: String,
    pub custom_name: String,
    pub group_name: String,
    pub favorite: bool,
    pub notes: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredAccount {
    pub user_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub password_hash: String,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub devices: HashMap<String, SavedDevice>,
}

impl StoredAccount {
    fn to_public(&self) -> AccountPublic {
        AccountPublic {
            user_id: self.user_id,
            email: self.email.clone(),
            display_name: self.display_name.clone(),
            created_at: self.created_at,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct RegisterAccountRequest {
    pub email: String,
    pub display_name: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct LoginAccountRequest {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Serialize)]
pub struct AuthResponse {
    pub token: String,
    pub user: AccountPublic,
}

#[derive(Debug, Deserialize)]
pub struct UpsertSavedDeviceRequest {
    pub custom_name: String,
    pub group_name: String,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    error: String,
}

pub struct AccountStore {
    accounts: RwLock<HashMap<String, StoredAccount>>,
    sessions: RwLock<HashMap<String, String>>, // token -> email lowercase
    persist_path: Option<PathBuf>,
}

impl AccountStore {
    pub fn new(persist_path: Option<PathBuf>) -> Arc<Self> {
        let initial = persist_path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|raw| serde_json::from_str::<HashMap<String, StoredAccount>>(&raw).ok())
            .unwrap_or_default();

        Arc::new(Self {
            accounts: RwLock::new(initial),
            sessions: RwLock::new(HashMap::new()),
            persist_path,
        })
    }

    async fn save(&self) {
        let Some(path) = self.persist_path.as_ref() else {
            return;
        };
        let snapshot = self.accounts.read().await;
        if let Ok(json) = serde_json::to_string_pretty(&*snapshot) {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = std::fs::create_dir_all(parent);
                }
            }
            let _ = std::fs::write(path, json);
        }
    }

    async fn authenticate_email(&self, headers: &HeaderMap) -> Option<String> {
        let auth = headers.get("authorization")?.to_str().ok()?;
        let token = auth.strip_prefix("Bearer ")?.trim();
        self.sessions.read().await.get(token).cloned()
    }
}

pub fn account_router(store: Arc<AccountStore>) -> Router {
    Router::new()
        .route("/v1/accounts/register", post(register_account))
        .route("/v1/accounts/login", post(login_account))
        .route("/v1/accounts/me/devices", get(list_saved_devices))
        .route(
            "/v1/accounts/me/devices/{device_id}",
            put(upsert_saved_device).delete(delete_saved_device),
        )
        .with_state(store)
}

async fn register_account(
    State(store): State<Arc<AccountStore>>,
    Json(req): Json<RegisterAccountRequest>,
) -> impl IntoResponse {
    let email = req.email.trim().to_ascii_lowercase();
    if email.is_empty() || !email.contains('@') {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody {
                error: "correo electrónico inválido".to_string(),
            }),
        )
            .into_response();
    }
    if req.password.len() < 6 {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody {
                error: "la contraseña debe tener al menos 6 caracteres".to_string(),
            }),
        )
            .into_response();
    }
    let display_name = if req.display_name.trim().is_empty() {
        email.split('@').next().unwrap_or("Usuario").to_string()
    } else {
        req.display_name.trim().to_string()
    };

    let Ok(password_hash) = hash_password(&req.password) else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorBody {
                error: "no se pudo proteger la contraseña".to_string(),
            }),
        )
            .into_response();
    };

    let account = {
        let mut accounts = store.accounts.write().await;
        if accounts.contains_key(&email) {
            return (
                StatusCode::CONFLICT,
                Json(ErrorBody {
                    error: "ya existe una cuenta registrada con ese correo".to_string(),
                }),
            )
                .into_response();
        }
        let acc = StoredAccount {
            user_id: Uuid::now_v7(),
            email: email.clone(),
            display_name,
            password_hash,
            created_at: Utc::now(),
            devices: HashMap::new(),
        };
        accounts.insert(email.clone(), acc.clone());
        acc
    };

    store.save().await;
    let token = generate_nonce_hex();
    store.sessions.write().await.insert(token.clone(), email);

    (
        StatusCode::CREATED,
        Json(AuthResponse {
            token,
            user: account.to_public(),
        }),
    )
        .into_response()
}

async fn login_account(
    State(store): State<Arc<AccountStore>>,
    Json(req): Json<LoginAccountRequest>,
) -> impl IntoResponse {
    let email = req.email.trim().to_ascii_lowercase();
    let account = store.accounts.read().await.get(&email).cloned();
    let Some(acc) = account else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(ErrorBody {
                error: "credenciales inválidas".to_string(),
            }),
        )
            .into_response();
    };

    if !verify_password(&req.password, &acc.password_hash) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(ErrorBody {
                error: "credenciales inválidas".to_string(),
            }),
        )
            .into_response();
    }

    let token = generate_nonce_hex();
    store.sessions.write().await.insert(token.clone(), email);

    (
        StatusCode::OK,
        Json(AuthResponse {
            token,
            user: acc.to_public(),
        }),
    )
        .into_response()
}

async fn list_saved_devices(
    State(store): State<Arc<AccountStore>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(email) = store.authenticate_email(&headers).await else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(ErrorBody {
                error: "sesión no válida o expirada".to_string(),
            }),
        )
            .into_response();
    };

    let mut list: Vec<SavedDevice> = store
        .accounts
        .read()
        .await
        .get(&email)
        .map(|a| a.devices.values().cloned().collect())
        .unwrap_or_default();

    list.sort_by(|a, b| {
        b.favorite
            .cmp(&a.favorite)
            .then_with(|| a.group_name.cmp(&b.group_name))
            .then_with(|| a.custom_name.cmp(&b.custom_name))
    });

    (StatusCode::OK, Json(list)).into_response()
}

async fn upsert_saved_device(
    State(store): State<Arc<AccountStore>>,
    headers: HeaderMap,
    Path(device_id): Path<String>,
    Json(req): Json<UpsertSavedDeviceRequest>,
) -> impl IntoResponse {
    let Some(email) = store.authenticate_email(&headers).await else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(ErrorBody {
                error: "sesión no válida o expirada".to_string(),
            }),
        )
            .into_response();
    };
    if let Err(err) = validate_device_id(&device_id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody {
                error: err.to_string(),
            }),
        )
            .into_response();
    }

    let group_name = if req.group_name.trim().is_empty() {
        "General".to_string()
    } else {
        req.group_name.trim().to_string()
    };
    let custom_name = if req.custom_name.trim().is_empty() {
        device_id.clone()
    } else {
        req.custom_name.trim().to_string()
    };

    let saved = SavedDevice {
        device_id: device_id.clone(),
        custom_name,
        group_name,
        favorite: req.favorite,
        notes: req.notes.trim().to_string(),
        updated_at: Utc::now(),
    };

    {
        let mut accounts = store.accounts.write().await;
        if let Some(acc) = accounts.get_mut(&email) {
            acc.devices.insert(device_id, saved.clone());
        } else {
            return (
                StatusCode::NOT_FOUND,
                Json(ErrorBody {
                    error: "cuenta no encontrada".to_string(),
                }),
            )
                .into_response();
        }
    }

    store.save().await;
    (StatusCode::OK, Json(saved)).into_response()
}

async fn delete_saved_device(
    State(store): State<Arc<AccountStore>>,
    headers: HeaderMap,
    Path(device_id): Path<String>,
) -> impl IntoResponse {
    let Some(email) = store.authenticate_email(&headers).await else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(ErrorBody {
                error: "sesión no válida o expirada".to_string(),
            }),
        )
            .into_response();
    };

    {
        let mut accounts = store.accounts.write().await;
        if let Some(acc) = accounts.get_mut(&email) {
            acc.devices.remove(&device_id);
        }
    }

    store.save().await;
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn account_register_login_and_saved_device_crud() {
        let store = AccountStore::new(None);
        let reg = register_account(
            State(store.clone()),
            Json(RegisterAccountRequest {
                email: "roberto@xisdesk.local".to_string(),
                display_name: "Roberto".to_string(),
                password: "PasswordSegura123".to_string(),
            }),
        )
        .await
        .into_response();
        assert_eq!(reg.status(), StatusCode::CREATED);

        let login = login_account(
            State(store.clone()),
            Json(LoginAccountRequest {
                email: "roberto@xisdesk.local".to_string(),
                password: "PasswordSegura123".to_string(),
            }),
        )
        .await
        .into_response();
        assert_eq!(login.status(), StatusCode::OK);

        let bad_login = login_account(
            State(store),
            Json(LoginAccountRequest {
                email: "roberto@xisdesk.local".to_string(),
                password: "incorrecta".to_string(),
            }),
        )
        .await
        .into_response();
        assert_eq!(bad_login.status(), StatusCode::UNAUTHORIZED);
    }
}
