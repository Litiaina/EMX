use std::collections::{BTreeMap, HashSet};

use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::{
    modules::ensure_module_schema,
    mx::{formula::validate_expression, handler::ensure_mx_record_schema},
};

const DEFAULT_TABLE_PRIORITY: i64 = 50;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldDefinition {
    pub uid: String,
    pub key: String,
    pub label: String,
    pub field_type: String,
    pub required: bool,
    pub unique_value: bool,
    pub searchable: bool,
    pub sortable: bool,
    pub table_visible: bool,
    pub table_priority: i64,
    pub position: i64,
    pub active: bool,
    pub config: Value,
}

impl FieldDefinition {
    pub(crate) fn is_profile_photo(&self) -> bool {
        self.field_type == "attachments" && self.config["profile_photo"] == true
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemFieldDefinition {
    pub key: String,
    pub label: String,
    pub field_type: String,
    pub searchable: bool,
    pub sortable: bool,
    pub table_visible: bool,
    pub table_priority: i64,
    pub position: i64,
}

#[derive(Debug, Serialize)]
pub struct SchemaResponse {
    pub revision: u64,
    pub fields: Vec<FieldDefinition>,
    pub system_fields: Vec<SystemFieldDefinition>,
}

#[derive(Debug, Deserialize)]
pub struct CreateFieldRequest {
    #[serde(default)]
    pub module_uid: Option<String>,

    pub key: String,
    pub label: String,
    pub field_type: String,

    #[serde(default)]
    pub required: bool,

    #[serde(default)]
    pub unique_value: bool,

    #[serde(default = "default_true")]
    pub searchable: bool,

    #[serde(default = "default_true")]
    pub sortable: bool,

    #[serde(default = "default_true")]
    pub table_visible: bool,

    #[serde(default = "default_table_priority")]
    pub table_priority: i64,

    #[serde(default)]
    pub position: Option<i64>,

    #[serde(default)]
    pub config: Value,
}

#[derive(Debug, Deserialize)]
pub struct UpdateFieldRequest {
    pub field_type: Option<String>,
    pub base_field_type: Option<String>,
    pub label: Option<String>,
    pub required: Option<bool>,
    pub unique_value: Option<bool>,
    pub searchable: Option<bool>,
    pub sortable: Option<bool>,
    pub table_visible: Option<bool>,
    pub table_priority: Option<i64>,
    pub position: Option<i64>,
    pub active: Option<bool>,
    pub config: Option<Value>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateSystemFieldRequest {
    pub table_visible: Option<bool>,
    pub table_priority: Option<i64>,
    pub position: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateSchemaOrderRequest {
    pub items: Vec<SchemaOrderItem>,
}

#[derive(Debug, Deserialize)]
pub struct SchemaOrderItem {
    pub kind: String,
    pub id: String,
}

fn default_true() -> bool {
    true
}

fn default_table_priority() -> i64 {
    DEFAULT_TABLE_PRIORITY
}

pub(crate) fn normalize_key(value: &str) -> Result<String, String> {
    let key = value.trim().to_ascii_lowercase();

    if key.is_empty() {
        return Err("Field key is required.".to_string());
    }

    if key.len() > 64 {
        return Err("Field key cannot exceed 64 characters.".to_string());
    }

    if !key.chars().all(|character| {
        character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
    }) {
        return Err(
            "Field key may contain only lowercase letters, numbers, and underscores.".to_string(),
        );
    }

    if key
        .chars()
        .next()
        .is_some_and(|character| character.is_ascii_digit())
    {
        return Err("Field key cannot begin with a number.".to_string());
    }

    Ok(key)
}

pub(crate) fn normalize_type(value: &str) -> Result<String, String> {
    let field_type = value.trim().to_ascii_lowercase();

    match field_type.as_str() {
        "text" | "long_text" | "integer" | "decimal" | "date" | "boolean" | "select"
        | "auto_number" | "attachments" | "formula" | "relationship" | "lookup" | "rollup" => {
            Ok(field_type)
        }

        _ => Err(format!("Unsupported MX field type '{field_type}'.")),
    }
}

pub(crate) fn normalize_attachment_storage_name(value: &str) -> String {
    let mut normalized = String::new();

    for character in value.trim().chars() {
        if character.is_ascii_alphanumeric()
            || character == '.'
            || character == '-'
            || character == '_'
        {
            normalized.push(character);
        } else {
            normalized.push('_');
        }
    }

    while normalized.contains("__") {
        normalized = normalized.replace("__", "_");
    }

    normalized = normalized
        .trim_matches(|character| character == '.' || character == '_' || character == '-')
        .to_string();

    if normalized.len() > 96 {
        normalized.truncate(96);
        normalized = normalized
            .trim_matches(|character| character == '.' || character == '_' || character == '-')
            .to_string();
    }

    normalized
}

pub(crate) fn validate_config(field_type: &str, config: &Value) -> Result<Value, String> {
    let clean = validate_type_config(field_type, config)?;
    let clean = super::column_summaries::validate(field_type, config, clean)?;
    let clean = super::form_rules::normalize(field_type, config, clean)?;
    super::privacy::normalize(config, clean)
}

fn validate_type_config(field_type: &str, config: &Value) -> Result<Value, String> {
    match field_type {
        "relationship" | "lookup" | "rollup" => super::relationships::config(field_type, config),
        "select" => {
            let options = config
                .get("options")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    "Select fields require config.options as an array of values.".to_string()
                })?;

            let mut cleaned: Vec<String> = Vec::new();

            for option in options {
                let value = option.as_str().unwrap_or_default().trim().to_string();

                if value.is_empty() {
                    continue;
                }

                if !cleaned
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(&value))
                {
                    cleaned.push(value);
                }
            }

            if cleaned.is_empty() {
                return Err("Select fields require at least one non-empty option.".to_string());
            }

            Ok(json!({ "options": cleaned }))
        }

        "auto_number" => {
            let scope = config
                .get("scope")
                .and_then(Value::as_str)
                .unwrap_or("global")
                .trim()
                .to_ascii_lowercase();

            if scope != "global" && scope != "yearly" {
                return Err("Auto Number scope must be 'global' or 'yearly'.".to_string());
            }

            let prefix = config
                .get("prefix")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();

            let padding = config
                .get("padding")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(12);

            Ok(json!({
                "scope": scope,
                "prefix": prefix,
                "padding": padding,
            }))
        }

        "formula" => {
            if super::calculated::text(config) {
                return super::calculated::normalize_text(config);
            }
            let expression = config
                .get("expression")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if expression.len() > 1_000 {
                return Err("Formula expressions cannot exceed 1,000 characters.".to_string());
            }
            validate_expression(expression)?;
            let decimals = config
                .get("decimals")
                .and_then(Value::as_u64)
                .unwrap_or(2)
                .min(12);
            Ok(json!({ "expression": expression, "decimals": decimals }))
        }

        "attachments" => {
            let storage_name = config
                .get("storage_name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let normalized_storage = normalize_attachment_storage_name(storage_name);

            let description = config
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();

            let profile_photo = config["profile_photo"] == true;
            let multiple = !profile_photo
                && config
                    .get("multiple")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);

            let max_files = if multiple {
                config
                    .get("max_files")
                    .and_then(Value::as_u64)
                    .filter(|value| *value > 0)
                    .map(|value| value.min(10_000))
            } else {
                Some(1)
            };

            let mut clean = json!({
                "storage_name": normalized_storage,
                "description": description,
                "multiple": multiple,
                "max_files": max_files,
            });
            if profile_photo {
                clean["profile_photo"] = json!(true);
            }
            Ok(clean)
        }

        _ => Ok(json!({})),
    }
}

/// Shared domain validation over a database-owned schema snapshot.
pub(crate) fn validate_formula_catalog(
    fields: &[FieldDefinition],
    field_key: &str,
    config: &Value,
) -> Result<(), String> {
    let references = super::calculated::references(config);
    if references.contains(&field_key.to_ascii_lowercase()) {
        return Err("A formula cannot reference itself.".into());
    }
    let available = fields
        .iter()
        .filter(|f| {
            f.active
                && !matches!(
                    f.field_type.as_str(),
                    "lookup" | "relationship" | "attachments"
                )
        })
        .map(|f| f.key.to_ascii_lowercase())
        .collect::<HashSet<_>>();
    let unknown = references
        .into_iter()
        .filter(|field| !available.contains(field))
        .collect::<Vec<_>>();
    if unknown.is_empty() {
        if config
            .get("table_summary")
            .and_then(Value::as_str)
            .is_some_and(|method| method != "none")
            && super::calculated::references(config).iter().any(|key| {
                fields
                    .iter()
                    .find(|f| f.key == *key)
                    .is_some_and(|f| super::calculated::live(f, fields))
            })
        {
            return Err("Column summaries require saved numeric values, not live linked calculations. Use the incoming total directly or summarize its saved source amount.".into());
        }
        if super::calculated::text(config)
            && super::calculated::references(config).iter().any(|key| {
                fields
                    .iter()
                    .find(|f| f.key == *key)
                    .is_some_and(|f| super::calculated::live(f, fields))
            })
        {
            return Err("Combined text uses saved scalar fields, not live linked totals.".into());
        }
        Ok(())
    } else {
        Err(format!(
            "Unknown field key{} in formula: {}.",
            if unknown.len() == 1 { "" } else { "s" },
            unknown.join(", ")
        ))
    }
}

#[cfg(test)]
fn bool_from_i64(value: i64) -> bool {
    value != 0
}

#[cfg(test)]
fn row_to_field(row: &rusqlite::Row<'_>) -> rusqlite::Result<FieldDefinition> {
    let config_text: String = row.get(12)?;

    Ok(FieldDefinition {
        uid: row.get(0)?,
        key: row.get(1)?,
        label: row.get(2)?,
        field_type: row.get(3)?,
        required: bool_from_i64(row.get(4)?),
        unique_value: bool_from_i64(row.get(5)?),
        searchable: bool_from_i64(row.get(6)?),
        sortable: bool_from_i64(row.get(7)?),
        table_visible: bool_from_i64(row.get(8)?),
        table_priority: row.get(9)?,
        position: row.get(10)?,
        active: bool_from_i64(row.get(11)?),
        config: serde_json::from_str(&config_text).unwrap_or_else(|_| json!({})),
    })
}

#[allow(clippy::too_many_arguments)]
fn insert_builtin_field(
    connection: &rusqlite::Connection,
    uid: &str,
    key: &str,
    label: &str,
    field_type: &str,
    required: bool,
    unique_value: bool,
    searchable: bool,
    sortable: bool,
    table_visible: bool,
    table_priority: i64,
    position: i64,
    config: &Value,
) -> rusqlite::Result<()> {
    connection.execute(
        r#"
        INSERT OR IGNORE INTO mx_fields (
            uid,
            field_key,
            label,
            field_type,
            required,
            unique_value,
            searchable,
            sortable,
            table_visible,
            table_priority,
            position,
            active,
            config_json
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7,
            ?8, ?9, ?10, ?11, 1, ?12
        )
        "#,
        params![
            uid,
            key,
            label,
            field_type,
            if required { 1_i64 } else { 0_i64 },
            if unique_value { 1_i64 } else { 0_i64 },
            if searchable { 1_i64 } else { 0_i64 },
            if sortable { 1_i64 } else { 0_i64 },
            if table_visible { 1_i64 } else { 0_i64 },
            table_priority,
            position,
            config.to_string(),
        ],
    )?;

    Ok(())
}

pub(crate) fn ensure_dynamic_schema(connection: &rusqlite::Connection) -> rusqlite::Result<()> {
    if crate::db::schema::initialized(connection) {
        return Ok(());
    }
    ensure_mx_record_schema(connection)?;

    connection.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS mx_schema_meta (
            id               INTEGER PRIMARY KEY CHECK(id = 1),
            schema_revision  INTEGER NOT NULL DEFAULT 1 CHECK(schema_revision >= 1),
            legacy_migrated  INTEGER NOT NULL DEFAULT 0 CHECK(legacy_migrated IN (0, 1))
        );

        INSERT OR IGNORE INTO mx_schema_meta (
            id,
            schema_revision,
            legacy_migrated
        ) VALUES (1, 1, 0);

        CREATE TABLE IF NOT EXISTS mx_system_fields (
            field_key       TEXT PRIMARY KEY NOT NULL COLLATE NOCASE,
            label           TEXT NOT NULL,
            field_type      TEXT NOT NULL,
            searchable      INTEGER NOT NULL DEFAULT 1 CHECK(searchable IN (0, 1)),
            sortable        INTEGER NOT NULL DEFAULT 0 CHECK(sortable IN (0, 1)),
            table_visible   INTEGER NOT NULL DEFAULT 1 CHECK(table_visible IN (0, 1)),
            table_priority  INTEGER NOT NULL DEFAULT 80,
            position        INTEGER NOT NULL DEFAULT 1000000
        );

        CREATE TABLE IF NOT EXISTS mx_fields (
            uid             TEXT PRIMARY KEY NOT NULL,
            field_key       TEXT NOT NULL UNIQUE COLLATE NOCASE,
            label           TEXT NOT NULL,
            field_type      TEXT NOT NULL,
            required        INTEGER NOT NULL DEFAULT 0 CHECK(required IN (0, 1)),
            unique_value    INTEGER NOT NULL DEFAULT 0 CHECK(unique_value IN (0, 1)),
            searchable      INTEGER NOT NULL DEFAULT 1 CHECK(searchable IN (0, 1)),
            sortable        INTEGER NOT NULL DEFAULT 1 CHECK(sortable IN (0, 1)),
            table_visible   INTEGER NOT NULL DEFAULT 1 CHECK(table_visible IN (0, 1)),
            table_priority  INTEGER NOT NULL DEFAULT 50,
            position        INTEGER NOT NULL DEFAULT 0,
            active          INTEGER NOT NULL DEFAULT 1 CHECK(active IN (0, 1)),
            config_json     TEXT NOT NULL DEFAULT '{}'
        );

        CREATE INDEX IF NOT EXISTS idx_mx_fields_active_position
            ON mx_fields(active, position, label COLLATE NOCASE);

        CREATE INDEX IF NOT EXISTS idx_mx_fields_table
            ON mx_fields(active, table_visible, table_priority DESC, position);

        CREATE TABLE IF NOT EXISTS mx_record_values (
            record_uid      TEXT NOT NULL,
            field_uid       TEXT NOT NULL,
            value_text      TEXT,
            value_integer   INTEGER,
            value_real      REAL,
            value_boolean   INTEGER CHECK(value_boolean IS NULL OR value_boolean IN (0, 1)),
            PRIMARY KEY(record_uid, field_uid),
            FOREIGN KEY(record_uid)
                REFERENCES mx_records(uid)
                ON DELETE CASCADE,
            FOREIGN KEY(field_uid)
                REFERENCES mx_fields(uid)
                ON DELETE RESTRICT
        );

        CREATE INDEX IF NOT EXISTS idx_mx_record_values_field_text
            ON mx_record_values(field_uid, value_text COLLATE NOCASE, record_uid);

        CREATE INDEX IF NOT EXISTS idx_mx_record_values_field_integer
            ON mx_record_values(field_uid, value_integer, record_uid);

        CREATE INDEX IF NOT EXISTS idx_mx_record_values_field_real
            ON mx_record_values(field_uid, value_real, record_uid);

        CREATE INDEX IF NOT EXISTS idx_mx_record_values_record
            ON mx_record_values(record_uid, field_uid);

        CREATE TABLE IF NOT EXISTS mx_unique_values (
            field_uid         TEXT NOT NULL,
            normalized_value  TEXT NOT NULL,
            record_uid        TEXT NOT NULL,
            PRIMARY KEY(field_uid, normalized_value),
            UNIQUE(field_uid, record_uid),
            FOREIGN KEY(field_uid)
                REFERENCES mx_fields(uid)
                ON DELETE RESTRICT,
            FOREIGN KEY(record_uid)
                REFERENCES mx_records(uid)
                ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS mx_field_sequences (
            field_uid   TEXT NOT NULL,
            scope_key   TEXT NOT NULL,
            last_value  INTEGER NOT NULL DEFAULT 0 CHECK(last_value >= 0),
            PRIMARY KEY(field_uid, scope_key),
            FOREIGN KEY(field_uid)
                REFERENCES mx_fields(uid)
                ON DELETE RESTRICT
        );
        "#,
    )?;

    // Attach the legacy global structure to the default module and make the
    // same tables capable of holding independent schemas for new modules.
    ensure_module_schema(connection)?;

    // Bring old attachment metadata tables up to the minimum shape needed for
    // File Attachment fields before migration. Fresh databases already have
    // these columns; ALTER TABLE runs only for older deployments.
    let attachment_column_exists =
        |name: &str| -> rusqlite::Result<bool> {
            connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('mx_attachments') WHERE name = ?1)",
            params![name],
            |row| row.get::<_, i64>(0),
        ).map(|value| value != 0)
        };

    if !attachment_column_exists("attachment_field_uid")? {
        connection.execute(
            "ALTER TABLE mx_attachments ADD COLUMN attachment_field_uid TEXT",
            [],
        )?;
    }
    if !attachment_column_exists("attachment_field_label")? {
        connection.execute(
            "ALTER TABLE mx_attachments ADD COLUMN attachment_field_label TEXT NOT NULL DEFAULT ''",
            [],
        )?;
    }
    if !attachment_column_exists("attachment_field_storage_name")? {
        connection.execute(
            "ALTER TABLE mx_attachments ADD COLUMN attachment_field_storage_name TEXT NOT NULL DEFAULT ''",
            [],
        )?;
    }
    if !attachment_column_exists("created_at")? {
        connection.execute(
            "ALTER TABLE mx_attachments ADD COLUMN created_at INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
        connection.execute(
            "UPDATE mx_attachments SET created_at = CAST(STRFTIME('%s','now') AS INTEGER) * 1000 WHERE created_at = 0",
            [],
        )?;
    }

    // MX has no built-in business fields. Older builds exposed a permanent
    // Attached Files system field; remove only that compatibility row.
    connection.execute(
        "DELETE FROM mx_system_fields WHERE field_key = 'attachments' COLLATE NOCASE",
        [],
    )?;

    // Migrate attachment-field definitions created by the presentation-feedback
    // patch into the ordinary dynamic schema. This is deliberately additive:
    // existing field UIDs are preserved so attachment metadata keeps pointing
    // at the same logical field without moving N1 objects.
    let legacy_attachment_fields_exist: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='mx_attachment_fields')",
        [],
        |row| row.get::<_, i64>(0),
    )? != 0;

    if legacy_attachment_fields_exist {
        let mut statement = connection.prepare(
            r#"
            SELECT
                uid,
                field_key,
                label,
                storage_name,
                description,
                required,
                multiple,
                max_files,
                position,
                active
            FROM mx_attachment_fields
            ORDER BY position ASC, label COLLATE NOCASE ASC
            "#,
        )?;

        let legacy_fields = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, Option<i64>>(7)?,
                    row.get::<_, i64>(8)?,
                    row.get::<_, i64>(9)?,
                ))
            })?
            .collect::<Result<Vec<_>, rusqlite::Error>>()?;

        let mut migrated = 0usize;
        for (
            uid,
            key,
            label,
            storage_name,
            description,
            required,
            multiple,
            max_files,
            position,
            active,
        ) in legacy_fields
        {
            let config = json!({
                "storage_name": storage_name,
                "description": description,
                "multiple": multiple != 0,
                "max_files": max_files.filter(|&value| value > 0),
            });

            migrated += connection.execute(
                r#"
                INSERT OR IGNORE INTO mx_fields (
                    uid,
                    field_key,
                    label,
                    field_type,
                    required,
                    unique_value,
                    searchable,
                    sortable,
                    table_visible,
                    table_priority,
                    position,
                    active,
                    config_json
                ) VALUES (
                    ?1, ?2, ?3, 'attachments', ?4, 0, 1, 0, 1, 50, ?5, ?6, ?7
                )
                "#,
                params![
                    uid,
                    key,
                    label,
                    if required != 0 { 1_i64 } else { 0_i64 },
                    position.max(0),
                    if active != 0 { 1_i64 } else { 0_i64 },
                    config.to_string(),
                ],
            )?;
        }

        if migrated > 0 {
            connection.execute(
                "UPDATE mx_schema_meta SET schema_revision = schema_revision + 1 WHERE id = 1",
                [],
            )?;
        }
    }

    // If a deployment already contains old unscoped attachments, surface them
    // as one ordinary File Attachment field instead of retaining a hidden
    // permanent system capability. Fresh/empty installations remain blank.
    let attachment_columns_exist: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('mx_attachments') WHERE name='attachment_field_uid')",
        [],
        |row| row.get::<_, i64>(0),
    )? != 0;

    if attachment_columns_exist {
        let legacy_unscoped_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM mx_attachments WHERE attachment_field_uid IS NULL OR TRIM(attachment_field_uid) = ''",
            [],
            |row| row.get(0),
        )?;

        if legacy_unscoped_count > 0 {
            let legacy_uid = "mx-field-legacy-attachments";
            connection.execute(
                r#"
                INSERT OR IGNORE INTO mx_fields (
                    uid,
                    field_key,
                    label,
                    field_type,
                    required,
                    unique_value,
                    searchable,
                    sortable,
                    table_visible,
                    table_priority,
                    position,
                    active,
                    config_json
                ) VALUES (
                    ?1,
                    'legacy_attachments',
                    'Migrated Attachments',
                    'attachments',
                    0,
                    0,
                    1,
                    0,
                    1,
                    50,
                    1000000,
                    1,
                    '{"storage_name":"Migrated_Attachments","description":"Preserved files migrated from an older MX attachment capability. This is now an ordinary editable File Attachment field.","multiple":true,"max_files":null}'
                )
                "#,
                params![legacy_uid],
            )?;

            connection.execute(
                r#"
                UPDATE mx_attachments
                SET
                    attachment_field_uid = ?1,
                    attachment_field_label = 'Migrated Attachments',
                    attachment_field_storage_name = 'Migrated_Attachments'
                WHERE attachment_field_uid IS NULL OR TRIM(attachment_field_uid) = ''
                "#,
                params![legacy_uid],
            )?;
        }
    }

    let record_count: i64 =
        connection.query_row("SELECT COUNT(*) FROM mx_records", [], |row| row.get(0))?;

    /*
     * Fresh deployments own their structure. MX must not invent one.
     *
     * Earlier dynamic builds accidentally inserted seven historical fields
     * into empty databases. Those defaults used fixed UIDs, so when there
     * are no records we can safely remove only those generated defaults
     * without touching Administrator-created fields.
     */
    if record_count == 0 {
        connection.execute(
            r#"
            DELETE FROM mx_field_sequences
            WHERE field_uid IN (
                'mx-field-control-no',
                'mx-field-date',
                'mx-field-office',
                'mx-field-requestor',
                'mx-field-subject',
                'mx-field-route',
                'mx-field-remarks'
            )
            "#,
            [],
        )?;

        connection.execute(
            r#"
            DELETE FROM mx_unique_values
            WHERE field_uid IN (
                'mx-field-control-no',
                'mx-field-date',
                'mx-field-office',
                'mx-field-requestor',
                'mx-field-subject',
                'mx-field-route',
                'mx-field-remarks'
            )
            "#,
            [],
        )?;

        connection.execute(
            r#"
            DELETE FROM mx_record_values
            WHERE field_uid IN (
                'mx-field-control-no',
                'mx-field-date',
                'mx-field-office',
                'mx-field-requestor',
                'mx-field-subject',
                'mx-field-route',
                'mx-field-remarks'
            )
            "#,
            [],
        )?;

        let removed_defaults = connection.execute(
            r#"
            DELETE FROM mx_fields
            WHERE uid IN (
                'mx-field-control-no',
                'mx-field-date',
                'mx-field-office',
                'mx-field-requestor',
                'mx-field-subject',
                'mx-field-route',
                'mx-field-remarks'
            )
            "#,
            [],
        )?;

        if removed_defaults > 0 {
            connection.execute(
                r#"
                UPDATE mx_schema_meta
                SET schema_revision = schema_revision + 1
                WHERE id = 1
                "#,
                [],
            )?;
        }
    }

    let field_count: i64 =
        connection.query_row("SELECT COUNT(*) FROM mx_fields", [], |row| row.get(0))?;

    /*
     * Compatibility only.
     *
     * If actual legacy records exist, expose the historical columns through
     * the dynamic field system so existing deployments migrate safely.
     * A fresh deployment never receives these fields.
     */
    if record_count > 0 && field_count == 0 {
        insert_builtin_field(
            connection,
            "mx-field-control-no",
            "control_no",
            "Control No.",
            "auto_number",
            true,
            true,
            true,
            true,
            true,
            100,
            0,
            &json!({
                "scope": "yearly",
                "prefix": "",
                "padding": 0,
            }),
        )?;

        insert_builtin_field(
            connection,
            "mx-field-date",
            "date",
            "Date",
            "date",
            true,
            false,
            true,
            true,
            true,
            90,
            10,
            &json!({}),
        )?;

        insert_builtin_field(
            connection,
            "mx-field-office",
            "office",
            "Office",
            "text",
            true,
            false,
            true,
            true,
            true,
            80,
            20,
            &json!({}),
        )?;

        insert_builtin_field(
            connection,
            "mx-field-requestor",
            "requestor",
            "Requestor",
            "text",
            true,
            false,
            true,
            true,
            true,
            60,
            30,
            &json!({}),
        )?;

        insert_builtin_field(
            connection,
            "mx-field-subject",
            "subject",
            "Subject",
            "long_text",
            true,
            false,
            true,
            true,
            true,
            95,
            40,
            &json!({}),
        )?;

        insert_builtin_field(
            connection,
            "mx-field-route",
            "routed_to_div",
            "Routed To Div.",
            "text",
            true,
            false,
            true,
            true,
            true,
            50,
            50,
            &json!({}),
        )?;

        insert_builtin_field(
            connection,
            "mx-field-remarks",
            "remarks",
            "Remarks",
            "long_text",
            false,
            false,
            true,
            true,
            false,
            20,
            60,
            &json!({}),
        )?;
    }

    let legacy_migrated: i64 = connection.query_row(
        "SELECT legacy_migrated FROM mx_schema_meta WHERE id = 1",
        [],
        |row| row.get(0),
    )?;

    if legacy_migrated == 0 && record_count > 0 {
        connection.execute_batch(
            r#"
            INSERT OR IGNORE INTO mx_record_values (
                record_uid,
                field_uid,
                value_integer
            )
            SELECT
                r.uid,
                f.uid,
                r.control_no
            FROM mx_records r
            JOIN mx_fields f
              ON f.field_key = 'control_no' COLLATE NOCASE;

            INSERT OR IGNORE INTO mx_record_values (
                record_uid,
                field_uid,
                value_text
            )
            SELECT r.uid, f.uid, r.date
            FROM mx_records r
            JOIN mx_fields f
              ON f.field_key = 'date' COLLATE NOCASE;

            INSERT OR IGNORE INTO mx_record_values (
                record_uid,
                field_uid,
                value_text
            )
            SELECT r.uid, f.uid, r.office
            FROM mx_records r
            JOIN mx_fields f
              ON f.field_key = 'office' COLLATE NOCASE;

            INSERT OR IGNORE INTO mx_record_values (
                record_uid,
                field_uid,
                value_text
            )
            SELECT r.uid, f.uid, r.requestor
            FROM mx_records r
            JOIN mx_fields f
              ON f.field_key = 'requestor' COLLATE NOCASE;

            INSERT OR IGNORE INTO mx_record_values (
                record_uid,
                field_uid,
                value_text
            )
            SELECT r.uid, f.uid, r.subject
            FROM mx_records r
            JOIN mx_fields f
              ON f.field_key = 'subject' COLLATE NOCASE;

            INSERT OR IGNORE INTO mx_record_values (
                record_uid,
                field_uid,
                value_text
            )
            SELECT r.uid, f.uid, r.routed_to_div
            FROM mx_records r
            JOIN mx_fields f
              ON f.field_key = 'routed_to_div' COLLATE NOCASE;

            INSERT OR IGNORE INTO mx_record_values (
                record_uid,
                field_uid,
                value_text
            )
            SELECT r.uid, f.uid, r.remarks
            FROM mx_records r
            JOIN mx_fields f
              ON f.field_key = 'remarks' COLLATE NOCASE;

            /*
             * Seed the dynamic yearly Auto Number sequence from the legacy
             * control-number data. This prevents the first dynamic record from
             * starting at 1 again on an existing deployment.
             */
            INSERT INTO mx_field_sequences (
                field_uid,
                scope_key,
                last_value
            )
            SELECT
                f.uid,
                CAST(r.control_year AS TEXT),
                MAX(r.control_no)
            FROM mx_records r
            JOIN mx_fields f
              ON f.field_key = 'control_no' COLLATE NOCASE
            WHERE r.control_year > 0
            GROUP BY f.uid, r.control_year
            ON CONFLICT(field_uid, scope_key)
            DO UPDATE SET
                last_value = MAX(last_value, excluded.last_value);

            UPDATE mx_schema_meta
            SET legacy_migrated = 1
            WHERE id = 1;
            "#,
        )?;
    } else if legacy_migrated == 0 {
        connection.execute(
            r#"
            UPDATE mx_schema_meta
            SET legacy_migrated = 1
            WHERE id = 1
            "#,
            [],
        )?;
    }

    super::relationships::ensure(connection)?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn load_module_fields_db(
    connection: &rusqlite::Connection,
    module_uid: &str,
    include_archived: bool,
) -> rusqlite::Result<Vec<FieldDefinition>> {
    ensure_dynamic_schema(connection)?;
    load_module_fields_initialized_db(connection, module_uid, include_archived)
}

