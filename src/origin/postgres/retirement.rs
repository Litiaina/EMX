//! Reclamation authority is an explicit ownership-release candidate, never a
//! scan for objects whose business owner happened not to be found.
use super::{Claim, Database, Result, query};
use sqlx_core::row::Row;
use uuid::Uuid;
impl Database {
    pub(crate) async fn schedule_retirements(&self) -> Result<usize> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let rows=query("SELECT o.uid FROM mx_origin.retirement_candidates c JOIN mx_origin.objects o ON o.uid=c.object_uid WHERE o.state='ready' AND NOT EXISTS(SELECT FROM mx_origin.object_references r WHERE r.object_uid=o.uid) AND NOT EXISTS(SELECT FROM mx_origin.retention_pins p WHERE p.object_uid=o.uid) ORDER BY c.created_at,c.object_uid LIMIT 8 FOR UPDATE OF o SKIP LOCKED")
            .fetch_all(&mut *tx).await?;
        let count = rows.len();
        for row in rows {
            // Recheck after acquiring object ownership: a reference/pin may
            // have committed while this SELECT waited on another tuple lock.
            query("UPDATE mx_origin.objects o SET state='retiring',revision=revision+1 WHERE uid=$1 AND state='ready' AND NOT EXISTS(SELECT FROM mx_origin.object_references r WHERE r.object_uid=o.uid) AND NOT EXISTS(SELECT FROM mx_origin.retention_pins p WHERE p.object_uid=o.uid)")
                .bind(row.try_get::<Uuid,_>("uid")?).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(count)
    }
    pub(crate) async fn defer_purge(&self, claim: &Claim) -> Result<()> {
        self.require_ready()?;
        // A failed/unavailable owner cannot monopolize the front of the queue.
        // The original object, placement, reservation and job remain durable.
        query("UPDATE mx_origin.purge_jobs SET lease_owner=NULL,lease_until=NULL,attempts=attempts+1,next_attempt_at=clock_timestamp()+make_interval(secs=>LEAST(3600.0,5.0*power(2.0,LEAST(attempts,10)::double precision))) WHERE object_uid=$1 AND lease_owner=$2 AND fence=$3")
            .bind(claim.object_uid).bind(claim.owner).bind(claim.fence).execute(&self.pool).await?;
        Ok(())
    }
}
