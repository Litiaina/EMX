//! Reporting request/response contracts and inherited SQLite regression fixtures.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[cfg(test)]
use crate::api::{
    audit::ensure_audit_schema,
    lifecycle::ensure_record_lifecycle_schema,
    mx::{attachment_fields::ensure_attachment_fields_schema, schema::ensure_dynamic_schema},
};
#[cfg(test)]
use rusqlite::{Connection, params_from_iter, types::Value as SqlValue};

#[derive(Debug, Deserialize, Default, Clone)]
pub struct ReportQuery {
    pub module_uid: Option<String>,
    pub group_field_uid: Option<String>,
    pub secondary_group_field_uid: Option<String>,
    pub action_field_uid: Option<String>,
    pub action_mode: Option<String>,
    pub action_value: Option<String>,
    pub attachment_field_uid: Option<String>,
    pub date_field_uid: Option<String>,
    pub date_from: Option<String>,
    pub date_to: Option<String>,
    pub time_bucket: Option<String>,
    /// JSON array of field or attachment predicates. Every predicate is ANDed.
    pub filters: Option<String>,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub struct UserPerformanceQuery {
    pub date_from: Option<String>,
    pub date_to: Option<String>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct ExportQuery {
    pub kind: String,
    pub group_field_uid: Option<String>,
    pub module_uid: Option<String>,
    pub secondary_group_field_uid: Option<String>,
    pub action_field_uid: Option<String>,
    pub action_mode: Option<String>,
    pub action_value: Option<String>,
    pub attachment_field_uid: Option<String>,
    pub date_field_uid: Option<String>,
    pub date_from: Option<String>,
    pub date_to: Option<String>,
    pub time_bucket: Option<String>,
    pub filters: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ContextFilter {
    pub field_uid: Option<String>,
    pub attachment_field_uid: Option<String>,
    pub operator: String,
    pub value: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SaveDashboardConfigRequest {
    pub config: Value,
}

#[derive(Debug, Serialize)]
pub struct ActionRateRow {
    pub group: String,
    pub total: u64,
    pub actioned: u64,
    pub pending: u64,
    pub rate: f64,
}

#[derive(Debug, Serialize, Clone)]
pub struct UserPerformanceRow {
    pub actor_uid: String,
    pub actor_name: String,
    pub actor_email: String,
    pub records_created: u64,
    pub records_updated: u64,
    pub attachments_uploaded: u64,
    pub records_deleted: u64,
    pub attachment_downloads: u64,
    pub successful_actions: u64,
    pub failed_actions: u64,
    pub unique_records_touched: u64,
    pub last_activity: i64,
}

impl From<ExportQuery> for ReportQuery {
    fn from(q: ExportQuery) -> Self {
        Self {
            module_uid: q.module_uid,
            group_field_uid: q.group_field_uid,
            secondary_group_field_uid: q.secondary_group_field_uid,
            action_field_uid: q.action_field_uid,
            action_mode: q.action_mode,
            action_value: q.action_value,
            attachment_field_uid: q.attachment_field_uid,
            date_field_uid: q.date_field_uid,
            date_from: q.date_from,
            date_to: q.date_to,
            time_bucket: q.time_bucket,
            filters: q.filters,
        }
    }
}

#[cfg(test)]
fn report_error(message: impl Into<String>) -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName(message.into())
}

#[cfg(test)]
pub(crate) fn ensure_reporting_schema(connection: &Connection) -> rusqlite::Result<()> {
    if crate::db::schema::initialized(connection) {
        return Ok(());
    }
    ensure_dynamic_schema(connection)?;
    ensure_record_lifecycle_schema(connection)?;
    ensure_attachment_fields_schema(connection)?;

    connection.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS mx_dashboard_config (
            id          INTEGER PRIMARY KEY NOT NULL CHECK(id = 1),
            revision    INTEGER NOT NULL DEFAULT 0 CHECK(revision >= 0),
            config_json TEXT NOT NULL DEFAULT '{"widgets":[],"show_user_performance":false}',
            updated_at  INTEGER NOT NULL DEFAULT 0
        );

        INSERT OR IGNORE INTO mx_dashboard_config (
            id, revision, config_json, updated_at
        ) VALUES (
            1, 0, '{"widgets":[],"show_user_performance":false}', 0
        );

        -- The previous presentation-feedback patch enabled user-performance
        -- by default. Convert only that untouched default row to the new blank
        -- dashboard. Never overwrite a dashboard the administrator edited.
        UPDATE mx_dashboard_config
        SET config_json = '{"widgets":[],"show_user_performance":false}'
        WHERE revision = 0
          AND config_json = '{"widgets":[],"show_user_performance":true}';
        "#,
    )
}

#[cfg(test)]
fn parse_start_date(value: &str) -> rusqlite::Result<i64> {
    let date = chrono::NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d")
        .map_err(|_| report_error("date_from must use YYYY-MM-DD"))?;
    Ok(date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| report_error("invalid date_from"))?
        .and_utc()
        .timestamp_millis())
}

#[cfg(test)]
fn parse_end_date(value: &str) -> rusqlite::Result<i64> {
    let date = chrono::NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d")
        .map_err(|_| report_error("date_to must use YYYY-MM-DD"))?;
    Ok(date
        .and_hms_opt(23, 59, 59)
        .ok_or_else(|| report_error("invalid date_to"))?
        .and_utc()
        .timestamp_millis()
        + 999)
}

#[cfg(test)]
fn user_performance_rows(
    connection: &Connection,
    query: &UserPerformanceQuery,
) -> rusqlite::Result<Vec<UserPerformanceRow>> {
    ensure_reporting_schema(connection)?;
    ensure_audit_schema(connection)?;

    let audit_exists = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='mx_audit_log')",
        [],
        |row| row.get::<_, i64>(0),
    )? != 0;

    let mut conditions = vec!["1 = 1".to_string()];
    let mut bind: Vec<SqlValue> = Vec::new();

    if let Some(from) = query
        .date_from
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        bind.push(SqlValue::Integer(parse_start_date(from)?));
        conditions.push(format!("created_at >= ?{}", bind.len()));
    }

    if let Some(to) = query
        .date_to
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        bind.push(SqlValue::Integer(parse_end_date(to)?));
        conditions.push(format!("created_at <= ?{}", bind.len()));
    }

    let audit_summary = if audit_exists {
        format!(
            r#"
        SELECT
            actor_uid,
            SUM(CASE WHEN success = 1 AND action = 'record.create' THEN 1 ELSE 0 END) AS records_created,
            SUM(CASE WHEN success = 1 AND action = 'record.update' THEN 1 ELSE 0 END) AS records_updated,
            SUM(CASE WHEN success = 1 AND action = 'attachment.upload' THEN 1 ELSE 0 END) AS attachments_uploaded,
            SUM(CASE WHEN success = 1 AND action = 'record.delete' THEN 1 ELSE 0 END) AS records_deleted,
            SUM(CASE WHEN success = 1 AND action = 'attachment.download' THEN 1 ELSE 0 END) AS attachment_downloads,
            SUM(CASE WHEN success = 1 THEN 1 ELSE 0 END) AS successful_actions,
            SUM(CASE WHEN success = 0 THEN 1 ELSE 0 END) AS failed_actions,
            COUNT(DISTINCT CASE WHEN target_type = 'record' THEN target_uid END) AS unique_records_touched,
            MAX(created_at) AS last_activity
        FROM mx_audit_log
        WHERE {}
        GROUP BY actor_uid
        "#,
            conditions.join(" AND ")
        )
    } else {
        "SELECT NULL AS actor_uid, 0 AS records_created, 0 AS records_updated, 0 AS attachments_uploaded, 0 AS records_deleted, 0 AS attachment_downloads, 0 AS successful_actions, 0 AS failed_actions, 0 AS unique_records_touched, 0 AS last_activity WHERE 0".to_string()
    };

    let sql = format!(
        r#"
        SELECT
            user.uid,
            user.name,
            user.email,
            COALESCE(activity.records_created, 0),
            COALESCE(activity.records_updated, 0),
            COALESCE(activity.attachments_uploaded, 0),
            COALESCE(activity.records_deleted, 0),
            COALESCE(activity.attachment_downloads, 0),
            COALESCE(activity.successful_actions, 0),
            COALESCE(activity.failed_actions, 0),
            COALESCE(activity.unique_records_touched, 0),
            COALESCE(activity.last_activity, 0)
        FROM users user
        LEFT JOIN ({audit_summary}) activity ON activity.actor_uid = user.uid
        ORDER BY COALESCE(activity.successful_actions, 0) DESC,
                 user.name COLLATE NOCASE,
                 user.uid
        "#
    );

    let mut statement = connection.prepare(&sql)?;
    let rows = statement.query_map(params_from_iter(bind.iter()), |row| {
        Ok(UserPerformanceRow {
            actor_uid: row.get(0)?,
            actor_name: row.get(1)?,
            actor_email: row.get(2)?,
            records_created: row.get::<_, i64>(3)?.max(0) as u64,
            records_updated: row.get::<_, i64>(4)?.max(0) as u64,
            attachments_uploaded: row.get::<_, i64>(5)?.max(0) as u64,
            records_deleted: row.get::<_, i64>(6)?.max(0) as u64,
            attachment_downloads: row.get::<_, i64>(7)?.max(0) as u64,
            successful_actions: row.get::<_, i64>(8)?.max(0) as u64,
            failed_actions: row.get::<_, i64>(9)?.max(0) as u64,
            unique_records_touched: row.get::<_, i64>(10)?.max(0) as u64,
            last_activity: row.get::<_, i64>(11)?.max(0),
        })
    })?;

    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_performance_includes_accounts_without_audit_activity() {
        let connection = Connection::open_in_memory().expect("open in-memory database");
        connection
            .execute_batch(
                r#"
                CREATE TABLE users (
                    uid TEXT PRIMARY KEY NOT NULL,
                    email TEXT NOT NULL,
                    name TEXT NOT NULL,
                    access_level INTEGER NOT NULL DEFAULT 1
                );
                INSERT INTO users(uid,email,name) VALUES
                    ('u1','one@example.test','One'),
                    ('u2','two@example.test','Two'),
                    ('u3','three@example.test','Three'),
                    ('u4','four@example.test','Four');
                "#,
            )
            .expect("create accounts");

        let rows = user_performance_rows(&connection, &UserPerformanceQuery::default())
            .expect("build performance rows");

        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|row| row.successful_actions == 0));
        assert!(rows.iter().all(|row| row.last_activity == 0));
    }

    #[test]
    fn user_performance_reconstructs_missing_module_audit_from_record_versions() {
        let connection = Connection::open_in_memory().expect("open in-memory database");
        connection
            .execute_batch(
                r#"
                CREATE TABLE users (
                    uid TEXT PRIMARY KEY NOT NULL,
                    email TEXT NOT NULL,
                    name TEXT NOT NULL,
                    access_level INTEGER NOT NULL DEFAULT 1
                );
                INSERT INTO users(uid,email,name,access_level) VALUES
                    ('u1','one@example.test','One',1),
                    ('u2','two@example.test','Two',1);
                "#,
            )
            .expect("create accounts");
        ensure_reporting_schema(&connection).expect("create reporting schema");
        connection
            .execute_batch(
                r#"
                INSERT INTO mx_record_versions(uid,record_uid,module_uid,version_no,event,actor_uid,created_at)
                VALUES
                    ('v1','record-1','inventory',1,'created','u2',1000),
                    ('v2','record-1','inventory',2,'updated','u2',2000);
                "#,
            )
            .expect("insert historical versions");

        let rows = user_performance_rows(&connection, &UserPerformanceQuery::default())
            .expect("build performance rows");
        let actor = rows.iter().find(|row| row.actor_uid == "u2").unwrap();
        assert_eq!(actor.records_created, 1);
        assert_eq!(actor.records_updated, 1);
        assert_eq!(actor.successful_actions, 2);
        assert_eq!(actor.unique_records_touched, 1);

        // Running the report again must not duplicate reconstructed entries.
        let rows = user_performance_rows(&connection, &UserPerformanceQuery::default())
            .expect("rebuild performance rows");
        let actor = rows.iter().find(|row| row.actor_uid == "u2").unwrap();
        assert_eq!(actor.successful_actions, 2);
    }
}
