//! Existing asset HTTP contracts backed only by PostgreSQL/native LINK.
use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    api::upload_limits::{UPLOAD_IDLE, UploadLimit, read_file, upload_progress},
    middleware::auth::Claims,
    origin::{
        postgres::{
            Database, Error,
            assets::{AssetUpload, Kind},
        },
        storage,
    },
};
use axum::{
    Extension,
    body::Body,
    extract::{Multipart, Path},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    io::Cursor,
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    sync::Semaphore,
};
use uuid::Uuid;

pub(super) const MAX_BYTES: usize = 5 * 1024 * 1024;
// Small-asset decoding is optional workspace work, not a reason to allocate
// unbounded pixel buffers or block async application workers.
static IMAGE_WORK: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(4)));
static READ_WORK: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(16)));

fn operation(headers: &HeaderMap) -> Result<Uuid, Response> {
    match headers.get("idempotency-key") {
        None => Ok(Uuid::new_v4()),
        Some(v) => v
            .to_str()
            .ok()
            .and_then(|v| Uuid::parse_str(v).ok())
            .ok_or_else(|| {
                reply(
                    StatusCode::BAD_REQUEST,
                    json!({"response":"Use a UUID Idempotency-Key for a retryable asset upload."}),
                )
            }),
    }
}
pub(super) async fn valid_image(data: Vec<u8>, expected: &'static str) -> Result<(), Response> {
    let permit = tokio::time::timeout(Duration::from_secs(30), IMAGE_WORK.clone().acquire_owned())
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE.into_response())?
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE.into_response())?;
    let valid = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mut reader = image::ImageReader::new(Cursor::new(data))
            .with_guessed_format()
            .ok()?;
        let actual = match reader.format()? {
            image::ImageFormat::Png => "image/png",
            image::ImageFormat::Jpeg => "image/jpeg",
            image::ImageFormat::WebP => "image/webp",
            image::ImageFormat::Gif => "image/gif",
            _ => return None,
        };
        if actual != expected {
            return None;
        }
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(32 * 1024 * 1024);
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);
        reader.limits(limits);
        reader.decode().ok().map(|_| ())
    })
    .await
    .ok()
    .flatten()
    .is_some();
    if valid {
        Ok(())
    } else {
        Err(reply(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            json!({"response":"Select a valid PNG, JPEG, WebP or GIF image with bounded dimensions and matching file type."}),
        ))
    }
}
async fn upload(
    db: Database,
    claims: Claims,
    kind: Kind,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    if let Err(e) = db.authorize_asset_upload(&claims, kind).await {
        return failure(e);
    }
    let op = match operation(&headers) {
        Ok(op) => op,
        Err(e) => return e,
    };
    let field = match upload_progress(multipart.next_field(), UPLOAD_IDLE).await {
        Err(response) => return response,
        Ok(Ok(Some(f))) => f,
        _ => {
            return reply(
                StatusCode::BAD_REQUEST,
                json!({"response":"Select one file to upload."}),
            );
        }
    };
    let name = field.file_name().unwrap_or("asset").to_owned();
    let supplied = field.content_type().unwrap_or("");
    let selected = if kind == Kind::Sound {
        crate::api::preferences::notification_sound_type(supplied, &name)
    } else {
        crate::api::account::handler::profile_photo_type(supplied, &name)
    };
    let Some((_, mime)) = selected else {
        return reply(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            json!({"response":if kind==Kind::Sound{"Select an MP3, WAV, OGG, WebM, M4A or AAC notification sound."}else{"Select a PNG, JPEG, WebP or GIF image."}}),
        );
    };
    let mut spool = match read_file(
        field,
        Extension(UploadLimit {
            bytes: MAX_BYTES,
            name: "workspace asset",
        }),
    )
    .await
    {
        Ok(f) => f,
        Err(e) => return e,
    };
    match upload_progress(multipart.next_field(), UPLOAD_IDLE).await {
        Ok(Ok(None)) => {}
        Err(response) => return response,
        _ => {
            return reply(
                StatusCode::BAD_REQUEST,
                json!({"response":"Send one complete file per upload."}),
            );
        }
    }
    if spool.is_empty() {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"response":"The selected asset is empty."}),
        );
    }
    // Reject extra/incomplete multipart data before accepting native work.
    if !matches!(multipart.next_field().await, Ok(None)) {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"response":"Upload exactly one complete asset file per request."}),
        );
    }
    if kind != Kind::Sound {
        let mut bytes = Vec::with_capacity(spool.len());
        if spool.file.read_to_end(&mut bytes).await.is_err() || spool.file.rewind().await.is_err() {
            return failure(Error::Storage(507));
        }
        if let Err(e) = valid_image(bytes, mime).await {
            return e;
        }
    }
    let sha256 = match storage::digest(&mut spool).await {
        Ok(h) => h,
        Err(e) => return failure(e),
    };
    let file = AssetUpload {
        operation: op,
        kind,
        name,
        mime: mime.into(),
        size: spool.len() as i64,
        sha256,
    };
    if let Err(e) = db.begin_asset(&claims, &file).await {
        return failure(e);
    }
    let logical = file.logical(&claims);
    let work = db.clone();
    // Complete-body ownership survives an HTTP disconnect; revocation/current
    // slot revision are still checked inside transactional publication.
    let outcome = tokio::spawn(async move {
        let object =
            storage::store_file(&work, op, &logical, &file.mime, &mut spool, &file.sha256).await?;
        work.publish_asset(&claims, &file, object.uid).await
    })
    .await;
    match outcome {
        Ok(Ok(mut meta)) => {
            if kind == Kind::Logo {
                match db.deployment_settings().await {
                    Ok((_, config, _)) => {
                        meta = json!({"response":"logo uploaded to N1","logo_url":meta["url"],"config":config});
                    }
                    Err(e) => return failure(e),
                }
            }
            meta["operation_uid"] = json!(op.to_string());
            reply(StatusCode::OK, meta)
        }
        Ok(Err(e)) => super::files::transfer_error(e, Some(op)),
        Err(_) => super::files::transfer_error(Error::Storage(503), Some(op)),
    }
}
async fn read(db: Database, claims: Option<Claims>, kind: Kind, owner: String) -> Response {
    let permit = match tokio::time::timeout(
        Duration::from_secs(30),
        READ_WORK.clone().acquire_owned(),
    )
    .await
    {
        Ok(Ok(p)) => p,
        _ => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    // The worker owns both admission and persistent read pin until all native
    // work has joined, including when the browser abandons this request.
    let outcome = tokio::spawn(async move {
        let _permit = permit;
        let (meta, object, pin, digest) = db.pin_asset(claims.as_ref(), kind, &owner).await?;
        let result = async {
            let size = meta["size"].as_u64().ok_or(Error::Identity)?;
            if size == 0 || size > MAX_BYTES as u64 {
                return Err(Error::Storage(502));
            }
            let route = db.route(object).await?;
            if route.object.state != "ready" || route.object.size != size as i64 {
                return Err(Error::Identity);
            }
            let key = route.object.link_key.clone().ok_or(Error::Identity)?;
            let client = storage::client(&route).await?;
            let mut connection = client.connect().await.map_err(storage::failure)?;
            // A bounded writer also rejects an upstream that ignores Range.
            let (mut reader, mut writer) = tokio::io::duplex(65536);
            let transfer = async move {
                let result = connection.download(key, 0, Some(size), &mut writer).await;
                drop(writer);
                result
            };
            let collect = async move {
                let mut bytes = Vec::with_capacity(size as usize);
                (&mut reader)
                    .take(size + 1)
                    .read_to_end(&mut bytes)
                    .await
                    .map_err(|_| Error::Storage(502))?;
                Ok::<_, Error>(bytes)
            };
            let (native, bytes) = tokio::join!(transfer, collect);
            let bytes = bytes?;
            if native.map_err(storage::failure)? != size || bytes.len() as u64 != size {
                return Err(Error::Storage(502));
            }
            if digest.is_some_and(|h| h != storage::hex(&Sha256::digest(&bytes))) {
                return Err(Error::Storage(502));
            }
            Ok((meta, bytes))
        }
        .await;
        let released = db.unpin(pin).await;
        match result {
            Ok(value) => {
                released?;
                Ok(value)
            }
            Err(e) => Err(e),
        }
    })
    .await;
    match outcome {
        Ok(Ok((meta, bytes))) => Response::builder()
            .status(StatusCode::OK)
            .header(
                header::CONTENT_TYPE,
                meta["mime_type"]
                    .as_str()
                    .unwrap_or("application/octet-stream"),
            )
            .header(header::CONTENT_LENGTH, bytes.len().to_string())
            .header(header::CACHE_CONTROL, "private, no-store")
            .header("x-content-type-options", "nosniff")
            .header("content-security-policy", "sandbox; default-src 'none'")
            .body(Body::from(bytes))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        Ok(Err(e)) => super::files::transfer_error(e, None),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}
pub async fn upload_profile_photo(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    headers: HeaderMap,
    multipart: Multipart,
) -> Response {
    upload(db, claims, Kind::Photo, headers, multipart).await
}
pub async fn upload_deployment_logo(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    headers: HeaderMap,
    multipart: Multipart,
) -> Response {
    upload(db, claims, Kind::Logo, headers, multipart).await
}
pub async fn upload_notification_sound(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    headers: HeaderMap,
    multipart: Multipart,
) -> Response {
    upload(db, claims, Kind::Sound, headers, multipart).await
}
pub async fn get_profile_photo(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    read(db, Some(claims), Kind::Photo, uid).await
}
pub async fn get_deployment_logo(WorkspaceDatabase(db): WorkspaceDatabase) -> Response {
    read(db, None, Kind::Logo, "deployment".into()).await
}
pub async fn get_notification_sound(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
) -> Response {
    let owner = claims.uid.clone();
    read(db, Some(claims), Kind::Sound, owner).await
}
pub async fn get_notification_sound_info(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
) -> Response {
    match db.asset_info(&claims, Kind::Sound).await {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failure(e),
    }
}
async fn delete(db: Database, claims: Claims, kind: Kind) -> Response {
    match db.delete_asset(&claims, kind).await {
        Ok(()) => reply(
            StatusCode::OK,
            json!({"exists":false,"response":"asset removed"}),
        ),
        Err(e) => failure(e),
    }
}
pub async fn delete_profile_photo(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
) -> Response {
    delete(db, claims, Kind::Photo).await
}
pub async fn delete_notification_sound(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
) -> Response {
    delete(db, claims, Kind::Sound).await
}
