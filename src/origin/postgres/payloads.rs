use super::{Claim, Database, Error, Result, query};
use crate::{api::upload_limits::UploadFile, origin::link};
use sha2::{Digest, Sha256};
use sqlx_core::{row::Row, transaction::Transaction};
use sqlx_postgres::Postgres;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use uuid::Uuid;

impl Database {
    /// Authenticate each enrolled peer; only refresh already-enrolled matching
    /// pools. Never discover capacity, adopt a clone, or enroll unknown pools.
    pub(crate) async fn refresh_native_health(&self) -> Result<()> {
        self.require_ready()?;
        let nodes =
            query("SELECT * FROM mx_origin.storage_nodes WHERE state='active' ORDER BY uid")
                .fetch_all(&self.pool)
                .await?;
        for row in nodes {
            let spec = super::NodeSpec {
                uid: row.try_get("uid")?,
                endpoint: row.try_get("endpoint")?,
                fragment: row.try_get("fragment")?,
                credential_ref: row.try_get("credential_ref")?,
                ca_ref: row.try_get("ca_ref")?,
            };
            let revision: i64 = row.try_get("revision")?;
            let inspection = async {
                let client = crate::origin::storage::node_client(&spec).await?;
                tokio::time::timeout(std::time::Duration::from_secs(15), client.inspect())
                    .await
                    .map_err(|_| Error::Storage(503))?
                    .map_err(crate::origin::storage::failure)
            }
            .await;
            let Ok(inspection) = inspection else {
                continue;
            };
            let pools: Vec<link::Pool> = serde_json::from_value(inspection["pools"].clone())
                .map_err(|_| Error::Storage(502))?;
            let mut tx = self.pool.begin().await?;
            let matched=query("SELECT uid FROM mx_origin.storage_nodes WHERE uid=$1 AND revision=$2 AND state='active' FOR SHARE").bind(spec.uid).bind(revision).fetch_optional(&mut *tx).await?;
            if matched.is_none() {
                continue;
            }
            // Reset first: absent/changed pools remain ineligible, not silently
            // marked healthy by a successful ping to another pool on that peer.
            query("UPDATE mx_origin.storage_pools SET verified_at='epoch' WHERE node_uid=$1")
                .bind(spec.uid)
                .execute(&mut *tx)
                .await?;
            for pool in pools {
                query("UPDATE mx_origin.storage_pools SET verified_at=clock_timestamp(),sealed=$7 WHERE node_uid=$1 AND pool_id=$2 AND generation=$3 AND data_shards=$4 AND parity_shards=$5 AND block_bytes=$6")
                    .bind(spec.uid).bind(crate::origin::storage::hex(&pool.id.0)).bind(pool.generation as i64).bind(pool.data_shards as i32).bind(pool.parity_shards as i32).bind(pool.block_bytes as i64).bind(pool.sealed).execute(&mut *tx).await?;
            }
            tx.commit().await?;
        }
        Ok(())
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
