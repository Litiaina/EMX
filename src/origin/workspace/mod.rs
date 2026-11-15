//! Incremental business API port. No inherited SQLite handler is a fallback.
pub(crate) mod accounts;
pub(crate) mod audit;
pub(crate) mod auth;
pub(crate) mod modules;
pub(crate) mod settings;
use crate::{middleware::auth::AuthError, origin::postgres::Database};
use axum::{
    Json,
    extract::{FromRequestParts, Request},
    http::{StatusCode, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};

#[derive(Clone)]
pub(crate) struct WorkspaceDatabase(pub Database);
impl<S: Send + Sync> FromRequestParts<S> for WorkspaceDatabase {
    type Rejection = AuthError;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let db = parts
            .extensions
            .get::<Database>()
            .cloned()
            .ok_or(AuthError::InternalError)?;
        db.require_ready().map_err(|_| AuthError::InternalError)?;
        Ok(Self(db))
    }
}

/// Mandatory while the port is incomplete, including in isolated HTTP tests.
/// Startup remains separately held. Do not let legacy routes initialize SQLite.
pub(crate) async fn port_gate(request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let ported = matches!(
        path,
        "/ping"
            | "/mx/v1/auth/bootstrap/status"
            | "/mx/v1/auth/authenticate"
            | "/mx/v1/auth/refresh"
            | "/mx/v1/auth/session"
            | "/mx/v1/auth/create"
            | "/mx/v1/auth/get"
            | "/mx/v1/auth/modify"
            | "/mx/v1/auth/delete"
            | "/mx/v1/user/create"
            | "/mx/v1/user/modify"
            | "/mx/v1/user/delete"
            | "/mx/v1/account/profile"
            | "/mx/v1/account/password"
            | "/mx/v1/account/totp/enroll"
            | "/mx/v1/account/totp/confirm"
            | "/mx/v1/account/totp"
            | "/mx/v1/account/recovery-codes/regenerate"
            | "/mx/v1/admin/audit"
            | "/mx/v1/modules"
            | "/mx/v1/admin/modules"
            | "/mx/v1/deployment/config"
            | "/mx/v1/admin/deployment-config"
            | "/mx/v1/account/preferences"
            | "/mx/v1/uploads/limits"
            | "/mx/v1/admin/upload-limits"
    ) || path
        .strip_prefix("/mx/v1/admin/accounts/")
        .is_some_and(|s| {
            s.split('/').count() == 2
                && (s.ends_with("/password-reset")
                    || s.ends_with("/security-reset")
                    || s.ends_with("/modules"))
        });
    if !ported
        || request
            .extensions()
            .get::<Database>()
            .is_none_or(|db| db.require_ready().is_err())
    {
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"MX Origin business backend port is incomplete; this route is not active. No SQLite fallback was used."}))).into_response();
    }
    next.run(request).await
}
