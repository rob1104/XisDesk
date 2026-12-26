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

/// Elimina en silencio el binario anterior (`*.exe.old`) que quedó tras una auto-actualización portable.
pub fn cleanup_old_portable_exe() {
    #[cfg(target_os = "windows")]
    if let Ok(exe_path) = std::env::current_exe() {
        let old_path = exe_path.with_extension("exe.old");
        if old_path.exists() {
            let _ = std::fs::remove_file(&old_path);
        }
        let new_path = exe_path.with_extension("exe.new");
        if new_path.exists() {
            let _ = std::fs::remove_file(&new_path);
        }
    }
}

/// Reemplaza el ejecutable portable actual en su misma carpeta y ruta sin usar `cmd.exe` ni `powershell.exe`.
/// Windows permite renombrar un `.exe` en ejecución, así que hacemos:
/// 1) Escribir el binario verificado en `<exe>.new`.
/// 2) Renombrar `<exe>` -> `<exe>.old`.
/// 3) Renombrar `<exe>.new` -> `<exe>`.
/// 4) Iniciar el nuevo `<exe>` y cerrar el proceso actual (con rollback automático si falla).
#[cfg(target_os = "windows")]
fn replace_portable_in_place(app: &AppHandle, bytes: &[u8]) -> Result<(), String> {
    let current_exe = std::env::current_exe()
        .map_err(|e| format!("no se pudo obtener la ruta del ejecutable actual: {e}"))?;
    let new_exe = current_exe.with_extension("exe.new");
    let old_exe = current_exe.with_extension("exe.old");

    if old_exe.exists() {
        let _ = std::fs::remove_file(&old_exe);
    }
    if new_exe.exists() {
        let _ = std::fs::remove_file(&new_exe);
    }

    std::fs::write(&new_exe, bytes).map_err(|e| {
        format!("no se pudo escribir el nuevo ejecutable en la carpeta portable: {e}")
    })?;

    if let Err(e) = std::fs::rename(&current_exe, &old_exe) {
        let _ = std::fs::remove_file(&new_exe);
        return Err(format!("no se pudo renombrar el ejecutable actual: {e}"));
    }

    if let Err(e) = std::fs::rename(&new_exe, &current_exe) {
        // Revertir para no dejar la carpeta sin ejecutable.
        let _ = std::fs::rename(&old_exe, &current_exe);
        let _ = std::fs::remove_file(&new_exe);
        return Err(format!("no se pudo activar la nueva versión: {e}"));
    }

    match std::process::Command::new(&current_exe)
        .arg("--updated")
        .spawn()
    {
        Ok(_) => {
            app.exit(0);
            Ok(())
        }
        Err(e) => {
            // Revertir si Windows impidió iniciar el nuevo binario.
            let _ = std::fs::rename(&current_exe, &new_exe);
            let _ = std::fs::rename(&old_exe, &current_exe);
            let _ = std::fs::remove_file(&new_exe);
            Err(format!(
                "no se pudo reiniciar el ejecutable actualizado: {e}"
            ))
        }
    }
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

        // Modo portable: reemplazarse a sí mismo en la misma carpeta y ruta, cerrarse y reabrirse.
        if is_portable {
            match replace_portable_in_place(app, &bytes) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        "reemplazo portable en sitio falló; usando respaldo en Descargas"
                    );
                }
            }
        }

        // Instalador NSIS: guardar en TEMP (sin ensuciar Descargas) y lanzar elevado con /P /R
        // (modo pasivo sin preguntar por desinstalar + relanzar automáticamente al terminar).
        // Para respaldo portable (si la carpeta es de solo lectura), guardar en Descargas.
        let updates_dir = if is_portable {
            app.path()
                .download_dir()
                .or_else(|_| app.path().app_local_data_dir())
                .unwrap_or_else(|_| std::env::temp_dir())
        } else {
            std::env::temp_dir()
        };
        std::fs::create_dir_all(&updates_dir)
            .map_err(|e| format!("no se pudo acceder a la carpeta temporal: {e}"))?;

        let target_exe = if is_portable {
            updates_dir.join(format!("XisDesk-{safe_ver}.exe"))
        } else {
            updates_dir.join(format!("XisDesk-Setup-{safe_ver}.exe"))
        };

        std::fs::write(&target_exe, &bytes)
            .map_err(|e| format!("no se pudo guardar la actualización: {e}"))?;

        if !is_portable {
            match xisdesk_platform_windows::launch_exe_elevated(&target_exe, "/P /R", true) {
                Ok(()) => {
                    app.exit(0);
                    return Ok(());
                }
                Err(_) => {
                    // Respaldo: copiar a Descargas y seleccionar en el Explorador si el usuario canceló UAC.
                    let dl_dir = app
                        .path()
                        .download_dir()
                        .unwrap_or_else(|_| updates_dir.clone());
                    let fallback = dl_dir.join(format!("XisDesk-Setup-{safe_ver}.exe"));
                    let _ = std::fs::copy(&target_exe, &fallback);
                    let show_path = if fallback.exists() {
                        &fallback
                    } else {
                        &target_exe
                    };
                    let _ = std::process::Command::new("explorer")
                        .arg(format!("/select,{}", show_path.display()))
                        .spawn();
                    return Err(format!(
                        "Actualización lista en {} (ejecútala manualmente si cancelaste el permiso de Windows).",
                        show_path.display()
                    ));
                }
            }
        }

        match std::process::Command::new(&target_exe)
            .arg("--updated")
            .spawn()
        {
            Ok(_) => {
                app.exit(0);
                Ok(())
            }
            Err(_) => {
                let _ = std::process::Command::new("explorer")
                    .arg(format!("/select,{}", target_exe.display()))
                    .spawn();
                Err(format!(
                    "Actualización descargada en {} (ábrela manualmente si el antivirus pidió confirmación).",
                    target_exe.display()
                ))
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, safe_ver, is_portable);
        Err("la auto-actualización automática solo está disponible en Windows".to_string())
    }
}
