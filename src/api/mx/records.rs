#[cfg(test)]
use crate::api::mx::model::FileAttachment;
use std::collections::{BTreeMap, HashMap};

#[cfg(test)]
use rusqlite::OptionalExtension;
use rusqlite::{params, params_from_iter, types::Value as SqlValue};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::api::{
    lifecycle::{capture_record_version, ensure_record_lifecycle_schema},
    mx::schema::{FieldDefinition, ensure_dynamic_schema, field_map_by_key, load_module_fields_db},
    notifications::queue_record_activity,
    operations::{self, ClientOperation},
};

#[cfg(test)]
const MAX_PAGE_LIMIT: usize = 256;

#[path = "record_windows.rs"]
mod windows;

#[derive(Debug, Deserialize, Clone, Default)]
pub struct DynamicListQuery {
    #[cfg(test)]
    #[serde(skip)]
    pub(crate) actor_uid: Option<String>,
    #[cfg(test)]
    #[serde(skip)]
    pub(crate) actor_level: i64,
    pub page: Option<usize>,
    pub limit: Option<usize>,
    pub q: Option<String>,

    #[serde(rename = "match")]
    pub match_mode: Option<String>,

    // JSON object: {"field_key":"value", ...}
    pub filters: Option<String>,

    pub attachments: Option<String>,
    pub sort_by: Option<String>,
    pub sort_dir: Option<String>,
    // Opt-in keyset navigation; numbered pages remain backwards compatible.
    pub window: Option<String>,
    pub cursor: Option<String>,
    pub anchor_uid: Option<String>,
    pub metadata: Option<bool>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct DynamicRecordRequest {
    #[serde(default)]
    pub values: BTreeMap<String, Value>,
    pub operation_uid: Option<String>,
    pub base_revision: Option<i64>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct DynamicPatchRequest {
    #[serde(default)]
    pub changes: BTreeMap<String, Value>,

    #[serde(default)]
    pub base_revision: i64,
}

#[derive(Debug, Serialize, Clone)]
pub struct FieldConflict {
    pub field_uid: String,
    pub field_key: String,
    pub label: String,
    pub base_revision: i64,
    pub current_revision: i64,
    pub current_value: Value,
    pub your_value: Value,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub related_values: BTreeMap<String, Value>,
}

#[cfg(test)]
#[derive(Debug, Serialize, Clone)]
pub struct DynamicRecord {
    pub uid: String,
    pub revision: i64,
    pub values: BTreeMap<String, Value>,
    pub attached_files: Vec<FileAttachment>,
}

#[cfg(test)]
#[derive(Debug, Serialize)]
pub struct DynamicPage {
    pub data: Vec<DynamicRecord>,
    pub page: usize,
    pub limit: usize,
    pub has_next: bool,
    pub total: usize,
    pub total_pages: usize,
    pub summaries: BTreeMap<String, super::column_summaries::ColumnSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<windows::WindowMetadata>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum NormalizedValue {
    Text(String),
    Integer(i64),
    Real(f64),
    Boolean(bool),
}

impl NormalizedValue {
    pub(crate) fn normalized_unique(&self) -> String {
        match self {
            Self::Text(value) => value.trim().to_ascii_lowercase(),
            Self::Integer(value) => value.to_string(),
            Self::Real(value) => format!("{value:.12}"),
            Self::Boolean(value) => {
                if *value {
                    "1".to_string()
                } else {
                    "0".to_string()
                }
            }
        }
    }
}

#[cfg(test)]
fn normalize_match_mode(value: Option<&str>) -> &'static str {
    match value
        .unwrap_or("contains")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "exact" => "exact",
        "prefix" => "prefix",
        _ => "contains",
    }
}

#[cfg(test)]
fn escape_like(value: &str) -> String {
    /*
     * Use one explicit SQLite LIKE escape character.
     *
     * SQLite does not interpret backslash escapes in ordinary SQL string
     * literals, so using two backslashes inside ESCAPE produces a two-
     * character string and fails with:
     *
     *     ESCAPE expression must be a single character
     *
     * Escape ! first, then LIKE wildcards, so literal searches for !, %, and
     * _ remain correct.
     */
    value
        .replace('!', "!!")
        .replace('%', "!%")
        .replace('_', "!_")
}

#[cfg(test)]
fn search_pattern(value: &str, match_mode: &str) -> String {
    match match_mode {
        "exact" => escape_like(value),
        "prefix" => format!("{}%", escape_like(value)),
        _ => format!("%{}%", escape_like(value)),
    }
}

fn parse_date(value: &str) -> bool {
    let bytes = value.as_bytes();

    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[0..4].iter().all(|byte| byte.is_ascii_digit())
        && bytes[5..7].iter().all(|byte| byte.is_ascii_digit())
        && bytes[8..10].iter().all(|byte| byte.is_ascii_digit())
}

fn is_empty_json(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(value) => value.trim().is_empty(),
        _ => false,
    }
}

