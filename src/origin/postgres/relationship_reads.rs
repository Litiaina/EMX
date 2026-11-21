//! Native relationship picker/preview/reverse-reference reads. Every request
//! applies current PostgreSQL grants and record/field visibility before paging.
use super::{
    Database, Error, Result,
    accounts::read_actor,
    modules::can,
    query,
    records::{values, visible},
    schema,
};
use crate::{
    api::mx::{calculated, privacy, relationships, schema::FieldDefinition},
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction};
use sqlx_postgres::Postgres;
use std::collections::BTreeMap;

async fn field(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    uid: &str,
) -> Result<(String, FieldDefinition)> {
    let r = query(
        "SELECT * FROM mx_workspace.fields WHERE uid=$1 AND active AND field_type='relationship'",
    )
    .bind(uid)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(Error::NotFound)?;
    let module: String = r.try_get("module_uid")?;
    let field = schema::field(r)?;
    if !can(tx, claims, &module, "read").await?
        || !privacy::field_allowed(&field, true, claims.access_level)
    {
        return Err(Error::Forbidden);
    }
    Ok((module, field))
}
fn label(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "Unnamed record".into(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}
impl Database {
    pub(crate) async fn relationship_options(
        &self,
        claims: &Claims,
        uid: &str,
        search: Option<String>,
        page: Option<usize>,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let (_, f) = field(&mut tx, claims, uid).await?;
        let target = f.config["target_module_uid"].as_str().unwrap_or("");
        if !can(&mut tx, claims, target, "read").await? {
            return Err(Error::Forbidden);
        }
        let key = f.config["label_field"].as_str().unwrap_or("");
        let page = page.unwrap_or(1).clamp(1, 1_000_000);
        let text = search
            .unwrap_or_default()
            .chars()
            .take(150)
            .collect::<String>()
            .replace('!', "!!")
            .replace('%', "!%")
            .replace('_', "!_");
        let pattern = format!("%{text}%");
        let rows=query("SELECT r.uid,coalesce(v.value#>>'{}','Unnamed record') AS label FROM mx_workspace.records r JOIN mx_workspace.modules m ON m.uid=r.module_uid JOIN mx_workspace.fields f ON f.module_uid=r.module_uid AND f.active AND f.key=$2 LEFT JOIN mx_workspace.record_values v ON v.record_uid=r.uid AND v.field_uid=f.uid WHERE r.module_uid=$1 AND r.deleted_at IS NULL AND ($3::bigint=0 OR coalesce(m.config->>'record_visibility','module')='module' OR r.creator_uid=$4) AND ($3::bigint=0 OR coalesce(f.config->>'access_scope','module')='module' OR (f.config->>'access_scope'='creator' AND r.creator_uid=$4)) AND lower(coalesce(v.value#>>'{}','Unnamed record') COLLATE \"C\") LIKE lower($5 COLLATE \"C\") ESCAPE '!' ORDER BY lower(coalesce(v.value#>>'{}','Unnamed record') COLLATE \"C\"),r.uid LIMIT 51 OFFSET $6")
            .bind(target).bind(key).bind(claims.access_level).bind(&claims.uid).bind(pattern).bind(((page-1)*50)as i64).fetch_all(&mut *tx).await?;
        let more = rows.len() > 50;
        let items=rows.into_iter().take(50).map(|r|->Result<_>{Ok(json!({"uid":r.try_get::<String,_>("uid")?,"label":r.try_get::<String,_>("label")?}))}).collect::<Result<Vec<_>>>()?;
        tx.commit().await?;
        Ok(json!({"items":items,"page":page,"has_next":more}))
    }
    pub(crate) async fn relationship_preview(
        &self,
        claims: &Claims,
        uid: &str,
        value: Value,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let (module, f) = field(&mut tx, claims, uid).await?;
        let fields = schema::fields(&mut tx, &module, false).await?;
        let mut changes = BTreeMap::from([(f.key.clone(), value.clone())]);
        // Reuse the native selection/auto-fill transaction rules without writing
        // a synthetic record or using a scratch compatibility database.
        super::records::preview_linked_changes(&mut tx, claims, &fields, &mut changes)
            .await
            .map_err(|e| match e {
                Error::Validation(s)
                    if s.starts_with("Access ") || s.starts_with("You cannot select") =>
                {
                    Error::Forbidden
                }
                e => e,
            })?;
        changes.remove(&f.key);
        let hidden = privacy::restricted(&fields, true, claims.access_level);
        changes.retain(|key, _| !hidden.contains(key));
        let target = f.config["target_module_uid"].as_str().unwrap_or("");
        let source_fields = schema::fields(&mut tx, target, false).await?;
        let ids = relationships::ids(&value);
        let mut sources = Vec::new();
        for id in &ids {
            let (owner, _) = visible(&mut tx, claims, target, id, false).await?;
            let mut stored = values(&mut tx, id).await?;
            calculated::evaluate(&source_fields, &mut stored, false).map_err(Error::Validation)?;
            sources.push((
                privacy::restricted(&source_fields, owner == claims.uid, claims.access_level),
                stored,
            ));
        }
        let mut computed = BTreeMap::new();
        for output in fields.iter().filter(|g| {
            relationships::computed(&g.field_type)
                && g.config["relationship_field"] == f.key
                && !(g.field_type == "rollup" && g.config["direction"] == "incoming")
                && !hidden.contains(&g.key)
        }) {
            let key = output.config["target_field"].as_str().unwrap_or("");
            let restricted = sources.iter().any(|(hidden, _)| hidden.contains(key));
            let values = sources
                .iter()
                .map(|(_, v)| v.get(key).cloned().unwrap_or(Value::Null))
                .collect::<Vec<_>>();
            let result = if restricted {
                Value::Null
            } else if output.field_type == "lookup" {
                json!(values)
            } else {
                super::record_read::aggregate(
                    output.config["function"].as_str().unwrap_or("sum"),
                    &values.iter().filter_map(Value::as_f64).collect::<Vec<_>>(),
                    ids.len(),
                )?
            };
            computed.insert(output.key.clone(), result);
        }
        tx.commit().await?;
        Ok(json!({"values":changes,"computed":computed}))
    }
    pub(crate) async fn related_workspace_records(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
        page: Option<usize>,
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
        visible(&mut tx, claims, module, uid, false).await?;
        let page = page.unwrap_or(1).clamp(1, 1_000_000);
        // Permission intersections and visibility are in SQL before LIMIT/OFFSET;
        // invisible source rows cannot leak through counts or sparse pages.
        let rows=query("SELECT r.uid,r.module_uid,m.name AS module_name,f.label FROM mx_workspace.record_links l JOIN mx_workspace.records r ON r.uid=l.source_uid JOIN mx_workspace.modules m ON m.uid=r.module_uid JOIN mx_workspace.fields f ON f.uid=l.field_uid WHERE l.target_uid=$1 AND r.deleted_at IS NULL AND f.active AND m.active AND ($2::bigint=0 OR EXISTS(SELECT 1 FROM mx_workspace.module_permissions p JOIN mx_workspace.module_account_permissions g ON g.module_uid=p.module_uid AND g.user_uid=$3 WHERE p.module_uid=r.module_uid AND p.access_level=$2 AND p.can_read AND g.can_read)) AND ($2::bigint=0 OR coalesce(m.config->>'record_visibility','module')='module' OR r.creator_uid=$3) AND ($2::bigint=0 OR coalesce(f.config->>'access_scope','module')='module' OR (f.config->>'access_scope'='creator' AND r.creator_uid=$3)) ORDER BY m.name,r.uid,f.uid LIMIT 51 OFFSET $4")
            .bind(uid).bind(claims.access_level).bind(&claims.uid).bind(((page-1)*50)as i64).fetch_all(&mut *tx).await?;
        let more = rows.len() > 50;
        let mut items = Vec::new();
        let mut definitions = BTreeMap::<String, Vec<FieldDefinition>>::new();
        for r in rows.into_iter().take(50) {
            let source: String = r.try_get("module_uid")?;
            let record: String = r.try_get("uid")?;
            if !definitions.contains_key(&source) {
                definitions.insert(
                    source.clone(),
                    schema::fields(&mut tx, &source, false).await?,
                );
            }
            let (creator, _) = visible(&mut tx, claims, &source, &record, false).await?;
            let fields = &definitions[&source];
            let hidden = privacy::restricted(fields, creator == claims.uid, claims.access_level);
            let key = fields
                .iter()
                .find(|f| {
                    !matches!(
                        f.field_type.as_str(),
                        "attachments" | "relationship" | "lookup" | "rollup"
                    ) && !hidden.contains(&f.key)
                })
                .map(|f| f.key.as_str());
            let display = if let Some(key) = key {
                label(values(&mut tx, &record).await?.get(key))
            } else {
                "Record".into()
            };
            items.push(json!({"uid":record,"module_uid":source,"module_name":r.try_get::<String,_>("module_name")?,"relationship_label":r.try_get::<String,_>("label")?,"label":display}));
        }
        tx.commit().await?;
        Ok(json!({"items":items,"page":page,"has_next":more}))
    }
}
