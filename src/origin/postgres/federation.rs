//! Durable placement and lifecycle APIs. No native I/O inside transactions.
use super::{Database, Error, Result, query};
use crate::origin::link;
use sqlx_core::{row::Row, transaction::Transaction};
use sqlx_postgres::{PgRow, Postgres};
use uuid::Uuid;

pub(crate) struct NodeSpec {
    pub uid: Uuid,
    pub endpoint: String,
    pub fragment: String,
    pub credential_ref: String,
    pub ca_ref: Option<String>,
}
impl NodeSpec {
    pub(super) fn validate(&self) -> Result<()> {
        let address = n1_native_client::parse_native_address(&self.endpoint)
            .map_err(|_| Error::Configuration("invalid N1 native endpoint"))?;
        if !address.tls && !matches!(address.host.as_str(), "127.0.0.1" | "::1") {
            return Err(Error::Configuration("remote N1 requires verified TLS"));
        }
        let reference = self
            .credential_ref
            .strip_prefix("env:")
            .filter(|s| !s.is_empty());
        if !text(&self.fragment, 200)
            || reference.is_none_or(|s| {
                !s.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            })
            || self
                .ca_ref
                .as_ref()
                .is_some_and(|s| !std::path::Path::new(s).is_absolute() || !text(s, 4096))
        {
            return Err(Error::Configuration(
                "node requires a fragment, env:SECRET_NAME reference and optional absolute CA path",
            ));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Object {
    pub uid: Uuid,
    pub operation_uid: Uuid,
    pub logical_key: String,
    pub size: i64,
    pub content_type: String,
    pub node_uid: Uuid,
    pub pool_id: String,
    pub generation: i64,
    pub link_key: Option<String>,
    pub part_bytes: Option<i64>,
    pub state: String,
    pub revision: i64,
}
impl Object {
    fn row(row: PgRow) -> Result<Self> {
        Ok(Self {
            uid: row.try_get("uid")?,
            operation_uid: row.try_get("operation_uid")?,
            logical_key: row.try_get("logical_key")?,
            size: row.try_get("total_bytes")?,
            content_type: row.try_get("content_type")?,
            node_uid: row.try_get("node_uid")?,
            pool_id: row.try_get("pool_id")?,
            generation: row.try_get("generation")?,
            link_key: row.try_get("link_key")?,
            part_bytes: row.try_get("part_bytes")?,
            state: row.try_get("state")?,
            revision: row.try_get("revision")?,
        })
    }
}
#[derive(Debug, Clone)]
pub(crate) struct Claim {
    pub object_uid: Uuid,
    pub owner: Uuid,
    pub fence: i64,
}
pub(crate) struct Route {
    pub object: Object,
    pub endpoint: String,
    pub fragment: String,
    pub credential_ref: String,
    pub ca_ref: Option<String>,
    pub node_state: String,
}
fn text(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}
fn pool_id(pool: &link::Pool) -> String {
    pool.id.0.iter().map(|b| format!("{b:02x}")).collect()
}
fn checked_claim(seconds: i32) -> Result<()> {
    if !(1..=300).contains(&seconds) {
        Err(Error::Configuration("worker leases must be 1–300 seconds"))
    } else {
        Ok(())
    }
}
async fn locked(tx: &mut Transaction<'_, Postgres>, uid: Uuid) -> Result<Object> {
    Object::row(
        query("SELECT * FROM mx_origin.objects WHERE uid=$1 FOR UPDATE")
            .bind(uid)
            .fetch_one(&mut **tx)
            .await?,
    )
}
async fn validate_claim(tx: &mut Transaction<'_, Postgres>, c: &Claim) -> Result<()> {
    let exists = query("SELECT uid FROM mx_origin.objects WHERE uid=$1 AND lease_owner=$2 AND fence=$3 AND lease_until>clock_timestamp()")
        .bind(c.object_uid).bind(c.owner).bind(c.fence).fetch_optional(&mut **tx).await?;
    if exists.is_none() {
        Err(Error::LeaseLost)
    } else {
        Ok(())
    }
}

impl Database {
    /// A registry entry holds secret references only; no fragment secret or token.
    /// Starts draining until an authenticated pool inspection has been recorded.
    pub(crate) async fn register_node(&self, spec: &NodeSpec) -> Result<()> {
        self.require_ready()?;
        spec.validate()?;
        let mut tx = self.pool.begin().await?;
        query("INSERT INTO mx_origin.storage_nodes(uid,endpoint,fragment,credential_ref,ca_ref) VALUES($1,$2,$3,$4,$5) ON CONFLICT(uid) DO NOTHING")
            .bind(spec.uid).bind(&spec.endpoint).bind(&spec.fragment).bind(&spec.credential_ref).bind(&spec.ca_ref).execute(&mut *tx).await?;
        let row=query("SELECT endpoint,fragment,credential_ref,ca_ref FROM mx_origin.storage_nodes WHERE uid=$1").bind(spec.uid).fetch_one(&mut *tx).await?;
        if row.try_get::<String, _>("endpoint")? != spec.endpoint
            || row.try_get::<String, _>("fragment")? != spec.fragment
            || row.try_get::<String, _>("credential_ref")? != spec.credential_ref
            || row.try_get::<Option<String>, _>("ca_ref")? != spec.ca_ref
        {
            return Err(Error::Conflict(
                "node identity already has different endpoint or authentication scope",
            ));
        }
        tx.commit().await?;
        Ok(())
    }
    /// Explicit operator reconfiguration after authenticating the NEW endpoint.
    /// The old endpoint must be quiesced to prevent split brain; pool inspection
    /// alone cannot distinguish a live writable clone. No object owner is changed.
    pub(crate) async fn reconfigure_node_verified(
        &self,
        spec: &NodeSpec,
        revision: i64,
        observed: &[link::Pool],
    ) -> Result<i64> {
        self.require_ready()?;
        spec.validate()?;
        let mut tx = self.pool.begin().await?;
        let node = query(
            "SELECT state,revision,fragment FROM mx_origin.storage_nodes WHERE uid=$1 FOR UPDATE",
        )
        .bind(spec.uid)
        .fetch_one(&mut *tx)
        .await?;
        if node.try_get::<i64, _>("revision")? != revision
            || node.try_get::<String, _>("state")? == "active"
            || node.try_get::<String, _>("fragment")? != spec.fragment
        {
            return Err(Error::Conflict(
                "node must be non-active at its current revision and retain the same fragment scope",
            ));
        }
        let pools=query("SELECT pool_id,generation,data_shards,parity_shards,block_bytes FROM mx_origin.storage_pools WHERE node_uid=$1")
            .bind(spec.uid).fetch_all(&mut *tx).await?;
        if pools.is_empty() {
            return Err(Error::Conflict("node has no established pool identity"));
        }
        for row in pools {
            let id: String = row.try_get("pool_id")?;
            let generation: i64 = row.try_get("generation")?;
            let k: i32 = row.try_get("data_shards")?;
            let p: i32 = row.try_get("parity_shards")?;
            let block: i64 = row.try_get("block_bytes")?;
            if !observed.iter().any(|o| {
                pool_id(o) == id
                    && o.generation == generation as u64
                    && i32::from(o.data_shards) == k
                    && i32::from(o.parity_shards) == p
                    && i64::from(o.block_bytes) == block
            }) {
                return Err(Error::Conflict(
                    "new endpoint does not match every enrolled pool identity and geometry",
                ));
            }
        }
        let row=query("UPDATE mx_origin.storage_nodes SET endpoint=$2,credential_ref=$3,ca_ref=$4,revision=revision+1 WHERE uid=$1 RETURNING revision")
            .bind(spec.uid).bind(&spec.endpoint).bind(&spec.credential_ref).bind(&spec.ca_ref).fetch_one(&mut *tx).await?;
        // Changing an endpoint must not inherit the previous health observation.
        query("UPDATE mx_origin.storage_pools SET verified_at='epoch' WHERE node_uid=$1")
            .bind(spec.uid)
            .execute(&mut *tx)
            .await?;
        let revision = row.try_get("revision")?;
        tx.commit().await?;
        Ok(revision)
    }
    /// Call only with an authenticated native inspection. Budget is an operator
    /// logical-byte ceiling, NOT discovered physical capacity or free inodes.
    pub(crate) async fn observe_pool(
        &self,
        node: Uuid,
        pool: &link::Pool,
        budget: i64,
    ) -> Result<()> {
        self.require_ready()?;
        if budget <= 0
            || pool.generation == 0
            || pool.generation > i64::MAX as u64
            || pool.data_shards == 0
            || pool.block_bytes == 0
        {
            return Err(Error::Configuration(
                "invalid pool geometry or logical allocation budget",
            ));
        }
        let changed=query("INSERT INTO mx_origin.storage_pools(node_uid,pool_id,generation,data_shards,parity_shards,block_bytes,sealed,capacity_bytes) VALUES($1,$2,$3,$4,$5,$6,$7,$8)
          ON CONFLICT(node_uid,pool_id,generation) DO UPDATE SET sealed=EXCLUDED.sealed, verified_at=clock_timestamp(),capacity_bytes=EXCLUDED.capacity_bytes
          WHERE storage_pools.data_shards=EXCLUDED.data_shards AND storage_pools.parity_shards=EXCLUDED.parity_shards AND storage_pools.block_bytes=EXCLUDED.block_bytes")
            .bind(node).bind(pool_id(pool)).bind(pool.generation as i64).bind(i32::from(pool.data_shards)).bind(i32::from(pool.parity_shards))
            .bind(i64::from(pool.block_bytes)).bind(pool.sealed).bind(budget).execute(&self.pool).await?.rows_affected();
        if changed != 1 {
            return Err(Error::Conflict("an enrolled pool's geometry cannot change"));
        }
        Ok(())
    }
    pub(crate) async fn set_node_state(
        &self,
        node: Uuid,
        revision: i64,
        state: &str,
    ) -> Result<i64> {
        self.require_ready()?;
        if !matches!(state, "active" | "draining" | "read_only" | "offline") {
            return Err(Error::Configuration("invalid storage node state"));
        }
        let row=query("UPDATE mx_origin.storage_nodes SET state=$1,revision=revision+1 WHERE uid=$2 AND revision=$3 RETURNING revision")
            .bind(state).bind(node).bind(revision).fetch_optional(&self.pool).await?;
        row.ok_or(Error::Conflict("node configuration revision changed"))?
            .try_get("revision")
            .map_err(Into::into)
    }
    pub(crate) async fn get_object(&self, uid: Uuid) -> Result<Object> {
        self.require_ready()?;
        Object::row(
            query("SELECT * FROM mx_origin.objects WHERE uid=$1")
                .bind(uid)
                .fetch_one(&self.pool)
                .await?,
        )
    }
    /// Same operation ID + fingerprint replays its ORIGINAL placement. Never
    /// silently reroute an allocated or ambiguous operation to a different node.
    pub(crate) async fn reserve(
        &self,
        operation: Uuid,
        logical: &str,
        size: i64,
        mime: &str,
    ) -> Result<Object> {
        self.reserve_object(operation, logical, size, mime, None).await
    }

    pub(crate) async fn reserve_payload(
        &self,
        operation: Uuid,
        logical: &str,
        size: i64,
        mime: &str,
        digest: &str,
    ) -> Result<Object> {
        self.reserve_object(operation, logical, size, mime, Some(digest))
            .await
    }

    async fn reserve_object(
        &self,
        operation: Uuid,
        logical: &str,
        size: i64,
        mime: &str,
        digest: Option<&str>,
    ) -> Result<Object> {
        self.require_ready()?;
        if size < 0 || !text(logical, 4096) || !text(mime, 200) {
            return Err(Error::Configuration("invalid immutable object reservation"));
        }
        let mut tx = self.pool.begin().await?;
        // Per-operation, not a global writer lock. Prevents two application
        // instances from reserving budget twice for an identical request.
        let lock = i64::from_be_bytes(operation.as_bytes()[..8].try_into().expect("UUID prefix"));
        query("SELECT pg_advisory_xact_lock($1)")
            .bind(lock)
            .execute(&mut *tx)
            .await?;
        if let Some(row) = query("SELECT * FROM mx_origin.objects WHERE operation_uid=$1")
            .bind(operation)
            .fetch_optional(&mut *tx)
            .await?
        {
            let object = Object::row(row)?;
            if object.logical_key != logical || object.size != size || object.content_type != mime {
                return Err(Error::Conflict("operation ID belongs to different content"));
            }
            if let Some(digest) = digest {
                Self::bind_payload(&mut tx, object.uid, digest).await?;
            }
            tx.commit().await?;
            return Ok(object);
        }
        // Lock the selected budget and registry state. Concurrent draining and
        // reservations linearize at this transaction, never a cached free-space guess.
        let writable = "FROM mx_origin.storage_pools p JOIN mx_origin.storage_nodes n ON n.uid=p.node_uid
          WHERE n.state='active' AND NOT p.sealed AND p.verified_at>clock_timestamp()-interval '90 seconds'";
        let placement=format!("SELECT p.node_uid,p.pool_id,p.generation {writable}
          AND $1<=p.capacity_bytes-p.committed_bytes-p.reserved_bytes
          ORDER BY (p.reserved_bytes::numeric+p.committed_bytes)/p.capacity_bytes,p.node_uid,p.pool_id
          LIMIT 1");
        // Prefer an eligible budget that is not already serving a reservation.
        // Otherwise concurrent ORDER BY snapshots all queue behind one pool
        // while another independent owner is idle. SKIP LOCKED is a preference,
        // not a false 'no capacity' result: retain bounded ordinary waiting when
        // every eligible budget is momentarily locked. Budget changes do not
        // change the key, so they remain compatible with foreign-key checks.
        let reserve = |locking: &str| format!(
            "WITH selected AS ({placement} {locking}),
             charged AS (
                UPDATE mx_origin.storage_pools p SET reserved_bytes=p.reserved_bytes+$1
                FROM selected s WHERE (p.node_uid,p.pool_id,p.generation)=(s.node_uid,s.pool_id,s.generation)
                  AND $1<=p.capacity_bytes-p.committed_bytes-p.reserved_bytes
                RETURNING p.node_uid,p.pool_id,p.generation
             ), created AS (
                INSERT INTO mx_origin.objects(uid,operation_uid,logical_key,total_bytes,content_type,node_uid,pool_id,generation)
                SELECT $2,$3,$4,$1,$5,node_uid,pool_id,generation FROM charged RETURNING *
             ), bound AS (
                INSERT INTO mx_origin.object_payloads(object_uid,sha256)
                SELECT uid,$6 FROM created WHERE $6::text IS NOT NULL
             )
             SELECT * FROM created"
        );
        let uid = Uuid::new_v4();
        let mut row = None;
        for locking in [
            "FOR NO KEY UPDATE OF p SKIP LOCKED FOR SHARE OF n",
            "FOR NO KEY UPDATE OF p FOR SHARE OF n",
        ] {
            row = query(&reserve(locking))
                .bind(size).bind(uid).bind(operation).bind(logical).bind(mime).bind(digest)
                .fetch_optional(&mut *tx).await?;
            if row.is_some() {
                break;
            }
        }
        let Some(row) = row else {
            let remaining: Option<i64> = query(&format!(
                "SELECT max(p.capacity_bytes-p.committed_bytes-p.reserved_bytes) {writable}"
            ))
            .fetch_one(&mut *tx)
            .await?
            .try_get(0)?;
            return Err(match remaining {
                Some(available) if available < size => Error::StorageCapacity {
                    requested: size,
                    available,
                },
                _ => Error::NoPlacement,
            });
        };
        let object = Object::row(row)?;
        tx.commit().await?;
        Ok(object)
    }
    /// Only reserved objects may initiate allocation. An allocating object with
    /// a lost reply is held for explicit reconciliation, never re-initialized.
    pub(crate) async fn begin_allocation(
        &self,
        uid: Uuid,
        owner: Uuid,
        seconds: i32,
    ) -> Result<Claim> {
        self.require_ready()?;
        checked_claim(seconds)?;
        let row=query("UPDATE mx_origin.objects SET state='allocating',lease_owner=$2,lease_until=clock_timestamp()+make_interval(secs=>$3),fence=fence+1,revision=revision+1 WHERE uid=$1 AND state='reserved' RETURNING fence")
            .bind(uid).bind(owner).bind(seconds as f64).fetch_optional(&self.pool).await?.ok_or(Error::Conflict("allocation has already begun; reconcile its original identity"))?;
        Ok(Claim {
            object_uid: uid,
            owner,
            fence: row.try_get("fence")?,
        })
    }
    /// Safe only BEFORE upload.init can have been sent. Ambiguous allocating
    /// objects deliberately have no automatic budget-release/reassignment path.
    pub(crate) async fn abandon_unallocated(&self, uid: Uuid, revision: i64) -> Result<()> {
        self.require_ready()?;
        let changed=query("UPDATE mx_origin.objects SET state='abandoned',revision=revision+1 WHERE uid=$1 AND revision=$2 AND state='reserved'")
            .bind(uid).bind(revision).execute(&self.pool).await?.rows_affected();
        if changed != 1 {
            return Err(Error::Conflict(
                "only an unallocated reservation can be abandoned",
            ));
        }
        Ok(())
    }
    /// Persist replies even after lease loss; workers may not send any payload
    /// until this method accepts their still-current claim.
    pub(crate) async fn accept_allocation(
        &self,
        c: &Claim,
        upload: &link::Upload,
    ) -> Result<Object> {
        self.require_ready()?;
        let identity = n1_link::ObjectKey::inspect(&upload.object_key)
            .map_err(|_| Error::Conflict("malformed LINK allocation"))?;
        let mut tx = self.pool.begin().await?;
        let object = locked(&mut tx, c.object_uid).await?;
        let pool=query("SELECT data_shards,block_bytes FROM mx_origin.storage_pools WHERE node_uid=$1 AND pool_id=$2 AND generation=$3")
            .bind(object.node_uid).bind(&object.pool_id).bind(object.generation).fetch_one(&mut *tx).await?;
        let stripe = pool.try_get::<i32, _>("data_shards")? as u64
            * pool.try_get::<i64, _>("block_bytes")? as u64;
        let id: String = identity.pool.0.iter().map(|b| format!("{b:02x}")).collect();
        if id != object.pool_id
            || identity.generation != object.generation as u64
            || upload.total_bytes != object.size as u64
            || !upload.durable
            || upload.part_bytes == 0
            || upload.part_bytes > 1_073_741_824
            || !upload.part_bytes.is_multiple_of(stripe)
            || upload.parts != upload.total_bytes.div_ceil(upload.part_bytes)
            || upload.parts > 16_777_216
        {
            return Err(Error::Conflict(
                "LINK allocation differs from the reserved node/pool/geometry",
            ));
        }
        query("INSERT INTO mx_origin.allocation_observations(object_uid,link_key,part_bytes) VALUES($1,$2,$3) ON CONFLICT(link_key) DO NOTHING")
            .bind(object.uid).bind(&upload.object_key).bind(upload.part_bytes as i64).execute(&mut *tx).await?;
        if let Err(error) = validate_claim(&mut tx, c).await {
            tx.commit().await?;
            return Err(error);
        }
        if object.link_key.as_deref() == Some(&upload.object_key)
            && object.part_bytes == Some(upload.part_bytes as i64)
        {
            tx.commit().await?;
            return Ok(object);
        }
        if object.state != "allocating" {
            tx.commit().await?;
            return Err(Error::Conflict(
                "allocation already accepted or object lifecycle changed",
            ));
        }
        let row=query("UPDATE mx_origin.objects SET state='allocated',link_key=$2,part_bytes=$3,revision=revision+1 WHERE uid=$1 RETURNING *")
            .bind(object.uid).bind(&upload.object_key).bind(upload.part_bytes as i64).fetch_one(&mut *tx).await?;
        let object = Object::row(row)?;
        tx.commit().await?;
        Ok(object)
    }
    pub(crate) async fn resume_upload(
        &self,
        uid: Uuid,
        owner: Uuid,
        seconds: i32,
    ) -> Result<Claim> {
        self.require_ready()?;
        checked_claim(seconds)?;
        let row=query("UPDATE mx_origin.objects SET lease_owner=$2,lease_until=clock_timestamp()+make_interval(secs=>$3),fence=fence+1 WHERE uid=$1 AND state='allocated' AND (lease_until IS NULL OR lease_until<=clock_timestamp()) RETURNING fence")
            .bind(uid).bind(owner).bind(seconds as f64).fetch_optional(&self.pool).await?.ok_or(Error::LeaseLost)?;
        Ok(Claim {
            object_uid: uid,
            owner,
            fence: row.try_get("fence")?,
        })
    }
    pub(crate) async fn renew_upload(&self, c: &Claim, seconds: i32) -> Result<()> {
        self.require_ready()?;
        checked_claim(seconds)?;
        let changed=query("UPDATE mx_origin.objects SET lease_until=clock_timestamp()+make_interval(secs=>$4) WHERE uid=$1 AND lease_owner=$2 AND fence=$3 AND lease_until>clock_timestamp() AND state IN ('allocating','allocated')")
            .bind(c.object_uid).bind(c.owner).bind(c.fence).bind(seconds as f64).execute(&self.pool).await?.rows_affected();
        if changed != 1 {
            return Err(Error::LeaseLost);
        }
        Ok(())
    }
    pub(crate) async fn acknowledge_part(&self, c: &Claim, index: i64, digest: &str) -> Result<()> {
        self.require_ready()?;
        if index < 0
            || digest.len() != 64
            || !digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(Error::Configuration("invalid part receipt"));
        }
        let mut tx = self.pool.begin().await?;
        let object = locked(&mut tx, c.object_uid).await?;
        validate_claim(&mut tx, c).await?;
        if object.state != "allocated" {
            return Err(Error::Conflict("object no longer accepts part receipts"));
        }
        Self::record_part_receipt(&mut tx, object.uid, index, digest).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn record_part_receipt(
        tx: &mut Transaction<'_, Postgres>,
        uid: Uuid,
        index: i64,
        digest: &str,
    ) -> Result<()> {
        query("INSERT INTO mx_origin.part_receipts VALUES($1,$2,$3) ON CONFLICT(object_uid,part_index) DO NOTHING")
            .bind(uid).bind(index).bind(digest).execute(&mut **tx).await?;
        let previous: String = query(
            "SELECT sha256 FROM mx_origin.part_receipts WHERE object_uid=$1 AND part_index=$2",
        )
        .bind(uid)
        .bind(index)
        .fetch_one(&mut **tx)
        .await?
        .try_get("sha256")?;
        if previous != digest {
            return Err(Error::Conflict("part retry contains different bytes"));
        }
        Ok(())
    }

    /// Call only after native finalize confirms the EXACT key and size. The
    /// optional first business reference commits in this same transaction.
    pub(crate) async fn publish(
        &self,
        c: &Claim,
        key: &str,
        size: i64,
        first_ref: Option<(&str, &str)>,
    ) -> Result<Object> {
        self.publish_confirmed(c, key, size, first_ref, None).await
    }

    pub(crate) async fn publish_single_part(
        &self,
        c: &Claim,
        key: &str,
        size: i64,
        first_ref: Option<(&str, &str)>,
        sha256: &str,
    ) -> Result<Object> {
        self.publish_confirmed(c, key, size, first_ref, Some(sha256))
            .await
    }

    async fn publish_confirmed(
        &self,
        c: &Claim,
        key: &str,
        size: i64,
        first_ref: Option<(&str, &str)>,
        single_receipt: Option<&str>,
    ) -> Result<Object> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let object = locked(&mut tx, c.object_uid).await?;
        if object.link_key.as_deref() != Some(key) || object.size != size {
            return Err(Error::Conflict("finalized object identity or size differs"));
        }
        if let Some((kind, uid)) = first_ref {
            if !text(kind, 100) || !text(uid, 200) {
                return Err(Error::Configuration("invalid owner reference"));
            }
        }
        if object.state != "ready" {
            validate_claim(&mut tx, c).await?;
            if object.state != "allocated" {
                return Err(Error::Conflict("object cannot be published"));
            }
            if let Some(digest) = single_receipt {
                if size <= 0 || object.part_bytes.is_none_or(|part_bytes| size > part_bytes) {
                    return Err(Error::Identity);
                }
                Self::record_part_receipt(&mut tx, object.uid, 0, digest).await?;
            }
            query("UPDATE mx_origin.objects SET state='ready',revision=revision+1,lease_owner=NULL,lease_until=NULL WHERE uid=$1")
                .bind(object.uid).execute(&mut *tx).await?;
        } else if let Some((kind, owner)) = first_ref {
            let previous=query("SELECT object_uid FROM mx_origin.object_references WHERE object_uid=$1 AND owner_kind=$2 AND owner_uid=$3")
                .bind(object.uid).bind(kind).bind(owner).fetch_optional(&mut *tx).await?;
            if previous.is_none() {
                return Err(Error::Conflict(
                    "publication replay cannot add a different owner reference",
                ));
            }
        }
        if let Some((kind, uid)) = first_ref {
            query(
                "INSERT INTO mx_origin.object_references VALUES($1,$2,$3) ON CONFLICT DO NOTHING",
            )
            .bind(object.uid)
            .bind(kind)
            .bind(uid)
            .execute(&mut *tx)
            .await?;
        }
        let object = locked(&mut tx, object.uid).await?;
        tx.commit().await?;
        Ok(object)
    }
    #[cfg(test)]
    pub(crate) async fn add_reference(&self, uid: Uuid, kind: &str, owner: &str) -> Result<()> {
        self.require_ready()?;
        if !text(kind, 100) || !text(owner, 200) {
            return Err(Error::Configuration("invalid owner reference"));
        }
        query("INSERT INTO mx_origin.object_references VALUES($1,$2,$3) ON CONFLICT DO NOTHING")
            .bind(uid)
            .bind(kind)
            .bind(owner)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
    #[cfg(test)]
    pub(crate) async fn remove_reference(&self, uid: Uuid, kind: &str, owner: &str) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        locked(&mut tx, uid).await?;
        query("DELETE FROM mx_origin.object_references WHERE object_uid=$1 AND owner_kind=$2 AND owner_uid=$3")
            .bind(uid).bind(kind).bind(owner).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
    #[cfg(test)]
    /// Persistent conservative pin: it does NOT expire on worker lease expiry.
    /// Recovery must resolve crashed readers/backups before explicitly releasing.
    pub(crate) async fn pin(&self, uid: Uuid, kind: &str) -> Result<Uuid> {
        self.require_ready()?;
        if !matches!(kind, "reader" | "backup") {
            return Err(Error::Configuration("invalid retention pin"));
        }
        let pin = Uuid::new_v4();
        query("INSERT INTO mx_origin.retention_pins VALUES($1,$2,$3)")
            .bind(pin)
            .bind(uid)
            .bind(kind)
            .execute(&self.pool)
            .await?;
        Ok(pin)
    }
    pub(crate) async fn unpin(&self, pin: Uuid) -> Result<()> {
        self.require_ready()?;
        query("DELETE FROM mx_origin.retention_pins WHERE pin_uid=$1")
            .bind(pin)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
    #[cfg(test)]
    pub(crate) async fn retire(&self, uid: Uuid, revision: i64) -> Result<()> {
        self.require_ready()?;
        let changed=query("UPDATE mx_origin.objects SET state='retiring',revision=revision+1 WHERE uid=$1 AND state='ready' AND revision=$2")
            .bind(uid).bind(revision).execute(&self.pool).await?.rows_affected();
        if changed != 1 {
            return Err(Error::Conflict("object revision or lifecycle changed"));
        }
        Ok(())
    }
    pub(crate) async fn claim_purge(&self, owner: Uuid, seconds: i32) -> Result<Option<Claim>> {
        self.require_ready()?;
        checked_claim(seconds)?;
        let row=query("WITH candidate AS (SELECT object_uid FROM mx_origin.purge_jobs WHERE next_attempt_at<=clock_timestamp() AND (lease_until IS NULL OR lease_until<=clock_timestamp()) ORDER BY next_attempt_at,object_uid LIMIT 1 FOR UPDATE SKIP LOCKED)
          UPDATE mx_origin.purge_jobs j SET lease_owner=$1,lease_until=clock_timestamp()+make_interval(secs=>$2),fence=j.fence+1 FROM candidate c WHERE j.object_uid=c.object_uid RETURNING j.object_uid,j.fence")
            .bind(owner).bind(seconds as f64).fetch_optional(&self.pool).await?;
        row.map(|r| {
            Ok(Claim {
                object_uid: r.try_get("object_uid")?,
                owner,
                fence: r.try_get("fence")?,
            })
        })
        .transpose()
    }
    /// Retains node/key/job until N1 acknowledges this exact purge. Never infer
    /// success from a node outage or discard a job because a lease expired.
    pub(crate) async fn acknowledge_purge(&self, c: &Claim, node: Uuid, key: &str) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let object = locked(&mut tx, c.object_uid).await?;
        if object.node_uid != node || object.link_key.as_deref() != Some(key) {
            return Err(Error::Conflict(
                "purge reply belongs to a different owner or key",
            ));
        }
        if object.state == "purged" {
            tx.commit().await?;
            return Ok(());
        }
        let claimed=query("SELECT object_uid FROM mx_origin.purge_jobs WHERE object_uid=$1 AND lease_owner=$2 AND fence=$3 AND lease_until>clock_timestamp() FOR UPDATE")
            .bind(object.uid).bind(c.owner).bind(c.fence).fetch_optional(&mut *tx).await?;
        if claimed.is_none() {
            return Err(Error::LeaseLost);
        }
        query("UPDATE mx_origin.objects SET state='purged',revision=revision+1 WHERE uid=$1 AND state='retiring'").bind(object.uid).execute(&mut *tx).await?;
        query("DELETE FROM mx_origin.retirement_candidates WHERE object_uid=$1")
            .bind(object.uid)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
    /// Route lookup is INTERNAL, not authorization. Caller must authorize the
    /// business reference and retain a read pin before exposing/streaming bytes.
    /// Draining/offline does not erase or redirect ownership.
    pub(crate) async fn route(&self, uid: Uuid) -> Result<Route> {
        self.require_ready()?;
        let row=query("SELECT o.*,n.endpoint,n.fragment,n.credential_ref,n.ca_ref,n.state AS node_state FROM mx_origin.objects o JOIN mx_origin.storage_nodes n ON n.uid=o.node_uid WHERE o.uid=$1")
            .bind(uid).fetch_one(&self.pool).await?;
        let endpoint = row.try_get("endpoint")?;
        let fragment = row.try_get("fragment")?;
        let credential_ref = row.try_get("credential_ref")?;
        let ca_ref = row.try_get("ca_ref")?;
        let node_state = row.try_get("node_state")?;
        Ok(Route {
            object: Object::row(row)?,
            endpoint,
            fragment,
            credential_ref,
            ca_ref,
            node_state,
        })
    }
}
