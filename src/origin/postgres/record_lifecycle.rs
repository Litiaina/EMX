//! Recoverable record lifecycle. File consumers remain gated independently;
//! trash never deletes an object or releases retained storage references.
use super::{
    Database, Error, Result,
    accounts::actor,
    modules::{can, event},
    query, records,
    schema::{self, STRUCTURE_LOCK},
};
use crate::{
    api::mx::{form_rules, privacy, relationships, schema::FieldDefinition},
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::{PgRow, Postgres};
use std::collections::BTreeMap;

async fn structure(tx: &mut Transaction<'_, Postgres>) -> Result<()> {
    query("SELECT pg_advisory_xact_lock_shared($1)")
        .bind(STRUCTURE_LOCK)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
async fn lifecycle_revision(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    uid: &str,
) -> Result<i64> {
    let revision:i64=query("UPDATE mx_workspace.records SET revision=revision+1,updated_at=$2 WHERE uid=$1 RETURNING revision").bind(uid).bind(chrono::Utc::now().timestamp_millis()).fetch_one(&mut **tx).await?.try_get("revision")?;
    // Tombstones include empty/archived cells, not only values that exist now.
    query("INSERT INTO mx_workspace.record_field_revisions(record_uid,field_uid,revision,updated_by) SELECT $1,uid,$3,$4 FROM mx_workspace.fields WHERE module_uid=$2 ON CONFLICT(record_uid,field_uid) DO UPDATE SET revision=excluded.revision,updated_by=excluded.updated_by")
        .bind(uid).bind(module).bind(revision).bind(&claims.uid).execute(&mut **tx).await?;
    query("UPDATE mx_workspace.record_values SET revision=$2,updated_by=$3 WHERE record_uid=$1")
        .bind(uid)
        .bind(revision)
        .bind(&claims.uid)
        .execute(&mut **tx)
        .await?;
    Ok(revision)
}
async fn boundary(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    uid: &str,
    kind: &str,
    history: &str,
) -> Result<()> {
    lifecycle_revision(tx, claims, module, uid).await?;
    records::version(tx, uid, claims, history).await?;
    event(
        tx,
        claims,
        None,
        kind,
        json!({"module_uid":module,"record_uid":uid,"recoverable":true}),
    )
    .await
}
async fn locked_visible(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    uid: &str,
    capability: &str,
) -> Result<String> {
    actor(tx, claims, false).await?;
    if !can(tx, claims, module, capability).await? {
        return Err(Error::Forbidden);
    }
    let creator = records::visible(tx, claims, module, uid, false).await?.0;
    // Stronger than ordinary value edits: blocks new target-selection pins.
    query("SELECT uid FROM mx_workspace.records WHERE uid=$1 AND module_uid=$2 AND deleted_at IS NULL FOR UPDATE").bind(uid).bind(module).fetch_optional(&mut **tx).await?.ok_or(Error::NotFound)?;
    // Recheck after waiting. Creator ownership is immutable, but deletion is not.
    records::visible(tx, claims, module, uid, false).await?;
    Ok(creator)
}
async fn restore_links(tx: &mut Transaction<'_, Postgres>, uid: &str) -> Result<()> {
    let rows=query("SELECT DISTINCT target_uid FROM mx_workspace.record_links WHERE source_uid=$1 ORDER BY target_uid").bind(uid).fetch_all(&mut **tx).await?;
    for r in rows {
        let target: String = r.try_get("target_uid")?;
        if target == uid {
            continue;
        }
        if query("SELECT uid FROM mx_workspace.records WHERE uid=$1 AND deleted_at IS NULL FOR KEY SHARE").bind(target).fetch_optional(&mut **tx).await?.is_none(){return Err(Error::Conflict("Restore the linked records before restoring this record."));}
    }
    Ok(())
}
fn field_rows(
    fields: &[FieldDefinition],
    values: &BTreeMap<String, Value>,
) -> (Vec<Value>, Vec<Value>) {
    let mut entries = Vec::new();
    let mut summaries = Vec::new();
    for f in fields.iter().filter(|f| f.field_type != "attachments") {
        let value = values.get(&f.key).cloned().unwrap_or(Value::Null);
        let display = crate::api::lifecycle::trash_field_display_value(
            &f.field_type,
            &f.config.to_string(),
            &value,
        );
        if !display.trim().is_empty() {
            summaries.push((f, display.clone()));
        }
        entries.push(json!({"uid":f.uid,"key":f.key,"label":f.label,"field_type":f.field_type,"value":value,"display_value":display,"active":f.active}));
    }
    summaries.sort_by(|(a, _), (b, _)| {
        b.active
            .cmp(&a.active)
            .then_with(|| b.table_visible.cmp(&a.table_visible))
            .then_with(|| b.table_priority.cmp(&a.table_priority))
            .then_with(|| a.position.cmp(&b.position))
    });
    let summaries=summaries.into_iter().take(3).map(|(f,s)|json!({"label":f.label,"value":crate::api::lifecycle::truncate_summary_value(&s)})).collect();
    (entries, summaries)
}
async fn trash_item(tx: &mut Transaction<'_, Postgres>, r: PgRow, detail: bool) -> Result<Value> {
    let uid: String = r.try_get("uid")?;
    let module: String = r.try_get("module_uid")?;
    let (entries, summaries) = field_rows(
        &schema::fields(tx, &module, true).await?,
        &records::values(tx, &uid).await?,
    );
    let attachments = super::files::snapshot(tx, &uid).await?;
    let mut value = json!({"uid":uid,"module_uid":module,"module_name":r.try_get::<String,_>("name")?,"singular_name":r.try_get::<String,_>("singular_name")?,"deleted_at":r.try_get::<i64,_>("deleted_at")?,"deleted_by_name":r.try_get::<String,_>("deleted_by_name")?,"attachment_count":attachments.len(),"summary_fields":summaries});
    if detail {
        value["version_count"] = json!(
            query("SELECT count(*) n FROM mx_workspace.record_versions WHERE record_uid=$1")
                .bind(&uid)
                .fetch_one(&mut **tx)
                .await?
                .try_get::<i64, _>("n")?
        );
        value["fields"] = json!(entries);
        value["attachments"] = json!(attachments);
    }
    Ok(value)
}
impl Database {
    pub(crate) async fn trash_workspace_record(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
    ) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        structure(&mut tx).await?;
        locked_visible(&mut tx, claims, module, uid, "delete").await?;
        let incoming:bool=query("SELECT EXISTS(SELECT 1 FROM mx_workspace.record_links l JOIN mx_workspace.records r ON r.uid=l.source_uid WHERE l.target_uid=$1 AND r.deleted_at IS NULL AND r.uid<>$1) present").bind(uid).fetch_one(&mut *tx).await?.try_get("present")?;
        if incoming {
            return Err(Error::Conflict(
                "Remove active record relationships before deleting this record.",
            ));
        }
        query("UPDATE mx_workspace.records SET deleted_at=$2,deleted_by=$3 WHERE uid=$1")
            .bind(uid)
            .bind(chrono::Utc::now().timestamp_millis())
            .bind(&claims.uid)
            .execute(&mut *tx)
            .await?;
        boundary(&mut tx, claims, module, uid, "record.deleted", "deleted").await?;
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn restore_workspace_trash(
        &self,
        claims: &Claims,
        uid: &str,
    ) -> Result<String> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        structure(&mut tx).await?;
        actor(&mut tx, claims, true).await?;
        let r=query("SELECT module_uid FROM mx_workspace.records WHERE uid=$1 AND deleted_at IS NOT NULL FOR UPDATE").bind(uid).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?;
        let module: String = r.try_get("module_uid")?;
        restore_links(&mut tx, uid).await?;
        query("UPDATE mx_workspace.records SET deleted_at=NULL,deleted_by=NULL WHERE uid=$1")
            .bind(uid)
            .execute(&mut *tx)
            .await?;
        boundary(&mut tx, claims, &module, uid, "record.restored", "restored").await?;
        tx.commit().await?;
        Ok(module)
    }
    pub(crate) async fn workspace_trash(
        &self,
        claims: &Claims,
        uid: Option<&str>,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await?;
        actor(&mut tx, claims, true).await?;
        let rows=query("SELECT r.uid,r.module_uid,r.deleted_at,m.name,m.singular_name,coalesce(u.name,r.deleted_by,'Unknown') AS deleted_by_name FROM mx_workspace.records r JOIN mx_workspace.modules m ON m.uid=r.module_uid LEFT JOIN mx_workspace.users u ON u.uid=r.deleted_by WHERE r.deleted_at IS NOT NULL AND ($1::text IS NULL OR r.uid=$1) ORDER BY r.deleted_at DESC,r.uid LIMIT 500").bind(uid).fetch_all(&mut *tx).await?;
        let mut items = Vec::new();
        for r in rows {
            items.push(trash_item(&mut tx, r, uid.is_some()).await?);
        }
        let result = if uid.is_some() {
            json!({"record":items.pop().ok_or(Error::NotFound)?})
        } else {
            json!({"records":items})
        };
        tx.commit().await?;
        Ok(result)
    }
    pub(crate) async fn restore_workspace_version(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
        version: &str,
    ) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        structure(&mut tx).await?;
        let creator = locked_visible(&mut tx, claims, module, uid, "update").await?;
        let snapshot = query(
            "SELECT snapshot FROM mx_workspace.record_versions WHERE uid=$1 AND record_uid=$2",
        )
        .bind(version)
        .bind(uid)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::NotFound)?
        .try_get::<Json<Value>, _>("snapshot")?
        .0;
        if snapshot["attachments"].as_array().is_none() {
            return Err(Error::Identity);
        }
        let fields = schema::fields(&mut tx, module, true).await?;
        let active: Vec<_> = fields.iter().filter(|f| f.active).cloned().collect();
        if !privacy::restricted(&fields, creator == claims.uid, claims.access_level).is_empty() {
            return Err(Error::Forbidden);
        }
        let saved: BTreeMap<String, Value> = serde_json::from_value(snapshot["values"].clone())
            .map_err(|_| Error::Configuration("stored record snapshot is invalid"))?;
        let active_values: BTreeMap<String, Value> = active
            .iter()
            .map(|f| {
                (
                    f.key.clone(),
                    saved.get(&f.key).cloned().unwrap_or(Value::Null),
                )
            })
            .collect();
        let mut selected = active_values.clone();
        records::linked_changes(&mut tx, claims, &active, &mut selected).await?;
        if form_rules::configured(&active) {
            form_rules::prepare(&active, &active_values, &active_values, true).map_err(|s| {
                Error::ConflictDetail(format!("Version does not satisfy current form rules: {s}"))
            })?;
        }
        query("DELETE FROM mx_workspace.unique_values WHERE record_uid=$1")
            .bind(uid)
            .execute(&mut *tx)
            .await?;
        query("DELETE FROM mx_workspace.record_links WHERE source_uid=$1")
            .bind(uid)
            .execute(&mut *tx)
            .await?;
        query("DELETE FROM mx_workspace.record_values WHERE record_uid=$1")
            .bind(uid)
            .execute(&mut *tx)
            .await?;
        let revision = lifecycle_revision(&mut tx, claims, module, uid).await?;
        for f in &fields {
            if f.field_type == "relationship" && !f.active {
                continue;
            }
            let Some(value) = saved.get(&f.key).filter(|v| !v.is_null()) else {
                continue;
            };
            let normalized = if f.unique_value && f.field_type != "auto_number" {
                super::field_changes::stored_unique(f, value)?
            } else {
                None
            };
            if let Some(normalized) = &normalized {
                if query("INSERT INTO mx_workspace.unique_values(field_uid,normalized_value,record_uid) VALUES($1,$2,$3) ON CONFLICT(field_uid,normalized_value) DO NOTHING RETURNING record_uid").bind(&f.uid).bind(normalized).bind(uid).fetch_optional(&mut *tx).await?.is_none(){return Err(Error::Duplicate(format!("{} must be unique. This version conflicts with an existing value; nothing was restored.",f.label)));}
            }
            query("INSERT INTO mx_workspace.record_values(record_uid,field_uid,module_uid,value,normalized_unique,revision,updated_by) VALUES($1,$2,$3,$4,$5,$6,$7)")
                .bind(uid).bind(&f.uid).bind(module).bind(Json(value)).bind(normalized).bind(revision).bind(&claims.uid).execute(&mut *tx).await?;
            if f.field_type == "relationship" {
                for target in relationships::ids(value) {
                    query("INSERT INTO mx_workspace.record_links(source_uid,field_uid,target_uid) VALUES($1,$2,$3)").bind(uid).bind(&f.uid).bind(target).execute(&mut *tx).await?;
                }
            }
        }
        super::files::restore_version_files(
            &mut tx,
            uid,
            version,
            snapshot["attachments"].as_array().unwrap().len(),
        )
        .await?;
        records::version(&mut tx, uid, claims, "version_restored").await?;
        event(
            &mut tx,
            claims,
            None,
            "record.updated",
            json!({"module_uid":module,"record_uid":uid,"version_restored":true}),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
