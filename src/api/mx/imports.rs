//! SQLite import compatibility for the original workspace schema and its regression tests.
use super::records;
use crate::api::modules::module_can_for_user_initialized;
use crate::{
    api::{modules::ensure_module_schema, operations::ClientOperation},
    middleware::auth::Claims,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use serde_json::json;
use std::collections::BTreeMap;
use uuid::Uuid;

fn invalid(s: impl Into<String>) -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName(s.into())
}
fn decode<T: serde::de::DeserializeOwned>(s: &str) -> rusqlite::Result<T> {
    serde_json::from_str(s).map_err(|_| invalid("Stored import data is unreadable."))
}
pub(crate) fn ensure(c: &Connection) -> rusqlite::Result<()> {
    if crate::db::schema::initialized(c) {
        return Ok(());
    }
    c.execute_batch("CREATE TABLE IF NOT EXISTS mx_import_jobs (
        uid TEXT PRIMARY KEY,
        module_uid TEXT NOT NULL REFERENCES mx_modules(uid) ON DELETE CASCADE,
        actor_uid TEXT NOT NULL REFERENCES users(uid) ON DELETE CASCADE,
        filename TEXT NOT NULL, fingerprint TEXT NOT NULL, sheets_json TEXT NOT NULL,
        config_json TEXT NOT NULL DEFAULT '{}', state TEXT NOT NULL DEFAULT 'draft',
        created_at INTEGER NOT NULL DEFAULT(unixepoch()));
        CREATE INDEX IF NOT EXISTS mx_import_owner ON mx_import_jobs(module_uid,actor_uid,created_at);
        CREATE TABLE IF NOT EXISTS mx_import_rows (
        job_uid TEXT NOT NULL REFERENCES mx_import_jobs(uid) ON DELETE CASCADE,
        sheet INTEGER NOT NULL, source_row INTEGER NOT NULL, cells_json TEXT NOT NULL,
        state TEXT NOT NULL DEFAULT 'source', values_json TEXT NOT NULL DEFAULT '{}',
        errors_json TEXT NOT NULL DEFAULT '[]', operation_uid TEXT NOT NULL, record_uid TEXT,
        PRIMARY KEY(job_uid,sheet,source_row));
        CREATE INDEX IF NOT EXISTS mx_import_progress ON mx_import_rows(job_uid,state,sheet,source_row);")
}
fn access(c: &Connection, claims: &Claims, module: &str) -> rusqlite::Result<()> {
    ensure_module_schema(c)?;
    if !claims.can_write_records()
        || !module_can_for_user_initialized(c, module, &claims.uid, claims.access_level, "create")?
    {
        return Err(invalid(
            "IMPORT_FORBIDDEN:You need permission to view and create records in this module.",
        ));
    }
    Ok(())
}
fn own(c: &Connection, claims: &Claims, module: &str, uid: &str) -> rusqlite::Result<()> {
    access(c, claims, module)?;
    ensure(c)?;
    let exists: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM mx_import_jobs WHERE uid=?1 AND module_uid=?2 AND actor_uid=?3)",params![uid,module,claims.uid],|r|r.get(0))?;
    if !exists {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}
