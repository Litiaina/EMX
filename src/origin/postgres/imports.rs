//! Spreadsheet imports use the native record transaction and hold one job row
//! across each processing batch. A saved record and its import receipt commit together.
use super::{
    Database, Error, Result,
    accounts::read_actor,
    modules::{can, event},
    query,
    records::{CreateSource, SaveRecord, admission, prepare_create},
    schema,
};
use crate::{
    api::mx::{
        import_mapping::{Configuration, Mapping, convert, writable},
        import_parser::{Cell, Sheet},
        privacy,
        records::DynamicRecordRequest,
        schema::FieldDefinition,
    },
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{acquire::Acquire, row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::{PgRow, Postgres};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};
use uuid::Uuid;

type Tx<'a> = Transaction<'a, Postgres>;
type Values = BTreeMap<String, Value>;

const JOB: &str = "SELECT uid,filename,state,sheets,config,created_at,total,imported,failed FROM mx_workspace.import_jobs";
const PAGE: i64 = 20;

fn view_job(row: &PgRow) -> Result<Value> {
    let total: i32 = row.try_get("total")?;
    let imported: i32 = row.try_get("imported")?;
    let failed: i32 = row.try_get("failed")?;
    Ok(json!({
        "uid":row.try_get::<Uuid,_>("uid")?, "filename":row.try_get::<String,_>("filename")?,
        "state":row.try_get::<String,_>("state")?, "sheets":row.try_get::<Json<Value>,_>("sheets")?.0,
        "config":row.try_get::<Json<Value>,_>("config")?.0, "created_at":row.try_get::<i64,_>("created_at")?,
        "total":total, "processed":imported+failed, "imported":imported, "failed":failed,
        "pending":total-imported-failed
    }))
}

async fn access(tx: &mut Tx<'_>, claims: &Claims, module: &str, write: bool) -> Result<()> {
    if write {
        admission(tx, claims, module, "create").await?;
    } else {
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut **tx)
            .await?;
        read_actor(tx, claims).await?;
        if !claims.can_write_records() || !can(tx, claims, module, "create").await? {
            return Err(Error::Forbidden);
        }
    }
    if !can(tx, claims, module, "read").await? {
        return Err(Error::Forbidden);
    }
    Ok(())
}

async fn owned(
    tx: &mut Tx<'_>,
    claims: &Claims,
    module: &str,
    uid: Uuid,
    write: bool,
) -> Result<PgRow> {
    access(tx, claims, module, write).await?;
    let lock = if write { " FOR UPDATE" } else { "" };
    query(&format!(
        "{JOB} WHERE uid=$1 AND module_uid=$2 AND actor_uid=$3{lock}"
    ))
    .bind(uid)
    .bind(module)
    .bind(&claims.uid)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(Error::NotFound)
}

async fn diagnostics(tx: &mut Tx<'_>, uid: Uuid, mut job: Value) -> Result<Value> {
    let summary = query(
        "SELECT
        count(*) FILTER (WHERE state='pending' AND errors='[]') AS ready,
        count(*) FILTER (WHERE errors<>'[]') AS invalid
        FROM mx_workspace.import_rows WHERE job_uid=$1 AND state IN ('pending','failed')",
    )
    .bind(uid)
    .fetch_one(&mut **tx)
    .await?;
    let rows = query(
        "SELECT item->>'field' AS field,item->>'message' AS message,
        count(DISTINCT (r.sheet,r.source_row)) AS affected
        FROM mx_workspace.import_rows r CROSS JOIN LATERAL jsonb_array_elements(r.errors) AS item
        WHERE r.job_uid=$1 AND r.state IN ('pending','failed') AND r.errors<>'[]'
        GROUP BY 1,2 ORDER BY affected DESC,1,2 LIMIT 8",
    )
    .bind(uid)
    .fetch_all(&mut **tx)
    .await?;
    let issues = rows.iter().map(|row| Ok(json!({
        "field":row.try_get::<String,_>("field")?, "message":row.try_get::<String,_>("message")?,
        "rows":row.try_get::<i64,_>("affected")?
    }))).collect::<Result<Vec<_>>>()?;
    job["validation"] = json!({"ready":summary.try_get::<i64,_>("ready")?,
        "invalid":summary.try_get::<i64,_>("invalid")?,"issues":issues});
    Ok(job)
}

