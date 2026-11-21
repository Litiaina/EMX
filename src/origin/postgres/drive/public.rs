//! Existing bearer-link sharing, with current scope and revision checks.
use super::*;
use crate::origin::postgres::file_browser::PinnedFile;
use serde::Deserialize;
use sha2::{Digest, Sha256};
fn limit() -> usize {
    50
}
#[derive(Deserialize)]
pub(crate) struct Guest {
    item_uid: Option<String>,
    #[serde(default)]
    offset: usize,
    #[serde(default = "limit")]
    limit: usize,
}
fn enabled() -> Result<()> {
    if !crate::config::load_config::CONFIG.drive.public_links {
        return Err(Error::NotFound);
    }
    Ok(())
}
fn public_item(item: &Value) -> Value {
    json!({"uid":item["uid"],"name":item["name"],"kind":item["kind"],"mime_type":item["mime_type"],"size":item["size"],"revision":item["revision"]})
}
fn hash(token: &str) -> Result<String> {
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::NotFound);
    }
    Ok(crate::origin::storage::hex(&Sha256::digest(
        token.as_bytes(),
    )))
}
async fn root(tx: &mut Transaction<'_, Postgres>, token: &str) -> Result<String> {
    enabled()?;
    Ok(query("SELECT item_uid FROM mx_workspace.drive_links WHERE token_hash=$1 AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at>$2)")
        .bind(hash(token)?).bind(now()).fetch_optional(&mut **tx).await?.ok_or(Error::NotFound)?.try_get(0)?)
}
async fn selected(
    tx: &mut Transaction<'_, Postgres>,
    root: &str,
    target: Option<&str>,
) -> Result<Value> {
    let uid = target.unwrap_or(root);
    let chain = ancestors(tx, uid).await?;
    let owner: String = chain[0].try_get("owner_uid")?;
    if !chain
        .iter()
        .any(|r| r.try_get::<String, _>("uid").ok().as_deref() == Some(root))
        || chain.iter().any(|r| {
            r.try_get::<Option<i64>, _>("trashed_at")
                .ok()
                .flatten()
                .is_some()
                || r.try_get::<String, _>("owner_uid").ok().as_ref() != Some(&owner)
        })
    {
        return Err(Error::NotFound);
    }
    item(&raw(tx, uid).await?, "guest", false)
}
impl Database {
    pub(crate) async fn create_drive_link(
        &self,
        claims: &Claims,
        uid: &str,
        expires: Option<i64>,
    ) -> Result<Value> {
        self.require_ready()?;
        if !crate::config::load_config::CONFIG.drive.public_links {
            return Err(Error::Forbidden);
        }
        if expires.is_some_and(|v| v <= now()) {
            return Err(Error::Validation(
                "Link expiration must be in the future.".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        lock_owner(&mut tx, &claims.uid).await?;
        owner(&mut tx, uid, &claims.uid, false).await?;
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let id = Uuid::new_v4().to_string();
        query("INSERT INTO mx_workspace.drive_links VALUES($1,$2,$3,$4,NULL,$5)")
            .bind(&id)
            .bind(uid)
            .bind(hash(&token)?)
            .bind(expires)
            .bind(now())
            .execute(&mut *tx)
            .await?;
        activity(&mut tx, uid, &claims.uid, "public_link.created", json!({})).await?;
        tx.commit().await?;
        Ok(json!({"uid":id,"token":token,"expires_at":expires}))
    }
    pub(crate) async fn revoke_drive_link(
        &self,
        claims: &Claims,
        uid: &str,
        link: &str,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        lock_owner(&mut tx, &claims.uid).await?;
        owner(&mut tx, uid, &claims.uid, false).await?;
        query("UPDATE mx_workspace.drive_links SET revoked_at=$3 WHERE uid=$1 AND item_uid=$2")
            .bind(link)
            .bind(uid)
            .bind(now())
            .execute(&mut *tx)
            .await?;
        activity(&mut tx, uid, &claims.uid, "public_link.revoked", json!({})).await?;
        tx.commit().await?;
        Ok(json!({"ok":true}))
    }
    pub(crate) async fn guest_drive(
        &self,
        token: &str,
        q: Guest,
        neighbors: bool,
    ) -> Result<Value> {
        self.require_ready()?;
        enabled()?;
        if !(1..=100).contains(&q.limit) {
            return Err(Error::Validation(
                "Choose a page size from 1 to 100.".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let root_uid = root(&mut tx, token).await?;
        let root = selected(&mut tx, &root_uid, None).await?;
        let item = selected(&mut tx, &root_uid, q.item_uid.as_deref()).await?;
        let uid = item["uid"].as_str().ok_or(Error::Identity)?;
        if neighbors {
            if q.item_uid.is_none() || item["kind"] != "file" {
                return Err(Error::Validation("Select a file.".into()));
            }
            if root["kind"] == "file" {
                return Ok(json!({"previous":null,"next":null,"position":1,"total":1}));
            }
            let parent = item["parent_uid"].as_str();
            let label = item["name"].as_str().ok_or(Error::Identity)?;
            let mut adjacent = Vec::new();
            for (op, dir) in [("<", "DESC"), (">", "ASC")] {
                let row=query(&format!("SELECT uid FROM mx_workspace.drive_items WHERE parent_uid=$1 AND kind='file' AND trashed_at IS NULL AND (lower(name COLLATE \"C\"),uid) {op} (lower($2 COLLATE \"C\"),$3) ORDER BY lower(name COLLATE \"C\") {dir},uid {dir} LIMIT 1"))
                    .bind(parent).bind(label).bind(uid).fetch_optional(&mut *tx).await?;
                adjacent.push(if let Some(row) = row {
                    public_item(
                        &selected(&mut tx, &root_uid, Some(&row.try_get::<String, _>(0)?)).await?,
                    )
                } else {
                    Value::Null
                });
            }
            let counts=query("SELECT count(*) AS total,count(*) FILTER(WHERE (lower(name COLLATE \"C\"),uid)<(lower($2 COLLATE \"C\"),$3)) AS before FROM mx_workspace.drive_items WHERE parent_uid=$1 AND kind='file' AND trashed_at IS NULL")
                .bind(parent).bind(label).bind(uid).fetch_one(&mut *tx).await?;
            let result = json!({"previous":adjacent[0],"next":adjacent[1],"position":counts.try_get::<i64,_>("before")?+1,"total":counts.try_get::<i64,_>("total")?});
            tx.commit().await?;
            return Ok(result);
        }
        let (mut children, mut total, mut offset) = (Vec::new(), 0i64, 0usize);
        if item["kind"] == "folder" {
            total=query("SELECT count(*) FROM mx_workspace.drive_items WHERE parent_uid=$1 AND trashed_at IS NULL").bind(uid).fetch_one(&mut *tx).await?.try_get(0)?;
            offset = q
                .offset
                .min(total.saturating_sub(1).max(0) as usize / q.limit * q.limit);
            let ids=query("SELECT uid FROM mx_workspace.drive_items WHERE parent_uid=$1 AND trashed_at IS NULL ORDER BY kind DESC,lower(name COLLATE \"C\"),uid LIMIT $2 OFFSET $3")
                .bind(uid).bind(q.limit as i64).bind(offset as i64).fetch_all(&mut *tx).await?;
            for row in ids {
                children.push(public_item(
                    &selected(&mut tx, &root_uid, Some(&row.try_get::<String, _>(0)?)).await?,
                ));
            }
        }
        let mut breadcrumbs = Vec::new();
        for row in ancestors(&mut tx, uid).await? {
            let id: String = row.try_get("uid")?;
            breadcrumbs.push(public_item(&selected(&mut tx, &root_uid, Some(&id)).await?));
            if id == root_uid {
                break;
            }
        }
        breadcrumbs.reverse();
        let result = json!({"root":public_item(&root),"item":public_item(&item),"items":children,"breadcrumbs":breadcrumbs,"offset":offset,"limit":q.limit,"total":total,"has_more":offset+children.len()<total as usize});
        tx.commit().await?;
        Ok(result)
    }
    pub(crate) async fn pin_guest_drive(
        &self,
        token: &str,
        uid: &str,
        revision: Option<i64>,
    ) -> Result<PinnedFile> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let root_uid = root(&mut tx, token).await?;
        let owner: String = raw(&mut tx, &root_uid).await?.try_get("owner_uid")?;
        lock_owner(&mut tx, &owner).await?;
        // Re-read after the lock: concurrent revoke/trash must not grant a
        // later download based on a snapshot captured before waiting.
        let root_uid = root(&mut tx, token).await?;
        let item = selected(&mut tx, &root_uid, Some(uid)).await?;
        if item["revision"].as_i64() != revision {
            return Err(Error::Conflict(
                "This shared file changed. Refresh the link before opening it again.",
            ));
        }
        if item["kind"] != "file" {
            return Err(Error::Validation("Select a file.".into()));
        }
        let row=query("SELECT v.* FROM mx_workspace.drive_versions v JOIN mx_workspace.drive_items i ON i.current_version_uid=v.uid JOIN mx_origin.objects o ON o.uid=v.object_uid WHERE i.uid=$1 AND o.state='ready'")
            .bind(uid).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?;
        let file = reads::pin(&mut tx, item, row).await?;
        tx.commit().await?;
        Ok(file)
    }
}
