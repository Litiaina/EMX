//! Shared live delivery authority. No process-local tickets, cursor history or
//! presence; ephemeral sockets are clients of this durable PostgreSQL outbox.
use super::{
    Database, Error, Result,
    accounts::{actor, read_actor},
    modules::{can, event},
    query, schema,
};
use crate::{api::mx::privacy, middleware::auth::Claims};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::Postgres;
use uuid::Uuid;

pub(crate) struct LiveIdentity {
    pub claims: Claims,
    pub name: String,
}
pub(crate) struct LivePage {
    pub messages: Vec<Value>,
    pub through: i64,
    pub latest: i64,
    pub resync: bool,
}
// Filter private recipients and current record/module scope BEFORE paging. A
// user must not scan another department's entire public record stream in Rust.
const PAGE_SCOPE: &str = r#"
 AND e.kind NOT IN ('message.notice','file.notice','notification.queued')
 AND (e.payload->>'channel_uid' IS NULL OR e.kind='channel.member_removed'
 OR (e.kind='call.participant.left' AND e.recipient_uid=$2 AND e.payload->>'user_uid'=$2) OR EXISTS(
 SELECT FROM mx_workspace.channel_members cm WHERE cm.channel_uid=e.payload->>'channel_uid' AND cm.user_uid=$2))
 AND (e.payload->>'module_uid' IS NULL OR EXISTS(
 SELECT FROM mx_workspace.modules m WHERE m.uid=e.payload->>'module_uid' AND m.active
 AND ($3=0 OR EXISTS(SELECT FROM mx_workspace.module_permissions p
 JOIN mx_workspace.module_account_permissions g ON g.module_uid=p.module_uid AND g.user_uid=$2
 WHERE p.module_uid=m.uid AND p.access_level=$3 AND p.can_read AND g.can_read
 AND (e.payload->>'attachment_field_uid' IS NULL OR (p.can_attachments AND g.can_attachments))))))
 AND (e.payload->>'record_uid' IS NULL OR EXISTS(
 SELECT FROM mx_workspace.records r JOIN mx_workspace.modules m ON m.uid=r.module_uid
 WHERE r.uid=e.payload->>'record_uid' AND r.module_uid=e.payload->>'module_uid'
 AND ($3=0 OR coalesce(m.config->>'record_visibility','module')='module' OR r.creator_uid=$2)
 AND (e.payload->>'attachment_field_uid' IS NULL OR EXISTS(
 SELECT FROM mx_workspace.fields f WHERE f.uid=e.payload->>'attachment_field_uid' AND f.module_uid=r.module_uid
 AND ($3=0 OR coalesce(f.config->>'access_scope','module')='module'
 OR (f.config->>'access_scope'='creator' AND r.creator_uid=$2))))))
"#;
fn access_name(level: i64) -> &'static str {
    match level {
        0 => "Administrator",
        1 => "Manager",
        2 => "Editor",
        3 => "Viewer",
        _ => "Unknown",
    }
}
pub(crate) fn hello(identity: &LiveIdentity, sequence: i64) -> Value {
    json!({"type":"live.ready","sequence":sequence,"at":chrono::Utc::now().timestamp_millis(),"actor_uid":null,"payload":{"uid":identity.claims.uid,"name":identity.name,"access_level":identity.claims.access_level,"access_name":access_name(identity.claims.access_level),"heartbeat_ms":20000,"stale_after_ms":65000}})
}

