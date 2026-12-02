use super::{
    WorkspaceDatabase,
    files::{delivery_error, preview_pinned, stream_pinned, transfer_error},
    schema::{failure, reply},
};
use crate::{
    api::upload_limits::{UPLOAD_IDLE, upload_progress},
    middleware::auth::Claims,
    origin::{
        drive_storage,
        postgres::{Error, drive::uploads::Init},
    },
};
use axum::{
    Json,
    body::{Body, Bytes},
    extract::{Path, Query},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use http_body_util::BodyExt;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{sync::LazyLock, time::Duration};
use tokio::sync::Semaphore;
use uuid::Uuid;
pub(crate) use drive_storage::MAX_PART_BYTES;

static PARTS: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(8));
async fn part_permit() -> Result<tokio::sync::SemaphorePermit<'static>, Response> {
    tokio::time::timeout(std::time::Duration::from_secs(10), PARTS.acquire())
        .await
        .map_err(|_| response(Err(Error::Storage(429))))?
        .map_err(|_| response(Err(Error::Storage(429))))
}
async fn read_part(mut body: Body, limit: usize, idle: Duration) -> Result<Bytes, Response> {
    let mut buffer = Vec::new();
    while let Some(frame) = upload_progress(body.frame(), idle).await? {
        let frame = frame.map_err(|_| {
            reply(
                StatusCode::REQUEST_TIMEOUT,
                json!({"response":"The upload part was interrupted. Retry the identical part."}),
            )
        })?;
        if let Ok(data) = frame.into_data() {
            if data.len() > limit.saturating_sub(buffer.len()) {
                return Err(reply(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    json!({"response":"Upload part exceeds the negotiated limit."}),
                ));
            }
            let needed = buffer.len() + data.len();
            if needed > buffer.capacity() {
                let capacity = needed.max(buffer.capacity().saturating_mul(2)).min(limit);
                buffer.reserve_exact(capacity - buffer.len());
            }
            buffer.extend_from_slice(&data);
        }
    }
    Ok(Bytes::from(buffer))
}
fn response(result: Result<Value, Error>) -> Response {
    match result {
        Ok(v) => reply(StatusCode::OK, v),
        Err(Error::LeaseLost) => reply(
            StatusCode::TOO_MANY_REQUESTS,
            json!({"response":"Another worker is processing this same upload. Retry the identical part or operation."}),
        ),
        Err(e) => transfer_error(e, None),
    }
}
fn upload_response(
    result: Result<Value, Error>,
    operation: Option<Uuid>,
    stage: &'static str,
    part_index: Option<u64>,
) -> Response {
    match result {
        Ok(value) => reply(StatusCode::OK, value),
        Err(error) => {
            if matches!(
                error,
                Error::NoPlacement | Error::StorageCapacity { .. } | Error::Storage(_)
            ) {
                tracing::warn!(?operation, stage, ?part_index, reason=%error, "Drive upload could not proceed");
            }
            if error == Error::LeaseLost {
                return response(Err(error));
            }
            transfer_error(error, operation)
        }
    }
}
pub async fn initialize(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(r): Json<Init>,
) -> Response {
    let operation = Uuid::parse_str(&r.operation_uid).ok();
    let task = tokio::spawn(async move {
        let u = db.begin_drive_upload(&claims, r).await?;
        drive_storage::initialize(&db, &claims, &u).await
    });
    upload_response(
        task.await.unwrap_or(Err(Error::Storage(503))),
        operation,
        "initialize",
        None,
    )
}
pub async fn status(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(operation): Path<String>,
) -> Response {
    let Ok(operation) = Uuid::parse_str(&operation) else {
        return failure(Error::NotFound);
    };
    upload_response(
        async {
            let u = db.drive_upload(&claims, operation).await?;
            drive_storage::status(&db, &claims, &u).await
        }
        .await,
        Some(operation),
        "status",
        None,
    )
}
pub async fn part(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((operation, index)): Path<(String, u64)>,
    body: Body,
) -> Response {
    let Ok(operation) = Uuid::parse_str(&operation) else {
        return failure(Error::NotFound);
    };
    let u = match db.drive_upload(&claims, operation).await {
        Ok(u) => u,
        Err(e) => return response(Err(e)),
    };
    if u.completed {
        return response(Err(Error::Conflict("This file is already uploaded.")));
    }
    let permit = match part_permit().await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let bytes = match read_part(body, MAX_PART_BYTES, UPLOAD_IDLE).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let task = tokio::spawn(async move {
        let _permit = permit;
        drive_storage::part(&db, &claims, &u, index, bytes)
            .await
            .map(|()| json!({"stored":true,"index":index}))
    });
    upload_response(
        task.await.unwrap_or(Err(Error::Storage(503))),
        Some(operation),
        "part",
        Some(index),
    )
}
pub async fn finish(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(operation): Path<String>,
) -> Response {
    let Ok(operation) = Uuid::parse_str(&operation) else {
        return failure(Error::NotFound);
    };
    let task = tokio::spawn(async move {
        let u = db.drive_upload(&claims, operation).await?;
        drive_storage::finish(&db, &claims, &u).await
    });
    upload_response(
        task.await.unwrap_or(Err(Error::Storage(503))),
        Some(operation),
        "finish",
        None,
    )
}
pub async fn cancel(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(operation): Path<String>,
) -> Response {
    let Ok(operation) = Uuid::parse_str(&operation) else {
        return failure(Error::NotFound);
    };
    response(
        db.cancel_drive_upload(&claims, operation)
            .await
            .map(|()| json!({"ok":true,"storage_cleanup":"queued"})),
    )
}
#[derive(Deserialize, Default)]
pub(crate) struct Content {
    version_uid: Option<String>,
    #[serde(default)]
    download: bool,
    #[serde(default)]
    office: bool,
}
async fn content(
    db: crate::origin::postgres::Database,
    claims: Claims,
    uid: String,
    q: Content,
    headers: HeaderMap,
) -> Response {
    let task = tokio::spawn(async move {
        let f = match db
            .pin_drive_file(&claims, &uid, q.version_uid.as_deref())
            .await
        {
            Ok(f) => f,
            Err(e) => return delivery_error(e),
        };
        if q.office {
            preview_pinned(db, f.metadata, f.object, f.pin, headers).await
        } else {
            let active = matches!(
                f.metadata["mime_type"].as_str(),
                Some("text/html" | "application/xhtml+xml" | "image/svg+xml")
            );
            stream_pinned(
                db,
                f.metadata,
                f.object,
                f.pin,
                headers,
                !q.download && !active,
            )
            .await
        }
    });
    task.await
        .unwrap_or_else(|_| delivery_error(Error::Storage(503)))
}
pub async fn download(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Query(mut q): Query<Content>,
    headers: HeaderMap,
) -> Response {
    q.download = true;
    content(db, claims, uid, q, headers).await
}
#[derive(Deserialize)]
pub struct Ticket {
    version_uid: Option<String>,
}
pub async fn ticket(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Json(q): Json<Ticket>,
) -> Response {
    response(
        db.drive_file_ticket(&claims, &uid, q.version_uid.as_deref())
            .await,
    )
}
pub async fn media(
    WorkspaceDatabase(db): WorkspaceDatabase,
    Path(token): Path<String>,
    Query(mut q): Query<Content>,
    headers: HeaderMap,
) -> Response {
    match db.drive_ticket_identity(&token).await {
        Ok((claims, uid, version)) => {
            q.version_uid = Some(version);
            content(db, claims, uid, q, headers).await
        }
        Err(e) => delivery_error(e),
    }
}
#[derive(Deserialize)]
pub struct GuestContent {
    revision: Option<i64>,
    #[serde(default)]
    download: bool,
    #[serde(default)]
    office: bool,
}
pub async fn guest_media(
    WorkspaceDatabase(db): WorkspaceDatabase,
    Path((token, uid)): Path<(String, String)>,
    Query(q): Query<GuestContent>,
    headers: HeaderMap,
) -> Response {
    tokio::spawn(async move {
        let f = match db.pin_guest_drive(&token, &uid, q.revision).await {
            Ok(f) => f,
            Err(e) => return delivery_error(e),
        };
        if q.office {
            preview_pinned(db, f.metadata, f.object, f.pin, headers).await
        } else {
            let active = matches!(
                f.metadata["mime_type"].as_str(),
                Some("text/html" | "application/xhtml+xml" | "image/svg+xml")
            );
            stream_pinned(
                db,
                f.metadata,
                f.object,
                f.pin,
                headers,
                !q.download && !active,
            )
            .await
        }
    })
    .await
    .unwrap_or_else(|_| delivery_error(Error::Storage(503)))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn interrupted_body_is_retryable_but_oversized_parts_are_refused() {
        let broken = Body::from_stream(futures::stream::once(async {
            Err::<axum::body::Bytes, _>(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "interrupted",
            ))
        }));
        assert_eq!(
            read_part(broken, 4, UPLOAD_IDLE).await.unwrap_err().status(),
            StatusCode::REQUEST_TIMEOUT
        );
        assert_eq!(
            read_part(Body::from("oversized"), 4, UPLOAD_IDLE)
                .await
                .unwrap_err()
                .status(),
            StatusCode::PAYLOAD_TOO_LARGE
        );
        assert_eq!(
            read_part(Body::from("ok"), 4, UPLOAD_IDLE).await.unwrap(),
            "ok"
        );
    }
    #[tokio::test]
    async fn incomplete_part_gets_a_structured_idle_timeout() {
        use futures::StreamExt;

        let stalled = Body::from_stream(
            futures::stream::once(async { Ok::<_, std::io::Error>(Bytes::from_static(b"partial")) })
                .chain(futures::stream::pending()),
        );
        let response = read_part(stalled, 16, Duration::from_millis(15))
            .await
            .unwrap_err();
        assert_eq!(response.status(), StatusCode::REQUEST_TIMEOUT);
        let body = axum::body::to_bytes(response.into_body(), 1024).await.unwrap();
        let details: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(details["error"], "upload_stalled");
    }

    #[tokio::test]
    async fn contending_parts_wait_without_exceeding_bounded_body_memory() {
        let mut held = Vec::new();
        for _ in 0..8 {
            held.push(PARTS.acquire().await.unwrap());
        }
        let waiting = tokio::spawn(part_permit());
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());
        assert_eq!(PARTS.available_permits(), 0);
        held.pop();
        let admitted = tokio::time::timeout(std::time::Duration::from_secs(1), waiting)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(PARTS.available_permits(), 0);
        drop(admitted);
        drop(held);
        assert_eq!(PARTS.available_permits(), 8);
    }
}