fn row_error(error: Error) -> Result<Value> {
    let message = match error {
        Error::Validation(message) | Error::Duplicate(message) => message,
        Error::NotFound => "A linked record is unavailable or you do not have access to it.".into(),
        other => return Err(other),
    };
    Ok(json!({"field":"Record validation","message":message}))
}

fn mapped_row(
    cells: &BTreeMap<u32, Cell>,
    columns: &[(&crate::api::mx::import_mapping::Column, &FieldDefinition)],
    previous: &mut BTreeMap<u32, Cell>,
) -> Option<(Values, Vec<Value>)> {
    let mut values = BTreeMap::new();
    let mut errors = Vec::new();
    let mut populated = false;
    for (column, field) in columns {
        let raw = cells
            .get(&column.column)
            .filter(|c| !c.text.trim().is_empty());
        if let Some(cell) = raw {
            previous.insert(column.column, cell.clone());
            populated = true;
        }
        let cell = raw.or_else(|| {
            column
                .fill_down
                .then(|| previous.get(&column.column))
                .flatten()
        });
        let blank = Cell::default();
        let cell = cell.unwrap_or(&blank);
        match convert(cell, field, &column.date_format) {
            Ok(value) => {
                values.insert(column.key.clone(), value);
            }
            Err(message) => errors.push(json!({
                "field":field.label,"column":column.column,"message":message,"value":cell.text
            })),
        }
    }
    populated.then_some((values, errors))
}

fn mapping_fields<'a>(
    mapping: &'a Mapping,
    fields: &'a [FieldDefinition],
    claims: &Claims,
) -> Result<
    Vec<(
        &'a crate::api::mx::import_mapping::Column,
        &'a FieldDefinition,
    )>,
> {
    if mapping.header_row == 0
        || mapping.first_data_row <= mapping.header_row
        || mapping.columns.is_empty()
        || mapping.columns.len() > 512
    {
        return Err(Error::Validation(
            "Choose a header row, a later first data row, and at least one column mapping.".into(),
        ));
    }
    let mut keys = BTreeSet::new();
    let mut numbers = BTreeSet::new();
    mapping.columns.iter().map(|column| {
        let field = fields.iter().find(|f| f.key == column.key && writable(f)
            && privacy::field_allowed(f, true, claims.access_level));
        let Some(field) = field.filter(|_| {
            (1..=512).contains(&column.column) && numbers.insert(column.column) && keys.insert(&column.key)
        }) else {
            return Err(Error::Validation("Map each column once to a distinct field you can write. Automatic and attachment fields cannot be imported.".into()));
        };
        if !matches!(column.date_format.as_str(), "" | "iso" | "dmy" | "mdy" | "mdy-short-dot" | "month-long" | "month-short") {
            return Err(Error::Validation("Unknown date format.".into()));
        }
        Ok((column, field))
    }).collect()
}

pub(crate) struct Source {
    pub uid: Uuid,
    pub filename: String,
    pub fingerprint: String,
    pub sheets: Vec<Sheet>,
}

#[derive(serde::Deserialize)]
pub(crate) struct Correction {
    pub sheet: i32,
    pub row: i32,
    pub values: Values,
}

async fn run_row(
    tx: &mut Tx<'_>,
    claims: &Claims,
    module: &str,
    fields: &[FieldDefinition],
    operation: Uuid,
    values: Values,
) -> Result<(Option<String>, Vec<Value>)> {
    let mut row = tx.begin().await?;
    let request = DynamicRecordRequest {
        values,
        operation_uid: Some(operation.to_string()),
        base_revision: None,
    };
    match Database::create_admitted_record(
        &mut row,
        claims,
        module,
        request,
        CreateSource::Import(fields),
    )
    .await
    {
        Ok(SaveRecord::Saved { uid, .. }) => {
            row.commit().await?;
            Ok((Some(uid), Vec::new()))
        }
        Ok(SaveRecord::Conflict { .. }) => Err(Error::Configuration("unexpected create result")),
        Err(error) => {
            row.rollback().await?;
            Ok((None, vec![row_error(error)?]))
        }
    }
}

