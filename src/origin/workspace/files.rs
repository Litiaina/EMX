use super::{
    WorkspaceDatabase,
    assets::{MAX_BYTES as MAX_PHOTO_BYTES, valid_image},
    schema::{failure, reply},
};
use crate::{
    api::{
        mx::handler::AttachmentMutationQuery,
        upload_limits::{UPLOAD_IDLE, UploadLimit, read_file, upload_progress},
    },
    middleware::auth::Claims,
    origin::{
        postgres::{Database, Error, files::NewFile},
        storage,
    },
};
use axum::{
    Extension, Json,
    body::Body,
    extract::{Multipart, Path, Query},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use uuid::Uuid;

pub(super) fn delivery_error(error: Error) -> Response {
    match error {
        Error::Storage(code) => reply(
            match code {
                507 => StatusCode::INSUFFICIENT_STORAGE,
                429 => StatusCode::TOO_MANY_REQUESTS,
                502 => StatusCode::BAD_GATEWAY,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            },
            json!({"error":"file_delivery_unavailable","response":"Origin could not complete this file read or archive. Check storage availability and temporary-disk capacity, then request the download again. No complete archive was returned.","storage_status":code}),
        ),
        Error::NotFound => reply(
            StatusCode::NOT_FOUND,
            json!({"response":"The file is no longer available or your account cannot access it."}),
        ),
        Error::Database(code) => {
            tracing::error!(sqlstate=%code,"Origin file delivery metadata could not be read");
            reply(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({"response":"Origin could not confirm this file read. Retry after reconnecting."}),
            )
        }
        e => failure(e),
    }
}
pub(super) fn transfer_error(error: Error, operation: Option<Uuid>) -> Response {
    let operation = operation.map(|o| o.to_string());
    match error {
        Error::Storage(status) => reply(
            match status {
                507 => StatusCode::INSUFFICIENT_STORAGE,
                429 => StatusCode::TOO_MANY_REQUESTS,
                502 => StatusCode::BAD_GATEWAY,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            },
            json!({"error":"native_storage_unavailable","response":"The original upload identity is retained. Native storage did not confirm completion; do not assume this file was saved.","operation_uid":operation,"storage_status":status}),
        ),
        Error::NoPlacement => reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"no_storage_placement","response":"No verified writable N1 pool is available. Retry when storage is back online.","operation_uid":operation}),
        ),
        Error::StorageCapacity {
            requested,
            available,
        } => reply(
            StatusCode::INSUFFICIENT_STORAGE,
            json!({"error":"storage_capacity","response":"No writable N1 pool has enough allocation budget for this file. Ask your administrator to review the storage pool budget.","operation_uid":operation,"requested_bytes":requested,"available_bytes":available}),
        ),
        Error::LeaseLost => reply(
            StatusCode::CONFLICT,
            json!({"response":"This original upload is being processed by another worker. Retry the same operation, not a new upload.","operation_uid":operation}),
        ),
        Error::Conflict(message) => reply(
            StatusCode::CONFLICT,
            json!({"response":message,"operation_uid":operation}),
        ),
        Error::Database(code) if matches!(code.as_str(), "55P03" | "57014" | "pool_timeout") => {
            tracing::warn!(sqlstate=%code,operation_uid=?operation,"EMX upload database deadline expired");
            reply(
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"error":"upload_database_busy","response":"EMX timed out waiting for the database to confirm this upload. Retry with the same file to check its status.","operation_uid":operation}),
            )
        }
        Error::Database(code) => {
            tracing::error!(sqlstate=%code,operation_uid=?operation,"Origin file publication was not confirmed; original operation retained");
            reply(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({"response":"EMX could not confirm the file publication. Preserve and retry this same upload operation; do not assume the save succeeded.","operation_uid":operation}),
            )
        }
        other => failure(other),
    }
}
pub async fn upload_mx_attachment_field(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((record, field)): Path<(String, String)>,
    Extension(limit): Extension<UploadLimit>,
    mut multipart: Multipart,
) -> Response {
    let profile_photo = match db.authorize_record_upload(&claims, &record, &field).await {
        Ok(mode) => mode,
        Err(error) => return failure(error),
    };
    let photo_limit = profile_photo && (limit.bytes == 0 || limit.bytes > MAX_PHOTO_BYTES);
    let file_limit = if photo_limit {
        UploadLimit {
            bytes: MAX_PHOTO_BYTES,
            name: "profile photo",
        }
    } else {
        limit
    };
    let mut base = None;
    let mut operation = None;
    let mut files = Vec::new();
    let mut revision = 0;
    loop {
        let part = match upload_progress(multipart.next_field(), UPLOAD_IDLE).await {
            Err(response) => return response,
            Ok(Ok(Some(f))) => f,
            Ok(Ok(None)) => break,
            Ok(Err(_)) => {
                return reply(
                    StatusCode::BAD_REQUEST,
                    json!({"response":"The multipart transfer was incomplete.","attachments":files,"record_revision":revision}),
                );
            }
        };
        if matches!(part.name(), Some("base_revision" | "operation_uid")) {
            if !files.is_empty() {
                return reply(
                    StatusCode::BAD_REQUEST,
                    json!({"response":"Upload metadata must precede the files."}),
                );
            }
            let name = part.name().unwrap().to_owned();
            let mut part = part;
            let mut bytes = Vec::new();
            loop {
                match upload_progress(part.chunk(), UPLOAD_IDLE).await {
                    Err(response) => return response,
                    Ok(Ok(Some(b))) if bytes.len() + b.len() <= 64 => bytes.extend_from_slice(&b),
                    Ok(Ok(None)) => break,
                    _ => {
                        return reply(
                            StatusCode::BAD_REQUEST,
                            json!({"response":"Invalid attachment metadata."}),
                        );
                    }
                }
            }
            let text = std::str::from_utf8(&bytes).unwrap_or("");
            if name == "base_revision" {
                base = text.parse::<i64>().ok().filter(|n| *n > 0);
            } else {
                operation = Uuid::parse_str(text).ok();
                if operation.is_none() {
                    return reply(
                        StatusCode::BAD_REQUEST,
                        json!({"response":"Invalid upload operation ID."}),
                    );
                }
            }
            continue;
        }
        let Some(base_revision) = base else {
            return reply(
                StatusCode::BAD_REQUEST,
                json!({"response":"Send the loaded base_revision before files."}),
            );
        };
        if part.name() != Some("files") {
            return reply(
                StatusCode::BAD_REQUEST,
                json!({"response":"Use base_revision, optional operation_uid, then files."}),
            );
        }
        let name = part.file_name().unwrap_or("attachment.bin").to_owned();
        let mut mime = part
            .content_type()
            .unwrap_or("application/octet-stream")
            .to_owned();
        let root = *operation.get_or_insert_with(Uuid::new_v4);
        let op = if files.is_empty() {
            root
        } else {
            let mut h = Sha256::new();
            h.update(root.as_bytes());
            h.update((files.len() as u64).to_be_bytes());
            Uuid::from_bytes(h.finalize()[..16].try_into().expect("digest prefix"))
        };
        let mut spool = match read_file(part, Extension(file_limit)).await {
            Ok(s) => s,
            Err(e) if photo_limit && e.status() == StatusCode::PAYLOAD_TOO_LARGE => {
                return reply(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    json!({"response":"Choose a profile photo up to 5 MiB."}),
                );
            }
            Err(e) => return e,
        };
        if spool.is_empty() {
            return reply(
                StatusCode::BAD_REQUEST,
                json!({"response":"Attachment is empty."}),
            );
        }
        if profile_photo {
            let end = match upload_progress(multipart.next_field(), UPLOAD_IDLE).await {
                Ok(result) => result,
                Err(response) => return response,
            };
            if !matches!(end, Ok(None)) {
                return reply(
                    StatusCode::BAD_REQUEST,
                    json!({"response":"Choose one profile photo per upload."}),
                );
            }
            let Some((_, image_type)) =
                crate::api::account::handler::profile_photo_type(&mime, &name)
            else {
                return reply(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    json!({"response":"Choose a PNG, JPEG, WebP or GIF profile photo."}),
                );
            };
            let mut bytes = Vec::with_capacity(spool.len());
            if spool.file.read_to_end(&mut bytes).await.is_err()
                || spool.file.rewind().await.is_err()
            {
                return transfer_error(Error::Storage(503), Some(op));
            }
            if let Err(error) = valid_image(bytes, image_type).await {
                return error;
            }
            mime = image_type.into();
        }
        let sha256 = match storage::digest(&mut spool).await {
            Ok(d) => d,
            Err(e) => return transfer_error(e, Some(op)),
        };
        let file = NewFile {
            operation: op,
            record: record.clone(),
            field: field.clone(),
            base: base_revision,
            name,
            mime,
            size: spool.len() as i64,
            sha256,
            profile_photo,
        };
        let (_, logical) = match db.begin_record_file(&claims, &file).await {
            Ok(u) => u,
            Err(e) => return transfer_error(e, Some(op)),
        };
        // Once the complete body and intent are accepted, retain the private
        // spool and worker through a client disconnect. Publication still
        // rechecks current authority/revision; it never forces a stale save.
        let work_db = db.clone();
        let work_claims = claims.clone();
        let outcome = tokio::spawn(async move {
            let object =
                storage::store_file(&work_db, op, &logical, &file.mime, &mut spool, &file.sha256)
                    .await?;
            work_db
                .publish_record_file(&work_claims, &file, object.uid)
                .await
        })
        .await;
        let outcome = match outcome {
            Ok(result) => result,
            Err(_) => return transfer_error(Error::Storage(503), Some(op)),
        };
        match outcome {
            Ok((meta, r)) => {
                files.push(meta);
                revision = r;
                base = Some(r);
                if profile_photo {
                    break;
                }
            }
            Err(e) => return transfer_error(e, Some(op)),
        }
    }
    if files.is_empty() {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"response":"No files were provided."}),
        );
    }
    reply(
        StatusCode::CREATED,
        json!({"attachments":files,"record_revision":revision,"operation_uid":operation.map(|o|o.to_string())}),
    )
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RenameAttachment {
    pub name: String,
    pub base_revision: i64,
}

