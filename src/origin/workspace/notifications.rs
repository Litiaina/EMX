use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    api::notifications::NotificationQuery, middleware::auth::Claims, origin::postgres::Database,
};
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;

pub async fn list_notifications(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Query(q): Query<NotificationQuery>,
) -> Response {
    match db.workspace_notifications(&claims, q).await {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failure(e),
    }
}
pub async fn mark_notification_read(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    match db.read_workspace_notification(&claims, &uid).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => failure(e),
    }
}
pub async fn mark_all_notifications_read(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
) -> Response {
    match db.read_all_workspace_notifications(&claims).await {
        Ok(n) => reply(
            StatusCode::OK,
            json!({"response":"notifications marked as read","updated":n}),
        ),
        Err(e) => failure(e),
    }
}
/// Cancellation rolls back the current job; another process can take it over.
pub(crate) async fn delivery_worker(db: Database) {
    loop {
        match db.deliver_notification_batch().await {
            Ok(true) => tokio::task::yield_now().await,
            Ok(false) => tokio::time::sleep(std::time::Duration::from_millis(250)).await,
            Err(e) => {
                tracing::error!(error=%e,"Origin notification delivery deferred; durable job retained");
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
        }
    }
}