pub(crate) fn normalize_field_value(
    field: &FieldDefinition,
    value: &Value,
) -> Result<Option<NormalizedValue>, String> {
    if is_empty_json(value) {
        return Ok(None);
    }

    match field.field_type.as_str() {
        "relationship" => {
            super::relationships::normalize(field, value).map(|v| v.map(NormalizedValue::Text))
        }
        "text" | "long_text" => {
            let value = value
                .as_str()
                .ok_or_else(|| format!("{} must be text.", field.label))?
                .trim()
                .to_string();

            if value.is_empty() {
                Ok(None)
            } else {
                Ok(Some(NormalizedValue::Text(value)))
            }
        }

        "date" => {
            let value = value
                .as_str()
                .ok_or_else(|| format!("{} must be a date.", field.label))?
                .trim()
                .to_string();

            if !parse_date(&value) {
                return Err(format!("{} must use YYYY-MM-DD format.", field.label));
            }

            Ok(Some(NormalizedValue::Text(value)))
        }

        "select" => {
            let value = value
                .as_str()
                .ok_or_else(|| format!("{} must be a selected value.", field.label))?
                .trim()
                .to_string();

            let options = field
                .config
                .get("options")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();

            let valid = options.iter().any(|option| {
                option
                    .as_str()
                    .is_some_and(|option| option.eq_ignore_ascii_case(&value))
            });

            if !valid {
                return Err(format!(
                    "{} contains a value that is not in its configured options.",
                    field.label
                ));
            }

            Ok(Some(NormalizedValue::Text(value)))
        }

        "integer" => {
            let integer = if let Some(value) = value.as_i64() {
                value
            } else if let Some(value) = value.as_str() {
                value
                    .trim()
                    .parse::<i64>()
                    .map_err(|_| format!("{} must be an integer.", field.label))?
            } else {
                return Err(format!("{} must be an integer.", field.label));
            };

            Ok(Some(NormalizedValue::Integer(integer)))
        }

        "decimal" => {
            let real = if let Some(value) = value.as_f64() {
                value
            } else if let Some(value) = value.as_str() {
                value
                    .trim()
                    .parse::<f64>()
                    .map_err(|_| format!("{} must be a number.", field.label))?
            } else {
                return Err(format!("{} must be a number.", field.label));
            };

            if !real.is_finite() {
                return Err(format!("{} must be a finite number.", field.label));
            }

            Ok(Some(NormalizedValue::Real(real)))
        }

        "boolean" => {
            let boolean = if let Some(value) = value.as_bool() {
                value
            } else if let Some(value) = value.as_str() {
                match value.trim().to_ascii_lowercase().as_str() {
                    "true" | "1" | "yes" | "on" => true,
                    "false" | "0" | "no" | "off" => false,
                    _ => {
                        return Err(format!("{} must be true or false.", field.label));
                    }
                }
            } else {
                return Err(format!("{} must be true or false.", field.label));
            };

            Ok(Some(NormalizedValue::Boolean(boolean)))
        }

        "auto_number" | "attachments" | "formula" | "lookup" | "rollup" => Ok(None),

        _ => Err(format!(
            "{} has unsupported type '{}'.",
            field.label, field.field_type
        )),
    }
}

pub(super) fn validate_autofill_value(
    field: &FieldDefinition,
    value: &Value,
) -> Result<(), String> {
    normalize_field_value(field, value).map(|_| ())
}

pub(crate) fn canonical_rule_value(
    field: &FieldDefinition,
    value: &Value,
) -> Result<Value, String> {
    let normalized = normalize_field_value(field, value)?;
    if field.field_type == "relationship" && field.config["multiple"] == true {
        return Ok(normalized
            .map(|v| match v {
                NormalizedValue::Text(s) => serde_json::from_str(&s).unwrap_or(Value::Null),
                _ => Value::Null,
            })
            .unwrap_or(Value::Null));
    }
    Ok(normalized
        .as_ref()
        .map(normalized_to_json)
        .unwrap_or(Value::Null))
}

pub(crate) fn validate_payload(
    fields: &[FieldDefinition],
    raw_values: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, NormalizedValue>, String> {
    let field_map = field_map_by_key(fields);

    for key in raw_values.keys() {
        if !field_map.contains_key(key) {
            return Err(format!(
                "'{key}' is not an active MX record field. Refresh the page and try again."
            ));
        }
    }

    let mut normalized = BTreeMap::new();

    for field in fields {
        if matches!(
            field.field_type.as_str(),
            "auto_number" | "attachments" | "formula" | "lookup" | "rollup"
        ) {
            continue;
        }

        let value = raw_values.get(&field.key).unwrap_or(&Value::Null);
        let normalized_value = normalize_field_value(field, value)?;

        if field.required && normalized_value.is_none() {
            return Err(format!("{} is required.", field.label));
        }

        if let Some(value) = normalized_value {
            normalized.insert(field.key.clone(), value);
        }
    }

    Ok(normalized)
}

pub(crate) fn validate_patch_payload(
    fields: &[FieldDefinition],
    raw_changes: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Option<NormalizedValue>>, String> {
    if raw_changes.is_empty() {
        return Ok(BTreeMap::new());
    }

    let field_map = field_map_by_key(fields);
    let mut normalized = BTreeMap::new();

    for (key, raw_value) in raw_changes {
        let Some(field) = field_map.get(key) else {
            return Err(format!(
                "'{key}' is not an active MX record field. Refresh the page and try again."
            ));
        };

        if matches!(
            field.field_type.as_str(),
            "auto_number" | "attachments" | "formula" | "lookup" | "rollup"
        ) {
            return Err(format!(
                "{} cannot be modified through the record field PATCH API.",
                field.label
            ));
        }

        let value = normalize_field_value(field, raw_value)?;
        if field.required && value.is_none() {
            return Err(format!("{} is required.", field.label));
        }

        normalized.insert(key.clone(), value);
    }

    Ok(normalized)
}

fn scope_key_for_auto_number(
    transaction: &rusqlite::Transaction<'_>,
    field: &FieldDefinition,
) -> rusqlite::Result<String> {
    let scope = field
        .config
        .get("scope")
        .and_then(Value::as_str)
        .unwrap_or("global");

    if scope == "yearly" {
        transaction.query_row("SELECT strftime('%Y', 'now')", [], |row| {
            row.get::<_, String>(0)
        })
    } else {
        Ok("*".to_string())
    }
}

fn next_auto_number(
    transaction: &rusqlite::Transaction<'_>,
    field: &FieldDefinition,
) -> rusqlite::Result<i64> {
    let scope_key = scope_key_for_auto_number(transaction, field)?;

    transaction.execute(
        r#"
        INSERT OR IGNORE INTO mx_field_sequences (
            field_uid,
            scope_key,
            last_value
        ) VALUES (?1, ?2, 0)
        "#,
        params![&field.uid, &scope_key],
    )?;

    transaction.execute(
        r#"
        UPDATE mx_field_sequences
        SET last_value = last_value + 1
        WHERE field_uid = ?1
          AND scope_key = ?2
        "#,
        params![&field.uid, &scope_key],
    )?;

    transaction.query_row(
        r#"
        SELECT last_value
        FROM mx_field_sequences
        WHERE field_uid = ?1
          AND scope_key = ?2
        "#,
        params![&field.uid, &scope_key],
        |row| row.get::<_, i64>(0),
    )
}

fn fill_auto_numbers(
    transaction: &rusqlite::Transaction<'_>,
    fields: &[FieldDefinition],
    values: &mut BTreeMap<String, NormalizedValue>,
) -> rusqlite::Result<()> {
    for field in fields
        .iter()
        .filter(|field| field.field_type == "auto_number")
    {
        if values.contains_key(&field.key) {
            continue;
        }

        let next = next_auto_number(transaction, field)?;
        values.insert(field.key.clone(), NormalizedValue::Integer(next));
    }

    Ok(())
}

fn apply_formula_values(
    fields: &[FieldDefinition],
    values: &mut BTreeMap<String, NormalizedValue>,
) -> Result<(), String> {
    let mut json_values = values
        .iter()
        .map(|(key, value)| (key.clone(), normalized_to_json(value)))
        .collect();
    super::calculated::evaluate(fields, &mut json_values, false)?;
    for field in fields.iter().filter(|field| field.field_type == "formula") {
        match json_values.get(&field.key) {
            Some(Value::String(value)) => {
                values.insert(field.key.clone(), NormalizedValue::Text(value.clone()));
            }
            Some(value) if value.as_f64().is_some() => {
                values.insert(
                    field.key.clone(),
                    NormalizedValue::Real(value.as_f64().unwrap()),
                );
            }
            _ => {
                values.remove(&field.key);
            }
        }
    }
    Ok(())
}

pub(super) fn calculate_formula_json_values(
    fields: &[FieldDefinition],
    values: &mut BTreeMap<String, Value>,
) -> Result<(), String> {
    super::calculated::evaluate(fields, values, false)
}

#[cfg(test)]
fn load_normalized_record_values(
    transaction: &rusqlite::Connection,
    record_uid: &str,
    fields: &[FieldDefinition],
) -> rusqlite::Result<BTreeMap<String, NormalizedValue>> {
    let mut values = BTreeMap::new();
    for field in fields
        .iter()
        .filter(|field| field.field_type != "attachments")
    {
        let row = transaction
            .query_row(
                "SELECT value_text, value_integer, value_real, value_boolean FROM mx_record_values WHERE record_uid=?1 AND field_uid=?2",
                params![record_uid, &field.uid],
                |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<i64>>(1)?, row.get::<_, Option<f64>>(2)?, row.get::<_, Option<i64>>(3)?)),
            )
            .optional()?;
        let value = match row {
            Some((_, Some(value), _, _))
                if matches!(field.field_type.as_str(), "integer" | "auto_number") =>
            {
                Some(NormalizedValue::Integer(value))
            }
            Some((_, _, Some(value), _))
                if matches!(field.field_type.as_str(), "decimal" | "formula") =>
            {
                Some(NormalizedValue::Real(value))
            }
            Some((_, _, _, Some(value))) if field.field_type == "boolean" => {
                Some(NormalizedValue::Boolean(value != 0))
            }
            Some((Some(value), _, _, _)) => Some(NormalizedValue::Text(value)),
            _ => None,
        };
        if let Some(value) = value {
            values.insert(field.key.clone(), value);
        }
    }
    Ok(values)
}

