//! Configuración centralizada de identidad visual y marca.

use serde::{Deserialize, Serialize};

/// Identidad visual configurable de la aplicación.
/// Ningún color, nombre de producto o fabricante debe dispersarse fuera de esta estructura.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrandConfig {
    pub product_name: String,
    pub vendor_name: String,
    pub version: String,
    pub app_id: String,
    pub tagline: String,
    pub primary_color: String,
    pub secondary_color: String,
    pub accent_color: String,
    pub dark_surface: String,
    pub light_surface: String,
    pub default_theme: ThemeMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    Dark,
    System,
}

impl Default for BrandConfig {
    fn default() -> Self {
        Self {
            product_name: "XisDesk".to_string(),
            vendor_name: "XisDesk".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            app_id: "com.xisdesk.desktop".to_string(),
            tagline: "Acceso y asistencia remota empresarial".to_string(),
            primary_color: "#2563EB".to_string(),
            secondary_color: "#0F172A".to_string(),
            accent_color: "#06B6D4".to_string(),
            dark_surface: "#0B1120".to_string(),
            light_surface: "#F8FAFC".to_string(),
            default_theme: ThemeMode::Dark,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_brand_is_xisdesk() {
        let brand = BrandConfig::default();
        assert_eq!(brand.product_name, "XisDesk");
        assert_eq!(brand.default_theme, ThemeMode::Dark);
    }
}
