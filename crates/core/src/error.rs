//! Errores tipados compartidos para el núcleo de XisDesk.

use thiserror::Error;

pub type Result<T> = std::result::Result<T, CoreError>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("error de configuración: {0}")]
    Config(String),

    #[error("error de entrada/salida: {0}")]
    Io(#[from] std::io::Error),

    #[error("error de serialización JSON: {0}")]
    Json(#[from] serde_json::Error),

    #[error("error de deserialización TOML: {0}")]
    TomlDe(#[from] toml::de::Error),

    #[error("valor inválido: {0}")]
    InvalidInput(String),
}
