//! Primitivas de identidad, tickets efímeros firmados, protección anti-replay y hashing.
//! Utiliza únicamente bibliotecas auditadas (`ed25519-dalek`, `sha2`, `rand`, `zeroize`).

use std::collections::HashMap;
use std::fmt::Write as _;

use chrono::Utc;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;
use zeroize::Zeroize;

pub type Result<T> = std::result::Result<T, SecurityError>;

#[derive(Debug, Error)]
pub enum SecurityError {
    #[error("firma inválida o corrupta")]
    InvalidSignature,

    #[error("clave pública inválida")]
    InvalidPublicKey,

    #[error("valor hexadecimal inválido: {0}")]
    InvalidHex(String),

    #[error("ticket expirado")]
    TicketExpired,

    #[error("nonce reutilizado (posible ataque de replay)")]
    ReplayDetected,

    #[error("timestamp fuera de la ventana permitida")]
    TimestampOutOfWindow,

    #[error("clave privada inválida")]
    InvalidSecretKey,

    #[error("error de E/S al persistir claves: {0}")]
    Io(#[from] std::io::Error),

    #[error("error de serialización del ticket: {0}")]
    Serialization(#[from] serde_json::Error),
}

/// Par de claves Ed25519 persistente de un dispositivo o servidor XisDesk.
pub struct DeviceKeypair {
    signing_key: SigningKey,
}

impl DeviceKeypair {
    /// Genera un nuevo par de claves usando el CSPRNG del sistema operativo.
    pub fn generate() -> Self {
        let mut csprng = OsRng;
        let signing_key = SigningKey::generate(&mut csprng);
        Self { signing_key }
    }

    pub fn from_secret_bytes(bytes: &mut [u8; 32]) -> Self {
        let signing_key = SigningKey::from_bytes(bytes);
        bytes.zeroize();
        Self { signing_key }
    }

    /// Carga la clave Ed25519 desde `path` o la genera y guarda si aún no existe.
    /// Nota: en producción Windows se recomienda migrar a DPAPI / Credential Manager.
    pub fn load_or_create(path: &std::path::Path) -> Result<Self> {
        if path.exists() {
            let raw = std::fs::read_to_string(path)?;
            let mut decoded = hex_decode(raw.trim())?;
            let len = decoded.len();
            let mut secret: [u8; 32] = decoded
                .as_slice()
                .try_into()
                .map_err(|_| SecurityError::InvalidSecretKey)?;
            decoded.zeroize();
            if len != 32 {
                return Err(SecurityError::InvalidSecretKey);
            }
            return Ok(Self::from_secret_bytes(&mut secret));
        }

        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }

        let keypair = Self::generate();
        let mut secret = keypair.signing_key.to_bytes();
        let encoded = hex_encode(&secret);
        secret.zeroize();
        std::fs::write(path, encoded)?;
        Ok(keypair)
    }

    pub fn public_key_bytes(&self) -> [u8; 32] {
        self.signing_key.verifying_key().to_bytes()
    }

    pub fn public_key_hex(&self) -> String {
        hex_encode(&self.public_key_bytes())
    }

    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing_key.sign(message).to_bytes()
    }

    pub fn sign_hex(&self, message: &[u8]) -> String {
        hex_encode(&self.sign(message))
    }

    pub fn verify(public_key: &[u8; 32], message: &[u8], signature_bytes: &[u8; 64]) -> Result<()> {
        let verifying_key =
            VerifyingKey::from_bytes(public_key).map_err(|_| SecurityError::InvalidPublicKey)?;
        let signature = Signature::from_bytes(signature_bytes);
        verifying_key
            .verify(message, &signature)
            .map_err(|_| SecurityError::InvalidSignature)
    }

    pub fn verify_hex(public_key_hex: &str, message: &[u8], signature_hex: &str) -> Result<()> {
        let pk_vec = hex_decode(public_key_hex)?;
        let sig_vec = hex_decode(signature_hex)?;
        let pk: [u8; 32] = pk_vec
            .try_into()
            .map_err(|_| SecurityError::InvalidPublicKey)?;
        let sig: [u8; 64] = sig_vec
            .try_into()
            .map_err(|_| SecurityError::InvalidSignature)?;
        Self::verify(&pk, message, &sig)
    }
}

/// Genera un nonce criptográfico de 32 bytes codificado en hexadecimal.
pub fn generate_nonce_hex() -> String {
    let mut nonce = [0u8; 32];
    OsRng.fill_bytes(&mut nonce);
    hex_encode(&nonce)
}

/// Codifica bytes a hexadecimal en minúsculas.
pub fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Decodifica una cadena hexadecimal.
pub fn hex_decode(input: &str) -> Result<Vec<u8>> {
    if input.len() % 2 != 0 {
        return Err(SecurityError::InvalidHex("longitud impar".to_string()));
    }
    let mut out = Vec::with_capacity(input.len() / 2);
    let bytes = input.as_bytes();
    for pair in bytes.chunks_exact(2) {
        let pair_str = std::str::from_utf8(pair)
            .map_err(|_| SecurityError::InvalidHex("bytes no UTF-8".to_string()))?;
        let val = u8::from_str_radix(pair_str, 16)
            .map_err(|_| SecurityError::InvalidHex(format!("par inválido '{pair_str}'")))?;
        out.push(val);
    }
    Ok(out)
}

