use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    api::{live::publish_live_event, workflows::SaveConfiguration, workspace_views::Configuration},
    middleware::auth::{Claims, auth},
};
use axum::{
    Json, Router,
    extract::{Path, Query},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::get,
};
use serde::Deserialize;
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
#[derive(Deserialize)]
struct ProcessQuery {
    include_existing_records: Option<bool>,
}

async fn get_process(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
    Query(query): Query<ProcessQuery>,
) -> Response {
    match db
        .workspace_process(
            &claims,
            &module,
            query.include_existing_records.unwrap_or(true),
        )
        .await
    {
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
async fn plan_image(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, view, version)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    match db.pin_plan_image(&claims, &module, &view, &version).await {
        Ok((meta, object, pin)) => {
            super::files::stream_pinned(db, meta, object, pin, headers, true).await
        }
        Err(error) => failure(error),
    }
}
async fn plan_search(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, view)): Path<(String, String)>,
    Query(options): Query<crate::origin::postgres::plan_views::PlanQuery>,
) -> Response {
    match db.search_plan(&claims, &module, &view, options).await {
        Ok(value) => reply(StatusCode::OK, value),
        Err(error) => failure(error),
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
        .route(
            "/mx/v1/modules/{module}/workspace/plan/{view}/image/{version}",
            get(plan_image),
        )
        .route(
            "/mx/v1/modules/{module}/workspace/plan/{view}/records",
            get(plan_search),
        )
        .layer(axum::middleware::from_fn(auth))
}