#[cfg(test)]
/// Read-only variant for snapshots after schema initialization. Never run
/// migration writes while upgrading a deferred read transaction under WAL.
pub(crate) fn load_module_fields_initialized_db(
    connection: &rusqlite::Connection,
    module_uid: &str,
    include_archived: bool,
) -> rusqlite::Result<Vec<FieldDefinition>> {
    let sql = if include_archived {
        r#"
        SELECT
            uid,
            COALESCE(module_key, field_key),
            label,
            field_type,
            required,
            unique_value,
            searchable,
            sortable,
            table_visible,
            table_priority,
            position,
            active,
            config_json
        FROM mx_fields
        WHERE module_uid = ?1
        ORDER BY active DESC, position ASC, label COLLATE NOCASE ASC
        "#
    } else {
        r#"
        SELECT
            uid,
            COALESCE(module_key, field_key),
            label,
            field_type,
            required,
            unique_value,
            searchable,
            sortable,
            table_visible,
            table_priority,
            position,
            active,
            config_json
        FROM mx_fields
        WHERE module_uid = ?1 AND active = 1
        ORDER BY position ASC, label COLLATE NOCASE ASC
        "#
    };

    let mut statement = connection.prepare(sql)?;
    let rows = statement.query_map(params![module_uid], row_to_field)?;

    rows.collect::<Result<Vec<_>, _>>()
}

pub(crate) fn field_map_by_key(fields: &[FieldDefinition]) -> BTreeMap<String, FieldDefinition> {
    fields
        .iter()
        .cloned()
        .map(|field| (field.key.clone(), field))
        .collect()
}

pub(crate) fn validate_field_type_change(existing: &str, next: &str) -> Result<(), String> {
    if existing == next || (existing == "text" && next == "long_text") {
        Ok(())
    } else {
        Err(format!(
            "Cannot change this field from {existing} to {next} automatically. Text → Long text is supported in place without deleting records. Other conversions need a validated data migration; existing values have not been changed."
        ))
    }
}
