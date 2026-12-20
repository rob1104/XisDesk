//! API administrativa empresarial de XisDesk (`servers/api`).
//!
//! Gestiona RBAC, libreta de dispositivos, políticas de acceso desatendido,
//! revocación, cierre forzado de sesiones y auditoría.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use uuid::Uuid;
use xisdesk_device::validate_device_id;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    SuperAdmin,
    Admin,
    Technician,
    AuthorizedUser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    ManageUsers,
    ManageDevices,
    ManagePolicies,
    UnattendedAccess,
    RemoteControl,
    RemoteAdminOps,
    ViewAudit,
    RevokeDevices,
    ForceTerminateSessions,
}

/// Evalúa la matriz RBAC de permisos para cada rol.
pub fn role_has_permission(role: Role, permission: Permission) -> bool {
    match role {
        Role::SuperAdmin => true,
        Role::Admin => !matches!(permission, Permission::ManageUsers),
        Role::Technician => matches!(
            permission,
            Permission::RemoteControl | Permission::UnattendedAccess
        ),
        Role::AuthorizedUser => matches!(permission, Permission::RemoteControl),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagedDevice {
    pub device_id: String,
    pub name: String,
    pub responsible_user: String,
    pub department: String,
    pub group: String,
    pub online: bool,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub os_name: String,
    pub client_version: String,
    pub tags: Vec<String>,
    pub description: String,
    pub unattended_authorized: bool,
    pub revoked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnattendedPolicy {
    pub device_id: String,
    pub enabled: bool,
    pub require_mfa_for_admins: bool,
    pub authorized_roles: Vec<Role>,
    pub updated_by: String,
    pub updated_at: DateTime<Utc>,
}

impl UnattendedPolicy {
    /// Evalúa si un actor puede iniciar una sesión desatendida contra el dispositivo.
    pub fn allows(&self, role: Role, mfa_verified: bool, device_revoked: bool) -> bool {
        if device_revoked || !self.enabled {
            return false;
        }
        if !self.authorized_roles.contains(&role) {
            return false;
        }
        if self.require_mfa_for_admins
            && matches!(role, Role::SuperAdmin | Role::Admin)
            && !mfa_verified
        {
            return false;
        }
        role_has_permission(role, Permission::UnattendedAccess)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEvent {
    pub id: Uuid,
    pub actor_user: String,
    pub actor_role: Role,
    pub target_device_id: Option<String>,
    pub action: String,
    pub details: serde_json::Value,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Default, Deserialize)]
pub struct DeviceFilterQuery {
    pub q: Option<String>,
    pub department: Option<String>,
    pub group: Option<String>,
    pub online: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct UpsertDeviceRequest {
    pub actor_user: String,
    pub actor_role: Role,
    pub device: ManagedDevice,
}

#[derive(Debug, Deserialize)]
pub struct ActionActorRequest {
    pub actor_user: String,
    pub actor_role: Role,
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SetUnattendedPolicyRequest {
    pub actor_user: String,
    pub actor_role: Role,
    pub device_id: String,
    pub enabled: bool,
    pub require_mfa_for_admins: bool,
    pub authorized_roles: Vec<Role>,
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    error: String,
}

pub struct ApiState {
    devices: RwLock<HashMap<String, ManagedDevice>>,
    policies: RwLock<HashMap<String, UnattendedPolicy>>,
    terminated_sessions: RwLock<HashSet<Uuid>>,
    audit_log: RwLock<Vec<AuditEvent>>,
}

impl ApiState {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            devices: RwLock::new(HashMap::new()),
            policies: RwLock::new(HashMap::new()),
            terminated_sessions: RwLock::new(HashSet::new()),
            audit_log: RwLock::new(Vec::new()),
        })
    }

    async fn record_audit(
        &self,
        actor_user: String,
        actor_role: Role,
        target_device_id: Option<String>,
        action: &str,
        details: serde_json::Value,
    ) {
        let event = AuditEvent {
            id: Uuid::now_v7(),
            actor_user,
            actor_role,
            target_device_id,
            action: action.to_string(),
            details,
            timestamp: Utc::now(),
        };
        tracing::info!(
            actor = %event.actor_user,
            role = ?event.actor_role,
            action = %event.action,
            target = ?event.target_device_id,
            "evento de auditoría"
        );
        self.audit_log.write().await.push(event);
    }
}

pub fn build_router(state: Arc<ApiState>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/devices", get(list_devices).post(upsert_device))
        .route("/v1/devices/{device_id}/revoke", post(revoke_device))
        .route("/v1/policies/unattended", post(set_unattended_policy))
        .route(
            "/v1/policies/unattended/{device_id}",
            get(get_unattended_policy),
        )
        .route(
            "/v1/sessions/{session_id}/terminate",
            post(terminate_session),
        )
        .route("/v1/audit", get(list_audit_events))
        .with_state(state)
}

async fn health() -> impl IntoResponse {
    Json(serde_json::json!({
        "status": "ok",
        "service": "xisdesk-api",
    }))
}

async fn list_devices(
    State(state): State<Arc<ApiState>>,
    Query(filter): Query<DeviceFilterQuery>,
) -> impl IntoResponse {
    let devices = state.devices.read().await;
    let query_lower = filter.q.as_deref().map(str::to_ascii_lowercase);

    let items: Vec<ManagedDevice> = devices
        .values()
        .filter(|d| {
            if let Some(dept) = filter.department.as_deref() {
                if !d.department.eq_ignore_ascii_case(dept) {
                    return false;
                }
            }
            if let Some(group) = filter.group.as_deref() {
                if !d.group.eq_ignore_ascii_case(group) {
                    return false;
                }
            }
            if let Some(online) = filter.online {
                if d.online != online {
                    return false;
                }
            }
            if let Some(q) = query_lower.as_deref() {
                let matches = d.name.to_ascii_lowercase().contains(q)
                    || d.device_id.contains(q)
                    || d.responsible_user.to_ascii_lowercase().contains(q)
                    || d.tags.iter().any(|t| t.to_ascii_lowercase().contains(q));
                if !matches {
                    return false;
                }
            }
            true
        })
        .cloned()
        .collect();

    Json(items)
}

async fn upsert_device(
    State(state): State<Arc<ApiState>>,
    Json(req): Json<UpsertDeviceRequest>,
) -> impl IntoResponse {
    if !role_has_permission(req.actor_role, Permission::ManageDevices) {
        return (
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "permiso insuficiente para administrar dispositivos".to_string(),
            }),
        )
            .into_response();
    }
    if let Err(err) = validate_device_id(&req.device.device_id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody {
                error: err.to_string(),
            }),
        )
            .into_response();
    }

    let id = req.device.device_id.clone();
    state
        .devices
        .write()
        .await
        .insert(id.clone(), req.device.clone());
    state
        .record_audit(
            req.actor_user,
            req.actor_role,
            Some(id),
            "device.upsert",
            serde_json::json!({ "name": req.device.name, "department": req.device.department }),
        )
        .await;

    (StatusCode::CREATED, Json(req.device)).into_response()
}

