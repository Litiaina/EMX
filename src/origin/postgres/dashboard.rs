use super::{
    Database, Error, Result,
    accounts::{actor, read_actor},
    modules::{can, event},
    query, schema,
};
use crate::{
    api::{
        modules::DEFAULT_MODULE_UID,
        mx::{calculated, schema::FieldDefinition},
        reports::{
            ActionRateRow, ContextFilter, ReportQuery, UserPerformanceQuery, UserPerformanceRow,
        },
    },
    middleware::auth::Claims,
};
use chrono::{NaiveDate, NaiveTime};
use futures::TryStreamExt;
use serde_json::{Value, json};
use sqlx_core::{query_builder::QueryBuilder, row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::Postgres;
use std::collections::HashMap;

type Tx<'a> = Transaction<'a, Postgres>;
const MAX_EXPORT_ROWS: usize = 100_000;
const MAX_CSV_BYTES: usize = 32 * 1024 * 1024;
const MAX_GROUPS: usize = 10_000;

fn invalid(message: &str) -> Error {
    Error::Validation(message.into())
}
fn present(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty())
}
fn module(q: &ReportQuery) -> &str {
    present(&q.module_uid).unwrap_or(DEFAULT_MODULE_UID)
}
fn date(value: &Option<String>) -> Result<Option<NaiveDate>> {
    present(value)
        .map(|v| {
            NaiveDate::parse_from_str(v, "%Y-%m-%d")
                .map_err(|_| invalid("Use YYYY-MM-DD for report dates."))
        })
        .transpose()
}
fn dates(
    from: &Option<String>,
    to: &Option<String>,
) -> Result<(Option<NaiveDate>, Option<NaiveDate>)> {
    let range = (date(from)?, date(to)?);
    if let (Some(from), Some(to)) = range
        && from > to
    {
        return Err(invalid(
            "The start date must come before or match the end date.",
        ));
    }
    Ok(range)
}
fn filters(q: &ReportQuery) -> Result<Vec<ContextFilter>> {
    let values: Vec<ContextFilter> = present(&q.filters)
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| invalid("Report filters must be a JSON array."))?
        .unwrap_or_default();
    if values.len() > 24 {
        return Err(invalid("Use at most 24 report filters."));
    }
    Ok(values)
}
fn field<'a>(fields: &'a [FieldDefinition], uid: &str, kind: &str) -> Result<&'a FieldDefinition> {
    let f = fields.iter().find(|f| f.uid == uid).ok_or_else(|| {
        invalid("A report field was removed or archived. Update the widget in Administration.")
    })?;
    if (kind == "scalar"
        && !matches!(
            f.field_type.as_str(),
            "attachments" | "relationship" | "lookup" | "rollup"
        )
        && !calculated::live(f, fields))
        || kind == f.field_type
    {
        Ok(f)
    } else {
        Err(invalid("Choose a compatible saved field for the report."))
    }
}
fn field_scope(f: &FieldDefinition) -> &str {
    f.config["access_scope"].as_str().unwrap_or("module")
}
fn push_record_scope(builder: &mut QueryBuilder<Postgres>, claims: &Claims, module: &str) {
    builder
        .push(" WHERE r.module_uid=")
        .push_bind(module.to_owned())
        .push(" AND r.deleted_at IS NULL");
    if claims.access_level != 0 {
        builder.push(" AND (coalesce(m.config->>'record_visibility','module')='module' OR r.creator_uid=")
            .push_bind(claims.uid.clone()).push(")");
    }
}
fn push_value(builder: &mut QueryBuilder<Postgres>, field: &FieldDefinition) {
    builder.push("coalesce((SELECT v.value #>> '{}' FROM mx_workspace.record_values v WHERE v.record_uid=r.uid AND v.field_uid=")
        .push_bind(field.uid.clone()).push("),'')");
}
fn push_attachment(builder: &mut QueryBuilder<Postgres>, field: &FieldDefinition) {
    builder.push("EXISTS(SELECT FROM mx_workspace.record_files f JOIN mx_origin.objects o ON o.uid=f.object_uid AND o.state='ready' WHERE f.record_uid=r.uid AND f.deleted_at IS NULL AND f.field_uid=")
        .push_bind(field.uid.clone()).push(")");
}
fn push_match(builder: &mut QueryBuilder<Postgres>, mode: &str, value: Option<&str>) -> Result<()> {
    match mode {
        "empty" => {
            builder.push(" = ''");
        }
        "nonempty" => {
            builder.push(" <> ''");
        }
        "equals" | "not_equals" | "contains" => {
            let needle = value.unwrap_or("").trim().to_owned();
            match mode {
                "contains" => {
                    builder
                        .push(" LIKE '%' || lower(")
                        .push_bind(needle)
                        .push(") || '%'");
                }
                _ => {
                    builder
                        .push(if mode == "equals" {
                            " = lower("
                        } else {
                            " <> lower("
                        })
                        .push_bind(needle)
                        .push(")");
                }
            }
        }
        _ => return Err(invalid("Choose a supported report match rule.")),
    }
    Ok(())
}
fn push_normalized_value(builder: &mut QueryBuilder<Postgres>, field: &FieldDefinition) {
    builder.push("lower(btrim(");
    push_value(builder, field);
    builder.push("))");
}
fn widget_query(widget: &Value) -> Result<ReportQuery> {
    let mut value = widget.clone();
    if let Some(filters) = value.get_mut("filters")
        && filters.is_array()
    {
        *filters = Value::String(filters.to_string());
    }
    serde_json::from_value(value)
        .map_err(|_| invalid("A dashboard widget has invalid report settings."))
}
fn validate_widget_config(config: &Value) -> Result<()> {
    let widgets = config["widgets"]
        .as_array()
        .ok_or_else(|| invalid("Dashboard configuration needs a widgets list."))?;
    if widgets.len() > 64 || config.to_string().len() > 256 * 1024 {
        return Err(invalid(
            "Dashboard configuration is limited to 64 widgets and 256 KiB.",
        ));
    }
    let mut ids = std::collections::HashSet::new();
    for widget in widgets {
        let id = widget["uid"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| invalid("Every widget needs an identifier."))?;
        if !ids.insert(id) || widget["title"].as_str().is_none_or(|v| v.trim().is_empty()) {
            return Err(invalid(
                "Dashboard widgets need distinct identifiers and a title.",
            ));
        }
        filters(&widget_query(widget)?)?;
    }
    Ok(())
}
impl Database {
    async fn dashboard_read(&self, claims: &Claims) -> Result<Tx<'_>> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        Ok(tx)
    }
    pub(crate) async fn dashboard_config(&self, claims: &Claims) -> Result<Value> {
        let mut tx = self.dashboard_read(claims).await?;
        let row = query(
            "SELECT revision,config,updated_at FROM mx_workspace.dashboard_config WHERE singleton",
        )
        .fetch_one(&mut *tx)
        .await?;
        let mut config = row.try_get::<Json<Value>, _>("config")?.0;
        if claims.access_level != 0 {
            let mut visible = Vec::new();
            let mut allowed = HashMap::new();
            for widget in config["widgets"].as_array().ok_or(Error::Identity)? {
                let widget_query = widget_query(widget)?;
                let module = module(&widget_query);
                let permitted = if let Some(value) = allowed.get(module) {
                    *value
                } else {
                    let value = can(&mut tx, claims, module, "report").await?;
                    allowed.insert(module.to_owned(), value);
                    value
                };
                if permitted {
                    visible.push(widget.clone());
                }
            }
            config["widgets"] = json!(visible);
            config["show_user_performance"] = json!(false);
        }
        tx.commit().await?;
        Ok(
            json!({"revision":row.try_get::<i64,_>("revision")?,"config":config,"updated_at":row.try_get::<i64,_>("updated_at")?}),
        )
    }
    pub(crate) async fn save_dashboard(&self, claims: &Claims, config: Value) -> Result<Value> {
        self.require_ready()?;
        validate_widget_config(&config)?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, true).await?;
        let revision:i64=query("UPDATE mx_workspace.dashboard_config SET config=$1, revision=revision+1, updated_at=$2 WHERE singleton RETURNING revision")
            .bind(Json(config)).bind(chrono::Utc::now().timestamp_millis()).fetch_one(&mut *tx).await?.try_get(0)?;
        event(
            &mut tx,
            claims,
            None,
            "dashboard.updated",
            json!({"revision":revision}),
        )
        .await?;
        tx.commit().await?;
        Ok(json!({"response":"dashboard configuration saved","revision":revision}))
    }
    pub(crate) async fn dashboard_revision(&self, claims: &Claims) -> Result<Value> {
        let mut tx = self.dashboard_read(claims).await?;
        let row=query("SELECT (SELECT sequence FROM mx_workspace.live_clock WHERE singleton) AS records_revision, (SELECT revision FROM mx_workspace.schema_meta WHERE singleton) AS schema_revision").fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(
            json!({"records_revision":row.try_get::<i64,_>("records_revision")?,"schema_revision":row.try_get::<i64,_>("schema_revision")?}),
        )
    }
    pub(crate) async fn dashboard_measure(
        &self,
        claims: &Claims,
        q: &ReportQuery,
    ) -> Result<Vec<ActionRateRow>> {
        let mut tx = self.dashboard_read(claims).await?;
        let module = module(q);
        if !can(&mut tx, claims, module, "report").await? {
            return Err(Error::Forbidden);
        }
        let fields = schema::fields(&mut tx, module, false).await?;
        let primary = present(&q.group_field_uid)
            .map(|v| field(&fields, v, "scalar"))
            .transpose()?;
        let secondary = present(&q.secondary_group_field_uid)
            .map(|v| field(&fields, v, "scalar"))
            .transpose()?;
        let date_field = present(&q.date_field_uid)
            .map(|v| field(&fields, v, "date"))
            .transpose()?;
        let attachment = present(&q.attachment_field_uid)
            .map(|v| field(&fields, v, "attachments"))
            .transpose()?;
        let mode = q
            .action_mode
            .as_deref()
            .unwrap_or("equals")
            .trim()
            .to_ascii_lowercase();
        let action = if attachment.is_some() || mode == "all" {
            None
        } else {
            Some(field(
                &fields,
                present(&q.action_field_uid)
                    .ok_or_else(|| invalid("Choose a field to measure."))?,
                "scalar",
            )?)
        };
        if matches!(mode.as_str(), "equals" | "not_equals")
            && action.is_some()
            && present(&q.action_value).is_none()
        {
            return Err(invalid("Enter a value for this match rule."));
        }
        let bucket = present(&q.time_bucket).map(str::to_ascii_lowercase);
        if secondary.is_some()
            && (primary.is_none() || primary.map(|f| &f.uid) == secondary.map(|f| &f.uid))
        {
            return Err(invalid("Choose two different grouping fields."));
        }
        if bucket.is_some() && (primary.is_some() || date_field.is_none()) {
            return Err(invalid(
                "Time grouping requires a date field without other grouping fields.",
            ));
        }
        let range = dates(&q.date_from, &q.date_to)?;
        let filters = filters(q)?;
        let mut used = vec![primary, secondary, date_field, attachment, action]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let mut conditions = Vec::new();
        for filter in filters {
            let (uid, kind) = match (
                present(&filter.field_uid),
                present(&filter.attachment_field_uid),
            ) {
                (Some(uid), None) => (uid, "scalar"),
                (None, Some(uid)) => (uid, "attachments"),
                _ => return Err(invalid("Choose one field for every report filter.")),
            };
            let f = field(&fields, uid, kind)?;
            used.push(f);
            conditions.push((f, filter));
        }
        if used.iter().any(|f| f.field_type == "attachments")
            && !can(&mut tx, claims, module, "attachments").await?
        {
            return Err(Error::Forbidden);
        }
        let mut sql = QueryBuilder::new(
            "SELECT group_name,count(*) AS total,count(*) FILTER (WHERE matched) AS actioned FROM (SELECT ",
        );
        if let Some(bucket) = &bucket {
            let pattern = match bucket.as_str() {
                "day" => "YYYY-MM-DD",
                "week" => "",
                "month" => "YYYY-MM",
                "quarter" => r#"YYYY-"Q"Q"#,
                "year" => "YYYY",
                _ => {
                    return Err(invalid(
                        "Choose day, week, month, quarter or year for time grouping.",
                    ));
                }
            };
            // Preserve the existing Monday-based %W convention, including week 00.
            if bucket == "week" {
                sql.push("to_char(ds.day,'YYYY')||'-W'||lpad(((extract(doy FROM ds.day)::int+7-extract(isodow FROM ds.day)::int)/7)::text,2,'0')");
            } else {
                sql.push("to_char(ds.day,").push_bind(pattern).push(")");
            }
        } else if let Some(primary) = primary {
            sql.push("coalesce(nullif(btrim(");
            push_value(&mut sql, primary);
            sql.push("),''),'Unspecified')");
            if let Some(secondary) = secondary {
                sql.push(" || ' / ' || coalesce(nullif(btrim(");
                push_value(&mut sql, secondary);
                sql.push("),''),'Unspecified')");
            }
        } else {
            sql.push("'All records'");
        }
        sql.push(" AS group_name, (");
        if let Some(f) = attachment {
            push_attachment(&mut sql, f);
        } else if let Some(f) = action {
            push_normalized_value(&mut sql, f);
            push_match(&mut sql, &mode, present(&q.action_value))?;
        } else {
            sql.push("true");
        }
        sql.push(") AS matched FROM mx_workspace.records r JOIN mx_workspace.modules m ON m.uid=r.module_uid");
        if let Some(f) = date_field {
            sql.push(" CROSS JOIN LATERAL (SELECT nullif(");
            push_value(&mut sql, f);
            sql.push(",'')::date AS day) ds");
        }
        push_record_scope(&mut sql, claims, module);
        if claims.access_level != 0 {
            if used
                .iter()
                .any(|f| !matches!(field_scope(f), "module" | "creator"))
            {
                sql.push(" AND false");
            }
            if used.iter().any(|f| field_scope(f) == "creator") {
                sql.push(" AND r.creator_uid=")
                    .push_bind(claims.uid.clone());
            }
        }
        if date_field.is_some() {
            if bucket.is_some() {
                sql.push(" AND ds.day IS NOT NULL");
            }
            if let Some(from) = range.0 {
                sql.push(" AND ds.day>=")
                    .push_bind(from.to_string())
                    .push("::date");
            }
            if let Some(to) = range.1 {
                sql.push(" AND ds.day<=")
                    .push_bind(to.to_string())
                    .push("::date");
            }
        }
        for (f, filter) in conditions {
            let op = filter.operator.trim().to_ascii_lowercase();
            sql.push(" AND ");
            if f.field_type == "attachments" {
                match op.as_str() {
                    "has" => {}
                    "missing" => {
                        sql.push("NOT ");
                    }
                    _ => return Err(invalid("Use has or missing for file filters.")),
                }
                push_attachment(&mut sql, f);
            } else {
                sql.push("EXISTS(SELECT FROM mx_workspace.record_values cv WHERE cv.record_uid=r.uid AND cv.field_uid=")
                    .push_bind(f.uid.clone()).push(" AND lower(btrim(cv.value #>> '{}'))");
                push_match(&mut sql, &op, present(&filter.value))?;
                sql.push(")");
            }
        }
        sql.push(") measured GROUP BY group_name ORDER BY ");
        if bucket.is_none() {
            sql.push("total DESC, ");
        }
        sql.push("lower(group_name COLLATE \"C\"), group_name COLLATE \"C\" LIMIT ")
            .push_bind(MAX_GROUPS as i64 + 1);
        let rows = sql.build().fetch_all(&mut *tx).await?;
        tx.commit().await?;
        if rows.len() > MAX_GROUPS {
            return Err(invalid(
                "This report has too many groups. Use filters or a broader grouping.",
            ));
        }
        rows.into_iter()
            .map(|r| {
                let total = r.try_get::<i64, _>("total")? as u64;
                let actioned = r.try_get::<i64, _>("actioned")? as u64;
                Ok(ActionRateRow {
                    group: r.try_get("group_name")?,
                    total,
                    actioned,
                    pending: total - actioned,
                    rate: actioned as f64 * 100.0 / total as f64,
                })
            })
            .collect()
    }
    pub(crate) async fn dashboard_performance(
        &self,
        claims: &Claims,
        q: &UserPerformanceQuery,
    ) -> Result<Vec<UserPerformanceRow>> {
        let mut tx = self.dashboard_read(claims).await?;
        if claims.access_level != 0 {
            return Err(Error::Forbidden);
        }
        let (from, to) = dates(&q.date_from, &q.date_to)?;
        let start = from.map(|d| d.and_time(NaiveTime::MIN).and_utc().timestamp_millis());
        let end = to.map(|d| d.and_time(NaiveTime::MIN).and_utc().timestamp_millis() + 86_400_000);
        let rows=query(r#"WITH activity AS (
            SELECT actor_uid,
              count(*) FILTER(WHERE success AND action='record.create') created,
              count(*) FILTER(WHERE success AND action='record.update') updated,
              count(*) FILTER(WHERE success AND action='attachment.upload') uploaded,
              count(*) FILTER(WHERE success AND action='record.delete') deleted,
              count(*) FILTER(WHERE success AND action='attachment.download') downloads,
              count(*) FILTER(WHERE success) successful,count(*) FILTER(WHERE NOT success) failed,
              count(DISTINCT target_uid) FILTER(WHERE target_type='record') touched,max(created_at) last_activity
            FROM mx_workspace.audit_log WHERE ($1::bigint IS NULL OR created_at >= $1)
              AND ($2::bigint IS NULL OR created_at < $2) GROUP BY actor_uid
            ) SELECT u.uid,u.name,u.email,coalesce(a.created,0),coalesce(a.updated,0),coalesce(a.uploaded,0),
              coalesce(a.deleted,0),coalesce(a.downloads,0),coalesce(a.successful,0) AS successful,
              coalesce(a.failed,0),coalesce(a.touched,0),coalesce(a.last_activity,0)
            FROM mx_workspace.users u LEFT JOIN activity a ON a.actor_uid=u.uid
            ORDER BY successful DESC, lower(u.name COLLATE "C"),u.uid"#)
            .bind(start).bind(end).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        rows.into_iter()
            .map(|r| {
                Ok(UserPerformanceRow {
                    actor_uid: r.try_get(0)?,
                    actor_name: r.try_get(1)?,
                    actor_email: r.try_get(2)?,
                    records_created: r.try_get::<i64, _>(3)? as u64,
                    records_updated: r.try_get::<i64, _>(4)? as u64,
                    attachments_uploaded: r.try_get::<i64, _>(5)? as u64,
                    records_deleted: r.try_get::<i64, _>(6)? as u64,
                    attachment_downloads: r.try_get::<i64, _>(7)? as u64,
                    successful_actions: r.try_get::<i64, _>(8)? as u64,
                    failed_actions: r.try_get::<i64, _>(9)? as u64,
                    unique_records_touched: r.try_get::<i64, _>(10)? as u64,
                    last_activity: r.try_get(11)?,
                })
            })
            .collect()
    }
    pub(crate) async fn dashboard_data_export(
        &self,
        claims: &Claims,
        q: &ReportQuery,
        attachments: bool,
    ) -> Result<Vec<u8>> {
        let mut tx = self.dashboard_read(claims).await?;
        let module = module(q);
        if !can(&mut tx, claims, module, "report").await? {
            return Err(Error::Forbidden);
        }
        let may_read_files = can(&mut tx, claims, module, "attachments").await?;
        if attachments && !may_read_files {
            return Err(Error::Forbidden);
        }
        let mut csv = ReportCsv::new();
        if attachments {
            csv.row([
                "record_uid",
                "attachment_field_uid",
                "attachment_field",
                "file_name",
                "mime_type",
                "bytes",
                "attachment_uid",
                "created_at_ms",
            ])?;
            let mut sql = QueryBuilder::new(
                "SELECT r.uid,f.field_uid,f.field_label,f.file_name,o.content_type,o.total_bytes,f.uid,f.created_at FROM mx_workspace.records r JOIN mx_workspace.modules m ON m.uid=r.module_uid JOIN mx_workspace.record_files f ON f.record_uid=r.uid AND f.deleted_at IS NULL JOIN mx_workspace.fields field ON field.uid=f.field_uid JOIN mx_origin.objects o ON o.uid=f.object_uid AND o.state='ready'",
            );
            push_record_scope(&mut sql, claims, module);
            if claims.access_level != 0 {
                sql.push(" AND (coalesce(field.config->>'access_scope','module')='module' OR (field.config->>'access_scope'='creator' AND r.creator_uid=").push_bind(claims.uid.clone()).push("))");
            }
            sql.push(" ORDER BY r.id,f.created_at,f.uid LIMIT ")
                .push_bind(MAX_EXPORT_ROWS as i64 + 1);
            let mut rows = sql.build().fetch(&mut *tx);
            while let Some(r) = rows.try_next().await? {
                csv.row([
                    r.try_get::<String, _>(0)?,
                    r.try_get(1)?,
                    r.try_get(2)?,
                    r.try_get(3)?,
                    r.try_get(4)?,
                    r.try_get::<i64, _>(5)?.to_string(),
                    r.try_get(6)?,
                    r.try_get::<i64, _>(7)?.to_string(),
                ])?;
            }
        } else {
            let fields = schema::fields(&mut tx, module, false).await?;
            let scalar = fields.iter().filter(|f| {
                !matches!(
                    f.field_type.as_str(),
                    "attachments" | "relationship" | "lookup" | "rollup"
                ) && !calculated::live(f, &fields)
            });
            let file_fields = fields.iter().filter(|f| f.field_type == "attachments");
            let fields = scalar
                .chain(file_fields)
                .filter(|f| {
                    claims.access_level == 0 || matches!(field_scope(f), "module" | "creator")
                })
                .collect::<Vec<_>>();
            let mut header = vec!["record_uid".to_string()];
            header.extend(fields.iter().map(|f| {
                if f.field_type == "attachments" {
                    format!("{} [Files]", f.label)
                } else {
                    f.label.clone()
                }
            }));
            header.extend(["attachment_count".into(), "attachment_bytes".into()]);
            csv.row(header)?;
            let mut sql = QueryBuilder::new(
                "SELECT r.uid,r.creator_uid, coalesce((SELECT jsonb_object_agg(v.field_uid,v.value #>> '{}') FROM mx_workspace.record_values v WHERE v.record_uid=r.uid),'{}') AS vals",
            );
            if may_read_files {
                sql.push(", file_info.data");
            } else {
                sql.push(", '[]'::jsonb AS data");
            }
            sql.push(
                " FROM mx_workspace.records r JOIN mx_workspace.modules m ON m.uid=r.module_uid",
            );
            if may_read_files {
                sql.push(" CROSS JOIN LATERAL (SELECT coalesce(jsonb_agg(jsonb_build_array(f.field_uid,f.file_name,o.total_bytes) ORDER BY f.created_at,f.uid),'[]') AS data FROM mx_workspace.record_files f JOIN mx_workspace.fields field ON field.uid=f.field_uid JOIN mx_origin.objects o ON o.uid=f.object_uid AND o.state='ready' WHERE f.record_uid=r.uid AND f.deleted_at IS NULL");
                if claims.access_level != 0 {
                    sql.push(" AND (coalesce(field.config->>'access_scope','module')='module' OR (field.config->>'access_scope'='creator' AND r.creator_uid=").push_bind(claims.uid.clone()).push("))");
                }
                sql.push(") file_info");
            }
            push_record_scope(&mut sql, claims, module);
            sql.push(" ORDER BY r.id LIMIT ")
                .push_bind(MAX_EXPORT_ROWS as i64 + 1);
            let mut rows = sql.build().fetch(&mut *tx);
            while let Some(r) = rows.try_next().await? {
                let values = r.try_get::<Json<HashMap<String, String>>, _>("vals")?.0;
                let files = r.try_get::<Json<Vec<(String, String, u64)>>, _>("data")?.0;
                let creator: String = r.try_get("creator_uid")?;
                let mut row = vec![r.try_get::<String, _>("uid")?];
                for f in &fields {
                    let value = if claims.access_level != 0
                        && field_scope(f) == "creator"
                        && creator != claims.uid
                    {
                        String::new()
                    } else if f.field_type == "attachments" {
                        files
                            .iter()
                            .filter(|(uid, _, _)| uid == &f.uid)
                            .map(|(_, name, _)| name.as_str())
                            .collect::<Vec<_>>()
                            .join(" | ")
                    } else {
                        values.get(&f.uid).cloned().unwrap_or_default()
                    };
                    row.push(value);
                }
                row.push(files.len().to_string());
                row.push(
                    files
                        .iter()
                        .fold(0u64, |size, (_, _, bytes)| size.saturating_add(*bytes))
                        .to_string(),
                );
                csv.row(row)?;
            }
        }
        tx.commit().await?;
        csv.finish()
    }
}

