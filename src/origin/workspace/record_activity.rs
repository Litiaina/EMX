use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    middleware::auth::{Claims, auth},
    origin::postgres::{
        Result,
        record_activity::{Assign, DiscussionQuery, PeopleQuery, PolicyChange, Reply},
    },
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query},
    http::StatusCode,
    response::Response,
    routing::{get, put},
};
use serde_json::Value;

pub(crate) fn routes() -> Router {
    Router::new()
        .route(
            "/mx/v1/modules/{module}/notification-policy",
            get(policy).put(save_policy),
        )
        .route(
            "/mx/v1/modules/{module}/records/{uid}/discussion",
            get(discussion).post(post),
        )
        .route(
            "/mx/v1/modules/{module}/records/{uid}/discussion/people",
            get(people),
        )
        .route(
            "/mx/v1/modules/{module}/records/{uid}/discussion/assignment",
            put(assign),
        )
        .layer(DefaultBodyLimit::max(32 * 1024))
        .layer(axum::middleware::from_fn(auth))
}

fn result(value: Result<Value>) -> Response {
    match value {
        Ok(value) => reply(StatusCode::OK, value),
        Err(error) => failure(error),
    }
}

async fn policy(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
) -> Response {
    result(db.module_notification_policy(&claims, &module, None).await)
}
async fn save_policy(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
    Json(change): Json<PolicyChange>,
) -> Response {
    result(
        db.module_notification_policy(&claims, &module, Some(change))
            .await,
    )
}
async fn discussion(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, String)>,
    Query(options): Query<DiscussionQuery>,
) -> Response {
    result(db.record_discussion(&claims, &module, &uid, options).await)
}
async fn people(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, String)>,
    Query(options): Query<PeopleQuery>,
) -> Response {
    result(db.record_people(&claims, &module, &uid, options).await)
}
async fn post(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, String)>,
    Json(request): Json<Reply>,
) -> Response {
    result(db.add_record_reply(&claims, &module, &uid, request).await)
}
async fn assign(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, String)>,
    Json(request): Json<Assign>,
) -> Response {
    result(db.assign_record(&claims, &module, &uid, request).await)
}
