//! Existing resumable Drive contract over original, durable native identities.
//! Each owned worker finishes/joins before releasing its fenced upload claim.
use super::{
    link,
    postgres::{Database, Error, Result, drive::uploads::Upload},
    storage,
};
use crate::middleware::auth::Claims;
use serde_json::{Value, json};
use uuid::Uuid;
pub(crate) fn plan(o: &super::postgres::Object) -> Result<link::Upload> {
    let part = o.part_bytes.filter(|n| *n > 0).ok_or(Error::Identity)? as u64;
    Ok(link::Upload {
        object_key: o.link_key.clone().ok_or(Error::Identity)?,
        total_bytes: o.size as u64,
        part_bytes: part,
        parts: (o.size as u64).div_ceil(part),
        durable: true,
    })
}
pub(crate) async fn initialize(db: &Database, claims: &Claims, u: &Upload) -> Result<Value> {
    if u.completed {
        return Ok(json!({"completed":true,"item":db.drive_item(claims,&u.item).await?}));
    }
    let object = db
        .reserve(
            u.native,
            &format!("drive-version/{}", u.version),
            u.size,
            &u.mime,
        )
        .await?;
    if object.state == "reserved" {
        let route = db.route(object.uid).await?;
        if route.node_state == "read_only" {
            return Err(Error::Storage(503));
        }
        let pool = db.payload_pool(object.uid).await?;
        let (part, _) = link::geometry(u.size as u64, 8 << 20, &pool).map_err(storage::failure)?;
        if part > 50 * 1024 * 1024 {
            return Err(Error::Validation("This file requires a native part above the supported 50 MiB browser transfer size.".into()));
        }
        let client = storage::client(&route).await?;
        let mut connection = client.connect().await.map_err(storage::failure)?;
        let claim = db
            .begin_allocation(object.uid, Uuid::new_v4(), 300)
            .await
            .map_err(|e| {
                if matches!(
                    e,
                    Error::Conflict(
                        "allocation has already begun; reconcile its original identity"
                    )
                ) {
                    Error::LeaseLost
                } else {
                    e
                }
            })?;
        let allocation = connection
            .begin(&pool, u.size as u64, 8 << 20)
            .await
            .map_err(storage::failure)?;
        drop(connection);
        let accepted = db.accept_allocation(&claim, &allocation).await?;
        db.release_payload_claim(&claim).await?;
        if accepted.state != "allocated" {
            return Err(Error::Identity);
        }
    }
    // Cancellation may have committed while upload.init was in flight.
    if let Err(e) = db.drive_upload(claims, u.operation).await {
        db.ensure_drive_cancel_job(u.native).await?;
        return Err(e);
    }
    status(db, claims, u).await
}
pub(crate) async fn status(db: &Database, claims: &Claims, u: &Upload) -> Result<Value> {
    if u.completed {
        return Ok(json!({"completed":true,"item":db.drive_item(claims,&u.item).await?}));
    }
    let object = db
        .object_for_operation(u.native)
        .await?
        .ok_or(Error::Conflict(
            "Upload initialization is still pending. Retry the same file.",
        ))?;
    if !matches!(object.state.as_str(), "allocated" | "ready") {
        return Err(Error::Conflict(
            "The original native allocation needs reconciliation; no replacement was created.",
        ));
    }
    let upload = plan(&object)?;
    let route = db.route(object.uid).await?;
    let client = storage::client(&route).await?;
    let mut connection = client.connect().await.map_err(storage::failure)?;
    let ready = match connection
        .control(n1_native_client::Command::ObjectStat {
            object_key: upload.object_key.clone(),
        })
        .await
    {
        Ok(stat) => {
            if stat["total_bytes"].as_u64() != Some(upload.total_bytes) {
                return Err(Error::Storage(502));
            }
            true
        }
        Err(link::Error::Upstream(404 | 409)) => false,
        Err(e) => return Err(storage::failure(e)),
    };
    let mut confirmed = std::collections::BTreeSet::new();
    if !ready {
        let receipts = db.drive_receipts(object.uid).await?;
        for start in (0..upload.parts).step_by(64) {
            let report = connection
                .control(n1_native_client::Command::UploadStatus {
                    object_key: upload.object_key.clone(),
                    start,
                    limit: 64,
                })
                .await
                .map_err(storage::failure)?;
            let end = (start + 64).min(upload.parts);
            if report["checked_start"].as_u64() != Some(start)
                || report["checked_end"].as_u64() != Some(end)
                || report["parts"].as_u64() != Some(upload.parts)
                || report["unavailable_members"]
                    .as_array()
                    .is_none_or(|v| !v.is_empty())
            {
                return Err(Error::Storage(503));
            }
            let missing = report["missing_parts"]
                .as_array()
                .ok_or(Error::Storage(502))?
                .iter()
                .map(|v| v.as_u64().ok_or(Error::Storage(502)))
                .collect::<Result<std::collections::BTreeSet<_>>>()?;
            for n in start..end {
                if receipts.contains(&n) && !missing.contains(&n) {
                    confirmed.insert(n);
                }
            }
        }
    }
    Ok(
        json!({"operation_uid":u.operation.to_string(),"completed":false,"ready_to_finalize":ready,"part_size":upload.part_bytes,"workers":1,"max_workers":1,"uploaded_parts":confirmed}),
    )
}
pub(crate) async fn part(
    db: &Database,
    claims: &Claims,
    u: &Upload,
    index: u64,
    bytes: axum::body::Bytes,
) -> Result<()> {
    let object = db
        .object_for_operation(u.native)
        .await?
        .ok_or(Error::NotFound)?;
    if object.state != "allocated" {
        return Err(Error::Conflict("This file no longer accepts upload parts."));
    }
    let upload = plan(&object)?;
    if upload.total_bytes == 0 && index == 0 && bytes.is_empty() {
        return Ok(());
    }
    if index >= upload.parts
        || bytes.len() as u64
            != upload
                .part_bytes
                .min(upload.total_bytes - index * upload.part_bytes)
    {
        return Err(Error::Validation("The upload part length/index differs from the negotiated file. Reselect the original file.".into()));
    }
    let hashing = bytes.clone();
    let digest = tokio::task::spawn_blocking(move || storage::hex(&sha2::Sha256::digest(&hashing)))
        .await
        .map_err(|_| Error::Storage(503))?;
    db.bind_drive_part(claims, u, index as i64, &digest).await?;
    let claim = db.resume_upload(object.uid, Uuid::new_v4(), 300).await?;
    let result = async {
        let route = db.route(object.uid).await?;
        let client = storage::client(&route).await?;
        let mut connection = client.connect().await.map_err(storage::failure)?;
        let mut source = std::io::Cursor::new(bytes);
        connection
            .write(&upload, index, &mut source)
            .await
            .map_err(storage::failure)?;
        drop(connection);
        db.acknowledge_part(&claim, index as i64, &digest).await
    }
    .await;
    let released = db.release_payload_claim(&claim).await;
    released?;
    result
}
pub(crate) async fn finish(db: &Database, claims: &Claims, u: &Upload) -> Result<Value> {
    if u.completed {
        return db.drive_item(claims, &u.item).await;
    }
    let object = db
        .object_for_operation(u.native)
        .await?
        .ok_or(Error::NotFound)?;
    let object = if object.state == "ready" {
        object
    } else {
        if object.state != "allocated" {
            return Err(Error::Conflict(
                "The original upload is not ready to finalize.",
            ));
        }
        let upload = plan(&object)?;
        let claim = db.resume_upload(object.uid, Uuid::new_v4(), 300).await?;
        let result = async {
            if db.drive_receipts(object.uid).await?.len() as u64 != upload.parts {
                return Err(Error::Conflict(
                    "Some upload parts have not been acknowledged. Resume the same file.",
                ));
            }
            let route = db.route(object.uid).await?;
            let client = storage::client(&route).await?;
            let mut connection = client.connect().await.map_err(storage::failure)?;
            connection
                .finalize(&upload)
                .await
                .map_err(storage::failure)?;
            drop(connection);
            db.publish(
                &claim,
                &upload.object_key,
                u.size,
                Some(("workspace_upload", &u.native.to_string())),
            )
            .await
        }
        .await;
        if result.is_err() {
            db.release_payload_claim(&claim).await?;
        }
        result?
    };
    db.publish_drive_upload(claims, u, object.uid).await
}
use sha2::Digest;
