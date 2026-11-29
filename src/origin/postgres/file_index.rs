use super::{Database, Result, query};
use crate::origin::storage;
use anyhow::Context;
use serde_json::{Value, json};
use sqlx_core::row::Row;
use std::{path::PathBuf, time::Duration};
use uuid::Uuid;

mod extract;

const MAX_BYTES: u64 = 32 * 1024 * 1024;

struct WorkerTools {
    pdf_text: PathBuf,
    pdf_image: PathBuf,
    ocr: PathBuf,
    language: String,
}

impl WorkerTools {
    fn load() -> Self {
        fn path(env: &str, binary: &str) -> PathBuf {
            std::env::var_os(env)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .unwrap_or_else(|| PathBuf::from("/usr/bin").join(binary))
        }
        Self {
            pdf_text: path("EMX_PDFTOTEXT", "pdftotext"),
            pdf_image: path("EMX_PDFTOPPM", "pdftoppm"),
            ocr: path("EMX_TESSERACT", "tesseract"),
            language: std::env::var("EMX_OCR_LANGUAGE").unwrap_or_else(|_| "eng".into()),
        }
    }
}

pub(crate) fn capabilities() -> Value {
    let tools = WorkerTools::load();
    json!({
        "pdf": tools.pdf_text.is_file(),
        "image_ocr": tools.ocr.is_file(),
        "pdf_ocr": tools.ocr.is_file() && tools.pdf_image.is_file() && tools.pdf_text.is_file(),
    })
}

pub(crate) async fn worker(db: Database) {
    let tools = WorkerTools::load();
    loop {
        let delay = if crate::updates::in_maintenance() {
            Duration::from_secs(5)
        } else {
            match index_next(&db, &tools).await {
                Ok(true) => Duration::from_millis(200),
                Ok(false) => Duration::from_secs(3),
                Err(error) => {
                    tracing::warn!(%error, "Workspace file index job could not be updated");
                    Duration::from_secs(10)
                }
            }
        };
        tokio::time::sleep(delay).await;
    }
}

async fn index_next(db: &Database, tools: &WorkerTools) -> Result<bool> {
    let lease = Uuid::new_v4();
    let Some(job) = query(
        r#"
        WITH due AS (
            SELECT object_uid FROM mx_workspace.file_search_jobs
            WHERE state='pending' AND next_attempt<=clock_timestamp()
            ORDER BY next_attempt,object_uid LIMIT 1 FOR UPDATE SKIP LOCKED
        )
        UPDATE mx_workspace.file_search_jobs j
        SET lease=$1,next_attempt=clock_timestamp()+interval '5 minutes'
        FROM due,mx_origin.objects o
        WHERE j.object_uid=due.object_uid AND o.uid=j.object_uid
        RETURNING j.object_uid,j.file_name,j.attempts,o.total_bytes,o.content_type
    "#,
    )
    .bind(lease)
    .fetch_optional(&db.pool)
    .await?
    else {
        return Ok(false);
    };
    let uid: Uuid = job.try_get("object_uid")?;
    let attempts: i32 = job.try_get("attempts")?;
    let name: String = job.try_get("file_name")?;
    let mime: String = job.try_get("content_type")?;
    let size = job.try_get::<i64, _>("total_bytes")? as u64;

    let (sections, state, retry) = if !extract::supported(&name, &mime) || size > MAX_BYTES {
        (vec![], "unsupported", 0)
    } else if size == 0 {
        (vec![], "empty", 0)
    } else {
        match tokio::time::timeout(Duration::from_secs(150), async {
            let data = download(db, uid, size).await?;
            extract::sections(tools, &name, &mime, data).await
        })
        .await
        {
            Ok(Ok((sections, true))) => (sections, "pending", 3600),
            Ok(Ok((sections, false))) if sections.is_empty() => (sections, "empty", 0),
            Ok(Ok((sections, false))) => (sections, "indexed", 0),
            outcome => {
                let reason = outcome
                    .err()
                    .map_or("download or extraction failed", |_| "processing timed out");
                tracing::warn!(object_uid=%uid, reason, "Workspace file could not be indexed");
                if attempts >= 3 {
                    (vec![], "failed", 0)
                } else {
                    (vec![], "pending", 30 * (1 << attempts))
                }
            }
        }
    };

    let mut tx = db.pool.begin().await?;
    // A deletion or expired lease can overtake the worker. Publish text only
    // while this job still holds the current lease.
    let updated = query(
        r#"
        UPDATE mx_workspace.file_search_jobs SET state=$3,lease=NULL,
            next_attempt=clock_timestamp()+($4*interval '1 second'),
            attempts=CASE WHEN $4<>3600 THEN attempts+1 ELSE attempts END
        WHERE object_uid=$1 AND lease=$2
    "#,
    )
    .bind(uid)
    .bind(lease)
    .bind(state)
    .bind(retry)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if updated != 0 && (!sections.is_empty() || state != "pending") {
        query("DELETE FROM mx_workspace.file_search_sections WHERE object_uid=$1")
            .bind(uid)
            .execute(&mut *tx)
            .await?;
        let (labels, bodies): (Vec<_>, Vec<_>) = sections.into_iter().unzip();
        query(
            r#"
            INSERT INTO mx_workspace.file_search_sections(object_uid,position,label,body)
            SELECT $1, ord::integer, label, body FROM unnest($2::text[],$3::text[])
            WITH ORDINALITY AS s(label,body,ord)
        "#,
        )
        .bind(uid)
        .bind(labels)
        .bind(bodies)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(true)
}

async fn download(db: &Database, uid: Uuid, size: u64) -> anyhow::Result<Vec<u8>> {
    let route = db.route(uid).await?;
    anyhow::ensure!(route.object.state == "ready" && route.object.size as u64 == size);
    let client = storage::client(&route).await?;
    let mut connection = client.connect().await.map_err(storage::failure)?;
    let mut bytes = Vec::new();
    let received = connection
        .download(
            route
                .object
                .link_key
                .context("file index object missing LINK key")?,
            0,
            Some(size),
            &mut bytes,
        )
        .await
        .map_err(storage::failure)?;
    anyhow::ensure!(received == size && bytes.len() as u64 == size);
    Ok(bytes)
}
