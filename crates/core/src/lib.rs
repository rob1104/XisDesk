//! Configuración centralizada, branding, errores comunes y tipos de dominio de XisDesk.

pub mod brand;
pub mod config;
pub mod error;
pub mod system;

pub use brand::BrandConfig;
pub use config::{AppConfig, Environment, ServiceEndpoints};
pub use error::{CoreError, Result};
pub use system::SystemInfo;
