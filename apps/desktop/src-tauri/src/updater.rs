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
            manifest
                .portable_url
                .clone()
                .or(manifest.installer_url.clone()),
            manifest
                .sha256_portable
                .clone()
                .or(manifest.sha256_installer.clone()),
        )
    } else {
        (
            manifest
                .installer_url
                .clone()
                .or(manifest.portable_url.clone()),
            manifest
                .sha256_installer
                .clone()
                .or(manifest.sha256_portable.clone()),
        )
    };

    let available = semver_is_newer(&manifest.version, current_version) && download_url.is_some();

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
        use tauri::Manager;

        // Usar carpeta dedicada en %LOCALAPPDATA% en lugar de %TEMP% reduce falsos positivos.
        let updates_dir = app
            .path()
            .app_local_data_dir()
            .map(|p| p.join("updates"))
            .or_else(|_| {
                std::env::var("LOCALAPPDATA").map(|base| {
                    std::path::PathBuf::from(base)
                        .join("XisDesk")
                        .join("updates")
                })
            })
            .unwrap_or_else(|_| std::env::temp_dir().join("XisDesk-updates"));
        std::fs::create_dir_all(&updates_dir)
            .map_err(|e| format!("no se pudo crear carpeta de actualizaciones: {e}"))?;

        if is_portable {
            let current_exe = std::env::current_exe()
                .map_err(|e| format!("no se pudo ubicar exe actual: {e}"))?;
            let new_exe = updates_dir.join(format!("XisDesk-{safe_ver}.exe"));
            std::fs::write(&new_exe, &bytes)
                .map_err(|e| format!("no se pudo guardar actualización portable: {e}"))?;

            // Reemplazo estándar esperando al PID actual (sin cmd.exe oculto con CREATE_NO_WINDOW).
            let pid = std::process::id();
            let esc = |p: &std::path::Path| p.display().to_string().replace('\'', "''");
            let ps_script = format!(
                "Write-Host 'Actualizando XisDesk a v{safe_ver}...'; \
                 Wait-Process -Id {pid} -ErrorAction SilentlyContinue; \
                 Start-Sleep -Milliseconds 400; \
                 Move-Item -LiteralPath '{}' -Destination '{}' -Force; \
                 Start-Process -FilePath '{}'",
                esc(&new_exe),
                esc(&current_exe),
                esc(&current_exe)
            );
            std::process::Command::new("powershell")
                .args(["-NoProfile", "-Command", &ps_script])
                .spawn()
                .map_err(|e| format!("no se pudo iniciar el actualizador: {e}"))?;
        } else {
            let setup_exe = updates_dir.join(format!("XisDesk-Setup-{safe_ver}.exe"));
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
