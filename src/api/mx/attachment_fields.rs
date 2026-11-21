use rusqlite::OptionalExtension;

use crate::api::mx::schema::ensure_dynamic_schema;

fn column_exists(
    connection: &rusqlite::Connection,
    table: &str,
    column: &str,
) -> rusqlite::Result<bool> {
    let mut statement = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = statement.query([])?;

    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name.eq_ignore_ascii_case(column) {
            return Ok(true);
        }
    }

    Ok(false)
}

pub(crate) fn ensure_attachment_fields_schema(
    connection: &rusqlite::Connection,
) -> rusqlite::Result<()> {
    if crate::db::schema::initialized(connection) {
        return Ok(());
    }
    // File attachments are ordinary dynamic MX fields whose field_type is
    // "attachments". The attachment metadata columns remain on
    // mx_attachments so N1 objects can be associated with the exact field.
    ensure_dynamic_schema(connection)?;

    if !column_exists(connection, "mx_attachments", "attachment_field_uid")? {
        connection.execute(
            "ALTER TABLE mx_attachments ADD COLUMN attachment_field_uid TEXT",
            [],
        )?;
    }

    if !column_exists(connection, "mx_attachments", "attachment_field_label")? {
        connection.execute(
            "ALTER TABLE mx_attachments ADD COLUMN attachment_field_label TEXT NOT NULL DEFAULT ''",
            [],
        )?;
    }

    if !column_exists(
        connection,
        "mx_attachments",
        "attachment_field_storage_name",
    )? {
        connection.execute(
            "ALTER TABLE mx_attachments ADD COLUMN attachment_field_storage_name TEXT NOT NULL DEFAULT ''",
            [],
        )?;
    }

    if !column_exists(connection, "mx_attachments", "created_at")? {
        connection.execute(
            "ALTER TABLE mx_attachments ADD COLUMN created_at INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
        connection.execute(
            "UPDATE mx_attachments SET created_at = CAST(STRFTIME('%s','now') AS INTEGER) * 1000 WHERE created_at = 0",
            [],
        )?;
    }

    // Earlier MX builds made filenames unique across the entire record.
    // File Attachment is now a normal dynamic field, so the same filename may
    // legitimately exist in two different attachment fields.
    let table_sql: Option<String> = connection
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='mx_attachments'",
            [],
            |row| row.get(0),
        )
        .optional()?;

    if table_sql
        .as_deref()
        .is_some_and(|sql| sql.contains("UNIQUE(entry_uid, file_name)"))
    {
        connection.execute_batch(
            r#"
            ALTER TABLE mx_attachments RENAME TO mx_attachments_old_scope;

            CREATE TABLE mx_attachments (
                uid                           TEXT PRIMARY KEY NOT NULL,
                entry_uid                     TEXT NOT NULL,
                file_name                     TEXT NOT NULL COLLATE NOCASE,
                mime_type                     TEXT NOT NULL,
                size                          INTEGER NOT NULL CHECK(size >= 0),
                object_key                    TEXT NOT NULL UNIQUE,
                version_id                    TEXT,
                attachment_field_uid          TEXT,
                attachment_field_label        TEXT NOT NULL DEFAULT '',
                attachment_field_storage_name TEXT NOT NULL DEFAULT '',
                created_at                    INTEGER NOT NULL DEFAULT 0,
                FOREIGN KEY (entry_uid)
                    REFERENCES mx_records(uid)
                    ON DELETE CASCADE,
                UNIQUE(entry_uid, attachment_field_uid, file_name)
            );

            INSERT INTO mx_attachments (
                uid,
                entry_uid,
                file_name,
                mime_type,
                size,
                object_key,
                version_id,
                attachment_field_uid,
                attachment_field_label,
                attachment_field_storage_name,
                created_at
            )
            SELECT
                uid,
                entry_uid,
                file_name,
                mime_type,
                size,
                object_key,
                version_id,
                attachment_field_uid,
                attachment_field_label,
                attachment_field_storage_name,
                created_at
            FROM mx_attachments_old_scope;

            DROP TABLE mx_attachments_old_scope;
            "#,
        )?;
    }

    connection.execute_batch(
        r#"
        CREATE INDEX IF NOT EXISTS idx_mx_attachments_entry_uid
            ON mx_attachments(entry_uid);

        CREATE INDEX IF NOT EXISTS idx_mx_attachments_file_name
            ON mx_attachments(file_name COLLATE NOCASE);

        CREATE INDEX IF NOT EXISTS idx_mx_attachments_field
            ON mx_attachments(attachment_field_uid, entry_uid);
        "#,
    )?;

    Ok(())
}
