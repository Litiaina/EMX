//! Preserve per-file small-batch results; never replay a native one-shot batch.
use super::{
    WorkspaceDatabase,
    files::transfer_error,
    schema::{failure, reply},
};
use crate::{
    api::upload_limits::{UPLOAD_IDLE, UploadLimit, read_file, upload_progress},
    middleware::auth::Claims,
    origin::{
        postgres::{Error, drive::uploads::Init},
        storage,
    },
};
use axum::{Extension, extract::Multipart, http::StatusCode, response::Response};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::LazyLock;
use tokio::sync::Semaphore;
static BATCHES: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(2));
#[derive(Deserialize)]
struct Entry {
    operation_uid: String,
    parent_uid: Option<String>,
    item_uid: Option<String>,
    base_revision: Option<i64>,
}
pub async fn batch(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    mut multipart: Multipart,
) -> Response {
    let permit = match tokio::time::timeout(std::time::Duration::from_secs(10), BATCHES.acquire())
        .await
    {
        Ok(Ok(p)) => p,
        _ => {
            return reply(
                StatusCode::TOO_MANY_REQUESTS,
                json!({"response":"Drive is preparing other small-file batches. Retry this same operation shortly."}),
            );
        }
    };
    let metadata = match upload_progress(multipart.next_field(), UPLOAD_IDLE).await {
        Err(response) => return response,
        Ok(Ok(Some(p))) if p.name() == Some("metadata") => p,
        _ => return failure(Error::Validation("Send batch metadata first.".into())),
    };
    let mut metadata = metadata;
    let mut data = Vec::new();
    loop {
        match upload_progress(metadata.chunk(), UPLOAD_IDLE).await {
            Err(response) => return response,
            Ok(Ok(Some(chunk))) if data.len() + chunk.len() <= 32 * 8192 => {
                data.extend_from_slice(&chunk)
            }
            Ok(Ok(None)) => break,
            _ => {
                return failure(Error::Validation(
                    "Invalid or oversized batch metadata.".into(),
                ));
            }
        }
    }
    drop(metadata);
    let entries: Vec<Entry> = match serde_json::from_slice(&data) {
        Ok(v) => v,
        Err(_) => return failure(Error::Validation("Invalid batch metadata.".into())),
    };
    if entries.is_empty() || entries.len() > 32 {
        return failure(Error::Validation(
            "A small-file batch contains 1–32 files.".into(),
        ));
    }
    let mut files = Vec::new();
    for entry in entries {
        let part = match upload_progress(multipart.next_field(), UPLOAD_IDLE).await {
            Err(response) => return response,
            Ok(Ok(Some(p))) if p.name() == Some("file") => p,
            _ => {
                return failure(Error::Validation(
                    "A batch file is missing or the transfer was interrupted.".into(),
                ));
            }
        };
        let name = part.file_name().unwrap_or("file.bin").to_owned();
        let mime = part
            .content_type()
            .unwrap_or("application/octet-stream")
            .to_owned();
        let spool = match read_file(
            part,
            Extension(UploadLimit {
                bytes: 1024 * 1024,
                name: "small batch file",
            }),
        )
        .await
        {
            Ok(s) => s,
            Err(r) => return r,
        };
        files.push((entry, name, mime, spool));
    }
    let end = match upload_progress(multipart.next_field(), UPLOAD_IDLE).await {
        Ok(result) => result,
        Err(response) => return response,
    };
    if !matches!(end, Ok(None)) {
        return failure(Error::Validation(
            "Unexpected extra or incomplete batch data.".into(),
        ));
    }
    let task=tokio::spawn(async move {
  let _permit=permit;
  let mut results=Vec::new();
  for (entry,name,mime,mut spool) in files {
   let operation=entry.operation_uid.clone();
   let result=async {
    let digest=storage::digest(&mut spool).await?;
    let r=Init{operation_uid:entry.operation_uid,parent_uid:entry.parent_uid,item_uid:entry.item_uid,base_revision:entry.base_revision,last_modified:None,file_name:name,mime_type:mime,size:spool.len() as i64,sha256:digest.clone()};
    let u=db.begin_drive_upload(&claims,r).await?;
    if u.completed{return db.drive_item(&claims,&u.item).await}
    let object=storage::store_file(&db,u.native,&format!("drive-version/{}",u.version),&u.mime,&mut spool,&digest).await?;
    db.publish_drive_upload(&claims,&u,object.uid).await
   }.await;
   let row=match result {Ok(item)=>json!({"operation_uid":operation,"status":200,"item":item}),Err(e)=>{
    let response=transfer_error(e,None);let status=response.status().as_u16();let body=axum::body::to_bytes(response.into_body(),65536).await.unwrap_or_default();let payload:Value=serde_json::from_slice(&body).unwrap_or(Value::Null);
    json!({"operation_uid":operation,"status":status,"error":payload["response"].as_str().unwrap_or("The file was not acknowledged. Preserve the original upload operation.")})
   }};results.push(row);
  }
  json!({"results":results})
 }).await;
    match task {
        Ok(v) => reply(StatusCode::OK, v),
        Err(_) => transfer_error(Error::Storage(503), None),
    }
}
