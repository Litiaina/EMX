//! Field mutation transactions share the structural boundary with record saves.
use super::{
    Database, Error, Result,
    accounts::actor,
    configuration,
    modules::event,
    query,
    schema::{self, STRUCTURE_LOCK},
};
use crate::{
    api::{
        mx::{
            field_archive::{self, ArchiveBlocker, ArchiveCheck, Dependency},
            schema::{
                FieldDefinition, SystemFieldDefinition, UpdateFieldRequest,
                UpdateSystemFieldRequest, normalize_attachment_storage_name, normalize_type,
                validate_config, validate_field_type_change,
            },
        },
        workflows, workspace_views,
    },
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::Postgres;

pub(crate) enum FieldUpdate {
    Updated(FieldDefinition),
    ArchiveBlocked(ArchiveCheck),
}
async fn definition(
    tx: &mut Transaction<'_, Postgres>,
    uid: &str,
) -> Result<(String, String, FieldDefinition)> {
    let r=query("SELECT f.*,m.name AS module_name FROM mx_workspace.fields f JOIN mx_workspace.modules m ON m.uid=f.module_uid WHERE f.uid=$1")
        .bind(uid).fetch_optional(&mut **tx).await?.ok_or(Error::NotFound)?;
    Ok((
        r.try_get("module_uid")?,
        r.try_get("module_name")?,
        schema::field(r)?,
    ))
}
async fn archive_check(tx: &mut Transaction<'_, Postgres>, uid: &str) -> Result<ArchiveCheck> {
    let (module_uid, module_name, field) = definition(tx, uid).await?;
    let dependencies=query("SELECT f.*,m.name AS module_name FROM mx_workspace.fields f JOIN mx_workspace.modules m ON m.uid=f.module_uid WHERE f.active ORDER BY lower(m.name COLLATE \"C\"),lower(f.label COLLATE \"C\"),f.uid")
        .fetch_all(&mut **tx).await?.into_iter().map(|r|Ok(Dependency{uid:r.try_get("uid")?,module:r.try_get("module_uid")?,module_name:r.try_get("module_name")?,key:r.try_get("key")?,label:r.try_get("label")?,kind:r.try_get("field_type")?,config:r.try_get::<Json<Value>,_>("config")?.0})).collect::<Result<Vec<_>>>()?;
    let mut blockers = Vec::new();
    let layouts:i64=query("SELECT count(*) n FROM mx_workspace.storage_layouts WHERE prefix_field=$1 OR folder_fields @> jsonb_build_array($1::text)").bind(uid).fetch_one(&mut **tx).await?.try_get("n")?;
    if layouts > 0 {
        blockers.push(ArchiveBlocker{kind:"storage_layout".into(),module_uid:module_uid.clone(),module_name:module_name.clone(),field_uid:None,field_label:Some("Storage layout".into()),field_key:None,field_type:None,reason:format!("{} is used in this module's configured storage folders or filename prefix.",field.label),resolution:"Replace or remove this field from Storage layout before archiving it. Already frozen record paths are preserved.".into(),section:"storage".into(),count:Some(layouts)});
    }
    if field.field_type == "attachments" {
        let count:i64=query("SELECT count(*) n FROM mx_workspace.record_files WHERE field_uid=$1 AND deleted_at IS NULL").bind(uid).fetch_one(&mut **tx).await?.try_get("n")?;
        if count > 0 {
            blockers.push(ArchiveBlocker{kind:"stored_attachments".into(),module_uid:module_uid.clone(),module_name:module_name.clone(),field_uid:None,field_label:None,field_key:None,field_type:None,reason:format!("{count} current attachment(s) still use {} (including trashed records).",field.label),resolution:"Remove current attachments from these records before archiving. Retained history is preserved.".into(),section:"records".into(),count:Some(count)});
        }
    }
    for reason in workspace_views::layout_dependencies(
        &configuration::layout(tx, &module_uid).await?.layout,
        &field.key,
    ) {
        blockers.push(ArchiveBlocker{kind:"workspace".into(),module_uid:module_uid.clone(),module_name:module_name.clone(),field_uid:None,field_label:Some("Views & layout".into()),field_key:None,field_type:None,reason,resolution:"Open Views & layout in this module. Replace or remove the field from its views and record sections, then save.".into(),section:"views".into(),count:None});
    }
    let plans = query(
        "SELECT m.uid,m.name,v.value->>'name' AS view_name
         FROM mx_workspace.module_workspaces w JOIN mx_workspace.modules m ON m.uid=w.module_uid AND m.active
         CROSS JOIN LATERAL jsonb_array_elements(w.layout->'views') v
         WHERE v.value->'plan'->>'source_module_uid'=$1
           AND (v.value->'plan'->>'title_field'=$2 OR v.value->'plan'->>'relationship_field'=$2 OR v.value->'plan'->>'status_field'=$2
             OR v.value->'plan'->'search_fields' ? $2 OR v.value->'plan'->'detail_fields' ? $2)
         ORDER BY m.name COLLATE \"C\",m.uid,v.value->>'name'",
    )
    .bind(&module_uid).bind(&field.key).fetch_all(&mut **tx).await?;
    for plan in plans {
        let name: String = plan.try_get("view_name")?;
        blockers.push(ArchiveBlocker {
            kind: "workspace".into(),
            module_uid: plan.try_get("uid")?,
            module_name: plan.try_get("name")?,
            field_uid: None,
            field_label: Some(name.clone()),
            field_key: None,
            field_type: None,
            reason: format!("{} is used by the {} plan.", field.label, name),
            resolution:
                "Open Views & layout in the location module, replace this field, then save.".into(),
            section: "views".into(),
            count: None,
        });
    }
    for reason in workflows::definition_dependencies(
        &configuration::workflow(tx, &module_uid).await?.definition,
        &field.key,
    ) {
        blockers.push(ArchiveBlocker{kind:"workflow".into(),module_uid:module_uid.clone(),module_name:module_name.clone(),field_uid:None,field_label:Some("Process & actions".into()),field_key:None,field_type:None,reason,resolution:"Open Process & actions in this module. Remove or replace this requirement or queue title, then save the process. Disabling a process preserves its dependencies and history.".into(),section:"workflow".into(),count:None});
    }
    blockers.extend(field_archive::field_dependencies(
        &field,
        &module_uid,
        &dependencies,
    ));
    if field.field_type == "relationship" {
        let r=query("SELECT count(DISTINCT r.uid) FILTER(WHERE r.deleted_at IS NULL) AS active,count(DISTINCT r.uid) FILTER(WHERE r.deleted_at IS NOT NULL) AS trashed FROM mx_workspace.record_links l JOIN mx_workspace.records r ON r.uid=l.source_uid WHERE l.field_uid=$1").bind(uid).fetch_one(&mut **tx).await?;
        let active: i64 = r.try_get("active")?;
        let trashed: i64 = r.try_get("trashed")?;
        if active + trashed > 0 {
            blockers.push(ArchiveBlocker{kind:"stored_links".into(),module_uid:module_uid.clone(),module_name:module_name.clone(),field_uid:None,field_label:None,field_key:None,field_type:None,reason:format!("{active} active and {trashed} trashed record(s) still contain links in {}.",field.label),resolution:"Open this module's records and clear this relationship. Restore trashed records first if you need to remove their links. Archiving a dependent lookup does not clear stored links.".into(),section:"records".into(),count:Some(active+trashed)});
        }
    }
    Ok(ArchiveCheck {
        can_archive: field.active && blockers.is_empty(),
        field,
        module_uid,
        module_name,
        blockers,
    })
}
pub(super) fn stored_unique(f: &FieldDefinition, v: &Value) -> Result<Option<String>> {
    // Stored values remain valid historical values even after select options
    // change. Rebuilding an index does not reinterpret them as new form input.
    let invalid = || {
        Error::Validation(
            "Stored values need a validated datatype migration before uniqueness can be changed."
                .into(),
        )
    };
    Ok(match f.field_type.as_str() {
        "integer" => Some(v.as_i64().ok_or_else(invalid)?.to_string()),
        "decimal" => Some(format!(
            "{:.12}",
            v.as_f64().filter(|n| n.is_finite()).ok_or_else(invalid)?
        )),
        "boolean" => Some(
            if v.as_bool().ok_or_else(invalid)? {
                "1"
            } else {
                "0"
            }
            .into(),
        ),
        _ => {
            let text = v.as_str().ok_or_else(invalid)?.trim().to_ascii_lowercase();
            (!text.is_empty()).then_some(text)
        }
    })
}
async fn rebuild_unique(tx: &mut Transaction<'_, Postgres>, f: &FieldDefinition) -> Result<()> {
    query("DELETE FROM mx_workspace.unique_values WHERE field_uid=$1")
        .bind(&f.uid)
        .execute(&mut **tx)
        .await?;
    query("UPDATE mx_workspace.record_values SET normalized_unique=NULL WHERE field_uid=$1")
        .bind(&f.uid)
        .execute(&mut **tx)
        .await?;
    if !f.unique_value || f.field_type == "auto_number" {
        return Ok(());
    }
    let mut after = String::new();
    loop {
        let rows=query("SELECT record_uid,value FROM mx_workspace.record_values WHERE field_uid=$1 AND record_uid>$2 ORDER BY record_uid LIMIT 256")
            .bind(&f.uid).bind(&after).fetch_all(&mut **tx).await?;
        if rows.is_empty() {
            break;
        }
        for r in rows {
            let uid: String = r.try_get("record_uid")?;
            if let Some(normalized) = stored_unique(f, &r.try_get::<Json<Value>, _>("value")?.0)? {
                let inserted=query("INSERT INTO mx_workspace.unique_values(field_uid,normalized_value,record_uid) VALUES($1,$2,$3) ON CONFLICT(field_uid,normalized_value) DO NOTHING RETURNING record_uid")
                    .bind(&f.uid).bind(&normalized).bind(&uid).fetch_optional(&mut **tx).await?;
                if inserted.is_none() {
                    return Err(Error::Duplicate("Unique cannot be enabled because existing records contain duplicate values for this field.".into()));
                }
                query("UPDATE mx_workspace.record_values SET normalized_unique=$3 WHERE record_uid=$1 AND field_uid=$2").bind(&uid).bind(&f.uid).bind(normalized).execute(&mut **tx).await?;
            }
            after = uid;
        }
    }
    Ok(())
}
impl Database {
    pub(crate) async fn workspace_archive_check(
        &self,
        claims: &Claims,
        uid: &str,
    ) -> Result<ArchiveCheck> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await?;
        actor(&mut tx, claims, true).await?;
        let result = archive_check(&mut tx, uid).await?;
        tx.commit().await?;
        Ok(result)
    }
    pub(crate) async fn update_workspace_field(
        &self,
        claims: &Claims,
        uid: &str,
        request: UpdateFieldRequest,
    ) -> Result<FieldUpdate> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SELECT pg_advisory_xact_lock($1)")
            .bind(STRUCTURE_LOCK)
            .execute(&mut *tx)
            .await?;
        actor(&mut tx, claims, true).await?;
        let (module, _, existing) = definition(&mut tx, uid).await?;
        if request
            .base_field_type
            .as_deref()
            .is_some_and(|s| s != existing.field_type)
        {
            return Err(Error::Conflict(
                "This field's datatype changed while you were editing. No settings were saved. Reload the module settings before trying again.",
            ));
        }
        let kind = request
            .field_type
            .as_deref()
            .map(normalize_type)
            .transpose()
            .map_err(Error::Validation)?
            .unwrap_or_else(|| existing.field_type.clone());
        validate_field_type_change(&existing.field_type, &kind).map_err(Error::Validation)?;
        if request.active == Some(false) {
            let check = archive_check(&mut tx, uid).await?;
            if !check.blockers.is_empty() {
                return Ok(FieldUpdate::ArchiveBlocked(check));
            }
        }
        let label = request
            .label
            .as_deref()
            .map(str::trim)
            .unwrap_or(&existing.label)
            .to_owned();
        if label.is_empty() {
            return Err(Error::Validation("Field label cannot be empty.".into()));
        }
        let mut config = match request.config {
            Some(c) => validate_config(&kind, &c).map_err(Error::Validation)?,
            None => existing.config.clone(),
        };
        if kind == "relationship"
            && (config["target_module_uid"] != existing.config["target_module_uid"]
                || config["multiple"] != existing.config["multiple"])
        {
            let count: i64 =
                query("SELECT count(*) n FROM mx_workspace.record_values WHERE field_uid=$1")
                    .bind(uid)
                    .fetch_one(&mut *tx)
                    .await?
                    .try_get("n")?;
            if count > 0 {
                return Err(Error::Validation("Clear existing links before changing the target module or selection cardinality.".into()));
            }
        }
        if kind == "attachments" && config["storage_name"].as_str().is_none_or(str::is_empty) {
            config["storage_name"] = json!(
                existing.config["storage_name"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        let s = normalize_attachment_storage_name(&existing.label);
                        if s.is_empty() {
                            normalize_attachment_storage_name(&existing.key)
                        } else {
                            s
                        }
                    })
            );
        }
        let position = if request.active == Some(true)
            && !existing.active
            && request.position.is_none()
        {
            query("SELECT coalesce(max(position),-10)+10 p FROM (SELECT position FROM mx_workspace.fields WHERE active AND module_uid=$1 UNION ALL SELECT position FROM mx_workspace.system_fields) s").bind(&module).fetch_one(&mut *tx).await?.try_get("p")?
        } else {
            request.position.unwrap_or(existing.position).max(0)
        };
        let computed = matches!(kind.as_str(), "formula" | "lookup" | "rollup");
        let linked = matches!(kind.as_str(), "relationship" | "lookup" | "rollup");
        let was_profile_photo = existing.is_profile_photo();
        let next = FieldDefinition {
            uid: existing.uid,
            key: existing.key,
            label,
            field_type: kind.clone(),
            required: !computed
                && (request.required.unwrap_or(existing.required) || kind == "auto_number"),
            unique_value: !computed
                && !matches!(kind.as_str(), "attachments" | "relationship")
                && (request.unique_value.unwrap_or(existing.unique_value) || kind == "auto_number"),
            searchable: !linked && request.searchable.unwrap_or(existing.searchable),
            sortable: !linked
                && !matches!(kind.as_str(), "long_text" | "attachments")
                && request.sortable.unwrap_or(existing.sortable),
            table_visible: request.table_visible.unwrap_or(existing.table_visible),
            table_priority: request.table_priority.unwrap_or(existing.table_priority),
            position,
            active: request.active.unwrap_or(existing.active),
            config,
        };
        if next.is_profile_photo() && !was_profile_photo {
            let has_files: bool = query(
                "SELECT EXISTS(SELECT 1 FROM mx_workspace.record_files WHERE field_uid=$1 AND deleted_at IS NULL)"
            )
            .bind(uid)
            .fetch_one(&mut *tx)
            .await?
            .try_get(0)?;
            if has_files {
                return Err(Error::Validation(
                    "Create a new field for the profile photo. This field already contains attachments.".into(),
                ));
            }
        }
        let mut view = schema::catalog(&mut tx).await?;
        let local = &mut view.modules.get_mut(&module).ok_or(Error::NotFound)?.1;
        local.retain(|f| f.uid != uid);
        if next.active {
            local.push(next.clone());
        }
        schema::validate(&view, &module, &next)?;
        query("UPDATE mx_workspace.fields SET label=$2,field_type=$3,required=$4,unique_value=$5,searchable=$6,sortable=$7,table_visible=$8,table_priority=$9,position=$10,active=$11,config=$12 WHERE uid=$1")
            .bind(uid).bind(&next.label).bind(&kind).bind(next.required).bind(next.unique_value).bind(next.searchable).bind(next.sortable).bind(next.table_visible).bind(next.table_priority).bind(next.position).bind(next.active).bind(Json(&next.config)).execute(&mut *tx).await?;
        rebuild_unique(&mut tx, &next).await?;
        schema::validate_dependents(&mut tx, &module).await?;
        if next.active && matches!(kind.as_str(), "formula" | "select") {
            let fields = schema::fields(&mut tx, &module, false).await?;
            schema::recalculate(&mut tx, &module, &claims.uid, &fields).await?;
        }
        let revision = schema::bump(&mut tx).await?;
        event(&mut tx,claims,None,"schema.updated",json!({"module_uid":module,"field_uid":uid,"reason":"field.updated","revision":revision})).await?;
        tx.commit().await?;
        Ok(FieldUpdate::Updated(next))
    }
    pub(crate) async fn update_workspace_system_field(
        &self,
        claims: &Claims,
        key: &str,
        request: UpdateSystemFieldRequest,
    ) -> Result<SystemFieldDefinition> {
        self.require_ready()?;
        let key = key.trim().to_ascii_lowercase();
        if key != "attachments" {
            return Err(Error::NotFound);
        }
        let mut tx = self.pool.begin().await?;
        query("SELECT pg_advisory_xact_lock($1)")
            .bind(STRUCTURE_LOCK)
            .execute(&mut *tx)
            .await?;
        actor(&mut tx, claims, true).await?;
        let r=query("UPDATE mx_workspace.system_fields SET table_visible=coalesce($2,table_visible),table_priority=coalesce($3,table_priority),position=greatest(coalesce($4,position),0) WHERE key=$1 RETURNING *")
            .bind(&key).bind(request.table_visible).bind(request.table_priority).bind(request.position).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?;
        let field = SystemFieldDefinition {
            key: r.try_get("key")?,
            label: r.try_get("label")?,
            field_type: r.try_get("field_type")?,
            searchable: r.try_get("searchable")?,
            sortable: r.try_get("sortable")?,
            table_visible: r.try_get("table_visible")?,
            table_priority: r.try_get("table_priority")?,
            position: r.try_get("position")?,
        };
        let revision = schema::bump(&mut tx).await?;
        event(
            &mut tx,
            claims,
            None,
            "schema.updated",
            json!({"reason":"system_field.updated","field_key":key,"revision":revision}),
        )
        .await?;
        tx.commit().await?;
        Ok(field)
    }
}
