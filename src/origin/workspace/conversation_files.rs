//! Native Collaboration files, with the existing web/API response contract.
use super::{
    WorkspaceDatabase,
    files::{preview_pinned, stream_pinned, transfer_error},
    schema::{failure, reply},
};
use crate::{
    api::{
        collaboration::safe_component,
        upload_limits::{UPLOAD_IDLE, UploadLimit, read_file, upload_progress},
    },
    middleware::auth::Claims,
    origin::{postgres::conversation_files::NewMessageFile, storage},
};
use axum::{
    Extension,
    extract::{Multipart, Path},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde_json::json;
use uuid::Uuid;

pub async fn upload_message_file(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(message): Path<String>,
    Extension(limit): Extension<UploadLimit>,
    mut multipart: Multipart,
) -> Response {
    if let Err(e) = db.authorize_message_upload(&claims, &message).await {
        return failure(e);
    }
    let mut operation = None;
    let mut spool = None;
    loop {
        let field = match upload_progress(multipart.next_field(), UPLOAD_IDLE).await {
            Err(response) => return response,
            Ok(Ok(Some(f))) => f,
            Ok(Ok(None)) => break,
            Ok(Err(_)) => {
                return reply(
                    StatusCode::BAD_REQUEST,
                    json!({"response":"The shared-file transfer was incomplete."}),
                );
            }
        };
        if field.name() == Some("operation_uid") && spool.is_none() && operation.is_none() {
            let mut field = field;
            let mut bytes = Vec::new();
            loop {
                match upload_progress(field.chunk(), UPLOAD_IDLE).await {
                    Err(response) => return response,
                    Ok(Ok(Some(b))) if bytes.len() + b.len() <= 36 => bytes.extend_from_slice(&b),
                    Ok(Ok(None)) => break,
                    _ => {
                        return reply(
                            StatusCode::BAD_REQUEST,
                            json!({"response":"Invalid upload operation ID."}),
                        );
                    }
                }
            }
            operation = std::str::from_utf8(&bytes)
                .ok()
                .and_then(|s| Uuid::parse_str(s).ok());
            if operation.is_none() {
                return reply(
                    StatusCode::BAD_REQUEST,
                    json!({"response":"Invalid upload operation ID."}),
                );
            }
            continue;
        }
        if field.name() != Some("file") || spool.is_some() {
            return reply(
                StatusCode::BAD_REQUEST,
                json!({"response":"Send optional operation_uid, then exactly one file."}),
            );
        }
        let name = safe_component(
            field.file_name().unwrap_or("shared-file.bin"),
            "shared-file.bin",
        );
        let mime = field
            .content_type()
            .unwrap_or("application/octet-stream")
            .to_owned();
        let bytes = match read_file(field, Extension(limit)).await {
            Ok(v) => v,
            Err(e) => return e,
        };
        spool = Some((name, mime, bytes));
    }
    let Some((name, mime, mut spool)) = spool else {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"response":"Select a file to share."}),
        );
    };
    let op = operation.unwrap_or_else(Uuid::new_v4);
    let sha256 = match storage::digest(&mut spool).await {
        Ok(v) => v,
        Err(e) => return transfer_error(e, Some(op)),
    };
    let f = NewMessageFile {
        operation: op,
        message,
        name,
        mime,
        size: spool.len() as i64,
        sha256,
    };
    let uid = match db.begin_message_file(&claims, &f).await {
        Ok(v) => v,
        Err(e) => return transfer_error(e, Some(op)),
    };
    let logical = format!("__origin/collaboration/{uid}");
    // A complete body and recorded intent outlive the caller. Publishing still
    // rechecks membership and message liveness after the native finalize ACK.
    let outcome = tokio::spawn(async move {
        let object = storage::store_file(&db, op, &logical, &f.mime, &mut spool, &f.sha256).await?;
        db.publish_message_file(&claims, &f, object.uid).await
    })
    .await;
    match outcome {
        Ok(Ok(file)) => reply(
            StatusCode::CREATED,
            json!({"file":file,"operation_uid":op.to_string()}),
        ),
        Ok(Err(e)) => transfer_error(e, Some(op)),
        Err(_) => transfer_error(crate::origin::postgres::Error::Storage(503), Some(op)),
    }
}
pub async fn download_message_file(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    headers: HeaderMap,
) -> Response {
    match db.pin_message_file(&claims, &uid).await {
        Ok((meta, object, pin)) => stream_pinned(db, meta, object, pin, headers, false).await,
        Err(e) => failure(e),
    }
}
pub async fn preview_message_file(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    headers: HeaderMap,
) -> Response {
    match db.pin_message_file(&claims, &uid).await {
        Ok((meta, object, pin)) => preview_pinned(db, meta, object, pin, headers).await,
        Err(e) => failure(e),
    }
}
pub async fn issue_message_file_preview_ticket(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    match db.message_file_ticket(&claims, &uid).await {
        Ok((ticket, meta)) => reply(
            StatusCode::CREATED,
            json!({"url":format!("/mx/v1/collaboration/media/{ticket}"),"file_name":meta["file_name"],"mime_type":meta["mime_type"],"expires_in_seconds":300}),
        ),
        Err(e) => failure(e),
    }
}
pub async fn stream_message_file(
    WorkspaceDatabase(db): WorkspaceDatabase,
    Path(ticket): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Ok(ticket) = Uuid::parse_str(&ticket) else {
        return failure(crate::origin::postgres::Error::NotFound);
    };
    match db.message_ticket_identity(ticket).await {
        Ok((claims, uid)) => match db.pin_message_file(&claims, &uid).await {
            Ok((meta, object, pin)) => stream_pinned(db, meta, object, pin, headers, true).await,
            Err(e) => failure(e),
        },
        Err(e) => failure(e),
    }
}
