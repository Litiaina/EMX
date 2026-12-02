//! Origin Files never exposes storage capabilities. ZIP exports are bounded,
//! disk-spooled, and returned only after every selected file has been read.
use super::{
    WorkspaceDatabase,
    files::{RenameAttachment, delivery_error, preview_pinned, rename_response, stream_pinned},
    schema::{failure, reply},
};
use crate::{
    middleware::auth::{Claims, auth},
    origin::{
        postgres::{
            Database, Error,
            file_browser::{Grant, Listing, PinnedFile, Policy},
        },
        storage,
    },
};
use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, patch, post, put},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{Seek, SeekFrom, Write},
    sync::{Arc, LazyLock},
};
use tokio::{
    io::AsyncReadExt,
    sync::{OwnedSemaphorePermit, Semaphore},
};
use uuid::Uuid;
static EXPORTS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(2)));
pub(crate) fn routes() -> Router {
    Router::new()
        .route("/mx/v1/files/access", get(capabilities))
        .route("/mx/v1/files/link/{id}", get(file_link))
        .route("/mx/v1/files", get(list))
        .route("/mx/v1/files/rename/{id}", patch(rename_attachment))
        .route("/mx/v1/files/content", get(content))
        .route("/mx/v1/files/export", post(export))
        .route("/mx/v1/files/tickets", post(ticket))
        .route("/mx/v1/files/policy", get(policy).put(save_policy))
        .route("/mx/v1/files/grants/{uid}", put(grant))
        .layer(axum::middleware::from_fn(auth))
}
pub(crate) fn public_routes() -> Router {
    Router::new().route("/mx/v1/files/media/{ticket}", get(media))
}
async fn file_link(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(id): Path<String>,
) -> Response {
    if id.len() > 300
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-' | b'_'))
    {
        return failure(Error::NotFound);
    }
    respond(db.file_link(&claims, &id).await)
}

