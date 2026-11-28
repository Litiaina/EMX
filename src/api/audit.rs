use axum::http::Method;
#[cfg(test)]
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Debug)]
pub(crate) struct AuditClassification {
    pub(crate) action: &'static str,
    pub(crate) target_type: Option<&'static str>,
    pub(crate) target_uid: Option<String>,
}

#[cfg(test)]
#[derive(Debug)]
struct AuditWrite {
    event_uid: String,
    actor_uid: String,
    actor_email: String,
    access_level: i64,
    action: String,
    method: String,
    path: String,
    target_type: Option<String>,
    target_uid: Option<String>,
    status_code: u16,
    success: bool,
    user_agent: Option<String>,
    created_at: i64,
}

#[derive(Debug, Deserialize, Default)]
pub struct AuditQuery {
    pub page: Option<usize>,
    pub limit: Option<usize>,
    pub user: Option<String>,
    pub action: Option<String>,
    pub result: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AuditEntry {
    pub id: i64,
    pub event_uid: String,
    pub actor_uid: String,
    pub actor_name: String,
    pub actor_email: String,
    pub access_level: i64,
    pub action: String,
    pub method: String,
    pub path: String,
    pub target_type: Option<String>,
    pub target_uid: Option<String>,
    pub status_code: i64,
    pub success: bool,
    pub user_agent: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Serialize)]
pub struct AuditPage {
    pub data: Vec<AuditEntry>,
    pub page: usize,
    pub limit: usize,
    pub total: usize,
    pub total_pages: usize,
    pub has_next: bool,
}

#[cfg(test)]
const AUDIT_BATCH: usize = 32;

#[cfg(test)]
fn write_audit_batch(
    connection: &rusqlite::Connection,
    writes: &[AuditWrite],
) -> rusqlite::Result<()> {
    if writes.len() > AUDIT_BATCH {
        return Err(rusqlite::Error::InvalidParameterName(
            "audit batch exceeds its bounded writer slice".into(),
        ));
    }
    ensure_audit_schema(connection)?;
    let transaction =
        rusqlite::Transaction::new_unchecked(connection, rusqlite::TransactionBehavior::Immediate)?;
    let connection = &transaction;
    for write in writes {
        let actor_name: Option<String> = connection
            .prepare_cached("SELECT name FROM users WHERE uid=?1 LIMIT 1")?
            .query_row(params![&write.actor_uid], |row| row.get(0))
            .optional()?;

        let actor_name = actor_name.unwrap_or_else(|| write.actor_email.clone());

        connection
            .prepare_cached(
                r#"
                        INSERT INTO mx_audit_log (
                            event_uid,
                            actor_uid,
                            actor_name,
                            actor_email,
                            access_level,
                            action,
                            method,
                            path,
                            target_type,
                            target_uid,
                            status_code,
                            success,
                            user_agent,
                            created_at
                        ) VALUES (
                            ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                            ?8, ?9, ?10, ?11, ?12, ?13, ?14
                        )
                        "#,
            )?
            .execute(params![
                write.event_uid,
                write.actor_uid,
                actor_name,
                write.actor_email,
                write.access_level,
                write.action,
                write.method,
                write.path,
                write.target_type,
                write.target_uid,
                write.status_code as i64,
                if write.success { 1_i64 } else { 0_i64 },
                write.user_agent,
                write.created_at,
            ])?;
    }
    transaction.commit()
}

