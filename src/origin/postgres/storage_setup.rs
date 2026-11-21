//! Explicit operator configuration. No native bytes, roots or credentials are
//! created/moved here. Ordinary startup and read-only checks never call this.
use super::{Database, Error, NodeSpec, Result, query, runtime};
use crate::origin::{link, storage};
use serde::Deserialize;
use sqlx_core::row::Row;
use std::path::Path;
use uuid::Uuid;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Node {
    uid: String,
    endpoint: String,
    fragment: String,
    credential_ref: String,
    ca_ref: Option<String>,
}
impl Node {
    fn spec(self) -> Result<NodeSpec> {
        let spec = NodeSpec {
            uid: identifier(&self.uid)?,
            endpoint: self.endpoint,
            fragment: self.fragment,
            credential_ref: self.credential_ref,
            ca_ref: self.ca_ref,
        };
        spec.validate()?;
        Ok(spec)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Budget {
    pool_id: String,
    generation: u64,
    logical_budget_bytes: i64,
}
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Change {
    Enroll {
        node: Node,
        pools: Vec<Budget>,
    },
    Reconfigure {
        node: Node,
        base_revision: i64,
        old_owner_quiesced: bool,
    },
    State {
        node_uid: String,
        base_revision: i64,
        state: String,
    },
}
fn identifier(value: &str) -> Result<Uuid> {
    Uuid::parse_str(value).map_err(|_| Error::Configuration("storage node uid must be a UUID"))
}
fn pool_id(pool: &link::Pool) -> String {
    pool.id.0.iter().map(|b| format!("{b:02x}")).collect()
}
async fn inspect(spec: &NodeSpec) -> Result<Vec<link::Pool>> {
    serde_json::from_value(
        storage::node_client(spec)
            .await?
            .inspect()
            .await
            .map_err(storage::failure)?["pools"]
            .clone(),
    )
    .map_err(|_| Error::Storage(502))
}
async fn current(db: &Database, uid: Uuid) -> Result<(NodeSpec, String, i64)> {
    let r = query("SELECT * FROM mx_origin.storage_nodes WHERE uid=$1")
        .bind(uid)
        .fetch_optional(&db.pool)
        .await?
        .ok_or(Error::NotFound)?;
    Ok((
        NodeSpec {
            uid,
            endpoint: r.try_get("endpoint")?,
            fragment: r.try_get("fragment")?,
            credential_ref: r.try_get("credential_ref")?,
            ca_ref: r.try_get("ca_ref")?,
        },
        r.try_get("state")?,
        r.try_get("revision")?,
    ))
}
async fn verify_enrolled(db: &Database, uid: Uuid, observed: &[link::Pool]) -> Result<usize> {
    let rows = query("SELECT * FROM mx_origin.storage_pools WHERE node_uid=$1")
        .bind(uid)
        .fetch_all(&db.pool)
        .await?;
    if rows.is_empty() {
        return Err(Error::Conflict(
            "enroll a verified native pool before activating this node",
        ));
    }
    for row in &rows {
        let id: String = row.try_get("pool_id")?;
        let generation: i64 = row.try_get("generation")?;
        let k: i32 = row.try_get("data_shards")?;
        let parity: i32 = row.try_get("parity_shards")?;
        let block: i64 = row.try_get("block_bytes")?;
        let pool = observed
            .iter()
            .find(|p| {
                pool_id(p) == id
                    && i64::try_from(p.generation).ok() == Some(generation)
                    && i32::from(p.data_shards) == k
                    && i32::from(p.parity_shards) == parity
                    && i64::from(p.block_bytes) == block
            })
            .ok_or(Error::Conflict(
                "native inspection does not match every enrolled pool identity and geometry",
            ))?;
        db.observe_pool(uid, pool, row.try_get("capacity_bytes")?)
            .await?;
    }
    Ok(rows.len())
}
pub(crate) async fn configure(
    runtime_file: &Path,
    change_file: &Path,
) -> Result<serde_json::Value> {
    let change: Change = serde_json::from_slice(&runtime::read_private(change_file)?)
        .map_err(|_| Error::Configuration("invalid storage configuration; values withheld"))?;
    let db = runtime::open(runtime_file).await?;
    let result = apply(&db, change).await;
    db.close().await;
    result
}
async fn apply(db: &Database, change: Change) -> Result<serde_json::Value> {
    let uid = match &change {
        Change::Enroll { node, .. } | Change::Reconfigure { node, .. } => identifier(&node.uid)?,
        Change::State { node_uid, .. } => identifier(node_uid)?,
    };
    if db.pool.options().get_max_connections() < 2 {
        return Err(Error::Configuration(
            "storage operator configuration needs at least two database connections",
        ));
    }
    // Only infrequent operator changes use this separate session lock. Runtime
    // payloads never acquire it. Closing the dedicated connection always releases
    // ownership, including cancellation/errors; it cannot leak into the pool.
    let mut operator = db.pool.acquire().await?;
    operator.close_on_drop();
    query("SELECT pg_advisory_lock(hashtextextended('origin-storage-operator:'||$1,0))")
        .bind(uid.to_string())
        .execute(&mut *operator)
        .await?;
    let (action, revision, pools) = match change {
        Change::Enroll { node, pools } => {
            let spec = node.spec()?;
            if pools.is_empty()
                || pools.len() > 64
                || pools.iter().any(|p| p.logical_budget_bytes <= 0)
            {
                return Err(Error::Configuration(
                    "enroll 1–64 pools with positive logical-byte budgets",
                ));
            }
            match current(db, uid).await {
                Ok((_, state, _)) if state == "active" => {
                    return Err(Error::Conflict(
                        "drain this node before changing pool enrollment or budgets",
                    ));
                }
                Ok(_) | Err(Error::NotFound) => {}
                Err(e) => return Err(e),
            }
            let observed = inspect(&spec).await?;
            let mut selected = Vec::new();
            let mut seen = std::collections::BTreeSet::new();
            for budget in &pools {
                if !seen.insert((budget.pool_id.clone(), budget.generation)) {
                    return Err(Error::Configuration("a pool budget was selected twice"));
                }
                selected.push(
                    observed
                        .iter()
                        .find(|p| pool_id(p) == budget.pool_id && p.generation == budget.generation)
                        .ok_or(Error::Conflict(
                            "selected pool was not observed on this authenticated native owner",
                        ))?,
                );
            }
            db.register_node(&spec).await?;
            for (pool, budget) in selected.into_iter().zip(&pools) {
                db.observe_pool(uid, pool, budget.logical_budget_bytes)
                    .await?;
            }
            // Enrollment never activates a partially prepared node. Each pool
            // change is idempotent; an interrupted command leaves it non-active.
            ("enroll", current(db, uid).await?.2, pools.len())
        }
        Change::Reconfigure {
            node,
            base_revision,
            old_owner_quiesced,
        } => {
            if !old_owner_quiesced {
                return Err(Error::Configuration(
                    "reconfiguration requires explicit confirmation that the old owner is quiesced",
                ));
            }
            let spec = node.spec()?;
            let observed = inspect(&spec).await?;
            let revision = db
                .reconfigure_node_verified(&spec, base_revision, &observed)
                .await?;
            ("reconfigure", revision, observed.len())
        }
        Change::State {
            base_revision,
            state,
            ..
        } => {
            let (spec, _, revision) = current(db, uid).await?;
            if base_revision != revision {
                return Err(Error::Conflict("node configuration revision changed"));
            }
            let pools = if state == "active" {
                verify_enrolled(db, uid, &inspect(&spec).await?).await?
            } else {
                0
            };
            (
                "state",
                db.set_node_state(uid, base_revision, &state).await?,
                pools,
            )
        }
    };
    drop(operator);
    Ok(
        serde_json::json!({"product":crate::origin::PRODUCT,"action":action,"node_uid":uid.to_string(),"revision":revision,"verified_pool_count":pools,"server_started":false,"production_qualified":false}),
    )
}
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::origin::postgres::{
        setup,
        tests::{config, fixture_root, fresh},
    };
    use serde_json::{Value, json};
    fn private(path: &Path, value: Value) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, value.to_string()).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "requires isolated PostgreSQL and one authenticated native N1 owner"]
    async fn real_postgres_storage_operator_private_configuration_and_revision_fences() {
        let root = fixture_root();
        let (owner, name) = fresh(&root, "storageconfig").await;
        owner.migrate_empty().await.unwrap();
        let role = format!("origin_storageconfig_{}", Uuid::new_v4().simple());
        query(&format!(
            "CREATE ROLE {role} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS"
        ))
        .execute(&owner.pool)
        .await
        .unwrap();
        setup::grant_runtime(&owner, &role).await.unwrap();
        let mut cfg = config(&root, &name);
        cfg.url = cfg.url.replace("user=origin_test", &format!("user={role}"));
        let folder = root.join(format!("storage-config-{}", Uuid::new_v4().simple()));
        std::fs::create_dir(&folder).unwrap();
        let runtime = folder.join("runtime.json");
        let changes = folder.join("storage.json");
        private(
            &runtime,
            json!({"url":cfg.url,"local_plaintext":true,"ca_file":null,"max_connections":2}),
        );
        let uid = Uuid::new_v4().to_string();
        let node = json!({"uid":uid,"endpoint":"n1://127.0.0.1:49241","fragment":"origin-federation-a","credential_ref":"env:ORIGIN_TEST_N1_A","ca_ref":null});
        let spec: Node = serde_json::from_value(node.clone()).unwrap();
        let observed = inspect(&spec.spec().unwrap()).await.unwrap();
        let pool = &observed[0];
        let enrollment = json!({"action":"enroll","node":node,"pools":[{"pool_id":pool_id(pool),"generation":pool.generation,"logical_budget_bytes":67108864}]});
        private(&changes, enrollment.clone());
        let first = configure(&runtime, &changes).await.unwrap();
        assert_eq!(first["revision"], 1);
        assert_eq!(first["verified_pool_count"], 1);
        assert!(!first.to_string().contains("credential"));
        assert_eq!(first, configure(&runtime, &changes).await.unwrap());
        let db = super::runtime::open(&runtime).await.unwrap();
        assert!(matches!(
            db.reserve(Uuid::new_v4(), "before-activation", 1, "text/plain")
                .await,
            Err(Error::NoPlacement)
        ));
        private(
            &changes,
            json!({"action":"state","node_uid":uid,"base_revision":1,"state":"active"}),
        );
        assert_eq!(configure(&runtime, &changes).await.unwrap()["revision"], 2);
        assert!(matches!(
            configure(&runtime, &changes).await,
            Err(Error::Conflict(_))
        ));
        let object = db
            .reserve(Uuid::new_v4(), "explicit-placement", 1, "text/plain")
            .await
            .unwrap();
        assert_eq!(object.node_uid.to_string(), uid);
        db.abandon_unallocated(object.uid, object.revision)
            .await
            .unwrap();
        private(&changes, enrollment);
        assert!(matches!(
            configure(&runtime, &changes).await,
            Err(Error::Conflict(_))
        ));
        private(
            &changes,
            json!({"action":"state","node_uid":uid,"base_revision":2,"state":"draining"}),
        );
        assert_eq!(configure(&runtime, &changes).await.unwrap()["revision"], 3);
        private(
            &changes,
            json!({"action":"reconfigure","node":node,"base_revision":3,"old_owner_quiesced":false}),
        );
        assert!(matches!(
            configure(&runtime, &changes).await,
            Err(Error::Configuration(_))
        ));
        private(
            &changes,
            json!({"action":"reconfigure","node":node,"base_revision":3,"old_owner_quiesced":true}),
        );
        assert_eq!(configure(&runtime, &changes).await.unwrap()["revision"], 4);
        private(
            &changes,
            json!({"action":"state","node_uid":uid,"base_revision":4,"state":"active"}),
        );
        assert_eq!(configure(&runtime, &changes).await.unwrap()["revision"], 5);
        // Same-node concurrent operators are serialized, then re-read revision.
        private(
            &changes,
            json!({"action":"state","node_uid":uid,"base_revision":5,"state":"read_only"}),
        );
        let (one, two) = tokio::join!(configure(&runtime, &changes), configure(&runtime, &changes));
        assert_eq!(
            [one.is_ok(), two.is_ok()]
                .into_iter()
                .filter(|v| *v)
                .count(),
            1
        );
        assert_eq!(current(&db, identifier(&uid).unwrap()).await.unwrap().2, 6);
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&changes, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(
            configure(&runtime, &changes).await,
            Err(Error::Configuration(_))
        ));
        let symlink = folder.join("linked.json");
        std::os::unix::fs::symlink(&runtime, &symlink).unwrap();
        assert!(matches!(
            super::runtime::open(&symlink).await,
            Err(Error::Configuration(_))
        ));
        private(
            &changes,
            json!({"action":"state","node_uid":uid,"base_revision":6,"state":"offline","secret":"must not be accepted"}),
        );
        assert!(matches!(
            configure(&runtime, &changes).await,
            Err(Error::Configuration(_))
        ));
        assert_eq!(current(&db, identifier(&uid).unwrap()).await.unwrap().2, 6);
        eprintln!(
            "Origin explicit storage configuration passed: owner-only files, DML-only role, authenticated pool enrollment/replay, non-active preparation, explicit activation, revision races, quiesced-owner acknowledgement, verified reconfiguration and symlink/unknown-field refusal. Retained {name}; no system service or native storage roots changed."
        );
        db.close().await;
        owner.close().await;
    }
}