#[cfg(test)]
pub(crate) fn recalculate_module_formulas(
    connection: &rusqlite::Connection,
    module_uid: &str,
    actor_uid: &str,
) -> rusqlite::Result<()> {
    let fields = load_module_fields_db(connection, module_uid, false)?;
    super::calculated::order(&fields)
        .map_err(|error| rusqlite::Error::InvalidParameterName(format!("MX_CONFIG:{error}")))?;
    if !fields.iter().any(|field| field.field_type == "formula") {
        return Ok(());
    }
    let record_uids = connection
        .prepare("SELECT uid FROM mx_records WHERE module_uid=?1 AND deleted_at IS NULL")?
        .query_map(params![module_uid], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let owned = if connection.is_autocommit() {
        Some(connection.unchecked_transaction()?)
    } else {
        None
    };
    let transaction = owned.as_ref().map(|tx| &**tx).unwrap_or(connection);
    for record_uid in record_uids {
        let mut values = load_normalized_record_values(&transaction, &record_uid, &fields)?;
        let previous = values.clone();
        apply_formula_values(&fields, &mut values)
            .map_err(|error| rusqlite::Error::InvalidParameterName(format!("MX_CONFIG:{error}")))?;
        let changed: Vec<_> = fields
            .iter()
            .filter(|field| {
                field.field_type == "formula" && previous.get(&field.key) != values.get(&field.key)
            })
            .collect();
        if !changed.is_empty() {
            // A recalculation changes saved data too. Advance the record and
            // field revisions together so stale edits and process decisions
            // cannot silently retain their previous meaning.
            let revision: i64 = transaction.query_row(
                "UPDATE mx_records SET revision=revision+1 WHERE uid=?1 RETURNING revision",
                [&record_uid],
                |row| row.get(0),
            )?;
            for field in changed {
                write_single_dynamic_value(
                    &transaction,
                    &record_uid,
                    field,
                    values.get(&field.key),
                )?;
                set_field_revision(&transaction, &record_uid, &field.uid, revision, actor_uid)?;
            }
        }
    }
    if let Some(tx) = owned {
        tx.commit()?;
    }
    Ok(())
}

fn insert_record_value(
    transaction: &rusqlite::Connection,
    record_uid: &str,
    field: &FieldDefinition,
    value: &NormalizedValue,
) -> rusqlite::Result<()> {
    let (text, integer, real, boolean): (Option<String>, Option<i64>, Option<f64>, Option<i64>) =
        match value {
            NormalizedValue::Text(value) => (Some(value.clone()), None, None, None),
            NormalizedValue::Integer(value) => (None, Some(*value), None, None),
            NormalizedValue::Real(value) => (None, None, Some(*value), None),
            NormalizedValue::Boolean(value) => (None, None, None, Some(if *value { 1 } else { 0 })),
        };

    transaction.execute(
        r#"
        INSERT INTO mx_record_values (
            record_uid,
            field_uid,
            value_text,
            value_integer,
            value_real,
            value_boolean
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
        "#,
        params![record_uid, &field.uid, text, integer, real, boolean,],
    )?;

    Ok(())
}

fn write_dynamic_values(
    transaction: &rusqlite::Transaction<'_>,
    record_uid: &str,
    fields: &[FieldDefinition],
    values: &BTreeMap<String, NormalizedValue>,
) -> rusqlite::Result<()> {
    transaction.execute(
        "DELETE FROM mx_unique_values WHERE record_uid = ?1",
        params![record_uid],
    )?;

    for field in fields {
        transaction.execute(
            r#"
            DELETE FROM mx_record_values
            WHERE record_uid = ?1
              AND field_uid = ?2
            "#,
            params![record_uid, &field.uid],
        )?;

        let Some(value) = values.get(&field.key) else {
            continue;
        };

        insert_record_value(transaction, record_uid, field, value)?;

        if field.unique_value && field.field_type != "auto_number" {
            let normalized = value.normalized_unique();

            if !normalized.is_empty() {
                require_unique_field_value(transaction, record_uid, field, &normalized)?;
                transaction.execute(
                    r#"
                    INSERT INTO mx_unique_values (
                        field_uid,
                        normalized_value,
                        record_uid
                    ) VALUES (?1, ?2, ?3)
                    "#,
                    params![&field.uid, normalized, record_uid],
                )?;
            }
        }
    }

    Ok(())
}

fn require_unique_field_value(
    connection: &rusqlite::Connection,
    record_uid: &str,
    field: &FieldDefinition,
    normalized: &str,
) -> rusqlite::Result<()> {
    let exists: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM mx_unique_values WHERE field_uid=?1 AND normalized_value=?2 AND record_uid<>?3)",
        params![field.uid, normalized, record_uid],
        |row| row.get(0),
    )?;
    if exists {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "MX_UNIQUE:{} must be unique. This value is already used by another record. Change it or ask an administrator to review this field's Unique setting. Your changes were not saved.",
            field.label
        )));
    }
    Ok(())
}

