use super::*;
fn office_format(name: &str) -> Option<bool> {
    let extension = name.rsplit_once('.')?.1.to_ascii_lowercase();
    match extension.as_str() {
        "doc" | "docx" | "odt" | "rtf" | "xls" | "xlsx" | "ods" => Some(true),
        "ppt" | "pptx" | "odp" => Some(false),
        _ => None,
    }
}
pub(super) async fn mutate(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    uid: &str,
    revision: i64,
    action: &str,
    label: Option<&str>,
    destination: Option<&str>,
) -> Result<Value> {
    let item = if action == "rename" {
        accessible(tx, uid, &claims.uid, false).await?
    } else {
        owner(tx, uid, &claims.uid, action == "restore").await?
    };
    base(&item, revision)?;
    if item["permission"] == "viewer" {
        return Err(Error::Forbidden);
    }
    match action {
        "rename" => {
            let label = name(label.unwrap_or(""))?;
            unique(
                tx,
                item["owner_uid"].as_str().ok_or(Error::Identity)?,
                item["parent_uid"].as_str(),
                &label,
                uid,
            )
            .await?;
            query("UPDATE mx_workspace.drive_items SET name=$2,revision=revision+1,updated_at=$3 WHERE uid=$1").bind(uid).bind(label).bind(now()).execute(&mut **tx).await?;
        }
        "move" => {
            parent(tx, destination, &claims.uid, Some(uid)).await?;
            unique(
                tx,
                &claims.uid,
                destination,
                item["name"].as_str().ok_or(Error::Identity)?,
                uid,
            )
            .await?;
            let height:i64=query("WITH RECURSIVE tree AS (SELECT uid,1 AS depth FROM mx_workspace.drive_items WHERE uid=$1 UNION ALL SELECT i.uid,t.depth+1 FROM mx_workspace.drive_items i JOIN tree t ON i.parent_uid=t.uid WHERE t.depth<=64) SELECT max(depth)::bigint FROM tree").bind(uid).fetch_one(&mut **tx).await?.try_get(0)?;
            let depth = if let Some(dest) = destination {
                ancestors(tx, dest).await?.len()
            } else {
                0
            };
            if height as usize + depth > 64 {
                return Err(Error::Conflict(
                    "The destination would exceed the folder depth limit.",
                ));
            }
            query("UPDATE mx_workspace.drive_items SET parent_uid=$2,revision=revision+1,updated_at=$3 WHERE uid=$1").bind(uid).bind(destination).bind(now()).execute(&mut **tx).await?;
        }
        "trash" => {
            query("UPDATE mx_workspace.drive_items SET trashed_at=$2,updated_at=$2,revision=revision+1 WHERE uid=$1").bind(uid).bind(now()).execute(&mut **tx).await?;
            query("WITH RECURSIVE children(uid) AS (SELECT $1::text UNION SELECT i.uid FROM mx_workspace.drive_items i JOIN children c ON i.parent_uid=c.uid) UPDATE mx_workspace.drive_links SET revoked_at=$2 WHERE item_uid IN (SELECT uid FROM children) AND revoked_at IS NULL").bind(uid).bind(now()).execute(&mut **tx).await?;
        }
        "restore" => {
            parent(tx, item["parent_uid"].as_str(), &claims.uid, None).await?;
            unique(
                tx,
                &claims.uid,
                item["parent_uid"].as_str(),
                item["name"].as_str().ok_or(Error::Identity)?,
                uid,
            )
            .await?;
            query("UPDATE mx_workspace.drive_items SET trashed_at=NULL,updated_at=$2,revision=revision+1 WHERE uid=$1").bind(uid).bind(now()).execute(&mut **tx).await?;
        }
        _ => return Err(Error::Validation("Unknown drive action.".into())),
    }
    activity(tx, uid, &claims.uid, &format!("item.{action}"), json!({})).await?;
    accessible(tx, uid, &claims.uid, action == "trash").await
}
impl Database {
    pub(crate) async fn change_drive_item(
        &self,
        claims: &Claims,
        uid: &str,
        revision: i64,
        action: &str,
        label: Option<&str>,
        destination: Option<&str>,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        let owner: String = raw(&mut tx, uid).await?.try_get("owner_uid")?;
        lock_owner(&mut tx, &owner).await?;
        let result = mutate(&mut tx, claims, uid, revision, action, label, destination).await?;
        tx.commit().await?;
        Ok(result)
    }
    pub(crate) async fn star_drive_item(
        &self,
        claims: &Claims,
        uid: &str,
        starred: bool,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        accessible(&mut tx, uid, &claims.uid, false).await?;
        if starred {
            query("INSERT INTO mx_workspace.drive_stars VALUES($1,$2) ON CONFLICT DO NOTHING")
                .bind(uid)
                .bind(&claims.uid)
                .execute(&mut *tx)
                .await?;
        } else {
            query("DELETE FROM mx_workspace.drive_stars WHERE item_uid=$1 AND user_uid=$2")
                .bind(uid)
                .bind(&claims.uid)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(json!({"ok":true}))
    }
    pub(crate) async fn drive_history(&self, claims: &Claims, uid: &str) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        accessible(&mut tx, uid, &claims.uid, false).await?;
        let versions=query("SELECT * FROM mx_workspace.drive_versions WHERE item_uid=$1 ORDER BY created_at DESC,uid LIMIT 100").bind(uid).fetch_all(&mut *tx).await?.iter().map(|r|->Result<Value>{Ok(json!({"uid":r.try_get::<String,_>("uid")?,"file_name":r.try_get::<String,_>("file_name")?,"mime_type":r.try_get::<String,_>("mime_type")?,"size":r.try_get::<i64,_>("total_bytes")?,"created_at":r.try_get::<i64,_>("created_at")?}))}).collect::<Result<Vec<_>>>()?;
        let activity=query("SELECT a.action,a.created_at,coalesce(u.name,'Deleted account') AS actor FROM mx_workspace.drive_activity a LEFT JOIN mx_workspace.users u ON u.uid=a.actor_uid WHERE a.item_uid=$1 ORDER BY a.created_at DESC,a.uid LIMIT 100").bind(uid).fetch_all(&mut *tx).await?.iter().map(|r|->Result<Value>{Ok(json!({"action":r.try_get::<String,_>("action")?,"created_at":r.try_get::<i64,_>("created_at")?,"actor":r.try_get::<String,_>("actor")?}))}).collect::<Result<Vec<_>>>()?;
        tx.commit().await?;
        Ok(json!({"versions":versions,"activity":activity}))
    }
    pub(crate) async fn drive_office(&self, claims: &Claims, uid: &str) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let item = accessible(&mut tx, uid, &claims.uid, false).await?;
        let editing = office_format(item["original_file_name"].as_str().unwrap_or(""));
        if item["kind"] != "file" || editing.is_none() {
            return Err(Error::Validation(
                "This file format is not supported by EMX Office.".into(),
            ));
        }
        let version: String = raw(&mut tx, uid).await?.try_get("current_version_uid")?;
        tx.commit().await?;
        Ok(
            json!({"item":item,"version_uid":version,"editing_supported":editing.ok_or(Error::Identity)?}),
        )
    }
    pub(crate) async fn purge_drive(&self, claims: &Claims, uid: Option<&str>) -> Result<i64> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        lock_owner(&mut tx, &claims.uid).await?;
        if let Some(uid) = uid {
            let item = owner(&mut tx, uid, &claims.uid, true).await?;
            if item["trashed_at"].is_null() {
                return Err(Error::Conflict(
                    "Move this item to Trash before permanently removing it.",
                ));
            }
        }
        let rows=query("WITH RECURSIVE removed(uid) AS (SELECT uid FROM mx_workspace.drive_items WHERE owner_uid=$1 AND trashed_at IS NOT NULL AND ($2::text IS NULL OR uid=$2) UNION SELECT i.uid FROM mx_workspace.drive_items i JOIN removed r ON i.parent_uid=r.uid) SELECT uid FROM removed ORDER BY uid").bind(&claims.uid).bind(uid).fetch_all(&mut *tx).await?;
        let ids = rows
            .iter()
            .map(|r| r.try_get::<String, _>("uid"))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        query("INSERT INTO mx_workspace.drive_tombstones SELECT uid,owner_uid,$2 FROM mx_workspace.drive_items WHERE uid=ANY($1) ON CONFLICT DO NOTHING").bind(&ids).bind(now()).execute(&mut *tx).await?;
        // Deleting every retained version explicitly relinquishes native ownership.
        // The native cleanup worker, not an untracked fire-and-forget delete, retires it.
        query("DELETE FROM mx_workspace.drive_items WHERE uid=ANY($1)")
            .bind(&ids)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(ids.len() as i64)
    }
}
#[cfg(test)]
mod tests {
    use super::office_format;
    #[test]
    fn office_formats_preserve_editable_and_view_only_boundaries() {
        assert_eq!(office_format("Budget.XLSX"), Some(true));
        assert_eq!(office_format("Letter.odt"), Some(true));
        assert_eq!(office_format("Presentation.PPTX"), Some(false));
        for name in ["macro.xlsm", "document.docx.exe", "extensionless"] {
            assert_eq!(office_format(name), None);
        }
    }
}
