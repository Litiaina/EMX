//! Incremental business API port. No inherited SQLite handler is a fallback.
pub(crate) mod accounts;
pub(crate) mod assets;
pub(crate) mod audit;
pub(crate) mod auth;
pub(crate) mod books;
pub(crate) mod calls;
pub(crate) mod configuration;
pub(crate) mod conversation_files;
pub(crate) mod conversations;
pub(crate) mod dashboard;
pub(crate) mod drive;
pub(crate) mod drive_batch;
pub(crate) mod drive_transfers;
pub(crate) mod file_browser;
pub(crate) mod files;
pub(crate) mod imports;
pub(crate) mod lifecycle;
pub(crate) mod live;
pub(crate) mod modules;
pub(crate) mod notifications;
pub(crate) mod record_activity;
pub(crate) mod records;
pub(crate) mod relationships;
pub(crate) mod schema;
pub(crate) mod search;
pub(crate) mod seminar;
pub(crate) mod settings;
pub(crate) mod storage_layout;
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
    let import_ported = path.strip_prefix("/mx/v1/modules/").is_some_and(|tail| {
        let segments: Vec<_> = tail.split('/').collect();
        if segments.iter().any(|part| part.is_empty()) {
            return false;
        }
        match segments.as_slice() {
            [_, "imports"] => matches!(method, "GET" | "HEAD" | "POST"),
            [_, "imports", _] => matches!(method, "GET" | "HEAD" | "DELETE"),
            [_, "imports", _, "configure"] => method == "PUT",
            [_, "imports", _, "process" | "retry"] => method == "POST",
            [_, "imports", _, "rows"] => matches!(method, "GET" | "HEAD"),
            _ => false,
        }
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
    let record_activity_ported = path.strip_prefix("/mx/v1/modules/").is_some_and(|tail| {
        let segments: Vec<_> = tail.split('/').collect();
        match segments.as_slice() {
            [_, "notification-policy"] => matches!(method, "GET" | "HEAD" | "PUT"),
            [_, "records", _, "discussion"] => matches!(method, "GET" | "HEAD" | "POST"),
            [_, "records", _, "discussion", "people"] => matches!(method, "GET" | "HEAD"),
            [_, "records", _, "discussion", "assignment"] => method == "PUT",
            _ => false,
        }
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
    let collaboration_ported = path
        .strip_prefix("/mx/v1/collaboration/")
        .is_some_and(|tail| {
            let parts: Vec<_> = tail.split('/').collect();
            parts.iter().all(|s| !s.is_empty())
                && ((parts.len() == 1
                    && ((parts[0] == "channels" && matches!(method, "GET" | "HEAD" | "POST"))
                        || (parts[0] == "people" && matches!(method, "GET" | "HEAD"))
                        || (parts[0] == "calls" && matches!(method, "GET" | "HEAD"))
                        || (parts[0] == "direct" && method == "POST")))
                    || (parts.len() == 2 && parts[0] == "channels" && method == "PUT")
                    || (parts.len() == 3
                        && parts[0] == "channels"
                        && ((matches!(parts[2], "messages" | "members")
                            && matches!(method, "GET" | "HEAD" | "POST"))
                            || (matches!(parts[2], "search" | "files")
                                && matches!(method, "GET" | "HEAD"))
                            || (parts[2] == "read" && method == "POST")))
                    || (parts.len() == 3
                        && parts[0] == "channels"
                        && parts[2] == "call"
                        && matches!(method, "GET" | "HEAD" | "POST" | "PATCH" | "DELETE"))
                    || (parts.len() == 4
                        && parts[0] == "channels"
                        && parts[2] == "call"
                        && matches!(parts[3], "signal" | "seminar-token")
                        && method == "POST")
                    || (parts.len() == 4
                        && parts[0] == "channels"
                        && parts[2] == "members"
                        && method == "DELETE")
                    || (parts.len() == 2
                        && parts[0] == "messages"
                        && matches!(method, "PUT" | "DELETE"))
                    || (parts.len() == 3
                        && parts[0] == "messages"
                        && ((parts[2] == "reactions" && method == "POST")
                            || (parts[2] == "pin" && matches!(method, "PUT" | "DELETE"))
                            || (parts[2] == "files" && method == "POST"))))
                || (parts.len() == 3
                    && parts[0] == "files"
                    && ((matches!(parts[2], "download" | "preview")
                        && matches!(method, "GET" | "HEAD"))
                        || (parts[2] == "preview-ticket" && method == "POST")))
                || (parts.len() == 2 && parts[0] == "media" && matches!(method, "GET" | "HEAD"))
        });
    let drive_ported = path.strip_prefix("/mx/v1/drive").is_some_and(|tail| {
        let p: Vec<_> = tail.trim_start_matches('/').split('/').collect();
        (tail.is_empty() && matches!(method, "GET" | "HEAD"))
            || (p.len() == 1
                && ((p[0] == "folders" && method == "POST")
                    || (matches!(p[0], "people" | "spaces") && matches!(method, "GET" | "HEAD"))))
            || (p.len() == 2
                && p[0] == "items"
                && !p[1].is_empty()
                && matches!(method, "GET" | "HEAD" | "PATCH" | "DELETE"))
            || (p.len() == 3
                && p[0] == "items"
                && !p[1].is_empty()
                && ((matches!(p[2], "neighbors" | "history" | "office" | "download")
                    && matches!(method, "GET" | "HEAD"))
                    || (p[2] == "star" && method == "POST")
                    || (p[2] == "sharing" && matches!(method, "GET" | "HEAD" | "POST"))
                    || (p[2] == "links" && method == "POST")
                    || (matches!(p[2], "ticket" | "restore-version") && method == "POST")))
            || (p.len() == 4 && p[0] == "items" && p[2] == "links" && method == "DELETE")
            || (matches!(tail, "/upload" | "/uploads" | "/batch" | "/transfers")
                && method == "POST")
            || (p.first() == Some(&"guest")
                && matches!(method, "GET" | "HEAD")
                && ((p.len() == 2 && !p[1].is_empty())
                    || (p.len() == 3 && p[2] == "neighbors")
                    || (p.len() == 4 && p[2] == "media")))
            || (p.len() == 3
                && p[0] == "conversations"
                && p[2] == "items"
                && matches!(method, "GET" | "HEAD"))
            || (p.len() == 2
                && p[0] == "uploads"
                && !p[1].is_empty()
                && matches!(method, "GET" | "HEAD" | "DELETE"))
            || (p.len() == 4 && p[0] == "uploads" && p[2] == "parts" && method == "PUT")
            || (p.len() == 3 && p[0] == "uploads" && p[2] == "finish" && method == "POST")
            || (p.len() == 2
                && p[0] == "media"
                && !p[1].is_empty()
                && matches!(method, "GET" | "HEAD"))
            || (p.len() == 3
                && p[0] == "admin"
                && p[1] == "quotas"
                && !p[2].is_empty()
                && matches!(method, "GET" | "HEAD" | "PUT"))
            || (tail == "/trash/empty" && method == "POST")
    });
    let files_ported = (matches!(
        path,
        "/mx/v1/files" | "/mx/v1/files/access" | "/mx/v1/files/content"
    ) && matches!(method, "GET" | "HEAD"))
        || (path
            .strip_prefix("/mx/v1/files/link/")
            .is_some_and(|s| !s.is_empty() && !s.contains('/'))
            && matches!(method, "GET" | "HEAD"))
        || (path == "/mx/v1/files/policy" && matches!(method, "GET" | "HEAD" | "PUT"))
        || (matches!(path, "/mx/v1/files/export" | "/mx/v1/files/tickets") && method == "POST")
        || (path
            .strip_prefix("/mx/v1/files/media/")
            .is_some_and(|s| !s.is_empty() && !s.contains('/'))
            && matches!(method, "GET" | "HEAD"))
        || (path
            .strip_prefix("/mx/v1/files/rename/")
            .is_some_and(|s| !s.is_empty() && !s.contains('/'))
            && method == "PATCH")
        || (path
            .strip_prefix("/mx/v1/files/grants/")
            .is_some_and(|s| !s.is_empty() && !s.contains('/'))
            && method == "PUT");
    let dashboard_ported = match path {
        "/mx/v1/dashboard/config"
        | "/mx/v1/reports/action-rate"
        | "/mx/v1/reports/user-performance"
        | "/mx/v1/reports/export.csv"
        | "/mx/v1/status/revision" => matches!(method, "GET" | "HEAD"),
        "/mx/v1/admin/dashboard-config" => method == "PUT",
        _ => false,
    };
    let maintenance_ported = match path {
        "/mx/v1/admin/updates" => matches!(method, "GET" | "HEAD"),
        "/mx/v1/admin/storage-status" => matches!(method, "GET" | "HEAD"),
        "/mx/v1/admin/updates/policy" => method == "PUT",
        "/mx/v1/admin/updates/check"
        | "/mx/v1/admin/updates/stage"
        | "/mx/v1/admin/updates/install"
        | "/mx/v1/admin/updates/package" => method == "POST",
        "/mx/v1/admin/backups" => matches!(method, "GET" | "HEAD" | "POST"),
        _ => false,
    };
    let ported = dashboard_ported
        || maintenance_ported
        || (path == "/mx/v1/search" && matches!(method, "GET" | "HEAD"))
        || record_ported
        || import_ported
        || files_ported
        || drive_ported
        || collaboration_ported
        || (record_path.is_some_and(|p| {
            let parts: Vec<_> = p.split('/').collect();
            (parts.len() == 5
                && parts[0] == "records"
                && parts[2] == "attachments"
                && parts[3] == "fields"
                && method == "POST")
                || (parts.len() == 4
                    && parts[0] == "records"
                    && parts[2] == "attachments"
                    && matches!(method, "DELETE" | "PATCH"))
                || (parts.len() == 5
                    && parts[0] == "records"
                    && parts[2] == "attachments"
                    && ((matches!(parts[4], "download" | "preview")
                        && matches!(method, "GET" | "HEAD"))
                        || (parts[4] == "preview-ticket" && method == "POST")))
                || (parts.len() == 3
                    && parts[0] == "records"
                    && parts[1] == "media"
                    && matches!(method, "GET" | "HEAD"))
        }))
        || book_ported
        || relationship_ported
        || workflow_ported
        || record_activity_ported
        || matches!(
            path,
            "/ping"
                | "/mx/v1/system/update-health"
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
                | "/mx/v1/account/profile-photo"
                | "/mx/v1/account/notification-sound"
                | "/mx/v1/account/notification-sound/info"
                | "/mx/v1/deployment/logo"
                | "/mx/v1/admin/deployment-logo"
                | "/mx/v1/account/password"
                | "/mx/v1/account/totp/enroll"
                | "/mx/v1/account/totp/confirm"
                | "/mx/v1/account/totp"
                | "/mx/v1/account/recovery-codes/regenerate"
                | "/mx/v1/admin/audit"
                | "/mx/v1/admin/trash"
                | "/mx/v1/modules"
                | "/mx/v1/admin/modules"
                | "/mx/v1/admin/storage-layout"
                | "/mx/v1/deployment/config"
                | "/mx/v1/admin/deployment-config"
                | "/mx/v1/account/preferences"
                | "/mx/v1/notifications"
                | "/mx/v1/live"
                | "/mx/v1/live/ticket"
                | "/mx/v1/seminar/rtc"
                | "/mx/v1/seminar/rtc/validate"
                | "/mx/v1/seminar/rtc/v1"
                | "/mx/v1/seminar/rtc/v1/validate"
                | "/mx/v1/presence"
                | "/mx/v1/notifications/read-all"
                | "/mx/v1/uploads/limits"
                | "/mx/v1/admin/upload-limits"
                | "/mx/v1/schema"
                | "/mx/v1/admin/schema"
                | "/mx/v1/admin/schema/fields"
                | "/mx/v1/admin/schema/order"
        )
        || path
            .strip_prefix("/mx/v1/account/profile-photo/")
            .is_some_and(|uid| {
                !uid.is_empty() && !uid.contains('/') && matches!(method, "GET" | "HEAD")
            })
        || path
            .strip_prefix("/mx/v1/notifications/")
            .is_some_and(|p| p.split('/').count() == 2 && p.ends_with("/read") && method == "POST")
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
            let parts: Vec<_> = p.split('/').collect();
            if parts.iter().any(|part| part.is_empty()) {
                return false;
            }
            match parts.as_slice() {
                [_, "schema"] => matches!(method, "GET" | "HEAD"),
                [_, "workspace" | "workflow"] => matches!(method, "GET" | "HEAD" | "PUT"),
                [_, "workspace", "plan", _, "records"]
                | [_, "workspace", "plan", _, "image", _] => matches!(method, "GET" | "HEAD"),
                _ => false,
            }
        })
        || path.strip_prefix("/mx/v1/admin/modules/").is_some_and(|p| {
            (!p.is_empty() && !p.contains('/') && method == "PUT")
                || (p.split('/').count() == 2
                    && p.ends_with("/storage-layout")
                    && matches!(method, "GET" | "HEAD" | "PUT"))
                || (p.split('/').count() == 3 && p.ends_with("/schema/order"))
                || (p.split('/').count() == 2 && p.ends_with("/fields") && method == "POST")
        });
    if !ported
        || request
            .extensions()
            .get::<Database>()
            .is_none_or(|db| db.require_ready().is_err())
    {
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"EMX business backend port is incomplete; this route is not active. No SQLite fallback was used."}))).into_response();
    }
    next.run(request).await
}
