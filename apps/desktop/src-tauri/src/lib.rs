#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::Mutex;

use tauri::{Manager, State};
use xisdesk_core::{AppConfig, BrandConfig, SystemInfo};
use xisdesk_device::{normalize_device_id, DeviceIdentity};
use xisdesk_network::{DevicePublicRecord, IdentityClient, RegisterDevicePayload};
use xisdesk_security::DeviceKeypair;

pub struct AppState {
    pub brand: BrandConfig,
    pub config: AppConfig,
    pub identity: Mutex<DeviceIdentity>,
    pub keypair: DeviceKeypair,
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

#[tauri::command]
async fn register_device_online(
    state: State<'_, AppState>,
    identity_url: Option<String>,
) -> Result<DevicePublicRecord, String> {
    let (device_id, display_name, os_name, client_version) = {
        let guard = state
            .identity
            .lock()
            .map_err(|_| "no se pudo acceder al estado de identidad".to_string())?;
        (
            guard.device_id.clone(),
            guard.display_name.clone(),
            guard.system.os_name.clone(),
            guard.system.client_version.clone(),
        )
    };

    let url = identity_url.unwrap_or_else(|| state.config.endpoints.identity_url.clone());
    let client = IdentityClient::new(url);
    let payload = RegisterDevicePayload {
        device_id,
        display_name,
        public_key_hex: state.keypair.public_key_hex(),
        os_name,
        client_version,
    };

    client
        .register_device(&payload)
        .await
        .map_err(|err| err.to_string())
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
            let keypair = DeviceKeypair::generate();

            tracing::info!(
                product = %brand.product_name,
                device_id = %identity.device_id,
                pubkey = %keypair.public_key_hex(),
                "XisDesk iniciado"
            );

            app.manage(AppState {
                brand,
                config,
                identity: Mutex::new(identity),
                keypair,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_brand_config,
            get_device_info,
            get_system_info,
            get_service_endpoints,
            validate_remote_id,
            register_device_online
        ])
        .run(tauri::generate_context!());

    if let Err(err) = result {
        tracing::error!(error = %err, "error fatal al ejecutar XisDesk");
    }
}
