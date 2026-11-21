//! Atomic metadata copies/moves and version restores. Native immutable bytes
//! are shared by retained references; this path never downloads or rewrites them.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Deserialize, Serialize)]
pub(crate) struct Source {
    uid: String,
    base_revision: i64,
}
#[derive(Deserialize, Serialize)]
pub(crate) struct Transfer {
    operation_uid: String,
    action: String,
    parent_uid: Option<String>,
    items: Vec<Source>,
}
#[derive(Deserialize, Serialize)]
pub(crate) struct Restore {
    operation_uid: String,
    base_revision: i64,
    version_uid: String,
}
async fn receipt(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    operation: Uuid,
    fingerprint: &str,
) -> Result<Option<Value>> {
    let row = query("SELECT fingerprint,result FROM mx_workspace.drive_transfers WHERE actor_uid=$1 AND operation_uid=$2")
        .bind(actor).bind(operation).fetch_optional(&mut **tx).await?;
    row.map(|r| {
        if r.try_get::<String, _>("fingerprint")? != fingerprint {
            return Err(Error::Conflict(
                "This operation identifier was already used for different items.",
            ));
        }
        Ok(r.try_get::<Json<Value>, _>("result")?.0)
    })
    .transpose()
}
async fn save_receipt(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    operation: Uuid,
    fingerprint: &str,
    result: &Value,
) -> Result<()> {
    query("INSERT INTO mx_workspace.drive_transfers VALUES($1,$2,$3,$4)")
        .bind(actor)
        .bind(operation)
        .bind(fingerprint)
        .bind(Json(result))
        .execute(&mut **tx)
        .await?;
    Ok(())
}
fn operation(raw: &str) -> Result<Uuid> {
    Uuid::parse_str(raw).map_err(|_| Error::Validation("operation_uid must be a UUID.".into()))
}
async fn quota(tx: &mut Transaction<'_, Postgres>, owner: &str, extra: i64) -> Result<()> {
    let q = quotas::snapshot(tx, owner).await?;
    if q["used_bytes"]
        .as_i64()
        .ok_or(Error::Identity)?
        .saturating_add(q["reserved_bytes"].as_i64().ok_or(Error::Identity)?)
        .saturating_add(extra)
        > q["quota_bytes"].as_i64().ok_or(Error::Identity)?
    {
        return Err(Error::Quota);
    }
    Ok(())
}
async fn copy_name(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    parent: Option<&str>,
    original: &str,
) -> Result<String> {
    for index in 0..10000 {
        let candidate = if index == 0 {
            original.to_owned()
        } else {
            let (stem, extension) = original
                .rsplit_once('.')
                .filter(|(s, e)| !s.is_empty() && e.len() <= 20)
                .map(|(s, e)| (s, format!(".{e}")))
                .unwrap_or((original, String::new()));
            let suffix = if index == 1 {
                " (copy)".into()
            } else {
                format!(" (copy {index})")
            };
            let mut end = stem.len().min(240 - suffix.len() - extension.len());
            while !stem.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}{}{}", &stem[..end], suffix, extension)
        };
        let exists:bool=query("SELECT EXISTS(SELECT FROM mx_workspace.drive_items WHERE owner_uid=$1 AND parent_uid IS NOT DISTINCT FROM $2 AND lower(name COLLATE \"C\")=lower($3 COLLATE \"C\") AND trashed_at IS NULL)")
            .bind(actor).bind(parent).bind(&candidate).fetch_one(&mut **tx).await?.try_get(0)?;
        if !exists {
            return Ok(candidate);
        }
    }
    Err(Error::Conflict(
        "Too many copies with this name. Rename the original first.",
    ))
}
impl Database {
    pub(crate) async fn transfer_drive(&self, claims: &Claims, input: Transfer) -> Result<Value> {
        self.require_ready()?;
        let operation = operation(&input.operation_uid)?;
        if !matches!(input.action.as_str(), "copy" | "move")
            || input.items.is_empty()
            || input.items.len() > 100
        {
            return Err(Error::Validation(
                "Choose 1–100 items and a valid transfer operation.".into(),
            ));
        }
        let fingerprint = serde_json::to_string(&input).map_err(|_| Error::Identity)?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        // Every multi-owner operation takes the same sorted locks. One stable
        // actor key serializes receipt replay even after a source was deleted.
        query("SELECT pg_advisory_xact_lock(hashtextextended('origin-drive-transfer:'||$1,0))")
            .bind(&claims.uid)
            .execute(&mut *tx)
            .await?;
        if let Some(result) = receipt(&mut tx, &claims.uid, operation, &fingerprint).await? {
            tx.commit().await?;
            return Ok(result);
        }
        let mut owners = BTreeSet::from([claims.uid.clone()]);
        for source in &input.items {
            owners.insert(
                raw(&mut tx, &source.uid)
                    .await?
                    .try_get::<String, _>("owner_uid")?,
            );
        }
        for owner in owners {
            lock_owner(&mut tx, &owner).await?;
        }
        parent(&mut tx, input.parent_uid.as_deref(), &claims.uid, None).await?;
        let mut unique = HashSet::new();
        let mut sources = Vec::new();
        for source in &input.items {
            if !unique.insert(source.uid.clone()) {
                return Err(Error::Validation("An item was selected twice.".into()));
            }
            let item = if input.action == "move" {
                owner(&mut tx, &source.uid, &claims.uid, false).await?
            } else {
                accessible(&mut tx, &source.uid, &claims.uid, false).await?
            };
            base(&item, source.base_revision)?;
            parent(
                &mut tx,
                input.parent_uid.as_deref(),
                &claims.uid,
                Some(&source.uid),
            )
            .await?;
            sources.push(item);
        }
        let mut roots = Vec::new();
        for item in sources {
            let uid = item["uid"].as_str().ok_or(Error::Identity)?;
            if !ancestors(&mut tx, uid).await?.iter().skip(1).any(|r| {
                r.try_get::<String, _>("uid")
                    .ok()
                    .is_some_and(|u| unique.contains(&u))
            }) {
                roots.push(item);
            }
        }
        let mut result = Vec::new();
        if input.action == "move" {
            for item in roots {
                result.push(
                    mutations::mutate(
                        &mut tx,
                        claims,
                        item["uid"].as_str().ok_or(Error::Identity)?,
                        item["revision"].as_i64().ok_or(Error::Identity)?,
                        "move",
                        None,
                        input.parent_uid.as_deref(),
                    )
                    .await?,
                );
            }
        } else {
            // Capture all sources before inserting into a possible descendant.
            // This matches the existing 5,000-item, 64-level transfer bounds.
            let mut tree = Vec::new();
            for root in roots {
                let rows=query("WITH RECURSIVE tree AS (SELECT uid,1 AS depth FROM mx_workspace.drive_items WHERE uid=$1 UNION ALL SELECT i.uid,t.depth+1 FROM mx_workspace.drive_items i JOIN tree t ON i.parent_uid=t.uid WHERE i.trashed_at IS NULL AND t.depth<=64) SELECT uid,depth FROM tree ORDER BY depth,uid LIMIT 5001")
                    .bind(root["uid"].as_str().ok_or(Error::Identity)?).fetch_all(&mut *tx).await?;
                for row in rows {
                    if tree.len() >= 5000 {
                        return Err(Error::Validation(
                            "Copy up to 5,000 nested items at a time.".into(),
                        ));
                    }
                    let uid: String = row.try_get("uid")?;
                    tree.push((
                        accessible(&mut tx, &uid, &claims.uid, false).await?,
                        row.try_get::<i32, _>("depth")?,
                    ));
                }
            }
            let depth = if let Some(uid) = &input.parent_uid {
                ancestors(&mut tx, uid).await?.len()
            } else {
                0
            };
            if tree.iter().any(|(_, d)| *d as usize + depth > 64) {
                return Err(Error::Conflict(
                    "The destination would exceed the folder depth limit.",
                ));
            }
            let bytes = tree.iter().try_fold(0i64, |sum, (i, _)| {
                sum.checked_add(i["size"].as_i64().unwrap_or(0))
                    .ok_or(Error::Quota)
            })?;
            quota(&mut tx, &claims.uid, bytes).await?;
            let mut mapped = HashMap::new();
            for (item, depth) in tree {
                let source = item["uid"].as_str().ok_or(Error::Identity)?;
                let parent = if depth == 1 {
                    input.parent_uid.clone()
                } else {
                    Some(
                        mapped
                            .get(item["parent_uid"].as_str().ok_or(Error::Identity)?)
                            .cloned()
                            .ok_or(Error::Identity)?,
                    )
                };
                let uid = Uuid::new_v4().to_string();
                let version = (item["kind"] == "file").then(|| Uuid::new_v4().to_string());
                let label = copy_name(
                    &mut tx,
                    &claims.uid,
                    parent.as_deref(),
                    item["name"].as_str().ok_or(Error::Identity)?,
                )
                .await?;
                query("INSERT INTO mx_workspace.drive_items(uid,owner_uid,parent_uid,name,kind,current_version_uid,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7,$7)")
                    .bind(&uid).bind(&claims.uid).bind(parent).bind(label).bind(item["kind"].as_str().ok_or(Error::Identity)?).bind(&version).bind(now()).execute(&mut *tx).await?;
                if let Some(version) = version {
                    let inserted=query("INSERT INTO mx_workspace.drive_versions SELECT $1,$2,v.object_uid,v.file_name,v.mime_type,v.total_bytes,v.sha256,$3,$4 FROM mx_workspace.drive_versions v JOIN mx_workspace.drive_items i ON i.current_version_uid=v.uid JOIN mx_origin.objects o ON o.uid=v.object_uid WHERE i.uid=$5 AND o.state='ready'")
                        .bind(version).bind(&uid).bind(&claims.uid).bind(now()).bind(source).execute(&mut *tx).await?.rows_affected();
                    if inserted != 1 {
                        return Err(Error::Conflict("A source file has no committed version."));
                    }
                }
                activity(
                    &mut tx,
                    &uid,
                    &claims.uid,
                    "item.copied",
                    json!({"source_uid":source}),
                )
                .await?;
                mapped.insert(source.to_owned(), uid.clone());
                if depth == 1 {
                    result.push(accessible(&mut tx, &uid, &claims.uid, false).await?);
                }
            }
        }
        let result = json!({"items":result,"action":input.action});
        save_receipt(&mut tx, &claims.uid, operation, &fingerprint, &result).await?;
        tx.commit().await?;
        Ok(result)
    }
    pub(crate) async fn restore_drive_version(
        &self,
        claims: &Claims,
        uid: &str,
        input: Restore,
    ) -> Result<Value> {
        self.require_ready()?;
        let operation = operation(&input.operation_uid)?;
        let fingerprint = json!({"restore":uid,"payload":input}).to_string();
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        query("SELECT pg_advisory_xact_lock(hashtextextended('origin-drive-transfer:'||$1,0))")
            .bind(&claims.uid)
            .execute(&mut *tx)
            .await?;
        if let Some(result) = receipt(&mut tx, &claims.uid, operation, &fingerprint).await? {
            tx.commit().await?;
            return Ok(result);
        }
        let owner: String = raw(&mut tx, uid).await?.try_get("owner_uid")?;
        lock_owner(&mut tx, &owner).await?;
        let item = accessible(&mut tx, uid, &claims.uid, false).await?;
        base(&item, input.base_revision)?;
        if item["kind"] != "file" || item["permission"] == "viewer" {
            return Err(Error::Forbidden);
        }
        let size:i64=query("SELECT v.total_bytes FROM mx_workspace.drive_versions v JOIN mx_origin.objects o ON o.uid=v.object_uid WHERE v.uid=$1 AND v.item_uid=$2 AND o.state='ready'")
            .bind(&input.version_uid).bind(uid).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?.try_get(0)?;
        quota(&mut tx, &owner, size).await?;
        let version = Uuid::new_v4().to_string();
        query("INSERT INTO mx_workspace.drive_versions SELECT $1,item_uid,object_uid,file_name,mime_type,total_bytes,sha256,$2,$3 FROM mx_workspace.drive_versions WHERE uid=$4 AND item_uid=$5")
            .bind(&version).bind(&claims.uid).bind(now()).bind(&input.version_uid).bind(uid).execute(&mut *tx).await?;
        query("UPDATE mx_workspace.drive_items SET current_version_uid=$2,revision=revision+1,updated_at=$3 WHERE uid=$1")
            .bind(uid).bind(version).bind(now()).execute(&mut *tx).await?;
        activity(
            &mut tx,
            uid,
            &claims.uid,
            "file.version_restored",
            json!({}),
        )
        .await?;
        let result = accessible(&mut tx, uid, &claims.uid, false).await?;
        save_receipt(&mut tx, &claims.uid, operation, &fingerprint, &result).await?;
        tx.commit().await?;
        Ok(result)
    }
}
