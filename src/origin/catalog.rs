//! LINK identities and durable lifecycle intent belong to Origin's SQLite DB.
//! No pool-root access, implicit legacy import, or inference of keys from shards.
//! Mutation callers must enter the application's FIFO SQLite writer admission.
//! These synchronous transactions never own native/network I/O or await points.
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

fn invalid(message: &str) -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName(format!("ORIGIN_STORAGE:{message}"))
}
fn transaction(c: &Connection) -> rusqlite::Result<Transaction<'_>> {
    Transaction::new_unchecked(c, TransactionBehavior::Immediate)
}
fn unsigned(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<u64> {
    let value: i64 = row.get(index)?;
    u64::try_from(value).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Integer,
            Box::new(error),
        )
    })
}

/// Only a new empty DB or an already identified Origin DB can acquire this schema.
/// Legacy import must be a separately verified operator workflow.
pub(crate) fn initialize(c: &Connection) -> rusqlite::Result<()> {
    let tx = transaction(c)?;
    let marker: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='mx_origin_identity')", [], |r| r.get(0))?;
    if marker {
        let product: String = tx.query_row(
            "SELECT product FROM mx_origin_identity WHERE singleton=1",
            [],
            |r| r.get(0),
        )?;
        if product != super::PRODUCT {
            return Err(invalid("database belongs to a different product"));
        }
    } else {
        let populated: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%')", [], |r| r.get(0))?;
        if populated {
            return Err(invalid(
                "existing database has no Origin identity; automatic MX conversion is forbidden",
            ));
        }
    }
    tx.execute_batch("CREATE TABLE IF NOT EXISTS mx_origin_identity(
      singleton INTEGER PRIMARY KEY CHECK(singleton=1), product TEXT NOT NULL, schema_version INTEGER NOT NULL);
      INSERT OR IGNORE INTO mx_origin_identity VALUES(1,'litiaina-mx-origin',1);
      CREATE TABLE IF NOT EXISTS mx_origin_objects(
        uid TEXT PRIMARY KEY, operation_uid TEXT NOT NULL UNIQUE, logical_key TEXT NOT NULL UNIQUE,
        total_bytes INTEGER NOT NULL CHECK(total_bytes>=0), content_type TEXT NOT NULL,
        link_key TEXT UNIQUE, part_bytes INTEGER, revision INTEGER NOT NULL DEFAULT 1,
        state TEXT NOT NULL DEFAULT 'reserved' CHECK(state IN ('reserved','allocated','ready','retiring','purged')),
        CHECK((state='reserved' AND link_key IS NULL AND part_bytes IS NULL) OR
              (state<>'reserved' AND link_key IS NOT NULL AND part_bytes>0)));
      CREATE TABLE IF NOT EXISTS mx_origin_references(
        owner_kind TEXT NOT NULL, owner_uid TEXT NOT NULL, object_uid TEXT NOT NULL REFERENCES mx_origin_objects(uid),
        PRIMARY KEY(owner_kind,owner_uid,object_uid));
      CREATE INDEX IF NOT EXISTS mx_origin_reference_object ON mx_origin_references(object_uid);
      CREATE TABLE IF NOT EXISTS mx_origin_part_receipts(
        object_uid TEXT NOT NULL REFERENCES mx_origin_objects(uid), part_index INTEGER NOT NULL CHECK(part_index>=0),
        sha256 TEXT NOT NULL CHECK(length(sha256)=64), PRIMARY KEY(object_uid,part_index));
      CREATE TABLE IF NOT EXISTS mx_origin_purge_jobs(
        object_uid TEXT PRIMARY KEY REFERENCES mx_origin_objects(uid), link_key TEXT NOT NULL UNIQUE,
        attempts INTEGER NOT NULL DEFAULT 0, next_attempt_at INTEGER NOT NULL DEFAULT 0);
      CREATE TRIGGER IF NOT EXISTS mx_origin_reference_guard BEFORE INSERT ON mx_origin_references
      WHEN NOT EXISTS(SELECT 1 FROM mx_origin_objects WHERE uid=NEW.object_uid AND state='ready')
      BEGIN SELECT RAISE(ABORT,'Origin object is not ready or has entered retirement'); END;
      CREATE TRIGGER IF NOT EXISTS mx_origin_reference_update_guard BEFORE UPDATE ON mx_origin_references
      BEGIN SELECT RAISE(ABORT,'Origin references must be explicitly removed and added'); END;")?;
    tx.commit()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Object {
    pub uid: String,
    pub logical_key: String,
    pub size: u64,
    pub link_key: Option<String>,
    pub part_bytes: Option<u64>,
    pub revision: i64,
    pub state: String,
}
pub(crate) fn get(c: &Connection, uid: &str) -> rusqlite::Result<Object> {
    c.query_row("SELECT uid,logical_key,total_bytes,link_key,part_bytes,revision,state FROM mx_origin_objects WHERE uid=?1",[uid],|r|Ok(Object {
        uid:r.get(0)?,logical_key:r.get(1)?,size:unsigned(r,2)?,link_key:r.get(3)?,part_bytes:r.get::<_,Option<i64>>(4)?.map(|n|u64::try_from(n).map_err(|error|rusqlite::Error::FromSqlConversionFailure(4,rusqlite::types::Type::Integer,Box::new(error)))).transpose()?,revision:r.get(5)?,state:r.get(6)?
    }))
}
pub(crate) fn reserve(
    c: &Connection,
    operation: &str,
    logical_key: &str,
    size: u64,
    mime: &str,
) -> rusqlite::Result<Object> {
    if uuid::Uuid::parse_str(operation).is_err()
        || logical_key.is_empty()
        || logical_key.len() > 4096
        || logical_key.chars().any(char::is_control)
        || size > i64::MAX as u64
        || mime.is_empty()
        || mime.len() > 200
        || mime.chars().any(char::is_control)
    {
        return Err(invalid("invalid immutable object reservation"));
    }
    let tx = transaction(c)?;
    let previous: Option<(String,String,u64,String)> = tx.query_row("SELECT uid,logical_key,total_bytes,content_type FROM mx_origin_objects WHERE operation_uid=?1",[operation],|r|Ok((r.get(0)?,r.get(1)?,unsigned(r,2)?,r.get(3)?))).optional()?;
    if let Some((uid, key, bytes, content_type)) = previous {
        if key != logical_key || bytes != size || content_type != mime {
            return Err(invalid(
                "operation identifier belongs to a different object",
            ));
        }
        let object = get(&tx, &uid)?;
        tx.commit()?;
        return Ok(object);
    }
    let uid = uuid::Uuid::new_v4().to_string();
    tx.execute("INSERT INTO mx_origin_objects(uid,operation_uid,logical_key,total_bytes,content_type) VALUES(?1,?2,?3,?4,?5)",params![uid,operation,logical_key,size as i64,mime])?;
    let object = get(&tx, &uid)?;
    tx.commit()?;
    Ok(object)
}
pub(crate) fn allocate(
    c: &Connection,
    uid: &str,
    revision: i64,
    key: &str,
    part_bytes: u64,
) -> rusqlite::Result<Object> {
    if n1_link::ObjectKey::inspect(key).is_err()
        || part_bytes == 0
        || part_bytes > 1024 * 1024 * 1024
    {
        return Err(invalid("invalid LINK allocation"));
    }
    let tx = transaction(c)?;
    let current = get(&tx, uid)?;
    if current.state == "allocated"
        && current.link_key.as_deref() == Some(key)
        && current.part_bytes == Some(part_bytes)
    {
        tx.commit()?;
        return Ok(current);
    }
    let changed = tx.execute("UPDATE mx_origin_objects SET link_key=?1,part_bytes=?2,state='allocated',revision=revision+1 WHERE uid=?3 AND revision=?4 AND state='reserved'",params![key,part_bytes as i64,uid,revision])?;
    if changed != 1 {
        return Err(invalid(
            "allocation changed; preserve and reconcile the returned LINK identity",
        ));
    }
    let object = get(&tx, uid)?;
    tx.commit()?;
    Ok(object)
}
fn checksum(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// Call only after the exact native part has been durably acknowledged. A lost
/// ACK must be reconciled with N1; a local digest alone does not prove storage.
pub(crate) fn acknowledge(
    c: &Connection,
    uid: &str,
    index: u64,
    hash: &str,
) -> rusqlite::Result<()> {
    if !checksum(hash) {
        return Err(invalid("invalid part digest"));
    }
    let tx = transaction(c)?;
    let object = get(&tx, uid)?;
    let part = object
        .part_bytes
        .ok_or_else(|| invalid("object has no allocation"))?;
    if object.state != "allocated" || index >= object.size.div_ceil(part) {
        return Err(invalid("object no longer accepts this part"));
    }
    let previous: Option<String> = tx
        .query_row(
            "SELECT sha256 FROM mx_origin_part_receipts WHERE object_uid=?1 AND part_index=?2",
            params![uid, index as i64],
            |r| r.get(0),
        )
        .optional()?;
    if previous.as_deref().is_some_and(|prior| prior != hash) {
        return Err(invalid("part retry has different content"));
    }
    tx.execute(
        "INSERT OR IGNORE INTO mx_origin_part_receipts VALUES(?1,?2,?3)",
        params![uid, index as i64, hash],
    )?;
    tx.commit()
}
/// Native finalized identity/size confirmation must precede this transaction.
pub(crate) fn publish(
    c: &Connection,
    uid: &str,
    revision: i64,
    confirmed_key: &str,
    confirmed_size: u64,
) -> rusqlite::Result<Object> {
    let tx = transaction(c)?;
    let current = get(&tx, uid)?;
    if current.link_key.as_deref() != Some(confirmed_key) || current.size != confirmed_size {
        return Err(invalid("finalized object identity or size differs"));
    }
    if current.state == "ready" {
        tx.commit()?;
        return Ok(current);
    }
    if current.state != "allocated" || current.revision != revision {
        return Err(invalid("object lifecycle changed before publication"));
    }
    let count: u64 = tx.query_row(
        "SELECT COUNT(*) FROM mx_origin_part_receipts WHERE object_uid=?1",
        [uid],
        |r| unsigned(r, 0),
    )?;
    if count != current.size.div_ceil(current.part_bytes.unwrap()) {
        return Err(invalid("not every native part has a durable receipt"));
    }
    tx.execute(
        "UPDATE mx_origin_objects SET state='ready',revision=revision+1 WHERE uid=?1",
        [uid],
    )?;
    let result = get(&tx, uid)?;
    tx.commit()?;
    Ok(result)
}
pub(crate) fn reference(
    c: &Connection,
    uid: &str,
    kind: &str,
    owner: &str,
) -> rusqlite::Result<()> {
    if kind.is_empty() || kind.len() > 80 || owner.is_empty() || owner.len() > 256 {
        return Err(invalid("invalid object reference owner"));
    }
    let tx = transaction(c)?;
    if get(&tx, uid)?.state != "ready" {
        return Err(invalid("object is not ready"));
    }
    tx.execute(
        "INSERT OR IGNORE INTO mx_origin_references VALUES(?1,?2,?3)",
        params![kind, owner, uid],
    )?;
    tx.commit()
}
/// Removing business references must eventually be done in the business write
/// transaction. This API stages a durable purge only when no owner remains.
pub(crate) fn retire(c: &Connection, uid: &str, revision: i64) -> rusqlite::Result<()> {
    let tx = transaction(c)?;
    let object = get(&tx, uid)?;
    if object.state == "retiring" {
        tx.commit()?;
        return Ok(());
    }
    if object.revision != revision || !matches!(object.state.as_str(), "allocated" | "ready") {
        return Err(invalid("object lifecycle changed before retirement"));
    }
    let referenced: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM mx_origin_references WHERE object_uid=?1)",
        [uid],
        |r| r.get(0),
    )?;
    if referenced {
        return Err(invalid("object still has retained references"));
    }
    tx.execute(
        "UPDATE mx_origin_objects SET state='retiring',revision=revision+1 WHERE uid=?1",
        [uid],
    )?;
    tx.execute(
        "INSERT INTO mx_origin_purge_jobs(object_uid,link_key) VALUES(?1,?2)",
        params![uid, object.link_key],
    )?;
    tx.commit()
}
/// Call only after N1 acknowledges purge. Lost responses retain the job/key.
pub(crate) fn acknowledge_purge(c: &Connection, uid: &str, key: &str) -> rusqlite::Result<()> {
    let tx = transaction(c)?;
    let object = get(&tx, uid)?;
    if object.state == "purged" && object.link_key.as_deref() == Some(key) {
        tx.commit()?;
        return Ok(());
    }
    if object.state != "retiring" || object.link_key.as_deref() != Some(key) {
        return Err(invalid(
            "purge acknowledgement belongs to another lifecycle",
        ));
    }
    let jobs = tx.execute(
        "DELETE FROM mx_origin_purge_jobs WHERE object_uid=?1 AND link_key=?2",
        params![uid, key],
    )?;
    if jobs != 1 {
        return Err(invalid("purge intent is missing"));
    }
    tx.execute(
        "UPDATE mx_origin_objects SET state='purged',revision=revision+1 WHERE uid=?1",
        [uid],
    )?;
    tx.commit()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        initialize(&c).unwrap();
        c
    }
    fn reserved(c: &Connection, size: u64) -> Object {
        reserve(
            c,
            &uuid::Uuid::new_v4().to_string(),
            &uuid::Uuid::new_v4().to_string(),
            size,
            "application/pdf",
        )
        .unwrap()
    }
    fn key() -> String {
        n1_link::KeySigner::new([7; 32])
            .object_key(
                &[8; 16],
                n1_link::Identity {
                    pool: n1_link::PoolId([1; 16]),
                    generation: 1,
                    token: sha2::Sha256::digest(uuid::Uuid::new_v4().as_bytes()).into(),
                },
            )
            .as_str()
            .to_owned()
    }
    use sha2::Digest;
    fn allocated(c: &Connection, size: u64) -> Object {
        let r = reserved(c, size);
        allocate(c, &r.uid, r.revision, &key(), 4).unwrap()
    }
    fn ready(c: &Connection) -> Object {
        let r = allocated(c, 5);
        acknowledge(c, &r.uid, 0, &"a".repeat(64)).unwrap();
        acknowledge(c, &r.uid, 1, &"b".repeat(64)).unwrap();
        publish(c, &r.uid, r.revision, r.link_key.as_deref().unwrap(), 5).unwrap()
    }
    #[test]
    fn legacy_database_is_rejected_without_creating_origin_tables() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE users(uid TEXT);INSERT INTO users VALUES('preserve-me');")
            .unwrap();
        assert!(initialize(&c).is_err());
        assert_eq!(
            c.query_row("SELECT uid FROM users", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "preserve-me"
        );
        assert!(
            !c.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='mx_origin_identity')",
                [],
                |r| r.get::<_, bool>(0)
            )
            .unwrap()
        );
    }
    #[test]
    fn reservation_replay_is_exact_and_different_content_conflicts() {
        let c = db();
        let op = uuid::Uuid::new_v4().to_string();
        let a = reserve(&c, &op, "one.pdf", 5, "application/pdf").unwrap();
        assert_eq!(
            reserve(&c, &op, "one.pdf", 5, "application/pdf").unwrap(),
            a
        );
        assert!(reserve(&c, &op, "one.pdf", 6, "application/pdf").is_err());
        assert!(reserve(&c, &op, "two.pdf", 5, "application/pdf").is_err());
    }
    #[test]
    fn allocation_survives_replay_and_cannot_be_replaced_by_another_key() {
        let c = db();
        let a = allocated(&c, 5);
        assert_eq!(
            allocate(&c, &a.uid, 1, a.link_key.as_deref().unwrap(), 4).unwrap(),
            a
        );
        assert!(allocate(&c, &a.uid, 1, "N1A1.other", 4).is_err());
        assert_eq!(get(&c, &a.uid).unwrap(), a);
    }
    #[test]
    fn incomplete_or_changed_parts_cannot_be_published() {
        let c = db();
        let a = allocated(&c, 5);
        let key = a.link_key.as_deref().unwrap();
        assert!(publish(&c, &a.uid, a.revision, key, 5).is_err());
        acknowledge(&c, &a.uid, 0, &"a".repeat(64)).unwrap();
        acknowledge(&c, &a.uid, 0, &"a".repeat(64)).unwrap();
        assert!(acknowledge(&c, &a.uid, 0, &"b".repeat(64)).is_err());
        assert!(acknowledge(&c, &a.uid, 2, &"a".repeat(64)).is_err());
        assert!(publish(&c, &a.uid, a.revision, key, 5).is_err());
        acknowledge(&c, &a.uid, 1, &"b".repeat(64)).unwrap();
        assert!(publish(&c, &a.uid, a.revision, key, 6).is_err());
        let r = publish(&c, &a.uid, a.revision, key, 5).unwrap();
        assert_eq!(publish(&c, &a.uid, a.revision, key, 5).unwrap(), r);
    }
    #[test]
    fn shared_and_historical_references_fence_purge() {
        let c = db();
        let a = ready(&c);
        reference(&c, &a.uid, "drive-version", "one").unwrap();
        reference(&c, &a.uid, "record-history", "two").unwrap();
        assert!(retire(&c, &a.uid, a.revision).is_err());
        c.execute("DELETE FROM mx_origin_references WHERE owner_uid='one'", [])
            .unwrap();
        assert!(retire(&c, &a.uid, a.revision).is_err());
        c.execute("DELETE FROM mx_origin_references", []).unwrap();
        retire(&c, &a.uid, a.revision).unwrap();
        assert!(reference(&c, &a.uid, "drive-version", "new").is_err());
        assert!(
            c.execute(
                "INSERT INTO mx_origin_references VALUES('bypass','new',?1)",
                [&a.uid]
            )
            .is_err()
        );
        assert!(acknowledge_purge(&c, &a.uid, "N1A1.wrong").is_err());
        assert_eq!(
            c.query_row("SELECT COUNT(*) FROM mx_origin_purge_jobs", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        acknowledge_purge(&c, &a.uid, a.link_key.as_deref().unwrap()).unwrap();
        assert_eq!(get(&c, &a.uid).unwrap().state, "purged");
        acknowledge_purge(&c, &a.uid, a.link_key.as_deref().unwrap()).unwrap();
    }
    #[test]
    fn empty_objects_need_no_part_but_still_need_exact_finalization() {
        let c = db();
        let a = allocated(&c, 0);
        assert!(acknowledge(&c, &a.uid, 0, &"a".repeat(64)).is_err());
        assert!(publish(&c, &a.uid, a.revision, "N1A1.wrong", 0).is_err());
        assert_eq!(
            publish(&c, &a.uid, a.revision, a.link_key.as_deref().unwrap(), 0)
                .unwrap()
                .state,
            "ready"
        );
    }
    #[test]
    fn failed_purge_journal_insert_rolls_back_the_lifecycle_decision() {
        let c = db();
        let a = ready(&c);
        c.execute_batch("CREATE TRIGGER fail_purge BEFORE INSERT ON mx_origin_purge_jobs BEGIN SELECT RAISE(ABORT,'injected persistence failure');END;").unwrap();
        assert!(retire(&c, &a.uid, a.revision).is_err());
        assert_eq!(get(&c, &a.uid).unwrap(), a);
        assert_eq!(
            c.query_row("SELECT COUNT(*) FROM mx_origin_purge_jobs", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        reference(&c, &a.uid, "retained", "still-readable").unwrap();
    }
    #[test]
    fn malformed_native_keys_never_become_allocations() {
        let c = db();
        let a = reserved(&c, 1);
        for value in ["N1A1.fake", "records/file.pdf", "", "N1A1. a"] {
            assert!(allocate(&c, &a.uid, a.revision, value, 4).is_err());
            assert_eq!(get(&c, &a.uid).unwrap(), a);
        }
    }
    #[test]
    fn hundred_catalogue_callers_through_fifo_preserve_independent_owners() {
        let file = std::env::temp_dir().join(format!(
            "origin-catalog-concurrency-{}.db",
            uuid::Uuid::new_v4()
        ));
        let c = Connection::open(&file).unwrap();
        c.execute_batch("PRAGMA journal_mode=WAL;PRAGMA synchronous=FULL;")
            .unwrap();
        initialize(&c).unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(101));
        let queue = std::sync::Arc::new(crate::db::connector::WriteQueue::default());
        let mut threads = Vec::new();
        for index in 0..100 {
            let file = file.clone();
            let barrier = barrier.clone();
            let queue = queue.clone();
            threads.push(std::thread::spawn(move || {
                let c = Connection::open(file).unwrap();
                c.busy_timeout(std::time::Duration::from_secs(60)).unwrap();
                c.execute_batch("PRAGMA synchronous=FULL;PRAGMA foreign_keys=ON;")
                    .unwrap();
                barrier.wait();
                // Match the application's single-writer admission rather than
                // letting 100 busy handlers race for SQLite's one write lock.
                let _turn = queue.enter();
                let a = ready(&c);
                reference(&c, &a.uid, "drive-version", &index.to_string()).unwrap();
                assert!(retire(&c, &a.uid, a.revision).is_err());
                a.uid
            }));
        }
        barrier.wait();
        let ids: std::collections::BTreeSet<_> =
            threads.into_iter().map(|t| t.join().unwrap()).collect();
        assert_eq!(ids.len(), 100);
        assert_eq!(
            c.query_row("SELECT COUNT(*) FROM mx_origin_references", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            100
        );
        assert_eq!(
            c.query_row(
                "SELECT COUNT(*) FROM mx_origin_objects WHERE state='ready'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            100
        );
        assert_eq!(
            c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "ok"
        );
        drop(c);
        std::fs::remove_file(file).unwrap();
    }
    #[test]
    fn reopen_retains_allocation_receipts_and_unacknowledged_purge_intent() {
        let file = std::env::temp_dir().join(format!("origin-catalog-{}.db", uuid::Uuid::new_v4()));
        let c = Connection::open(&file).unwrap();
        c.execute_batch("PRAGMA journal_mode=WAL;PRAGMA synchronous=FULL;")
            .unwrap();
        initialize(&c).unwrap();
        let a = allocated(&c, 5);
        acknowledge(&c, &a.uid, 0, &"a".repeat(64)).unwrap();
        drop(c);
        let c = Connection::open(&file).unwrap();
        initialize(&c).unwrap();
        assert_eq!(get(&c, &a.uid).unwrap(), a);
        acknowledge(&c, &a.uid, 1, &"b".repeat(64)).unwrap();
        let r = publish(&c, &a.uid, a.revision, a.link_key.as_deref().unwrap(), 5).unwrap();
        retire(&c, &r.uid, r.revision).unwrap();
        drop(c);
        let c = Connection::open(&file).unwrap();
        initialize(&c).unwrap();
        assert_eq!(get(&c, &a.uid).unwrap().state, "retiring");
        assert_eq!(
            c.query_row(
                "SELECT link_key FROM mx_origin_purge_jobs WHERE object_uid=?1",
                [&a.uid],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            a.link_key.unwrap()
        );
        drop(c);
        std::fs::remove_file(file).unwrap();
    }
}
