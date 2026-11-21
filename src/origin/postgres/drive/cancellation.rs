//! Original-owner cancellation receipts. Unknown allocations stay held; a
//! failed delete never silently frees allocation budget or changes placement.
use super::*;
use crate::origin::{link, storage};
impl Database {
    pub(crate) async fn cancel_drive_storage_batch(&self) -> Result<usize> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        // Expiry is a durable cancellation, never deletion of an upload's
        // identity. An active request refreshes attempted_at on admission.
        query("WITH expired AS (SELECT actor_uid,operation_uid FROM mx_workspace.drive_uploads WHERE NOT completed AND NOT cancelled AND attempted_at<$1 ORDER BY attempted_at,native_operation LIMIT 8 FOR UPDATE SKIP LOCKED), cancelled AS (UPDATE mx_workspace.drive_uploads u SET cancelled=TRUE FROM expired e WHERE u.actor_uid=e.actor_uid AND u.operation_uid=e.operation_uid RETURNING native_operation) INSERT INTO mx_workspace.drive_cancel_jobs(native_operation) SELECT native_operation FROM cancelled ON CONFLICT DO NOTHING")
            .bind(now()-(crate::config::load_config::CONFIG.drive.upload_retention_hours as i64).saturating_mul(3600000)).execute(&mut *tx).await?;
        // Close the cancel-before-reserve crash window too. A late initializer
        // can reserve after a no-object job was acknowledged, then die before
        // observing cancellation. Its persisted intent still owns this work.
        query("INSERT INTO mx_workspace.drive_cancel_jobs(native_operation) SELECT u.native_operation FROM mx_workspace.drive_uploads u JOIN mx_origin.objects o ON o.operation_uid=u.native_operation WHERE u.cancelled AND NOT u.completed AND (o.state IN ('reserved','allocating','allocated') OR (o.state='ready' AND EXISTS(SELECT FROM mx_origin.object_references r WHERE r.object_uid=o.uid AND r.owner_kind='workspace_upload' AND r.owner_uid=u.native_operation::text))) AND NOT EXISTS(SELECT FROM mx_workspace.drive_cancel_jobs j WHERE j.native_operation=u.native_operation) ORDER BY u.attempted_at,u.native_operation LIMIT 8 ON CONFLICT DO NOTHING")
            .execute(&mut *tx).await?;
        tx.commit().await?;
        let mut completed = 0;
        for _ in 0..4 {
            let owner = Uuid::new_v4();
            let mut tx = self.pool.begin().await?;
            let row=query("SELECT native_operation FROM mx_workspace.drive_cancel_jobs WHERE next_attempt_at<=clock_timestamp() AND (lease_until IS NULL OR lease_until<=clock_timestamp()) ORDER BY next_attempt_at,native_operation LIMIT 1 FOR UPDATE SKIP LOCKED").fetch_optional(&mut *tx).await?;
            let Some(row) = row else { break };
            let operation: Uuid = row.try_get(0)?;
            let fence:i64=query("UPDATE mx_workspace.drive_cancel_jobs SET lease_owner=$2,lease_until=clock_timestamp()+interval '5 minutes',fence=fence+1 WHERE native_operation=$1 RETURNING fence").bind(operation).bind(owner).fetch_one(&mut *tx).await?.try_get(0)?;
            tx.commit().await?;
            let outcome = self.cancel_drive_storage(operation).await;
            if outcome.is_ok() {
                query("DELETE FROM mx_workspace.drive_cancel_jobs WHERE native_operation=$1 AND lease_owner=$2 AND fence=$3").bind(operation).bind(owner).bind(fence).execute(&self.pool).await?;
                completed += 1;
            } else {
                query("UPDATE mx_workspace.drive_cancel_jobs SET lease_owner=NULL,lease_until=NULL,attempts=attempts+1,next_attempt_at=clock_timestamp()+make_interval(secs=>least(3600.0,5.0*power(2.0,least(attempts,10)::double precision))) WHERE native_operation=$1 AND lease_owner=$2 AND fence=$3").bind(operation).bind(owner).bind(fence).execute(&self.pool).await?;
                tracing::warn!(error=%outcome.unwrap_err(),"Origin cancelled upload cleanup deferred; allocation ownership retained");
            }
        }
        Ok(completed)
    }
    async fn cancel_drive_storage(&self, operation: Uuid) -> Result<()> {
        // The intent may be cancelled before the native reservation exists. Any
        // later initializer sees that durable marker and also schedules cleanup.
        let r = query("SELECT uid,state,revision FROM mx_origin.objects WHERE operation_uid=$1")
            .bind(operation)
            .fetch_optional(&self.pool)
            .await?;
        let Some(r) = r else { return Ok(()) };
        let uid: Uuid = r.try_get("uid")?;
        let state: String = r.try_get("state")?;
        match state.as_str() {
            "reserved" => return self.abandon_unallocated(uid, r.try_get("revision")?).await,
            "abandoned" | "purged" => return Ok(()),
            "allocating" => {
                return Err(Error::Conflict(
                    "Unknown original allocation remains held for reconciliation.",
                ));
            }
            "ready" => {
                let mut tx = self.pool.begin().await?;
                query("DELETE FROM mx_origin.object_references WHERE object_uid=$1 AND owner_kind='workspace_upload' AND owner_uid=$2").bind(uid).bind(operation.to_string()).execute(&mut *tx).await?;
                query("INSERT INTO mx_origin.retirement_candidates(object_uid) VALUES($1) ON CONFLICT DO NOTHING").bind(uid).execute(&mut *tx).await?;
                tx.commit().await?;
                return Ok(());
            }
            "retiring" => return Ok(()),
            "allocated" => {}
            _ => return Err(Error::Identity),
        }
        let claim = self.resume_upload(uid, Uuid::new_v4(), 300).await?;
        let result=async {
   let route=self.route(uid).await?;let key=route.object.link_key.clone().ok_or(Error::Identity)?;
   let client=storage::client(&route).await?;let mut connection=client.connect().await.map_err(storage::failure)?;
   // A finalize ACK could have been lost before cancellation. A committed
   // object needs exact-key deletion, not UploadCancel's not-pending error.
   match connection.control(n1_native_client::Command::ObjectStat{object_key:key.clone()}).await {
    Ok(stat)=>{if stat["total_bytes"].as_u64()!=Some(route.object.size as u64){return Err(Error::Storage(502))}connection.purge(key).await.map_err(storage::failure)?;},
    Err(link::Error::Upstream(404|409))=>{connection.control(n1_native_client::Command::UploadCancel{object_key:key}).await.map_err(storage::failure)?;},
    Err(e)=>return Err(storage::failure(e)),
   }
   drop(connection);
   let changed=query("UPDATE mx_origin.objects SET state='purged',revision=revision+1,lease_owner=NULL,lease_until=NULL WHERE uid=$1 AND state='allocated' AND lease_owner=$2 AND fence=$3 AND lease_until>clock_timestamp()").bind(uid).bind(claim.owner).bind(claim.fence).execute(&self.pool).await?.rows_affected();
   if changed!=1{return Err(Error::LeaseLost)}Ok(())
  }.await;
        if result.is_err() {
            self.release_payload_claim(&claim).await?;
        }
        result
    }
}