pub(super) fn rename_response(result: crate::origin::postgres::Result<(Value, i64)>) -> Response {
    match result {
        Ok((file, revision)) => reply(
            StatusCode::OK,
            json!({"attachment":file,"record_revision":revision}),
        ),
        Err(error) => failure(error),
    }
}

pub(crate) async fn rename_mx_attachment(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((record, uid)): Path<(String, String)>,
    Json(change): Json<RenameAttachment>,
) -> Response {
    rename_response(
        db.rename_record_file(&claims, &record, &uid, &change.name, change.base_revision)
            .await,
    )
}

pub async fn delete_mx_attachment(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((record, uid)): Path<(String, String)>,
    Query(q): Query<AttachmentMutationQuery>,
) -> Response {
    match db
        .delete_record_file(&claims, &record, &uid, q.base_revision)
        .await
    {
        Ok(r) => reply(
            StatusCode::OK,
            json!({"response":"attachment deleted","record_revision":r}),
        ),
        Err(e) => failure(e),
    }
}

fn range(headers: &HeaderMap, size: u64) -> Result<(u64, u64, bool), ()> {
    let Some(value) = headers.get(header::RANGE) else {
        return Ok((0, size, false));
    };
    let text = value
        .to_str()
        .map_err(|_| ())?
        .strip_prefix("bytes=")
        .ok_or(())?;
    let (a, b) = text.split_once('-').ok_or(())?;
    if size == 0 || text.contains(',') {
        return Err(());
    }
    if a.is_empty() {
        let suffix = b.parse::<u64>().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        let length = suffix.min(size);
        Ok((size - length, length, true))
    } else {
        let start = a.parse::<u64>().map_err(|_| ())?;
        let end = if b.is_empty() {
            size - 1
        } else {
            b.parse::<u64>().map_err(|_| ())?.min(size - 1)
        };
        if start >= size || end < start {
            return Err(());
        }
        Ok((start, end - start + 1, true))
    }
}
async fn stream(
    db: Database,
    claims: Claims,
    record: String,
    uid: String,
    headers: HeaderMap,
    inline: bool,
) -> Response {
    let (meta, object, pin) = match db.pin_record_file(&claims, &record, &uid).await {
        Ok(f) => f,
        Err(e) => return failure(e),
    };
    stream_pinned(db, meta, object, pin, headers, inline).await
}
/// A bounded delivery path for every business owner. The task owns its pin
/// through cancellation during native connect/stat as well as response streaming.
pub(super) async fn stream_pinned(
    db: Database,
    meta: serde_json::Value,
    object: Uuid,
    pin: Uuid,
    headers: HeaderMap,
    inline: bool,
) -> Response {
    let size = meta["size"].as_u64().unwrap_or(0);
    let (offset, length, partial) = match range(&headers, size) {
        Ok(r) => r,
        Err(()) => {
            tokio::spawn(async move { db.unpin(pin).await });
            return (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, format!("bytes */{size}"))],
            )
                .into_response();
        }
    };
    let (reader, mut writer) = tokio::io::duplex(256 * 1024);
    let (ready, admitted) = tokio::sync::oneshot::channel();
    let (sender, completed) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let prepared = async {
            let route = db.route(object).await?;
            if route.object.state != "ready" {
                return Err(Error::NotFound);
            }
            let key = route.object.link_key.clone().ok_or(Error::Identity)?;
            let client = storage::client(&route).await?;
            let mut connection = client.connect().await.map_err(storage::failure)?;
            let stat = connection
                .control(n1_native_client::Command::ObjectStat {
                    object_key: key.clone(),
                })
                .await
                .map_err(storage::failure)?;
            if stat["total_bytes"].as_u64() != Some(size) {
                return Err(Error::Storage(502));
            }
            Ok((connection, key))
        }
        .await;
        let success = match prepared {
            Ok((mut connection, key)) => {
                if ready.send(Ok(())).is_err() {
                    false
                } else {
                    matches!(connection.download(key,offset,Some(length),&mut writer).await,Ok(n) if n==length)
                }
            }
            Err(e) => {
                let _ = ready.send(Err(e));
                false
            }
        };
        drop(writer);
        // The transfer has joined before releasing the persistent pin. A
        // dropped response closes the reader, waking a blocked writer safely.
        let released = db.unpin(pin).await;
        let success = success && released.is_ok();
        let _ = sender.send(success);
    });
    match admitted.await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return delivery_error(e),
        Err(_) => return delivery_error(Error::Storage(503)),
    }
    let body = futures::stream::unfold(
        (reader, Some(completed), false, length),
        |(mut reader, mut completed, done, remaining)| async move {
            if done {
                return None;
            }
            let mut data = vec![0u8; 65536];
            match reader.read(&mut data).await {
                Ok(n) if n > 0 => {
                    if n as u64 > remaining {
                        return Some((
                            Err(std::io::Error::other(
                                "Native file exceeded its declared length",
                            )),
                            (reader, completed, true, 0),
                        ));
                    }
                    data.truncate(n);
                    let remaining = remaining - n as u64;
                    if remaining == 0 {
                        let good = match completed.take() {
                            Some(c) => c.await.unwrap_or(false),
                            None => false,
                        };
                        if !good {
                            return Some((
                                Err(std::io::Error::other("Native file delivery was incomplete")),
                                (reader, completed, true, 0),
                            ));
                        }
                    }
                    Some((
                        Ok::<_, std::io::Error>(data),
                        (reader, completed, remaining == 0, remaining),
                    ))
                }
                Ok(_) => {
                    let good = match completed.take() {
                        Some(c) => c.await.unwrap_or(false),
                        None => false,
                    };
                    if good && remaining == 0 {
                        None
                    } else {
                        Some((
                            Err(std::io::Error::other("Native file delivery was incomplete")),
                            (reader, completed, true, remaining),
                        ))
                    }
                }
                Err(e) => Some((Err(e), (reader, completed, true, remaining))),
            }
        },
    );
    let name = meta["download_name"]
        .as_str()
        .or_else(|| meta["file_name"].as_str())
        .unwrap_or("attachment.bin");
    let fallback: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let encoded: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    let mime_type = meta["mime_type"]
        .as_str()
        .unwrap_or("application/octet-stream");
    // Chromium's native PDF viewer cannot paint inside a CSP sandbox.
    // Keep downloads and other MIME types sandboxed. Inline PDF responses
    // still prohibit script, external resources and third-party framing.
    let content_policy = if inline && mime_type.eq_ignore_ascii_case("application/pdf") {
        "default-src 'none'; frame-ancestors 'self'; base-uri 'none'; form-action 'none'"
    } else {
        "sandbox; default-src 'none'"
    };
    let mut response = Response::builder()
        .status(if partial {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        })
        .header(header::CONTENT_TYPE, mime_type)
        .header(header::CONTENT_LENGTH, length.to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(
            header::CONTENT_DISPOSITION,
            format!(
                "{}; filename=\"{fallback}\"; filename*=UTF-8''{encoded}",
                if inline { "inline" } else { "attachment" }
            ),
        )
        .header(header::CACHE_CONTROL, "private, no-store")
        .header("x-content-type-options", "nosniff")
        .header("content-security-policy", content_policy);
    if partial {
        response = response.header(
            header::CONTENT_RANGE,
            format!("bytes {offset}-{}/{size}", offset + length - 1),
        );
    }
    response
        .body(Body::from_stream(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}
pub async fn download_mx_attachment(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((record, uid)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    stream(db, claims, record, uid, headers, false).await
}
pub async fn preview_mx_attachment(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((record, uid)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let (meta, object, pin) = match db.pin_record_file(&claims, &record, &uid).await {
        Ok(v) => v,
        Err(e) => return failure(e),
    };
    preview_pinned(db, meta, object, pin, headers).await
}
pub(super) async fn preview_pinned(
    db: Database,
    meta: serde_json::Value,
    object: Uuid,
    pin: Uuid,
    headers: HeaderMap,
) -> Response {
    use crate::api::mx::handler::{
        check_office_preview_size, generate_office_pdf_preview, inline_attachment_response,
        office_preview_supported,
    };
    let name = meta["file_name"].as_str().unwrap_or("document").to_owned();
    if !office_preview_supported(&name) {
        return stream_pinned(db, meta, object, pin, headers, true).await;
    }
    let size = meta["size"].as_u64().unwrap_or(u64::MAX);
    if let Err(message) = check_office_preview_size(size) {
        tokio::spawn(async move { db.unpin(pin).await });
        return reply(StatusCode::PAYLOAD_TOO_LARGE, json!({"response":message}));
    }
    // Keep ownership if the HTTP caller disconnects. The detached owned task
    // completes the bounded read and unpins only after native I/O has joined.
    let original = tokio::spawn(async move {
        let result = async {
            let route = db.route(object).await?;
            let key = route.object.link_key.clone().ok_or(Error::Identity)?;
            let client = storage::client(&route).await?;
            let mut connection = client.connect().await.map_err(storage::failure)?;
            let mut bytes = Vec::new();
            let n = connection
                .download(key, 0, Some(size), &mut bytes)
                .await
                .map_err(storage::failure)?;
            if n != size || bytes.len() as u64 != size {
                return Err(Error::Storage(502));
            }
            Ok(bytes)
        }
        .await;
        let release = db.unpin(pin).await;
        match release {
            Ok(()) => result,
            Err(e) => Err(e),
        }
    })
    .await;
    let original = match original {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return delivery_error(e),
        Err(_) => return delivery_error(Error::Storage(503)),
    };
    match generate_office_pdf_preview(&name, original).await {
        Ok(pdf) => {
            let filename = format!(
                "{}.pdf",
                name.rsplit_once('.').map(|(base, _)| base).unwrap_or(&name)
            );
            inline_attachment_response(pdf, "application/pdf", &filename)
        }
        Err(message) => reply(StatusCode::SERVICE_UNAVAILABLE, json!({"response":message})),
    }
}
pub async fn issue_mx_attachment_preview_ticket(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((record, uid)): Path<(String, String)>,
) -> Response {
    match db.record_file_ticket(&claims, &record, &uid).await {
        Ok((ticket, meta)) => reply(
            StatusCode::CREATED,
            json!({"url":format!("/mx/v1/records/media/{ticket}"),"file_name":meta["file_name"],"mime_type":meta["mime_type"],"expires_in_seconds":900}),
        ),
        Err(e) => failure(e),
    }
}
pub async fn stream_mx_attachment(
    WorkspaceDatabase(db): WorkspaceDatabase,
    Path(ticket): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Ok(ticket) = Uuid::parse_str(&ticket) else {
        return failure(Error::NotFound);
    };
    match db.ticket_identity(ticket).await {
        Ok((claims, record, uid)) => stream(db, claims, record, uid, headers, true).await,
        Err(e) => failure(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn upload_database_deadlines_preserve_retry_identity() {
        let operation = Uuid::new_v4();
        let response = transfer_error(Error::Database("57014".into()), Some(operation));
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(response.into_body(), 1024).await.unwrap();
        let details: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(details["error"], "upload_database_busy");
        assert_eq!(details["operation_uid"], operation.to_string());
    }

    #[test]
    fn native_download_ranges_are_exact_and_reject_unsatisfiable_requests() {
        for (text, expected) in [
            ("bytes=2-5", Ok((2, 4, true))),
            ("bytes=8-", Ok((8, 2, true))),
            ("bytes=-4", Ok((6, 4, true))),
            ("bytes=-20", Ok((0, 10, true))),
            ("bytes=5-99", Ok((5, 5, true))),
            ("bytes=10-", Err(())),
            ("bytes=-0", Err(())),
            ("bytes=5-2", Err(())),
            ("bytes=1-2,4-5", Err(())),
        ] {
            let mut h = HeaderMap::new();
            h.insert(header::RANGE, text.parse().unwrap());
            assert_eq!(range(&h, 10), expected);
        }
        assert_eq!(range(&HeaderMap::new(), 0), Ok((0, 0, false)));
    }
}