pub(crate) fn ensure_record_collaboration_schema(
    connection: &rusqlite::Connection,
) -> rusqlite::Result<()> {
    if crate::db::schema::initialized(connection) {
        return Ok(());
    }
    connection.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS mx_record_field_revisions (
            record_uid   TEXT NOT NULL,
            field_uid    TEXT NOT NULL,
            revision     INTEGER NOT NULL DEFAULT 1 CHECK(revision >= 0),
            updated_at   INTEGER NOT NULL DEFAULT 0,
            updated_by   TEXT,
            PRIMARY KEY (record_uid, field_uid)
        );

        CREATE INDEX IF NOT EXISTS idx_mx_record_field_revisions_record
        ON mx_record_field_revisions(record_uid);
        "#,
    )?;
    let has_record_revision = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('mx_records') WHERE name='revision')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !has_record_revision {
        connection.execute(
            "ALTER TABLE mx_records ADD COLUMN revision INTEGER NOT NULL DEFAULT 1 CHECK(revision>=1)",
            [],
        )?;
    }
    connection.execute(
        r#"UPDATE mx_records
           SET revision=MAX(revision,COALESCE((
             SELECT MAX(field_revision.revision)
             FROM mx_record_field_revisions field_revision
             WHERE field_revision.record_uid=mx_records.uid
           ),1))
           WHERE revision<COALESCE((
             SELECT MAX(field_revision.revision)
             FROM mx_record_field_revisions field_revision
             WHERE field_revision.record_uid=mx_records.uid
           ),1)"#,
        [],
    )?;
    Ok(())
}

pub(crate) fn normalized_to_json(value: &NormalizedValue) -> Value {
    match value {
        NormalizedValue::Text(value) => json!(value),
        NormalizedValue::Integer(value) => json!(value),
        NormalizedValue::Real(value) => json!(value),
        NormalizedValue::Boolean(value) => json!(value),
    }
}

#[cfg(test)]
fn field_changed_after_base(
    current_record_revision: i64,
    base_revision: i64,
    field_revision: i64,
) -> bool {
    current_record_revision > base_revision && field_revision > base_revision
}

fn set_field_revision(
    transaction: &rusqlite::Connection,
    record_uid: &str,
    field_uid: &str,
    revision: i64,
    actor_uid: &str,
) -> rusqlite::Result<()> {
    transaction.execute(
        r#"
        INSERT INTO mx_record_field_revisions (
            record_uid,
            field_uid,
            revision,
            updated_at,
            updated_by
        ) VALUES (
            ?1, ?2, ?3,
            CAST(STRFTIME('%s','now') AS INTEGER) * 1000,
            ?4
        )
        ON CONFLICT(record_uid, field_uid) DO UPDATE SET
            revision = excluded.revision,
            updated_at = excluded.updated_at,
            updated_by = excluded.updated_by
        "#,
        params![record_uid, field_uid, revision.max(0), actor_uid],
    )?;

    Ok(())
}

fn initialize_field_revisions(
    transaction: &rusqlite::Transaction<'_>,
    record_uid: &str,
    fields: &[FieldDefinition],
    values: &BTreeMap<String, NormalizedValue>,
    actor_uid: &str,
) -> rusqlite::Result<()> {
    for field in fields {
        if values.contains_key(&field.key) {
            set_field_revision(transaction, record_uid, &field.uid, 1, actor_uid)?;
        }
    }

    Ok(())
}

#[cfg(test)]
fn write_single_dynamic_value(
    transaction: &rusqlite::Connection,
    record_uid: &str,
    field: &FieldDefinition,
    value: Option<&NormalizedValue>,
) -> rusqlite::Result<()> {
    transaction.execute(
        r#"
        DELETE FROM mx_unique_values
        WHERE record_uid = ?1 AND field_uid = ?2
        "#,
        params![record_uid, &field.uid],
    )?;

    transaction.execute(
        r#"
        DELETE FROM mx_record_values
        WHERE record_uid = ?1 AND field_uid = ?2
        "#,
        params![record_uid, &field.uid],
    )?;

    let Some(value) = value else {
        return Ok(());
    };

    insert_record_value(transaction, record_uid, field, value)?;

    if field.unique_value && field.field_type != "auto_number" {
        let normalized = value.normalized_unique();
        if !normalized.is_empty() {
            require_unique_field_value(transaction, record_uid, field, &normalized)?;
            transaction.execute(
                r#"
                INSERT INTO mx_unique_values (
                    field_uid,
                    normalized_value,
                    record_uid
                ) VALUES (?1, ?2, ?3)
                "#,
                params![&field.uid, normalized, record_uid],
            )?;
        }
    }

    Ok(())
}

#[cfg(test)]
fn load_record_revisions_initialized(
    connection: &rusqlite::Connection,
    record_uids: &[String],
) -> rusqlite::Result<HashMap<String, i64>> {
    if record_uids.is_empty() {
        return Ok(HashMap::new());
    }

    let placeholders = std::iter::repeat_n("?", record_uids.len())
        .collect::<Vec<_>>()
        .join(",");
    let params = record_uids
        .iter()
        .cloned()
        .map(SqlValue::Text)
        .collect::<Vec<_>>();

    let mut revisions = HashMap::new();
    let sql = format!("SELECT uid,revision FROM mx_records WHERE uid IN ({placeholders})");
    let mut statement = connection.prepare(&sql)?;
    let mut rows = statement.query(params_from_iter(params.iter()))?;
    while let Some(row) = rows.next()? {
        revisions.insert(row.get::<_, String>(0)?, row.get::<_, i64>(1)?.max(1));
    }

    Ok(revisions)
}

