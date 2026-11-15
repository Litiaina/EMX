use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    api::{
        live::publish_live_event,
        workflows::{Execute, HistoryQuery, QueueQuery},
    },
    middleware::auth::{Claims, auth},
};
use axum::{
    Json, Router,
    extract::{Path, Query},
    http::StatusCode,
    response::Response,
    routing::{get, post},
};
use serde_json::json;

async fn get_status(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, String)>,
) -> Response {
    match db.workspace_workflow_status(&claims, &module, &uid).await {
        Ok(value) => reply(StatusCode::OK, value),
        Err(e) => failure(e),
    }
}
async fn get_queue(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
    Query(options): Query<QueueQuery>,
) -> Response {
    match db.workspace_work_queue(&claims, &module, options).await {
        Ok(value) => reply(StatusCode::OK, value),
        Err(e) => failure(e),
    }
}
async fn get_history(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, String)>,
    Query(options): Query<HistoryQuery>,
) -> Response {
    match db
        .workspace_workflow_history(&claims, &module, &uid, options.before.unwrap_or(i64::MAX))
        .await
    {
        Ok(value) => reply(StatusCode::OK, value),
        Err(e) => failure(e),
    }
}
async fn take_action(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, String)>,
    Json(request): Json<Execute>,
) -> Response {
    match db
        .take_workspace_workflow_action(&claims, &module, &uid, request)
        .await
    {
        Ok(value) => {
            if value["replayed"] != true {
                publish_live_event(
                    "record.workflow.updated",
                    Some(&claims.uid),
                    json!({"module_uid":module,"record_uid":uid,"requires_refresh":true}),
                );
            }
            reply(StatusCode::OK, value)
        }
        Err(e) => failure(e),
    }
}
pub(crate) fn routes() -> Router {
    Router::new()
        .route("/mx/v1/modules/{module}/work-queue", get(get_queue))
        .route(
            "/mx/v1/modules/{module}/records/{record}/workflow",
            get(get_status),
        )
        .route(
            "/mx/v1/modules/{module}/records/{record}/workflow/history",
            get(get_history),
        )
        .route(
            "/mx/v1/modules/{module}/records/{record}/workflow/actions",
            post(take_action),
        )
        .layer(axum::middleware::from_fn(auth))
}
