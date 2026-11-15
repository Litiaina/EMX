//! Incremental business API port. No inherited SQLite handler is a fallback.
pub(crate) mod accounts;
pub(crate) mod audit;
pub(crate) mod auth;
pub(crate) mod books;
pub(crate) mod configuration;
pub(crate) mod lifecycle;
pub(crate) mod modules;
pub(crate) mod records;
pub(crate) mod relationships;
pub(crate) mod schema;
pub(crate) mod settings;
pub(crate) mod workflows;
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
    let method = request.method().as_str();
    // Paths can have still-unported methods (notably DELETE). A path-only
    // allowlist must never open an inherited SQLite sibling handler.
    let record_path = path
        .strip_prefix("/mx/v1/modules/")
        .and_then(|p| p.split_once('/'))
        .map(|(_, p)| p)
        .or_else(|| {
            path.strip_prefix("/mx/v1/")
                .filter(|p| p.starts_with("records"))
        });
    let record_ported = record_path.is_some_and(|p| {
        (p == "records" && matches!(method, "GET" | "HEAD" | "POST"))
            || (p
                .strip_prefix("records/")
                .is_some_and(|uid| !uid.is_empty() && !uid.contains('/'))
                && matches!(method, "GET" | "HEAD" | "PUT" | "PATCH" | "DELETE"))
            || (matches!(method, "GET" | "HEAD" | "POST")
                && p.strip_prefix("records/").is_some_and(|tail| {
                    let parts: Vec<_> = tail.split('/').collect();
                    ((parts.len() == 2 && matches!(method, "GET" | "HEAD")) || parts.len() == 3)
                        && !parts[0].is_empty()
                        && parts[1] == "versions"
                        && parts.iter().all(|s| !s.is_empty())
                }))
    });
    let relationship_ported = path.strip_prefix("/mx/v1/relationships/").is_some_and(|p| {
        let parts: Vec<_> = p.split('/').collect();
        parts.iter().all(|p| !p.is_empty())
            && ((parts.len() == 2
                && ((parts[1] == "options" && matches!(method, "GET" | "HEAD"))
                    || (parts[1] == "preview" && method == "POST")))
                || (parts.len() == 3 && parts[2] == "related" && matches!(method, "GET" | "HEAD")))
    });
    let workflow_ported = path.strip_prefix("/mx/v1/modules/").is_some_and(|tail| {
        let p: Vec<_> = tail.split('/').collect();
        p.iter().all(|v| !v.is_empty())
            && ((p.len() == 2 && p[1] == "work-queue" && matches!(method, "GET" | "HEAD"))
                || (p.len() == 4
                    && p[1] == "records"
                    && p[3] == "workflow"
                    && matches!(method, "GET" | "HEAD"))
                || (p.len() == 5
                    && p[1] == "records"
                    && p[3] == "workflow"
                    && ((p[4] == "history" && matches!(method, "GET" | "HEAD"))
                        || (p[4] == "actions" && method == "POST"))))
    });
    let book_ported = path.strip_prefix("/mx/v1/modules/").is_some_and(|tail| {
        let p: Vec<_> = tail.split('/').collect();
        p.iter().all(|p| !p.is_empty())
            && ((p.len() == 2 && p[1] == "books" && matches!(method, "GET" | "HEAD" | "PUT"))
                || (p.len() == 3 && p[1] == "books" && p[2] == "commands" && method == "POST")
                || (p.len() == 4
                    && p[1] == "books"
                    && matches!(p[2], "list" | "journals")
                    && matches!(method, "GET" | "HEAD")))
    });
    let ported = record_ported
        || book_ported
        || relationship_ported
        || workflow_ported
        || matches!(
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
                | "/mx/v1/admin/trash"
                | "/mx/v1/modules"
                | "/mx/v1/admin/modules"
                | "/mx/v1/deployment/config"
                | "/mx/v1/admin/deployment-config"
                | "/mx/v1/account/preferences"
                | "/mx/v1/uploads/limits"
                | "/mx/v1/admin/upload-limits"
                | "/mx/v1/schema"
                | "/mx/v1/admin/schema"
                | "/mx/v1/admin/schema/fields"
                | "/mx/v1/admin/schema/order"
        )
        || path.strip_prefix("/mx/v1/admin/trash/").is_some_and(|p| {
            (!p.is_empty() && !p.contains('/') && matches!(method, "GET" | "HEAD"))
                || (p.split('/').count() == 2 && p.ends_with("/restore") && method == "POST")
        })
        || path
            .strip_prefix("/mx/v1/admin/schema/fields/")
            .is_some_and(|p| {
                (!p.is_empty() && !p.contains('/') && method == "PUT")
                    || (p.split('/').count() == 2
                        && p.ends_with("/archive-check")
                        && matches!(method, "GET" | "HEAD"))
            })
        || path
            .strip_prefix("/mx/v1/admin/schema/system/")
            .is_some_and(|p| !p.is_empty() && !p.contains('/') && method == "PUT")
        || path
            .strip_prefix("/mx/v1/admin/accounts/")
            .is_some_and(|s| {
                s.split('/').count() == 2
                    && (s.ends_with("/password-reset")
                        || s.ends_with("/security-reset")
                        || s.ends_with("/modules"))
            })
        || path.strip_prefix("/mx/v1/modules/").is_some_and(|p| {
            p.split('/').count() == 2
                && ((p.ends_with("/schema") && matches!(method, "GET" | "HEAD"))
                    || ((p.ends_with("/workspace") || p.ends_with("/workflow"))
                        && matches!(method, "GET" | "HEAD" | "PUT")))
        })
        || path.strip_prefix("/mx/v1/admin/modules/").is_some_and(|p| {
            (!p.is_empty() && !p.contains('/') && method == "PUT")
                || (p.split('/').count() == 3 && p.ends_with("/schema/order"))
                || (p.split('/').count() == 2 && p.ends_with("/fields") && method == "POST")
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
