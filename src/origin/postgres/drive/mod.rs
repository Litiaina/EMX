//! Existing Drive semantics over PostgreSQL. Folder names are application
//! metadata, never native LINK identities. Short per-owner metadata locks
//! serialize tree/name/quota changes; no object I/O runs inside these locks.
mod cancellation;
mod listing;
mod mutations;
pub(crate) mod public;
mod quotas;
mod reads;
pub(super) mod sharing;
pub(crate) mod transfers;
pub(crate) mod uploads;
use super::{
    Database, Error, Result,
    accounts::{actor, read_actor},
    query,
};
use crate::middleware::auth::Claims;
pub(crate) use listing::Listing;
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::{PgRow, Postgres};
use uuid::Uuid;

pub(super) fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
pub(super) fn name(value: &str) -> Result<String> {
    let v = value.trim();
    if v.is_empty()
        || v.len() > 240
        || matches!(v, "." | "..")
        || v.chars().any(|c| c.is_control() || matches!(c, '/' | '\\'))
    {
        return Err(Error::Validation(
            "Choose a name of 1–240 bytes without slashes or control characters.".into(),
        ));
    }
    Ok(v.into())
}
pub(super) async fn lock_owner(tx: &mut Transaction<'_, Postgres>, uid: &str) -> Result<()> {
    query("SELECT pg_advisory_xact_lock(hashtextextended('origin-drive:'||$1,0))")
        .bind(uid)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
const ITEM_SQL: &str = "SELECT i.*,coalesce(v.mime_type,'') AS mime_type,coalesce(v.total_bytes,0) AS size,coalesce(v.file_name,'') AS original_file_name FROM mx_workspace.drive_items i LEFT JOIN mx_workspace.drive_versions v ON v.uid=i.current_version_uid";
pub(super) fn item(r: &PgRow, permission: &str, starred: bool) -> Result<Value> {
    Ok(
        json!({"uid":r.try_get::<String,_>("uid")?,"owner_uid":r.try_get::<String,_>("owner_uid")?,"parent_uid":r.try_get::<Option<String>,_>("parent_uid")?,"name":r.try_get::<String,_>("name")?,"kind":r.try_get::<String,_>("kind")?,"revision":r.try_get::<i64,_>("revision")?,"mime_type":r.try_get::<String,_>("mime_type")?,"size":r.try_get::<i64,_>("size")?,"created_at":r.try_get::<i64,_>("created_at")?,"updated_at":r.try_get::<i64,_>("updated_at")?,"trashed_at":r.try_get::<Option<i64>,_>("trashed_at")?,"current_version_uid":r.try_get::<Option<String>,_>("current_version_uid")?,"original_file_name":r.try_get::<String,_>("original_file_name")?,"starred":starred,"permission":permission}),
    )
}
pub(super) async fn raw(tx: &mut Transaction<'_, Postgres>, uid: &str) -> Result<PgRow> {
    query(&format!("{ITEM_SQL} WHERE i.uid=$1"))
        .bind(uid)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Error::NotFound)
}
pub(super) async fn ancestors(tx: &mut Transaction<'_, Postgres>, uid: &str) -> Result<Vec<PgRow>> {
    let rows=query("WITH RECURSIVE chain AS (SELECT i.*,ARRAY[i.uid] AS path,1 AS depth FROM mx_workspace.drive_items i WHERE i.uid=$1 UNION ALL SELECT i.*,c.path||i.uid,c.depth+1 FROM mx_workspace.drive_items i JOIN chain c ON i.uid=c.parent_uid WHERE c.depth<=64 AND NOT i.uid=ANY(c.path)) SELECT * FROM chain ORDER BY depth")
  .bind(uid).fetch_all(&mut **tx).await?;
    if rows.is_empty()
        || rows.len() > 64
        || rows
            .last()
            .unwrap()
            .try_get::<Option<String>, _>("parent_uid")?
            .is_some()
    {
        return Err(Error::NotFound);
    }
    Ok(rows)
}
pub(super) async fn accessible(
    tx: &mut Transaction<'_, Postgres>,
    uid: &str,
    actor: &str,
    trash: bool,
) -> Result<Value> {
    let chain = ancestors(tx, uid).await?;
    let owner: String = chain[0].try_get("owner_uid")?;
    if chain.iter().any(|r| {
        r.try_get::<String, _>("owner_uid").ok().as_ref() != Some(&owner)
            || (r
                .try_get::<Option<i64>, _>("trashed_at")
                .ok()
                .flatten()
                .is_some()
                && !(trash && owner == actor))
    }) {
        return Err(Error::NotFound);
    }
    let ids = chain
        .iter()
        .map(|r| r.try_get::<String, _>("uid"))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let permission = if owner == actor {
        "owner".to_owned()
    } else {
        query("SELECT role FROM (SELECT role FROM mx_workspace.drive_grants WHERE item_uid=ANY($1) AND user_uid=$2 UNION ALL SELECT g.role FROM mx_workspace.drive_space_grants g JOIN mx_workspace.channels c ON c.uid=g.space_uid JOIN mx_workspace.channel_members m ON m.channel_uid=c.uid AND m.user_uid=$2 WHERE g.item_uid=ANY($1) AND c.kind<>'direct' AND c.archived_at IS NULL) grants ORDER BY role='editor' DESC LIMIT 1")
    .bind(&ids).bind(actor).fetch_optional(&mut **tx).await?.ok_or(Error::NotFound)?.try_get("role")?
    };
    let starred: bool = query(
        "SELECT EXISTS(SELECT FROM mx_workspace.drive_stars WHERE item_uid=$1 AND user_uid=$2)",
    )
    .bind(uid)
    .bind(actor)
    .fetch_one(&mut **tx)
    .await?
    .try_get(0)?;
    item(&raw(tx, uid).await?, &permission, starred)
}
pub(super) async fn owner(
    tx: &mut Transaction<'_, Postgres>,
    uid: &str,
    actor: &str,
    trash: bool,
) -> Result<Value> {
    let item = accessible(tx, uid, actor, trash).await?;
    if item["permission"] != "owner" {
        return Err(Error::Forbidden);
    }
    Ok(item)
}
pub(super) async fn parent(
    tx: &mut Transaction<'_, Postgres>,
    uid: Option<&str>,
    actor: &str,
    moving: Option<&str>,
) -> Result<()> {
    if let Some(uid) = uid {
        if owner(tx, uid, actor, false).await?["kind"] != "folder" {
            return Err(Error::Validation(
                "The destination must be a folder.".into(),
            ));
        }
        let chain = ancestors(tx, uid).await?;
        if chain.len() >= 63
            || chain
                .iter()
                .any(|r| r.try_get::<String, _>("uid").ok().as_deref() == moving)
        {
            return Err(Error::Conflict(
                "A folder cannot be moved into itself or its descendants.",
            ));
        }
    }
    Ok(())
}
pub(super) async fn unique(
    tx: &mut Transaction<'_, Postgres>,
    owner: &str,
    parent: Option<&str>,
    name: &str,
    except: &str,
) -> Result<()> {
    if query("SELECT uid FROM mx_workspace.drive_items WHERE owner_uid=$1 AND parent_uid IS NOT DISTINCT FROM $2 AND lower(name COLLATE \"C\")=lower($3 COLLATE \"C\") AND uid<>$4 AND trashed_at IS NULL")
  .bind(owner).bind(parent).bind(name).bind(except).fetch_optional(&mut **tx).await?.is_some() {return Err(Error::Conflict("An item with this name already exists in that folder. Rename it or upload a new version."))}
    Ok(())
}
pub(super) fn base(item: &Value, revision: i64) -> Result<()> {
    if item["revision"].as_i64() != Some(revision) {
        return Err(Error::Conflict(
            "This item changed elsewhere. Refresh before trying again.",
        ));
    }
    Ok(())
}
pub(super) async fn activity(
    tx: &mut Transaction<'_, Postgres>,
    uid: &str,
    actor: &str,
    action: &str,
    data: Value,
) -> Result<()> {
    query("INSERT INTO mx_workspace.drive_activity VALUES($1,$2,$3,$4,$5,$6)")
        .bind(Uuid::new_v4().to_string())
        .bind(uid)
        .bind(actor)
        .bind(action)
        .bind(now())
        .bind(Json(data))
        .execute(&mut **tx)
        .await?;
    Ok(())
}
impl Database {
    pub(crate) async fn drive_item(&self, claims: &Claims, uid: &str) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let result = accessible(&mut tx, uid, &claims.uid, false).await?;
        tx.commit().await?;
        Ok(result)
    }
    pub(crate) async fn drive_folder(
        &self,
        claims: &Claims,
        uid: &str,
        label: &str,
        destination: Option<&str>,
    ) -> Result<Value> {
        self.require_ready()?;
        Uuid::parse_str(uid)
            .map_err(|_| Error::Validation("operation_uid must be a UUID.".into()))?;
        let label = name(label)?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        lock_owner(&mut tx, &claims.uid).await?;
        if query("SELECT uid FROM mx_workspace.drive_tombstones WHERE uid=$1")
            .bind(uid)
            .fetch_optional(&mut *tx)
            .await?
            .is_some()
        {
            return Err(Error::Conflict(
                "This create operation was permanently removed.",
            ));
        }
        if let Ok(previous) = raw(&mut tx, uid).await {
            if previous.try_get::<String, _>("owner_uid")? != claims.uid
                || previous.try_get::<String, _>("kind")? != "folder"
                || previous.try_get::<String, _>("name")? != label
                || previous
                    .try_get::<Option<String>, _>("parent_uid")?
                    .as_deref()
                    != destination
            {
                return Err(Error::Conflict("This create identifier is already in use."));
            }
        } else {
            parent(&mut tx, destination, &claims.uid, None).await?;
            unique(&mut tx, &claims.uid, destination, &label, uid).await?;
            query("INSERT INTO mx_workspace.drive_items(uid,owner_uid,parent_uid,name,kind,created_at,updated_at) VALUES($1,$2,$3,$4,'folder',$5,$5)").bind(uid).bind(&claims.uid).bind(destination).bind(label).bind(now()).execute(&mut *tx).await?;
            activity(&mut tx, uid, &claims.uid, "folder.created", json!({})).await?;
        }
        let result = accessible(&mut tx, uid, &claims.uid, false).await?;
        tx.commit().await?;
        Ok(result)
    }
}
