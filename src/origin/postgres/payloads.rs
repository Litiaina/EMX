use super::{Claim, Database, Error, Result, query};
use crate::{api::upload_limits::UploadFile, origin::link};
use futures::{StreamExt, stream};
use sha2::{Digest, Sha256};
use sqlx_core::{row::Row, transaction::Transaction};
use sqlx_postgres::Postgres;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use uuid::Uuid;

impl Database {
    pub(crate) async fn storage_status(&self) -> Result<serde_json::Value> {
        self.require_ready()?;
        let row = query(
            "SELECT count(DISTINCT n.uid) AS owners, count(p.pool_id) AS pools,
             count(p.pool_id) FILTER (WHERE n.state='active' AND NOT p.sealed
              AND p.verified_at>clock_timestamp()-interval '90 seconds') AS writable,
             count(p.pool_id) FILTER (WHERE n.state='active' AND
              p.verified_at<=clock_timestamp()-interval '90 seconds') AS unverified
             FROM mx_origin.storage_nodes n LEFT JOIN mx_origin.storage_pools p ON p.node_uid=n.uid",
        )
        .fetch_one(&self.pool).await?;
        Ok(serde_json::json!({
            "owners":row.try_get::<i64,_>("owners")?,
            "pools":row.try_get::<i64,_>("pools")?,
            "writable_pools":row.try_get::<i64,_>("writable")?,
            "unverified_pools":row.try_get::<i64,_>("unverified")?,
        }))
    }

