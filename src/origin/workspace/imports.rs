use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    api::mx::{import_mapping::Configuration, import_parser},
    middleware::auth::{Claims, auth},
    origin::postgres::{
        Error, Result,
        imports::{Correction, Source},
    },
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Multipart, Path, Query},
    http::StatusCode,
    response::Response,
    routing::{get, post, put},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio::sync::Semaphore;
use uuid::Uuid;

static PREPARATION: std::sync::LazyLock<Arc<Semaphore>> =
    std::sync::LazyLock::new(|| Arc::new(Semaphore::new(1)));

pub(crate) fn routes() -> Router {
    Router::new()
        .route(
            "/mx/v1/modules/{module}/imports",
            get(history).post(upload).layer(DefaultBodyLimit::max(
                import_parser::MAX_UPLOAD + 1024 * 1024,
            )),
        )
        .route(
            "/mx/v1/modules/{module}/imports/{uid}",
            get(detail).delete(discard),
        )
        .route(
            "/mx/v1/modules/{module}/imports/{uid}/configure",
            put(configure),
        )
        .route(
            "/mx/v1/modules/{module}/imports/{uid}/process",
            post(process),
        )
        .route("/mx/v1/modules/{module}/imports/{uid}/rows", get(rows))
        .route("/mx/v1/modules/{module}/imports/{uid}/retry", post(retry))
        .layer(axum::middleware::from_fn(auth))
}

fn respond(result: Result<Value>) -> Response {
    match result {
        Ok(value) => reply(StatusCode::OK, value),
        Err(Error::NotFound) => reply(
            StatusCode::NOT_FOUND,
            json!({"response":"Import or import row was not found."}),
        ),
        Err(error @ Error::Database(_)) => {
            tracing::error!(%error, "Spreadsheet import database operation failed");
            reply(
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"response":"Import storage is temporarily unavailable. Reopen Import history to resume committed progress."}),
            )
        }
        Err(error) => failure(error),
    }
}

async fn upload(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
    mut body: Multipart,
) -> Response {
    if let Err(error) = db.check_import_access(&claims, &module).await {
        return respond(Err(error));
    }
    let Ok(permit) = PREPARATION.clone().try_acquire_owned() else {
        return reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"response":"Another spreadsheet is being prepared. Wait for it to finish, then try again."}),
        );
    };
    let mut uid = None;
    let mut file = None;
    let mut delimiter = None;
    loop {
        let field = match body.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(error) => {
                return reply(
                    error.status(),
                    json!({"response":"The spreadsheet upload was incomplete or exceeds the 64 MiB import budget."}),
                );
            }
        };
        match field.name() {
            Some("job_uid") if uid.is_none() => {
                uid = field
                    .text()
                    .await
                    .ok()
                    .and_then(|value| Uuid::parse_str(&value).ok())
            }
            Some("delimiter") if delimiter.is_none() => {
                delimiter = Some(match field.text().await.as_deref() {
                    Ok("semicolon") => b';',
                    Ok("tab") => b'\t',
                    _ => b',',
                });
            }
            Some("file") if file.is_none() => {
                let filename: String = field
                    .file_name()
                    .unwrap_or("import.csv")
                    .chars()
                    .take(1024)
                    .collect();
                match field.bytes().await {
                    Ok(bytes) if bytes.len() <= import_parser::MAX_UPLOAD => {
                        file = Some((filename, bytes))
                    }
                    Ok(_) => {
                        return reply(
                            StatusCode::PAYLOAD_TOO_LARGE,
                            json!({"response":"The spreadsheet exceeds the 64 MiB import budget."}),
                        );
                    }
                    Err(error) => {
                        return reply(
                            error.status(),
                            json!({"response":"The spreadsheet upload was incomplete or exceeds the 64 MiB import budget."}),
                        );
                    }
                }
            }
            _ => {
                return respond(Err(Error::Validation(
                    "Send one file, a job UUID and an optional delimiter.".into(),
                )));
            }
        }
    }
    let (Some(uid), Some((filename, bytes))) = (uid, file) else {
        return respond(Err(Error::Validation(
            "Select a spreadsheet and supply a valid import UUID.".into(),
        )));
    };
    let prepared = tokio::task::spawn_blocking(move || {
        let mut hash = Sha256::new();
        let default = if filename.to_ascii_lowercase().ends_with(".tsv") {
            b'\t'
        } else {
            b','
        };
        hash.update([delimiter.unwrap_or(default)]);
        hash.update(&bytes);
        let fingerprint = hash
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let sheets =
            import_parser::parse(&filename, &bytes, delimiter).map_err(Error::Validation)?;
        Ok::<_, Error>((
            Source {
                uid,
                filename,
                fingerprint,
                sheets,
            },
            permit,
        ))
    })
    .await;
    match prepared {
        Ok(Ok((source, _permit))) => respond(db.store_import(&claims, &module, source).await),
        Ok(Err(error)) => respond(Err(error)),
        Err(error) => {
            tracing::error!(%error,"Spreadsheet parser stopped");
            reply(
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"response":"Spreadsheet preparation stopped. Retry with the same import ID."}),
            )
        }
    }
}

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    page: u32,
    #[serde(default)]
    state: String,
    sheet: Option<i32>,
}

async fn history(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
    Query(p): Query<Page>,
) -> Response {
    respond(db.import_history(&claims, &module, p.page.max(1)).await)
}

async fn detail(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, Uuid)>,
) -> Response {
    respond(db.import_detail(&claims, &module, uid).await)
}

async fn configure(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, Uuid)>,
    Json(config): Json<Configuration>,
) -> Response {
    respond(db.configure_import(&claims, &module, uid, config).await)
}

async fn process(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, Uuid)>,
) -> Response {
    respond(db.process_import(&claims, &module, uid).await)
}

async fn rows(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, Uuid)>,
    Query(p): Query<Page>,
) -> Response {
    let state = if p.state.is_empty() {
        "pending"
    } else {
        &p.state
    };
    respond(
        db.import_rows(&claims, &module, uid, p.page.max(1), state, p.sheet)
            .await,
    )
}

async fn retry(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, Uuid)>,
    Json(correction): Json<Correction>,
) -> Response {
    respond(db.retry_import(&claims, &module, uid, correction).await)
}

async fn discard(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, Uuid)>,
) -> Response {
    respond(db.discard_import(&claims, &module, uid).await)
}
