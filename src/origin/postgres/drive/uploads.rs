//! Upload intent/quota/version authority. Native bytes never enter a SQL tx.
use super::*;
use serde::Deserialize;
#[derive(Clone, Deserialize)]
pub(crate) struct Init {
    pub operation_uid: String,
    pub parent_uid: Option<String>,
    pub item_uid: Option<String>,
    pub base_revision: Option<i64>,
    pub last_modified: Option<i64>,
    pub file_name: String,
    pub mime_type: String,
    pub size: i64,
    #[serde(default)]
    pub sha256: String,
}
#[derive(Clone)]
pub(crate) struct Upload {
    pub operation: Uuid,
    pub native: Uuid,
    pub item: String,
    pub version: String,
    pub parent: Option<String>,
    pub owner: String,
    pub name: String,
    pub mime: String,
    pub size: i64,
    pub base: Option<i64>,
    pub completed: bool,
    pub cancelled: bool,
}
fn upload(r: &PgRow) -> Result<Upload> {
    Ok(Upload {
        operation: r.try_get("operation_uid")?,
        native: r.try_get("native_operation")?,
        item: r.try_get("item_uid")?,
        version: r.try_get("version_uid")?,
        parent: r.try_get("parent_uid")?,
        owner: r.try_get("owner_uid")?,
        name: r.try_get("name")?,
        mime: r.try_get("mime_type")?,
        size: r.try_get("total_bytes")?,
        base: r.try_get("base_revision")?,
        completed: r.try_get("completed")?,
        cancelled: r.try_get("cancelled")?,
    })
}
async fn authorize(tx: &mut Transaction<'_, Postgres>, claims: &Claims, u: &Upload) -> Result<()> {
    if u.cancelled {
        return Err(Error::Gone);
    }
    if query("SELECT uid FROM mx_workspace.drive_tombstones WHERE uid=$1")
        .bind(&u.item)
        .fetch_optional(&mut **tx)
        .await?
        .is_some()
    {
        return Err(Error::Gone);
    }
    if u.completed {
        accessible(tx, &u.item, &claims.uid, false).await?;
    } else if let Some(revision) = u.base {
        let item = accessible(tx, &u.item, &claims.uid, false).await?;
        base(&item, revision)?;
        if item["kind"] != "file" || item["permission"] == "viewer" {
            return Err(Error::Forbidden);
        }
    } else {
        parent(tx, u.parent.as_deref(), &claims.uid, None).await?;
        unique(tx, &u.owner, u.parent.as_deref(), &u.name, &u.item).await?;
    }
    Ok(())
}
async fn quota(tx: &mut Transaction<'_, Postgres>, u: &Upload) -> Result<()> {
    let q = super::quotas::snapshot(tx, &u.owner).await?;
    let existing:i64=query("SELECT coalesce(sum(total_bytes),0)::bigint FROM mx_workspace.drive_uploads WHERE owner_uid=$1 AND native_operation<>$2 AND NOT completed AND NOT cancelled AND attempted_at>$3").bind(&u.owner).bind(u.native).bind(now()-(crate::config::load_config::CONFIG.drive.upload_retention_hours as i64).saturating_mul(3600000)).fetch_one(&mut **tx).await?.try_get(0)?;
    if q["used_bytes"]
        .as_i64()
        .ok_or(Error::Identity)?
        .checked_add(existing)
        .and_then(|v| v.checked_add(u.size))
        .is_none_or(|v| v > q["quota_bytes"].as_i64().unwrap_or(0))
    {
        return Err(Error::Quota);
    }
    Ok(())
}
impl Database {
    pub(crate) async fn object_for_operation(
        &self,
        operation: Uuid,
    ) -> Result<Option<crate::origin::postgres::Object>> {
        self.require_ready()?;
        let row = query("SELECT uid FROM mx_origin.objects WHERE operation_uid=$1")
            .bind(operation)
            .fetch_optional(&self.pool)
            .await?;
        match row {
            Some(r) => Ok(Some(self.get_object(r.try_get(0)?).await?)),
            None => Ok(None),
        }
    }
    pub(crate) async fn drive_receipts(
        &self,
        uid: Uuid,
    ) -> Result<std::collections::BTreeMap<u64, String>> {
        self.require_ready()?;
        query("SELECT part_index, sha256 FROM mx_origin.part_receipts WHERE object_uid=$1")
            .bind(uid)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(|row| Ok((row.try_get::<i64, _>(0)? as u64, row.try_get(1)?)))
            .collect()
    }
    pub(crate) async fn ensure_drive_cancel_job(&self, native: Uuid) -> Result<()> {
        self.require_ready()?;
        query("INSERT INTO mx_workspace.drive_cancel_jobs(native_operation) SELECT native_operation FROM mx_workspace.drive_uploads WHERE native_operation=$1 AND cancelled AND NOT completed ON CONFLICT DO NOTHING").bind(native).execute(&self.pool).await?;
        Ok(())
    }
    pub(crate) async fn begin_drive_upload(&self, claims: &Claims, mut r: Init) -> Result<Upload> {
        self.require_ready()?;
        let operation = Uuid::parse_str(&r.operation_uid)
            .map_err(|_| Error::Validation("operation_uid must be a UUID.".into()))?;
        r.file_name = name(&r.file_name)?;
        r.sha256 = r.sha256.to_ascii_lowercase();
        if r.size < 0
            || r.size > 9007199254740991
            || r.item_uid.is_some() != r.base_revision.is_some()
            || r.base_revision.is_some_and(|n| n < 1)
            || r.last_modified.is_some_and(|n| n < 0)
            || r.mime_type.is_empty()
            || r.mime_type.len() > 200
            || r.mime_type.chars().any(char::is_control)
            || (!r.sha256.is_empty()
                && (r.sha256.len() != 64 || !r.sha256.bytes().all(|b| b.is_ascii_hexdigit())))
        {
            return Err(Error::Validation(
                "Invalid Drive file size, type, revision or checksum.".into(),
            ));
        }
        let fingerprint = crate::origin::storage::hex(&sha2::Sha256::digest(
            serde_json::to_vec(&json!([
                r.parent_uid,
                r.item_uid,
                r.base_revision,
                r.file_name,
                r.mime_type,
                r.size,
                r.sha256,
                r.last_modified
            ]))
            .map_err(|_| Error::Identity)?,
        ));
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        // An editor uploading a new version consumes the OWNER's quota, not their own.
        let owner = if let Some(item) = &r.item_uid {
            raw(&mut tx, item)
                .await?
                .try_get::<String, _>("owner_uid")?
        } else {
            claims.uid.clone()
        };
        lock_owner(&mut tx, &owner).await?;
        let mut prior = query(
            "SELECT * FROM mx_workspace.drive_uploads WHERE actor_uid=$1 AND operation_uid=$2",
        )
        .bind(&claims.uid)
        .bind(operation)
        .fetch_optional(&mut *tx)
        .await?;
        if prior.is_none() && r.sha256.is_empty() && r.last_modified.is_some() {
            prior=query("SELECT * FROM mx_workspace.drive_uploads WHERE actor_uid=$1 AND fingerprint=$2 AND NOT completed AND NOT cancelled AND attempted_at>$3 ORDER BY attempted_at DESC,native_operation LIMIT 1").bind(&claims.uid).bind(&fingerprint).bind(now()-(crate::config::load_config::CONFIG.drive.upload_retention_hours as i64).saturating_mul(3600000)).fetch_optional(&mut *tx).await?;
        }
        let u = if let Some(row) = prior {
            if row.try_get::<String, _>("fingerprint")? != fingerprint {
                return Err(Error::Conflict(
                    "This upload identifier belongs to different content. Preserve the original operation.",
                ));
            }
            upload(&row)?
        } else {
            let u = Upload {
                operation,
                native: Uuid::new_v4(),
                item: r.item_uid.unwrap_or_else(|| Uuid::new_v4().to_string()),
                version: Uuid::new_v4().to_string(),
                parent: r.parent_uid,
                owner,
                name: r.file_name,
                mime: r.mime_type,
                size: r.size,
                base: r.base_revision,
                completed: false,
                cancelled: false,
            };
            authorize(&mut tx, claims, &u).await?;
            quota(&mut tx, &u).await?;
            query("INSERT INTO mx_workspace.drive_uploads(actor_uid,operation_uid,fingerprint,owner_uid,native_operation,item_uid,version_uid,parent_uid,name,mime_type,total_bytes,sha256,base_revision,attempted_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)").bind(&claims.uid).bind(u.operation).bind(&fingerprint).bind(&u.owner).bind(u.native).bind(&u.item).bind(&u.version).bind(&u.parent).bind(&u.name).bind(&u.mime).bind(u.size).bind(&r.sha256).bind(u.base).bind(now()).execute(&mut *tx).await?;
            u
        };
        authorize(&mut tx, claims, &u).await?;
        if !u.completed {
            quota(&mut tx, &u).await?;
            query("UPDATE mx_workspace.drive_uploads SET attempted_at=$3 WHERE actor_uid=$1 AND operation_uid=$2").bind(&claims.uid).bind(u.operation).bind(now()).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(u)
    }
    pub(crate) async fn drive_upload(&self, claims: &Claims, operation: Uuid) -> Result<Upload> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        let r = query(
            "SELECT * FROM mx_workspace.drive_uploads WHERE actor_uid=$1 AND operation_uid=$2",
        )
        .bind(&claims.uid)
        .bind(operation)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::NotFound)?;
        let u = upload(&r)?;
        lock_owner(&mut tx, &u.owner).await?;
        authorize(&mut tx, claims, &u).await?;
        if !u.completed {
            query("UPDATE mx_workspace.drive_uploads SET attempted_at=$3 WHERE actor_uid=$1 AND operation_uid=$2 AND NOT cancelled").bind(&claims.uid).bind(operation).bind(now()).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(u)
    }
    pub(crate) async fn bind_drive_part(
        &self,
        claims: &Claims,
        u: &Upload,
        index: i64,
        digest: &str,
    ) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        lock_owner(&mut tx, &u.owner).await?;
        let r=query("SELECT * FROM mx_workspace.drive_uploads WHERE actor_uid=$1 AND operation_uid=$2 FOR UPDATE").bind(&claims.uid).bind(u.operation).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?;
        let current = upload(&r)?;
        authorize(&mut tx, claims, &current).await?;
        if current.completed {
            return Err(Error::Conflict("This file is already uploaded."));
        }
        query(
            "INSERT INTO mx_workspace.drive_part_sources VALUES($1,$2,$3) ON CONFLICT DO NOTHING",
        )
        .bind(u.native)
        .bind(index)
        .bind(digest)
        .execute(&mut *tx)
        .await?;
        let prior:String=query("SELECT sha256 FROM mx_workspace.drive_part_sources WHERE native_operation=$1 AND part_index=$2").bind(u.native).bind(index).fetch_one(&mut *tx).await?.try_get(0)?;
        if prior != digest {
            return Err(Error::Conflict(
                "A different file was supplied for this part. Reselect the original file.",
            ));
        }
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn publish_drive_upload(
        &self,
        claims: &Claims,
        u: &Upload,
        object: Uuid,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        lock_owner(&mut tx, &u.owner).await?;
        let r=query("SELECT * FROM mx_workspace.drive_uploads WHERE actor_uid=$1 AND operation_uid=$2 FOR UPDATE").bind(&claims.uid).bind(u.operation).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?;
        let u = upload(&r)?;
        authorize(&mut tx, claims, &u).await?;
        if u.completed {
            let item = accessible(&mut tx, &u.item, &claims.uid, false).await?;
            tx.commit().await?;
            return Ok(item);
        }
        quota(&mut tx, &u).await?;
        if query("SELECT uid FROM mx_origin.objects WHERE uid=$1 AND operation_uid=$2 AND state='ready' AND total_bytes=$3 AND content_type=$4 FOR UPDATE").bind(object).bind(u.native).bind(u.size).bind(&u.mime).fetch_optional(&mut *tx).await?.is_none(){return Err(Error::Conflict("The original native payload is not durably ready."))}
        if u.base.is_none() {
            query("INSERT INTO mx_workspace.drive_items(uid,owner_uid,parent_uid,name,kind,created_at,updated_at) VALUES($1,$2,$3,$4,'file',$5,$5)").bind(&u.item).bind(&u.owner).bind(&u.parent).bind(&u.name).bind(now()).execute(&mut *tx).await?;
        }
        // A multipart client declaration is not a verified whole-source hash.
        query("INSERT INTO mx_workspace.drive_versions VALUES($1,$2,$3,$4,$5,$6,coalesce((SELECT sha256 FROM mx_origin.object_payloads WHERE object_uid=$3),''),$7,$8)")
            .bind(&u.version)
            .bind(&u.item)
            .bind(object)
            .bind(&u.name)
            .bind(&u.mime)
            .bind(u.size)
            .bind(&claims.uid)
            .bind(now())
            .execute(&mut *tx)
            .await?;
        query("UPDATE mx_workspace.drive_items SET current_version_uid=$2,revision=revision+$3,updated_at=$4 WHERE uid=$1").bind(&u.item).bind(&u.version).bind(if u.base.is_some(){1i64}else{0}).bind(now()).execute(&mut *tx).await?;
        query("UPDATE mx_workspace.drive_uploads SET completed=TRUE WHERE actor_uid=$1 AND operation_uid=$2").bind(&claims.uid).bind(u.operation).execute(&mut *tx).await?;
        query("DELETE FROM mx_origin.object_references WHERE object_uid=$1 AND owner_kind='workspace_upload' AND owner_uid=$2").bind(object).bind(u.native.to_string()).execute(&mut *tx).await?;
        activity(
            &mut tx,
            &u.item,
            &claims.uid,
            if u.base.is_some() {
                "version.uploaded"
            } else {
                "file.uploaded"
            },
            json!({"version_uid":u.version}),
        )
        .await?;
        super::super::modules::event(
            &mut tx,
            claims,
            Some(&u.owner),
            "file.sharing.changed",
            json!({"channel_uid":null}),
        )
        .await?;
        let item = accessible(&mut tx, &u.item, &claims.uid, false).await?;
        tx.commit().await?;
        Ok(item)
    }
    pub(crate) async fn cancel_drive_upload(&self, claims: &Claims, operation: Uuid) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        if let Some(r)=query("SELECT owner_uid FROM mx_workspace.drive_uploads WHERE actor_uid=$1 AND operation_uid=$2").bind(&claims.uid).bind(operation).fetch_optional(&mut *tx).await? {let owner:String=r.try_get(0)?;lock_owner(&mut tx,&owner).await?;
   if let Some(r)=query("UPDATE mx_workspace.drive_uploads SET cancelled=TRUE WHERE actor_uid=$1 AND operation_uid=$2 AND NOT completed RETURNING native_operation").bind(&claims.uid).bind(operation).fetch_optional(&mut *tx).await? {let op:Uuid=r.try_get(0)?;query("INSERT INTO mx_workspace.drive_cancel_jobs(native_operation) VALUES($1) ON CONFLICT DO NOTHING").bind(op).execute(&mut *tx).await?;}
  }
        tx.commit().await?;
        Ok(())
    }
}
use sha2::Digest;