async fn revoke_device(
    State(state): State<Arc<ApiState>>,
    Path(device_id): Path<String>,
    Json(req): Json<ActionActorRequest>,
) -> impl IntoResponse {
    if !role_has_permission(req.actor_role, Permission::RevokeDevices) {
        return (
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "permiso insuficiente para revocar dispositivos".to_string(),
            }),
        )
            .into_response();
    }

    let mut devices = state.devices.write().await;
    let Some(device) = devices.get_mut(&device_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ErrorBody {
                error: "dispositivo no encontrado".to_string(),
            }),
        )
            .into_response();
    };

    device.revoked = true;
    device.unattended_authorized = false;
    drop(devices);

    if let Some(policy) = state.policies.write().await.get_mut(&device_id) {
        policy.enabled = false;
    }

    state
        .record_audit(
            req.actor_user,
            req.actor_role,
            Some(device_id.clone()),
            "device.revoke",
            serde_json::json!({ "reason": req.reason }),
        )
        .await;

    (
        StatusCode::OK,
        Json(serde_json::json!({ "device_id": device_id, "revoked": true })),
    )
        .into_response()
}

async fn set_unattended_policy(
    State(state): State<Arc<ApiState>>,
    Json(req): Json<SetUnattendedPolicyRequest>,
) -> impl IntoResponse {
    if !role_has_permission(req.actor_role, Permission::ManagePolicies) {
        return (
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "permiso insuficiente para gestionar políticas de acceso desatendido"
                    .to_string(),
            }),
        )
            .into_response();
    }
    if let Err(err) = validate_device_id(&req.device_id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody {
                error: err.to_string(),
            }),
        )
            .into_response();
    }

    let policy = UnattendedPolicy {
        device_id: req.device_id.clone(),
        enabled: req.enabled,
        require_mfa_for_admins: req.require_mfa_for_admins,
        authorized_roles: req.authorized_roles,
        updated_by: req.actor_user.clone(),
        updated_at: Utc::now(),
    };

    state
        .policies
        .write()
        .await
        .insert(req.device_id.clone(), policy.clone());
    if let Some(dev) = state.devices.write().await.get_mut(&req.device_id) {
        dev.unattended_authorized = policy.enabled && !dev.revoked;
    }

    state
        .record_audit(
            req.actor_user,
            req.actor_role,
            Some(req.device_id),
            "policy.unattended.set",
            serde_json::json!({
                "enabled": policy.enabled,
                "require_mfa_for_admins": policy.require_mfa_for_admins
            }),
        )
        .await;

    (StatusCode::OK, Json(policy)).into_response()
}