pub(crate) struct ReportCsv {
    writer: csv::Writer<Vec<u8>>,
    rows: usize,
}
impl ReportCsv {
    pub(crate) fn new() -> Self {
        Self {
            writer: csv::Writer::from_writer(Vec::new()),
            rows: 0,
        }
    }
    pub(crate) fn row(&mut self, items: impl IntoIterator<Item = impl AsRef<str>>) -> Result<()> {
        if self.rows > MAX_EXPORT_ROWS {
            return Err(invalid("Export is limited to 100,000 data rows."));
        }
        self.writer
            .write_record(items.into_iter().map(|item| {
                let value = item.as_ref();
                if value.trim_start().starts_with(['=', '+', '-', '@'])
                    && value.trim().parse::<f64>().is_err()
                {
                    format!("'{value}")
                } else {
                    value.to_owned()
                }
            }))
            .map_err(|_| Error::Identity)?;
        self.writer.flush().map_err(|_| Error::Identity)?;
        if self.writer.get_ref().len() > MAX_CSV_BYTES {
            return Err(invalid("This CSV exceeds 32 MiB. Export a smaller report."));
        }
        self.rows += 1;
        Ok(())
    }
    pub(crate) fn finish(self) -> Result<Vec<u8>> {
        self.writer.into_inner().map_err(|_| Error::Identity)
    }
}
