use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    api::{live::publish_live_event, workflows::SaveConfiguration, workspace_views::Configuration},
    middleware::auth::{Claims, auth},
};
use axum::{Json, Router, extract::Path, http::StatusCode, response::Response, routing::get};
use serde_json::json;
async fn get_layout(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
) -> Response {
    match db.workspace_layout(&claims, &module).await {
        Ok(value) => reply(StatusCode::OK, json!(value)),
        Err(e) => failure(e),
    }
}
async fn put_layout(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
    Json(request): Json<Configuration>,
) -> Response {
    match db.save_workspace_layout(&claims, &module, request).await {
        Ok(value) => {
            publish_live_event(
                "module.workspace.updated",
                Some(&claims.uid),
                json!({"module_uid":module}),
            );
            reply(StatusCode::OK, json!(value))
        }
        Err(e) => failure(e),
    }
}
async fn get_process(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
) -> Response {
    match db.workspace_process(&claims, &module).await {
        Ok(value) => reply(StatusCode::OK, value),
        Err(e) => failure(e),
    }
}
async fn put_process(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
    Json(request): Json<SaveConfiguration>,
) -> Response {
    match db.save_workspace_process(&claims, &module, request).await {
        Ok(value) => {
            publish_live_event(
                "module.workflow.updated",
                Some(&claims.uid),
                json!({"module_uid":module}),
            );
            reply(StatusCode::OK, json!(value))
        }
        Err(e) => failure(e),
    }
}
pub(crate) fn routes() -> Router {
    Router::new()
        .route(
            "/mx/v1/modules/{module}/workspace",
            get(get_layout).put(put_layout),
        )
        .route(
            "/mx/v1/modules/{module}/workflow",
            get(get_process).put(put_process),
        )
        .layer(axum::middleware::from_fn(auth))
}