async fn advance(tx: &mut Tx<'_>, uid: Uuid, imported: i32, failed: i32) -> Result<Value> {
    let row = query(
        "UPDATE mx_workspace.import_jobs
        SET imported=imported+$2, failed=failed+$3,
            state=CASE WHEN imported+$2+failed+$3=total THEN 'completed' ELSE 'paused' END
        WHERE uid=$1 RETURNING uid,filename,state,sheets,config,created_at,total,imported,failed",
    )
    .bind(uid)
    .bind(imported)
    .bind(failed)
    .fetch_one(&mut **tx)
    .await?;
    view_job(&row)
}

impl Database {
    pub(crate) async fn check_import_access(&self, claims: &Claims, module: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        access(&mut tx, claims, module, false).await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn store_import(
        &self,
        claims: &Claims,
        module: &str,
        source: Source,
    ) -> Result<Value> {
        let Source {
            uid,
            filename,
            fingerprint,
            sheets,
        } = source;
        let metadata: Vec<_> = sheets.iter().enumerate().map(|(index, sheet)| {
            let sample: Vec<_> = sheet.rows.iter().take(12).map(|row| {
                let cells = row.cells.iter().map(|(key,cell)| (*key,Cell {
                    text: cell.text.chars().take(256).collect(), kind: cell.kind.clone(),
                })).collect::<BTreeMap<_,_>>();
                json!({"row":row.row,"cells":cells})
            }).collect();
            json!({"index":index,"name":sheet.name,"row_count":sheet.rows.len(),"error":sheet.error,
                "sample":sample,"columns":sheet.rows.iter().flat_map(|r|r.cells.keys()).copied().max().unwrap_or(0)})
        }).collect();
        let mut tx = self.pool.begin().await?;
        access(&mut tx, claims, module, true).await?;
        let inserted = query(
            "INSERT INTO mx_workspace.import_jobs
            (uid,module_uid,actor_uid,filename,fingerprint,sheets,created_at)
            VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT(uid) DO NOTHING",
        )
        .bind(uid)
        .bind(module)
        .bind(&claims.uid)
        .bind(filename)
        .bind(&fingerprint)
        .bind(Json(metadata))
        .bind(chrono::Utc::now().timestamp())
        .execute(&mut *tx)
        .await?;
        if inserted.rows_affected() == 0 {
            let existing = query(
                "SELECT fingerprint FROM mx_workspace.import_jobs
                WHERE uid=$1 AND module_uid=$2 AND actor_uid=$3 FOR UPDATE",
            )
            .bind(uid)
            .bind(module)
            .bind(&claims.uid)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Error::Conflict(
                "This import ID is already in use. Start a new import.",
            ))?;
            if existing.try_get::<String, _>("fingerprint")? != fingerprint {
                return Err(Error::Conflict(
                    "This import ID belongs to a different file. Start a new import.",
                ));
            }
        } else {
            for (sheet, data) in sheets.iter().enumerate() {
                for chunk in data.rows.chunks(256) {
                    let rows = chunk.iter().map(|row|json!({
                        "source_row":row.row,"cells":row.cells,"operation_uid":Uuid::new_v4()
                    })).collect::<Vec<_>>();
                    query("INSERT INTO mx_workspace.import_rows(job_uid,sheet,source_row,cells,operation_uid)
                        SELECT $1,$2,r.source_row,r.cells,r.operation_uid
                        FROM jsonb_to_recordset($3) r(source_row integer,cells jsonb,operation_uid uuid)")
                        .bind(uid).bind(sheet as i32).bind(Json(rows)).execute(&mut *tx).await?;
                }
            }
        }
        let row = query(&format!("{JOB} WHERE uid=$1"))
            .bind(uid)
            .fetch_one(&mut *tx)
            .await?;
        let response = view_job(&row)?;
        tx.commit().await?;
        Ok(response)
    }

    pub(crate) async fn import_history(
        &self,
        claims: &Claims,
        module: &str,
        page: u32,
    ) -> Result<Value> {
        let mut tx = self.pool.begin().await?;
        access(&mut tx, claims, module, false).await?;
        let total: i64 = query(
            "SELECT count(*) FROM mx_workspace.import_jobs WHERE module_uid=$1 AND actor_uid=$2",
        )
        .bind(module)
        .bind(&claims.uid)
        .fetch_one(&mut *tx)
        .await?
        .try_get(0)?;
        let rows = query(&format!("{JOB} WHERE module_uid=$1 AND actor_uid=$2 ORDER BY created_at DESC,uid LIMIT $3 OFFSET $4"))
            .bind(module).bind(&claims.uid).bind(PAGE).bind(i64::from(page-1)*PAGE)
            .fetch_all(&mut *tx).await?;
        let jobs = rows.iter().map(view_job).collect::<Result<Vec<_>>>()?;
        tx.commit().await?;
        Ok(json!({"jobs":jobs,"total":total,"page":page,"limit":PAGE}))
    }

    pub(crate) async fn import_detail(
        &self,
        claims: &Claims,
        module: &str,
        uid: Uuid,
    ) -> Result<Value> {
        let mut tx = self.pool.begin().await?;
        let job = view_job(&owned(&mut tx, claims, module, uid, false).await?)?;
        let result = diagnostics(&mut tx, uid, job).await?;
        tx.commit().await?;
        Ok(result)
    }

    pub(crate) async fn configure_import(
        &self,
        claims: &Claims,
        module: &str,
        uid: Uuid,
        config: Configuration,
    ) -> Result<Value> {
        let mut tx = self.pool.begin().await?;
        let job = owned(&mut tx, claims, module, uid, true).await?;
        if job.try_get::<i32, _>("imported")? > 0 {
            return Err(Error::Conflict(
                "An import with saved records cannot be remapped. Correct failed rows instead.",
            ));
        }
        if !(1..=128).contains(&config.sheets.len()) {
            return Err(Error::Validation("Select at least one sheet.".into()));
        }
        let metadata: Json<Vec<Value>> = job.try_get("sheets")?;
        let fields = schema::fields(&mut tx, module, false).await?;
        let mut indexes = BTreeSet::new();
        let mut selected = Vec::with_capacity(config.sheets.len());
        for mapping in &config.sheets {
            if !indexes.insert(mapping.index) || mapping.index as usize >= metadata.0.len() {
                return Err(Error::Validation(
                    "Select distinct sheets from this workbook.".into(),
                ));
            }
            if metadata.0[mapping.index as usize]["error"].is_string() {
                return Err(Error::Validation("This sheet could not be prepared. Correct the reported issue or choose another sheet.".into()));
            }
            selected.push((mapping, mapping_fields(mapping, &fields, claims)?));
        }
        query(
            "UPDATE mx_workspace.import_rows SET state='excluded',mapped_values='{}',errors='[]'
            WHERE job_uid=$1 AND state<>'excluded'",
        )
        .bind(uid)
        .execute(&mut *tx)
        .await?;
        let mut total = 0i32;
        for (mapping, columns) in selected {
            let Some(mut after) = i32::try_from(mapping.first_data_row - 1).ok() else {
                continue;
            };
            let mut previous = BTreeMap::new();
            loop {
                let source = query(
                    "SELECT source_row,cells FROM mx_workspace.import_rows
                    WHERE job_uid=$1 AND sheet=$2 AND source_row>$3 ORDER BY source_row LIMIT 128",
                )
                .bind(uid)
                .bind(mapping.index as i32)
                .bind(after)
                .fetch_all(&mut *tx)
                .await?;
                if source.is_empty() {
                    break;
                }
                let mut updates = Vec::new();
                for row in source {
                    after = row.try_get("source_row")?;
                    let Json(cells) = row.try_get("cells")?;
                    let Some((values, mut errors)) = mapped_row(&cells, &columns, &mut previous)
                    else {
                        continue;
                    };
                    if errors.is_empty()
                        && let Err(error) =
                            prepare_create(&mut tx, claims, &fields, values.clone(), false).await
                    {
                        errors.push(row_error(error)?);
                    }
                    updates
                        .push(json!({"source_row":after,"mapped_values":values,"errors":errors}));
                }
                if !updates.is_empty() {
                    let changed = query("UPDATE mx_workspace.import_rows r SET
                        state='pending',mapped_values=s.mapped_values,errors=s.errors
                        FROM jsonb_to_recordset($3) s(source_row integer,mapped_values jsonb,errors jsonb)
                        WHERE r.job_uid=$1 AND r.sheet=$2 AND r.source_row=s.source_row")
                        .bind(uid).bind(mapping.index as i32).bind(Json(updates)).execute(&mut *tx).await?;
                    total += changed.rows_affected() as i32;
                }
            }
        }
        if total == 0 {
            return Err(Error::Validation(
                "No populated mapped rows were found after the chosen first data rows.".into(),
            ));
        }
        let row = query("UPDATE mx_workspace.import_jobs SET config=$2,state='ready',total=$3,failed=0
            WHERE uid=$1 RETURNING uid,filename,state,sheets,config,created_at,total,imported,failed")
            .bind(uid).bind(Json(config)).bind(total).fetch_one(&mut *tx).await?;
        let result = diagnostics(&mut tx, uid, view_job(&row)?).await?;
        tx.commit().await?;
        Ok(result)
    }

    pub(crate) async fn import_rows(
        &self,
        claims: &Claims,
        module: &str,
        uid: Uuid,
        page: u32,
        state: &str,
        sheet: Option<i32>,
    ) -> Result<Value> {
        if !matches!(
            state,
            "pending" | "failed" | "imported" | "source" | "issues"
        ) {
            return Err(Error::Validation(
                "Choose pending, failed, imported, source or preview issues.".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        owned(&mut tx, claims, module, uid, false).await?;
        let filter =
            "FROM mx_workspace.import_rows WHERE job_uid=$1 AND ($3::int IS NULL OR sheet=$3)
            AND (state=$2 OR ($2='issues' AND state IN ('pending','failed') AND errors<>'[]'))";
        let total: i64 = query(&format!("SELECT count(*) {filter}"))
            .bind(uid)
            .bind(state)
            .bind(sheet)
            .fetch_one(&mut *tx)
            .await?
            .try_get(0)?;
        let rows = query(&format!(
            "SELECT sheet,source_row,cells,mapped_values,errors,record_uid
            {filter} ORDER BY sheet,source_row LIMIT $4 OFFSET $5"
        ))
        .bind(uid)
        .bind(state)
        .bind(sheet)
        .bind(PAGE)
        .bind(i64::from(page - 1) * PAGE)
        .fetch_all(&mut *tx)
        .await?;
        let fields = if state == "pending" {
            schema::fields(&mut tx, module, false).await?
        } else {
            Vec::new()
        };
        let mut result = Vec::with_capacity(rows.len());
        for row in rows {
            let Json(values): Json<Values> = row.try_get("mapped_values")?;
            let mut result_row = json!({"sheet":row.try_get::<i32,_>("sheet")?,"row":row.try_get::<i32,_>("source_row")?,
                "cells":row.try_get::<Json<Value>,_>("cells")?.0,"values":values,
                "errors":row.try_get::<Json<Value>,_>("errors")?.0,"record_uid":row.try_get::<Option<String>,_>("record_uid")?});
            if state == "pending" && result_row["errors"].as_array().is_some_and(Vec::is_empty) {
                match prepare_create(&mut tx, claims, &fields, values, false).await {
                    Ok((prepared, _)) => result_row["preview_values"] = json!(prepared),
                    Err(error) => {
                        row_error(error)?;
                    }
                }
            }
            result.push(result_row);
        }
        tx.commit().await?;
        Ok(json!({"rows":result,"total":total,"page":page,"limit":PAGE}))
    }

    pub(crate) async fn process_import(
        &self,
        claims: &Claims,
        module: &str,
        uid: Uuid,
    ) -> Result<Value> {
        let mut tx = self.pool.begin().await?;
        let job = owned(&mut tx, claims, module, uid, true).await?;
        match job.try_get::<String, _>("state")?.as_str() {
            "draft" => {
                return Err(Error::Validation(
                    "Map the columns and preview before starting this import.".into(),
                ));
            }
            "completed" => {
                let value = view_job(&job)?;
                tx.commit().await?;
                return Ok(value);
            }
            _ => {}
        }
        let pending = query("SELECT sheet,source_row,mapped_values,errors,operation_uid
            FROM mx_workspace.import_rows WHERE job_uid=$1 AND state='pending' ORDER BY sheet,source_row LIMIT $2")
            .bind(uid).bind(PAGE).fetch_all(&mut *tx).await?;
        let fields = schema::fields(&mut tx, module, false).await?;
        let mut imported = 0;
        let mut failed = 0;
        let mut latest = None;
        let started = Instant::now();
        for (index, row) in pending.into_iter().enumerate() {
            if index > 0 && started.elapsed() >= Duration::from_secs(1) {
                break;
            }
            let Json(errors): Json<Vec<Value>> = row.try_get("errors")?;
            let (record, errors) = if errors.is_empty() {
                run_row(
                    &mut tx,
                    claims,
                    module,
                    &fields,
                    row.try_get("operation_uid")?,
                    row.try_get::<Json<Values>, _>("mapped_values")?.0,
                )
                .await?
            } else {
                (None, errors)
            };
            let state = if record.is_some() {
                imported += 1;
                latest.clone_from(&record);
                "imported"
            } else {
                failed += 1;
                "failed"
            };
            query(
                "UPDATE mx_workspace.import_rows SET state=$4,record_uid=$5,errors=$6
                WHERE job_uid=$1 AND sheet=$2 AND source_row=$3",
            )
            .bind(uid)
            .bind(row.try_get::<i32, _>("sheet")?)
            .bind(row.try_get::<i32, _>("source_row")?)
            .bind(state)
            .bind(record)
            .bind(Json(errors))
            .execute(&mut *tx)
            .await?;
        }
        if let Some(record) = latest {
            event(
                &mut tx,
                claims,
                None,
                "record.imported",
                json!({"module_uid":module,"record_uid":record}),
            )
            .await?;
        }
        let response = advance(&mut tx, uid, imported, failed).await?;
        tx.commit().await?;
        Ok(response)
    }

    pub(crate) async fn retry_import(
        &self,
        claims: &Claims,
        module: &str,
        uid: Uuid,
        correction: Correction,
    ) -> Result<Value> {
        let mut tx = self.pool.begin().await?;
        owned(&mut tx, claims, module, uid, true).await?;
        let row = query(
            "SELECT state,mapped_values,record_uid FROM mx_workspace.import_rows
            WHERE job_uid=$1 AND sheet=$2 AND source_row=$3",
        )
        .bind(uid)
        .bind(correction.sheet)
        .bind(correction.row)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::NotFound)?;
        match row.try_get::<String, _>("state")?.as_str() {
            "imported" => {
                if row.try_get::<Json<Values>, _>("mapped_values")?.0 != correction.values {
                    return Err(Error::Conflict(
                        "This row is already saved with different values. Refresh the import log.",
                    ));
                }
                let result = json!({"record_uid":row.try_get::<String,_>("record_uid")?});
                tx.commit().await?;
                return Ok(result);
            }
            "failed" => {}
            _ => {
                return Err(Error::Validation(
                    "Only a failed row can be corrected.".into(),
                ));
            }
        }
        let fields = schema::fields(&mut tx, module, false).await?;
        let operation = Uuid::new_v4();
        let (record, errors) = run_row(
            &mut tx,
            claims,
            module,
            &fields,
            operation,
            correction.values.clone(),
        )
        .await?;
        let state = if record.is_some() {
            "imported"
        } else {
            "failed"
        };
        query("UPDATE mx_workspace.import_rows SET state=$4,mapped_values=$5,errors=$6,operation_uid=$7,record_uid=$8
            WHERE job_uid=$1 AND sheet=$2 AND source_row=$3")
            .bind(uid).bind(correction.sheet).bind(correction.row).bind(state).bind(Json(correction.values))
            .bind(Json(&errors)).bind(operation).bind(&record).execute(&mut *tx).await?;
        if let Some(record) = &record {
            event(
                &mut tx,
                claims,
                None,
                "record.imported",
                json!({"module_uid":module,"record_uid":record}),
            )
            .await?;
            advance(&mut tx, uid, 1, -1).await?;
        }
        tx.commit().await?;
        match record {
            Some(record_uid) => Ok(json!({"record_uid":record_uid})),
            None => Err(Error::Validation(
                errors
                    .iter()
                    .filter_map(|error| error["message"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            )),
        }
    }

    pub(crate) async fn discard_import(
        &self,
        claims: &Claims,
        module: &str,
        uid: Uuid,
    ) -> Result<Value> {
        let mut tx = self.pool.begin().await?;
        owned(&mut tx, claims, module, uid, true).await?;
        query("DELETE FROM mx_workspace.import_jobs WHERE uid=$1")
            .bind(uid)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(
            json!({"response":"Import source and log removed. Saved records and version history are retained."}),
        )
    }
}