#[cfg(test)]
pub(crate) fn ensure_audit_schema(
    connection: &rusqlite::Connection,
) -> Result<(), rusqlite::Error> {
    if crate::db::schema::initialized(connection) {
        return Ok(());
    }
    // Audit reconstruction queries record-version history. Make the audit
    // schema independently safe on a new installation, even before anyone
    // has opened or edited a record.
    crate::api::lifecycle::ensure_record_lifecycle_schema(connection)?;
    connection.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS mx_audit_log (
            id              INTEGER PRIMARY KEY AUTOINCREMENT,
            event_uid       TEXT NOT NULL UNIQUE,
            actor_uid       TEXT NOT NULL,
            actor_name      TEXT NOT NULL,
            actor_email     TEXT NOT NULL,
            access_level    INTEGER NOT NULL,
            action          TEXT NOT NULL,
            method          TEXT NOT NULL,
            path            TEXT NOT NULL,
            target_type     TEXT,
            target_uid      TEXT,
            status_code     INTEGER NOT NULL,
            success         INTEGER NOT NULL CHECK(success IN (0, 1)),
            user_agent      TEXT,
            created_at      INTEGER NOT NULL
        );

        CREATE INDEX IF NOT EXISTS
            idx_mx_audit_created_at
        ON mx_audit_log (
            created_at DESC
        );

        CREATE INDEX IF NOT EXISTS
            idx_mx_audit_actor_uid
        ON mx_audit_log (
            actor_uid,
            created_at DESC
        );

        CREATE INDEX IF NOT EXISTS
            idx_mx_audit_action
        ON mx_audit_log (
            action,
            created_at DESC
        );

        CREATE INDEX IF NOT EXISTS
            idx_mx_audit_target
        ON mx_audit_log (
            target_type,
            target_uid,
            created_at DESC
        );

        CREATE INDEX IF NOT EXISTS idx_mx_audit_lifecycle_match
        ON mx_audit_log(actor_uid, action, target_uid, created_at);

        CREATE TRIGGER IF NOT EXISTS
            mx_audit_log_no_update
        BEFORE UPDATE ON mx_audit_log
        BEGIN
            SELECT RAISE(
                ABORT,
                'MX audit log is append-only'
            );
        END;

        CREATE TRIGGER IF NOT EXISTS
            mx_audit_log_no_delete
        BEFORE DELETE ON mx_audit_log
        BEGIN
            SELECT RAISE(
                ABORT,
                'MX audit log is append-only'
            );
        END;
        "#,
    )?;

    // Builds before the module-scoped route classifier was added still wrote
    // authoritative record versions, but omitted the corresponding audit row.
    // Reconstruct any lifecycle entry missing from the request audit. The
    // NOT EXISTS match and stable event UID make this safe to run immediately;
    // waiting several minutes made fresh work disappear from performance
    // reports when a request-level audit write had been missed.
    connection.execute(
        r#"
        INSERT OR IGNORE INTO mx_audit_log (
            event_uid, actor_uid, actor_name, actor_email, access_level,
            action, method, path, target_type, target_uid,
            status_code, success, user_agent, created_at
        )
        SELECT
            'record-version:' || version.uid,
            version.actor_uid,
            user.name,
            user.email,
            user.access_level,
            CASE version.event
                WHEN 'created' THEN 'record.create'
                WHEN 'deleted' THEN 'record.delete'
                ELSE 'record.update'
            END,
            CASE version.event
                WHEN 'created' THEN 'POST'
                WHEN 'deleted' THEN 'DELETE'
                ELSE 'PATCH'
            END,
            CASE version.event
                WHEN 'created' THEN '/mx/v1/modules/' || version.module_uid || '/records'
                ELSE '/mx/v1/modules/' || version.module_uid || '/records/' || version.record_uid
            END,
            'record',
            version.record_uid,
            200,
            1,
            'MX lifecycle audit reconstruction',
            version.created_at
        FROM mx_record_versions version
        JOIN users user ON user.uid = version.actor_uid
        WHERE version.event IN ('created','updated','deleted','restored','version_restored')
          AND NOT EXISTS (
              SELECT 1 FROM mx_audit_log known
              WHERE known.event_uid = 'record-version:' || version.uid
          )
          AND NOT EXISTS (
              SELECT 1
              FROM mx_audit_log audit
              WHERE audit.actor_uid = version.actor_uid
                AND audit.action = CASE version.event
                    WHEN 'created' THEN 'record.create'
                    WHEN 'deleted' THEN 'record.delete'
                    ELSE 'record.update'
                END
                AND audit.target_uid = version.record_uid
                AND audit.created_at BETWEEN version.created_at - 60000 AND version.created_at + 60000
          )
          AND (version.event <> 'created' OR NOT EXISTS (
              SELECT 1 FROM mx_audit_log audit
              WHERE audit.actor_uid = version.actor_uid
                AND audit.action = 'record.create'
                AND audit.target_uid IS NULL
                AND audit.created_at BETWEEN version.created_at - 60000 AND version.created_at + 60000
          ))
        "#,
        [],
    )?;

    Ok(())
}

