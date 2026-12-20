//! Auto-actualizador de XisDesk para instalaciones NSIS y ejecutables portables en Windows.

use serde::Serialize;
use tauri::AppHandle;
use xisdesk_network::IdentityClient;
use xisdesk_security::sha256_hex;

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheckResult {
    pub available: bool,
    pub current_version: String,
    pub latest_version: String,
    pub notes: String,
    pub is_portable: bool,
    pub download_url: Option<String>,
    pub expected_sha256: Option<String>,
}

/// Compara dos versiones semánticas `MAJOR.MINOR.PATCH` y devuelve `true` si `remote > current`.
pub fn semver_is_newer(remote: &str, current: &str) -> bool {
    let parse = |s: &str| -> (u64, u64, u64) {
        let mut parts = s.trim().trim_start_matches('v').split('.');
        let major = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let minor = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let patch = parts
            .next()
            .and_then(|p| p.split('-').next())
            .and_then(|p| p.parse().ok())
            .unwrap_or(0);
        (major, minor, patch)
    };
    parse(remote) > parse(current)
}

/// Detecta si el cliente corre en modo portable (sin `uninstall.exe` ni carpeta de instalación).
pub fn detect_is_portable() -> bool {
    let Ok(exe_path) = std::env::current_exe() else {
        return true;
    };
    let lower = exe_path.to_string_lossy().to_ascii_lowercase();
    if lower.contains("\\program files\\") || lower.contains("\\program files (x86)\\") {
        return false;
    }
    if let Some(dir) = exe_path.parent() {
        if dir.join("uninstall.exe").exists() {
            return false;
        }
    }
    true
}

pub async fn check_for_update_impl(
    identity_url: &str,
    current_version: &str,
) -> Result<UpdateCheckResult, String> {
    let is_portable = detect_is_portable();
    let client = IdentityClient::new(identity_url.to_string());
    let Some(manifest) = client
        .fetch_latest_update()
        .await
        .map_err(|e| e.to_string())?
    else {
        return Ok(UpdateCheckResult {
            available: false,
            current_version: current_version.to_string(),
            latest_version: current_version.to_string(),
            notes: String::new(),
            is_portable,
            download_url: None,
            expected_sha256: None,
        });
    };

    let (download_url, expected_sha256) = if is_portable {
        (
            manifest.portable_url.clone().or(manifest.installer_url.clone()),
            manifest
                .sha256_portable
                .clone()
                .or(manifest.sha256_installer.clone()),
        )
    } else {
        (
            manifest.installer_url.clone().or(manifest.portable_url.clone()),
            manifest
                .sha256_installer
                .clone()
                .or(manifest.sha256_portable.clone()),
        )
    };

    let available =
        semver_is_newer(&manifest.version, current_version) && download_url.is_some();

    Ok(UpdateCheckResult {
        available,
        current_version: current_version.to_string(),
        latest_version: manifest.version,
        notes: manifest.notes,
        is_portable,
        download_url,
        expected_sha256,
    })
}

pub async fn install_update_impl(
    app: &AppHandle,
    identity_url: &str,
    download_url: &str,
    expected_sha256: Option<&str>,
    latest_version: &str,
    is_portable: bool,
) -> Result<(), String> {
    let client = IdentityClient::new(identity_url.to_string());
    let bytes = client
        .download_update_bytes(download_url)
        .await
        .map_err(|e| e.to_string())?;

    if let Some(expected) = expected_sha256.filter(|s| !s.trim().is_empty()) {
        let actual = sha256_hex(&bytes);
        if !actual.eq_ignore_ascii_case(expected.trim()) {
            return Err(format!(
                "verificación SHA-256 falló (esperado {}, obtenido {actual})",
                expected.trim()
            ));
        }
    }

    let safe_ver: String = latest_version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        .collect();

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let temp_dir = std::env::temp_dir();
        if is_portable {
            let current_exe =
                std::env::current_exe().map_err(|e| format!("no se pudo ubicar exe actual: {e}"))?;
            let new_exe = temp_dir.join(format!("xisdesk-portable-{safe_ver}.exe"));
            std::fs::write(&new_exe, &bytes)
                .map_err(|e| format!("no se pudo guardar actualización portable: {e}"))?;

            let script = format!(
                "timeout /t 2 /nobreak >nul & move /Y \"{}\" \"{}\" & start \"\" \"{}\"",
                new_exe.display(),
                current_exe.display(),
                current_exe.display()
            );
            std::process::Command::new("cmd")
                .args(["/C", &script])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .map_err(|e| format!("no se pudo iniciar reemplazo portable: {e}"))?;
        } else {
            let setup_exe = temp_dir.join(format!("XisDesk-Setup-{safe_ver}.exe"));
            std::fs::write(&setup_exe, &bytes)
                .map_err(|e| format!("no se pudo guardar instalador: {e}"))?;

            std::process::Command::new(&setup_exe)
                .spawn()
                .map_err(|e| format!("no se pudo ejecutar el instalador: {e}"))?;
        }

        app.exit(0);
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, safe_ver, is_portable);
        Err("la auto-actualización automática solo está disponible en Windows".to_string())
    }
}