// Admission can wait behind another commit. Permission checks before that
// wait are not sufficient: use the current role and grant in the write snapshot.
fn require_current_write_permission(
    c: &rusqlite::Connection,
    module: &str,
    actor: &str,
    capability: &str,
) -> rusqlite::Result<()> {
    let level = super::privacy::level(c, actor)?;
    if level > 2
        || !crate::api::modules::module_can_for_user_initialized(
            c, module, actor, level, capability,
        )?
    {
        return Err(rusqlite::Error::InvalidParameterName("MX_FORBIDDEN:Your record permissions changed while this save was waiting. No changes were saved.".into()));
    }
    Ok(())
}

fn value_as_text(values: &BTreeMap<String, NormalizedValue>, key: &str, fallback: &str) -> String {
    match values.get(key) {
        Some(NormalizedValue::Text(value)) => value.clone(),
        Some(NormalizedValue::Integer(value)) => value.to_string(),
        Some(NormalizedValue::Real(value)) => value.to_string(),
        Some(NormalizedValue::Boolean(value)) => value.to_string(),
        None => fallback.to_string(),
    }
}

fn value_as_i64(values: &BTreeMap<String, NormalizedValue>, key: &str) -> Option<i64> {
    match values.get(key) {
        Some(NormalizedValue::Integer(value)) => Some(*value),
        _ => None,
    }
}

fn current_year(transaction: &rusqlite::Transaction<'_>) -> rusqlite::Result<i32> {
    let year: String =
        transaction.query_row("SELECT strftime('%Y', 'now')", [], |row| row.get(0))?;

    Ok(year.parse::<i32>().unwrap_or(0))
}

fn year_from_date(value: &str) -> Option<i32> {
    if !parse_date(value) {
        return None;
    }

    value.get(0..4)?.parse::<i32>().ok()
}

fn next_hidden_legacy_number(transaction: &rusqlite::Transaction<'_>) -> rusqlite::Result<i64> {
    transaction.execute(
        r#"
        INSERT OR IGNORE INTO mx_control_sequence (
            year,
            last_value
        ) VALUES (0, 0)
        "#,
        [],
    )?;

    transaction.execute(
        r#"
        UPDATE mx_control_sequence
        SET last_value = MAX(last_value, (
            SELECT COALESCE(MAX(control_no), 0) FROM mx_records WHERE control_year = 0
        )) + 1
        WHERE year = 0
        "#,
        [],
    )?;

    transaction.query_row(
        "SELECT last_value FROM mx_control_sequence WHERE year = 0",
        [],
        |row| row.get::<_, i64>(0),
    )
}

fn record_control_number(
    transaction: &rusqlite::Transaction<'_>,
    configured: Option<i64>,
    date: &str,
) -> rusqlite::Result<(i32, i64)> {
    if let Some(value) = configured.filter(|value| *value > 0) {
        let year = year_from_date(date).unwrap_or(current_year(transaction)?);
        let occupied: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM mx_records WHERE control_year=?1 AND control_no=?2)",
            params![year, value],
            |row| row.get(0),
        )?;
        if !occupied {
            return Ok((year, value));
        }
    }
    // The old global UNIQUE(control_year,control_no) is an internal compatibility
    // constraint, NOT an administrator-configured module-field rule. Repeated
    // user values (within or across modules) must not collide with that mirror.
    // Keep the submitted field in mx_record_values and allocate hidden metadata
    // only; explicit field uniqueness remains enforced in write_dynamic_values.
    Ok((0, next_hidden_legacy_number(transaction)?))
}

pub(super) fn import_validate(
    connection: &rusqlite::Connection,
    fields: &[FieldDefinition],
    values: &BTreeMap<String, Value>,
    actor: &str,
) -> Result<BTreeMap<String, Value>, String> {
    let mut fields = fields.to_vec();
    super::privacy::waive_hidden_requirements(connection, &mut fields, actor)
        .map_err(|e| e.to_string())?;
    super::privacy::check_values(connection,None,&fields,values,actor).map_err(|_|"The import maps a field you cannot write. Remove that mapping or ask an administrator to review field access.".to_owned())?;
    let mut values = values.clone();
    super::relationships::fill_missing(connection, &fields, &mut values, actor)
        .map_err(|e| e.to_string())?;
    let prepared = super::form_rules::prepare(&fields, &values, &BTreeMap::new(), false)?;
    super::privacy::check_values(connection,None,&fields,&prepared,actor).map_err(|_|"An automatic value targets a field you cannot write. Ask an administrator to review this configuration.".to_owned())?;
    let effective = super::form_rules::effective_fields(&fields, &prepared);
    validate_payload(&effective, &prepared)?;
    // Spreadsheet migration imports record values only. Attachment inputs are
    // deliberately outside its mapping/validation scope, including required
    // attachment fields in the interactive form. No file is fabricated and the
    // module's normal form requirements are not changed.
    Ok(prepared)
}

pub(super) fn ensure_create_schema(connection: &rusqlite::Connection) -> rusqlite::Result<()> {
    ensure_dynamic_schema(connection)?;
    ensure_record_collaboration_schema(connection)?;
    ensure_record_lifecycle_schema(connection)?;
    operations::ensure_schema(connection)
}

