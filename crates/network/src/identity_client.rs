//! Cliente HTTP/TLS 1.3 para `servers/identity` (dispositivos, cuentas y dispositivos guardados).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use xisdesk_security::{generate_nonce_hex, DeviceKeypair};

use crate::{NetworkError, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterDevicePayload {
    pub device_id: String,
    pub display_name: String,
    pub public_key_hex: String,
    pub os_name: String,
    pub client_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DevicePublicRecord {
    pub device_id: String,
    pub display_name: String,
    pub public_key_hex: String,
    pub os_name: String,
    pub client_version: String,
    pub revoked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RegisterResponse {
    device: DevicePublicRecord,
}

#[derive(Debug, Clone, Serialize)]
struct IssueTokenPayload {
    device_id: String,
    nonce_hex: String,
    timestamp_unix: i64,
    signature_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssuedToken {
    pub access_token: String,
    pub expires_in_secs: i64,
    pub issuer_pubkey_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountPublic {
    pub user_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountAuthResponse {
    pub token: String,
    pub user: AccountPublic,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateReleaseManifest {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub sha256_portable: Option<String>,
    #[serde(default)]
    pub portable_url: Option<String>,
    #[serde(default)]
    pub sha256_installer: Option<String>,
    #[serde(default)]
    pub installer_url: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedDeviceRecord {
    pub device_id: String,
    pub custom_name: String,
    pub group_name: String,
    pub favorite: bool,
    pub notes: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertSavedDevicePayload {
    pub custom_name: String,
    pub group_name: String,
    pub favorite: bool,
    pub notes: String,
}

#[derive(Debug, Clone)]
pub struct IdentityClient {
    base_url: String,
    http: reqwest::Client,
}

impl IdentityClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        let base_url = base_url.into().trim_end_matches('/').to_string();
        Self {
            base_url,
            http: reqwest::Client::new(),
        }
    }

    pub async fn register_device(
        &self,
        payload: &RegisterDevicePayload,
    ) -> Result<DevicePublicRecord> {
        let url = format!("{}/v1/devices/register", self.base_url);
        let resp = self
            .http
            .post(&url)
            .json(payload)
            .send()
            .await
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(NetworkError::Protocol(format!(
                "identity register falló ({status}): {text}"
            )));
        }

        let body: RegisterResponse = resp
            .json()
            .await
            .map_err(|e| NetworkError::Protocol(e.to_string()))?;
        Ok(body.device)
    }

    pub async fn get_device(&self, device_id: &str) -> Result<DevicePublicRecord> {
        let url = format!("{}/v1/devices/{device_id}", self.base_url);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(NetworkError::Protocol(format!(
                "identity get_device falló ({status}): {text}"
            )));
        }

        resp.json()
            .await
            .map_err(|e| NetworkError::Protocol(e.to_string()))
    }

    pub async fn issue_token(
        &self,
        device_id: &str,
        keypair: &DeviceKeypair,
    ) -> Result<IssuedToken> {
        let nonce_hex = generate_nonce_hex();
        let timestamp_unix = Utc::now().timestamp();
        let challenge = format!("{device_id}:{nonce_hex}:{timestamp_unix}");
        let signature_hex = keypair.sign_hex(challenge.as_bytes());

        let url = format!("{}/v1/tokens/issue", self.base_url);
        let resp = self
            .http
            .post(&url)
            .json(&IssueTokenPayload {
                device_id: device_id.to_string(),
                nonce_hex,
                timestamp_unix,
                signature_hex,
            })
            .send()
            .await
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(NetworkError::Protocol(format!(
                "identity issue_token falló ({status}): {text}"
            )));
        }

        resp.json()
            .await
            .map_err(|e| NetworkError::Protocol(e.to_string()))
    }

    pub async fn account_register(
        &self,
        email: &str,
        display_name: &str,
        password: &str,
    ) -> Result<AccountAuthResponse> {
        let url = format!("{}/v1/accounts/register", self.base_url);
        let resp = self
            .http
            .post(&url)
            .json(&serde_json::json!({
                "email": email,
                "display_name": display_name,
                "password": password,
            }))
            .send()
            .await
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(NetworkError::Protocol(format!(
                "registro de cuenta falló ({status}): {text}"
            )));
        }

        resp.json()
            .await
            .map_err(|e| NetworkError::Protocol(e.to_string()))
    }

    pub async fn account_login(&self, email: &str, password: &str) -> Result<AccountAuthResponse> {
        let url = format!("{}/v1/accounts/login", self.base_url);
        let resp = self
            .http
            .post(&url)
            .json(&serde_json::json!({
                "email": email,
                "password": password,
            }))
            .send()
            .await
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(NetworkError::Protocol(format!(
                "inicio de sesión falló ({status}): {text}"
            )));
        }

        resp.json()
            .await
            .map_err(|e| NetworkError::Protocol(e.to_string()))
    }

    pub async fn list_saved_devices(&self, token: &str) -> Result<Vec<SavedDeviceRecord>> {
        let url = format!("{}/v1/accounts/me/devices", self.base_url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(NetworkError::Protocol(format!(
                "no se pudieron cargar los dispositivos ({status}): {text}"
            )));
        }

        resp.json()
            .await
            .map_err(|e| NetworkError::Protocol(e.to_string()))
    }

    pub async fn upsert_saved_device(
        &self,
        token: &str,
        device_id: &str,
        payload: &UpsertSavedDevicePayload,
    ) -> Result<SavedDeviceRecord> {
        let url = format!("{}/v1/accounts/me/devices/{device_id}", self.base_url);
        let resp = self
            .http
            .put(&url)
            .bearer_auth(token)
            .json(payload)
            .send()
            .await
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(NetworkError::Protocol(format!(
                "no se pudo guardar el dispositivo ({status}): {text}"
            )));
        }

        resp.json()
            .await
            .map_err(|e| NetworkError::Protocol(e.to_string()))
    }

    pub async fn delete_saved_device(&self, token: &str, device_id: &str) -> Result<()> {
        let url = format!("{}/v1/accounts/me/devices/{device_id}", self.base_url);
        let resp = self
            .http
            .delete(&url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(NetworkError::Protocol(format!(
                "no se pudo eliminar el dispositivo ({status}): {text}"
            )));
        }

        Ok(())
    }

    pub async fn fetch_latest_update(&self) -> Result<Option<UpdateReleaseManifest>> {
        let url = format!("{}/v1/updates/latest", self.base_url);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(NetworkError::Protocol(format!(
                "no se pudo consultar actualizaciones ({status}): {text}"
            )));
        }

        let manifest = resp
            .json::<UpdateReleaseManifest>()
            .await
            .map_err(|e| NetworkError::Protocol(e.to_string()))?;
        Ok(Some(manifest))
    }

    pub async fn download_update_bytes(&self, url_or_path: &str) -> Result<Vec<u8>> {
        let full_url = if url_or_path.starts_with("http://") || url_or_path.starts_with("https://")
        {
            url_or_path.to_string()
        } else {
            format!("{}/{}", self.base_url, url_or_path.trim_start_matches('/'))
        };

        let resp = self
            .http
            .get(&full_url)
            .send()
            .await
            .map_err(|e| NetworkError::ConnectFailed(e.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            return Err(NetworkError::Protocol(format!(
                "descarga de actualización falló ({status})"
            )));
        }

        let bytes = resp
            .bytes()
            .await
            .map_err(|e| NetworkError::Protocol(e.to_string()))?;
        Ok(bytes.to_vec())
    }
}