/// Calcula el hash SHA-256 en hexadecimal (p. ej. para integridad de archivos).
pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex_encode(&hasher.finalize())
}

/// Payload de un ticket efímero de sesión/relay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketClaims {
    pub session_id: Uuid,
    pub device_id: String,
    pub role: String,
    pub nonce_hex: String,
    pub issued_at: i64,
    pub expires_at: i64,
}

/// Ticket firmado con Ed25519 por `servers/identity` o `servers/signaling`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedTicket {
    pub claims: TicketClaims,
    pub signature_hex: String,
}

impl SignedTicket {
    pub fn issue(
        signer: &DeviceKeypair,
        session_id: Uuid,
        device_id: String,
        role: String,
        ttl_secs: i64,
    ) -> Result<Self> {
        let now = Utc::now().timestamp();
        let claims = TicketClaims {
            session_id,
            device_id,
            role,
            nonce_hex: generate_nonce_hex(),
            issued_at: now,
            expires_at: now + ttl_secs,
        };
        let payload = serde_json::to_vec(&claims)?;
        let signature_hex = signer.sign_hex(&payload);
        Ok(Self {
            claims,
            signature_hex,
        })
    }

    pub fn verify(&self, issuer_pubkey_hex: &str, now_unix: i64) -> Result<()> {
        if now_unix > self.claims.expires_at {
            return Err(SecurityError::TicketExpired);
        }
        let payload = serde_json::to_vec(&self.claims)?;
        DeviceKeypair::verify_hex(issuer_pubkey_hex, &payload, &self.signature_hex)
    }

    pub fn to_compact_string(&self) -> Result<String> {
        let raw = serde_json::to_vec(self)?;
        Ok(hex_encode(&raw))
    }

    pub fn from_compact_string(encoded: &str) -> Result<Self> {
        let raw = hex_decode(encoded)?;
        Ok(serde_json::from_slice(&raw)?)
    }
}

/// Protección anti-replay en memoria basada en ventana temporal y nonces vistos.
#[derive(Debug, Default)]
pub struct ReplayGuard {
    seen: HashMap<String, i64>,
    max_skew_secs: i64,
}

impl ReplayGuard {
    pub fn new(max_skew_secs: i64) -> Self {
        Self {
            seen: HashMap::new(),
            max_skew_secs,
        }
    }