async fn authorized(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    kind: &str,
    payload: &Value,
) -> Result<Option<Value>> {
    if kind.starts_with("call.") {
        return super::calls::live_payload(tx, claims, kind, payload).await;
    }
    if kind == "file.sharing.changed" {
        return Ok(Some(json!({"channel_uid":payload["channel_uid"]})));
    }
    if matches!(
        kind,
        "file.browser_policy.changed" | "file.browser_access.changed"
    ) {
        return Ok(Some(json!({"requires_refresh":true})));
    }
    if kind == "notification.created" {
        let Some(uid) = payload["uid"].as_str() else {
            return Err(Error::Identity);
        };
        return super::notifications::live_notification(tx, claims, uid).await;
    }
    if matches!(
        kind,
        "notification.read"
            | "notification.read_all"
            | "notification.context_read"
            | "preferences.updated"
            | "module.access.changed"
    ) {
        return Ok(Some(payload.clone()));
    }
    if matches!(
        kind,
        "deployment.updated" | "presence.changed" | "dashboard.updated"
    ) {
        return Ok(Some(json!({})));
    }
    if kind == "profile.updated" {
        // Public account identity refresh, never carry an arbitrary event body.
        let Some(uid) = payload["uid"].as_str() else {
            return Ok(None);
        };
        return Ok(Some(
            json!({"uid":uid,"profile_photo_updated_at":payload["profile_photo_updated_at"]}),
        ));
    }
    if let Some(channel) = payload["channel_uid"].as_str() {
        if !matches!(
            kind,
            "channel.created"
                | "channel.updated"
                | "channel.member_added"
                | "channel.member_updated"
                | "channel.member_removed"
                | "channel.read"
                | "message.created"
                | "message.updated"
                | "message.deleted"
                | "file.shared"
        ) {
            return Ok(None);
        }
        if kind!="channel.member_removed" && query("SELECT user_uid FROM mx_workspace.channel_members WHERE channel_uid=$1 AND user_uid=$2").bind(channel).bind(&claims.uid).fetch_optional(&mut **tx).await?.is_none(){return Ok(None);}
        let mut safe = json!({"channel_uid":channel});
        for key in ["uid", "user_uid", "read_state"] {
            if let Some(v) = payload.get(key) {
                safe[key] = v.clone();
            }
        }
        return Ok(Some(safe));
    }
    let Some(module) = payload["module_uid"].as_str() else {
        return Ok(None);
    };
    if !can(tx, claims, module, "read").await? {
        return Ok(None);
    }
    if kind.starts_with("books.") && !can(tx, claims, module, "report").await? {
        return Ok(None);
    }
    let mut safe = json!({"module_uid":module});
    if let Some(record) = payload["record_uid"].as_str() {
        let r=query("SELECT creator_uid,deleted_at FROM mx_workspace.records WHERE uid=$1 AND module_uid=$2").bind(record).bind(module).fetch_optional(&mut **tx).await?;
        let Some(r) = r else {
            return Ok(None);
        };
        let creator: String = r.try_get("creator_uid")?;
        let config: Value = query("SELECT config FROM mx_workspace.modules WHERE uid=$1")
            .bind(module)
            .fetch_one(&mut **tx)
            .await?
            .try_get::<Json<Value>, _>("config")?
            .0;
        if claims.access_level != 0
            && config["record_visibility"] == "creator"
            && creator != claims.uid
        {
            return Ok(None);
        }
        if let Some(field) = payload["attachment_field_uid"].as_str() {
            if !can(tx, claims, module, "attachments").await? {
                return Ok(None);
            }
            let fields = schema::fields(tx, module, true).await?;
            if !fields.iter().any(|f| {
                f.uid == field
                    && privacy::field_allowed(f, creator == claims.uid, claims.access_level)
            }) {
                return Ok(None);
            }
            safe["attachment_field_uid"] = json!(field);
            if let Some(uid) = payload["attachment_uid"].as_str() {
                safe["attachment_uid"] = json!(uid);
            }
        }
        safe["record_uid"] = json!(record);
    }
    Ok(Some(safe))
}
impl Database {
    pub(crate) fn watch_live(
        &self,
        uid: &str,
    ) -> (
        tokio::sync::watch::Receiver<i64>,
        tokio::sync::watch::Receiver<i64>,
    ) {
        self.live_signals.subscribe(uid)
    }
    /// One bounded connection per instance; wake-ups contain no event bodies.
    /// Reconnect forces an authoritative catch-up, including missed NOTIFYs.
    pub(crate) async fn listen_live(&self) -> Result<()> {
        self.require_ready()?;
        if self.pool.options().get_max_connections() < 2 {
            return Err(Error::Configuration(
                "shared live delivery requires at least two PostgreSQL pool connections (one reserved listener)",
            ));
        }
        let mut listener = sqlx_postgres::PgListener::connect_with(&self.pool).await?;
        listener.eager_reconnect(false);
        listener.listen("mx_origin_live_publication").await?;
        self.live_signals.force();
        loop {
            let notice = listener.try_recv().await?.ok_or(Error::Storage(503))?;
            let value: Value =
                serde_json::from_str(notice.payload()).map_err(|_| Error::Identity)?;
            let sequence = value["sequence"].as_i64().ok_or(Error::Identity)?;
            let public = value["public"].as_bool().ok_or(Error::Identity)?;
            let recipients: Vec<String> =
                serde_json::from_value(value["recipients"].clone()).map_err(|_| Error::Identity)?;
            self.live_signals.notify(sequence, public, &recipients);
        }
    }
    /// Commit-ordered sequence assignment is a short worker transaction, never
    /// a lock held by business writes/native transfer or their slow clients.
    pub(crate) async fn publish_live_batch(&self) -> Result<bool> {
        self.require_ready()?;
        if query("SELECT event_id FROM mx_workspace.live_pending LIMIT 1")
            .fetch_optional(&self.pool)
            .await?
            .is_none()
        {
            return Ok(false);
        }
        let mut tx = self.pool.begin().await?;
        let current: i64 =
            query("SELECT sequence FROM mx_workspace.live_clock WHERE singleton FOR UPDATE")
                .fetch_one(&mut *tx)
                .await?
                .try_get("sequence")?;
        let rows=query("SELECT p.event_id,e.recipient_uid,e.kind,CASE WHEN m.config->>'record_visibility'='creator' THEN r.creator_uid END AS wake_creator FROM mx_workspace.live_pending p JOIN mx_workspace.events e ON e.id=p.event_id LEFT JOIN mx_workspace.records r ON r.uid=e.payload->>'record_uid' LEFT JOIN mx_workspace.modules m ON m.uid=r.module_uid ORDER BY p.event_id LIMIT 64 FOR UPDATE OF p").fetch_all(&mut *tx).await?;
        if rows.is_empty() {
            tx.commit().await?;
            return Ok(false);
        }
        let mut next = current;
        let mut public = false;
        let mut recipients = std::collections::BTreeSet::new();
        let mut admins: Option<Vec<String>> = None;
        for row in rows {
            next = next.checked_add(1).ok_or(Error::Identity)?;
            let id: i64 = row.try_get("event_id")?;
            if matches!(
                row.try_get::<String, _>("kind")?.as_str(),
                "message.notice" | "file.notice" | "notification.queued"
            ) {
                // Internal delivery intents have no browser event body. Their
                // eventual authorized inbox publications provide the wake-up.
            } else if let Some(uid) = row.try_get::<Option<String>, _>("recipient_uid")? {
                recipients.insert(uid);
            } else if let Some(creator) = row.try_get::<Option<String>, _>("wake_creator")? {
                recipients.insert(creator);
                if admins.is_none() {
                    admins = Some(
                        query("SELECT uid FROM mx_workspace.users WHERE access_level=0")
                            .fetch_all(&mut *tx)
                            .await?
                            .into_iter()
                            .map(|r| r.try_get("uid").map_err(Error::from))
                            .collect::<Result<Vec<_>>>()?,
                    );
                }
                recipients.extend(admins.as_ref().unwrap().iter().cloned());
            } else {
                public = true;
            }
            query("INSERT INTO mx_workspace.live_publications VALUES($1,$2,$3)")
                .bind(next)
                .bind(id)
                .bind(row.try_get::<Option<String>, _>("recipient_uid")?)
                .execute(&mut *tx)
                .await?;
            query("DELETE FROM mx_workspace.live_pending WHERE event_id=$1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        query("UPDATE mx_workspace.live_clock SET sequence=$1 WHERE singleton")
            .bind(next)
            .execute(&mut *tx)
            .await?;
        let mut notice =
            json!({"sequence":next,"public":public,"recipients":recipients}).to_string();
        if notice.len() > 7000 {
            notice = json!({"sequence":next,"public":true,"recipients":[]}).to_string();
        }
        query("SELECT pg_notify('mx_origin_live_publication',$1)")
            .bind(notice)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }
    pub(crate) async fn new_live_ticket(&self, claims: &Claims) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        let uid = Uuid::new_v4();
        query("DELETE FROM mx_workspace.live_tickets WHERE expires_at<=clock_timestamp()")
            .execute(&mut *tx)
            .await?;
        query("INSERT INTO mx_workspace.live_tickets VALUES($1,$2,$3,clock_timestamp()+interval '60 seconds')").bind(uid).bind(&claims.uid).bind(claims.auth_version).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(
            json!({"ticket":uid.to_string(),"expires_at":chrono::Utc::now().timestamp_millis()+60000,"heartbeat_ms":20000,"stale_after_ms":65000}),
        )
    }
    pub(crate) async fn consume_live_ticket(&self, ticket: Uuid) -> Result<LiveIdentity> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let r=query("SELECT u.*,t.auth_version AS ticket_auth FROM mx_workspace.live_tickets t JOIN mx_workspace.users u ON u.uid=t.actor_uid WHERE t.uid=$1 AND t.expires_at>clock_timestamp()").bind(ticket).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?;
        let claims = Claims {
            uid: r.try_get("uid")?,
            email: r.try_get("email")?,
            access_level: r.try_get("access_level")?,
            auth_version: r.try_get("ticket_auth")?,
            token_kind: "access".into(),
            exp: (chrono::Utc::now().timestamp() + 60) as usize,
        };
        actor(&mut tx, &claims, false).await?;
        if query("DELETE FROM mx_workspace.live_tickets WHERE uid=$1 AND expires_at>clock_timestamp() RETURNING uid").bind(ticket).fetch_optional(&mut *tx).await?.is_none(){return Err(Error::NotFound);}
        let name = r.try_get("name")?;
        tx.commit().await?;
        Ok(LiveIdentity { claims, name })
    }
    pub(crate) async fn connect_live(&self, claims: &Claims) -> Result<(Uuid, i64)> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        let connection = Uuid::new_v4();
        query("INSERT INTO mx_workspace.live_connections VALUES($1,$2,$3,clock_timestamp()+interval '65 seconds')").bind(connection).bind(&claims.uid).bind(claims.auth_version).execute(&mut *tx).await?;
        let sequence = query("SELECT sequence FROM mx_workspace.live_clock WHERE singleton")
            .fetch_one(&mut *tx)
            .await?
            .try_get("sequence")?;
        event(&mut tx, claims, None, "presence.changed", json!({})).await?;
        tx.commit().await?;
        Ok((connection, sequence))
    }
    pub(crate) async fn heartbeat_live(&self, claims: &Claims, connection: Uuid) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        if query("UPDATE mx_workspace.live_connections SET expires_at=clock_timestamp()+interval '65 seconds' WHERE uid=$1 AND actor_uid=$2 AND auth_version=$3 AND expires_at>clock_timestamp()").bind(connection).bind(&claims.uid).bind(claims.auth_version).execute(&mut *tx).await?.rows_affected()!=1{return Err(Error::Forbidden);}
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn disconnect_live(
        &self,
        claims: &Claims,
        connection: Uuid,
        grace: bool,
    ) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        if grace {
            query("UPDATE mx_workspace.live_connections SET expires_at=least(expires_at,clock_timestamp()+interval '12 seconds') WHERE uid=$1 AND actor_uid=$2").bind(connection).bind(&claims.uid).execute(&mut *tx).await?;
        } else {
            query("DELETE FROM mx_workspace.live_connections WHERE uid=$1 AND actor_uid=$2")
                .bind(connection)
                .bind(&claims.uid)
                .execute(&mut *tx)
                .await?;
        }
        event(&mut tx, claims, None, "presence.changed", json!({})).await?;
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn reap_live_sessions(&self) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let n=query("WITH expired AS(SELECT uid FROM mx_workspace.live_connections WHERE expires_at<=clock_timestamp() ORDER BY expires_at LIMIT 256 FOR UPDATE SKIP LOCKED) DELETE FROM mx_workspace.live_connections c USING expired e WHERE c.uid=e.uid").execute(&mut *tx).await?.rows_affected();
        query("WITH expired AS(SELECT uid FROM mx_workspace.live_tickets WHERE expires_at<=clock_timestamp() ORDER BY expires_at LIMIT 256 FOR UPDATE SKIP LOCKED) DELETE FROM mx_workspace.live_tickets t USING expired e WHERE t.uid=e.uid").execute(&mut *tx).await?;
        if n > 0 {
            query("INSERT INTO mx_workspace.events(event_uid,kind,payload,created_at) VALUES($1,'presence.changed','{}',$2)").bind(Uuid::new_v4()).bind(chrono::Utc::now().timestamp_millis()).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn live_page(&self, claims: &Claims, after: i64) -> Result<LivePage> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let latest: i64 = query("SELECT sequence FROM mx_workspace.live_clock WHERE singleton")
            .fetch_one(&mut *tx)
            .await?
            .try_get("sequence")?;
        let lagged = if latest.saturating_sub(after) > 2048 {
            query(&format!("SELECT p.sequence FROM mx_workspace.live_publications p JOIN mx_workspace.events e ON e.id=p.event_id WHERE p.sequence>$1 AND (p.recipient_uid IS NULL OR p.recipient_uid=$2) {PAGE_SCOPE} ORDER BY p.sequence OFFSET 2048 LIMIT 1")).bind(after).bind(&claims.uid).bind(claims.access_level).fetch_optional(&mut *tx).await?.is_some()
        } else {
            false
        };
        if after < 0 || after > latest || lagged {
            tx.commit().await?;
            return Ok(LivePage {
                messages: vec![],
                through: latest,
                latest,
                resync: true,
            });
        }
        let rows=query(&format!("SELECT p.sequence,e.* FROM mx_workspace.live_publications p JOIN mx_workspace.events e ON e.id=p.event_id WHERE p.sequence>$1 AND (p.recipient_uid IS NULL OR p.recipient_uid=$2) {PAGE_SCOPE} ORDER BY p.sequence LIMIT 128")).bind(after).bind(&claims.uid).bind(claims.access_level).fetch_all(&mut *tx).await?;
        let complete = rows.len() < 128;
        let mut through = after;
        let mut messages = Vec::new();
        for row in rows {
            through = row.try_get("sequence")?;
            let recipient: Option<String> = row.try_get("recipient_uid")?;
            if recipient.as_ref().is_some_and(|u| u != &claims.uid) {
                continue;
            }
            let kind: String = row.try_get("kind")?;
            let payload: Value = row.try_get::<Json<Value>, _>("payload")?.0;
            if kind.starts_with("call.") && recipient.as_deref() != Some(&claims.uid) {
                continue;
            }
            if matches!(
                kind.as_str(),
                "notification.created"
                    | "notification.read"
                    | "notification.read_all"
                    | "notification.context_read"
                    | "preferences.updated"
                    | "module.access.changed"
            ) && recipient.as_deref() != Some(&claims.uid)
            {
                continue;
            }
            if let Some(payload) = authorized(&mut tx, claims, &kind, &payload).await? {
                messages.push(json!({"type":kind,"sequence":through,"at":row.try_get::<i64,_>("created_at")?,"actor_uid":row.try_get::<Option<String>,_>("actor_uid")?,"payload":payload}));
            }
        }
        if complete {
            through = latest;
        }
        tx.commit().await?;
        Ok(LivePage {
            messages,
            through,
            latest,
            resync: false,
        })
    }
    pub(crate) async fn live_presence(&self, claims: &Claims) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let rows=query("SELECT DISTINCT u.uid,u.name,u.access_level FROM mx_workspace.live_connections c JOIN mx_workspace.users u ON u.uid=c.actor_uid AND u.auth_version=c.auth_version WHERE c.expires_at>clock_timestamp() ORDER BY u.name,u.uid").fetch_all(&mut *tx).await?;
        let accounts=rows.into_iter().map(|r|->Result<Value>{let level:i64=r.try_get("access_level")?;Ok(json!({"uid":r.try_get::<String,_>("uid")?,"name":r.try_get::<String,_>("name")?,"access_level":level,"access_name":access_name(level)}))}).collect::<Result<Vec<_>>>()?;
        tx.commit().await?;
        Ok(
            json!({"online":accounts.len(),"accounts":accounts,"at":chrono::Utc::now().timestamp_millis()}),
        )
    }
}
