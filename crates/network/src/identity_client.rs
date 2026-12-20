//! Cliente HTTP/TLS 1.3 para `servers/identity`.

use chrono::Utc;
use serde::{Deserialize, Serialize};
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
}