    /// Valida timestamp y unicidad del nonce, limpiando entradas expiradas.
    pub fn check_and_record(&mut self, nonce: &str, timestamp_unix: i64, now: i64) -> Result<()> {
        let cutoff = now - self.max_skew_secs;
        self.seen.retain(|_, ts| *ts >= cutoff);

        if (now - timestamp_unix).abs() > self.max_skew_secs {
            return Err(SecurityError::TimestampOutOfWindow);
        }
        if self.seen.contains_key(nonce) {
            return Err(SecurityError::ReplayDetected);
        }
        self.seen.insert(nonce.to_string(), timestamp_unix);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ed25519_sign_and_verify() -> Result<()> {
        let kp = DeviceKeypair::generate();
        let pubkey = kp.public_key_bytes();
        let msg = b"xisdesk-session-challenge";
        let sig = kp.sign(msg);

        DeviceKeypair::verify(&pubkey, msg, &sig)?;
        assert!(DeviceKeypair::verify(&pubkey, b"tampered", &sig).is_err());
        Ok(())
    }

    #[test]
    fn sha256_known_vector() {
        assert_eq!(
            sha256_hex(b"hello"),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    #[test]
    fn signed_ticket_roundtrip_and_expiry() -> Result<()> {
        let issuer = DeviceKeypair::generate();
        let ticket = SignedTicket::issue(
            &issuer,
            Uuid::now_v7(),
            "482910374".to_string(),
            "controller".to_string(),
            60,
        )?;
        let compact = ticket.to_compact_string()?;
        let parsed = SignedTicket::from_compact_string(&compact)?;
        let now = Utc::now().timestamp();
        parsed.verify(&issuer.public_key_hex(), now)?;
        assert!(matches!(
            parsed.verify(&issuer.public_key_hex(), now + 120),
            Err(SecurityError::TicketExpired)
        ));
        Ok(())
    }

    #[test]
    fn replay_guard_blocks_duplicate_and_stale_nonce() -> Result<()> {
        let mut guard = ReplayGuard::new(60);
        let now = 1_700_000_000;
        guard.check_and_record("nonce-1", now, now)?;
        assert!(matches!(
            guard.check_and_record("nonce-1", now, now),
            Err(SecurityError::ReplayDetected)
        ));
        assert!(matches!(
            guard.check_and_record("nonce-2", now - 120, now),
            Err(SecurityError::TimestampOutOfWindow)
        ));
        Ok(())
    }

    #[test]
    fn update_manifest_verifies_signature_and_artifact_hash() -> Result<()> {
        let release_key = DeviceKeypair::generate();
        let artifact = b"xisdesk-0.8.0-x64-setup.exe-bytes";
        let manifest = UpdateManifest::sign(
            &release_key,
            "0.8.0".to_string(),
            "stable".to_string(),
            "windows-x86_64".to_string(),
            "https://updates.xisdesk.local/xisdesk-0.8.0.exe".to_string(),
            artifact,
        )?;

        verify_update_manifest(&manifest, artifact, &release_key.public_key_hex())?;
        assert!(verify_update_manifest(
            &manifest,
            b"tampered-binary",
            &release_key.public_key_hex()
        )
        .is_err());
        Ok(())
    }
}

/// Manifiesto de actualización firmado criptográficamente con Ed25519.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    pub channel: String,
    pub platform: String,
    pub download_url: String,
    pub sha256_hex: String,
    pub signature_hex: String,
}

impl UpdateManifest {
    fn canonical_message(
        version: &str,
        channel: &str,
        platform: &str,
        download_url: &str,
        sha256_hex: &str,
    ) -> String {
        format!("{version}|{channel}|{platform}|{download_url}|{sha256_hex}")
    }

    pub fn sign(
        signer: &DeviceKeypair,
        version: String,
        channel: String,
        platform: String,
        download_url: String,
        artifact_bytes: &[u8],
    ) -> Result<Self> {
        let hash = sha256_hex(artifact_bytes);
        let msg = Self::canonical_message(&version, &channel, &platform, &download_url, &hash);
        let signature_hex = signer.sign_hex(msg.as_bytes());
        Ok(Self {
            version,
            channel,
            platform,
            download_url,
            sha256_hex: hash,
            signature_hex,
        })
    }
}

/// Verifica la firma Ed25519 del manifiesto y el hash SHA-256 del artefacto descargado.
pub fn verify_update_manifest(
    manifest: &UpdateManifest,
    artifact_bytes: &[u8],
    trusted_pubkey_hex: &str,
) -> Result<()> {
    let msg = UpdateManifest::canonical_message(
        &manifest.version,
        &manifest.channel,
        &manifest.platform,
        &manifest.download_url,
        &manifest.sha256_hex,
    );
    DeviceKeypair::verify_hex(trusted_pubkey_hex, msg.as_bytes(), &manifest.signature_hex)?;

    let actual_hash = sha256_hex(artifact_bytes);
    if actual_hash != manifest.sha256_hex {
        return Err(SecurityError::InvalidSignature);
    }
    Ok(())
}

/// Genera un hash seguro de contraseña usando **Argon2id** con sal aleatoria del SO.
pub fn hash_password(password: &str) -> Result<String> {
    use argon2::password_hash::{PasswordHasher, SaltString};
    use argon2::Argon2;

    if password.is_empty() {
        return Err(SecurityError::InvalidSecretKey);
    }
    let salt = SaltString::generate(&mut OsRng);
    let argon2 = Argon2::default();
    let hash = argon2
        .hash_password(password.as_bytes(), &salt)
        .map_err(|_| SecurityError::InvalidSecretKey)?;
    Ok(hash.to_string())
}

/// Verifica una contraseña en texto plano contra un hash **Argon2id** almacenado.
pub fn verify_password(password: &str, phc_hash: &str) -> bool {
    use argon2::password_hash::{PasswordHash, PasswordVerifier};
    use argon2::Argon2;

    let Ok(parsed_hash) = PasswordHash::new(phc_hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed_hash)
        .is_ok()
}

#[cfg(test)]
mod password_tests {
    use super::*;

    #[test]
    fn argon2id_hashes_and_verifies_password() -> Result<()> {
        let hash = hash_password("S3cur3-XisDesk!")?;
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_password("S3cur3-XisDesk!", &hash));
        assert!(!verify_password("wrong-password", &hash));
        Ok(())
    }
}

/// Calculador SHA-256 en streaming para archivos de cualquier tamaño sin cargarlos en RAM.
#[derive(Debug, Default)]
pub struct StreamingSha256 {
    hasher: Sha256,
}

impl StreamingSha256 {
    pub fn new() -> Self {
        Self {
            hasher: Sha256::new(),
        }
    }

    pub fn update(&mut self, bytes: &[u8]) {
        self.hasher.update(bytes);
    }

    pub fn finalize_hex(self) -> String {
        hex_encode(&self.hasher.finalize())
    }
}

/// Calcula el SHA-256 hexadecimal de un archivo en disco leyendo en bloques de 1 MiB.
pub fn sha256_file_hex(path: &std::path::Path) -> Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = StreamingSha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize_hex())
}
