//! Message snapshots are authorized per current channel and linked-record
//! permissions. Shared live envelopes carry IDs, never sender-authorized cards.
use super::{
    Database, Error, Result,
    conversations::{self, access, insert_message, invalidations, members},
    modules::can,
    query, records, schema,
};
use crate::{
    api::{collaboration::SendMessageRequest, mx::privacy, operations::ClientOperation},
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::Postgres;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

async fn linked_records(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    message: &str,
) -> Result<Vec<Value>> {
    let rows=query("SELECT r.uid,r.module_uid,m.name,m.singular_name FROM mx_workspace.message_record_links l JOIN mx_workspace.records r ON r.uid=l.record_uid JOIN mx_workspace.modules m ON m.uid=r.module_uid WHERE l.message_uid=$1 AND r.deleted_at IS NULL ORDER BY lower(m.name COLLATE \"C\"),r.id")
        .bind(message).fetch_all(&mut **tx).await?;
    let mut result = Vec::new();
    for row in rows {
        let uid: String = row.try_get("uid")?;
        let module: String = row.try_get("module_uid")?;
        if !can(tx, claims, &module, "read").await? {
            continue;
        }
        let (creator, _) = match records::visible(tx, claims, &module, &uid, false).await {
            Ok(v) => v,
            Err(Error::NotFound) => continue,
            Err(e) => return Err(e),
        };
        let fields = schema::fields(tx, &module, false).await?;
        let values = records::values(tx, &uid).await?;
        let label = fields
            .iter()
            .filter(|f| {
                f.field_type != "attachments"
                    && privacy::field_allowed(f, creator == claims.uid, claims.access_level)
            })
            .find_map(|f| {
                values.get(&f.key).and_then(|v| match v {
                    Value::Null => None,
                    Value::String(s) if s.trim().is_empty() => None,
                    Value::String(s) => Some(s.clone()),
                    Value::Bool(b) => Some(if *b { "Yes" } else { "No" }.into()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                })
            })
            .unwrap_or_else(|| uid.clone());
        result.push(json!({"uid":uid,"module_uid":module,"module_name":row.try_get::<String,_>("name")?,"singular_name":row.try_get::<String,_>("singular_name")?,"label":label}));
    }
    Ok(result)
}
pub(super) async fn present(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    uid: &str,
) -> Result<Value> {
    let row=query("SELECT m.*,u.name AS sender_name,a.updated_at AS photo,p.pinned_at,p.pinned_by,pu.name AS pinned_by_name FROM mx_workspace.messages m JOIN mx_workspace.users u ON u.uid=m.sender_uid LEFT JOIN mx_workspace.asset_slots a ON a.kind='profile_photo' AND a.owner_uid=u.uid AND a.object_uid IS NOT NULL LEFT JOIN mx_workspace.message_pins p ON p.message_uid=m.uid LEFT JOIN mx_workspace.users pu ON pu.uid=p.pinned_by WHERE m.uid=$1")
        .bind(uid).fetch_optional(&mut **tx).await?.ok_or(Error::NotFound)?;
    let deleted: Option<i64> = row.try_get("deleted_at")?;
    let channel: String = row.try_get("channel_uid")?;
    let mut value = json!({"uid":uid,"channel_uid":channel,"sender_uid":row.try_get::<String,_>("sender_uid")?,"sender_name":row.try_get::<String,_>("sender_name")?,"sender_profile_photo_updated_at":row.try_get::<Option<i64>,_>("photo")?,"body":if deleted.is_some(){String::new()}else{row.try_get::<String,_>("body")?},"event_kind":row.try_get::<Option<String>,_>("event_kind")?,"reply_to_uid":row.try_get::<Option<String>,_>("reply_to_uid")?,"reply_preview":null,"created_at":row.try_get::<i64,_>("created_at")?,"edited_at":row.try_get::<Option<i64>,_>("edited_at")?,"deleted_at":deleted,"sequence":row.try_get::<i64,_>("sequence")?,"files":[],"record_links":[],"drive_links":[],"reactions":[],"mentions":[],"pinned_at":row.try_get::<Option<i64>,_>("pinned_at")?,"pinned_by_uid":row.try_get::<Option<String>,_>("pinned_by")?,"pinned_by_name":row.try_get::<Option<String>,_>("pinned_by_name")?});
    if deleted.is_some() {
        return Ok(value);
    }
    if let Some(reply) = row.try_get::<Option<String>, _>("reply_to_uid")? {
        if let Some(parent)=query("SELECT m.uid,m.sender_uid,u.name,m.body,m.deleted_at FROM mx_workspace.messages m JOIN mx_workspace.users u ON u.uid=m.sender_uid WHERE m.uid=$1 AND m.channel_uid=$2").bind(reply).bind(&channel).fetch_optional(&mut **tx).await? {
            let removed:Option<i64>=parent.try_get("deleted_at")?;
            value["reply_preview"]=json!({"uid":parent.try_get::<String,_>("uid")?,"sender_uid":parent.try_get::<String,_>("sender_uid")?,"sender_name":parent.try_get::<String,_>("name")?,"body":if removed.is_some(){String::new()}else{parent.try_get::<String,_>("body")?},"deleted_at":removed});
        }
    }
    let files=query("SELECT f.uid,f.file_name,f.mime_type,f.total_bytes,f.created_at FROM mx_workspace.message_files f JOIN mx_origin.objects o ON o.uid=f.object_uid WHERE f.message_uid=$1 AND f.deleted_at IS NULL AND o.state='ready' ORDER BY f.created_at,f.uid").bind(uid).fetch_all(&mut **tx).await?;
    value["files"]=json!(files.iter().map(|r|->Result<Value>{Ok(json!({"uid":r.try_get::<String,_>("uid")?,"file_name":r.try_get::<String,_>("file_name")?,"mime_type":r.try_get::<String,_>("mime_type")?,"size":r.try_get::<i64,_>("total_bytes")?,"created_at":r.try_get::<i64,_>("created_at")?}))}).collect::<Result<Vec<_>>>()?);
    value["record_links"] = json!(linked_records(tx, claims, uid).await?);
    value["drive_links"] = json!(super::drive::sharing::message_links(tx, claims, uid).await?);
    let mentions=query("SELECT u.uid,u.name FROM mx_workspace.message_mentions m JOIN mx_workspace.users u ON u.uid=m.user_uid WHERE m.message_uid=$1 ORDER BY lower(u.name COLLATE \"C\"),u.uid").bind(uid).fetch_all(&mut **tx).await?;
    value["mentions"]=json!(mentions.iter().map(|r|->Result<Value>{Ok(json!({"uid":r.try_get::<String,_>("uid")?,"name":r.try_get::<String,_>("name")?}))}).collect::<Result<Vec<_>>>()?);
    let reactions=query("SELECT r.emoji,u.uid,u.name FROM mx_workspace.message_reactions r JOIN mx_workspace.users u ON u.uid=r.user_uid WHERE r.message_uid=$1 ORDER BY r.emoji,r.created_at,u.uid").bind(uid).fetch_all(&mut **tx).await?;
    let mut grouped = BTreeMap::<String, Vec<Value>>::new();
    for r in reactions {
        grouped.entry(r.try_get("emoji")?).or_default().push(
            json!({"uid":r.try_get::<String,_>("uid")?,"name":r.try_get::<String,_>("name")?}),
        );
    }
    value["reactions"] = json!(
        grouped
            .into_iter()
            .map(|(emoji, users)| json!({"emoji":emoji,"users":users}))
            .collect::<Vec<_>>()
    );
    Ok(value)
}
async fn read_states(tx: &mut Transaction<'_, Postgres>, channel: &str) -> Result<Vec<Value>> {
    query("SELECT m.user_uid,u.name,m.last_read_at,m.last_read_message_id FROM mx_workspace.channel_members m JOIN mx_workspace.users u ON u.uid=m.user_uid WHERE m.channel_uid=$1 ORDER BY lower(u.name COLLATE \"C\"),m.user_uid")
        .bind(channel).fetch_all(&mut **tx).await?.iter().map(|r|->Result<Value>{Ok(json!({"user_uid":r.try_get::<String,_>("user_uid")?,"user_name":r.try_get::<String,_>("name")?,"last_read_at":r.try_get::<i64,_>("last_read_at")?,"last_read_message_id":r.try_get::<i64,_>("last_read_message_id")?}))}).collect()
}
pub(super) async fn selected_message(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    uid: &str,
    write: bool,
) -> Result<(String, String)> {
    selected_message_locked(tx, claims, uid, write, false).await
}
pub(super) async fn selected_message_for_file(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    uid: &str,
) -> Result<(String, String)> {
    selected_message_locked(tx, claims, uid, true, true).await
}
async fn selected_message_locked(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    uid: &str,
    write: bool,
    shared: bool,
) -> Result<(String, String)> {
    let row=query("SELECT channel_uid,sender_uid FROM mx_workspace.messages WHERE uid=$1 AND deleted_at IS NULL").bind(uid).fetch_optional(&mut **tx).await?.ok_or(Error::NotFound)?;
    let channel: String = row.try_get("channel_uid")?;
    let sender: String = row.try_get("sender_uid")?;
    if shared {
        conversations::access_shared(tx, claims, &channel).await?;
    } else {
        access(tx, claims, &channel, write).await?;
    }
    // A write's channel lock settles a concurrent message delete as well as
    // membership removal. Never authorize from the earlier unlocked snapshot.
    if write
        && query(&format!(
            "SELECT uid FROM mx_workspace.messages WHERE uid=$1 AND deleted_at IS NULL {}",
            if shared { "FOR SHARE" } else { "FOR UPDATE" }
        ))
        .bind(uid)
        .fetch_optional(&mut **tx)
        .await?
        .is_none()
    {
        return Err(Error::NotFound);
    }
    Ok((channel, sender))
}
impl Database {
    pub(crate) async fn conversation_files(
        &self,
        claims: &Claims,
        channel: &str,
        needle: &str,
        limit: usize,
        offset: usize,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        access(&mut tx, claims, channel, false).await?;
        let needle = conversations::clean(needle, 200);
        let total:i64=query("SELECT count(*) FROM mx_workspace.message_files f JOIN mx_workspace.messages m ON m.uid=f.message_uid WHERE m.channel_uid=$1 AND m.deleted_at IS NULL AND f.deleted_at IS NULL AND strpos(lower(f.file_name COLLATE \"C\"),lower($2 COLLATE \"C\"))>0").bind(channel).bind(&needle).fetch_one(&mut *tx).await?.try_get(0)?;
        let rows=query("SELECT f.uid,f.message_uid,f.file_name,f.mime_type,f.total_bytes,f.created_at,m.sender_uid,u.name AS sender_name,m.created_at AS message_created_at FROM mx_workspace.message_files f JOIN mx_workspace.messages m ON m.uid=f.message_uid JOIN mx_workspace.users u ON u.uid=m.sender_uid WHERE m.channel_uid=$1 AND m.deleted_at IS NULL AND f.deleted_at IS NULL AND strpos(lower(f.file_name COLLATE \"C\"),lower($2 COLLATE \"C\"))>0 ORDER BY f.created_at DESC,f.uid DESC LIMIT $3 OFFSET $4")
            .bind(channel).bind(needle).bind(limit.clamp(1,100) as i64).bind(offset.min(100_000) as i64).fetch_all(&mut *tx).await?;
        let files=rows.iter().map(|r|->Result<Value>{Ok(json!({"uid":r.try_get::<String,_>("uid")?,"message_uid":r.try_get::<String,_>("message_uid")?,"file_name":r.try_get::<String,_>("file_name")?,"mime_type":r.try_get::<String,_>("mime_type")?,"size":r.try_get::<i64,_>("total_bytes")?,"created_at":r.try_get::<i64,_>("created_at")?,"sender_uid":r.try_get::<String,_>("sender_uid")?,"sender_name":r.try_get::<String,_>("sender_name")?,"message_created_at":r.try_get::<i64,_>("message_created_at")?}))}).collect::<Result<Vec<_>>>()?;
        tx.commit().await?;
        Ok(json!({"files":files,"total":total}))
    }
    pub(crate) async fn conversation_messages(
        &self,
        claims: &Claims,
        channel: &str,
        before: Option<i64>,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        access(&mut tx, claims, channel, false).await?;
        let config: crate::api::deployment::DeploymentConfig =
            query("SELECT config FROM mx_workspace.deployment_config WHERE singleton")
                .fetch_one(&mut *tx)
                .await?
                .try_get::<Json<crate::api::deployment::DeploymentConfig>, _>(0)?
                .0;
        let page_size = crate::api::deployment::normalize_config(config)
            .collaboration
            .message_page_size;
        let ids=query("SELECT uid FROM mx_workspace.messages WHERE channel_uid=$1 AND sequence<$2 ORDER BY sequence DESC LIMIT $3")
            .bind(channel).bind(before.unwrap_or(i64::MAX)).bind((page_size+1) as i64).fetch_all(&mut *tx).await?;
        let mut messages = Vec::new();
        for row in ids.iter().take(page_size) {
            messages.push(present(&mut tx, claims, &row.try_get::<String, _>(0)?).await?);
        }
        messages.reverse();
        let pins=query("SELECT message_uid FROM mx_workspace.message_pins WHERE channel_uid=$1 ORDER BY pinned_at DESC,message_uid LIMIT 100").bind(channel).fetch_all(&mut *tx).await?;
        let mut pinned = Vec::new();
        for row in pins {
            pinned.push(present(&mut tx, claims, &row.try_get::<String, _>(0)?).await?);
        }
        let states = read_states(&mut tx, channel).await?;
        tx.commit().await?;
        Ok(
            json!({"messages":messages,"pinned_messages":pinned,"read_states":states,"has_more":ids.len()>page_size,"page_size":page_size}),
        )
    }
    pub(crate) async fn search_conversation(
        &self,
        claims: &Claims,
        channel: &str,
        needle: &str,
        limit: usize,
        exact_message: Option<&str>,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        access(&mut tx, claims, channel, false).await?;
        let needle = conversations::clean(needle, 200);
        let mut messages = Vec::new();
        if let Some(uid) = exact_message {
            let exists = query("SELECT 1 FROM mx_workspace.messages WHERE uid=$1 AND channel_uid=$2 AND deleted_at IS NULL")
                .bind(uid).bind(channel).fetch_optional(&mut *tx).await?.is_some();
            if exists {
                messages.push(present(&mut tx, claims, uid).await?);
            }
        } else if !needle.is_empty() {
            let ids=query("SELECT uid FROM mx_workspace.messages m WHERE channel_uid=$1 AND deleted_at IS NULL AND (strpos(lower(body COLLATE \"C\"),lower($2 COLLATE \"C\"))>0 OR EXISTS(SELECT FROM mx_workspace.message_files f WHERE f.message_uid=m.uid AND f.deleted_at IS NULL AND strpos(lower(f.file_name COLLATE \"C\"),lower($2 COLLATE \"C\"))>0)) ORDER BY sequence DESC LIMIT $3")
                .bind(channel).bind(needle).bind(limit.clamp(1,100) as i64).fetch_all(&mut *tx).await?;
            for r in ids {
                messages.push(present(&mut tx, claims, &r.try_get::<String, _>(0)?).await?);
            }
        }
        tx.commit().await?;
        Ok(json!({"messages":messages}))
    }
    pub(crate) async fn send_conversation_message(
        &self,
        claims: &Claims,
        channel: &str,
        request: SendMessageRequest,
    ) -> Result<(Value, bool)> {
        self.require_ready()?;
        let operation=ClientOperation::parse(request.operation_uid.clone(),&json!({"body":request.body,"reply":request.reply_to_uid,"mentions":request.mention_uids,"records":request.record_uids})).map_err(Error::Validation)?;
        let body = conversations::message_text(&request.body);
        if body.is_empty() {
            return Err(Error::Validation("Message cannot be empty.".into()));
        }
        let mut tx = self.pool.begin().await?;
        access(&mut tx, claims, channel, true).await?;
        let scope = format!("message:create:{channel}");
        if let Some(op) = &operation {
            if let Some(row)=query("SELECT fingerprint,resource_uid FROM mx_workspace.client_operations WHERE actor_uid=$1 AND scope=$2 AND operation_uid=$3").bind(&claims.uid).bind(&scope).bind(Uuid::parse_str(&op.key).map_err(|_|Error::Identity)?).fetch_optional(&mut *tx).await? {
                if row.try_get::<String,_>("fingerprint")?!=op.fingerprint{return Err(Error::Conflict("This message operation belongs to different entries. Reconcile the original send."));}
                let message=present(&mut tx,claims,&row.try_get::<String,_>("resource_uid")?).await?;tx.commit().await?;return Ok((message,false));
            }
        }
        if let Some(reply) = &request.reply_to_uid {
            if query("SELECT uid FROM mx_workspace.messages WHERE uid=$1 AND channel_uid=$2 AND deleted_at IS NULL").bind(reply).bind(channel).fetch_optional(&mut *tx).await?.is_none(){return Err(Error::Validation("The message being replied to is unavailable.".into()));}
        }
        let uid = insert_message(
            &mut tx,
            claims,
            channel,
            &body,
            request.reply_to_uid.as_deref(),
            None,
        )
        .await?;
        let recipients = members(&mut tx, channel).await?;
        let mentioned: Vec<String> = request
            .mention_uids
            .into_iter()
            .filter(|u| u != &claims.uid && recipients.contains(u))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        query("INSERT INTO mx_workspace.message_mentions SELECT $1,unnest($2::text[])")
            .bind(&uid)
            .bind(&mentioned)
            .execute(&mut *tx)
            .await?;
        for record in request.record_uids.into_iter().collect::<BTreeSet<_>>() {
            let module: String = query(
                "SELECT module_uid FROM mx_workspace.records WHERE uid=$1 AND deleted_at IS NULL",
            )
            .bind(&record)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Error::NotFound)?
            .try_get(0)?;
            if !can(&mut tx, claims, &module, "read").await? {
                return Err(Error::Forbidden);
            }
            records::visible(&mut tx, claims, &module, &record, false).await?;
            query("INSERT INTO mx_workspace.message_record_links VALUES($1,$2)")
                .bind(&uid)
                .bind(record)
                .execute(&mut *tx)
                .await?;
        }
        if let Some(op) = operation {
            query("INSERT INTO mx_workspace.client_operations VALUES($1,$2,$3,$4,$5,$6)")
                .bind(&claims.uid)
                .bind(scope)
                .bind(Uuid::parse_str(&op.key).map_err(|_| Error::Identity)?)
                .bind(op.fingerprint)
                .bind(&uid)
                .bind(chrono::Utc::now().timestamp_millis())
                .execute(&mut *tx)
                .await?;
        }
        invalidations(
            &mut tx,
            claims,
            channel,
            "message.created",
            Some(&uid),
            &recipients,
        )
        .await?;
        let sender: String = query("SELECT name FROM mx_workspace.users WHERE uid=$1")
            .bind(&claims.uid)
            .fetch_one(&mut *tx)
            .await?
            .try_get(0)?;
        // One durable fan-out job, paged to 64 eligible current members per
        // delivery transaction. Do not create one worker transaction per person.
        super::modules::event(&mut tx,claims,None,"message.notice",json!({"channel_uid":channel,"message_uid":uid,"sender_name":sender,"body":body.chars().take(240).collect::<String>(),"mention_uids":mentioned})).await?;
        let result = present(&mut tx, claims, &uid).await?;
        tx.commit().await?;
        Ok((result, true))
    }
    pub(crate) async fn change_conversation_message(
        &self,
        claims: &Claims,
        uid: &str,
        body: Option<&str>,
        emoji: Option<&str>,
        pin: Option<bool>,
        delete: bool,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let (channel, sender) = selected_message(&mut tx, claims, uid, true).await?;
        let (kind, _, role) = access(&mut tx, claims, &channel, true).await?;
        if delete {
            if sender != claims.uid && !matches!(role.as_str(), "owner" | "admin") {
                return Err(Error::Forbidden);
            }
            query("DELETE FROM mx_workspace.message_pins WHERE message_uid=$1")
                .bind(uid)
                .execute(&mut *tx)
                .await?;
            query("UPDATE mx_workspace.messages SET deleted_at=$2 WHERE uid=$1")
                .bind(uid)
                .bind(chrono::Utc::now().timestamp_millis())
                .execute(&mut *tx)
                .await?;
        } else if let Some(body) = body {
            if sender != claims.uid {
                return Err(Error::Forbidden);
            }
            let body = conversations::message_text(body);
            if body.is_empty() {
                return Err(Error::Validation("Message cannot be empty.".into()));
            }
            query("UPDATE mx_workspace.messages SET body=$2,edited_at=$3 WHERE uid=$1")
                .bind(uid)
                .bind(body)
                .bind(chrono::Utc::now().timestamp_millis())
                .execute(&mut *tx)
                .await?;
        } else if let Some(emoji) = emoji {
            let emoji = emoji.trim();
            if !["👍", "❤️", "😂", "🎉", "😮", "😢"].contains(&emoji) {
                return Err(Error::Validation("Unsupported message reaction.".into()));
            }
            let removed=query("DELETE FROM mx_workspace.message_reactions WHERE message_uid=$1 AND user_uid=$2 AND emoji=$3").bind(uid).bind(&claims.uid).bind(&emoji).execute(&mut *tx).await?.rows_affected();
            if removed == 0 {
                query("INSERT INTO mx_workspace.message_reactions VALUES($1,$2,$3,$4)")
                    .bind(uid)
                    .bind(&claims.uid)
                    .bind(emoji)
                    .bind(chrono::Utc::now().timestamp_millis())
                    .execute(&mut *tx)
                    .await?;
            }
        } else if let Some(pin) = pin {
            if !crate::api::collaboration::can_pin_message(&kind, &role) {
                return Err(Error::Forbidden);
            }
            if pin {
                query("INSERT INTO mx_workspace.message_pins VALUES($1,$2,$3,$4) ON CONFLICT(message_uid) DO UPDATE SET pinned_by=excluded.pinned_by,pinned_at=excluded.pinned_at").bind(uid).bind(&channel).bind(&claims.uid).bind(chrono::Utc::now().timestamp_millis()).execute(&mut *tx).await?;
            } else {
                query("DELETE FROM mx_workspace.message_pins WHERE message_uid=$1")
                    .bind(uid)
                    .execute(&mut *tx)
                    .await?;
            }
        } else {
            return Err(Error::Validation("Select a message change.".into()));
        }
        let recipients = members(&mut tx, &channel).await?;
        invalidations(
            &mut tx,
            claims,
            &channel,
            if delete {
                "message.deleted"
            } else {
                "message.updated"
            },
            Some(uid),
            &recipients,
        )
        .await?;
        let result = present(&mut tx, claims, uid).await?;
        tx.commit().await?;
        Ok(result)
    }
    pub(crate) async fn read_conversation(&self, claims: &Claims, channel: &str) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        access(&mut tx, claims, channel, true).await?;
        let row=query("SELECT c.sequence,greatest($2,coalesce((SELECT max(created_at) FROM mx_workspace.messages WHERE channel_uid=c.uid),0)) AS at FROM mx_workspace.channels c WHERE c.uid=$1").bind(channel).bind(chrono::Utc::now().timestamp_millis()).fetch_one(&mut *tx).await?;
        let latest: i64 = row.try_get("sequence")?;
        let at: i64 = row.try_get("at")?;
        let changed=query("UPDATE mx_workspace.channel_members SET last_read_at=greatest(last_read_at,$3),last_read_message_id=$4 WHERE channel_uid=$1 AND user_uid=$2 AND last_read_message_id<$4").bind(channel).bind(&claims.uid).bind(at).bind(latest).execute(&mut *tx).await?.rows_affected()>0;
        let state = read_states(&mut tx, channel)
            .await?
            .into_iter()
            .find(|s| s["user_uid"] == claims.uid)
            .ok_or(Error::NotFound)?;
        let now = chrono::Utc::now().timestamp_millis();
        let count=query("UPDATE mx_workspace.notifications SET read_at=coalesce(read_at,$3) WHERE recipient_uid=$1 AND target_type='channel' AND target_uid=$2 AND read_at IS NULL AND (kind LIKE 'message.%' OR kind LIKE 'mention.%' OR kind LIKE 'file.%')").bind(&claims.uid).bind(channel).bind(now).execute(&mut *tx).await?.rows_affected();
        if changed {
            let recipients = members(&mut tx, channel).await?;
            for recipient in recipients {
                super::modules::event(
                    &mut tx,
                    claims,
                    Some(&recipient),
                    "channel.read",
                    json!({"channel_uid":channel,"read_state":state}),
                )
                .await?;
            }
        }
        if count > 0 {
            super::modules::event(
                &mut tx,
                claims,
                Some(&claims.uid),
                "notification.context_read",
                json!({"target_type":"channel","target_uid":channel,"updated":count}),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(json!({"read_state":state,"notifications_read":count}))
    }
}