// Shared interactive/import write semantics. The caller owns the transaction
// and may only acknowledge/publish after committing it. Import row savepoints
// permit validation failures without partially committing a row or its audit.
pub(super) fn create_record_in_transaction(
    transaction: &rusqlite::Transaction<'_>,
    module_uid: String,
    request_values: BTreeMap<String, Value>,
    actor_uid: String,
    operation: Option<ClientOperation>,
    import: Option<super::imports::Commit>,
) -> rusqlite::Result<(String, bool)> {
    if import.is_none() {
        require_current_write_permission(&transaction, &module_uid, &actor_uid, "create")?;
    }
    let scope = format!("record:create:{module_uid}");
    if let Some(import) = &import {
        super::imports::admit(
            &transaction,
            import,
            &module_uid,
            &actor_uid,
            &request_values,
        )?;
    }
    if let Some(uid) = operations::existing(&transaction, &actor_uid, &scope, operation.as_ref())? {
        if let Some(import) = &import {
            super::imports::complete(&transaction, import, &uid)?;
        }
        return Ok((uid, false));
    }
    // A committed operation must remain reconcilable even if required
    // fields changed while its acknowledgement was lost. New creates are
    // validated against the actual schema inside the write transaction.
    let fields = load_module_fields_db(&transaction, &module_uid, false)?;
    let mut request_values = request_values;
    super::privacy::check_values(&transaction, None, &fields, &request_values, &actor_uid)?;
    super::relationships::fill_missing(&transaction, &fields, &mut request_values, &actor_uid)?;
    request_values = super::form_rules::prepare(&fields, &request_values, &BTreeMap::new(), false)
        .map_err(rusqlite::Error::InvalidParameterName)?;
    let mut effective_fields = super::form_rules::effective_fields(&fields, &request_values);
    super::privacy::waive_hidden_requirements(&transaction, &mut effective_fields, &actor_uid)?;
    let mut values = validate_payload(&effective_fields, &request_values)
        .map_err(rusqlite::Error::InvalidParameterName)?;
    let uid = Uuid::new_v4().to_string();

    fill_auto_numbers(&transaction, &fields, &mut values)?;
    apply_formula_values(&fields, &mut values)
        .map_err(|error| rusqlite::Error::InvalidParameterName(format!("MX_FORMULA:{error}")))?;

    if import.is_some() {
        // Explain the exact offending field instead of exposing a generic
        // UNIQUE constraint. This check shares the final write transaction.
        for field in fields
            .iter()
            .filter(|f| f.unique_value && f.field_type != "auto_number")
        {
            if let Some(value) = values.get(&field.key) {
                let exists:bool=transaction.query_row("SELECT EXISTS(SELECT 1 FROM mx_unique_values WHERE field_uid=?1 AND normalized_value=?2)",params![field.uid,value.normalized_unique()],|r|r.get(0))?;
                if exists {
                    return Err(rusqlite::Error::InvalidParameterName(format!(
                        "{} must be unique. This submitted value already exists; correct this field or leave the row skipped.",
                        field.label
                    )));
                }
            }
        }
    }

    let date = value_as_text(&values, "date", "");
    let office = value_as_text(&values, "office", "");
    let requestor = value_as_text(&values, "requestor", "");
    let subject = value_as_text(&values, "subject", "");
    let routed_to_div = value_as_text(&values, "routed_to_div", "");
    let remarks = value_as_text(&values, "remarks", "");

    let configured_control = value_as_i64(&values, "control_no");

    let (control_year, control_no) =
        record_control_number(&transaction, configured_control, &date)?;

    transaction.execute(
        r#"
            INSERT INTO mx_records (
                uid,
                control_year,
                control_no,
                date,
                office,
                requestor,
                subject,
                routed_to_div,
                remarks
                ,module_uid
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10
            )
            "#,
        params![
            &uid,
            control_year,
            control_no,
            date,
            office,
            requestor,
            subject,
            routed_to_div,
            remarks,
            module_uid,
        ],
    )?;

    super::privacy::claim(&transaction, &uid, &actor_uid)?;
    write_dynamic_values(&transaction, &uid, &fields, &values)?;
    initialize_field_revisions(&transaction, &uid, &fields, &values, &actor_uid)?;
    let version_uid =
        capture_record_version(&transaction, &uid, &module_uid, "created", &actor_uid)?;
    if import.is_some() {
        crate::api::audit::record_import_creation(
            &transaction,
            &version_uid,
            &uid,
            &module_uid,
            &actor_uid,
        )?;
    }
    operations::complete(&transaction, &actor_uid, &scope, operation.as_ref(), &uid)?;
    if let Some(import) = &import {
        super::imports::complete(&transaction, import, &uid)?;
    } else {
        queue_record_activity(
            &transaction,
            &module_uid,
            &actor_uid,
            &uid,
            "record.created",
        )?;
    }
    Ok((uid, true))
}

#[cfg(test)]
fn validate_replacement_revision(
    base_revision: Option<i64>,
    current_revision: i64,
) -> rusqlite::Result<()> {
    let Some(base_revision) = base_revision else {
        return Err(rusqlite::Error::InvalidParameterName(
            "MX_BASE_REVISION:Full-record replacement requires base_revision. Reload the record or use PATCH with only changed fields.".to_string(),
        ));
    };
    if base_revision < 1 || base_revision != current_revision {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "MX_REVISION:The record changed since this replacement was loaded (current revision {current_revision}). Reload it or use PATCH with only changed fields."
        )));
    }
    Ok(())
}

fn value_from_row(
    field_type: &str,
    text: Option<String>,
    integer: Option<i64>,
    real: Option<f64>,
    boolean: Option<i64>,
) -> Value {
    match field_type {
        "relationship" => text.map_or(Value::Null, |value| {
            if value.starts_with('[') {
                serde_json::from_str(&value).unwrap_or(Value::Null)
            } else {
                json!(value)
            }
        }),
        "integer" | "auto_number" => integer.map_or(Value::Null, |value| json!(value)),
        "formula" if text.is_some() => text.map_or(Value::Null, Value::String),
        "decimal" | "formula" => real.map_or(Value::Null, |value| json!(value)),
        "boolean" => boolean.map_or(Value::Null, |value| json!(value != 0)),
        _ => text.map_or(Value::Null, |value| json!(value)),
    }
}

pub(super) fn load_record_values(
    connection: &rusqlite::Connection,
    record_uids: &[String],
) -> rusqlite::Result<HashMap<String, BTreeMap<String, Value>>> {
    if record_uids.is_empty() {
        return Ok(HashMap::new());
    }

    let placeholders = std::iter::repeat_n("?", record_uids.len())
        .collect::<Vec<_>>()
        .join(",");

    let sql = format!(
        r#"
        SELECT
            rv.record_uid,
            COALESCE(f.module_key, f.field_key),
            f.field_type,
            rv.value_text,
            rv.value_integer,
            rv.value_real,
            rv.value_boolean
        FROM mx_record_values rv
        JOIN mx_fields f
          ON f.uid = rv.field_uid
        WHERE f.active = 1
          AND rv.record_uid IN ({placeholders})
        ORDER BY f.position ASC, f.label COLLATE NOCASE ASC
        "#
    );

    let params = record_uids
        .iter()
        .cloned()
        .map(SqlValue::Text)
        .collect::<Vec<_>>();

    let mut statement = connection.prepare(&sql)?;
    let mut rows = statement.query(params_from_iter(params.iter()))?;
    let mut values: HashMap<String, BTreeMap<String, Value>> = HashMap::new();

    while let Some(row) = rows.next()? {
        let record_uid: String = row.get(0)?;
        let key: String = row.get(1)?;
        let field_type: String = row.get(2)?;
        let text: Option<String> = row.get(3)?;
        let integer: Option<i64> = row.get(4)?;
        let real: Option<f64> = row.get(5)?;
        let boolean: Option<i64> = row.get(6)?;

        values.entry(record_uid).or_default().insert(
            key,
            value_from_row(&field_type, text, integer, real, boolean),
        );
    }

    Ok(values)
}

