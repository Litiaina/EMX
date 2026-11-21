#[cfg(test)]
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[cfg(test)]
use crate::{
    api::modules::{DEFAULT_MODULE_UID, ensure_module_schema},
    api::mx::schema::ensure_dynamic_schema,
};

#[cfg(test)]
const STORAGE_ROOT: &str = "records";

#[derive(Debug, Clone, Serialize)]
pub struct StorageLayoutField {
    pub uid: String,
    pub key: String,
    pub label: String,
    pub field_type: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageLayoutResponse {
    pub module_uid: String,
    pub module_name: String,
    pub module_slug: String,
    pub configured: bool,
    pub revision: u64,
    pub root: String,
    pub folder_fields: Vec<StorageLayoutField>,
    pub file_prefix_field: Option<StorageLayoutField>,
    pub frozen_records: u64,
    pub preview: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateStorageLayoutRequest {
    #[serde(default)]
    pub folder_field_uids: Vec<String>,

    #[serde(default)]
    pub file_prefix_field_uid: Option<String>,
}

#[cfg(test)]
pub(crate) fn ensure_storage_layout_schema(
    connection: &rusqlite::Connection,
) -> rusqlite::Result<()> {
    if crate::db::schema::initialized(connection) {
        return Ok(());
    }
    ensure_dynamic_schema(connection)?;
    ensure_module_schema(connection)?;

    connection.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS mx_storage_layout_meta (
            id                     INTEGER PRIMARY KEY NOT NULL CHECK(id = 1),
            revision               INTEGER NOT NULL DEFAULT 0 CHECK(revision >= 0),
            file_prefix_field_uid  TEXT,
            FOREIGN KEY(file_prefix_field_uid)
                REFERENCES mx_fields(uid)
                ON DELETE RESTRICT
        );

        INSERT OR IGNORE INTO mx_storage_layout_meta (
            id,
            revision,
            file_prefix_field_uid
        ) VALUES (1, 0, NULL);

        CREATE TABLE IF NOT EXISTS mx_storage_layout_folders (
            position   INTEGER PRIMARY KEY NOT NULL CHECK(position >= 0),
            field_uid  TEXT NOT NULL UNIQUE,
            FOREIGN KEY(field_uid)
                REFERENCES mx_fields(uid)
                ON DELETE RESTRICT
        );

        CREATE TABLE IF NOT EXISTS mx_record_storage (
            record_uid       TEXT PRIMARY KEY NOT NULL,
            directory_path   TEXT NOT NULL,
            file_prefix      TEXT,
            layout_revision  INTEGER NOT NULL DEFAULT 0 CHECK(layout_revision >= 0),
            created_at       INTEGER NOT NULL,
            FOREIGN KEY(record_uid)
                REFERENCES mx_records(uid)
                ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_mx_record_storage_directory
            ON mx_record_storage(directory_path);

        CREATE TABLE IF NOT EXISTS mx_module_storage_layout_meta (
            module_uid             TEXT PRIMARY KEY NOT NULL,
            revision               INTEGER NOT NULL DEFAULT 0 CHECK(revision >= 0),
            file_prefix_field_uid  TEXT,
            FOREIGN KEY(module_uid)
                REFERENCES mx_modules(uid)
                ON DELETE CASCADE,
            FOREIGN KEY(file_prefix_field_uid)
                REFERENCES mx_fields(uid)
                ON DELETE RESTRICT
        );

        CREATE TABLE IF NOT EXISTS mx_module_storage_layout_folders (
            module_uid  TEXT NOT NULL,
            position    INTEGER NOT NULL CHECK(position >= 0),
            field_uid   TEXT NOT NULL,
            PRIMARY KEY(module_uid, position),
            UNIQUE(module_uid, field_uid),
            FOREIGN KEY(module_uid)
                REFERENCES mx_modules(uid)
                ON DELETE CASCADE,
            FOREIGN KEY(field_uid)
                REFERENCES mx_fields(uid)
                ON DELETE RESTRICT
        );

        INSERT OR IGNORE INTO mx_module_storage_layout_meta (
            module_uid,
            revision,
            file_prefix_field_uid
        )
        SELECT
            'mx-default-records',
            revision,
            file_prefix_field_uid
        FROM mx_storage_layout_meta
        WHERE id = 1
          AND EXISTS(SELECT 1 FROM mx_modules WHERE uid = 'mx-default-records');

        INSERT OR IGNORE INTO mx_module_storage_layout_folders (
            module_uid,
            position,
            field_uid
        )
        SELECT
            'mx-default-records',
            position,
            field_uid
        FROM mx_storage_layout_folders
        WHERE EXISTS(SELECT 1 FROM mx_modules WHERE uid = 'mx-default-records');
        "#,
    )
}

#[cfg(test)]
fn load_field(
    connection: &rusqlite::Connection,
    module_uid: &str,
    uid: &str,
) -> rusqlite::Result<StorageLayoutField> {
    connection.query_row(
        r#"
        SELECT
            uid,
            field_key,
            label,
            field_type
        FROM mx_fields
        WHERE uid = ?1
          AND module_uid = ?2
          AND active = 1
        "#,
        params![uid, module_uid],
        |row| {
            Ok(StorageLayoutField {
                uid: row.get(0)?,
                key: row.get(1)?,
                label: row.get(2)?,
                field_type: row.get(3)?,
            })
        },
    )
}

#[cfg(test)]
fn storage_root_for_module(
    connection: &rusqlite::Connection,
    module_uid: &str,
) -> rusqlite::Result<String> {
    if module_uid == DEFAULT_MODULE_UID {
        return Ok(STORAGE_ROOT.to_string());
    }

    let slug = connection.query_row(
        "SELECT slug FROM mx_modules WHERE uid = ?1",
        params![module_uid],
        |row| row.get::<_, String>(0),
    )?;

    Ok(format!(
        "{STORAGE_ROOT}/{}",
        sanitize_component(&slug, "module")
    ))
}

#[cfg(test)]
fn load_layout_db(
    connection: &rusqlite::Connection,
    module_uid: &str,
) -> rusqlite::Result<StorageLayoutResponse> {
    ensure_storage_layout_schema(connection)?;

    let (revision, prefix_uid): (i64, Option<String>) = connection
        .query_row(
            r#"
        SELECT revision, file_prefix_field_uid
        FROM mx_module_storage_layout_meta
        WHERE module_uid = ?1
        "#,
            params![module_uid],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .unwrap_or((0, None));
    let (module_name, module_slug) = connection.query_row(
        "SELECT name, slug FROM mx_modules WHERE uid = ?1",
        params![module_uid],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )?;

    let mut statement = connection.prepare(
        r#"
        SELECT f.uid, f.field_key, f.label, f.field_type
        FROM mx_module_storage_layout_folders layout
        JOIN mx_fields f
          ON f.uid = layout.field_uid
        WHERE layout.module_uid = ?1
          AND f.module_uid = ?1
          AND f.active = 1
        ORDER BY layout.position ASC
        "#,
    )?;

    let folder_fields = statement
        .query_map(params![module_uid], |row| {
            Ok(StorageLayoutField {
                uid: row.get(0)?,
                key: row.get(1)?,
                label: row.get(2)?,
                field_type: row.get(3)?,
            })
        })?
        .collect::<Result<Vec<_>, rusqlite::Error>>()?;

    let file_prefix_field = match prefix_uid {
        Some(uid) => load_field(connection, module_uid, &uid).optional()?,
        None => None,
    };

    let frozen_records: i64 = connection.query_row(
        r#"
        SELECT COUNT(*)
        FROM mx_record_storage storage
        JOIN mx_records record ON record.uid = storage.record_uid
        WHERE record.module_uid = ?1
        "#,
        params![module_uid],
        |row| row.get(0),
    )?;

    let root = storage_root_for_module(connection, module_uid)?;
    let mut preview_parts = vec![root.clone()];

    for field in &folder_fields {
        preview_parts.push(format!("<{}>", field.label));
    }

    // The configured File Attachment field always owns the final directory
    // segment at upload time, so show it in the saved preview as well.
    preview_parts.push("<File Attachment field>".to_string());

    let file_name = match &file_prefix_field {
        Some(field) => format!("<{}>__filename.ext", field.label),
        None => "filename.ext".to_string(),
    };

    preview_parts.push(file_name);
    let configured = revision > 0 || !folder_fields.is_empty() || file_prefix_field.is_some();

    Ok(StorageLayoutResponse {
        module_uid: module_uid.to_string(),
        module_name,
        module_slug,
        configured,
        revision: revision.max(0) as u64,
        root,
        folder_fields,
        file_prefix_field,
        frozen_records: frozen_records.max(0) as u64,
        preview: preview_parts.join("/"),
    })
}

pub(crate) fn sanitize_component(value: &str, fallback: &str) -> String {
    let mut output = String::with_capacity(value.len());

    for character in value.trim().chars() {
        if character.is_ascii_alphanumeric()
            || character == '.'
            || character == '-'
            || character == '_'
        {
            output.push(character);
        } else {
            output.push('_');
        }
    }

    while output.contains("__") {
        output = output.replace("__", "_");
    }

    let mut output = output
        .trim_matches(|character| character == '.' || character == '_' || character == '-')
        .to_string();

    if output.len() > 96 {
        output.truncate(96);
        output = output
            .trim_matches(|character| character == '.' || character == '_' || character == '-')
            .to_string();
    }

    if output.is_empty() {
        fallback.to_string()
    } else {
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insert_module(connection: &rusqlite::Connection, uid: &str, slug: &str) {
        ensure_storage_layout_schema(connection).unwrap();
        connection
            .execute(
                r#"
                INSERT INTO mx_modules(
                    uid, slug, name, singular_name, description, icon, color,
                    position, active, config_json, created_at, updated_at
                ) VALUES (?1, ?2, 'Cases', 'Case', '', 'C', '#1d4ed8', 2, 1, '{}', 1, 1)
                "#,
                params![uid, slug],
            )
            .unwrap();
    }

    #[test]
    fn custom_modules_have_isolated_storage_roots_and_layouts() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .unwrap();
        ensure_storage_layout_schema(&connection).unwrap();
        connection.execute("INSERT INTO mx_modules(uid,slug,name,singular_name,created_at,updated_at) VALUES(?1,'records','Records','Record',0,0)", params![DEFAULT_MODULE_UID]).unwrap();
        insert_module(&connection, "module-cases", "legal-cases");

        let default_layout = load_layout_db(&connection, DEFAULT_MODULE_UID).unwrap();
        let module_layout = load_layout_db(&connection, "module-cases").unwrap();

        assert_eq!(default_layout.root, "records");
        assert_eq!(default_layout.module_uid, DEFAULT_MODULE_UID);
        assert_eq!(default_layout.module_name, "Records");
        assert_eq!(module_layout.root, "records/legal-cases");
        assert_eq!(module_layout.module_uid, "module-cases");
        assert_eq!(module_layout.module_name, "Cases");
        assert!(!module_layout.configured);
        assert_eq!(
            module_layout.preview,
            "records/legal-cases/<File Attachment field>/filename.ext"
        );
        assert!(module_layout.folder_fields.is_empty());
        assert!(module_layout.file_prefix_field.is_none());
    }

    #[test]
    fn a_layout_rejects_fields_from_another_module() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .unwrap();
        ensure_storage_layout_schema(&connection).unwrap();
        insert_module(&connection, "module-cases", "cases");

        let default_field_uid = "default-office".to_string();
        connection
            .execute(
                r#"
                INSERT INTO mx_fields(
                    uid, field_key, label, field_type, required, unique_value,
                    searchable, sortable, table_visible, table_priority,
                    position, active, config_json, module_uid, module_key
                ) VALUES (?1, 'default_office', 'Office', 'text', 0, 0, 1, 1, 1, 50, 0, 1, '{}', ?2, 'office')
                "#,
                params![&default_field_uid, DEFAULT_MODULE_UID],
            )
            .unwrap();

        assert!(load_field(&connection, "module-cases", &default_field_uid).is_err());
    }
}
