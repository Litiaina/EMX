//! Existing call API backed by shared PostgreSQL sessions and private live replay.
use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    api::calls::{
        CallSignalRequest, JoinCallRequest, LeaveCallRequest, UpdateCallRequest, valid_signal_data,
    },
    middleware::auth::Claims,
};
use axum::{
    Json,
    extract::{Path, Query},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::Value;
fn response(result: crate::origin::postgres::Result<Value>) -> Response {
    match result {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failure(e),
    }
}
pub async fn list_active_calls(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
) -> Response {
    response(db.active_calls(&claims).await)
}
pub async fn get_call_state(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(channel): Path<String>,
) -> Response {
    response(db.call_state(&claims, &channel).await)
}
pub async fn join_call(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(channel): Path<String>,
    Json(r): Json<JoinCallRequest>,
) -> Response {
    response(db.join_call(&claims, &channel, r).await)
}
pub async fn issue_seminar_token(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(channel): Path<String>,
    Json(r): Json<LeaveCallRequest>,
) -> Response {
    let mut result = response(db.seminar_token(&claims, &channel, &r.session_uid).await);
    result
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    result
}
pub async fn update_call_participant(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(channel): Path<String>,
    Json(r): Json<UpdateCallRequest>,
) -> Response {
    response(db.update_call(&claims, &channel, r).await)
}
pub async fn leave_call(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(channel): Path<String>,
    Query(r): Query<LeaveCallRequest>,
) -> Response {
    match db.leave_call(&claims, &channel, &r.session_uid).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => failure(e),
    }
}
pub async fn relay_call_signal(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(channel): Path<String>,
    Json(r): Json<CallSignalRequest>,
) -> Response {
    if !valid_signal_data(&r.data) {
        return reply(
            StatusCode::PAYLOAD_TOO_LARGE,
            serde_json::json!({"response":"call signal is invalid or too large"}),
        );
    }
    match db.signal_call(&claims, &channel, r).await {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(e) => failure(e),
    }
}