#[cfg(test)]
fn load_attachments_initialized(
    connection: &rusqlite::Connection,
    record_uids: &[String],
) -> rusqlite::Result<HashMap<String, Vec<FileAttachment>>> {
    if record_uids.is_empty() {
        return Ok(HashMap::new());
    }

    let placeholders = std::iter::repeat_n("?", record_uids.len())
        .collect::<Vec<_>>()
        .join(",");

    let sql = format!(
        r#"
        SELECT
            entry_uid,
            uid,
            file_name,
            mime_type,
            size,
            object_key,
            version_id,
            attachment_field_uid,
            attachment_field_label,
            attachment_field_storage_name
        FROM mx_attachments
        WHERE entry_uid IN ({placeholders})
        ORDER BY rowid ASC
        "#
    );

    let params = record_uids
        .iter()
        .cloned()
        .map(SqlValue::Text)
        .collect::<Vec<_>>();

    let mut statement = connection.prepare(&sql)?;
    let mut rows = statement.query(params_from_iter(params.iter()))?;
    let mut attachments: HashMap<String, Vec<FileAttachment>> = HashMap::new();

    while let Some(row) = rows.next()? {
        let entry_uid: String = row.get(0)?;
        let size: i64 = row.get(4)?;

        attachments
            .entry(entry_uid)
            .or_default()
            .push(FileAttachment {
                uid: row.get(1)?,
                file_name: row.get(2)?,
                mime_type: row.get(3)?,
                size: size.max(0) as u64,
                object_key: row.get(5)?,
                version_id: row.get(6)?,
                attachment_field_uid: row.get(7)?,
                attachment_field_label: row.get(8)?,
                attachment_field_storage_name: row.get(9)?,
            });
    }

    Ok(attachments)
}

#[cfg(test)]
fn sql_value_expression(alias: &str) -> String {
    format!(
        r#"CASE f.field_type
            WHEN 'integer' THEN CAST({alias}.value_integer AS TEXT)
            WHEN 'auto_number' THEN CAST({alias}.value_integer AS TEXT)
            WHEN 'decimal' THEN CAST({alias}.value_real AS TEXT)
            WHEN 'formula' THEN COALESCE({alias}.value_text, CAST({alias}.value_real AS TEXT))
            WHEN 'boolean' THEN CASE {alias}.value_boolean WHEN 1 THEN 'true' ELSE 'false' END
            ELSE COALESCE({alias}.value_text, '')
        END"#
    )
}

#[cfg(test)]
fn build_where_clause(
    module_uid: &str,
    query: &DynamicListQuery,
    fields: &[FieldDefinition],
    include_attachments: bool,
) -> Result<(String, Vec<SqlValue>), String> {
    let mut conditions: Vec<String> = vec![
        "e.module_uid = ?".to_string(),
        "e.deleted_at IS NULL".to_string(),
    ];
    let mut sql_params: Vec<SqlValue> = vec![SqlValue::Text(module_uid.to_string())];
    if let Some(actor) = &query.actor_uid {
        conditions.push(super::privacy::record_sql("e", actor, query.actor_level));
    }
    let field_scope = query
        .actor_uid
        .as_ref()
        .map(|actor| super::privacy::field_sql("f", "e", actor, query.actor_level))
        .unwrap_or_else(|| "1".into());
    let file_scope = query
        .actor_uid
        .as_ref()
        .map(|actor| super::privacy::attachment_sql("af", "e", actor, query.actor_level))
        .unwrap_or_else(|| "1".into());
    let match_mode = normalize_match_mode(query.match_mode.as_deref());
    let expression = sql_value_expression("rv");

    if let Some(q) = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let pattern = search_pattern(q, match_mode);

        conditions.push(if include_attachments {
            format!(
                r#"(
                EXISTS (
                    SELECT 1
                    FROM mx_record_values rv
                    JOIN mx_fields f
                      ON f.uid = rv.field_uid
                    WHERE rv.record_uid = e.uid
                      AND f.active = 1
                      AND f.searchable = 1
                      AND {field_scope}
                      AND LOWER({expression}) LIKE LOWER(?) ESCAPE '!'
                )
                OR EXISTS (
                    SELECT 1
                    FROM mx_attachments af
                    WHERE af.entry_uid = e.uid
                      AND {file_scope}
                      AND LOWER(af.file_name) LIKE LOWER(?) ESCAPE '!'
                )
            )"#
            )
        } else {
            format!(
                r#"EXISTS (
                SELECT 1 FROM mx_record_values rv
                JOIN mx_fields f ON f.uid=rv.field_uid
                WHERE rv.record_uid=e.uid AND f.active=1 AND f.searchable=1
                  AND {field_scope}
                  AND LOWER({expression}) LIKE LOWER(?) ESCAPE '!'
            )"#
            )
        });

        if include_attachments {
            sql_params.push(SqlValue::Text(pattern.clone()));
        }
        sql_params.push(SqlValue::Text(pattern));
    }

    let field_map = field_map_by_key(fields);

    if let Some(raw_filters) = query
        .filters
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let filters = serde_json::from_str::<BTreeMap<String, Value>>(raw_filters)
            .map_err(|_| "Invalid MX field filter payload.".to_string())?;

        for (key, raw_value) in filters {
            let Some(field) = field_map.get(&key) else {
                return Err(format!("Unknown MX filter field '{key}'."));
            };

            if !field.searchable {
                return Err(format!("{} is not configured as searchable.", field.label));
            }

            let value = match raw_value {
                Value::String(value) => value.trim().to_string(),
                Value::Bool(value) => value.to_string(),
                Value::Number(value) => value.to_string(),
                Value::Null => String::new(),
                _ => {
                    return Err(format!(
                        "{} contains an unsupported filter value.",
                        field.label
                    ));
                }
            };

            if value.is_empty() {
                continue;
            }

            let pattern = search_pattern(&value, match_mode);

            conditions.push(format!(
                r#"EXISTS (
                    SELECT 1
                    FROM mx_record_values rv
                    JOIN mx_fields f
                      ON f.uid = rv.field_uid
                    WHERE rv.record_uid = e.uid
                      AND f.uid = ?
                      AND {field_scope}
                      AND LOWER({expression}) LIKE LOWER(?) ESCAPE '!'
                )"#
            ));

            sql_params.push(SqlValue::Text(field.uid.clone()));
            sql_params.push(SqlValue::Text(pattern));
        }
    }

    if !include_attachments
        && query
            .attachments
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
    {
        return Err("Attachment access is required to filter by files.".to_string());
    }
    match query
        .attachments
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some("with") => conditions.push(
            format!("EXISTS (SELECT 1 FROM mx_attachments af WHERE af.entry_uid = e.uid AND {file_scope})"),
        ),

        Some("without") => conditions.push(
            format!("NOT EXISTS (SELECT 1 FROM mx_attachments af WHERE af.entry_uid = e.uid AND {file_scope})"),
        ),

        Some(_) => {
            return Err("attachments must be 'with', 'without', or empty.".to_string());
        }

        None => {}
    }

    if conditions.is_empty() {
        Ok((String::new(), sql_params))
    } else {
        Ok((format!("WHERE {}", conditions.join(" AND ")), sql_params))
    }
}