async fn get_unattended_policy(
    State(state): State<Arc<ApiState>>,
    Path(device_id): Path<String>,
) -> impl IntoResponse {
    match state.policies.read().await.get(&device_id) {
        Some(policy) => (StatusCode::OK, Json(policy.clone())).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(ErrorBody {
                error: "política no encontrada".to_string(),
            }),
        )
            .into_response(),
    }
}

async fn terminate_session(
    State(state): State<Arc<ApiState>>,
    Path(session_id): Path<Uuid>,
    Json(req): Json<ActionActorRequest>,
) -> impl IntoResponse {
    if !role_has_permission(req.actor_role, Permission::ForceTerminateSessions) {
        return (
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "permiso insuficiente para cerrar sesiones forzadamente".to_string(),
            }),
        )
            .into_response();
    }

    state.terminated_sessions.write().await.insert(session_id);
    state
        .record_audit(
            req.actor_user,
            req.actor_role,
            None,
            "session.force_terminate",
            serde_json::json!({ "session_id": session_id, "reason": req.reason }),
        )
        .await;

    (
        StatusCode::OK,
        Json(serde_json::json!({ "session_id": session_id, "terminated": true })),
    )
        .into_response()
}

async fn list_audit_events(State(state): State<Arc<ApiState>>) -> impl IntoResponse {
    Json(state.audit_log.read().await.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rbac_matrix_enforces_least_privilege() {
        assert!(role_has_permission(
            Role::SuperAdmin,
            Permission::ManageUsers
        ));
        assert!(!role_has_permission(Role::Admin, Permission::ManageUsers));
        assert!(role_has_permission(
            Role::Technician,
            Permission::UnattendedAccess
        ));
        assert!(!role_has_permission(
            Role::Technician,
            Permission::RevokeDevices
        ));
        assert!(!role_has_permission(
            Role::AuthorizedUser,
            Permission::UnattendedAccess
        ));
    }

    #[test]
    fn unattended_policy_requires_mfa_for_admins_and_blocks_revoked() {
        let policy = UnattendedPolicy {
            device_id: "482910374".to_string(),
            enabled: true,
            require_mfa_for_admins: true,
            authorized_roles: vec![Role::Admin, Role::Technician],
            updated_by: "superadmin@xisdesk.local".to_string(),
            updated_at: Utc::now(),
        };

        assert!(!policy.allows(Role::Admin, false, false));
        assert!(policy.allows(Role::Admin, true, false));
        assert!(policy.allows(Role::Technician, false, false));
        assert!(!policy.allows(Role::Admin, true, true));
    }

    #[tokio::test]
    async fn device_lifecycle_revoke_and_audit() {
        let state = ApiState::new();
        let dev = ManagedDevice {
            device_id: "482910374".to_string(),
            name: "PC-CONTABILIDAD-01".to_string(),
            responsible_user: "ana@empresa.local".to_string(),
            department: "Finanzas".to_string(),
            group: "Contabilidad".to_string(),
            online: true,
            last_seen_at: Some(Utc::now()),
            os_name: "Windows 11".to_string(),
            client_version: "0.6.0".to_string(),
            tags: vec!["critico".to_string()],
            description: "Equipo principal".to_string(),
            unattended_authorized: false,
            revoked: false,
        };

        let resp = upsert_device(
            State(state.clone()),
            Json(UpsertDeviceRequest {
                actor_user: "admin@empresa.local".to_string(),
                actor_role: Role::Admin,
                device: dev,
            }),
        )
        .await
        .into_response();
        assert_eq!(resp.status(), StatusCode::CREATED);

        let forbidden = revoke_device(
            State(state.clone()),
            Path("482910374".to_string()),
            Json(ActionActorRequest {
                actor_user: "tech@empresa.local".to_string(),
                actor_role: Role::Technician,
                reason: None,
            }),
        )
        .await
        .into_response();
        assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);

        let ok = revoke_device(
            State(state.clone()),
            Path("482910374".to_string()),
            Json(ActionActorRequest {
                actor_user: "admin@empresa.local".to_string(),
                actor_role: Role::Admin,
                reason: Some("equipo dado de baja".to_string()),
            }),
        )
        .await
        .into_response();
        assert_eq!(ok.status(), StatusCode::OK);

        let audit = state.audit_log.read().await;
        assert_eq!(audit.len(), 2);
        assert_eq!(audit[1].action, "device.revoke");
    }
}
