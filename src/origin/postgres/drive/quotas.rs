use super::*;
pub(super) fn default_quota() -> i64 {
    (crate::config::load_config::CONFIG.drive.quota_mb as i64).saturating_mul(1024 * 1024)
}
pub(super) async fn snapshot(tx: &mut Transaction<'_, Postgres>, uid: &str) -> Result<Value> {
    if query("SELECT uid FROM mx_workspace.users WHERE uid=$1")
        .bind(uid)
        .fetch_optional(&mut **tx)
        .await?
        .is_none()
    {
        return Err(Error::NotFound);
    }
    let row = query("SELECT quota_bytes,revision FROM mx_workspace.drive_quotas WHERE user_uid=$1")
        .bind(uid)
        .fetch_optional(&mut **tx)
        .await?;
    let assigned = row
        .as_ref()
        .map(|r| r.try_get::<Option<i64>, _>("quota_bytes"))
        .transpose()?
        .flatten();
    let revision = row
        .map(|r| r.try_get::<i64, _>("revision"))
        .transpose()?
        .unwrap_or(0);
    let used:i64=query("SELECT coalesce(sum(v.total_bytes),0)::bigint FROM mx_workspace.drive_versions v JOIN mx_workspace.drive_items i ON i.uid=v.item_uid WHERE i.owner_uid=$1").bind(uid).fetch_one(&mut **tx).await?.try_get(0)?;
    let reserved:i64=query("SELECT coalesce(sum(total_bytes),0)::bigint FROM mx_workspace.drive_uploads WHERE owner_uid=$1 AND NOT completed AND NOT cancelled AND attempted_at>$2").bind(uid).bind(now()-(crate::config::load_config::CONFIG.drive.upload_retention_hours as i64).saturating_mul(3600000)).fetch_one(&mut **tx).await?.try_get(0)?;
    Ok(
        json!({"user_uid":uid,"quota_bytes":assigned.unwrap_or_else(default_quota),"default_quota_bytes":default_quota(),"assigned":assigned.is_some(),"revision":revision,"used_bytes":used,"reserved_bytes":reserved}),
    )
}
impl Database {
    pub(crate) async fn drive_quota(
        &self,
        claims: &Claims,
        uid: &str,
        change: Option<(i64, Option<i64>)>,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, true).await?;
        lock_owner(&mut tx, uid).await?;
        let old = snapshot(&mut tx, uid).await?;
        if let Some((revision, quota)) = change {
            if revision < 0 || quota.is_some_and(|b| !(0..=9007199254740991).contains(&b)) {
                return Err(Error::Validation(
                    "Quota must be a non-negative, exactly representable byte count.".into(),
                ));
            }
            if old["revision"].as_i64() != Some(revision) {
                return Err(Error::Conflict(
                    "Another administrator changed this quota. Reload storage settings before saving.",
                ));
            }
            query("INSERT INTO mx_workspace.drive_quotas VALUES($1,$2,1) ON CONFLICT(user_uid) DO UPDATE SET quota_bytes=excluded.quota_bytes,revision=mx_workspace.drive_quotas.revision+1").bind(uid).bind(quota).execute(&mut *tx).await?;
            query("INSERT INTO mx_workspace.drive_quota_activity VALUES($1,$2,$3,$4,$5,$6)")
                .bind(Uuid::new_v4().to_string())
                .bind(uid)
                .bind(&claims.uid)
                .bind(if old["assigned"] == true {
                    old["quota_bytes"].as_i64()
                } else {
                    None
                })
                .bind(quota)
                .bind(now())
                .execute(&mut *tx)
                .await?;
        }
        let result = snapshot(&mut tx, uid).await?;
        tx.commit().await?;
        Ok(result)
    }
}