    /// Authenticate each enrolled peer; only refresh already-enrolled matching
    /// pools. Never discover capacity, adopt a clone, or enroll unknown pools.
    pub(crate) async fn refresh_native_health(&self) -> Result<()> {
        self.require_ready()?;
        let nodes =
            query("SELECT uid,endpoint,fragment,credential_ref,ca_ref,revision FROM mx_origin.storage_nodes WHERE state='active' ORDER BY uid")
                .fetch_all(&self.pool)
                .await?;
        let checks = stream::iter(nodes).map(|row| async move {
            let spec = super::NodeSpec {
                uid: row.try_get("uid")?,
                endpoint: row.try_get("endpoint")?,
                fragment: row.try_get("fragment")?,
                credential_ref: row.try_get("credential_ref")?,
                ca_ref: row.try_get("ca_ref")?,
            };
            let revision: i64 = row.try_get("revision")?;
            let started: String = query("SELECT clock_timestamp()::text")
                .fetch_one(&self.pool).await?.try_get(0)?;
            let inspection = async {
                let client = crate::origin::storage::node_client(&spec).await?;
                tokio::time::timeout(std::time::Duration::from_secs(15), client.inspect())
                    .await
                    .map_err(|_| Error::Storage(503))?
                    .map_err(crate::origin::storage::failure)
            }
            .await;
            let pools = match inspection {
                Ok(inspection) => serde_json::from_value::<Vec<link::Pool>>(inspection["pools"].clone())
                    .map_err(|_| Error::Storage(502)),
                Err(error) => Err(error),
            };
            let mut tx = self.pool.begin().await?;
            let matched=query("SELECT uid FROM mx_origin.storage_nodes WHERE uid=$1 AND revision=$2 AND state='active' FOR SHARE").bind(spec.uid).bind(revision).fetch_optional(&mut *tx).await?;
            if matched.is_none() {
                return Ok(());
            }
            let pools = match pools {
                Ok(pools) => pools,
                Err(error) => {
                    // Brief transport failures do not invalidate a newer successful
                    // observation from another process. Stop routing new objects
                    // to an unreachable owner as soon as its short grace expires.
                    query("UPDATE mx_origin.storage_pools SET verified_at=least(verified_at,clock_timestamp()-interval '75 seconds') WHERE node_uid=$1 AND verified_at<=$2::text::timestamptz")
                        .bind(spec.uid).bind(&started).execute(&mut *tx).await?;
                    tx.commit().await?;
                    tracing::warn!(node_uid=%spec.uid, %error, "N1 owner could not be verified");
                    return Ok(());
                }
            };
            // A missing or changed pool cannot be used for new objects. Keep
            // the observation timestamp for concurrent worker ordering while
            // making the pool ineligible with its sealed flag.
            query("UPDATE mx_origin.storage_pools SET verified_at=$2::text::timestamptz,sealed=true WHERE node_uid=$1 AND verified_at<=$2::text::timestamptz")
                .bind(spec.uid).bind(&started)
                .execute(&mut *tx)
                .await?;
            for pool in pools {
                query("UPDATE mx_origin.storage_pools SET sealed=$7 WHERE node_uid=$1 AND pool_id=$2 AND generation=$3 AND data_shards=$4 AND parity_shards=$5 AND block_bytes=$6 AND verified_at=$8::text::timestamptz")
                    .bind(spec.uid).bind(crate::origin::storage::hex(&pool.id.0)).bind(pool.generation as i64).bind(pool.data_shards as i32).bind(pool.parity_shards as i32).bind(pool.block_bytes as i64).bind(pool.sealed).bind(&started).execute(&mut *tx).await?;
            }
            tx.commit().await?;
            Ok::<_, Error>(())
        }).buffer_unordered(8);
        futures::pin_mut!(checks);
        let mut problem = None;
        while let Some(result) = checks.next().await {
            if let Err(error) = result {
                problem.get_or_insert(error);
            }
        }
        problem.map_or(Ok(()), Err)
    }
    pub(super) async fn bind_payload(
        tx: &mut Transaction<'_, Postgres>,
        uid: Uuid,
        digest: &str,
    ) -> Result<()> {
        query("INSERT INTO mx_origin.object_payloads VALUES($1,$2) ON CONFLICT DO NOTHING")
            .bind(uid)
            .bind(digest)
            .execute(&mut **tx)
            .await?;
        let stored: String =
            query("SELECT sha256 FROM mx_origin.object_payloads WHERE object_uid=$1")
                .bind(uid)
                .fetch_one(&mut **tx)
                .await?
                .try_get("sha256")?;
        if stored != digest {
            return Err(Error::Conflict(
                "This operation already belongs to different file contents.",
            ));
        }
        Ok(())
    }
    pub(crate) async fn payload_pool(&self, uid: Uuid) -> Result<link::Pool> {
        self.require_ready()?;
        let row = query("SELECT p.* FROM mx_origin.objects o JOIN mx_origin.storage_pools p ON (p.node_uid,p.pool_id,p.generation)=(o.node_uid,o.pool_id,o.generation) WHERE o.uid=$1").bind(uid).fetch_one(&self.pool).await?;
        let id: String = row.try_get("pool_id")?;
        let mut bytes = [0u8; 16];
        for (i, pair) in id.as_bytes().chunks_exact(2).enumerate() {
            bytes[i] =
                u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| Error::Identity)?, 16)
                    .map_err(|_| Error::Identity)?;
        }
        Ok(link::Pool {
            id: n1_link::PoolId(bytes),
            generation: row.try_get::<i64, _>("generation")? as u64,
            data_shards: row.try_get::<i32, _>("data_shards")? as u16,
            parity_shards: row.try_get::<i32, _>("parity_shards")? as u16,
            block_bytes: row.try_get::<i64, _>("block_bytes")? as u32,
            sealed: false,
        })
    }
    pub(crate) async fn release_payload_claim(&self, claim: &Claim) -> Result<()> {
        query("UPDATE mx_origin.objects SET lease_owner=NULL,lease_until=NULL WHERE uid=$1 AND lease_owner=$2 AND fence=$3 AND state='allocated'").bind(claim.object_uid).bind(claim.owner).bind(claim.fence).execute(&self.pool).await?;
        Ok(())
    }
    pub(crate) async fn confirm_payload_part(
        &self,
        claim: &Claim,
        index: u64,
        offset: u64,
        length: u64,
        file: &mut UploadFile,
    ) -> Result<()> {
        file.file
            .seek(std::io::SeekFrom::Start(offset))
            .await
            .map_err(|_| Error::Storage(507))?;
        let mut source = (&mut file.file).take(length);
        let mut hash = Sha256::new();
        let mut buffer = [0u8; 65536];
        let mut read = 0;
        loop {
            let n = source
                .read(&mut buffer)
                .await
                .map_err(|_| Error::Storage(507))?;
            if n == 0 {
                break;
            }
            read += n as u64;
            hash.update(&buffer[..n]);
        }
        if read != length {
            return Err(Error::Storage(507));
        }
        self.acknowledge_part(
            claim,
            index as i64,
            &crate::origin::storage::hex(&hash.finalize()),
        )
        .await
    }
    pub(crate) async fn confirm_payload_receipts(
        &self,
        claim: &Claim,
        upload: &link::Upload,
        file: &mut UploadFile,
    ) -> Result<()> {
        for index in 0..upload.parts {
            self.renew_upload(claim, 300).await?;
            let offset = index * upload.part_bytes;
            self.confirm_payload_part(
                claim,
                index,
                offset,
                upload.part_bytes.min(upload.total_bytes - offset),
                file,
            )
            .await?;
        }
        Ok(())
    }
}
