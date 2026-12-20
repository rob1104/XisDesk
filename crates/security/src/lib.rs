//! Primitivas de identidad, verificación y hashing basadas en bibliotecas auditadas.
//! No implementa criptografía propia.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::rngs::OsRng;
use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::Zeroize;

pub type Result<T> = std::result::Result<T, SecurityError>;

#[derive(Debug, Error)]
pub enum SecurityError {
    #[error("firma inválida o corrupta")]
    InvalidSignature,

    #[error("clave pública inválida")]
    InvalidPublicKey,

    #[error("nonce con longitud inválida: {0}")]
    InvalidNonceLength(usize),
}

/// Par de claves Ed25519 persistente de un dispositivo XisDesk.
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

    pub fn public_key_bytes(&self) -> [u8; 32] {
        self.signing_key.verifying_key().to_bytes()
    }

    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing_key.sign(message).to_bytes()
    }

    pub fn verify(public_key: &[u8; 32], message: &[u8], signature_bytes: &[u8; 64]) -> Result<()> {
        let verifying_key =
            VerifyingKey::from_bytes(public_key).map_err(|_| SecurityError::InvalidPublicKey)?;
        let signature = Signature::from_bytes(signature_bytes);
        verifying_key
            .verify(message, &signature)
            .map_err(|_| SecurityError::InvalidSignature)
    }
}

/// Calcula el hash SHA-256 en hexadecimal (p. ej. para integridad de archivos).
pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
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
}
