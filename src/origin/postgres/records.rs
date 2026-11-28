//! Record data and conflict semantics on PostgreSQL. All acknowledgement state,
//! history and pending events commit together. No SQLite or native I/O in a tx.
use super::{
    Database, Error, Result,
    accounts::actor,
    modules::{can, event},
    query,
    schema::{self, STRUCTURE_LOCK},
};
use crate::{
    api::{
        mx::{
            calculated, form_rules, privacy,
            records::{
                DynamicPatchRequest, DynamicRecordRequest, FieldConflict, NormalizedValue,
                normalized_to_json, validate_patch_payload, validate_payload,
            },
            relationships,
            schema::FieldDefinition,
        },
        operations::ClientOperation,
    },
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::Postgres;
use std::collections::BTreeMap;
use uuid::Uuid;

pub(super) enum CreateSource<'a> {
    Interactive,
    Import(&'a [FieldDefinition]),
}

pub(crate) enum SaveRecord {
    Saved {
        uid: String,
        created: bool,
        changed: bool,
    },
    Conflict {
        uid: String,
        conflicts: Vec<FieldConflict>,
        revision: i64,
    },
}
pub(super) async fn values(
    tx: &mut Transaction<'_, Postgres>,
    uid: &str,
) -> Result<BTreeMap<String, Value>> {
    let rows=query("SELECT f.key,v.value FROM mx_workspace.record_values v JOIN mx_workspace.fields f ON f.uid=v.field_uid WHERE v.record_uid=$1")
        .bind(uid).fetch_all(&mut **tx).await?;
    rows.into_iter()
        .map(|r| Ok((r.try_get("key")?, r.try_get::<Json<Value>, _>("value")?.0)))
        .collect()
}
pub(super) async fn admission(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    capability: &str,
) -> Result<()> {
    query("SELECT pg_advisory_xact_lock_shared($1)")
        .bind(STRUCTURE_LOCK)
        .execute(&mut **tx)
        .await?;
    actor(tx, claims, false).await?;
    if (capability != "read" && !claims.can_write_records())
        || !can(tx, claims, module, capability).await?
    {
        return Err(Error::Forbidden);
    }
    Ok(())
}
pub(super) async fn visible(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    uid: &str,
    lock: bool,
) -> Result<(String, i64)> {
    let suffix = if lock { " FOR NO KEY UPDATE OF r" } else { "" };
    let r=query(&format!("SELECT r.creator_uid,r.revision,m.config FROM mx_workspace.records r JOIN mx_workspace.modules m ON m.uid=r.module_uid WHERE r.uid=$1 AND r.module_uid=$2 AND r.deleted_at IS NULL{suffix}"))
        .bind(uid).bind(module).fetch_optional(&mut **tx).await?.ok_or(Error::NotFound)?;
    let creator: String = r.try_get("creator_uid")?;
    if claims.access_level != 0
        && r.try_get::<Json<Value>, _>("config")?.0["record_visibility"] == "creator"
        && creator != claims.uid
    {
        return Err(Error::NotFound);
    }
    Ok((creator, r.try_get("revision")?))
}
fn check_fields(
    fields: &[FieldDefinition],
    claims: &Claims,
    creator: &str,
    raw: &BTreeMap<String, Value>,
) -> Result<()> {
    if let Some(f) = fields.iter().find(|f| {
        raw.contains_key(&f.key)
            && !privacy::field_allowed(f, creator == claims.uid, claims.access_level)
    }) {
        return Err(Error::Validation(format!(
            "You cannot change the restricted field ‘{}’. Your other changes were not saved.",
            f.label
        )));
    }
    Ok(())
}
fn canonical(f: &FieldDefinition, v: &NormalizedValue) -> Value {
    if f.field_type == "relationship" && f.config["multiple"] == true {
        if let NormalizedValue::Text(s) = v {
            return serde_json::from_str(s).unwrap_or(Value::Null);
        }
    }
    normalized_to_json(v)
}
async fn auto_numbers(
    tx: &mut Transaction<'_, Postgres>,
    fields: &[FieldDefinition],
    values: &mut BTreeMap<String, Value>,
) -> Result<()> {
    for f in fields.iter().filter(|f| f.field_type == "auto_number") {
        if values.get(&f.key).is_some_and(|v| !v.is_null()) {
            continue;
        }
        let scope = if f.config["scope"] == "yearly" {
            chrono::Utc::now().format("%Y").to_string()
        } else {
            "*".into()
        };
        let next:i64=query("INSERT INTO mx_workspace.field_sequences(field_uid,scope_key,last_value) VALUES($1,$2,1) ON CONFLICT(field_uid,scope_key) DO UPDATE SET last_value=mx_workspace.field_sequences.last_value+1 RETURNING last_value")
            .bind(&f.uid).bind(scope).fetch_one(&mut **tx).await?.try_get("last_value")?;
        values.insert(f.key.clone(), json!(next));
    }
    Ok(())
}
pub(super) async fn linked_changes(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    fields: &[FieldDefinition],
    raw: &mut BTreeMap<String, Value>,
) -> Result<()> {
    selected_changes(tx, claims, fields, raw, true).await
}
pub(super) async fn preview_linked_changes(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    fields: &[FieldDefinition],
    raw: &mut BTreeMap<String, Value>,
) -> Result<()> {
    selected_changes(tx, claims, fields, raw, false).await
}
async fn selected_changes(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    fields: &[FieldDefinition],
    raw: &mut BTreeMap<String, Value>,
    pin_sources: bool,
) -> Result<()> {
    let mut fills = BTreeMap::new();
    for f in fields.iter().filter(|f| f.field_type == "relationship") {
        let Some(value) = raw.get(&f.key) else {
            continue;
        };
        // Validate cardinality/types before looking up any selected identities.
        relationships::normalize(f, value).map_err(Error::Validation)?;
        let ids = relationships::ids(value);
        let target = f.config["target_module_uid"].as_str().unwrap_or("");
        if !ids.is_empty() && !can(tx, claims, target, "read").await? {
            return Err(Error::Validation(
                "You cannot select records from that module.".into(),
            ));
        }
        let mut source = None;
        for uid in &ids {
            // Mutations pin selected targets against Trash. A no-write preview
            // uses its read-only snapshot and must not create WAL row locks.
            let pin = if pin_sources { " FOR KEY SHARE" } else { "" };
            let exists=query(&format!("SELECT uid FROM mx_workspace.records WHERE uid=$1 AND module_uid=$2 AND deleted_at IS NULL{pin}"))
                .bind(uid).bind(target).fetch_optional(&mut **tx).await?;
            if exists.is_none() {
                return Err(Error::Validation(
                    "The selected related record is unavailable. Choose another record.".into(),
                ));
            }
            let (owner, _) = visible(tx, claims, target, uid, false).await?;
            if source.is_none() {
                source = Some((uid.clone(), owner));
            }
        }
        let mappings = f.config["auto_fill"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if mappings.is_empty()
            || mappings.iter().all(|m| {
                m["target_field"]
                    .as_str()
                    .is_some_and(|k| raw.contains_key(k))
            })
        {
            continue;
        }
        let source_fields = schema::fields(tx, target, false).await?;
        let source_values = if let Some((uid, creator)) = &source {
            let hidden =
                privacy::restricted(&source_fields, creator == &claims.uid, claims.access_level);
            if mappings.iter().any(|m| {
                m["source_field"]
                    .as_str()
                    .is_some_and(|k| hidden.contains(k))
            }) {
                return Err(Error::Validation(
                    "Access to an automatic source value is restricted. No values were copied."
                        .into(),
                ));
            }
            let mut v = values(tx, uid).await?;
            calculated::evaluate(&source_fields, &mut v, false).map_err(Error::Validation)?;
            v
        } else {
            BTreeMap::new()
        };
        for mapping in mappings {
            let key = mapping["target_field"].as_str().unwrap_or("");
            if raw.contains_key(key) {
                continue;
            }
            let dest = fields.iter().find(|d| d.key == key).ok_or_else(|| {
                Error::Validation("Refresh this module's auto-fill configuration.".into())
            })?;
            let value = source_values
                .get(mapping["source_field"].as_str().unwrap_or(""))
                .cloned()
                .unwrap_or(Value::Null);
            crate::api::mx::records::normalize_field_value(dest, &value)
                .map_err(Error::Validation)?;
            fills.insert(key.to_owned(), value);
        }
    }
    raw.extend(fills);
    Ok(())
}
pub(super) async fn write_cell(
    tx: &mut Transaction<'_, Postgres>,
    uid: &str,
    module: &str,
    f: &FieldDefinition,
    value: Option<&Value>,
    revision: i64,
    actor: &str,
) -> Result<()> {
    query("DELETE FROM mx_workspace.unique_values WHERE record_uid=$1 AND field_uid=$2")
        .bind(uid)
        .bind(&f.uid)
        .execute(&mut **tx)
        .await?;
    query("DELETE FROM mx_workspace.record_links WHERE source_uid=$1 AND field_uid=$2")
        .bind(uid)
        .bind(&f.uid)
        .execute(&mut **tx)
        .await?;
    let value = value.filter(|v| !v.is_null());
    if let Some(value) = value {
        let normalized = if f.unique_value && f.field_type != "auto_number" {
            let v = crate::api::mx::records::normalize_field_value(f, value)
                .map_err(Error::Validation)?;
            let text = if f.field_type == "auto_number" {
                value.as_i64().map(|v| v.to_string())
            } else {
                v.map(|v| v.normalized_unique())
            };
            if let Some(ref text) = text {
                let inserted=query("INSERT INTO mx_workspace.unique_values(field_uid,normalized_value,record_uid) VALUES($1,$2,$3) ON CONFLICT(field_uid,normalized_value) DO NOTHING RETURNING record_uid")
                    .bind(&f.uid).bind(text).bind(uid).fetch_optional(&mut **tx).await?;
                if inserted.is_none() {
                    return Err(Error::Duplicate(format!(
                        "{} must be unique. This value already exists; no changes were saved.",
                        f.label
                    )));
                }
            }
            text
        } else {
            None
        };
        query("INSERT INTO mx_workspace.record_values(record_uid,field_uid,module_uid,value,normalized_unique,revision,updated_by) VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT(record_uid,field_uid) DO UPDATE SET value=excluded.value,normalized_unique=excluded.normalized_unique,revision=excluded.revision,updated_by=excluded.updated_by")
            .bind(uid).bind(&f.uid).bind(module).bind(Json(value)).bind(normalized).bind(revision).bind(actor).execute(&mut **tx).await?;
        if f.field_type == "relationship" {
            for target in relationships::ids(value) {
                query("INSERT INTO mx_workspace.record_links(source_uid,field_uid,target_uid) VALUES($1,$2,$3)").bind(uid).bind(&f.uid).bind(target).execute(&mut **tx).await?;
            }
        }
    } else {
        query("DELETE FROM mx_workspace.record_values WHERE record_uid=$1 AND field_uid=$2")
            .bind(uid)
            .bind(&f.uid)
            .execute(&mut **tx)
            .await?;
    }
    query("INSERT INTO mx_workspace.record_field_revisions(record_uid,field_uid,revision,updated_by) VALUES($1,$2,$3,$4) ON CONFLICT(record_uid,field_uid) DO UPDATE SET revision=excluded.revision,updated_by=excluded.updated_by")
        .bind(uid).bind(&f.uid).bind(revision).bind(actor).execute(&mut **tx).await?;
    Ok(())
}
pub(super) async fn version(
    tx: &mut Transaction<'_, Postgres>,
    uid: &str,
    claims: &Claims,
    kind: &str,
) -> Result<String> {
    let value = values(tx, uid).await?;
    let snapshot_uid = Uuid::new_v4().to_string();
    let attachments = super::files::snapshot(tx, uid).await?;
    query("INSERT INTO mx_workspace.record_versions(uid,record_uid,version_no,revision,event,actor_uid,created_at,snapshot) SELECT $1,r.uid,coalesce((SELECT max(version_no) FROM mx_workspace.record_versions WHERE record_uid=r.uid),0)+1,r.revision,$3,$4,$5,$6 FROM mx_workspace.records r WHERE uid=$2")
        .bind(&snapshot_uid).bind(uid).bind(kind).bind(&claims.uid).bind(chrono::Utc::now().timestamp_millis()).bind(Json(json!({"values":value,"attachments":attachments}))).execute(&mut **tx).await?;
    super::files::retain_version(tx, &snapshot_uid, uid).await?;
    Ok(snapshot_uid)
}
async fn activity(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    uid: &str,
    kind: &str,
) -> Result<()> {
    version(
        tx,
        uid,
        claims,
        if kind == "record.created" {
            "created"
        } else {
            "updated"
        },
    )
    .await?;
    event(
        tx,
        claims,
        None,
        kind,
        json!({"module_uid":module,"record_uid":uid}),
    )
    .await
}
async fn conflicts(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    fields: &[FieldDefinition],
    creator: &str,
    current: &BTreeMap<String, Value>,
    revisions: &BTreeMap<String, i64>,
    raw: &BTreeMap<String, Value>,
    changes: &BTreeMap<String, Value>,
    base: i64,
) -> Result<Vec<FieldConflict>> {
    let mut conflicts = Vec::new();
    for key in changes.keys() {
        let f = fields
            .iter()
            .find(|f| &f.key == key)
            .ok_or(Error::NotFound)?;
        let mut changed_revision = *revisions.get(&f.uid).unwrap_or(&1);
        for parent in form_rules::ancestors(fields, key)
            .into_iter()
            .filter(|p| !raw.contains_key(p))
        {
            if let Some(p) = fields.iter().find(|f| f.key == parent) {
                changed_revision = changed_revision.max(*revisions.get(&p.uid).unwrap_or(&1));
            }
        }
        if changed_revision > base {
            let mut current_value = current.get(key).cloned().unwrap_or(Value::Null);
            if f.field_type == "relationship" {
                let target = f.config["target_module_uid"].as_str().unwrap_or("");
                let mut permitted = can(tx, claims, target, "read").await?;
                if permitted {
                    for id in relationships::ids(&current_value) {
                        match visible(tx, claims, target, &id, false).await {
                            Ok(_) => {}
                            Err(Error::NotFound) => {
                                permitted = false;
                                break;
                            }
                            Err(error) => return Err(error),
                        }
                    }
                }
                if !permitted {
                    current_value = Value::Null;
                }
            }
            // Restore only values this viewer can read. Restricted rule
            // dependencies must never appear in a conflict payload.
            let hidden =
                privacy::restricted(fields, creator == claims.uid.as_str(), claims.access_level);
            let mut prospective = current.clone();
            for (k, v) in changes {
                if let Some(f) = fields
                    .iter()
                    .find(|f| f.key == *k && form_rules::writable(&f.field_type))
                {
                    prospective.insert(
                        k.clone(),
                        crate::api::mx::records::canonical_rule_value(f, v)
                            .map_err(Error::Validation)?,
                    );
                }
            }
            let mut roots = std::collections::BTreeSet::new();
            if !form_rules::state(f, &prospective).visible
                && form_rules::empty(changes.get(key).unwrap_or(&Value::Null))
            {
                roots = form_rules::ancestors(fields, key)
                    .into_iter()
                    .filter(|k| changes.contains_key(k) && changes.get(k) != current.get(k))
                    .collect();
                for root in roots.clone() {
                    if let Some(group) = fields
                        .iter()
                        .find(|f| f.key == root)
                        .and_then(|f| f.config["form_rules"]["exclusive_group"].as_str())
                    {
                        roots.extend(
                            fields
                                .iter()
                                .filter(|f| f.config["form_rules"]["exclusive_group"] == group)
                                .map(|f| f.key.clone()),
                        );
                    }
                }
            }
            let related_values = current
                .iter()
                .filter(|(k, _)| {
                    !hidden.contains(*k)
                        && (roots.contains(*k)
                            || !form_rules::ancestors(fields, k).is_disjoint(&roots))
                        && !fields
                            .iter()
                            .any(|f| f.key.as_str() == k.as_str() && f.field_type == "relationship")
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            conflicts.push(FieldConflict {
                field_uid: f.uid.clone(),
                field_key: key.clone(),
                label: f.label.clone(),
                base_revision: base,
                current_revision: changed_revision,
                current_value,
                your_value: changes.get(key).cloned().unwrap_or(Value::Null),
                related_values,
            });
        }
    }
    Ok(conflicts)
}
pub(super) async fn prepare_create(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    fields: &[FieldDefinition],
    mut raw: BTreeMap<String, Value>,
    pin_sources: bool,
) -> Result<(BTreeMap<String, Value>, BTreeMap<String, NormalizedValue>)> {
    check_fields(fields, claims, &claims.uid, &raw)?;
    selected_changes(tx, claims, fields, &mut raw, pin_sources).await?;
    let prepared =
        form_rules::prepare(fields, &raw, &BTreeMap::new(), false).map_err(Error::Validation)?;
    check_fields(fields, claims, &claims.uid, &prepared)?;
    let mut effective = form_rules::effective_fields(fields, &prepared);
    for field in &mut effective {
        if !privacy::field_allowed(field, true, claims.access_level) {
            field.required = false;
        }
    }
    let values = validate_payload(&effective, &prepared).map_err(Error::Validation)?;
    Ok((prepared, values))
}

impl Database {
    pub(crate) async fn create_workspace_record(
        &self,
        claims: &Claims,
        module: &str,
        request: DynamicRecordRequest,
    ) -> Result<SaveRecord> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        admission(&mut tx, claims, module, "create").await?;
        let result = Self::create_admitted_record(
            &mut tx,
            claims,
            module,
            request,
            CreateSource::Interactive,
        )
        .await?;
        tx.commit().await?;
        Ok(result)
    }

    pub(super) async fn create_admitted_record(
        tx: &mut Transaction<'_, Postgres>,
        claims: &Claims,
        module: &str,
        request: DynamicRecordRequest,
        source: CreateSource<'_>,
    ) -> Result<SaveRecord> {
        let operation = ClientOperation::parse(request.operation_uid, &json!(request.values))
            .map_err(Error::Validation)?;
        let scope = format!("record:create:{module}");
        if let Some(op) = &operation {
            // Exact operation scope only, never a global record writer. A hash
            // collision can cause extra waiting but cannot share dedup authority.
            let operation_key = Uuid::parse_str(&op.key)
                .map_err(|_| Error::Configuration("invalid operation identity"))?;
            query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
                .bind(format!("{}:{scope}:{operation_key}", claims.uid))
                .execute(&mut **tx)
                .await?;
            if let Some(r)=query("SELECT fingerprint,resource_uid FROM mx_workspace.client_operations WHERE actor_uid=$1 AND scope=$2 AND operation_uid=$3")
                .bind(&claims.uid).bind(&scope).bind(Uuid::parse_str(&op.key).map_err(|_|Error::Configuration("invalid operation identity"))?).fetch_optional(&mut **tx).await?{
                if r.try_get::<String,_>("fingerprint")?!=op.fingerprint{return Err(Error::Validation("This operation was already submitted with different entries. Reconcile the previous save before starting a new one.".into()));}
                return Ok(SaveRecord::Saved{uid:r.try_get("resource_uid")?,created:false,changed:false});
            }
        }
        let loaded;
        let fields = match source {
            CreateSource::Import(fields) => fields,
            CreateSource::Interactive => {
                loaded = schema::fields(tx, module, false).await?;
                &loaded
            }
        };
        let normalized = prepare_create(tx, claims, fields, request.values, true)
            .await?
            .1;
        let mut entries = BTreeMap::new();
        for f in fields {
            if let Some(v) = normalized.get(&f.key) {
                entries.insert(f.key.clone(), canonical(f, v));
            }
        }
        auto_numbers(tx, fields, &mut entries).await?;
        calculated::evaluate(fields, &mut entries, false).map_err(Error::Validation)?;
        let uid = Uuid::new_v4().to_string();
        let now = chrono::Utc::now().timestamp_millis();
        query("INSERT INTO mx_workspace.records(uid,module_uid,creator_uid,created_at,updated_at) VALUES($1,$2,$3,$4,$4)").bind(&uid).bind(module).bind(&claims.uid).bind(now).execute(&mut **tx).await?;
        for f in fields {
            write_cell(tx, &uid, module, f, entries.get(&f.key), 1, &claims.uid).await?;
        }
        match source {
            CreateSource::Import(_) => {
                let version_uid = version(tx, &uid, claims, "created").await?;
                query("INSERT INTO mx_workspace.audit_log(event_uid,actor_uid,actor_name,actor_email,
                        access_level,action,method,path,target_type,target_uid,status_code,success,user_agent,created_at)
                    SELECT $1,uid,name,email,access_level,'record.create','POST',$2,'record',$3,201,true,'EMX spreadsheet import',$4
                    FROM mx_workspace.users WHERE uid=$5")
                    .bind(format!("record-version:{version_uid}"))
                    .bind(format!("/mx/v1/modules/{module}/records"))
                    .bind(&uid).bind(now).bind(&claims.uid).execute(&mut **tx).await?;
            }
            CreateSource::Interactive => {
                activity(tx, claims, module, &uid, "record.created").await?
            }
        }
        if let Some(op) = operation {
            query("INSERT INTO mx_workspace.client_operations(actor_uid,scope,operation_uid,fingerprint,resource_uid,created_at) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(&claims.uid).bind(scope).bind(Uuid::parse_str(&op.key).map_err(|_|Error::Configuration("invalid operation identity"))?).bind(op.fingerprint).bind(&uid).bind(now).execute(&mut **tx).await?;
        }
        Ok(SaveRecord::Saved {
            uid,
            created: true,
            changed: true,
        })
    }
    pub(crate) async fn patch_workspace_record(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
        request: DynamicPatchRequest,
    ) -> Result<SaveRecord> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        admission(&mut tx, claims, module, "update").await?;
        let (creator, revision) = visible(&mut tx, claims, module, uid, true).await?;
        let fields = schema::fields(&mut tx, module, false).await?;
        let raw = request.changes;
        check_fields(&fields, claims, &creator, &raw)?;
        if raw.is_empty() {
            return Ok(SaveRecord::Saved {
                uid: uid.into(),
                created: false,
                changed: false,
            });
        }
        if request.base_revision < 1 || request.base_revision > revision {
            return Err(Error::Validation(
                "The loaded record revision is invalid. Reload the record and try again.".into(),
            ));
        }
        let current = values(&mut tx, uid).await?;
        let revisions=query("SELECT field_uid,revision FROM mx_workspace.record_field_revisions WHERE record_uid=$1").bind(uid).fetch_all(&mut *tx).await?.into_iter().map(|r|Ok((r.try_get::<String,_>("field_uid")?,r.try_get::<i64,_>("revision")?))).collect::<Result<BTreeMap<_,_>>>()?;
        let mut changed = raw.clone();
        let mut preliminary = fields.clone();
        for f in &mut preliminary {
            f.required = false;
        }
        validate_patch_payload(&preliminary, &raw).map_err(Error::Validation)?;
        let guarded = conflicts(
            &mut tx,
            claims,
            &fields,
            &creator,
            &current,
            &revisions,
            &raw,
            &raw,
            request.base_revision,
        )
        .await?;
        if !guarded.is_empty() {
            return Ok(SaveRecord::Conflict {
                uid: uid.into(),
                conflicts: guarded,
                revision,
            });
        }
        linked_changes(&mut tx, claims, &fields, &mut changed).await?;
        changed =
            form_rules::prepare(&fields, &changed, &current, true).map_err(Error::Validation)?;
        check_fields(&fields, claims, &creator, &changed)?;
        let mut prospective = current.clone();
        prospective.extend(changed.clone());
        let effective = form_rules::effective_fields(&fields, &prospective);
        let normalized = validate_patch_payload(&effective, &changed).map_err(Error::Validation)?;
        let conflicts = conflicts(
            &mut tx,
            claims,
            &fields,
            &creator,
            &current,
            &revisions,
            &raw,
            &changed,
            request.base_revision,
        )
        .await?;
        if !conflicts.is_empty() {
            return Ok(SaveRecord::Conflict {
                uid: uid.into(),
                conflicts,
                revision,
            });
        }
        let mut next = current.clone();
        for f in &fields {
            if let Some(v) = normalized.get(&f.key) {
                match v {
                    Some(v) => {
                        next.insert(f.key.clone(), canonical(f, v));
                    }
                    None => {
                        next.remove(&f.key);
                    }
                }
            }
        }
        calculated::evaluate(&fields, &mut next, false).map_err(Error::Validation)?;
        let next_revision = revision
            .checked_add(1)
            .ok_or(Error::Configuration("record revision exhausted"))?;
        query("UPDATE mx_workspace.records SET revision=$2,updated_at=$3 WHERE uid=$1")
            .bind(uid)
            .bind(next_revision)
            .bind(chrono::Utc::now().timestamp_millis())
            .execute(&mut *tx)
            .await?;
        for f in &fields {
            if normalized.contains_key(&f.key) || current.get(&f.key) != next.get(&f.key) {
                write_cell(
                    &mut tx,
                    uid,
                    module,
                    f,
                    next.get(&f.key),
                    next_revision,
                    &claims.uid,
                )
                .await?;
            }
        }
        super::record_activity::status_changed(
            &mut tx,
            claims,
            module,
            uid,
            &creator,
            next_revision,
            &fields,
            &current,
            &next,
        )
        .await?;
        activity(&mut tx, claims, module, uid, "record.updated").await?;
        tx.commit().await?;
        Ok(SaveRecord::Saved {
            uid: uid.into(),
            created: false,
            changed: true,
        })
    }
    pub(crate) async fn replace_workspace_record(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
        request: DynamicRecordRequest,
    ) -> Result<SaveRecord> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        admission(&mut tx, claims, module, "update").await?;
        let (creator, revision) = visible(&mut tx, claims, module, uid, true).await?;
        let fields = schema::fields(&mut tx, module, false).await?;
        if !privacy::restricted(&fields, creator == claims.uid, claims.access_level).is_empty() {
            return Err(Error::Forbidden);
        }
        if request.base_revision.is_none() {
            return Err(Error::Validation("Full-record replacement requires base_revision. Reload the record or use PATCH with only changed fields.".into()));
        }
        if request.base_revision != Some(revision) {
            return Err(Error::Conflict(
                "The record changed since this replacement was loaded. Reload it or use PATCH with only changed fields.",
            ));
        }
        let mut raw = request.values;
        linked_changes(&mut tx, claims, &fields, &mut raw).await?;
        let current = values(&mut tx, uid).await?;
        raw = form_rules::prepare(&fields, &raw, &current, false).map_err(Error::Validation)?;
        let effective = form_rules::effective_fields(&fields, &raw);
        let normalized = validate_payload(&effective, &raw).map_err(Error::Validation)?;
        let mut next = BTreeMap::new();
        for f in &fields {
            if let Some(v) = normalized.get(&f.key) {
                next.insert(f.key.clone(), canonical(f, v));
            } else if f.field_type == "auto_number" {
                if let Some(v) = current.get(&f.key) {
                    next.insert(f.key.clone(), v.clone());
                }
            }
        }
        auto_numbers(&mut tx, &fields, &mut next).await?;
        calculated::evaluate(&fields, &mut next, false).map_err(Error::Validation)?;
        let next_revision = revision
            .checked_add(1)
            .ok_or(Error::Configuration("record revision exhausted"))?;
        query("UPDATE mx_workspace.records SET revision=$2,updated_at=$3 WHERE uid=$1")
            .bind(uid)
            .bind(next_revision)
            .bind(chrono::Utc::now().timestamp_millis())
            .execute(&mut *tx)
            .await?;
        for f in &fields {
            write_cell(
                &mut tx,
                uid,
                module,
                f,
                next.get(&f.key),
                next_revision,
                &claims.uid,
            )
            .await?;
        }
        super::record_activity::status_changed(
            &mut tx,
            claims,
            module,
            uid,
            &creator,
            next_revision,
            &fields,
            &current,
            &next,
        )
        .await?;
        activity(&mut tx, claims, module, uid, "record.updated").await?;
        tx.commit().await?;
        Ok(SaveRecord::Saved {
            uid: uid.into(),
            created: false,
            changed: true,
        })
    }
}
