use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    api::{modules::DEFAULT_MODULE_UID, mx::storage::UpdateStorageLayoutRequest},
    middleware::auth::Claims,
};
use axum::{Json, extract::Path, http::StatusCode, response::Response};
use serde_json::json;

pub async fn storage_status(WorkspaceDatabase(db): WorkspaceDatabase, claims: Claims) -> Response {
    if !claims.can_manage_accounts() {
        return reply(
            StatusCode::FORBIDDEN,
            json!({"response":"Only an administrator may view storage health."}),
        );
    }
    match db.storage_status().await {
        Ok(status) => reply(StatusCode::OK, status),
        Err(error) => failure(error),
    }
}

pub async fn get_module_storage_layout(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
) -> Response {
    match db.record_storage_layout(&claims, &module).await {
        Ok(v) => reply(StatusCode::OK, json!(v)),
        Err(e) => failure(e),
    }
}
pub async fn get_storage_layout(db: WorkspaceDatabase, claims: Claims) -> Response {
    get_module_storage_layout(db, claims, Path(DEFAULT_MODULE_UID.into())).await
}
pub async fn update_module_storage_layout(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
    Json(request): Json<UpdateStorageLayoutRequest>,
) -> Response {
    match db
        .save_record_storage_layout(&claims, &module, request)
        .await
    {
        Ok(v) => reply(StatusCode::OK, json!(v)),
        Err(e) => failure(e),
    }
}
pub async fn update_storage_layout(
    db: WorkspaceDatabase,
    claims: Claims,
    request: Json<UpdateStorageLayoutRequest>,
) -> Response {
    update_module_storage_layout(db, claims, Path(DEFAULT_MODULE_UID.into()), request).await
}
