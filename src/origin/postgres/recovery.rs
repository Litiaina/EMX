//! Read back every ready object in an offline recovery target through its
//! registered LINK owner. Keep credentials, keys and payload out of reports.
use super::{Database, Error, NodeSpec, Result, query, runtime};
use crate::origin::{link, storage};
use sha2::{Digest, Sha256};
use sqlx_core::row::Row;
use std::{
    io,
    path::Path,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
use tokio::io::AsyncWrite;
use uuid::Uuid;

#[derive(Default)]
struct HashWriter {
    sha256: Sha256,
    size: u64,
}

impl AsyncWrite for HashWriter {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.sha256.update(bytes);
        self.size += bytes.len() as u64;
        Poll::Ready(Ok(bytes.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

async fn verify_bytes(
    connection: &mut link::Connection,
    key: &str,
    offset: u64,
    length: u64,
    expected: &str,
) -> Result<()> {
    let mut writer = HashWriter::default();
    let received = tokio::time::timeout(
        Duration::from_secs(300),
        connection.download(
            key.into(),
            offset,
            (length != 0).then_some(length),
            &mut writer,
        ),
    )
    .await
    .map_err(|_| Error::Storage(504))?
    .map_err(storage::failure)?;
    if received != length
        || writer.size != length
        || storage::hex(&writer.sha256.finalize()) != expected
    {
        return Err(Error::Conflict(
            "Recovered object failed its byte count or SHA-256 check",
        ));
    }
    Ok(())
}

async fn verify(db: &Database) -> Result<serde_json::Value> {
    let owners = query(
        "SELECT uid,endpoint,fragment,credential_ref,ca_ref
        FROM mx_origin.storage_nodes ORDER BY uid",
    )
    .fetch_all(&db.pool)
    .await?;
    let inconsistent: bool = query(
        "SELECT EXISTS(
        SELECT FROM mx_origin.object_references r JOIN mx_origin.objects o ON o.uid=r.object_uid
        WHERE o.state<>'ready')",
    )
    .fetch_one(&db.pool)
    .await?
    .try_get(0)?;
    if inconsistent {
        return Err(Error::Conflict(
            "A retained reference does not have a ready object",
        ));
    }
    let mut count = 0u64;
    let mut bytes = 0u64;
    for owner in &owners {
        let node = NodeSpec {
            uid: owner.try_get("uid")?,
            endpoint: owner.try_get("endpoint")?,
            fragment: owner.try_get("fragment")?,
            credential_ref: owner.try_get("credential_ref")?,
            ca_ref: owner.try_get("ca_ref")?,
        };
        let client = storage::node_client(&node).await?;
        let inspection = tokio::time::timeout(Duration::from_secs(30), client.inspect())
            .await
            .map_err(|_| Error::Storage(504))?
            .map_err(storage::failure)?;
        let pools: Vec<link::Pool> =
            serde_json::from_value(inspection["pools"].clone()).map_err(|_| Error::Storage(502))?;
        let enrolled = query(
            "SELECT pool_id,generation,data_shards,parity_shards,block_bytes
            FROM mx_origin.storage_pools WHERE node_uid=$1",
        )
        .bind(node.uid)
        .fetch_all(&db.pool)
        .await?;
        if enrolled.is_empty() {
            return Err(Error::Conflict(
                "A recovered storage owner has no enrolled pools",
            ));
        }
        for row in enrolled {
            let id = row.try_get::<String, _>("pool_id")?;
            let generation = row.try_get::<i64, _>("generation")?;
            let data = row.try_get::<i32, _>("data_shards")?;
            let parity = row.try_get::<i32, _>("parity_shards")?;
            let block = row.try_get::<i64, _>("block_bytes")?;
            if !pools.iter().any(|pool| {
                storage::hex(&pool.id.0) == id
                    && pool.generation as i64 == generation
                    && i32::from(pool.data_shards) == data
                    && i32::from(pool.parity_shards) == parity
                    && i64::from(pool.block_bytes) == block
            }) {
                return Err(Error::Conflict(
                    "Recovered pool does not match its PostgreSQL enrollment",
                ));
            }
        }

        let mut after: Option<Uuid> = None;
        loop {
            let objects = query(
                "SELECT o.uid,o.link_key,o.total_bytes,o.part_bytes,p.sha256
                FROM mx_origin.objects o LEFT JOIN mx_origin.object_payloads p ON p.object_uid=o.uid
                WHERE o.node_uid=$1 AND o.state='ready' AND ($2::uuid IS NULL OR o.uid>$2)
                ORDER BY o.uid LIMIT 128",
            )
            .bind(node.uid)
            .bind(after)
            .fetch_all(&db.pool)
            .await?;
            if objects.is_empty() {
                break;
            }
            let mut connection = client.connect().await.map_err(storage::failure)?;
            for object in objects {
                let uid: Uuid = object.try_get("uid")?;
                let key: String = object.try_get("link_key")?;
                let size = object.try_get::<i64, _>("total_bytes")? as u64;
                let part_bytes = object.try_get::<i64, _>("part_bytes")? as u64;
                let sha256: Option<String> = object.try_get("sha256")?;
                let transfer = async {
                    let stat = tokio::time::timeout(
                        Duration::from_secs(30),
                        connection.control(n1_native_client::Command::ObjectStat {
                            object_key: key.clone(),
                        }),
                    )
                    .await
                    .map_err(|_| Error::Storage(504))?
                    .map_err(storage::failure)?;
                    if stat["total_bytes"].as_u64() != Some(size) {
                        return Err(Error::Conflict(
                            "Recovered object has a different native size",
                        ));
                    }
                    if size == 0 {
                        let empty = storage::hex(&Sha256::digest([]));
                        return verify_bytes(
                            &mut connection,
                            &key,
                            0,
                            0,
                            sha256.as_deref().unwrap_or(&empty),
                        )
                        .await;
                    }
                    // Record, conversation and asset objects have a whole
                    // fingerprint. Resumable Drive can have per-part receipts.
                    // Use bounded native ranges so each deadline covers a part.
                    let mut full = HashWriter::default();
                    if let Some(expected) = sha256 {
                        let received = tokio::time::timeout(
                            Duration::from_secs(3600),
                            connection.download(key.clone(), 0, None, &mut full),
                        )
                        .await
                        .map_err(|_| Error::Storage(504))?
                        .map_err(storage::failure)?;
                        if received != size
                            || full.size != size
                            || storage::hex(&full.sha256.finalize()) != expected
                        {
                            return Err(Error::Conflict(
                                "Recovered object failed its whole SHA-256 check",
                            ));
                        }
                        return Ok(());
                    }
                    let parts = size.div_ceil(part_bytes);
                    let mut index = 0u64;
                    while index < parts {
                        let receipts = query(
                            "SELECT part_index,sha256 FROM mx_origin.part_receipts
                            WHERE object_uid=$1 AND part_index>=$2 ORDER BY part_index LIMIT 128",
                        )
                        .bind(uid)
                        .bind(index as i64)
                        .fetch_all(&db.pool)
                        .await?;
                        if receipts.is_empty() {
                            return Err(Error::Conflict(
                                "Recovered object has incomplete part receipts",
                            ));
                        }
                        for receipt in receipts {
                            if receipt.try_get::<i64, _>("part_index")? as u64 != index
                                || index >= parts
                            {
                                return Err(Error::Conflict(
                                    "Recovered part receipts are inconsistent",
                                ));
                            }
                            let expected: String = receipt.try_get("sha256")?;
                            let offset = index * part_bytes;
                            let length = part_bytes.min(size - offset);
                            verify_bytes(&mut connection, &key, offset, length, &expected).await?;
                            index += 1;
                        }
                    }
                    Ok(())
                }
                .await;
                if let Err(error) = transfer {
                    eprintln!(
                        "Recovery readback failed for EMX object {uid} on N1 owner {}",
                        node.uid
                    );
                    return Err(error);
                }
                count += 1;
                bytes += size;
                after = Some(uid);
            }
        }
    }
    let ready: i64 = query("SELECT count(*) AS n FROM mx_origin.objects WHERE state='ready'")
        .fetch_one(&db.pool)
        .await?
        .try_get("n")?;
    if Some(count) != u64::try_from(ready).ok() {
        return Err(Error::Conflict(
            "The ready object inventory changed during recovery verification",
        ));
    }
    Ok(
        serde_json::json!({"verified":true,"n1_owners":owners.len(),"ready_objects":count,"verified_bytes":bytes}),
    )
}

pub(crate) async fn verify_recovery(runtime_file: &Path) -> Result<serde_json::Value> {
    let db = runtime::open(runtime_file).await?;
    let result = verify(&db).await;
    db.close().await;
    result
}