async fn rename_attachment(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(id): Path<String>,
    Json(change): Json<RenameAttachment>,
) -> Response {
    rename_response(
        db.rename_browser_attachment(&claims, &id, &change.name, change.base_revision)
            .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ticket {
    ids: Vec<String>,
    #[serde(default)]
    archive: bool,
}
async fn ticket(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(r): Json<Ticket>,
) -> Response {
    let archive = r.archive;
    match db.browser_ticket(&claims, r.ids, archive).await {
        Ok(uid) => reply(
            StatusCode::CREATED,
            json!({"url":format!("/mx/v1/files/media/{uid}"),"expires_in_seconds":if archive{60}else{900}}),
        ),
        Err(e) => delivery_error(e),
    }
}
#[derive(Deserialize)]
struct Preview {
    #[serde(default)]
    preview: bool,
}
async fn media(
    WorkspaceDatabase(db): WorkspaceDatabase,
    Path(uid): Path<String>,
    Query(q): Query<Preview>,
    headers: HeaderMap,
    method: axum::http::Method,
) -> Response {
    if method == axum::http::Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let Ok(uid) = Uuid::parse_str(&uid) else {
        return failure(Error::NotFound);
    };
    let mut response = match db.browser_ticket_identity(uid).await {
        Ok((claims, ids, true)) => {
            export(WorkspaceDatabase(db), claims, Json(Export { ids })).await
        }
        Ok((claims, mut ids, false)) => match ids.pop() {
            Some(id) => {
                content(
                    WorkspaceDatabase(db),
                    claims,
                    Query(Content {
                        id,
                        preview: q.preview,
                    }),
                    headers,
                )
                .await
            }
            None => failure(Error::NotFound),
        },
        Err(e) => failure(e),
    };
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("private, no-store"),
    );
    response.headers_mut().insert(
        "referrer-policy",
        axum::http::HeaderValue::from_static("no-referrer"),
    );
    response
}
async fn capabilities(WorkspaceDatabase(db): WorkspaceDatabase, claims: Claims) -> Response {
    respond(db.file_browser_access(&claims).await)
}
async fn list(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Query(q): Query<Listing>,
) -> Response {
    respond(db.browse_workspace_files(&claims, q).await)
}
async fn policy(WorkspaceDatabase(db): WorkspaceDatabase, claims: Claims) -> Response {
    respond(db.file_browser_policy(&claims, None).await)
}
async fn save_policy(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(p): Json<Policy>,
) -> Response {
    respond(db.file_browser_policy(&claims, Some(p)).await)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeGrant {
    revision: i64,
    grant: Option<Grant>,
}
async fn grant(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Json(r): Json<ChangeGrant>,
) -> Response {
    respond(
        db.file_browser_grant(&claims, &uid, r.revision, r.grant)
            .await
            .map(|()| json!({"ok":true})),
    )
}
fn respond(result: Result<Value, Error>) -> Response {
    match result {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => delivery_error(e),
    }
}
#[derive(Deserialize)]
struct Content {
    id: String,
    #[serde(default)]
    preview: bool,
}
async fn content(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Query(q): Query<Content>,
    headers: HeaderMap,
) -> Response {
    // Own the pin-admission work through cancellation, as well as the native read.
    let result = tokio::spawn(async move {
        let mut files = match db.pin_browser_files(&claims, &[q.id], false).await {
            Ok(v) => v,
            Err(e) => return delivery_error(e),
        };
        let Some(f) = files.pop() else {
            return delivery_error(Error::NotFound);
        };
        if q.preview {
            preview_pinned(db, f.metadata, f.object, f.pin, headers).await
        } else {
            stream_pinned(db, f.metadata, f.object, f.pin, headers, false).await
        }
    })
    .await;
    match result {
        Ok(response) => response,
        Err(_) => delivery_error(Error::Storage(503)),
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Export {
    ids: Vec<String>,
}
fn spool() -> Result<std::fs::File, Error> {
    let path = std::env::temp_dir().join(format!("origin-export-{}", Uuid::new_v4()));
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    // On Windows a closed temporary export must also disappear after a crash.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x04000000);
    }
    let file = options.open(&path).map_err(|_| Error::Storage(507))?;
    #[cfg(unix)]
    std::fs::remove_file(path).map_err(|_| Error::Storage(507))?;
    Ok(file)
}
fn component(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '"' | '<' | '>' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .take(180)
        .collect();
    let name = name.trim_matches(['.', ' ']);
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|s| s.len() == 1 && s.bytes().all(|b| (b'1'..=b'9').contains(&b)))
        }));
    if device {
        format!("_{name}")
    } else if name.is_empty() {
        "file".into()
    } else {
        name.into()
    }
}
fn entry_name(index: usize, file: &PinnedFile) -> String {
    format!(
        "{:03}-{}/{}",
        index + 1,
        component(file.metadata["source"].as_str().unwrap_or("files")),
        component(file.metadata["file_name"].as_str().unwrap_or("file"))
    )
}
async fn read_native(db: &Database, file: &PinnedFile) -> Result<std::fs::File, Error> {
    let mut destination = tokio::fs::File::from_std(spool()?);
    let route = db.route(file.object).await?;
    if route.object.state != "ready" {
        return Err(Error::NotFound);
    }
    let size = file.metadata["size"].as_u64().ok_or(Error::Identity)?;
    if route.object.size as u64 != size {
        return Err(Error::Identity);
    }
    let client = storage::client(&route).await?;
    let mut connection = client.connect().await.map_err(storage::failure)?;
    let key = route.object.link_key.ok_or(Error::Identity)?;
    let bytes = connection
        .download(key, 0, Some(size), &mut destination)
        .await
        .map_err(storage::failure)?;
    if bytes != size {
        return Err(Error::Storage(502));
    }
    Ok(destination.into_std().await)
}
async fn archive(
    db: &Database,
    claims: &Claims,
    files: &[PinnedFile],
) -> Result<std::fs::File, Error> {
    let mut zip = zip::ZipWriter::new(spool()?);
    for (index, file) in files.iter().enumerate() {
        db.recheck_browser_files(claims, std::slice::from_ref(file))
            .await?;
        let mut source = read_native(db, file).await?;
        let name = entry_name(index, file);
        zip = tokio::task::spawn_blocking(move || -> Result<_, Error> {
            source.rewind().map_err(|_| Error::Storage(507))?;
            zip.start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .map_err(|_| Error::Storage(507))?;
            std::io::copy(&mut source, &mut zip).map_err(|_| Error::Storage(507))?;
            Ok(zip)
        })
        .await
        .map_err(|_| Error::Storage(503))??;
    }
    db.recheck_browser_files(claims, files).await?;
    let manifest=serde_json::to_vec_pretty(&json!({"product":"EMX","files":files.iter().enumerate().map(|(i,f)|{let mut meta=f.metadata.clone();meta.as_object_mut().map(|m|m.remove("object_key"));meta["archive_path"]=json!(entry_name(i,f));meta}).collect::<Vec<_>>() })).map_err(|_|Error::Identity)?;
    tokio::task::spawn_blocking(move || {
        zip.start_file(
            "manifest.json",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .map_err(|_| Error::Storage(507))?;
        zip.write_all(&manifest).map_err(|_| Error::Storage(507))?;
        let mut file = zip.finish().map_err(|_| Error::Storage(507))?;
        file.seek(SeekFrom::Start(0))
            .map_err(|_| Error::Storage(507))?;
        Ok(file)
    })
    .await
    .map_err(|_| Error::Storage(503))?
}
async fn export(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(r): Json<Export>,
) -> Response {
    let permit = match EXPORTS.clone().try_acquire_owned() {
        Ok(p) => p,
        Err(_) => {
            return reply(
                StatusCode::TOO_MANY_REQUESTS,
                json!({"response":"Two archives are already being prepared. Retry after one finishes."}),
            );
        }
    };
    let task = tokio::spawn(async move {
        let files = db.pin_browser_files(&claims, &r.ids, true).await?;
        let result = archive(&db, &claims, &files).await;
        let mut release_error = None;
        for file in files {
            if let Err(e) = db.unpin(file.pin).await {
                release_error = Some(e);
            }
        }
        if let Some(e) = release_error {
            return Err(e);
        }
        result.map(|f| (f, permit))
    });
    match task.await {
        Ok(Ok((f, permit))) => archive_response(f, permit),
        Ok(Err(e)) => delivery_error(e),
        Err(_) => delivery_error(Error::Storage(503)),
    }
}
fn archive_response(file: std::fs::File, permit: OwnedSemaphorePermit) -> Response {
    let size = match file.metadata() {
        Ok(m) => m.len(),
        Err(_) => return delivery_error(Error::Storage(507)),
    };
    let stream = futures::stream::unfold(
        Some((tokio::fs::File::from_std(file), permit)),
        |state| async move {
            let (mut file, permit) = state?;
            let mut data = vec![0u8; 65536];
            match file.read(&mut data).await {
                Ok(0) => None,
                Ok(n) => {
                    data.truncate(n);
                    Some((Ok::<_, std::io::Error>(data), Some((file, permit))))
                }
                Err(e) => Some((Err(e), None)),
            }
        },
    );
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/zip")
        .header(header::CONTENT_LENGTH, size)
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"mx-origin-files.zip\"",
        )
        .header(header::CACHE_CONTROL, "private, no-store")
        .header("x-content-type-options", "nosniff")
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_names_never_escape_directories() {
        for n in ["../../passwd", "a\\b", "CON:foo", "...", "<x>", "a\n.txt"] {
            let safe = component(n);
            assert!(!safe.contains(['/', '\\', ':', '\n']));
            assert!(!matches!(safe.as_str(), "." | ".." | ""));
        }
    }
    #[test]
    fn archive_names_are_windows_safe_and_ordinary_unicode_is_preserved() {
        for n in ["CON", "con.txt", "PRN", "LPT1.doc", "COM9.log"] {
            assert!(component(n).starts_with('_'));
        }
        assert_eq!(component("Résumé.pdf"), "Résumé.pdf");
        assert_eq!(component("Report 2026.xlsx"), "Report 2026.xlsx");
    }
}
