#[cfg(test)]
use crate::api::modules::DEFAULT_MODULE_UID;
#[cfg(test)]
use crate::api::mx::records::ensure_record_collaboration_schema;
#[cfg(test)]
use rusqlite::params;
#[cfg(test)]
use serde::Serialize;
use serde_json::{Value, json};
#[cfg(test)]
use uuid::Uuid;

#[cfg(test)]
use crate::api::mx::schema::ensure_dynamic_schema;

#[cfg(test)]
#[derive(Debug, Clone, Serialize)]
struct TrashFieldValue {
    uid: String,
    key: String,
    label: String,
    field_type: String,
    value: Value,
    display_value: String,
    active: bool,

    #[serde(skip)]
    table_visible: bool,

    #[serde(skip)]
    table_priority: i64,

    #[serde(skip)]
    position: i64,
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize)]
struct TrashSummaryField {
    label: String,
    value: String,
}

#[cfg(test)]
fn has_column(
    connection: &rusqlite::Connection,
    table: &str,
    column: &str,
) -> rusqlite::Result<bool> {
    connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
            params![table, column],
            |row| row.get::<_, i64>(0),
        )
        .map(|value| value != 0)
}

#[cfg(test)]
pub(crate) fn ensure_record_lifecycle_schema(
    connection: &rusqlite::Connection,
) -> rusqlite::Result<()> {
    if crate::db::schema::initialized(connection) {
        return Ok(());
    }
    ensure_dynamic_schema(connection)?;
    if !has_column(connection, "mx_records", "deleted_at")? {
        connection.execute("ALTER TABLE mx_records ADD COLUMN deleted_at INTEGER", [])?;
    }
    if !has_column(connection, "mx_records", "deleted_by")? {
        connection.execute("ALTER TABLE mx_records ADD COLUMN deleted_by TEXT", [])?;
    }
    connection.execute_batch(
        r#"
        CREATE INDEX IF NOT EXISTS idx_mx_records_deleted ON mx_records(deleted_at, module_uid);

        CREATE TABLE IF NOT EXISTS mx_record_versions (
            uid         TEXT PRIMARY KEY NOT NULL,
            record_uid  TEXT NOT NULL,
            module_uid  TEXT NOT NULL,
            version_no  INTEGER NOT NULL,
            event       TEXT NOT NULL,
            actor_uid   TEXT NOT NULL,
            created_at  INTEGER NOT NULL,
            UNIQUE(record_uid, version_no)
        );

        CREATE TABLE IF NOT EXISTS mx_record_version_values (
            version_uid    TEXT NOT NULL,
            field_uid      TEXT NOT NULL,
            value_text     TEXT,
            value_integer  INTEGER,
            value_real     REAL,
            value_boolean  INTEGER,
            PRIMARY KEY(version_uid, field_uid),
            FOREIGN KEY(version_uid) REFERENCES mx_record_versions(uid) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS mx_record_version_attachments (
            version_uid          TEXT NOT NULL,
            attachment_uid       TEXT NOT NULL,
            file_name            TEXT NOT NULL,
            mime_type            TEXT NOT NULL,
            size                 INTEGER NOT NULL,
            object_key           TEXT NOT NULL,
            object_version_id    TEXT,
            attachment_field_uid TEXT,
            PRIMARY KEY(version_uid, attachment_uid),
            FOREIGN KEY(version_uid) REFERENCES mx_record_versions(uid) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_mx_record_versions_record
        ON mx_record_versions(record_uid, version_no DESC);
        "#,
    )
}

#[cfg(test)]
pub(crate) fn capture_record_version(
    transaction: &rusqlite::Transaction<'_>,
    record_uid: &str,
    module_uid: &str,
    event: &str,
    actor_uid: &str,
) -> rusqlite::Result<String> {
    let version_uid = Uuid::new_v4().to_string();
    let version_no = transaction.query_row(
        "SELECT COALESCE(MAX(version_no), 0) + 1 FROM mx_record_versions WHERE record_uid = ?1",
        params![record_uid],
        |row| row.get::<_, i64>(0),
    )?;
    transaction.execute(
        "INSERT INTO mx_record_versions(uid,record_uid,module_uid,version_no,event,actor_uid,created_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![version_uid, record_uid, module_uid, version_no, event, actor_uid, chrono::Utc::now().timestamp_millis()],
    )?;
    transaction.execute(
        r#"INSERT INTO mx_record_version_values(version_uid,field_uid,value_text,value_integer,value_real,value_boolean)
           SELECT ?1,field_uid,value_text,value_integer,value_real,value_boolean FROM mx_record_values WHERE record_uid = ?2"#,
        params![version_uid, record_uid],
    )?;
    transaction.execute(
        r#"INSERT INTO mx_record_version_attachments(version_uid,attachment_uid,file_name,mime_type,size,object_key,object_version_id,attachment_field_uid)
           SELECT ?1,uid,file_name,mime_type,size,object_key,version_id,attachment_field_uid FROM mx_attachments WHERE entry_uid = ?2"#,
        params![version_uid, record_uid],
    )?;
    Ok(version_uid)
}

// Deletion/restoration are revision boundaries too. A draft opened before
// Trash must not silently overwrite the restored record, even for a formerly
// empty field that has no existing field-revision metadata.
#[cfg(test)]
fn advance_lifecycle_revision(
    transaction: &rusqlite::Transaction<'_>,
    uid: &str,
    module_uid: &str,
    actor_uid: &str,
) -> rusqlite::Result<i64> {
    let revision = transaction.query_row(
        "UPDATE mx_records SET revision=revision+1 WHERE uid=?1 AND module_uid=?2 RETURNING revision",
        params![uid, module_uid], |row| row.get::<_, i64>(0),
    )?;
    transaction.execute(
        "INSERT INTO mx_record_field_revisions(record_uid,field_uid,revision,updated_at,updated_by)
         SELECT ?1,uid,?3,?4,?5 FROM mx_fields WHERE module_uid=?2
         ON CONFLICT(record_uid,field_uid) DO UPDATE SET
         revision=excluded.revision,updated_at=excluded.updated_at,updated_by=excluded.updated_by",
        params![
            uid,
            module_uid,
            revision,
            chrono::Utc::now().timestamp_millis(),
            actor_uid
        ],
    )?;
    Ok(revision)
}

pub(crate) fn trash_field_display_value(
    field_type: &str,
    config_text: &str,
    value: &Value,
) -> String {
    if value.is_null() {
        return String::new();
    }

    match field_type {
        "boolean" => value
            .as_bool()
            .map(|enabled| if enabled { "Yes" } else { "No" }.to_string())
            .unwrap_or_default(),
        "auto_number" => value
            .as_i64()
            .map(|number| {
                let config: Value = serde_json::from_str(config_text).unwrap_or_else(|_| json!({}));
                let prefix = config.get("prefix").and_then(Value::as_str).unwrap_or("");
                let padding = config
                    .get("padding")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    .min(12) as usize;
                if padding == 0 {
                    format!("{prefix}{number}")
                } else {
                    format!("{prefix}{number:0padding$}")
                }
            })
            .unwrap_or_default(),
        _ => value
            .as_str()
            .map(str::trim)
            .map(str::to_string)
            .unwrap_or_else(|| value.to_string()),
    }
}

pub(crate) fn truncate_summary_value(value: &str) -> String {
    const MAX_CHARACTERS: usize = 120;
    let mut characters = value.chars();
    let beginning = characters.by_ref().take(MAX_CHARACTERS).collect::<String>();
    if characters.next().is_some() {
        format!("{beginning}…")
    } else {
        beginning
    }
}

#[cfg(test)]
fn trash_summary_fields(fields: &[TrashFieldValue]) -> Vec<TrashSummaryField> {
    let mut candidates = fields
        .iter()
        .filter(|field| !field.display_value.trim().is_empty())
        .collect::<Vec<_>>();
    candidates.sort_by(|left, right| {
        right
            .active
            .cmp(&left.active)
            .then_with(|| right.table_visible.cmp(&left.table_visible))
            .then_with(|| right.table_priority.cmp(&left.table_priority))
            .then_with(|| left.position.cmp(&right.position))
    });
    candidates
        .into_iter()
        .take(3)
        .map(|field| TrashSummaryField {
            label: field.label.clone(),
            value: truncate_summary_value(&field.display_value),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_schema_adds_soft_delete_and_versions() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        ensure_record_lifecycle_schema(&connection).unwrap();
        assert!(has_column(&connection, "mx_records", "deleted_at").unwrap());
        let exists: bool = connection.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='mx_record_versions')",[],|row|row.get(0)).unwrap();
        assert!(exists);
    }

    #[test]
    fn version_snapshot_copies_values_and_attachment_versions() {
        let mut connection = rusqlite::Connection::open_in_memory().unwrap();
        ensure_record_lifecycle_schema(&connection).unwrap();
        connection.execute("INSERT INTO mx_records(uid,control_year,control_no,date,office,requestor,subject,routed_to_div,remarks,module_uid) VALUES ('record-1',0,1,'','','','','','',?1)",params![DEFAULT_MODULE_UID]).unwrap();
        connection.execute("INSERT INTO mx_attachments(uid,entry_uid,file_name,mime_type,size,object_key,version_id,created_at) VALUES ('attachment-1','record-1','test.pdf','application/pdf',4,'records/test.pdf','n1-version',1)",[]).unwrap();
        let transaction = connection.transaction().unwrap();
        capture_record_version(
            &transaction,
            "record-1",
            DEFAULT_MODULE_UID,
            "created",
            "actor-1",
        )
        .unwrap();
        transaction.commit().unwrap();
        let captured: (String, Option<String>) = connection
            .query_row(
                "SELECT file_name,object_version_id FROM mx_record_version_attachments",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            captured,
            ("test.pdf".to_string(), Some("n1-version".to_string()))
        );
    }

    #[test]
    fn trash_and_restore_invalidate_all_old_drafts_including_empty_fields() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        ensure_record_lifecycle_schema(&connection).unwrap();
        ensure_record_collaboration_schema(&connection).unwrap();
        connection.execute("INSERT INTO mx_records(uid,control_year,control_no,date,office,requestor,subject,routed_to_div,remarks,module_uid) VALUES ('boundary-record',0,1,'','','','','','',?1)", params![DEFAULT_MODULE_UID]).unwrap();
        connection.execute("INSERT INTO mx_fields(uid,field_key,label,field_type,module_uid,module_key) VALUES ('empty-field','empty','Empty','text',?1,'empty')", params![DEFAULT_MODULE_UID]).unwrap();
        let transaction = connection.unchecked_transaction().unwrap();
        assert_eq!(
            advance_lifecycle_revision(
                &transaction,
                "boundary-record",
                DEFAULT_MODULE_UID,
                "deleting-user"
            )
            .unwrap(),
            2
        );
        assert_eq!(
            advance_lifecycle_revision(
                &transaction,
                "boundary-record",
                DEFAULT_MODULE_UID,
                "restoring-admin"
            )
            .unwrap(),
            3
        );
        transaction.commit().unwrap();
        let field: (i64, String) = connection.query_row("SELECT revision,updated_by FROM mx_record_field_revisions WHERE record_uid='boundary-record' AND field_uid='empty-field'", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
        assert_eq!(field, (3, "restoring-admin".into()));
        assert!(
            field.0 > 1,
            "A revision-1 draft must conflict after restoration"
        );
        // The revision boundary is atomic with the lifecycle transaction.
        {
            let transaction = connection.unchecked_transaction().unwrap();
            advance_lifecycle_revision(
                &transaction,
                "boundary-record",
                DEFAULT_MODULE_UID,
                "rolled-back",
            )
            .unwrap();
        }
        assert_eq!(
            connection
                .query_row(
                    "SELECT revision FROM mx_records WHERE uid='boundary-record'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            3
        );
    }

    #[test]
    fn trash_summary_uses_configured_record_fields_instead_of_the_uid() {
        let fields = vec![
            TrashFieldValue {
                uid: "subject-field".into(),
                key: "subject".into(),
                label: "Subject".into(),
                field_type: "long_text".into(),
                value: json!("Building maintenance request"),
                display_value: "Building maintenance request".into(),
                active: true,
                table_visible: true,
                table_priority: 95,
                position: 4,
            },
            TrashFieldValue {
                uid: "office-field".into(),
                key: "office".into(),
                label: "Office".into(),
                field_type: "text".into(),
                value: json!("MCH"),
                display_value: "MCH".into(),
                active: true,
                table_visible: true,
                table_priority: 70,
                position: 2,
            },
        ];

        let summary = trash_summary_fields(&fields);

        assert_eq!(summary.len(), 2);
        assert_eq!(summary[0].label, "Subject");
        assert_eq!(summary[0].value, "Building maintenance request");
        assert_eq!(summary[1].label, "Office");
    }

    #[test]
    fn trash_auto_number_display_preserves_the_configured_identity() {
        assert_eq!(
            trash_field_display_value(
                "auto_number",
                r#"{"prefix":"CASE-","padding":5}"#,
                &json!(42),
            ),
            "CASE-00042"
        );
    }
}
