//! Viewer-scoped reads and linked values. No permissions are carried by a LINK,
//! cursor or saved relationship: each read uses current PostgreSQL authority.
use super::{
    Database, Error, Result,
    accounts::read_actor,
    modules::can,
    query,
    records::{values, visible},
    schema,
};
use crate::{
    api::mx::{calculated, form_rules, privacy, relationships, schema::FieldDefinition},
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{query_builder::QueryBuilder, row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::Postgres;
use std::collections::BTreeMap;

pub(super) fn aggregate(method: &str, numbers: &[f64], count: usize) -> Result<Value> {
    let value = match method {
        "count" => Some(count as f64),
        "sum" => Some(numbers.iter().sum()),
        "average" => {
            if numbers.is_empty() {
                None
            } else {
                Some(numbers.iter().sum::<f64>() / numbers.len() as f64)
            }
        }
        "min" => numbers.iter().copied().reduce(f64::min),
        "max" => numbers.iter().copied().reduce(f64::max),
        _ => return Err(Error::Validation("Invalid aggregate calculation.".into())),
    };
    if value.is_some_and(|v| !v.is_finite()) {
        return Err(Error::Validation("Aggregate result is not finite.".into()));
    }
    Ok(value.map_or(Value::Null, |v| json!(v)))
}
pub(super) fn scope(q: &mut QueryBuilder<'_, Postgres>, scope: &str, claims: &Claims) {
    if claims.access_level == 0 || scope == "module" {
        q.push("true");
    } else if scope == "creator" {
        q.push("r.creator_uid=").push_bind(claims.uid.clone());
    } else {
        q.push("false");
    }
}
fn field_expression(q: &mut QueryBuilder<'_, Postgres>, field: &FieldDefinition) {
    q.push("(SELECT value FROM mx_workspace.record_values WHERE record_uid=r.uid AND field_uid=")
        .push_bind(field.uid.clone())
        .push(")");
}
fn filter(
    q: &mut QueryBuilder<'_, Postgres>,
    group: &form_rules::Group,
    fields: &[FieldDefinition],
    claims: &Claims,
) -> Result<()> {
    q.push("(");
    let mut first = true;
    let separator = if group.r#match == "any" {
        " OR "
    } else {
        " AND "
    };
    for condition in &group.conditions {
        if !first {
            q.push(separator);
        }
        first = false;
        let f = fields
            .iter()
            .find(|f| f.key == condition.field)
            .ok_or_else(|| Error::Validation("Aggregate filter field is unavailable.".into()))?;
        q.push("(");
        scope(
            q,
            f.config["access_scope"].as_str().unwrap_or("module"),
            claims,
        );
        q.push(" AND ");
        match condition.operator.as_str() {
            "empty" => {
                q.push("(");
                field_expression(q, f);
                q.push(" IS NULL OR ");
                field_expression(q, f);
                q.push("='\"\"'::jsonb)");
            }
            "not_empty" => {
                q.push("(");
                field_expression(q, f);
                q.push(" IS NOT NULL AND ");
                field_expression(q, f);
                q.push("<>'\"\"'::jsonb)");
            }
            "in" | "not_in" => {
                let items = condition
                    .value
                    .as_array()
                    .ok_or_else(|| Error::Validation("Invalid aggregate filter values.".into()))?;
                if items.is_empty() {
                    q.push(if condition.operator == "in" {
                        "false"
                    } else {
                        "true"
                    });
                } else {
                    if condition.operator == "not_in" {
                        q.push("(");
                        field_expression(q, f);
                        q.push(" IS NULL OR ");
                    }
                    field_expression(q, f);
                    q.push(if condition.operator == "in" {
                        " IN ("
                    } else {
                        " NOT IN ("
                    });
                    for (i, v) in items.iter().enumerate() {
                        if i > 0 {
                            q.push(",");
                        }
                        q.push_bind(Json(v.clone()));
                    }
                    q.push(")");
                    if condition.operator == "not_in" {
                        q.push(")");
                    }
                }
            }
            op => {
                field_expression(q, f);
                q.push(match op {
                    "eq" => " IS NOT DISTINCT FROM ",
                    "neq" => " IS DISTINCT FROM ",
                    "gt" => ">",
                    "gte" => ">=",
                    "lt" => "<",
                    "lte" => "<=",
                    _ => {
                        return Err(Error::Validation(
                            "Unsupported aggregate filter comparison.".into(),
                        ));
                    }
                });
                // Empty saved cells are SQL NULL, not JSONB null.
                q.push("NULLIF(")
                    .push_bind(Json(condition.value.clone()))
                    .push(",'null'::jsonb)");
            }
        }
        q.push(")");
    }
    for child in &group.groups {
        if !first {
            q.push(separator);
        }
        first = false;
        filter(q, child, fields, claims)?;
    }
    if first {
        q.push("true");
    }
    q.push(")");
    Ok(())
}
async fn incoming(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    uid: &str,
    f: &FieldDefinition,
) -> Result<Value> {
    let source = f.config["source_module_uid"].as_str().unwrap_or("");
    if !can(tx, claims, source, "read").await? {
        return Ok(Value::Null);
    }
    let fields = schema::fields(tx, source, false).await?;
    let relation=fields.iter().find(|g|g.key==f.config["relationship_field"].as_str().unwrap_or("")).ok_or_else(||Error::Validation("The aggregate relationship is unavailable. Ask an administrator to reconfigure this field.".into()))?;
    let target = fields
        .iter()
        .find(|g| g.key == f.config["target_field"].as_str().unwrap_or(""));
    let method = f.config["function"].as_str().unwrap_or("sum");
    let function = match method {
        "count" => "count(*)::float8",
        "sum" => "sum(numeric_value)",
        "average" => "avg(numeric_value)",
        "min" => "min(numeric_value)",
        "max" => "max(numeric_value)",
        _ => return Err(Error::Validation("Invalid aggregate calculation.".into())),
    };
    let mut q = QueryBuilder::<Postgres>::new(format!("SELECT {function} AS answer FROM (SELECT "));
    if let Some(t) = target {
        q.push("(SELECT CASE WHEN jsonb_typeof(value)='number' THEN (value#>>'{}')::float8 END FROM mx_workspace.record_values WHERE record_uid=r.uid AND field_uid=").push_bind(t.uid.clone()).push(")");
    } else {
        q.push("1::float8");
    }
    q.push(" AS numeric_value FROM mx_workspace.record_links l JOIN mx_workspace.records r ON r.uid=l.source_uid JOIN mx_workspace.modules m ON m.uid=r.module_uid WHERE l.target_uid=").push_bind(uid.to_owned())
        .push(" AND l.field_uid=").push_bind(relation.uid.clone()).push(" AND r.module_uid=").push_bind(source.to_owned()).push(" AND r.deleted_at IS NULL AND (");
    if claims.access_level == 0 {
        q.push("true");
    } else {
        q.push("coalesce(m.config->>'record_visibility','module')='module' OR r.creator_uid=")
            .push_bind(claims.uid.clone());
    }
    q.push(") AND ");
    scope(
        &mut q,
        relation.config["access_scope"].as_str().unwrap_or("module"),
        claims,
    );
    if let Some(t) = target {
        q.push(" AND ");
        scope(
            &mut q,
            t.config["access_scope"].as_str().unwrap_or("module"),
            claims,
        );
    }
    if !f.config["filter"].is_null() {
        let group =
            form_rules::validate_filter(&f.config["filter"], &fields).map_err(Error::Validation)?;
        q.push(" AND ");
        filter(&mut q, &group, &fields, claims)?;
    }
    q.push(") selected");
    let value = q
        .build()
        .fetch_one(&mut **tx)
        .await?
        .try_get::<Option<f64>, _>("answer")?;
    if value.is_some_and(|v| !v.is_finite()) {
        return Err(Error::Validation("Aggregate result is not finite.".into()));
    }
    Ok(value.map_or_else(
        || {
            if matches!(method, "sum" | "count") {
                json!(0)
            } else {
                Value::Null
            }
        },
        |v| json!(v),
    ))
}
pub(super) async fn present(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    uid: &str,
    fields: &[FieldDefinition],
) -> Result<Value> {
    let (creator, revision) = visible(tx, claims, module, uid, false).await?;
    let mut entries = values(tx, uid).await?;
    calculated::evaluate(fields, &mut entries, false).map_err(Error::Validation)?;
    let mut labels = json!({});
    let mut allowed = BTreeMap::new();
    for f in fields.iter().filter(|f| f.field_type == "relationship") {
        let target = f.config["target_module_uid"].as_str().unwrap_or("");
        let permitted = can(tx, claims, target, "read").await?;
        allowed.insert(f.key.clone(), permitted);
        if !permitted {
            entries.insert(f.key.clone(), Value::Null);
            labels[&f.key] = json!({"restricted":true,"items":[]});
            continue;
        }
        let target_fields = schema::fields(tx, target, false).await?;
        let label_key = f.config["label_field"].as_str().unwrap_or("");
        let label_field = target_fields.iter().find(|g| g.key == label_key);
        let selected = relationships::ids(entries.get(&f.key).unwrap_or(&Value::Null));
        let mut visible_ids = Vec::new();
        let mut items = Vec::new();
        for id in &selected {
            let (owner, _) = match visible(tx, claims, target, id, false).await {
                Ok(v) => v,
                Err(Error::NotFound) => continue,
                Err(e) => return Err(e),
            };
            let stored = values(tx, id).await?;
            let label = if label_field.is_some_and(|g| {
                privacy::field_allowed(g, owner == claims.uid, claims.access_level)
            }) {
                match stored.get(label_key) {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Null) | None => "Unnamed record".into(),
                    Some(v) => v.to_string(),
                }
            } else {
                "Restricted field".into()
            };
            items.push(json!({"uid":id,"label":label}));
            visible_ids.push(id.clone());
        }
        let restricted = selected.len() != visible_ids.len();
        if restricted {
            entries.insert(
                f.key.clone(),
                if f.config["multiple"] == true {
                    json!(visible_ids)
                } else {
                    Value::Null
                },
            );
            allowed.insert(f.key.clone(), false);
        }
        labels[&f.key] = json!({"restricted":restricted,"items":items});
    }
    for f in fields
        .iter()
        .filter(|f| relationships::computed(&f.field_type))
    {
        if f.field_type == "rollup" && f.config["direction"] == "incoming" {
            entries.insert(f.key.clone(), incoming(tx, claims, uid, f).await?);
            continue;
        }
        let relation = f.config["relationship_field"].as_str().unwrap_or("");
        if !allowed.get(relation).copied().unwrap_or(false) {
            entries.insert(f.key.clone(), Value::Null);
            continue;
        }
        let target = fields
            .iter()
            .find(|g| g.key == relation)
            .and_then(|g| g.config["target_module_uid"].as_str())
            .unwrap_or("");
        let target_fields = schema::fields(tx, target, false).await?;
        let key = f.config["target_field"].as_str().unwrap_or("");
        let source = target_fields.iter().find(|g| g.key == key);
        let ids = relationships::ids(entries.get(relation).unwrap_or(&Value::Null));
        let mut result = Vec::new();
        let mut restricted = false;
        for id in &ids {
            let (owner, _) = visible(tx, claims, target, id, false).await?;
            if source.is_some_and(|g| {
                !privacy::field_allowed(g, owner == claims.uid, claims.access_level)
            }) {
                restricted = true;
                break;
            }
            let stored = values(tx, id).await?;
            result.push(stored.get(key).cloned().unwrap_or(Value::Null));
        }
        let value = if restricted {
            Value::Null
        } else if f.field_type == "lookup" {
            json!(result)
        } else {
            aggregate(
                f.config["function"].as_str().unwrap_or("sum"),
                &result.iter().filter_map(Value::as_f64).collect::<Vec<_>>(),
                ids.len(),
            )?
        };
        entries.insert(f.key.clone(), value);
    }
    calculated::evaluate(fields, &mut entries, true).map_err(Error::Validation)?;
    let hidden = privacy::restricted(
        &schema::fields(tx, module, true).await?,
        creator == claims.uid,
        claims.access_level,
    );
    entries.retain(|k, _| !hidden.contains(k));
    if let Some(labels) = labels.as_object_mut() {
        labels.retain(|k, _| !hidden.contains(k));
    }
    let attachments = super::files::visible_files(tx, claims, module, uid, &creator).await?;
    let mut result = json!({"uid":uid,"revision":revision,"values":entries,"attached_files":attachments,"restricted_fields":hidden,"creator_uid":creator});
    if !labels.as_object().is_none_or(|m| m.is_empty()) {
        result["relationships"] = labels;
    }
    Ok(result)
}
impl Database {
    pub(crate) async fn workspace_record(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        if !can(&mut tx, claims, module, "read").await? {
            return Err(Error::Forbidden);
        }
        let fields = schema::fields(&mut tx, module, false).await?;
        let result = present(&mut tx, claims, module, uid, &fields).await?;
        tx.commit().await?;
        Ok(result)
    }
}
