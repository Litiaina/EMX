//! Real PostgreSQL, opt-in and disposable. Not an application capacity claim.
use super::*;
use crate::origin::link;
use n1_link::{Identity, KeySigner, PoolId};
use std::{collections::BTreeSet, path::PathBuf};
use uuid::Uuid;

pub(super) fn config(root: &std::path::Path, name: &str) -> Config {
    Config {
        url: format!(
            "postgresql:///{}?host={}/s&user=origin_test&port=49231",
            name,
            root.display()
        ),
        transport: Transport::LocalPlaintext,
        max_connections: 8,
        min_connections: 1,
        acquire_timeout_seconds: 30,
    }
}
pub(super) fn fixture_root() -> PathBuf {
    assert_eq!(
        std::env::var("MX_ORIGIN_PG_TEST_CONFIRM").unwrap(),
        "isolated-disposable-cluster"
    );
    let root = PathBuf::from(std::env::var("MX_ORIGIN_PG_TEST_ROOT").unwrap())
        .canonicalize()
        .unwrap();
    assert!(
        root.starts_with("/mnt/HDD1TB001/mx-origin-tests/")
            || root.starts_with("/mnt/HDD1TB002/mx-origin-tests/")
    );
    assert!(root.join("pgdata/PG_VERSION").is_file());
    root
}
pub(super) async fn fresh(root: &std::path::Path, label: &str) -> (Database, String) {
    let admin = Database::connect(&config(root, "postgres")).await.unwrap();
    // Fixed prefix + UUID hex only: never interpolate user-controlled identifiers.
    let name = format!("origin_{}_{}", label, Uuid::new_v4().simple());
    query(&format!("CREATE DATABASE {name}"))
        .execute(&admin.pool)
        .await
        .unwrap();
    admin.close().await;
    (Database::connect(&config(root, &name)).await.unwrap(), name)
}
fn pool(number: u8) -> link::Pool {
    link::Pool {
        id: PoolId([number; 16]),
        generation: 1,
        data_shards: 1,
        parity_shards: 1,
        block_bytes: 4096,
        sealed: false,
    }
}
async fn node(db: &Database, number: u8, budget: i64) -> Uuid {
    let uid = Uuid::new_v4();
    db.register_node(&NodeSpec {
        uid,
        endpoint: format!("n1s://node-{number}.test:9001"),
        fragment: format!("origin-{number}"),
        credential_ref: format!("env:ORIGIN_N1_{number}"),
        ca_ref: None,
    })
    .await
    .unwrap();
    db.observe_pool(uid, &pool(number), budget).await.unwrap();
    db.set_node_state(uid, 1, "active").await.unwrap();
    uid
}
fn upload(object: &Object) -> link::Upload {
    let mut bytes = [0u8; 16];
    for (index, pair) in object.pool_id.as_bytes().chunks_exact(2).enumerate() {
        bytes[index] = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
    }
    let key = KeySigner::new([7; 32]).object_key(
        &[8; 16],
        Identity {
            pool: PoolId(bytes),
            generation: object.generation as u64,
            token: Sha256::digest(Uuid::new_v4().as_bytes()).into(),
        },
    );
    link::Upload {
        object_key: key.as_str().into(),
        total_bytes: object.size as u64,
        part_bytes: 4096,
        parts: (object.size as u64).div_ceil(4096),
        durable: true,
    }
}
async fn allocated(db: &Database, size: i64) -> (Object, Claim, link::Upload) {
    let operation = Uuid::new_v4();
    let object = db
        .reserve(
            operation,
            &format!("test/{operation}"),
            size,
            "application/octet-stream",
        )
        .await
        .unwrap();
    let claim = db
        .begin_allocation(object.uid, Uuid::new_v4(), 60)
        .await
        .unwrap();
    let plan = upload(&object);
    let object = db.accept_allocation(&claim, &plan).await.unwrap();
    (object, claim, plan)
}
async fn make_ready(db: &Database, size: i64) -> Object {
    let (object, claim, plan) = allocated(db, size).await;
    for index in 0..plan.parts {
        db.acknowledge_part(&claim, index as i64, &"a".repeat(64))
            .await
            .unwrap();
    }
    db.publish(&claim, &plan.object_key, size, None)
        .await
        .unwrap();
    db.get_object(object.uid).await.unwrap()
}
async fn expire(db: &Database, claim: &Claim) {
    query("UPDATE mx_origin.objects SET lease_until=clock_timestamp()-interval '1 second' WHERE uid=$1").bind(claim.object_uid).execute(&db.pool).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires an explicitly isolated PostgreSQL cluster on the test HDD"]
async fn real_postgres_federation_concurrency_and_failure_boundaries() {
    let root = fixture_root();
    let (db, name) = fresh(&root, "federation").await;
    assert_eq!(
        db.reserve(Uuid::new_v4(), "unmigrated", 1, "text/plain")
            .await
            .unwrap_err(),
        Error::Identity
    );
    let other = Database::connect(&config(&root, &name)).await.unwrap();
    // Both instances attempting migrations serialize only at migration scope.
    let (a, b) = tokio::join!(db.migrate_empty(), other.migrate_empty());
    a.unwrap();
    b.unwrap();
    let count: i64 = query("SELECT count(*) AS n FROM mx_origin.migrations")
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .get("n");
    assert_eq!(count, MIGRATIONS.len() as i64);
    assert_eq!(
        query("SHOW synchronous_commit")
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .get::<String, _>(0),
        "on"
    );
    let node_a = node(&db, 1, 100_000_000).await;
    let node_b = node(&db, 2, 100_000_000).await;
    let first = node_a.min(node_b);
    let mut busy = db.pool.begin().await.unwrap();
    query("SELECT node_uid FROM mx_origin.storage_pools WHERE node_uid=$1 FOR UPDATE")
        .bind(first)
        .fetch_one(&mut *busy)
        .await
        .unwrap();
    let independent = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        other.reserve(Uuid::new_v4(), "unlocked-owner-probe", 1, "text/plain"),
    )
    .await
    .expect("an independent eligible pool must not queue behind a locked owner")
    .unwrap();
    assert_ne!(independent.node_uid, first);
    busy.rollback().await.unwrap();
    other
        .abandon_unallocated(independent.uid, independent.revision)
        .await
        .unwrap();
    let bound_op = Uuid::new_v4();
    let digest = "a".repeat(64);
    let stored = other
        .reserve_payload(bound_op, "fingerprint", 3, "text/plain", &digest)
        .await
        .unwrap();
    assert_eq!(
        db.reserve_payload(bound_op, "fingerprint", 3, "text/plain", &digest)
            .await
            .unwrap()
            .uid,
        stored.uid
    );
    assert!(matches!(
        db.reserve_payload(bound_op, "fingerprint", 3, "text/plain", &"b".repeat(64)).await,
        Err(Error::Conflict(_))
    ));
    other
        .abandon_unallocated(stored.uid, stored.revision)
        .await
        .unwrap();
    let cloned = Uuid::new_v4();
    db.register_node(&NodeSpec {
        uid: cloned,
        endpoint: "n1s://clone.test:9001".into(),
        fragment: "clone".into(),
        credential_ref: "env:CLONE".into(),
        ca_ref: None,
    })
    .await
    .unwrap();
    assert!(
        db.observe_pool(cloned, &pool(1), 1_000_000).await.is_err(),
        "cloned pool cannot be registered under another owner"
    );
    let changed = link::Pool {
        block_bytes: 8192,
        ..pool(1)
    };
    assert!(
        db.observe_pool(node_a, &changed, 100_000_000)
            .await
            .is_err()
    );

    // 100 real concurrent metadata operations through two independent pools;
    // no process-global SQLite-style writer admission.
    let started = std::time::Instant::now();
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(101));
    let mut tasks = Vec::new();
    for index in 0..100 {
        let db = if index % 2 == 0 {
            db.clone()
        } else {
            other.clone()
        };
        let barrier = barrier.clone();
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            let o = make_ready(&db, 4097).await;
            db.add_reference(o.uid, "test-owner", &index.to_string())
                .await
                .unwrap();
            o
        }));
    }
    barrier.wait().await;
    let mut ids = BTreeSet::new();
    let mut owners = BTreeSet::new();
    for task in tasks {
        let object = task.await.unwrap();
        ids.insert(object.uid);
        owners.insert(object.node_uid);
    }
    assert_eq!(ids.len(), 100);
    assert_eq!(owners.len(), 2);
    let elapsed = started.elapsed();
    let row=query("SELECT SUM(reserved_bytes)::bigint AS r,SUM(committed_bytes)::bigint AS c FROM mx_origin.storage_pools").fetch_one(&db.pool).await.unwrap();
    assert_eq!(row.get::<i64, _>("r"), 0);
    assert_eq!(row.get::<i64, _>("c"), 409_700);

    let op = Uuid::new_v4();
    let mut tasks = Vec::new();
    for _ in 0..30 {
        let db = other.clone();
        tasks.push(tokio::spawn(async move {
            db.reserve(op, "same-retry", 13, "text/plain")
                .await
                .unwrap()
        }));
    }
    let mut repeated = BTreeSet::new();
    for task in tasks {
        repeated.insert(task.await.unwrap().uid);
    }
    assert_eq!(repeated.len(), 1);
    assert!(db.reserve(op, "changed", 13, "text/plain").await.is_err());

    let original = db
        .reserve(op, "same-retry", 13, "text/plain")
        .await
        .unwrap();
    let claim = db
        .begin_allocation(original.uid, Uuid::new_v4(), 60)
        .await
        .unwrap();
    expire(&db, &claim).await;
    assert!(
        other
            .begin_allocation(original.uid, Uuid::new_v4(), 60)
            .await
            .is_err(),
        "unknown init reply must not cause another init"
    );
    let plan = upload(&original);
    assert_eq!(
        db.accept_allocation(&claim, &plan).await.unwrap_err(),
        Error::LeaseLost
    );
    let observations: i64 =
        query("SELECT count(*) AS n FROM mx_origin.allocation_observations WHERE object_uid=$1")
            .bind(original.uid)
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .get("n");
    assert_eq!(observations, 1);
    assert_eq!(
        db.get_object(original.uid).await.unwrap().state,
        "allocating"
    );

    let (object, claim, plan) = allocated(&db, 4097).await;
    assert!(
        db.publish(&claim, &plan.object_key, 4097, None)
            .await
            .is_err(),
        "missing durable receipts cannot publish"
    );
    assert_eq!(db.get_object(object.uid).await.unwrap().state, "allocated");
    db.acknowledge_part(&claim, 0, &"a".repeat(64))
        .await
        .unwrap();
    db.acknowledge_part(&claim, 0, &"a".repeat(64))
        .await
        .unwrap();
    assert!(
        db.acknowledge_part(&claim, 0, &"b".repeat(64))
            .await
            .is_err()
    );
    assert!(
        db.acknowledge_part(&claim, 2, &"a".repeat(64))
            .await
            .is_err()
    );
    expire(&db, &claim).await;
    let successor = other
        .resume_upload(object.uid, Uuid::new_v4(), 60)
        .await
        .unwrap();
    assert!(successor.fence > claim.fence);
    assert_eq!(
        db.renew_upload(&claim, 60).await.unwrap_err(),
        Error::LeaseLost
    );
    assert_eq!(
        db.acknowledge_part(&claim, 1, &"a".repeat(64))
            .await
            .unwrap_err(),
        Error::LeaseLost
    );
    other
        .acknowledge_part(&successor, 1, &"a".repeat(64))
        .await
        .unwrap();
    let ready = other
        .publish(
            &successor,
            &plan.object_key,
            4097,
            Some(("drive-version", "immutable-1")),
        )
        .await
        .unwrap();
    assert!(
        db.publish(
            &claim,
            &plan.object_key,
            4097,
            Some(("drive-version", "other"))
        )
        .await
        .is_err()
    );
    assert_eq!(
        other
            .publish(
                &successor,
                &plan.object_key,
                4097,
                Some(("drive-version", "immutable-1"))
            )
            .await
            .unwrap(),
        ready
    );
    assert!(db.retire(ready.uid, ready.revision).await.is_err());
    other
        .remove_reference(ready.uid, "drive-version", "immutable-1")
        .await
        .unwrap();
    let pin = db.pin(ready.uid, "backup").await.unwrap();
    assert!(db.retire(ready.uid, ready.revision).await.is_err());
    db.unpin(pin).await.unwrap();
    db.retire(ready.uid, ready.revision).await.unwrap();
    assert!(
        other
            .add_reference(ready.uid, "late", "owner")
            .await
            .is_err()
    );
    assert!(other.pin(ready.uid, "reader").await.is_err());
    let purge = other
        .claim_purge(Uuid::new_v4(), 60)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(purge.object_uid, ready.uid);
    assert!(db.claim_purge(Uuid::new_v4(), 60).await.unwrap().is_none());
    assert!(
        db.acknowledge_purge(&purge, Uuid::new_v4(), &plan.object_key)
            .await
            .is_err()
    );
    query("UPDATE mx_origin.purge_jobs SET lease_until=clock_timestamp()-interval '1 second' WHERE object_uid=$1").bind(ready.uid).execute(&db.pool).await.unwrap();
    let new_purge = db.claim_purge(Uuid::new_v4(), 60).await.unwrap().unwrap();
    assert_eq!(
        other
            .acknowledge_purge(&purge, ready.node_uid, &plan.object_key)
            .await
            .unwrap_err(),
        Error::LeaseLost
    );
    db.acknowledge_purge(&new_purge, ready.node_uid, &plan.object_key)
        .await
        .unwrap();
    db.acknowledge_purge(&new_purge, ready.node_uid, &plan.object_key)
        .await
        .unwrap();
    assert_eq!(db.get_object(ready.uid).await.unwrap().state, "purged");

    // Exercise the actual reference/retirement race across app instances.
    // Exactly one side may win; never publish a retained reference to an object
    // whose purge decision committed concurrently.
    for _ in 0..20 {
        let object = make_ready(&db, 0).await;
        let gate = std::sync::Arc::new(tokio::sync::Barrier::new(3));
        let a = db.clone();
        let g = gate.clone();
        let uid = object.uid;
        let reference = tokio::spawn(async move {
            g.wait().await;
            a.add_reference(uid, "race", "owner").await
        });
        let b = other.clone();
        let g = gate.clone();
        let rev = object.revision;
        let retirement = tokio::spawn(async move {
            g.wait().await;
            b.retire(uid, rev).await
        });
        gate.wait().await;
        let (reference, retirement) = (reference.await.unwrap(), retirement.await.unwrap());
        assert_ne!(
            reference.is_ok(),
            retirement.is_ok(),
            "exactly one reference/retirement decision must commit"
        );
        if reference.is_ok() {
            db.remove_reference(uid, "race", "owner").await.unwrap();
            db.retire(uid, rev).await.unwrap();
        }
        let purge = db.claim_purge(Uuid::new_v4(), 60).await.unwrap().unwrap();
        assert_eq!(purge.object_uid, uid);
        db.acknowledge_purge(&purge, object.node_uid, object.link_key.as_deref().unwrap())
            .await
            .unwrap();
    }

    // Draining/offline node keeps old routes; later placements use other nodes.
    db.set_node_state(node_a, 2, "draining").await.unwrap();
    let drained = db
        .reserve(Uuid::new_v4(), "after-drain", 1, "text/plain")
        .await
        .unwrap();
    assert_eq!(drained.node_uid, node_b);
    for uid in ids.iter().take(4) {
        let route = db.route(*uid).await.unwrap();
        assert!(route.object.state == "ready");
        assert!(route.endpoint.starts_with("n1s://"));
    }
    db.set_node_state(node_a, 3, "offline").await.unwrap();
    db.set_node_state(node_b, 2, "read_only").await.unwrap();
    assert_eq!(
        db.reserve(Uuid::new_v4(), "no-placement", 1, "text/plain")
            .await
            .unwrap_err(),
        Error::NoPlacement
    );
    assert_eq!(
        db.reserve(op, "same-retry", 13, "text/plain")
            .await
            .unwrap()
            .uid,
        original.uid,
        "retry preserves original offline owner"
    );
    let route = db.route(original.uid).await.unwrap();
    assert_eq!(route.object.node_uid, original.node_uid);
    assert_eq!(
        route.fragment,
        format!("origin-{}", if original.node_uid == node_a { 1 } else { 2 })
    );
    assert!(route.credential_ref.starts_with("env:"));
    assert!(route.ca_ref.is_none());
    assert!(matches!(route.node_state.as_str(), "offline" | "read_only"));
    assert!(db.set_node_state(node_a, 2, "active").await.is_err());
    let changed_spec = NodeSpec {
        uid: node_a,
        endpoint: "n1s://renamed-a.test:9001".into(),
        fragment: "origin-1".into(),
        credential_ref: "env:ROTATED_A".into(),
        ca_ref: None,
    };
    assert!(
        db.reconfigure_node_verified(&changed_spec, 4, &[pool(2)])
            .await
            .is_err()
    );
    assert_eq!(
        db.reconfigure_node_verified(&changed_spec, 4, &[pool(1)])
            .await
            .unwrap(),
        5
    );
    let mut sample = None;
    for uid in &ids {
        if db.get_object(*uid).await.unwrap().node_uid == node_a {
            sample = Some(*uid);
            break;
        }
    }
    let moved = db.route(sample.unwrap()).await.unwrap();
    assert_eq!(moved.endpoint, changed_spec.endpoint);
    assert_eq!(moved.object.node_uid, node_a);
    let alternate = if original.node_uid == node_a {
        node_b
    } else {
        node_a
    };
    assert!(
        query("UPDATE mx_origin.objects SET node_uid=$2 WHERE uid=$1")
            .bind(original.uid)
            .bind(alternate)
            .execute(&db.pool)
            .await
            .is_err()
    );
    let small = node(&db, 3, 10).await;
    let budget = db
        .reserve(Uuid::new_v4(), "budget", 10, "text/plain")
        .await
        .unwrap();
    assert_eq!(budget.node_uid, small);
    assert_eq!(
        db.reserve(Uuid::new_v4(), "over-budget", 1, "text/plain")
            .await
            .unwrap_err(),
        Error::StorageCapacity { requested: 1, available: 0 }
    );
    db.abandon_unallocated(budget.uid, budget.revision)
        .await
        .unwrap();
    assert_eq!(
        db.reserve(Uuid::new_v4(), "released-budget", 10, "text/plain")
            .await
            .unwrap()
            .node_uid,
        small
    );
    assert!(
        db.abandon_unallocated(original.uid, original.revision)
            .await
            .is_err(),
        "cannot free an ambiguous allocation budget"
    );
    query("UPDATE mx_origin.storage_pools SET verified_at=clock_timestamp()-interval '91 seconds' WHERE node_uid=$1").bind(small).execute(&db.pool).await.unwrap();
    assert_eq!(
        db.reserve(Uuid::new_v4(), "stale-health", 0, "text/plain")
            .await
            .unwrap_err(),
        Error::NoPlacement
    );

    // Close all app pools, reconnect, and prove durable ownership/receipts/jobs.
    db.close().await;
    other.close().await;
    let reopened = Database::connect(&config(&root, &name)).await.unwrap();
    reopened.migrate_empty().await.unwrap();
    assert_eq!(
        reopened.get_object(original.uid).await.unwrap().state,
        "allocating"
    );
    assert_eq!(
        reopened.get_object(ready.uid).await.unwrap().state,
        "purged"
    );
    let pending: i64 = query("SELECT count(*) AS n FROM mx_origin.objects WHERE state='ready'")
        .fetch_one(&reopened.pool)
        .await
        .unwrap()
        .get("n");
    assert_eq!(pending, 100);
    query("UPDATE mx_origin.migrations SET sha256=repeat('0',64) WHERE version=1")
        .execute(&reopened.pool)
        .await
        .unwrap();
    assert_eq!(
        reopened.migrate_empty().await.unwrap_err(),
        Error::Identity,
        "migrations must reject altered checksums rather than reapply DDL"
    );
    reopened.close().await;

    let (populated, populated_name) = fresh(&root, "unrelated").await;
    query("CREATE TABLE public.sentinel(value TEXT)")
        .execute(&populated.pool)
        .await
        .unwrap();
    query("INSERT INTO public.sentinel VALUES('do-not-change')")
        .execute(&populated.pool)
        .await
        .unwrap();
    assert_eq!(
        populated.migrate_empty().await.unwrap_err(),
        Error::Identity
    );
    assert_eq!(
        query("SELECT value FROM public.sentinel")
            .fetch_one(&populated.pool)
            .await
            .unwrap()
            .get::<String, _>(0),
        "do-not-change"
    );
    assert!(
        !query("SELECT EXISTS(SELECT 1 FROM pg_namespace WHERE nspname='mx_origin')")
            .fetch_one(&populated.pool)
            .await
            .unwrap()
            .get::<bool, _>(0)
    );
    populated.close().await;
    println!(
        "Origin PostgreSQL foundation: 100 concurrent metadata lifecycles across two independent pools ({elapsed:?}), exact reservation retries, fences, retained references/pins, purge recovery, draining/offline routing, reopen and unrelated DB refusal passed. Databases retained: {name}, {populated_name}. NOT 100 workspace-user qualification."
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the disposable PostgreSQL cluster and TWO independently enrolled native N1 fixtures"]
async fn real_postgres_two_native_n1_owners_roundtrip() {
    let root = fixture_root();
    assert_eq!(
        std::env::var("MX_ORIGIN_PG_N1_TEST_CONFIRM").unwrap(),
        "two-disposable-native-owners"
    );
    let (db, name) = fresh(&root, "native").await;
    db.migrate_empty().await.unwrap();
    let mut nodes = Vec::new();
    for (label, port) in [("a", 49241), ("b", 49242)] {
        let path = root.join(format!("n1-{label}"));
        let credentials: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path.join("n1.credentials.json")).unwrap())
                .unwrap();
        let secret = credentials["secret"].as_str().unwrap().to_owned();
        let endpoint = format!("n1://127.0.0.1:{port}");
        let fragment = format!("origin-federation-{label}");
        let client =
            link::Client::new(endpoint.clone(), fragment.clone(), secret, None, 2).unwrap();
        let inspection = client.inspect().await.unwrap();
        let pools: Vec<link::Pool> = serde_json::from_value(inspection["pools"].clone()).unwrap();
        assert_eq!(pools.len(), 1);
        let pool = pools.into_iter().next().unwrap();
        let node = Uuid::new_v4();
        db.register_node(&NodeSpec {
            uid: node,
            endpoint,
            fragment,
            credential_ref: format!("env:ORIGIN_TEST_N1_{}", label.to_uppercase()),
            ca_ref: None,
        })
        .await
        .unwrap();
        db.observe_pool(node, &pool, 100_000_000).await.unwrap();
        db.set_node_state(node, 1, "active").await.unwrap();
        nodes.push((node, pool, client));
    }
    assert_ne!(nodes[0].1.id, nodes[1].1.id);
    let mut owners = BTreeSet::new();
    let mut retained = Vec::new();
    for size in [0usize, 7, 65_539, 2_097_159] {
        let operation = Uuid::new_v4();
        let logical = format!("native/{operation}");
        let object = db
            .reserve(operation, &logical, size as i64, "application/octet-stream")
            .await
            .unwrap();
        let index = nodes
            .iter()
            .position(|(node, _, _)| *node == object.node_uid)
            .unwrap();
        let (node, pool, client) = &nodes[index];
        owners.insert(*node);
        let route = db.route(object.uid).await.unwrap();
        assert_eq!(
            route.endpoint,
            format!("n1://127.0.0.1:{}", if index == 0 { 49241 } else { 49242 })
        );
        let claim = db
            .begin_allocation(object.uid, Uuid::new_v4(), 120)
            .await
            .unwrap();
        let mut connection = client.connect().await.unwrap();
        let plan = connection.begin(pool, size as u64, 65536).await.unwrap();
        // No payload until the returned owner/key is durably journaled.
        db.accept_allocation(&claim, &plan).await.unwrap();
        let bytes: Vec<u8> = (0..size)
            .map(|i| ((i.wrapping_mul(31) + 7) % 251) as u8)
            .collect();
        for part in 0..plan.parts {
            let start = (part * plan.part_bytes) as usize;
            let end = (start + plan.part_bytes as usize).min(size);
            connection
                .write(&plan, part, &mut std::io::Cursor::new(&bytes[start..end]))
                .await
                .unwrap();
            let digest: String = Sha256::digest(&bytes[start..end])
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            db.acknowledge_part(&claim, part as i64, &digest)
                .await
                .unwrap();
        }
        connection.finalize(&plan).await.unwrap();
        drop(connection);
        let ready = db
            .publish(
                &claim,
                &plan.object_key,
                size as i64,
                Some(("drive-version", &logical)),
            )
            .await
            .unwrap();
        db.add_reference(ready.uid, "record-history", &logical)
            .await
            .unwrap();
        let reader_pin = db.pin(ready.uid, "reader").await.unwrap();
        let mut connection = client.connect().await.unwrap();
        let mut output = Vec::new();
        connection
            .download(plan.object_key.clone(), 0, None, &mut output)
            .await
            .unwrap();
        assert_eq!(output.len(), size);
        assert_eq!(Sha256::digest(&output), Sha256::digest(&bytes));
        if size > 3 {
            let length = (size - 3).min(31);
            let mut range = Vec::new();
            connection
                .download(plan.object_key.clone(), 3, Some(length as u64), &mut range)
                .await
                .unwrap();
            assert_eq!(range, bytes[3..3 + length]);
        }
        let wrong = &nodes[1 - index].2;
        let mut wrong = wrong.connect().await.unwrap();
        assert!(
            wrong
                .control(n1_native_client::Command::ObjectStat {
                    object_key: plan.object_key.clone()
                })
                .await
                .is_err(),
            "other N1 installation must not accept the owning key"
        );
        assert!(db.retire(ready.uid, ready.revision).await.is_err());
        // Keep earlier files retained while selecting later placements. Purging
        // each file immediately would reset both budgets and repeatedly pick
        // the same tie-breaker node; that is not a placement defect.
        retained.push((ready, *node, plan.object_key, logical, reader_pin));
    }
    assert_eq!(owners.len(), 2);
    for (ready, node, key, logical, reader_pin) in &retained {
        let client = &nodes.iter().find(|(uid, _, _)| uid == node).unwrap().2;
        let mut connection = client.connect().await.unwrap();
        db.remove_reference(ready.uid, "drive-version", &logical)
            .await
            .unwrap();
        db.remove_reference(ready.uid, "record-history", &logical)
            .await
            .unwrap();
        assert!(
            db.retire(ready.uid, ready.revision).await.is_err(),
            "active reader pin must retain bytes"
        );
        db.unpin(*reader_pin).await.unwrap();
        db.retire(ready.uid, ready.revision).await.unwrap();
        let purge = db.claim_purge(Uuid::new_v4(), 60).await.unwrap().unwrap();
        assert_eq!(purge.object_uid, ready.uid);
        connection.purge(key.clone()).await.unwrap();
        // Same-key retry before recording a possibly lost native purge reply.
        connection.purge(key.clone()).await.unwrap();
        db.acknowledge_purge(&purge, *node, key).await.unwrap();
        assert!(matches!(
            connection
                .control(n1_native_client::Command::ObjectStat {
                    object_key: key.clone()
                })
                .await,
            Err(link::Error::Upstream(404))
        ));
    }
    db.close().await;
    let reopened = Database::connect(&config(&root, &name)).await.unwrap();
    reopened.migrate_empty().await.unwrap();
    for (ready, node, key, _, _) in retained {
        let route = reopened.route(ready.uid).await.unwrap();
        assert_eq!(route.object.node_uid, node);
        assert_eq!(route.object.link_key.as_deref(), Some(key.as_str()));
        assert_eq!(route.object.state, "purged");
    }
    assert_eq!(
        query("SELECT count(*) FROM mx_origin.purge_jobs")
            .fetch_one(&reopened.pool)
            .await
            .unwrap()
            .get::<i64, _>(0),
        0
    );
    assert_eq!(
        query("SELECT SUM(reserved_bytes+committed_bytes)::bigint FROM mx_origin.storage_pools")
            .fetch_one(&reopened.pool)
            .await
            .unwrap()
            .get::<i64, _>(0),
        0
    );
    reopened.close().await;
    println!(
        "Origin PostgreSQL + TWO real native N1 owners: 4 payload sizes, persisted allocations, owner-specific routing, hashes/ranges, wrong-owner rejection, reference/read-pin retention and replay-safe purge passed. Database retained: {name}. Not workspace or capacity qualification."
    );
}
