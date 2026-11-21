//! Origin Drive routes use PostgreSQL and native N1 LINK exclusively.
// Synchronous inherited SQLite helpers survive only as exercised regression
// oracles, not alternative server implementations.
#[cfg(test)]
mod listing;
#[cfg(test)]
mod quotas;
#[cfg(test)]
mod sharing;
#[cfg(test)]
mod sharing_tests;
#[cfg(test)]
mod store;
#[cfg(test)]
mod transfers;
#[cfg(test)]
mod uploads;
use crate::middleware::auth::auth;
use axum::{
    Json, Router,
    extract::DefaultBodyLimit,
    http::StatusCode,
    routing::{delete, get, post},
};
#[cfg(test)]
pub(crate) use sharing::message_links;
#[cfg(test)]
pub(crate) use store::ensure as ensure_drive_schema;
pub fn routes() -> Router {
    use crate::origin::workspace::drive as native;
    use crate::origin::workspace::drive_transfers as native_io;
    Router::new()
        .route("/mx/v1/drive", get(native::list))
        .route("/mx/v1/drive/people", get(native::people))
        .route("/mx/v1/drive/spaces", get(native::spaces))
        .route("/mx/v1/drive/conversations/{uid}/items", get(native::conversation_items))
        .route("/mx/v1/drive/folders", post(native::create_folder))
        .route("/mx/v1/drive/transfers", post(native::transfer))
        .route("/mx/v1/drive/admin/quotas/{uid}", get(native::quota).put(native::set_quota))
        .route(
            "/mx/v1/drive/upload",
            post(|| async { (StatusCode::GONE, Json(serde_json::json!({"response":"Use /mx/v1/drive/uploads and its resumable part endpoints. Whole-file buffered uploads are retired."}))) }),
        )
        .route("/mx/v1/drive/uploads", post(native_io::initialize))
        .route(
            "/mx/v1/drive/batch",
            post(crate::origin::workspace::drive_batch::batch).layer(DefaultBodyLimit::max(33 * 1024 * 1024)),
        )
        .route(
            "/mx/v1/drive/uploads/{operation}",
            get(native_io::status).delete(native_io::cancel),
        )
        .route(
            "/mx/v1/drive/uploads/{operation}/parts/{index}",
            axum::routing::put(native_io::part).layer(DefaultBodyLimit::max(native_io::MAX_PART_BYTES)),
        )
        .route(
            "/mx/v1/drive/uploads/{operation}/finish",
            post(native_io::finish),
        )
        .route("/mx/v1/drive/trash/empty", post(native::empty_trash))
        .route(
            "/mx/v1/drive/items/{uid}",
            get(native::item).patch(native::change).delete(native::purge),
        )
        .route("/mx/v1/drive/items/{uid}/star", post(native::star))
        .route("/mx/v1/drive/items/{uid}/sharing", get(native::sharing).post(native::grant))
        .route("/mx/v1/drive/items/{uid}/neighbors", get(native::neighbors))
        .route("/mx/v1/drive/items/{uid}/links", post(native::create_link))
        .route("/mx/v1/drive/items/{uid}/links/{link}", delete(native::revoke_link))
        .route("/mx/v1/drive/items/{uid}/history", get(native::history))
        .route("/mx/v1/drive/items/{uid}/office", get(native::office))
        .route("/mx/v1/drive/items/{uid}/restore-version", post(native::restore_version))
        .route("/mx/v1/drive/items/{uid}/ticket", post(native_io::ticket))
        .route("/mx/v1/drive/items/{uid}/download", get(native_io::download))
        .layer(axum::middleware::from_fn(auth))
}
pub fn public_routes() -> Router {
    Router::new()
        .route(
            "/mx/v1/drive/media/{ticket}",
            get(crate::origin::workspace::drive_transfers::media),
        )
        .route(
            "/mx/v1/drive/guest/{token}",
            get(crate::origin::workspace::drive::guest),
        )
        .route(
            "/mx/v1/drive/guest/{token}/neighbors",
            get(crate::origin::workspace::drive::guest_neighbors),
        )
        .route(
            "/mx/v1/drive/guest/{token}/media/{uid}",
            get(crate::origin::workspace::drive_transfers::guest_media),
        )
}
