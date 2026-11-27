//! Transactional, restartable inbox delivery. No local broadcast or SQLite authority.
use super::{
    Database, Error, Result,
    accounts::{actor, read_actor},
    modules::event,
    query,
};
use crate::{
    api::{
        notifications::{NewNotification, NotificationQuery, optional_notification_preference},
        preferences::UserPreferences,
    },
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{acquire::Acquire, row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::{PgRow, Postgres};
use uuid::Uuid;

// Older broadcast notifications stay stored but are outside the personal inbox.
const PERSONAL: &str = "n.kind NOT IN ('record.created','record.updated','record.restored','record.deleted','attachment.received')";
// Match the leading zeros and prefix displayed by record Auto-number fields.
const SEARCH_FIELD_TEXT: &str = r#"CASE WHEN f.field_type='auto_number' THEN
    coalesce(f.config->>'prefix','') || repeat('0', greatest(0,
      CASE WHEN f.config->>'padding' ~ '^[0-9]{1,2}$'
           THEN least((f.config->>'padding')::integer,12) ELSE 0 END - length(v.value#>>'{}')))
      || (v.value#>>'{}') ELSE v.value#>>'{}' END"#;

// Arguments $1/$2 are the CURRENT account and role. Filtering happens before
// LIMIT and counts; neither a stale token nor an old queued event grants access.
fn visible(alias: &str) -> String {
    format!(
        r#"
    (NOT ({alias}.data ? 'drive_item_uid') OR mx_workspace.drive_role({alias}.data->>'drive_item_uid',$1) IS NOT NULL)
    AND
    ({alias}.target_type IS DISTINCT FROM 'channel' OR EXISTS(
      SELECT FROM mx_workspace.channel_members member
      WHERE member.channel_uid={alias}.target_uid AND member.user_uid=$1
        AND (NOT ({alias}.data ? 'message_uid') OR EXISTS(SELECT FROM mx_workspace.messages message
          WHERE message.uid={alias}.data->>'message_uid' AND message.channel_uid=member.channel_uid AND message.deleted_at IS NULL))))
    AND ({alias}.module_uid IS NULL OR EXISTS(
      SELECT FROM mx_workspace.modules m WHERE m.uid={alias}.module_uid AND m.active
      AND ($2=0 OR EXISTS(SELECT FROM mx_workspace.module_permissions p
        JOIN mx_workspace.module_account_permissions g ON g.module_uid=p.module_uid AND g.user_uid=$1
        WHERE p.module_uid=m.uid AND p.access_level=$2 AND p.can_read AND g.can_read
          AND (NOT ({alias}.data ? 'attachment_field_uid') OR (p.can_attachments AND g.can_attachments))))))
    AND ({alias}.target_type IS DISTINCT FROM 'record' OR EXISTS(
      SELECT FROM mx_workspace.records r JOIN mx_workspace.modules m ON m.uid=r.module_uid
      WHERE r.uid={alias}.target_uid AND r.module_uid={alias}.module_uid AND r.deleted_at IS NULL
      AND ($2=0 OR coalesce(m.config->>'record_visibility','module')='module' OR r.creator_uid=$1)
      AND (NOT ({alias}.data ? 'status_field_uid') OR EXISTS(
        SELECT FROM mx_workspace.fields f WHERE f.uid={alias}.data->>'status_field_uid'
          AND f.module_uid=r.module_uid AND f.active AND f.field_type='select'
          AND coalesce(f.config->>'access_scope','module')='module'))
      AND (NOT ({alias}.data ? 'attachment_field_uid') OR EXISTS(
        SELECT FROM mx_workspace.fields f WHERE f.uid={alias}.data->>'attachment_field_uid'
          AND f.module_uid=r.module_uid AND ($2=0 OR coalesce(f.config->>'access_scope','module')='module'
            OR (f.config->>'access_scope'='creator' AND r.creator_uid=$1))))))"#
    )
}
fn effective_read(alias: &str) -> String {
    format!(
        "coalesce({alias}.read_at,CASE WHEN {alias}.created_at<=s.through_created_at THEN s.read_at END,CASE WHEN {alias}.target_type='channel' AND ({alias}.kind LIKE 'message.%' OR {alias}.kind LIKE 'mention.%') THEN (SELECT cm.last_read_at FROM mx_workspace.channel_members cm JOIN mx_workspace.messages msg ON msg.uid={alias}.data->>'message_uid' AND msg.channel_uid=cm.channel_uid WHERE cm.channel_uid={alias}.target_uid AND cm.user_uid={alias}.recipient_uid AND msg.sequence<=cm.last_read_message_id) WHEN {alias}.target_type='channel' AND {alias}.kind='file.shared' THEN (SELECT cm.last_read_at FROM mx_workspace.channel_members cm JOIN mx_workspace.message_files f ON f.uid={alias}.data->>'file_uid' WHERE cm.channel_uid={alias}.target_uid AND cm.user_uid={alias}.recipient_uid AND f.activity_sequence>0 AND f.activity_sequence<=cm.last_read_message_id) END)"
    )
}
async fn permitted(
    tx: &mut Transaction<'_, Postgres>,
    uid: &str,
    level: i64,
    request: &NewNotification,
) -> Result<bool> {
    let sql = format!(
        "SELECT {} AS allowed FROM (SELECT $3::text AS target_type,$4::text AS target_uid,$5::text AS module_uid,$6::jsonb AS data) n",
        visible("n")
    );
    Ok(query(&sql)
        .bind(uid)
        .bind(level)
        .bind(&request.target_type)
        .bind(&request.target_uid)
        .bind(&request.module_uid)
        .bind(Json(&request.data))
        .fetch_one(&mut **tx)
        .await?
        .try_get("allowed")?)
}
async fn insert(
    tx: &mut Transaction<'_, Postgres>,
    source: Uuid,
    recipient: &sqlx_postgres::PgRow,
    request: &NewNotification,
) -> Result<()> {
    let uid: String = recipient.try_get("uid")?;
    let level: i64 = recipient.try_get("access_level")?;
    if !permitted(tx, &uid, level, request).await? {
        return Ok(());
    }
    if !request.mandatory {
        let prefs = recipient
            .try_get::<Option<Json<Value>>, _>("preferences")?
            .map(|v| serde_json::from_value::<UserPreferences>(v.0))
            .transpose()
            .map_err(|_| Error::Configuration("invalid stored notification preferences"))?
            .unwrap_or_default();
        if optional_notification_preference(&prefs, &request.kind) == Some(false) {
            return Ok(());
        }
    }
    let context_read = if request.target_type.as_deref() == Some("channel")
        && matches!(
            request.kind.as_str(),
            "message.created" | "mention.created" | "file.shared"
        ) {
        // Serialize a delivery with this account's context-read update. A
        // pending notice read before delivery stays read even after leaving
        // and rejoining the space; a computed display watermark alone would
        // resurrect it when the old membership row was replaced.
        let row=query("SELECT CASE WHEN (CASE WHEN $4::text IS NOT NULL THEN f.activity_sequence ELSE msg.sequence END)<=cm.last_read_message_id THEN cm.last_read_at END AS read_at FROM mx_workspace.channel_members cm LEFT JOIN mx_workspace.messages msg ON msg.uid=$3 AND msg.channel_uid=cm.channel_uid LEFT JOIN mx_workspace.message_files f ON f.uid=$4 AND f.message_uid=msg.uid AND f.deleted_at IS NULL WHERE cm.channel_uid=$1 AND cm.user_uid=$2 FOR SHARE OF cm")
            .bind(&request.target_uid).bind(&uid).bind(request.data["message_uid"].as_str()).bind(request.data["file_uid"].as_str()).fetch_optional(&mut **tx).await?;
        let Some(row) = row else {
            return Ok(());
        };
        row.try_get::<Option<i64>, _>("read_at")?
    } else {
        None
    };
    query("INSERT INTO mx_workspace.notification_state(recipient_uid) VALUES($1) ON CONFLICT DO NOTHING").bind(&uid).execute(&mut **tx).await?;
    // Per-account lock establishes commit order even across different workers.
    // New deliveries remain unread after read-all despite a clock correction.
    let timestamp:i64=query("UPDATE mx_workspace.notification_state SET last_created_at=greatest(last_created_at+1,through_created_at+1,$2) WHERE recipient_uid=$1 RETURNING last_created_at")
        .bind(&uid).bind(chrono::Utc::now().timestamp_millis()).fetch_one(&mut **tx).await?.try_get("last_created_at")?;
    let notice = Uuid::new_v4().to_string();
    let inserted=query("INSERT INTO mx_workspace.notifications(uid,recipient_uid,source_event,kind,title,body,actor_uid,target_type,target_uid,module_uid,data,dedup_key,created_at,read_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14) ON CONFLICT DO NOTHING RETURNING uid")
        .bind(&notice).bind(&uid).bind(source).bind(&request.kind).bind(&request.title).bind(&request.body).bind(&request.actor_uid).bind(&request.target_type).bind(&request.target_uid).bind(&request.module_uid).bind(Json(&request.data)).bind(&request.dedup_key).bind(timestamp).bind(context_read).fetch_optional(&mut **tx).await?;
    if inserted.is_some() {
        // Pending shared invalidation, not an in-memory delivery promise.
        query("INSERT INTO mx_workspace.events(event_uid,recipient_uid,actor_uid,kind,payload,created_at) VALUES($1,$2,$3,'notification.created',$4,$5)")
            .bind(Uuid::new_v4()).bind(&uid).bind(&request.actor_uid).bind(Json(json!({"uid":notice,"requires_refresh":true}))).bind(timestamp).execute(&mut **tx).await?;
    }
    Ok(())
}
pub(super) async fn live_notification(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    uid: &str,
) -> Result<Option<Value>> {
    let row=query(&format!("SELECT n.*,u.name AS actor_name,{} AS effective_read_at FROM mx_workspace.notifications n LEFT JOIN mx_workspace.users u ON u.uid=n.actor_uid LEFT JOIN mx_workspace.notification_state s ON s.recipient_uid=n.recipient_uid WHERE n.recipient_uid=$1 AND n.uid=$3 AND {PERSONAL} AND {}",effective_read("n"),visible("n"))).bind(&claims.uid).bind(claims.access_level).bind(uid).fetch_optional(&mut **tx).await?;
    row.filter(|r|r.try_get::<Option<i64>,_>("effective_read_at").ok()==Some(None)).map(|r|->Result<Value>{Ok(json!({"uid":r.try_get::<String,_>("uid")?,"kind":r.try_get::<String,_>("kind")?,"title":r.try_get::<String,_>("title")?,"body":r.try_get::<String,_>("body")?,"actor_uid":r.try_get::<Option<String>,_>("actor_uid")?,"actor_name":r.try_get::<Option<String>,_>("actor_name")?,"target_type":r.try_get::<Option<String>,_>("target_type")?,"target_uid":r.try_get::<Option<String>,_>("target_uid")?,"module_uid":r.try_get::<Option<String>,_>("module_uid")?,"data":r.try_get::<Json<Value>,_>("data")?.0,"created_at":r.try_get::<i64,_>("created_at")?,"read_at":null}))}).transpose()
}
async fn deliver_job(
    tx: &mut Transaction<'_, Postgres>,
    job: PgRow,
    source: Uuid,
    recipient_limit: usize,
) -> Result<usize> {
    let kind: String = job.try_get("kind")?;
    let payload = job.try_get::<Json<Value>, _>("payload")?.0;
    let direct = kind == "notification.queued";
    let conversation = kind == "message.notice";
    let shared_file = kind == "file.notice";
    let recipient: Option<String> = job.try_get("recipient_uid")?;
    let actor_uid: Option<String> = job.try_get("actor_uid")?;
    let request = if direct {
        let n: NewNotification = serde_json::from_value(payload)
            .map_err(|_| Error::Configuration("invalid queued notification; work retained"))?;
        if Some(&n.recipient_uid) != recipient.as_ref() {
            return Err(Error::Configuration(
                "queued notification recipient differs from its envelope",
            ));
        }
        n
    } else if shared_file {
        let channel = payload["channel_uid"]
            .as_str()
            .ok_or(Error::Configuration("file notice lacks its channel"))?;
        let uid = payload["file_uid"]
            .as_str()
            .ok_or(Error::Configuration("file notice lacks its file"))?;
        NewNotification {
            recipient_uid: String::new(),
            kind: "file.shared".into(),
            title: "A file was shared".into(),
            body: payload["file_name"].as_str().unwrap_or("").into(),
            actor_uid: actor_uid.clone(),
            target_type: Some("channel".into()),
            target_uid: Some(channel.into()),
            module_uid: None,
            data: payload.clone(),
            dedup_key: Some(format!("file:{uid}")),
            mandatory: false,
        }
    } else if conversation {
        let channel = payload["channel_uid"]
            .as_str()
            .ok_or(Error::Configuration("message notice lacks its channel"))?;
        let uid = payload["message_uid"]
            .as_str()
            .ok_or(Error::Configuration("message notice lacks its message"))?;
        let sender = payload["sender_name"]
            .as_str()
            .ok_or(Error::Configuration("message notice lacks its sender"))?;
        NewNotification {
            recipient_uid: String::new(),
            kind: "message.created".into(),
            title: format!("New message from {sender}"),
            body: payload["body"].as_str().unwrap_or("").into(),
            actor_uid: actor_uid.clone(),
            target_type: Some("channel".into()),
            target_uid: Some(channel.into()),
            module_uid: None,
            data: payload.clone(),
            dedup_key: Some(format!("message:{uid}:false")),
            mandatory: false,
        }
    } else {
        return Err(Error::Configuration(
            "unknown queued notification kind; work retained",
        ));
    };
    let cursor: String = job.try_get("recipient_cursor")?;
    // Scope before paging, not one authorization round trip for every
    // unrelated employee. Creator-only activity normally has one recipient.
    let candidate_scope = visible("n")
        .replace("$1", "u.uid")
        .replace("$2", "u.access_level");
    let users=query(&format!("SELECT u.uid,u.access_level,p.preferences FROM mx_workspace.users u LEFT JOIN mx_workspace.user_preferences p ON p.user_uid=u.uid CROSS JOIN (SELECT $5::text AS target_type,$6::text AS target_uid,$7::text AS module_uid,$8::jsonb AS data) n WHERE u.uid COLLATE \"C\">$1 COLLATE \"C\" AND (($2::boolean AND u.uid=$3) OR (NOT $2 AND u.uid IS DISTINCT FROM $4)) AND {candidate_scope} AND (NOT $9::boolean OR EXISTS(SELECT FROM mx_workspace.channel_members cm WHERE cm.channel_uid=n.target_uid AND cm.user_uid=u.uid AND cm.notification_level<>'muted' AND (NOT $10::boolean OR cm.notification_level<>'mentions' OR coalesce(n.data->'mention_uids','[]'::jsonb) ? u.uid))) ORDER BY u.uid COLLATE \"C\" LIMIT $11"))
            .bind(cursor).bind(direct).bind(recipient).bind(&request.actor_uid).bind(&request.target_type).bind(&request.target_uid).bind(&request.module_uid).bind(Json(&request.data)).bind(conversation || shared_file).bind(conversation).bind(recipient_limit as i64).fetch_all(&mut **tx).await?;
    for user in &users {
        let mut individual = request.clone();
        let recipient_uid: String = user.try_get("uid")?;
        if conversation
            && request.data["mention_uids"].as_array().is_some_and(|ids| {
                ids.iter()
                    .any(|v| v.as_str() == Some(recipient_uid.as_str()))
            })
        {
            individual.kind = "mention.created".into();
            individual.title = format!(
                "{} mentioned you",
                request.data["sender_name"]
                    .as_str()
                    .unwrap_or("A colleague")
            );
            individual.dedup_key = Some(format!(
                "message:{}:true",
                request.data["message_uid"]
                    .as_str()
                    .ok_or(Error::Identity)?
            ));
        }
        insert(tx, source, user, &individual).await?;
    }
    if users.len() < recipient_limit || direct {
        query("DELETE FROM mx_workspace.notification_jobs WHERE event_uid=$1")
            .bind(source)
            .execute(&mut **tx)
            .await?;
    } else {
        query("UPDATE mx_workspace.notification_jobs SET recipient_cursor=$2 WHERE event_uid=$1")
            .bind(source)
            .bind(users.last().unwrap().try_get::<String, _>("uid")?)
            .execute(&mut **tx)
            .await?;
    }
    Ok(users.len())
}

impl Database {
    /// Share the durable commit across small record jobs. Bound each
    /// transaction to eight jobs and 64 candidate accounts in total.
    pub(crate) async fn deliver_notification_batch(&self) -> Result<bool> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        // A single short delivery transaction per database avoids lock
        // inversions between batches that share recipients. Foreground
        // record writes and the live publisher don't acquire this lock.
        let owns_delivery: bool = query("SELECT pg_try_advisory_xact_lock(hashtextextended('mx-origin:notification-delivery',0))")
            .fetch_one(&mut *tx).await?.try_get(0)?;
        if !owns_delivery {
            tx.commit().await?;
            return Ok(false);
        }
        let mut remaining = 64;
        let mut processed = false;
        let mut failure = None;
        for index in 0..8 {
            let Some(job) = query("SELECT j.event_uid,j.recipient_cursor,e.recipient_uid,e.actor_uid,e.kind,e.payload,e.created_at FROM mx_workspace.notification_jobs j JOIN mx_workspace.events e USING(event_uid) WHERE j.next_attempt<=clock_timestamp() ORDER BY j.next_attempt,j.created_at,j.event_uid LIMIT 1 FOR UPDATE OF j SKIP LOCKED")
                .fetch_optional(&mut *tx).await?
            else { break };
            let kind: String = job.try_get("kind")?;
            // Record notices have no channel membership lock. Channel
            // jobs keep their single-slice lock ordering.
            let record_notice = kind == "notification.queued"
                && job.try_get::<Json<Value>, _>("payload")?.0["target_type"] == "record";
            if index > 0 && !record_notice {
                break;
            }
            let source: Uuid = job.try_get("event_uid")?;
            let mut step = tx.begin().await?;
            match deliver_job(&mut step, job, source, remaining).await {
                Ok(recipients) => {
                    step.commit().await?;
                    processed = true;
                    remaining -= recipients;
                }
                Err(error) => {
                    step.rollback().await?;
                    // Keep a failed job with its original cursor. Persist
                    // backoff and the other completed jobs in the same commit.
                    query("UPDATE mx_workspace.notification_jobs SET attempts=least(attempts,9223372036854775806)+1,next_attempt=clock_timestamp()+interval '5 seconds' WHERE event_uid=$1")
                        .bind(source).execute(&mut *tx).await?;
                    failure = Some(error);
                    break;
                }
            }
            if !record_notice || remaining == 0 {
                break;
            }
        }
        tx.commit().await?;
        match failure {
            Some(error) => Err(error),
            None => Ok(processed),
        }
    }
    pub(crate) async fn workspace_notifications(
        &self,
        claims: &Claims,
        q: NotificationQuery,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let search = q.q.as_deref().unwrap_or_default().trim();
        if search.chars().count() > 200 {
            return Err(Error::Validation(
                "Use up to 200 characters for notification search.".into(),
            ));
        }
        let predicate = visible("n");
        let read = effective_read("n");
        let order = if q.after.is_some() { "ASC" } else { "DESC" };
        let limit = q.limit.unwrap_or(50).clamp(1, 100);
        let sql = format!(
            r#"SELECT n.*,u.name AS actor_name,m.name AS module_name,label.value AS record_label,{read} AS effective_read_at
                FROM mx_workspace.notifications n
                LEFT JOIN mx_workspace.users u ON u.uid=n.actor_uid
                LEFT JOIN mx_workspace.modules m ON m.uid=n.module_uid
                LEFT JOIN mx_workspace.notification_state s ON s.recipient_uid=n.recipient_uid
                LEFT JOIN LATERAL (
                  SELECT left({SEARCH_FIELD_TEXT},180) AS value
                  FROM mx_workspace.record_values v JOIN mx_workspace.fields f ON f.uid=v.field_uid
                  WHERE n.target_type='record' AND v.record_uid=n.target_uid
                    AND f.module_uid=n.module_uid AND f.active AND f.searchable
                    AND coalesce(f.config->>'access_scope','module')='module'
                    AND f.field_type IN ('text','auto_number','integer')
                    AND nullif(v.value#>>'{{}}','') IS NOT NULL
                  ORDER BY (f.field_type='auto_number') DESC,f.position,f.uid LIMIT 1
                ) label ON true
                WHERE n.recipient_uid=$1 AND {PERSONAL} AND {predicate}
                  AND n.created_at<$3 AND ($4::bigint IS NULL OR (n.created_at,n.uid)>($4,$5))
                  AND (NOT $6 OR {read} IS NULL)
                  AND ($8::text IS NULL OR n.module_uid=$8)
                  AND (CASE $9::text
                       WHEN 'replies' THEN n.kind IN ('record.reply','mention.record')
                       WHEN 'mentions' THEN n.kind LIKE 'mention.%'
                       WHEN 'assignments' THEN n.kind='record.assigned'
                       WHEN 'statuses' THEN n.kind='record.status.changed'
                       WHEN 'approvals' THEN n.kind LIKE 'workflow.%'
                       WHEN 'messages' THEN n.kind LIKE 'message.%'
                       ELSE $9 IS NULL END)
                  AND ($10::bigint IS NULL OR n.created_at >= $10)
                  AND ($11::bigint IS NULL OR n.created_at < $11)
                  AND ($12::text='' OR strpos(lower(concat_ws(' ',n.title,n.body,u.name,m.name,n.target_uid)), lower($12))>0
                       OR (n.target_type='record' AND EXISTS (
                         SELECT FROM mx_workspace.record_values v JOIN mx_workspace.fields f ON f.uid=v.field_uid
                         WHERE v.record_uid=n.target_uid AND f.module_uid=n.module_uid AND f.active AND f.searchable
                           AND coalesce(f.config->>'access_scope','module')='module'
                           AND f.field_type IN ('text','auto_number','integer','long_text')
                           AND strpos(lower({SEARCH_FIELD_TEXT}),lower($12))>0)))
                ORDER BY n.created_at {order},n.uid {order} LIMIT $7"#
        );
        let rows = query(&sql)
            .bind(&claims.uid)
            .bind(claims.access_level)
            .bind(q.before.unwrap_or(i64::MAX))
            .bind(q.after)
            .bind(q.after_uid.unwrap_or_default())
            .bind(q.unread_only.unwrap_or(false))
            .bind((limit + 1) as i64)
            .bind(q.module_uid.as_deref().filter(|v| !v.is_empty()))
            .bind(q.category.as_deref().filter(|v| !v.is_empty()))
            .bind(q.from)
            .bind(q.through)
            .bind(search)
            .fetch_all(&mut *tx)
            .await?;
        let has_more = rows.len() > limit;
        let notices=rows.into_iter().take(limit).map(|r| -> Result<Value> {Ok(json!({"uid":r.try_get::<String,_>("uid")?,"kind":r.try_get::<String,_>("kind")?,"title":r.try_get::<String,_>("title")?,"body":r.try_get::<String,_>("body")?,"actor_uid":r.try_get::<Option<String>,_>("actor_uid")?,"actor_name":r.try_get::<Option<String>,_>("actor_name")?,"target_type":r.try_get::<Option<String>,_>("target_type")?,"target_uid":r.try_get::<Option<String>,_>("target_uid")?,"module_uid":r.try_get::<Option<String>,_>("module_uid")?,"module_name":r.try_get::<Option<String>,_>("module_name")?,"record_label":r.try_get::<Option<String>,_>("record_label")?,"data":r.try_get::<Json<Value>,_>("data")?.0,"created_at":r.try_get::<i64,_>("created_at")?,"read_at":r.try_get::<Option<i64>,_>("effective_read_at")?}))}).collect::<Result<Vec<_>>>()?;
        let unread:i64=query(&format!("SELECT count(*) AS n FROM mx_workspace.notifications n LEFT JOIN mx_workspace.notification_state s ON s.recipient_uid=n.recipient_uid WHERE n.recipient_uid=$1 AND {PERSONAL} AND {read} IS NULL AND {predicate}"))
            .bind(&claims.uid).bind(claims.access_level).fetch_one(&mut *tx).await?.try_get("n")?;
        tx.commit().await?;
        Ok(
            json!({"notifications":notices,"has_more":has_more,"unread":unread,"server_time":chrono::Utc::now().timestamp_millis()}),
        )
    }
    pub(crate) async fn read_workspace_notification(
        &self,
        claims: &Claims,
        uid: &str,
    ) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        let changed=query(&format!("UPDATE mx_workspace.notifications n SET read_at=coalesce(n.read_at,$4) WHERE n.recipient_uid=$1 AND n.uid=$3 AND {} RETURNING uid",visible("n")))
            .bind(&claims.uid).bind(claims.access_level).bind(uid).bind(chrono::Utc::now().timestamp_millis()).fetch_optional(&mut *tx).await?;
        if changed.is_none() {
            return Err(Error::NotFound);
        }
        event(
            &mut tx,
            claims,
            Some(&claims.uid),
            "notification.read",
            json!({"uid":uid}),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn read_all_workspace_notifications(&self, claims: &Claims) -> Result<i64> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        query("INSERT INTO mx_workspace.notification_state(recipient_uid) VALUES($1) ON CONFLICT DO NOTHING").bind(&claims.uid).execute(&mut *tx).await?;
        let s=query("SELECT last_created_at,through_created_at FROM mx_workspace.notification_state WHERE recipient_uid=$1 FOR UPDATE").bind(&claims.uid).fetch_one(&mut *tx).await?;
        let last: i64 = s.try_get("last_created_at")?;
        let through: i64 = s.try_get("through_created_at")?;
        let count:i64=query(&format!("SELECT count(*) AS n FROM mx_workspace.notifications n LEFT JOIN mx_workspace.notification_state s ON s.recipient_uid=n.recipient_uid WHERE n.recipient_uid=$1 AND {PERSONAL} AND n.created_at<=$3 AND {} IS NULL AND {}",effective_read("n"),visible("n"))).bind(&claims.uid).bind(claims.access_level).bind(last).fetch_one(&mut *tx).await?.try_get("n")?;
        if last > through {
            query("UPDATE mx_workspace.notification_state SET through_created_at=$2,read_at=$3 WHERE recipient_uid=$1").bind(&claims.uid).bind(last).bind(chrono::Utc::now().timestamp_millis()).execute(&mut *tx).await?;
        }
        event(
            &mut tx,
            claims,
            Some(&claims.uid),
            "notification.read_all",
            json!({"updated":count}),
        )
        .await?;
        tx.commit().await?;
        Ok(count)
    }
}
