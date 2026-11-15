use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::middleware::auth::{Claims, auth};
use axum::{
    Json, Router,
    extract::{Path, Query},
    http::StatusCode,
    response::Response,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::Value;
#[derive(Deserialize)]
struct Options {
    q: Option<String>,
    page: Option<usize>,
}
#[derive(Deserialize)]
struct Preview {
    value: Value,
}
async fn options(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Query(query): Query<Options>,
) -> Response {
    match db
        .relationship_options(&claims, &uid, query.q, query.page)
        .await
    {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failure(e),
    }
}
async fn preview(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Json(query): Json<Preview>,
) -> Response {
    match db.relationship_preview(&claims, &uid, query.value).await {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failure(e),
    }
}
async fn related(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, String)>,
    Query(query): Query<Options>,
) -> Response {
    match db
        .related_workspace_records(&claims, &module, &uid, query.page)
        .await
    {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failure(e),
    }
}
pub(crate) fn routes() -> Router {
    Router::new()
        .route("/mx/v1/relationships/{field}/options", get(options))
        .route("/mx/v1/relationships/{field}/preview", post(preview))
        .route(
            "/mx/v1/relationships/{module}/{record}/related",
            get(related),
        )
        .layer(axum::middleware::from_fn(auth))
}
