//! Existing Drive HTTP contracts using only the Origin PostgreSQL repository.
use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    middleware::auth::Claims,
    origin::postgres::{Error, drive::Listing},
};
use axum::{
    Json,
    extract::{Path, Query},
    http::StatusCode,
    response::Response,
};
use serde::Deserialize;
use serde_json::{Value, json};
fn response(result: Result<Value, Error>) -> Response {
    match result {
        Ok(v) => reply(StatusCode::OK, v),
        Err(Error::NotFound) => reply(
            StatusCode::NOT_FOUND,
            json!({"response":"File or folder not found."}),
        ),
        Err(e) => {
            if matches!(e, Error::Database(_) | Error::Identity) {
                tracing::error!(error=%e,"Origin Drive metadata operation failed; transaction not acknowledged");
            }
            failure(e)
        }
    }
}
pub async fn list(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Query(q): Query<Listing>,
) -> Response {
    response(db.list_drive(&claims, q).await)
}
pub async fn neighbors(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Query(q): Query<Listing>,
) -> Response {
    response(db.drive_neighbors(&claims, &uid, q).await)
}
pub async fn item(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    response(db.drive_item(&claims, &uid).await)
}
#[derive(Deserialize)]
pub struct Folder {
    operation_uid: String,
    name: String,
    parent_uid: Option<String>,
}
pub async fn create_folder(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(r): Json<Folder>,
) -> Response {
    response(
        db.drive_folder(&claims, &r.operation_uid, &r.name, r.parent_uid.as_deref())
            .await,
    )
}
#[derive(Deserialize)]
pub struct Change {
    base_revision: i64,
    action: String,
    name: Option<String>,
    parent_uid: Option<String>,
}
pub async fn change(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Json(r): Json<Change>,
) -> Response {
    response(
        db.change_drive_item(
            &claims,
            &uid,
            r.base_revision,
            &r.action,
            r.name.as_deref(),
            r.parent_uid.as_deref(),
        )
        .await,
    )
}
#[derive(Deserialize)]
pub struct Star {
    starred: bool,
}
pub async fn star(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Json(r): Json<Star>,
) -> Response {
    response(db.star_drive_item(&claims, &uid, r.starred).await)
}
pub async fn history(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    response(db.drive_history(&claims, &uid).await)
}
pub async fn office(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    response(db.drive_office(&claims, &uid).await)
}
pub async fn quota(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    response(db.drive_quota(&claims, &uid, None).await)
}
#[derive(Deserialize)]
pub struct Quota {
    base_revision: i64,
    quota_bytes: Option<i64>,
}
pub async fn set_quota(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Json(r): Json<Quota>,
) -> Response {
    response(
        db.drive_quota(&claims, &uid, Some((r.base_revision, r.quota_bytes)))
            .await,
    )
}
pub async fn purge(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    response(db.purge_drive(&claims,Some(&uid)).await.map(|n|json!({"removed":n,"storage_cleanup":"queued","response":"Removed from MX Origin. Native object cleanup is queued after retained references and active readers are released."})))
}
pub async fn empty_trash(WorkspaceDatabase(db): WorkspaceDatabase, claims: Claims) -> Response {
    response(db.purge_drive(&claims,None).await.map(|n|json!({"removed":n,"storage_cleanup":"queued","response":"Removed from MX Origin. Native object cleanup is queued after retained references and active readers are released."})))
}
#[derive(Deserialize)]
pub struct Search {
    #[serde(default)]
    q: String,
}
pub async fn people(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Query(q): Query<Search>,
) -> Response {
    response(db.drive_people(&claims, &q.q).await)
}
pub async fn spaces(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Query(q): Query<Search>,
) -> Response {
    response(db.drive_spaces(&claims, &q.q).await)
}
pub async fn sharing(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    response(db.drive_sharing(&claims, &uid).await)
}
#[derive(Deserialize)]
pub struct Grant {
    user_uid: Option<String>,
    space_uid: Option<String>,
    role: Option<String>,
}
pub async fn grant(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Json(r): Json<Grant>,
) -> Response {
    response(
        db.grant_drive(
            &claims,
            &uid,
            r.user_uid.as_deref(),
            r.space_uid.as_deref(),
            r.role.as_deref(),
        )
        .await,
    )
}
pub async fn transfer(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(r): Json<crate::origin::postgres::drive::transfers::Transfer>,
) -> Response {
    response(db.transfer_drive(&claims, r).await)
}
pub async fn restore_version(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Json(r): Json<crate::origin::postgres::drive::transfers::Restore>,
) -> Response {
    response(db.restore_drive_version(&claims, &uid, r).await)
}
#[derive(Deserialize)]
pub struct Link {
    expires_at: Option<i64>,
}
pub async fn create_link(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Json(r): Json<Link>,
) -> Response {
    response(db.create_drive_link(&claims, &uid, r.expires_at).await)
}
pub async fn revoke_link(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((uid, link)): Path<(String, String)>,
) -> Response {
    response(db.revoke_drive_link(&claims, &uid, &link).await)
}
#[derive(Deserialize)]
pub struct SharedPage {
    #[serde(default)]
    q: String,
    #[serde(default)]
    offset: usize,
}
pub async fn conversation_items(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(channel): Path<String>,
    Query(q): Query<SharedPage>,
) -> Response {
    response(
        db.conversation_drive_items(&claims, &channel, &q.q, q.offset)
            .await,
    )
}
pub async fn guest(
    WorkspaceDatabase(db): WorkspaceDatabase,
    Path(token): Path<String>,
    Query(q): Query<crate::origin::postgres::drive::public::Guest>,
) -> Response {
    private(response(db.guest_drive(&token, q, false).await))
}
pub async fn guest_neighbors(
    WorkspaceDatabase(db): WorkspaceDatabase,
    Path(token): Path<String>,
    Query(q): Query<crate::origin::postgres::drive::public::Guest>,
) -> Response {
    private(response(db.guest_drive(&token, q, true).await))
}
fn private(mut response: Response) -> Response {
    response.headers_mut().insert(
        "cache-control",
        axum::http::HeaderValue::from_static("private, no-store"),
    );
    response.headers_mut().insert(
        "referrer-policy",
        axum::http::HeaderValue::from_static("no-referrer"),
    );
    response.headers_mut().insert(
        "x-content-type-options",
        axum::http::HeaderValue::from_static("nosniff"),
    );
    response
}
