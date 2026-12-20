#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::Mutex;

use tauri::{Manager, State};
use xisdesk_core::{AppConfig, BrandConfig, SystemInfo};
use xisdesk_device::{normalize_device_id, DeviceIdentity};

pub struct AppState {
    pub brand: BrandConfig,
    pub config: AppConfig,
    pub identity: Mutex<DeviceIdentity>,
}

#[tauri::command]
fn get_brand_config(state: State<'_, AppState>) -> BrandConfig {
    state.brand.clone()
}

#[tauri::command]
fn get_device_info(state: State<'_, AppState>) -> Result<DeviceIdentity, String> {
    let guard = state
        .identity
        .lock()
        .map_err(|_| "no se pudo acceder al estado de identidad".to_string())?;
    Ok(guard.clone())
}

#[tauri::command]
fn get_system_info() -> SystemInfo {
    SystemInfo::collect()
}

#[tauri::command]
fn get_service_endpoints(state: State<'_, AppState>) -> AppConfig {
    state.config.clone()
}

#[tauri::command]
fn validate_remote_id(remote_id: String) -> Result<String, String> {
    normalize_device_id(&remote_id).map_err(|err| err.to_string())
}

fn identity_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|err| format!("no se pudo resolver el directorio de configuración: {err}"))?;
    Ok(dir.join("device_identity.json"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();

    let result = tauri::Builder::default()
        .setup(|app| {
            let brand = BrandConfig::default();
            let config = AppConfig::from_env().unwrap_or_default();
            let path = identity_path(app.handle())?;
            let identity = DeviceIdentity::load_or_create(&path)
                .map_err(|err| format!("error al inicializar identidad de dispositivo: {err}"))?;

            tracing::info!(
                product = %brand.product_name,
                device_id = %identity.device_id,
                "XisDesk iniciado"
            );

            app.manage(AppState {
                brand,
                config,
                identity: Mutex::new(identity),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_brand_config,
            get_device_info,
            get_system_info,
            get_service_endpoints,
            validate_remote_id
        ])
        .run(tauri::generate_context!());

    if let Err(err) = result {
        tracing::error!(error = %err, "error fatal al ejecutar XisDesk");
    }
}
