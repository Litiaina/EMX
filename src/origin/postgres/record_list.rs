//! Query-bound, stateless native keyset windows and numbered pages. Metadata
//! aggregation uses the same record/field authorization predicates as the rows.
use super::{
    Database, Error, Result,
    accounts::read_actor,
    modules::can,
    record_read::{present, scope},
    schema,
};
use crate::{
    api::mx::{calculated, records::DynamicListQuery, schema::FieldDefinition},
    middleware::auth::Claims,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx_core::{query_builder::QueryBuilder, row::Row, types::Json};
use sqlx_postgres::Postgres;
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
struct Cursor {
    scope: String,
    id: i64,
    value: Value,
}
pub(super) fn pattern(s: &str, mode: &str) -> String {
    let v = s.replace('!', "!!").replace('%', "!%").replace('_', "!_");
    match mode {
        "exact" => v,
        "prefix" => format!("{v}%"),
        _ => format!("%{v}%"),
    }
}
fn searchable<'a>(fields: &'a [FieldDefinition], key: &str) -> Result<&'a FieldDefinition> {
    let f = fields
        .iter()
        .find(|f| f.key == key)
        .ok_or_else(|| Error::Validation(format!("Unknown MX filter field '{key}'.")))?;
    if !f.searchable || calculated::live(f, fields) {
        return Err(Error::Validation(format!(
            "{} is not configured as searchable.",
            f.label
        )));
    }
    Ok(f)
}
fn file_predicate(
    q: &mut QueryBuilder<'_, Postgres>,
    claims: &Claims,
    field: Option<&str>,
    name: Option<(&str, &str)>,
) {
    q.push("EXISTS(SELECT 1 FROM mx_workspace.record_files rf JOIN mx_workspace.fields ff ON ff.uid=rf.field_uid WHERE rf.record_uid=r.uid AND rf.deleted_at IS NULL AND ");
    if claims.access_level == 0 {
        q.push("true");
    } else {
        q.push("(coalesce(ff.config->>'access_scope','module')='module' OR (ff.config->>'access_scope'='creator' AND r.creator_uid=").push_bind(claims.uid.clone()).push("))");
    }
    if let Some(field) = field {
        q.push(" AND rf.field_uid=").push_bind(field.to_owned());
    }
    if let Some((name, mode)) = name {
        q.push(" AND lower(rf.file_name COLLATE \"C\") LIKE lower(")
            .push_bind(pattern(name, mode))
            .push(") ESCAPE '!'");
    }
    q.push(")");
}
fn predicate(
    q: &mut QueryBuilder<'_, Postgres>,
    claims: &Claims,
    module: &str,
    options: &DynamicListQuery,
    fields: &[FieldDefinition],
    files: bool,
) -> Result<()> {
    q.push(" FROM mx_workspace.records r JOIN mx_workspace.modules m ON m.uid=r.module_uid WHERE r.module_uid=").push_bind(module.to_owned()).push(" AND r.deleted_at IS NULL AND (");
    if claims.access_level == 0 {
        q.push("true");
    } else {
        q.push("coalesce(m.config->>'record_visibility','module')='module' OR r.creator_uid=")
            .push_bind(claims.uid.clone());
    }
    q.push(")");
    let mode = options
        .match_mode
        .as_deref()
        .unwrap_or("contains")
        .trim()
        .to_ascii_lowercase();
    if let Some(search) = options
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        q.push(" AND (EXISTS(SELECT 1 FROM mx_workspace.record_values v JOIN mx_workspace.fields f ON f.uid=v.field_uid WHERE v.record_uid=r.uid AND f.active AND f.searchable AND ");
        if claims.access_level == 0 {
            q.push("true");
        } else {
            q.push("(coalesce(f.config->>'access_scope','module')='module' OR (f.config->>'access_scope'='creator' AND r.creator_uid=").push_bind(claims.uid.clone()).push("))");
        }
        q.push(" AND lower(CASE WHEN jsonb_typeof(v.value)='boolean' THEN CASE WHEN v.value='true'::jsonb THEN 'true' ELSE 'false' END ELSE v.value#>>'{}' END) LIKE lower(").push_bind(pattern(search,&mode)).push(") ESCAPE '!')");
        if files {
            q.push(" OR ");
            file_predicate(q, claims, None, Some((search, &mode)));
        }
        q.push(")");
    }
    if let Some(raw) = options
        .filters
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let parsed: BTreeMap<String, Value> = serde_json::from_str(raw)
            .map_err(|_| Error::Validation("Invalid MX field filter payload.".into()))?;
        for (key, value) in parsed {
            let f = searchable(fields, &key)?;
            let text = match value {
                Value::String(v) => v.trim().to_owned(),
                Value::Number(_) | Value::Bool(_) => value.to_string(),
                Value::Null => String::new(),
                _ => {
                    return Err(Error::Validation(format!(
                        "{} contains an unsupported filter value.",
                        f.label
                    )));
                }
            };
            if text.is_empty() {
                continue;
            }
            if f.field_type == "attachments" {
                if !files {
                    return Err(Error::Forbidden);
                }
                q.push(" AND ");
                file_predicate(q, claims, Some(&f.uid), Some((&text, &mode)));
                continue;
            }
            q.push(" AND (");
            scope(
                q,
                f.config["access_scope"].as_str().unwrap_or("module"),
                claims,
            );
            q.push(" AND EXISTS(SELECT 1 FROM mx_workspace.record_values WHERE record_uid=r.uid AND field_uid=").push_bind(f.uid.clone())
                .push(" AND lower(value#>>'{}') LIKE lower(").push_bind(pattern(&text,&mode)).push(") ESCAPE '!'))");
        }
    }
    if let Some(attachment) = options
        .attachments
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        if !files {
            return Err(Error::Validation(
                "Attachment access is required to filter by files.".into(),
            ));
        }
        match attachment {
            "with" => {
                q.push(" AND ");
                file_predicate(q, claims, None, None);
            }
            "without" => {
                q.push(" AND NOT ");
                file_predicate(q, claims, None, None);
            }
            _ => {
                return Err(Error::Validation(
                    "attachments must be 'with', 'without', or empty.".into(),
                ));
            }
        }
    }
    Ok(())
}
fn sort_expression(
    q: &mut QueryBuilder<'_, Postgres>,
    claims: &Claims,
    field: Option<&FieldDefinition>,
) {
    if let Some(f) = field {
        q.push("(SELECT CASE WHEN ");
        scope(
            q,
            f.config["access_scope"].as_str().unwrap_or("module"),
            claims,
        );
        if matches!(
            f.field_type.as_str(),
            "integer" | "decimal" | "auto_number" | "boolean"
        ) || (f.field_type == "formula" && !calculated::text(&f.config))
        {
            q.push(" THEN value END");
        } else {
            q.push(" THEN to_jsonb(lower(value#>>'{}' COLLATE \"C\")) END");
        }
        q.push(" FROM mx_workspace.record_values WHERE record_uid=r.uid AND field_uid=")
            .push_bind(f.uid.clone())
            .push(")");
    } else {
        q.push("to_jsonb(r.id)");
    }
}
impl Database {
    pub(crate) async fn workspace_records(
        &self,
        claims: &Claims,
        module: &str,
        options: DynamicListQuery,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        super::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        if !can(&mut tx, claims, module, "read").await? {
            return Err(Error::Forbidden);
        }
        let files = can(&mut tx, claims, module, "attachments").await?;
        let fields = schema::fields(&mut tx, module, false).await?;
        let field = options.sort_by.as_deref().and_then(|key| {
            fields
                .iter()
                .find(|f| f.key == key && f.sortable && !calculated::live(f, &fields))
        });
        let asc = field.is_some()
            && options
                .sort_dir
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("asc"));
        let direction = options.window.as_deref();
        if direction.is_some_and(|d| !matches!(d, "start" | "before" | "after" | "anchor")) {
            return Err(Error::Validation(
                "Record window must be start, after, before or anchor.".into(),
            ));
        }
        let metadata = direction.is_none() || options.metadata.unwrap_or(true);
        let limit = options
            .limit
            .unwrap_or(if direction.is_some() { 50 } else { 256 })
            .clamp(1, 256);
        let page = options.page.unwrap_or(1).max(1);
        let signature: String = Sha256::digest(
            serde_json::to_vec(&json!([
                module,
                options.q,
                options.match_mode,
                options.filters,
                options.attachments,
                options.sort_by,
                options.sort_dir,
                claims.uid,
                claims.access_level,
                files,
                field.map(|f| (&f.uid, &f.field_type, &f.config))
            ]))
            .map_err(|_| Error::Configuration("cursor identity failed"))?,
        )
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
        let mut cursor = if let Some(raw) = options.cursor.as_deref() {
            if raw.len() > 32768 {
                return Err(Error::Validation(
                    "Record cursor is too large. Refresh this view.".into(),
                ));
            }
            let c: Cursor = URL_SAFE_NO_PAD
                .decode(raw)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .ok_or_else(|| {
                    Error::Validation("Invalid record cursor. Refresh this view.".into())
                })?;
            if c.scope != signature
                || c.id < 1
                || !matches!(
                    c.value,
                    Value::Null | Value::String(_) | Value::Number(_) | Value::Bool(_)
                )
            {
                return Err(Error::Validation(
                    "Record cursor belongs to a different view. Refresh this view.".into(),
                ));
            }
            Some(c)
        } else {
            None
        };
        if direction == Some("start") {
            cursor = None;
        }
        if direction == Some("anchor") {
            if let Some(uid) = options.anchor_uid.as_deref() {
                let mut q = QueryBuilder::<Postgres>::new("SELECT r.id,");
                sort_expression(&mut q, claims, field);
                q.push(" AS sort_value");
                predicate(&mut q, claims, module, &options, &fields, files)?;
                q.push(" AND r.uid=").push_bind(uid.to_owned());
                if let Some(r) = q.build().fetch_optional(&mut *tx).await? {
                    cursor = Some(Cursor {
                        scope: signature.clone(),
                        id: r.try_get("id")?,
                        value: r
                            .try_get::<Option<Json<Value>>, _>("sort_value")?
                            .map(|v| v.0)
                            .unwrap_or(Value::Null),
                    });
                }
            }
        } else if matches!(direction, Some("before" | "after")) && cursor.is_none() {
            return Err(Error::Validation("A record cursor is required.".into()));
        }
        let mut total = 0i64;
        let mut summaries = json!({});
        if metadata {
            let mut q = QueryBuilder::<Postgres>::new("SELECT count(*) AS n");
            predicate(&mut q, claims, module, &options, &fields, files)?;
            total = q.build().fetch_one(&mut *tx).await?.try_get("n")?;
            for f in fields.iter().filter(|f| {
                !calculated::live(f, &fields)
                    && matches!(
                        f.config["table_summary"].as_str(),
                        Some("sum" | "average" | "min" | "max" | "count")
                    )
            }) {
                let mut q = QueryBuilder::<Postgres>::new(
                    "SELECT count(v) AS n,sum(v) AS sum,avg(v) AS average,min(v) AS min,max(v) AS max FROM (SELECT (SELECT CASE WHEN jsonb_typeof(value)='number' THEN (value#>>'{}')::float8 END FROM mx_workspace.record_values WHERE record_uid=r.uid AND field_uid=",
                );
                q.push_bind(f.uid.clone()).push(") AS v");
                predicate(&mut q, claims, module, &options, &fields, files)?;
                q.push(" AND ");
                scope(
                    &mut q,
                    f.config["access_scope"].as_str().unwrap_or("module"),
                    claims,
                );
                q.push(") selected");
                let row = q.build().fetch_one(&mut *tx).await?;
                let count: i64 = row.try_get("n")?;
                let method = f.config["table_summary"].as_str().unwrap();
                let value = if method == "count" {
                    Some(count as f64)
                } else {
                    row.try_get::<Option<f64>, _>(method)?
                        .or(if method == "sum" { Some(0.0) } else { None })
                };
                if value.is_some_and(|v| !v.is_finite()) {
                    return Err(Error::Validation(
                        "Column summary result is not finite.".into(),
                    ));
                }
                summaries[&f.key] = json!({"function":method,"value":value,"count":count,"decimals":f.config["summary_decimals"].as_u64().unwrap_or(2)});
            }
        }
        let before = direction == Some("before");
        let mut q =
            QueryBuilder::<Postgres>::new("SELECT uid,id,sort_value FROM (SELECT r.uid,r.id,");
        sort_expression(&mut q, claims, field);
        q.push(" AS sort_value");
        predicate(&mut q, claims, module, &options, &fields, files)?;
        q.push(") selected");
        if let Some(c) = &cursor {
            q.push(" WHERE ((sort_value IS NOT NULL),coalesce(sort_value,'null'::jsonb),")
                .push(if asc { "-id" } else { "id" })
                .push(") ")
                .push(if asc != before {
                    if direction == Some("anchor") {
                        ">="
                    } else {
                        ">"
                    }
                } else if direction == Some("anchor") {
                    "<="
                } else {
                    "<"
                })
                .push(" (")
                .push_bind(!c.value.is_null())
                .push(",")
                .push_bind(Json(c.value.clone()))
                .push(",")
                .push_bind(if asc { -c.id } else { c.id })
                .push(")");
        }
        q.push(" ORDER BY (sort_value IS NOT NULL) ")
            .push(if asc != before { "ASC" } else { "DESC" })
            .push(",sort_value ")
            .push(if asc != before { "ASC" } else { "DESC" })
            .push(",id ")
            .push(if before { "ASC" } else { "DESC" })
            .push(" LIMIT ")
            .push_bind((limit + 1) as i64);
        if direction.is_none() {
            q.push(" OFFSET ").push_bind(
                page.saturating_sub(1)
                    .saturating_mul(limit)
                    .min(i64::MAX as usize) as i64,
            );
        }
        let mut selected = q.build().fetch_all(&mut *tx).await?;
        let more = selected.len() > limit;
        selected.truncate(limit);
        if before {
            selected.reverse();
        }
        let has_before = if before { more } else { cursor.is_some() };
        let has_after = if before { true } else { more };
        let mut data = Vec::new();
        let mut cursors = Vec::new();
        for r in selected {
            let uid: String = r.try_get("uid")?;
            let c = Cursor {
                scope: signature.clone(),
                id: r.try_get("id")?,
                value: r
                    .try_get::<Option<Json<Value>>, _>("sort_value")?
                    .map(|v| v.0)
                    .unwrap_or(Value::Null),
            };
            cursors.push(
                URL_SAFE_NO_PAD.encode(
                    serde_json::to_vec(&c)
                        .map_err(|_| Error::Configuration("cursor encoding failed"))?,
                ),
            );
            data.push(present(&mut tx, claims, module, &uid, &fields).await?);
        }
        tx.commit().await?;
        let mut value = json!({"data":data,"page":if direction.is_some(){1}else{page},"limit":limit,"has_next":has_after,"total":total,"total_pages":(total as usize).div_ceil(limit).max(1),"summaries":summaries});
        if direction.is_some() {
            value["window"] = json!({"cursors":cursors,"has_before":has_before,"has_after":has_after,"metadata_included":metadata});
        }
        Ok(value)
    }
}
