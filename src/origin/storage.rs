//! Business-independent native payload transfer. PostgreSQL owns placement;
//! clients never receive a LINK capability. No network I/O inside a transaction.
use super::{
    link,
    postgres::{self, Database, Object, Route},
};
use crate::api::upload_limits::UploadFile;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock},
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    sync::Mutex,
};
use uuid::Uuid;

type Result<T> = postgres::Result<T>;
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
static CLIENTS: LazyLock<Mutex<HashMap<String, Arc<link::Client>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn failure(error: link::Error) -> postgres::Error {
    let category = match &error {
        link::Error::Busy => "connection_admission",
        link::Error::Interrupted => "transport_interrupted",
        link::Error::Upstream(_) => "native_rejection",
        link::Error::Configuration(_) => "configuration",
        link::Error::Contract(_) => "protocol_contract",
    };
    let status = match error {
        link::Error::Upstream(code) => code,
        link::Error::Busy | link::Error::Interrupted => 503,
        link::Error::Configuration(_) => 503,
        link::Error::Contract(_) => 502,
    };
    // Native messages can contain capabilities or paths. Log only a fixed
    // category and status, never the upstream message/credential/LINK key.
    tracing::warn!(
        category,
        storage_status = status,
        "Origin native operation was not confirmed"
    );
    postgres::Error::Storage(status)
}

pub(crate) async fn client(route: &Route) -> Result<Arc<link::Client>> {
    if route.node_state == "offline" {
        return Err(postgres::Error::Storage(503));
    }
    node_client(&postgres::NodeSpec {
        uid: route.object.node_uid,
        endpoint: route.endpoint.clone(),
        fragment: route.fragment.clone(),
        credential_ref: route.credential_ref.clone(),
        ca_ref: route.ca_ref.clone(),
    })
    .await
}
pub(crate) async fn node_client(route: &postgres::NodeSpec) -> Result<Arc<link::Client>> {
    let name = route
        .credential_ref
        .strip_prefix("env:")
        .filter(|s| !s.is_empty())
        .ok_or(postgres::Error::Configuration(
            "native node has no credential reference",
        ))?;
    let secret = std::env::var(name)
        .map_err(|_| postgres::Error::Configuration("native node credential is not provisioned"))?;
    // A rotated secret gets a fresh token cache. Neither the key nor diagnostics
    // contain credentials or LINK keys. At most 256 enrolled client configs.
    let key = format!(
        "{}:{}:{}:{:?}:{}",
        route.uid,
        route.endpoint,
        route.fragment,
        route.ca_ref,
        hex(&Sha256::digest(secret.as_bytes()))
    );
    let mut cache = CLIENTS.lock().await;
    if let Some(client) = cache.get(&key) {
        return Ok(client.clone());
    }
    if cache.len() >= 256 {
        cache.retain(|_, c| Arc::strong_count(c) > 1);
        if cache.len() >= 256 {
            return Err(postgres::Error::Storage(503));
        }
    }
    let client = Arc::new(
        link::Client::new(
            route.endpoint.clone(),
            route.fragment.clone(),
            secret,
            route.ca_ref.as_deref().map(std::path::Path::new),
            16,
        )
        .map_err(failure)?,
    );
    cache.insert(key, client.clone());
    Ok(client)
}

pub(crate) async fn health_worker(db: Database) {
    loop {
        if let Err(e) = db.refresh_native_health().await {
            tracing::error!(error=%e,"Origin native placement health could not refresh; stale owners are excluded from new placement");
        }
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
    }
}

/// Hash the private disk spool with constant RAM, then rewind for transfer.
pub(crate) async fn digest(file: &mut UploadFile) -> Result<String> {
    file.file
        .rewind()
        .await
        .map_err(|_| postgres::Error::Storage(507))?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let n = file
            .file
            .read(&mut buffer)
            .await
            .map_err(|_| postgres::Error::Storage(507))?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    file.file
        .rewind()
        .await
        .map_err(|_| postgres::Error::Storage(507))?;
    Ok(hex(&hash.finalize()))
}

