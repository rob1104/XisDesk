//! Endpoints de distribución de actualizaciones para clientes XisDesk (instalable y portable).

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateReleaseManifest {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub sha256_portable: Option<String>,
    #[serde(default)]
    pub portable_url: Option<String>,
    #[serde(default)]
    pub sha256_installer: Option<String>,
    #[serde(default)]
    pub installer_url: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
}

pub struct UpdatesState {
    pub updates_dir: PathBuf,
}

impl UpdatesState {
    pub fn new(updates_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self { updates_dir })
    }
}

pub fn updates_router(state: Arc<UpdatesState>) -> Router {
    Router::new()
        .route("/v1/updates/latest", get(get_latest_update))
        .route("/v1/updates/download/{filename}", get(download_update_file))
        .with_state(state)
}

fn is_safe_filename(name: &str) -> bool {
    !name.is_empty()
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

async fn get_latest_update(State(state): State<Arc<UpdatesState>>) -> impl IntoResponse {
    let manifest_path = state.updates_dir.join("latest.json");
    let raw = match tokio::fs::read_to_string(&manifest_path).await {
        Ok(content) => content,
        Err(_) => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "no hay actualización publicada aún" })),
            )
                .into_response();
        }
    };

    match serde_json::from_str::<UpdateReleaseManifest>(&raw) {
        Ok(manifest) => (StatusCode::OK, Json(manifest)).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": format!("manifiesto de actualización inválido: {err}") })),
        )
            .into_response(),
    }
}

async fn download_update_file(
    State(state): State<Arc<UpdatesState>>,
    Path(filename): Path<String>,
) -> impl IntoResponse {
    if !is_safe_filename(&filename) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "nombre de archivo inválido" })),
        )
            .into_response();
    }

    let file_path = state.updates_dir.join(&filename);
    match tokio::fs::read(&file_path).await {
        Ok(bytes) => {
            let disposition = format!("attachment; filename=\"{filename}\"");
            (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, "application/octet-stream".to_string()),
                    (header::CONTENT_DISPOSITION, disposition),
                ],
                bytes,
            )
                .into_response()
        }
        Err(_) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "archivo de actualización no encontrado" })),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_safe_update_filenames() {
        assert!(is_safe_filename("xisdesk-portable.exe"));
        assert!(is_safe_filename("XisDesk_0.8.1_x64-setup.exe"));
        assert!(!is_safe_filename("../secret"));
        assert!(!is_safe_filename("dir/file.exe"));
        assert!(!is_safe_filename("dir\\file.exe"));
        assert!(!is_safe_filename(""));
    }

    #[tokio::test]
    async fn serves_latest_manifest_and_blocks_traversal() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir =
            std::env::temp_dir().join(format!("xisdesk-updates-test-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir)?;
        let manifest = UpdateReleaseManifest {
            version: "0.8.1".to_string(),
            notes: "Calidad HD y auto-update".to_string(),
            sha256_portable: Some("abc123".to_string()),
            portable_url: Some("/v1/updates/download/xisdesk-portable.exe".to_string()),
            sha256_installer: Some("def456".to_string()),
            installer_url: Some("/v1/updates/download/xisdesk-setup.exe".to_string()),
            published_at: Some("2026-12-20T00:00:00Z".to_string()),
        };
        std::fs::write(dir.join("latest.json"), serde_json::to_string(&manifest)?)?;
        std::fs::write(dir.join("xisdesk-portable.exe"), b"MZ-test")?;

        let state = UpdatesState::new(dir.clone());
        let resp = get_latest_update(State(state.clone()))
            .await
            .into_response();
        assert_eq!(resp.status(), StatusCode::OK);

        let bad = download_update_file(State(state.clone()), Path("../latest.json".to_string()))
            .await
            .into_response();
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

        let ok = download_update_file(State(state), Path("xisdesk-portable.exe".to_string()))
            .await
            .into_response();
        assert_eq!(ok.status(), StatusCode::OK);

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