#[cfg(test)]
fn quote_sql_literal(value: &str) -> String {
    value.replace('\'', "''")
}

#[cfg(test)]
mod concurrency_tests {
    use super::{
        field_changed_after_base, next_hidden_legacy_number, record_control_number,
        validate_replacement_revision,
    };
    use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

    #[test]
    fn repeated_module_control_values_do_not_inherit_legacy_uniqueness() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch("CREATE TABLE mx_records(control_year INTEGER,control_no INTEGER,UNIQUE(control_year,control_no)); CREATE TABLE mx_control_sequence(year INTEGER PRIMARY KEY,last_value INTEGER NOT NULL);").unwrap();
        let transaction = connection.transaction().unwrap();
        assert_eq!(
            record_control_number(&transaction, Some(17), "2026-10-27").unwrap(),
            (2026, 17)
        );
        transaction
            .execute("INSERT INTO mx_records VALUES(2026,17)", [])
            .unwrap();
        assert_eq!(
            record_control_number(&transaction, Some(17), "2026-10-27").unwrap(),
            (0, 1)
        );
        transaction
            .execute("INSERT INTO mx_records VALUES(0,1)", [])
            .unwrap();
        assert_eq!(
            record_control_number(&transaction, Some(17), "2026-10-27").unwrap(),
            (0, 2)
        );
        assert_eq!(
            record_control_number(&transaction, Some(17), "2027-01-01").unwrap(),
            (2027, 17)
        );
        transaction.commit().unwrap();
    }

    #[test]
    fn hidden_sequence_recovers_from_missing_or_regressed_state_without_renumbering() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch("CREATE TABLE mx_records(control_year INTEGER,control_no INTEGER,UNIQUE(control_year,control_no)); CREATE TABLE mx_control_sequence(year INTEGER PRIMARY KEY,last_value INTEGER NOT NULL); INSERT INTO mx_records VALUES(0,99),(2026,2000);").unwrap();
        let transaction = connection.transaction().unwrap();
        assert_eq!(next_hidden_legacy_number(&transaction).unwrap(), 100);
        transaction
            .execute("INSERT INTO mx_records VALUES(0,100)", [])
            .unwrap();
        transaction
            .execute(
                "UPDATE mx_control_sequence SET last_value=0 WHERE year=0",
                [],
            )
            .unwrap();
        assert_eq!(next_hidden_legacy_number(&transaction).unwrap(), 101);
        assert_eq!(transaction.query_row("SELECT COUNT(*) FROM mx_records WHERE (control_year=0 AND control_no IN(99,100)) OR (control_year=2026 AND control_no=2000)",[],|row|row.get::<_,i64>(0)).unwrap(),3);
        transaction.commit().unwrap();
    }

    #[test]
    fn full_replacement_requires_the_exact_loaded_revision() {
        assert!(validate_replacement_revision(Some(7), 7).is_ok());
        for base in [None, Some(0), Some(6), Some(8)] {
            assert!(validate_replacement_revision(base, 7).is_err());
        }
    }

    fn save_field(
        connection: &Connection,
        base_revision: i64,
        field_uid: &str,
    ) -> rusqlite::Result<Option<i64>> {
        let transaction =
            rusqlite::Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
        let current_revision: i64 = transaction.query_row(
            "SELECT revision FROM records WHERE uid='record'",
            [],
            |row| row.get(0),
        )?;
        let field_revision = transaction
            .query_row(
                "SELECT revision FROM field_revisions WHERE field_uid=?1",
                params![field_uid],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0);
        if field_changed_after_base(current_revision, base_revision, field_revision) {
            return Ok(None);
        }
        let next_revision = current_revision + 1;
        let affected = transaction.execute(
            "UPDATE records SET revision=?1 WHERE uid='record' AND revision=?2",
            params![next_revision, current_revision],
        )?;
        assert_eq!(affected, 1);
        transaction.execute(
            "INSERT INTO field_revisions(field_uid,revision) VALUES(?1,?2) ON CONFLICT(field_uid) DO UPDATE SET revision=excluded.revision",
            params![field_uid, next_revision],
        )?;
        transaction.commit()?;
        Ok(Some(next_revision))
    }

    #[test]
    fn unrelated_field_changes_merge() {
        assert!(!field_changed_after_base(8, 6, 5));
        assert!(!field_changed_after_base(8, 6, 6));
    }

    #[test]
    fn same_field_change_conflicts() {
        assert!(field_changed_after_base(8, 6, 7));
        assert!(field_changed_after_base(8, 6, 8));
    }

    #[test]
    fn unchanged_record_never_conflicts() {
        assert!(!field_changed_after_base(6, 6, 99));
    }

    #[test]
    fn sqlite_commit_merges_unrelated_stale_edits_and_rejects_same_field() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE records(uid TEXT PRIMARY KEY,revision INTEGER NOT NULL);\
                 CREATE TABLE field_revisions(field_uid TEXT PRIMARY KEY,revision INTEGER NOT NULL);\
                 INSERT INTO records(uid,revision) VALUES('record',1);\
                 INSERT INTO field_revisions(field_uid,revision) VALUES('status',1),('office',1);",
            )
            .unwrap();

        assert_eq!(save_field(&connection, 1, "status").unwrap(), Some(2));
        assert_eq!(save_field(&connection, 1, "office").unwrap(), Some(3));
        assert_eq!(save_field(&connection, 1, "status").unwrap(), None);
        assert_eq!(
            connection
                .query_row(
                    "SELECT revision FROM records WHERE uid='record'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            3
        );
    }
}
