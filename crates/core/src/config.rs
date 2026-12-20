//! Configuración por entorno para cliente y servicios.

use std::env;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    Development,
    Staging,
    Production,
}

impl Environment {
    pub fn parse_env(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "development" | "dev" => Ok(Self::Development),
            "staging" | "stage" => Ok(Self::Staging),
            "production" | "prod" => Ok(Self::Production),
            other => Err(CoreError::Config(format!(
                "entorno no válido '{other}' (esperado: development, staging o production)"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceEndpoints {
    pub identity_url: String,
    pub signaling_url: String,
    pub relay_addr: String,
    pub api_url: String,
}

impl Default for ServiceEndpoints {
    fn default() -> Self {
        Self {
            identity_url: "https://identity.xisdesk.local:8443".to_string(),
            signaling_url: "wss://signaling.xisdesk.local:8444/ws".to_string(),
            relay_addr: "relay.xisdesk.local:4433".to_string(),
            api_url: "https://api.xisdesk.local:8445".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    pub environment: Environment,
    pub log_level: String,
    pub alpn: String,
    pub endpoints: ServiceEndpoints,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            environment: Environment::Development,
            log_level: "info".to_string(),
            alpn: "xisdesk/1".to_string(),
            endpoints: ServiceEndpoints::default(),
        }
    }
}

impl AppConfig {
    /// Carga la configuración tomando valores por defecto y sobrescribiendo con variables `XISDESK_*`.
    pub fn from_env() -> Result<Self> {
        let mut cfg = Self::default();

        if let Ok(raw_env) = env::var("XISDESK_ENV") {
            cfg.environment = Environment::parse_env(&raw_env)?;
        }
        if let Ok(log_level) = env::var("XISDESK_LOG_LEVEL") {
            if !log_level.trim().is_empty() {
                cfg.log_level = log_level.trim().to_string();
            }
        }
        if let Ok(alpn) = env::var("XISDESK_ALPN") {
            if !alpn.trim().is_empty() {
                cfg.alpn = alpn.trim().to_string();
            }
        }
        if let Ok(url) = env::var("XISDESK_IDENTITY_URL") {
            cfg.endpoints.identity_url = url;
        }
        if let Ok(url) = env::var("XISDESK_SIGNALING_URL") {
            cfg.endpoints.signaling_url = url;
        }
        if let Ok(addr) = env::var("XISDESK_RELAY_ADDR") {
            cfg.endpoints.relay_addr = addr;
        }
        if let Ok(url) = env::var("XISDESK_API_URL") {
            cfg.endpoints.api_url = url;
        }

        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<()> {
        if self.alpn.is_empty() {
            return Err(CoreError::Config("ALPN no puede estar vacío".to_string()));
        }
        if !self.endpoints.identity_url.starts_with("https://")
            && self.environment == Environment::Production
        {
            return Err(CoreError::Config(
                "identity_url debe usar https:// en producción".to_string(),
            ));
        }
        if !self.endpoints.signaling_url.starts_with("wss://")
            && self.environment == Environment::Production
        {
            return Err(CoreError::Config(
                "signaling_url debe usar wss:// en producción".to_string(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_environment_values() -> Result<()> {
        assert_eq!(Environment::parse_env("dev")?, Environment::Development);
        assert_eq!(
            Environment::parse_env("PRODUCTION")?,
            Environment::Production
        );
        assert!(Environment::parse_env("invalid").is_err());
        Ok(())
    }

    #[test]
    fn production_requires_tls_urls() {
        let mut cfg = AppConfig {
            environment: Environment::Production,
            ..AppConfig::default()
        };
        cfg.endpoints.identity_url = "http://insecure.local".to_string();
        assert!(cfg.validate().is_err());
    }
}
