use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    api::{live::publish_live_event, modules::DEFAULT_MODULE_UID},
    middleware::auth::Claims,
};
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;
pub async fn delete_module_record(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, String)>,
) -> Response {
    match db.trash_workspace_record(&claims, &module, &uid).await {
        Ok(()) => {
            publish_live_event(
                "record.deleted",
                Some(&claims.uid),
                json!({"record_uid":uid,"module_uid":module,"recoverable":true}),
            );
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => failure(e),
    }
}
pub async fn delete_default_record(
    db: WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    delete_module_record(db, claims, Path((DEFAULT_MODULE_UID.into(), uid))).await
}
pub async fn restore_module_record_version(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid, version)): Path<(String, String, String)>,
) -> Response {
    match db
        .restore_workspace_version(&claims, &module, &uid, &version)
        .await
    {
        Ok(()) => {
            publish_live_event(
                "record.updated",
                Some(&claims.uid),
                json!({"record_uid":uid,"module_uid":module,"version_restored":true}),
            );
            reply(
                StatusCode::OK,
                json!({"response":"record version restored"}),
            )
        }
        Err(e) => failure(e),
    }
}
pub async fn restore_default_record_version(
    db: WorkspaceDatabase,
    claims: Claims,
    Path((uid, version)): Path<(String, String)>,
) -> Response {
    restore_module_record_version(db, claims, Path((DEFAULT_MODULE_UID.into(), uid, version))).await
}
pub async fn list_trash(WorkspaceDatabase(db): WorkspaceDatabase, claims: Claims) -> Response {
    if !claims.can_manage_accounts() {
        return failure(crate::origin::postgres::Error::Forbidden);
    }
    match db.workspace_trash(&claims, None).await {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failure(e),
    }
}
pub async fn get_trashed_record(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    if !claims.can_manage_accounts() {
        return failure(crate::origin::postgres::Error::Forbidden);
    }
    match db.workspace_trash(&claims, Some(&uid)).await {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failure(e),
    }
}
pub async fn restore_trashed_record(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    if !claims.can_manage_accounts() {
        return failure(crate::origin::postgres::Error::Forbidden);
    }
    match db.restore_workspace_trash(&claims, &uid).await {
        Ok(module) => {
            publish_live_event(
                "record.restored",
                Some(&claims.uid),
                json!({"record_uid":uid,"module_uid":module}),
            );
            reply(
                StatusCode::OK,
                json!({"response":"record restored","uid":uid}),
            )
        }
        Err(e) => failure(e),
    }
}
