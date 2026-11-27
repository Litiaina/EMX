//! Native schema transactions. Structural changes take an advisory lock shared
//! with record mutations, never a global queue for normal record writes.
use super::{
    Database, Error, Result,
    accounts::{actor, read_actor},
    modules::{can, event},
    query,
};
use crate::{
    api::mx::{
        calculated, form_rules,
        relationships::{self, FieldSchema},
        schema::{
            CreateFieldRequest, FieldDefinition, SchemaResponse, SystemFieldDefinition,
            UpdateSchemaOrderRequest, normalize_attachment_storage_name, normalize_key,
            normalize_type, validate_config, validate_formula_catalog,
        },
    },
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::{PgRow, Postgres};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(super) const STRUCTURE_LOCK: i64 = 72020353187004;
pub(crate) enum CreateField {
    Created(FieldDefinition),
    KeyConflict {
        field: FieldDefinition,
        module_name: String,
        module_uid: String,
        suggested_key: String,
    },
}
pub(super) fn field(row: PgRow) -> Result<FieldDefinition> {
    Ok(FieldDefinition {
        uid: row.try_get("uid")?,
        key: row.try_get("key")?,
        label: row.try_get("label")?,
        field_type: row.try_get("field_type")?,
        required: row.try_get("required")?,
        unique_value: row.try_get("unique_value")?,
        searchable: row.try_get("searchable")?,
        sortable: row.try_get("sortable")?,
        table_visible: row.try_get("table_visible")?,
        table_priority: row.try_get("table_priority")?,
        position: row.try_get("position")?,
        active: row.try_get("active")?,
        config: row.try_get::<Json<Value>, _>("config")?.0,
    })
}
fn system_field(r: PgRow) -> Result<SystemFieldDefinition> {
    Ok(SystemFieldDefinition {
        key: r.try_get("key")?,
        label: r.try_get("label")?,
        field_type: r.try_get("field_type")?,
        searchable: r.try_get("searchable")?,
        sortable: r.try_get("sortable")?,
        table_visible: r.try_get("table_visible")?,
        table_priority: r.try_get("table_priority")?,
        position: r.try_get("position")?,
    })
}
pub(super) async fn fields(
    tx: &mut Transaction<'_, Postgres>,
    module: &str,
    archived: bool,
) -> Result<Vec<FieldDefinition>> {
    query("SELECT * FROM mx_workspace.fields WHERE module_uid=$1 AND ($2 OR active) ORDER BY position,key,uid")
        .bind(module).bind(archived).fetch_all(&mut **tx).await?.into_iter().map(field).collect()
}
pub(super) struct Catalog {
    pub modules: BTreeMap<String, (bool, Vec<FieldDefinition>)>,
}
impl FieldSchema for Catalog {
    type Error = String;
    fn active(&self, module: &str) -> std::result::Result<bool, String> {
        Ok(self.modules.get(module).is_some_and(|m| m.0))
    }
    fn fields(&self, module: &str) -> std::result::Result<Vec<FieldDefinition>, String> {
        Ok(self
            .modules
            .get(module)
            .map(|m| m.1.clone())
            .unwrap_or_default())
    }
}
pub(super) async fn catalog(tx: &mut Transaction<'_, Postgres>) -> Result<Catalog> {
    let mut modules = BTreeMap::new();
    for row in query("SELECT uid,active FROM mx_workspace.modules ORDER BY uid")
        .fetch_all(&mut **tx)
        .await?
    {
        modules.insert(
            row.try_get::<String, _>("uid")?,
            (row.try_get("active")?, Vec::new()),
        );
    }
    for row in
        query("SELECT * FROM mx_workspace.fields WHERE active ORDER BY module_uid,position,key,uid")
            .fetch_all(&mut **tx)
            .await?
    {
        let module: String = row.try_get("module_uid")?;
        if let Some(m) = modules.get_mut(&module) {
            m.1.push(field(row)?);
        }
    }
    Ok(Catalog { modules })
}
pub(super) fn validate(catalog: &Catalog, module: &str, candidate: &FieldDefinition) -> Result<()> {
    let local = catalog.fields(module).map_err(Error::Validation)?;
    if candidate.active
        && candidate.is_profile_photo()
        && local
            .iter()
            .any(|field| field.uid != candidate.uid && field.is_profile_photo())
    {
        return Err(Error::Validation(
            "This module already has a profile photo field.".into(),
        ));
    }
    relationships::validate_catalog(
        catalog,
        module,
        &candidate.key,
        &candidate.field_type,
        &candidate.config,
    )
    .map_err(|e| Error::Validation(e.trim_start_matches("MX_CONFIG:").into()))?;
    if candidate.field_type == "formula" {
        validate_formula_catalog(&local, &candidate.key, &candidate.config)
            .map_err(Error::Validation)?;
    }
    form_rules::validate_fields(&local).map_err(Error::Validation)?;
    calculated::order(&local).map_err(Error::Validation)?;
    Ok(())
}
pub(super) async fn bump(tx: &mut Transaction<'_, Postgres>) -> Result<i64> {
    Ok(query("UPDATE mx_workspace.schema_meta SET revision=revision+1 WHERE singleton RETURNING revision")
        .fetch_one(&mut **tx).await?.try_get("revision")?)
}
/// Recompute existing saved formula cells in bounded pages under the structural
/// lock. Changes advance record/cell revisions in the SAME transaction.
pub(super) async fn recalculate(
    tx: &mut Transaction<'_, Postgres>,
    module: &str,
    actor: &str,
    definitions: &[FieldDefinition],
) -> Result<()> {
    if !definitions.iter().any(|f| f.field_type == "formula") {
        return Ok(());
    }
    let mut after = String::new();
    loop {
        let rows=query("SELECT uid,revision FROM mx_workspace.records WHERE module_uid=$1 AND deleted_at IS NULL AND uid>$2 ORDER BY uid LIMIT 256 FOR UPDATE")
            .bind(module).bind(&after).fetch_all(&mut **tx).await?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            let uid: String = row.try_get("uid")?;
            let revision: i64 = row.try_get("revision")?;
            let stored=query("SELECT f.key,v.value FROM mx_workspace.record_values v JOIN mx_workspace.fields f ON f.uid=v.field_uid WHERE v.record_uid=$1")
                .bind(&uid).fetch_all(&mut **tx).await?;
            let mut values = BTreeMap::new();
            for r in stored {
                values.insert(
                    r.try_get::<String, _>("key")?,
                    r.try_get::<Json<Value>, _>("value")?.0,
                );
            }
            let previous = values.clone();
            calculated::evaluate(definitions, &mut values, false).map_err(Error::Validation)?;
            let changed: Vec<_> = definitions
                .iter()
                .filter(|f| f.field_type == "formula" && previous.get(&f.key) != values.get(&f.key))
                .collect();
            if !changed.is_empty() {
                let next = revision
                    .checked_add(1)
                    .ok_or(Error::Configuration("record revision exhausted"))?;
                query("UPDATE mx_workspace.records SET revision=$2,updated_at=$3 WHERE uid=$1")
                    .bind(&uid)
                    .bind(next)
                    .bind(chrono::Utc::now().timestamp_millis())
                    .execute(&mut **tx)
                    .await?;
                for f in changed {
                    query("INSERT INTO mx_workspace.record_field_revisions(record_uid,field_uid,revision,updated_by) VALUES($1,$2,$3,$4) ON CONFLICT(record_uid,field_uid) DO UPDATE SET revision=excluded.revision,updated_by=excluded.updated_by")
                        .bind(&uid).bind(&f.uid).bind(next).bind(actor).execute(&mut **tx).await?;
                    match values.get(&f.key).filter(|v| !v.is_null()) {
                        Some(value) => {
                            query("INSERT INTO mx_workspace.record_values(record_uid,field_uid,module_uid,value,revision,updated_by) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(record_uid,field_uid) DO UPDATE SET value=excluded.value,revision=excluded.revision,updated_by=excluded.updated_by")
                            .bind(&uid).bind(&f.uid).bind(module).bind(Json(value)).bind(next).bind(actor).execute(&mut **tx).await?;
                        }
                        None => {
                            query("DELETE FROM mx_workspace.record_values WHERE record_uid=$1 AND field_uid=$2").bind(&uid).bind(&f.uid).execute(&mut **tx).await?;
                        }
                    }
                }
            }
            after = uid;
        }
    }
    Ok(())
}
/// A source change cannot silently strand a relationship/aggregate in another
/// active module. Validate against the transaction's post-change catalogue.
pub(super) async fn validate_dependents(
    tx: &mut Transaction<'_, Postgres>,
    changed: &str,
) -> Result<()> {
    let view = catalog(tx).await?;
    for (module, (active, fields)) in &view.modules {
        if module == changed {
            super::configuration::process_fields(tx, module, fields).await?;
        }
        if !active {
            continue;
        }
        for f in fields
            .iter()
            .filter(|f| matches!(f.field_type.as_str(), "relationship" | "lookup" | "rollup"))
        {
            if module == changed
                || f.config["source_module_uid"] == changed
                || f.config["target_module_uid"] == changed
            {
                relationships::validate_catalog(&view, module, &f.key, &f.field_type, &f.config)
                    .map_err(|s| {
                        Error::Validation(format!(
                            "{}: reconfigure this dependency before changing its source. {}",
                            f.label,
                            s.trim_start_matches("MX_CONFIG:")
                        ))
                    })?;
            }
        }
    }
    Ok(())
}
impl Database {
    pub(crate) async fn workspace_schema(
        &self,
        claims: &Claims,
        module: &str,
        archived: bool,
    ) -> Result<SchemaResponse> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let exists: bool =
            query("SELECT EXISTS(SELECT 1 FROM mx_workspace.modules WHERE uid=$1) AS present")
                .bind(module)
                .fetch_one(&mut *tx)
                .await?
                .try_get("present")?;
        if !exists {
            return Err(Error::NotFound);
        }
        if claims.access_level != 0 && !can(&mut tx, claims, module, "read").await? {
            return Err(Error::Forbidden);
        }
        let revision: i64 = query("SELECT revision FROM mx_workspace.schema_meta WHERE singleton")
            .fetch_one(&mut *tx)
            .await?
            .try_get("revision")?;
        let mut fields = fields(&mut tx, module, archived && claims.access_level == 0).await?;
        let live: BTreeSet<_> = fields
            .iter()
            .filter(|f| calculated::live(f, &fields))
            .map(|f| f.uid.clone())
            .collect();
        for f in &mut fields {
            if live.contains(&f.uid) {
                f.searchable = false;
                f.sortable = false;
            }
        }
        let system_fields = query("SELECT * FROM mx_workspace.system_fields ORDER BY position,key")
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .map(system_field)
            .collect::<Result<Vec<_>>>()?;
        tx.commit().await?;
        Ok(SchemaResponse {
            revision: revision as u64,
            fields,
            system_fields,
        })
    }
    pub(crate) async fn create_workspace_field(
        &self,
        claims: &Claims,
        module: &str,
        request: CreateFieldRequest,
    ) -> Result<CreateField> {
        self.require_ready()?;
        let key = normalize_key(&request.key).map_err(Error::Validation)?;
        let label = request.label.trim().to_owned();
        if label.is_empty() {
            return Err(Error::Validation("Field label is required.".into()));
        }
        let kind = normalize_type(&request.field_type).map_err(Error::Validation)?;
        let mut config = validate_config(&kind, &request.config).map_err(Error::Validation)?;
        if kind == "attachments" && config["storage_name"].as_str().is_none_or(str::is_empty) {
            let name = normalize_attachment_storage_name(&label);
            config["storage_name"] = json!(if name.is_empty() {
                normalize_attachment_storage_name(&key)
            } else {
                name
            });
        }
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, true).await?;
        query("SELECT pg_advisory_xact_lock($1)")
            .bind(STRUCTURE_LOCK)
            .execute(&mut *tx)
            .await?;
        let module_name = query("SELECT name FROM mx_workspace.modules WHERE uid=$1")
            .bind(module)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Error::NotFound)?
            .try_get::<String, _>("name")?;
        if let Some(existing) =
            query("SELECT * FROM mx_workspace.fields WHERE module_uid=$1 AND key=$2")
                .bind(module)
                .bind(&key)
                .fetch_optional(&mut *tx)
                .await?
        {
            let mut index = 2;
            let suggested_key = loop {
                let suffix = format!("_{index}");
                let suggestion = format!("{}{}", &key[..key.len().min(64 - suffix.len())], suffix);
                if !query("SELECT EXISTS(SELECT 1 FROM mx_workspace.fields WHERE module_uid=$1 AND key=$2) AS present").bind(module).bind(&suggestion).fetch_one(&mut *tx).await?.try_get::<bool,_>("present")?{break suggestion;}
                index += 1;
            };
            return Ok(CreateField::KeyConflict {
                field: field(existing)?,
                module_name,
                module_uid: module.into(),
                suggested_key,
            });
        }
        let position=match request.position{Some(p)=>p.max(0),None=>query("SELECT coalesce(max(position),-10)+10 AS position FROM (SELECT position FROM mx_workspace.fields WHERE active AND module_uid=$1 UNION ALL SELECT position FROM mx_workspace.system_fields) positions").bind(module).fetch_one(&mut *tx).await?.try_get("position")?};
        let computed = matches!(kind.as_str(), "formula" | "lookup" | "rollup");
        let linked = matches!(kind.as_str(), "relationship" | "lookup" | "rollup");
        let candidate = FieldDefinition {
            uid: Uuid::new_v4().to_string(),
            key,
            label,
            field_type: kind.clone(),
            required: !computed && (request.required || kind == "auto_number"),
            unique_value: !computed
                && !matches!(kind.as_str(), "attachments" | "relationship")
                && (request.unique_value || kind == "auto_number"),
            searchable: request.searchable && !linked,
            sortable: request.sortable
                && !linked
                && !matches!(kind.as_str(), "attachments" | "long_text"),
            table_visible: request.table_visible,
            table_priority: request.table_priority,
            position,
            active: true,
            config,
        };
        let mut view = catalog(&mut tx).await?;
        view.modules
            .get_mut(module)
            .ok_or(Error::NotFound)?
            .1
            .push(candidate.clone());
        validate(&view, module, &candidate)?;
        query("INSERT INTO mx_workspace.fields(uid,module_uid,key,label,field_type,required,unique_value,searchable,sortable,table_visible,table_priority,position,active,config) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,true,$13)")
            .bind(&candidate.uid).bind(module).bind(&candidate.key).bind(&candidate.label).bind(&candidate.field_type).bind(candidate.required).bind(candidate.unique_value).bind(candidate.searchable).bind(candidate.sortable).bind(candidate.table_visible).bind(candidate.table_priority).bind(candidate.position).bind(Json(&candidate.config)).execute(&mut *tx).await?;
        if kind == "formula" {
            recalculate(
                &mut tx,
                module,
                &claims.uid,
                &view.fields(module).map_err(Error::Validation)?,
            )
            .await?;
        }
        let revision = bump(&mut tx).await?;
        event(&mut tx,claims,None,"schema.updated",json!({"module_uid":module,"field_uid":candidate.uid,"reason":"field.created","revision":revision})).await?;
        tx.commit().await?;
        Ok(CreateField::Created(candidate))
    }
    pub(crate) async fn order_workspace_fields(
        &self,
        claims: &Claims,
        module: &str,
        request: UpdateSchemaOrderRequest,
        system: bool,
    ) -> Result<i64> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, true).await?;
        query("SELECT pg_advisory_xact_lock($1)")
            .bind(STRUCTURE_LOCK)
            .execute(&mut *tx)
            .await?;
        if !query("SELECT EXISTS(SELECT 1 FROM mx_workspace.modules WHERE uid=$1) AS present")
            .bind(module)
            .fetch_one(&mut *tx)
            .await?
            .try_get::<bool, _>("present")?
        {
            return Err(Error::NotFound);
        }
        let mut expected: BTreeSet<String> = fields(&mut tx, module, false)
            .await?
            .into_iter()
            .map(|f| format!("field:{}", f.uid))
            .collect();
        if system {
            for r in query("SELECT key FROM mx_workspace.system_fields")
                .fetch_all(&mut *tx)
                .await?
            {
                expected.insert(format!("system:{}", r.try_get::<String, _>("key")?));
            }
        }
        if expected.len() != request.items.len() {
            return Err(Error::Conflict(
                "The record structure changed while ordering fields. Refresh and try again.",
            ));
        }
        let mut seen = BTreeSet::new();
        for item in &request.items {
            let kind = item.kind.trim().to_ascii_lowercase();
            let id = item.id.trim();
            let identity = format!("{kind}:{id}");
            if id.is_empty() || !matches!(kind.as_str(), "field" | "system") {
                return Err(Error::Validation(
                    "The field order contains an invalid item.".into(),
                ));
            }
            if !seen.insert(identity.clone()) {
                return Err(Error::Validation(
                    "The field order contains a duplicate item.".into(),
                ));
            }
            if !expected.remove(&identity) {
                return Err(Error::Conflict(
                    "The record structure changed while ordering fields. Refresh and try again.",
                ));
            }
        }
        for (i, item) in request.items.iter().enumerate() {
            let sql = if item.kind.trim().eq_ignore_ascii_case("field") {
                "UPDATE mx_workspace.fields SET position=$2 WHERE uid=$1"
            } else {
                "UPDATE mx_workspace.system_fields SET position=$2 WHERE key=$1"
            };
            query(sql)
                .bind(item.id.trim())
                .bind((i as i64) * 10)
                .execute(&mut *tx)
                .await?;
        }
        let revision = bump(&mut tx).await?;
        event(
            &mut tx,
            claims,
            None,
            "schema.updated",
            json!({"module_uid":module,"reason":"field_order.updated","revision":revision}),
        )
        .await?;
        tx.commit().await?;
        Ok(revision)
    }
}
