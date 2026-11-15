use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    api::books::{Command, Configuration, Page},
    middleware::auth::{Claims, auth},
    origin::postgres::Error,
};
use axum::{
    Json, Router,
    extract::{Path, Query},
    http::StatusCode,
    response::Response,
    routing::{get, post},
};
use serde_json::json;
fn failed(e: Error) -> Response {
    match e {
        Error::Database(_) => reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"response":"The book operation could not be confirmed. Retry the same operation; do not enter it a second time."}),
        ),
        e => failure(e),
    }
}
async fn get_info(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
) -> Response {
    match db.workspace_books(&claims, &module).await {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failed(e),
    }
}
async fn put_info(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
    Json(v): Json<Configuration>,
) -> Response {
    match db.save_workspace_books(&claims, &module, v).await {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failed(e),
    }
}
async fn command(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
    Json(v): Json<Command>,
) -> Response {
    match db.execute_workspace_book(&claims, &module, v).await {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failed(e),
    }
}
async fn list(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, kind)): Path<(String, String)>,
    Query(page): Query<Page>,
) -> Response {
    match db
        .list_workspace_books(&claims, &module, &kind, page.after.unwrap_or(0))
        .await
    {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failed(e),
    }
}
async fn detail(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, String)>,
) -> Response {
    match db.workspace_book_journal(&claims, &module, &uid).await {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failed(e),
    }
}
pub(crate) fn routes() -> Router {
    Router::new()
        .route("/mx/v1/modules/{module}/books", get(get_info).put(put_info))
        .route("/mx/v1/modules/{module}/books/commands", post(command))
        .route("/mx/v1/modules/{module}/books/list/{kind}", get(list))
        .route("/mx/v1/modules/{module}/books/journals/{uid}", get(detail))
        .layer(axum::middleware::from_fn(auth))
}