#[cfg(test)]
/// Imports do not pass through the individual-record HTTP audit middleware.
/// Append their audit entry atomically with the record/version instead of
/// requiring a future read request to reconstruct the entire history.
pub(crate) fn record_import_creation(
    connection: &rusqlite::Connection,
    version_uid: &str,
    record_uid: &str,
    module_uid: &str,
    actor_uid: &str,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT OR IGNORE INTO mx_audit_log(event_uid,actor_uid,actor_name,actor_email,access_level,
            action,method,path,target_type,target_uid,status_code,success,user_agent,created_at)
         SELECT 'record-version:'||?1,uid,name,email,access_level,'record.create','POST',
            '/mx/v1/modules/'||?3||'/records','record',?2,201,1,'MX spreadsheet import',
            CAST(strftime('%s','now') AS INTEGER)*1000 FROM users WHERE uid=?4",
        params![version_uid, record_uid, module_uid, actor_uid],
    )?;
    Ok(())
}

pub(crate) fn classify_action(method: &Method, path: &str) -> Option<AuditClassification> {
    let segments = path.trim_matches('/').split('/').collect::<Vec<_>>();

    if path.starts_with("/mx/v1/admin/updates/") && matches!(*method, Method::POST | Method::PUT) {
        return Some(AuditClassification {
            action: if path.ends_with("/policy") {
                "update.policy.change"
            } else {
                "update.request"
            },
            target_type: Some("release"),
            target_uid: segments.get(4).map(|value| value.to_string()),
        });
    }

    if segments.get(0..3) == Some(&["mx", "v1", "drive"][..])
        && ![Method::GET, Method::HEAD].contains(method)
        && !matches!(segments.get(3), Some(&"guest") | Some(&"media"))
    {
        // Do not log public bearer URLs, preview tickets, filenames, or file bytes.
        let quota = segments.get(3..5) == Some(&["admin", "quotas"][..]);
        let action = if quota {
            "drive.quota.update"
        } else if segments.get(5) == Some(&"sharing") {
            "drive.access.update"
        } else if segments.get(5) == Some(&"links") {
            if method == Method::DELETE {
                "drive.link.revoke"
            } else {
                "drive.link.create"
            }
        } else if method == Method::DELETE {
            "drive.remove"
        } else {
            "drive.update"
        };
        return Some(AuditClassification {
            action,
            target_type: Some(if quota { "account" } else { "drive-item" }),
            target_uid: if quota {
                segments.get(5).map(|uid| uid.to_string())
            } else if segments.get(3) == Some(&"items") {
                segments.get(4).map(|uid| uid.to_string())
            } else {
                None
            },
        });
    }

    if path == "/mx/v1/admin/audit" && method == Method::GET {
        return Some(AuditClassification {
            action: "audit.view",
            target_type: None,
            target_uid: None,
        });
    }

    if path == "/mx/v1/admin/schema/order" && method == Method::PUT {
        return Some(AuditClassification {
            action: "schema.order.update",
            target_type: Some("record-structure"),
            target_uid: None,
        });
    }

    if path == "/mx/v1/admin/schema/fields" && method == Method::POST {
        return Some(AuditClassification {
            action: "schema.field.create",
            target_type: Some("record-field"),
            target_uid: None,
        });
    }

    if segments.len() == 6
        && segments[0] == "mx"
        && segments[1] == "v1"
        && segments[2] == "admin"
        && segments[3] == "schema"
        && segments[4] == "fields"
        && method == Method::PUT
    {
        return Some(AuditClassification {
            action: "schema.field.update",
            target_type: Some("record-field"),
            target_uid: segments.get(5).map(|value| value.to_string()),
        });
    }

    if path == "/mx/v1/admin/attachment-fields" && method == Method::POST {
        return Some(AuditClassification {
            action: "attachment-field.create",
            target_type: Some("attachment-field"),
            target_uid: None,
        });
    }

    if segments.len() == 5
        && segments[0] == "mx"
        && segments[1] == "v1"
        && segments[2] == "admin"
        && segments[3] == "attachment-fields"
        && method == Method::PUT
    {
        return Some(AuditClassification {
            action: "attachment-field.update",
            target_type: Some("attachment-field"),
            target_uid: segments.get(4).map(|value| value.to_string()),
        });
    }

    if path == "/mx/v1/admin/deployment-config" && method == Method::PUT {
        return Some(AuditClassification {
            action: "deployment.config.update",
            target_type: Some("deployment-config"),
            target_uid: None,
        });
    }

    if path == "/mx/v1/admin/dashboard-config" && method == Method::PUT {
        return Some(AuditClassification {
            action: "dashboard.config.update",
            target_type: Some("dashboard-config"),
            target_uid: None,
        });
    }

    if segments.len() == 6
        && segments[0] == "mx"
        && segments[1] == "v1"
        && segments[2] == "admin"
        && segments[3] == "accounts"
        && segments[5] == "modules"
        && method == Method::PUT
    {
        return Some(AuditClassification {
            action: "account.module-access.update",
            target_type: Some("account"),
            target_uid: segments.get(4).map(|value| value.to_string()),
        });
    }

    if path == "/mx/v1/reports/export.csv" && method == Method::GET {
        return Some(AuditClassification {
            action: "report.export",
            target_type: Some("report"),
            target_uid: None,
        });
    }

    if path == "/mx/v1/admin/storage-layout" && method == Method::PUT {
        return Some(AuditClassification {
            action: "storage.layout.update",
            target_type: Some("n1-storage-layout"),
            target_uid: None,
        });
    }

    if segments.len() == 5
        && segments[0] == "mx"
        && segments[1] == "v1"
        && segments[2] == "admin"
        && segments[3] == "modules"
        && method == Method::DELETE
    {
        return Some(AuditClassification {
            action: "module.delete",
            target_type: Some("module"),
            target_uid: segments.get(4).map(|value| value.to_string()),
        });
    }

    if segments.len() == 6
        && segments[0] == "mx"
        && segments[1] == "v1"
        && segments[2] == "admin"
        && segments[3] == "modules"
        && segments[5] == "storage-layout"
        && method == Method::PUT
    {
        return Some(AuditClassification {
            action: "storage.layout.update",
            target_type: Some("module-storage-layout"),
            target_uid: segments.get(4).map(|value| value.to_string()),
        });
    }

    if path == "/mx/v1/admin/backups" && method == Method::POST {
        return Some(AuditClassification {
            action: "backup.create",
            target_type: Some("database-backup"),
            target_uid: None,
        });
    }

    if segments.len() == 6
        && segments[0] == "mx"
        && segments[1] == "v1"
        && segments[2] == "admin"
        && segments[3] == "backups"
    {
        let backup_uid = segments.get(4).map(|value| value.to_string());

        if segments[5] == "verify" && method == Method::POST {
            return Some(AuditClassification {
                action: "backup.verify",
                target_type: Some("database-backup"),
                target_uid: backup_uid,
            });
        }

        if segments[5] == "download" && method == Method::GET {
            return Some(AuditClassification {
                action: "backup.download",
                target_type: Some("database-backup"),
                target_uid: backup_uid,
            });
        }
    }

    if path == "/mx/v1/db/query" && method == Method::POST {
        return Some(AuditClassification {
            action: "database.query",
            target_type: Some("database"),
            target_uid: None,
        });
    }

    if path == "/mx/v1/auth/get" && method == Method::POST {
        return Some(AuditClassification {
            action: "account.list",
            target_type: Some("account"),
            target_uid: None,
        });
    }

    if path == "/mx/v1/auth/modify" && method == Method::PATCH {
        return Some(AuditClassification {
            action: "account.modify",
            target_type: Some("account"),
            target_uid: None,
        });
    }

    if path == "/mx/v1/auth/delete" && method == Method::DELETE {
        return Some(AuditClassification {
            action: "account.delete",
            target_type: Some("account"),
            target_uid: None,
        });
    }

    if path == "/mx/v1/account/profile" && method == Method::PATCH {
        return Some(AuditClassification {
            action: "account.self.profile",
            target_type: Some("account"),
            target_uid: None,
        });
    }

    if path == "/mx/v1/account/password" && method == Method::POST {
        return Some(AuditClassification {
            action: "account.self.password",
            target_type: Some("account"),
            target_uid: None,
        });
    }

    if path.starts_with("/mx/v1/account/totp") {
        return Some(AuditClassification {
            action: if method == Method::DELETE {
                "account.self.2fa.disable"
            } else {
                "account.self.2fa.enroll"
            },
            target_type: Some("account"),
            target_uid: None,
        });
    }

    if path == "/mx/v1/account/recovery-codes/regenerate" && method == Method::POST {
        return Some(AuditClassification {
            action: "account.self.recovery-codes.regenerate",
            target_type: Some("account"),
            target_uid: None,
        });
    }

    if segments.len() == 6
        && segments[0] == "mx"
        && segments[1] == "v1"
        && segments[2] == "admin"
        && segments[3] == "accounts"
        && method == Method::POST
    {
        let action = match segments[5] {
            "password-reset" => "account.admin.password-reset",
            "security-reset" => "account.admin.security-reset",
            _ => return None,
        };
        return Some(AuditClassification {
            action,
            target_type: Some("account"),
            target_uid: Some(segments[4].to_string()),
        });
    }

    if path == "/mx/v1/user/create" && method == Method::POST {
        return Some(AuditClassification {
            action: "account.create",
            target_type: Some("account"),
            target_uid: None,
        });
    }

    if path == "/mx/v1/user/modify" && method == Method::PATCH {
        return Some(AuditClassification {
            action: "account.self.modify",
            target_type: Some("account"),
            target_uid: None,
        });
    }

    if path == "/mx/v1/user/delete" && method == Method::DELETE {
        return Some(AuditClassification {
            action: "account.self.delete",
            target_type: Some("account"),
            target_uid: None,
        });
    }

    // Custom modules use a module-scoped record route. These writes must be
    // classified exactly like the legacy/default-module record routes or the
    // user-performance report silently drops the activity.
    if segments.len() >= 5
        && segments[0] == "mx"
        && segments[1] == "v1"
        && segments[2] == "modules"
        && segments[4] == "records"
    {
        if segments.len() == 5 && method == Method::POST {
            return Some(AuditClassification {
                action: "record.create",
                target_type: Some("record"),
                target_uid: None,
            });
        }

        if segments.len() == 6 {
            let record_uid = Some(segments[5].to_string());
            if method == Method::PUT || method == Method::PATCH {
                return Some(AuditClassification {
                    action: "record.update",
                    target_type: Some("record"),
                    target_uid: record_uid,
                });
            }
            if method == Method::DELETE {
                return Some(AuditClassification {
                    action: "record.delete",
                    target_type: Some("record"),
                    target_uid: record_uid,
                });
            }
        }

        return None;
    }

    if segments.len() < 3 || segments[0] != "mx" || segments[1] != "v1" || segments[2] != "records"
    {
        return None;
    }

    if segments.len() == 3 {
        if method == Method::POST {
            return Some(AuditClassification {
                action: "record.create",
                target_type: Some("record"),
                target_uid: None,
            });
        }

        return None;
    }

    let record_uid = segments.get(3).map(|value| value.to_string());

    if segments.len() == 4 {
        if method == Method::PUT || method == Method::PATCH {
            return Some(AuditClassification {
                action: "record.update",
                target_type: Some("record"),
                target_uid: record_uid,
            });
        }

        if method == Method::DELETE {
            return Some(AuditClassification {
                action: "record.delete",
                target_type: Some("record"),
                target_uid: record_uid,
            });
        }

        return None;
    }

    if segments.get(4) != Some(&"attachments") {
        return None;
    }

    if segments.len() == 5 && method == Method::POST {
        return Some(AuditClassification {
            action: "attachment.upload",
            target_type: Some("record"),
            target_uid: record_uid,
        });
    }

    // File Attachment field upload:
    // /mx/v1/records/{record}/attachments/fields/{field}
    if segments.len() == 7 && segments.get(5) == Some(&"fields") && method == Method::POST {
        return Some(AuditClassification {
            action: "attachment.upload",
            target_type: Some("record"),
            target_uid: record_uid,
        });
    }

    let attachment_uid = segments.get(5).map(|value| value.to_string());

    if segments.len() == 6 && method == Method::DELETE {
        return Some(AuditClassification {
            action: "attachment.delete",
            target_type: Some("attachment"),
            target_uid: attachment_uid,
        });
    }

    if segments.len() == 7 && method == Method::GET {
        return match segments[6] {
            "preview" => Some(AuditClassification {
                action: "attachment.preview",
                target_type: Some("attachment"),
                target_uid: attachment_uid,
            }),

            "download" => Some(AuditClassification {
                action: "attachment.download",
                target_type: Some("attachment"),
                target_uid: attachment_uid,
            }),

            _ => None,
        };
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audit_write(index: usize) -> AuditWrite {
        AuditWrite {
            event_uid: format!("event-{index}"),
            actor_uid: "actor".into(),
            actor_email: "actor@test".into(),
            access_level: 0,
            action: "record.create".into(),
            method: "POST".into(),
            path: "/mx/v1/modules/test/records".into(),
            target_type: Some("record".into()),
            target_uid: Some(format!("record-{index}")),
            status_code: 201,
            success: true,
            user_agent: None,
            created_at: index as i64,
        }
    }

    #[test]
    fn bounded_audit_batch_commits_all_rows_or_none() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE users(uid TEXT PRIMARY KEY,name TEXT NOT NULL,email TEXT NOT NULL,access_level INTEGER NOT NULL); INSERT INTO users VALUES('actor','Actor','actor@test',0);").unwrap();
        crate::db::schema::initialize(&c).unwrap();
        let mut bad = vec![audit_write(0), audit_write(0)];
        assert!(write_audit_batch(&c, &bad).is_err());
        assert_eq!(
            c.query_row("SELECT count(*) FROM mx_audit_log", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        bad[1] = audit_write(1);
        write_audit_batch(&c, &bad).unwrap();
        assert_eq!(c.query_row("SELECT count(*) FROM mx_audit_log WHERE actor_name='Actor' AND success=1 AND status_code=201",[],|r|r.get::<_,i64>(0)).unwrap(),2);
        assert!(write_audit_batch(&c, &(2..35).map(audit_write).collect::<Vec<_>>()).is_err());
        assert_eq!(
            c.query_row("SELECT count(*) FROM mx_audit_log", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            2
        );
    }

    #[test]
    fn classifies_custom_module_record_writes() {
        let created = classify_action(&Method::POST, "/mx/v1/modules/inventory/records")
            .expect("module record creation must be audited");
        assert_eq!(created.action, "record.create");
        assert_eq!(created.target_uid, None);

        let updated = classify_action(&Method::PATCH, "/mx/v1/modules/inventory/records/record-42")
            .expect("module record update must be audited");
        assert_eq!(updated.action, "record.update");
        assert_eq!(updated.target_uid.as_deref(), Some("record-42"));

        let deleted = classify_action(
            &Method::DELETE,
            "/mx/v1/modules/inventory/records/record-42",
        )
        .expect("module record deletion must be audited");
        assert_eq!(deleted.action, "record.delete");
        assert_eq!(deleted.target_uid.as_deref(), Some("record-42"));
    }

    #[test]
    fn does_not_classify_module_record_reads_as_activity() {
        assert!(
            classify_action(&Method::GET, "/mx/v1/modules/inventory/records/record-42").is_none()
        );
    }

    #[test]
    fn classifies_account_module_access_changes() {
        let event = classify_action(&Method::PUT, "/mx/v1/admin/accounts/user-42/modules")
            .expect("module access changes must be audited");
        assert_eq!(event.action, "account.module-access.update");
        assert_eq!(event.target_uid.as_deref(), Some("user-42"));
    }
}