fn job(c: &Connection, uid: &str) -> rusqlite::Result<Value> {
    let mut result = c.query_row("SELECT uid,filename,state,sheets_json,config_json,created_at FROM mx_import_jobs WHERE uid=?1",[uid],|r|Ok(json!({"uid":r.get::<_,String>(0)?,"filename":r.get::<_,String>(1)?,"state":r.get::<_,String>(2)?,"sheets":decode::<Value>(&r.get::<_,String>(3)?)?,"config":decode::<Value>(&r.get::<_,String>(4)?)?,"created_at":r.get::<_,i64>(5)?})))?;
    let mut counts = BTreeMap::new();
    let mut s =
        c.prepare("SELECT state,count(*) FROM mx_import_rows WHERE job_uid=?1 GROUP BY state")?;
    for r in s.query_map([uid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
        let (k, v) = r?;
        counts.insert(k, v);
    }
    let pending = counts.get("pending").copied().unwrap_or(0);
    let imported = counts.get("imported").copied().unwrap_or(0);
    let failed = counts.get("failed").copied().unwrap_or(0);
    result["total"] = json!(pending + imported + failed);
    result["processed"] = json!(imported + failed);
    result["imported"] = json!(imported);
    result["failed"] = json!(failed);
    result["pending"] = json!(pending);
    Ok(result)
}

fn job_with_validation(c: &Connection, uid: &str) -> rusqlite::Result<Value> {
    let mut result = job(c, uid)?;
    let (ready, invalid): (i64, i64) = c.query_row(
        "SELECT coalesce(sum(state='pending' AND errors_json='[]'),0),
                coalesce(sum(state IN ('pending','failed') AND errors_json<>'[]'),0)
         FROM mx_import_rows WHERE job_uid=?1",
        [uid],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut statement = c.prepare(
        "SELECT json_extract(e.value,'$.field'), json_extract(e.value,'$.message'),
                count(DISTINCT printf('%d:%d',r.sheet,r.source_row)) AS affected
         FROM mx_import_rows r, json_each(r.errors_json) e
         WHERE r.job_uid=?1 AND r.state IN ('pending','failed')
         GROUP BY 1,2 ORDER BY affected DESC,1,2 LIMIT 8",
    )?;
    let issues = statement
        .query_map([uid], |r| {
            Ok(json!({"field":r.get::<_,String>(0)?,"message":r.get::<_,String>(1)?,"rows":r.get::<_,i64>(2)?}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    result["validation"] = json!({"ready":ready,"invalid":invalid,"issues":issues});
    Ok(result)
}
pub(super) struct Commit {
    pub job: String,
    pub sheet: u32,
    pub row: u32,
    pub auth_version: i64,
}
fn current_actor(c: &Connection, actor: &str, version: i64) -> rusqlite::Result<i64> {
    let current: Option<(i64, i64)> = c
        .query_row(
            "SELECT access_level,auth_version FROM users WHERE uid=?1",
            [actor],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match current {
        Some((level, v))
            if v == version
                && matches!(
                    level,
                    crate::middleware::auth::ACCESS_ADMINISTRATOR
                        | crate::middleware::auth::ACCESS_MANAGER
                        | crate::middleware::auth::ACCESS_EDITOR
                ) =>
        {
            Ok(level)
        }
        _ => Err(invalid(
            "IMPORT_FORBIDDEN:This account or session no longer has record creation authority. Sign in again and check permissions before resuming.",
        )),
    }
}
pub(super) fn admit(
    c: &Connection,
    ctx: &Commit,
    module: &str,
    actor: &str,
    values: &BTreeMap<String, Value>,
) -> rusqlite::Result<()> {
    let level = current_actor(c, actor, ctx.auth_version)?;
    if !module_can_for_user_initialized(c, module, actor, level, "create")? {
        return Err(invalid(
            "IMPORT_FORBIDDEN:Record creation permission was revoked.",
        ));
    }
    let stored:Option<String>=c.query_row("SELECT r.values_json FROM mx_import_rows r JOIN mx_import_jobs j ON j.uid=r.job_uid WHERE r.job_uid=?1 AND r.sheet=?2 AND r.source_row=?3 AND r.state='pending' AND j.module_uid=?4 AND j.actor_uid=?5",params![ctx.job,ctx.sheet,ctx.row,module,actor],|r|r.get(0)).optional()?;
    if stored.is_none_or(|s| decode::<BTreeMap<String, Value>>(&s).ok().as_ref() != Some(values)) {
        return Err(invalid(
            "IMPORT_CHANGED:This row was already processed or its submitted values changed. Refresh import progress.",
        ));
    }
    Ok(())
}
pub(super) fn complete(c: &Connection, ctx: &Commit, record: &str) -> rusqlite::Result<()> {
    let changed=c.execute("UPDATE mx_import_rows SET state='imported',record_uid=?1,errors_json='[]' WHERE job_uid=?2 AND sheet=?3 AND source_row=?4 AND state='pending'",params![record,ctx.job,ctx.sheet,ctx.row])?;
    if changed != 1 {
        return Err(invalid(
            "IMPORT_CHANGED:The pending import row disappeared before commit.",
        ));
    }
    Ok(())
}
fn run_on_connection(
    c: &Connection,
    claims: &Claims,
    module: &str,
    uid: &str,
    only: Option<(u32, u32)>,
) -> rusqlite::Result<Value> {
    records::ensure_create_schema(c)?;
    ensure(c)?;
    let transaction =
        rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
    let c = &transaction;
    let pending = {
        own(c, claims, module, uid)?;
        let state: String = c.query_row(
            "SELECT state FROM mx_import_jobs WHERE uid=?1",
            [uid],
            |r| r.get(0),
        )?;
        if state == "draft" {
            return Err(invalid(
                "Map the columns and preview before starting this import.",
            ));
        }
        let mut s=c.prepare("SELECT sheet,source_row,values_json,errors_json,operation_uid FROM mx_import_rows WHERE job_uid=?1 AND state='pending' AND (?2 IS NULL OR (sheet=?2 AND source_row=?3)) ORDER BY sheet,source_row LIMIT 20")?;
        s.query_map(params![uid, only.map(|p| p.0), only.map(|p| p.1)], |r| {
            Ok((
                r.get::<_, u32>(0)?,
                r.get::<_, u32>(1)?,
                decode::<BTreeMap<String, Value>>(&r.get::<_, String>(2)?)?,
                decode::<Vec<Value>>(&r.get::<_, String>(3)?)?,
                r.get::<_, String>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()
    }?;
    let started = std::time::Instant::now();
    for (index, (sheet, row, values, mut errors, operation)) in pending.into_iter().enumerate() {
        // One bounded writer turn and durable commit, not multiple FIFO waits
        // and fsyncs per row. Count execution time AFTER admission. Savepoints
        // isolate invalid rows; infrastructure failures roll back this batch.
        if index > 0 && started.elapsed() >= std::time::Duration::from_secs(1) {
            break;
        }
        if errors.is_empty() {
            let operation =
                ClientOperation::parse(Some(operation), &json!(values)).map_err(invalid)?;
            c.execute_batch("SAVEPOINT mx_import_row")?;
            match records::create_record_in_transaction(
                &transaction,
                module.into(),
                values,
                claims.uid.clone(),
                operation,
                Some(Commit {
                    job: uid.into(),
                    sheet,
                    row,
                    auth_version: claims.auth_version,
                }),
            ) {
                Ok(_) => {
                    c.execute_batch("RELEASE mx_import_row")?;
                    continue;
                }
                Err(error) => {
                    if c.is_autocommit() {
                        return Err(error);
                    }
                    c.execute_batch("ROLLBACK TO mx_import_row; RELEASE mx_import_row")?;
                    match error {
                        rusqlite::Error::InvalidParameterName(s) if s.starts_with("IMPORT_FORBIDDEN:")||s.starts_with("IMPORT_CHANGED:")=>return Err(invalid(s)),
                        rusqlite::Error::InvalidParameterName(s)=>errors.push(json!({"field":"Record validation","message":s})),
                        rusqlite::Error::SqliteFailure(e,_) if matches!(e.extended_code,rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE|rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY|rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY)=>errors.push(json!({"field":"Unique field / relationship","message":"This row conflicts with an existing unique value, control number or linked record. Inspect its fields and correct it; no partial record was created."})),
                        error=>return Err(error), // infrastructure failures pause, never skip data
                    }
                }
            }
        }
        c.execute("UPDATE mx_import_rows SET state='failed',errors_json=?1 WHERE job_uid=?2 AND sheet=?3 AND source_row=?4 AND state='pending'",params![json!(errors).to_string(),uid,sheet,row])?;
    }
    let j = job(c, uid)?;
    c.execute(
        "UPDATE mx_import_jobs SET state=?1 WHERE uid=?2",
        params![
            if j["pending"] == 0 {
                "completed"
            } else {
                "paused"
            },
            uid
        ],
    )?;
    let result = job(c, uid)?;
    transaction.commit()?;
    Ok(result)
}
mod tests {
    use super::*;

    fn batch_fixture() -> (Connection, Claims) {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys=ON;CREATE TABLE users(uid TEXT PRIMARY KEY,name TEXT NOT NULL,email TEXT NOT NULL,access_level INTEGER NOT NULL,auth_version INTEGER NOT NULL);INSERT INTO users VALUES('actor','Actor','actor@test',0,1);").unwrap();
        crate::db::schema::initialize(&c).unwrap();
        c.execute_batch("INSERT INTO mx_modules(uid,slug,name,singular_name,created_at,updated_at) VALUES('batch','batch','Batch','Row',0,0);
            INSERT INTO mx_module_permissions(module_uid,access_level,can_read,can_create) VALUES('batch',0,1,1);
            INSERT INTO mx_fields(uid,module_uid,field_key,module_key,label,field_type,unique_value,required) VALUES('batch-name','batch','batch-name','name','Name','text',1,1);
            INSERT INTO mx_import_jobs(uid,module_uid,actor_uid,filename,fingerprint,sheets_json,state) VALUES('job','batch','actor','source','hash','[]','paused');").unwrap();
        for (row, name) in [(2, "One"), (3, "One"), (4, "Two")] {
            c.execute("INSERT INTO mx_import_rows(job_uid,sheet,source_row,cells_json,values_json,operation_uid,state) VALUES('job',0,?1,'{}',?2,?3,'pending')",params![row,json!({"name":name}).to_string(),Uuid::new_v4().to_string()]).unwrap();
        }
        let claims = Claims {
            uid: "actor".into(),
            email: "actor@test".into(),
            access_level: 0,
            auth_version: 1,
            token_kind: "access".into(),
            exp: usize::MAX,
        };
        (c, claims)
    }

    #[test]
    fn import_batch_savepoints_isolate_invalid_rows_and_commit_progress_once() {
        let (c, claims) = batch_fixture();
        let result = run_on_connection(&c, &claims, "batch", "job", None).unwrap();
        assert_eq!(result["imported"], 2);
        assert_eq!(result["failed"], 1);
        assert_eq!(result["pending"], 0);
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM mx_records WHERE module_uid='batch'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            2
        );
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM mx_record_versions WHERE module_uid='batch'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            2
        );
        assert_eq!(c.query_row("SELECT count(*) FROM mx_import_rows WHERE state='imported' AND record_uid IS NOT NULL",[],|r|r.get::<_,i64>(0)).unwrap(),2);
        assert!(
            c.query_row(
                "SELECT errors_json FROM mx_import_rows WHERE source_row=3",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap()
            .contains("Name must be unique")
        );
        let again = run_on_connection(&c, &claims, "batch", "job", None).unwrap();
        assert_eq!(again["imported"], 2);
    }

    #[test]
    fn infrastructure_failure_rolls_back_every_unacknowledged_import_row() {
        let (c, claims) = batch_fixture();
        c.execute_batch("CREATE TRIGGER fail_batch_storage BEFORE INSERT ON mx_records WHEN (SELECT count(*) FROM mx_records WHERE module_uid='batch')>0 BEGIN SELECT RAISE(ABORT,'injected storage failure'); END;").unwrap();
        assert!(run_on_connection(&c, &claims, "batch", "job", None).is_err());
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM mx_records WHERE module_uid='batch'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM mx_import_rows WHERE state='pending'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            3
        );
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM mx_record_versions WHERE module_uid='batch'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM mx_audit_log WHERE action='record.create'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        c.execute_batch("DROP TRIGGER fail_batch_storage;").unwrap();
        assert_eq!(
            run_on_connection(&c, &claims, "batch", "job", None).unwrap()["imported"],
            2
        );
    }
    #[test]
    fn preview_counts_rows_and_groups_blockers_without_changing_progress() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE users(uid TEXT PRIMARY KEY);CREATE TABLE mx_modules(uid TEXT PRIMARY KEY);INSERT INTO users VALUES('actor');INSERT INTO mx_modules VALUES('module');").unwrap();
        ensure(&c).unwrap();
        c.execute("INSERT INTO mx_import_jobs(uid,module_uid,actor_uid,filename,fingerprint,sheets_json) VALUES('job','module','actor','file','hash','[]')",[]).unwrap();
        let issue = json!({"field":"Record validation","message":"Department is required."});
        let other = json!({"field":"Control number","message":"Use an integer."});
        for (sheet, row, state, errors) in [
            (0, 2, "pending", json!([issue, issue])),
            (1, 2, "failed", json!([issue])),
            (0, 3, "pending", json!([other])),
            (0, 4, "pending", json!([])),
            (0, 5, "imported", json!([])),
            (0, 6, "excluded", json!([issue])),
        ] {
            c.execute("INSERT INTO mx_import_rows(job_uid,sheet,source_row,cells_json,operation_uid,state,errors_json) VALUES('job',?1,?2,'{}','op',?3,?4)",params![sheet,row,state,errors.to_string()]).unwrap();
        }
        let preview = job_with_validation(&c, "job").unwrap();
        assert_eq!(preview["validation"]["ready"], 1);
        assert_eq!(preview["validation"]["invalid"], 3);
        assert_eq!(preview["validation"]["issues"][0]["rows"], 2);
        assert_eq!(preview["validation"]["issues"][1]["rows"], 1);
        assert_eq!(preview["imported"], 1);
        assert_eq!(preview["failed"], 1);
        assert_eq!(preview["pending"], 3);
        assert_eq!(job(&c, "job").unwrap()["total"], 5);
        c.execute("DELETE FROM mx_import_rows", []).unwrap();
        let empty = job_with_validation(&c, "job").unwrap();
        assert_eq!(
            empty["validation"],
            json!({"ready":0,"invalid":0,"issues":[]})
        );
    }
    #[test]
    fn deleted_module_or_account_does_not_leave_private_source_logs() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys=ON;CREATE TABLE users(uid TEXT PRIMARY KEY);CREATE TABLE mx_modules(uid TEXT PRIMARY KEY);INSERT INTO users VALUES('actor');INSERT INTO mx_modules VALUES('module');").unwrap();
        ensure(&c).unwrap();
        let add = || {
            c.execute("INSERT INTO mx_import_jobs(uid,module_uid,actor_uid,filename,fingerprint,sheets_json) VALUES('job','module','actor','file','hash','[]')",[]).unwrap();
            c.execute("INSERT INTO mx_import_rows(job_uid,sheet,source_row,cells_json,operation_uid) VALUES('job',0,2,'{}','op')",[]).unwrap();
        };
        add();
        c.execute("DELETE FROM mx_modules", []).unwrap();
        assert_eq!(
            c.query_row("SELECT count(*) FROM mx_import_rows", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        c.execute("INSERT INTO mx_modules VALUES('module')", [])
            .unwrap();
        add();
        c.execute("DELETE FROM users", []).unwrap();
        assert_eq!(
            c.query_row("SELECT count(*) FROM mx_import_jobs", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn authority_is_rechecked_inside_each_commit() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE users(uid TEXT,access_level INTEGER,auth_version INTEGER);INSERT INTO users VALUES('editor',2,7);").unwrap();
        assert_eq!(current_actor(&c, "editor", 7).unwrap(), 2);
        c.execute("UPDATE users SET access_level=3", []).unwrap();
        assert!(current_actor(&c, "editor", 7).is_err());
        c.execute("UPDATE users SET access_level=2,auth_version=8", [])
            .unwrap();
        assert!(current_actor(&c, "editor", 7).is_err());
        assert_eq!(current_actor(&c, "editor", 8).unwrap(), 2);
        c.execute("DELETE FROM users", []).unwrap();
        assert!(current_actor(&c, "editor", 8).is_err());
    }
    #[test]
    fn success_marker_rolls_back_with_record_write() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE users(uid TEXT PRIMARY KEY);CREATE TABLE mx_modules(uid TEXT PRIMARY KEY);INSERT INTO users VALUES('actor');INSERT INTO mx_modules VALUES('module');").unwrap();
        ensure(&c).unwrap();
        c.execute("INSERT INTO mx_import_jobs(uid,module_uid,actor_uid,filename,fingerprint,sheets_json) VALUES('job','module','actor','file','hash','[]')",[]).unwrap();
        c.execute("INSERT INTO mx_import_rows(job_uid,sheet,source_row,cells_json,operation_uid,state) VALUES('job',0,2,'{}','operation','pending')",[]).unwrap();
        let ctx = Commit {
            job: "job".into(),
            sheet: 0,
            row: 2,
            auth_version: 1,
        };
        {
            let tx = c.unchecked_transaction().unwrap();
            complete(&tx, &ctx, "record").unwrap();
        }
        let state: String = c
            .query_row("SELECT state FROM mx_import_rows", [], |r| r.get(0))
            .unwrap();
        assert_eq!(state, "pending");
        {
            let tx = c.unchecked_transaction().unwrap();
            complete(&tx, &ctx, "record").unwrap();
            tx.commit().unwrap();
        }
        let record: String = c
            .query_row("SELECT record_uid FROM mx_import_rows", [], |r| r.get(0))
            .unwrap();
        assert_eq!(record, "record");
        assert!(complete(&c, &ctx, "other").is_err());
    }
}