pub(crate) async fn store_file(
    db: &Database,
    operation: Uuid,
    logical: &str,
    mime: &str,
    file: &mut UploadFile,
    sha256: &str,
) -> Result<Object> {
    let mut object = db
        .reserve_payload(operation, logical, file.len() as i64, mime, sha256)
        .await?;
    if object.state == "ready" {
        return Ok(object);
    }
    let route = db.route(object.uid).await?;
    if route.node_state == "read_only" {
        return Err(postgres::Error::Storage(503));
    }
    let client = client(&route).await?;
    let pool = db.payload_pool(object.uid).await?;
    let owner = Uuid::new_v4();
    let fresh = object.state == "reserved";
    let (claim, upload) = if fresh {
        // Admission/authentication and local geometry can fail BEFORE init is
        // sent. Leave those failures reserved/retryable, not ambiguously allocating.
        link::geometry(object.size as u64, 8 << 20, &pool).map_err(failure)?;
        let mut allocation = client.connect().await.map_err(failure)?;
        let claim = db.begin_allocation(object.uid, owner, 300).await?;
        // An init error remains allocating. NEVER initialize a replacement.
        let upload = allocation
            .begin(&pool, object.size as u64, 8 << 20)
            .await
            .map_err(failure)?;
        drop(allocation);
        object = db.accept_allocation(&claim, &upload).await?;
        (claim, upload)
    } else if object.state == "allocated" {
        let claim = db.resume_upload(object.uid, owner, 300).await?;
        let part_bytes = object.part_bytes.ok_or(postgres::Error::Identity)? as u64;
        (
            claim,
            link::Upload {
                object_key: object.link_key.clone().ok_or(postgres::Error::Identity)?,
                total_bytes: object.size as u64,
                part_bytes,
                parts: (object.size as u64).div_ceil(part_bytes),
                durable: true,
            },
        )
    } else {
        return Err(postgres::Error::Conflict(
            "The original upload allocation needs reconciliation; no replacement was created.",
        ));
    };
    let result = async {
        let owner = operation.to_string();
        let first_ref = Some(("workspace_upload", owner.as_str()));
        // Small fresh spools can use N1's strict single-request publication.
        // Replays use the existing stat/parts/finalize recovery on the same key.
        if fresh && upload.total_bytes <= (1 << 20) && upload.parts == 1 {
            let mut connection = client.connect().await.map_err(failure)?;
            connection.put(&upload, &mut file.file).await.map_err(failure)?;
            drop(connection);
            return db
                .publish_single_part(&claim, &upload.object_key, object.size, first_ref, sha256)
                .await;
        }
        let mut connection = client.connect().await.map_err(failure)?;
        // A finalize reply/database commit may have been lost. Resolve the
        // SAME identity; a stat is not a SHA-256 of raw source bytes.
        let status = connection
            .control(n1_native_client::Command::ObjectStat {
                object_key: upload.object_key.clone(),
            })
            .await;
        drop(connection);
        match status {
            Ok(stat) => {
                if stat["total_bytes"].as_u64() != Some(upload.total_bytes) {
                    return Err(postgres::Error::Storage(502));
                }
                db.confirm_payload_receipts(&claim, &upload, file).await?;
                // Readable is not strict publication: stat may see enough
                // members after a partially completed finalize. Require the
                // native idempotent finalize ACK before publishing metadata.
            }
            Err(link::Error::Upstream(404 | 409)) => {
                // Re-submit only this fingerprint-bound spool. Native durable
                // identical part retries are idempotent; different bytes conflict.
                for index in 0..upload.parts {
                    db.renew_upload(&claim, 300).await?;
                    let offset = index * upload.part_bytes;
                    let length = upload.part_bytes.min(upload.total_bytes - offset);
                    file.file
                        .seek(std::io::SeekFrom::Start(offset))
                        .await
                        .map_err(|_| postgres::Error::Storage(507))?;
                    let mut source = (&mut file.file).take(length);
                    let mut connection = client.connect().await.map_err(failure)?;
                    connection
                        .write(&upload, index, &mut source)
                        .await
                        .map_err(failure)?;
                    drop(connection);
                    db.confirm_payload_part(&claim, index, offset, length, file)
                        .await?;
                }
                // Status repopulates native volatile completion after restart.
                // Work is page-bounded to 64 MiB and never silently ignores a
                // missing part, unavailable member or malformed cursor.
                let limit = (64 * 1024 * 1024 / upload.part_bytes).clamp(1, 4096);
                let mut start = 0;
                while start < upload.parts {
                    db.renew_upload(&claim, 300).await?;
                    let mut connection = client.connect().await.map_err(failure)?;
                    let report = connection
                        .control(n1_native_client::Command::UploadStatus {
                            object_key: upload.object_key.clone(),
                            start,
                            limit,
                        })
                        .await
                        .map_err(failure)?;
                    drop(connection);
                    let end = (start + limit).min(upload.parts);
                    if report["parts"].as_u64() != Some(upload.parts)
                        || report["checked_start"].as_u64() != Some(start)
                        || report["checked_end"].as_u64() != Some(end)
                        || report["missing_parts"]
                            .as_array()
                            .is_none_or(|v| !v.is_empty())
                        || report["unavailable_members"]
                            .as_array()
                            .is_none_or(|v| !v.is_empty())
                    {
                        return Err(postgres::Error::Storage(503));
                    }
                    start = end;
                }
            }
            Err(error) => return Err(failure(error)),
        }
        let mut connection = client.connect().await.map_err(failure)?;
        connection.finalize(&upload).await.map_err(failure)?;
        drop(connection);
        db.publish(
            &claim,
            &upload.object_key,
            object.size,
            first_ref,
        )
        .await
    }
    .await;
    // No native worker survives this awaited call. Clear only our own fence;
    // errors can be retried against the original allocation immediately.
    if result.is_err() {
        let _ = db.release_payload_claim(&claim).await;
    }
    result
}
