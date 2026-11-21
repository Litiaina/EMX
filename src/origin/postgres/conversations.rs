//! Native shared conversation directory. No SQLite or local membership cache.
use super::{
    Database, Error, Result,
    accounts::{actor, read_actor},
    modules::event,
    query,
};
use crate::{
    api::collaboration::{AddMemberRequest, CreateChannelRequest, UpdateChannelRequest},
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::{PgRow, Postgres};
use std::collections::BTreeSet;
use uuid::Uuid;

pub(super) fn clean(value: &str, maximum: usize) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(maximum)
        .collect()
}
pub(super) fn message_text(value: &str) -> String {
    value
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(20_000)
        .collect()
}
pub(super) async fn access(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    channel: &str,
    write: bool,
) -> Result<(String, String, String)> {
    access_locked(
        tx,
        claims,
        channel,
        if write { " FOR UPDATE OF c" } else { "" },
    )
    .await
}
/// File admission and reader pins need a stable membership/message scope, but
/// do not change the channel sequence. Shared ownership lets these unrelated
/// transactions group-commit while still fencing membership removal/deletion.
pub(super) async fn access_shared(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    channel: &str,
) -> Result<(String, String, String)> {
    access_locked(tx, claims, channel, " FOR SHARE OF c").await
}
async fn access_locked(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    channel: &str,
    suffix: &str,
) -> Result<(String, String, String)> {
    let write = !suffix.is_empty();
    if write {
        actor(tx, claims, false).await?;
    } else {
        read_actor(tx, claims).await?;
    }
    let row = query(&format!(
        "SELECT c.kind,c.invite_policy FROM mx_workspace.channels c WHERE c.uid=$1{suffix}"
    ))
    .bind(channel)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(Error::Forbidden)?;
    // A JOIN evaluated before waiting for the channel lock could retain the
    // old member role when another writer changed only the membership tuple.
    // Re-read membership in a fresh READ COMMITTED statement AFTER ownership.
    let role: String =
        query("SELECT role FROM mx_workspace.channel_members WHERE channel_uid=$1 AND user_uid=$2")
            .bind(channel)
            .bind(&claims.uid)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(Error::Forbidden)?
            .try_get(0)?;
    Ok((row.try_get("kind")?, row.try_get("invite_policy")?, role))
}
pub(super) async fn members(
    tx: &mut Transaction<'_, Postgres>,
    channel: &str,
) -> Result<Vec<String>> {
    query(
        "SELECT user_uid FROM mx_workspace.channel_members WHERE channel_uid=$1 ORDER BY user_uid",
    )
    .bind(channel)
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .map(|r| r.try_get(0).map_err(Into::into))
    .collect()
}
pub(super) async fn invalidations(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    channel: &str,
    kind: &str,
    uid: Option<&str>,
    recipients: &[String],
) -> Result<()> {
    let mut payload = json!({"channel_uid":channel});
    if let Some(uid) = uid {
        payload[if kind.starts_with("channel.member_") {
            "user_uid"
        } else {
            "uid"
        }] = json!(uid);
    }
    query("INSERT INTO mx_workspace.events(event_uid,recipient_uid,actor_uid,kind,payload,created_at) SELECT gen_random_uuid(),u.uid,$2,$3,$4,$5 FROM unnest($1::text[]) selected(uid) JOIN mx_workspace.users u ON u.uid=selected.uid")
        .bind(recipients).bind(&claims.uid).bind(kind).bind(Json(payload)).bind(chrono::Utc::now().timestamp_millis()).execute(&mut **tx).await?;
    Ok(())
}
pub(super) async fn insert_message(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    channel: &str,
    body: &str,
    reply: Option<&str>,
    event_kind: Option<&str>,
) -> Result<String> {
    // Channel metadata/membership and publication share this short row lock.
    // Sequence allocation is transactional, so an earlier message cannot commit
    // after a read watermark has already advanced past it.
    let sequence: i64 = query(
        "UPDATE mx_workspace.channels SET sequence=sequence+1 WHERE uid=$1 RETURNING sequence",
    )
    .bind(channel)
    .fetch_one(&mut **tx)
    .await?
    .try_get(0)?;
    let uid = Uuid::new_v4().to_string();
    query("INSERT INTO mx_workspace.messages(uid,channel_uid,sender_uid,body,reply_to_uid,event_kind,created_at,sequence) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(&uid).bind(channel).bind(&claims.uid).bind(body).bind(reply).bind(event_kind).bind(chrono::Utc::now().timestamp_millis()).bind(sequence).execute(&mut **tx).await?;
    Ok(uid)
}
async fn membership_message(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    channel: &str,
    target: &str,
    kind: &str,
) -> Result<String> {
    let actor_name: String = query("SELECT name FROM mx_workspace.users WHERE uid=$1")
        .bind(&claims.uid)
        .fetch_one(&mut **tx)
        .await?
        .try_get(0)?;
    let target_name: String = query("SELECT name FROM mx_workspace.users WHERE uid=$1")
        .bind(target)
        .fetch_one(&mut **tx)
        .await?
        .try_get(0)?;
    let body = match kind {
        "member_added" => format!("{target_name} was added by {actor_name}."),
        "member_left" => format!("{target_name} left the space."),
        _ => format!("{target_name} was removed by {actor_name}."),
    };
    insert_message(tx, claims, channel, &body, None, Some(kind)).await
}
fn member(row: &PgRow) -> Result<Value> {
    Ok(
        json!({"user_uid":row.try_get::<String,_>("user_uid")?,"user_name":row.try_get::<String,_>("name")?,"profile_photo_updated_at":row.try_get::<Option<i64>,_>("photo")?,"role":row.try_get::<String,_>("role")?,"joined_at":row.try_get::<i64,_>("joined_at")?}),
    )
}
async fn member_details(tx: &mut Transaction<'_, Postgres>, channel: &str) -> Result<Vec<Value>> {
    query("SELECT m.user_uid,u.name,m.role,m.joined_at,a.updated_at AS photo FROM mx_workspace.channel_members m JOIN mx_workspace.users u ON u.uid=m.user_uid LEFT JOIN mx_workspace.asset_slots a ON a.kind='profile_photo' AND a.owner_uid=u.uid AND a.object_uid IS NOT NULL WHERE m.channel_uid=$1 ORDER BY lower(u.name COLLATE \"C\"),m.user_uid")
        .bind(channel).fetch_all(&mut **tx).await?.iter().map(member).collect()
}
impl Database {
    pub(crate) async fn conversation_people(
        &self,
        claims: &Claims,
        needle: &str,
        limit: usize,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let limit = limit.clamp(1, 1000);
        let needle = clean(needle, 200);
        let rows=query("SELECT u.uid,u.name,a.updated_at AS photo FROM mx_workspace.users u LEFT JOIN mx_workspace.asset_slots a ON a.kind='profile_photo' AND a.owner_uid=u.uid AND a.object_uid IS NOT NULL WHERE u.uid<>$1 AND strpos(lower(u.name COLLATE \"C\"),lower($2 COLLATE \"C\"))>0 ORDER BY lower(u.name COLLATE \"C\"),u.uid LIMIT $3")
            .bind(&claims.uid).bind(needle).bind((limit+1) as i64).fetch_all(&mut *tx).await?;
        let people=rows.iter().take(limit).map(|r|->Result<Value>{Ok(json!({"uid":r.try_get::<String,_>("uid")?,"name":r.try_get::<String,_>("name")?,"profile_photo_updated_at":r.try_get::<Option<i64>,_>("photo")?}))}).collect::<Result<Vec<_>>>()?;
        tx.commit().await?;
        Ok(json!({"people":people,"has_more":rows.len()>limit}))
    }
    pub(crate) async fn conversations(&self, claims: &Claims) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let rows=query("SELECT c.uid,c.kind,CASE WHEN c.kind='direct' THEN coalesce(other.name,c.name) ELSE c.name END AS name,c.description,c.created_by,c.created_at,m.role,m.notification_level,c.invite_policy,(SELECT count(*) FROM mx_workspace.channel_members n WHERE n.channel_uid=c.uid) AS member_count,(SELECT count(*) FROM mx_workspace.messages n WHERE n.channel_uid=c.uid AND n.sequence>m.last_read_message_id AND n.sender_uid<>$1) AS unread_count,(SELECT max(created_at) FROM mx_workspace.messages n WHERE n.channel_uid=c.uid) AS last_message_at,other.uid AS direct_user_uid FROM mx_workspace.channel_members m JOIN mx_workspace.channels c ON c.uid=m.channel_uid LEFT JOIN mx_workspace.channel_members om ON c.kind='direct' AND om.channel_uid=c.uid AND om.user_uid<>$1 LEFT JOIN mx_workspace.users other ON other.uid=om.user_uid WHERE m.user_uid=$1 AND c.archived_at IS NULL ORDER BY coalesce((SELECT max(created_at) FROM mx_workspace.messages n WHERE n.channel_uid=c.uid),c.created_at) DESC,c.uid")
            .bind(&claims.uid).fetch_all(&mut *tx).await?;
        let channels=rows.iter().map(|r|->Result<Value>{Ok(json!({"uid":r.try_get::<String,_>("uid")?,"kind":r.try_get::<String,_>("kind")?,"name":r.try_get::<String,_>("name")?,"description":r.try_get::<String,_>("description")?,"created_by":r.try_get::<String,_>("created_by")?,"created_at":r.try_get::<i64,_>("created_at")?,"role":r.try_get::<String,_>("role")?,"notification_level":r.try_get::<String,_>("notification_level")?,"invite_policy":r.try_get::<String,_>("invite_policy")?,"member_count":r.try_get::<i64,_>("member_count")?,"unread_count":r.try_get::<i64,_>("unread_count")?,"last_message_at":r.try_get::<Option<i64>,_>("last_message_at")?,"direct_user_uid":r.try_get::<Option<String>,_>("direct_user_uid")?}))}).collect::<Result<Vec<_>>>()?;
        tx.commit().await?;
        Ok(json!({"channels":channels}))
    }
    pub(crate) async fn create_conversation(
        &self,
        claims: &Claims,
        request: CreateChannelRequest,
    ) -> Result<String> {
        self.require_ready()?;
        let name = clean(&request.name, 80);
        let description = clean(&request.description, 500);
        if name.is_empty() || !matches!(request.kind.as_str(), "channel" | "group") {
            return Err(Error::Validation(
                "Enter a space name and a channel or group kind.".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        let uid = Uuid::new_v4().to_string();
        let now = chrono::Utc::now().timestamp_millis();
        query("INSERT INTO mx_workspace.channels(uid,kind,name,description,created_by,created_at) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(&uid).bind(request.kind).bind(name).bind(description).bind(&claims.uid).bind(now).execute(&mut *tx).await?;
        query("INSERT INTO mx_workspace.channel_members(channel_uid,user_uid,role,joined_at) VALUES($1,$2,'owner',$3)").bind(&uid).bind(&claims.uid).bind(now).execute(&mut *tx).await?;
        let selected: Vec<String> = request
            .member_uids
            .into_iter()
            .filter(|u| !u.trim().is_empty() && u != &claims.uid)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        query("INSERT INTO mx_workspace.channel_members(channel_uid,user_uid,joined_at) SELECT $1,uid,$3 FROM mx_workspace.users WHERE uid=ANY($2)")
            .bind(&uid).bind(selected).bind(now).execute(&mut *tx).await?;
        let recipients = members(&mut tx, &uid).await?;
        invalidations(&mut tx, claims, &uid, "channel.created", None, &recipients).await?;
        tx.commit().await?;
        Ok(uid)
    }
    pub(crate) async fn direct_conversation(
        &self,
        claims: &Claims,
        other: &str,
    ) -> Result<(String, bool)> {
        self.require_ready()?;
        let other = other.trim();
        if other.is_empty() || other == claims.uid {
            return Err(Error::Validation("Select another account.".into()));
        }
        let mut pair = [claims.uid.as_str(), other];
        pair.sort();
        let key = serde_json::to_string(&pair).map_err(|_| Error::Identity)?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        // A pair-scoped database lock, not an application-wide chat writer.
        query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
            .bind(format!("origin:direct:{key}"))
            .execute(&mut *tx)
            .await?;
        if let Some(row) = query("SELECT uid FROM mx_workspace.channels WHERE direct_key=$1")
            .bind(&key)
            .fetch_optional(&mut *tx)
            .await?
        {
            let uid: String = row.try_get(0)?;
            access(&mut tx, claims, &uid, false).await?;
            tx.commit().await?;
            return Ok((uid, false));
        }
        if query("SELECT uid FROM mx_workspace.users WHERE uid=$1 FOR KEY SHARE")
            .bind(other)
            .fetch_optional(&mut *tx)
            .await?
            .is_none()
        {
            return Err(Error::NotFound);
        }
        let uid = Uuid::new_v4().to_string();
        let now = chrono::Utc::now().timestamp_millis();
        query("INSERT INTO mx_workspace.channels(uid,kind,name,direct_key,created_by,created_at) VALUES($1,'direct','Direct message',$2,$3,$4)").bind(&uid).bind(key).bind(&claims.uid).bind(now).execute(&mut *tx).await?;
        for member in pair {
            query("INSERT INTO mx_workspace.channel_members(channel_uid,user_uid,joined_at) VALUES($1,$2,$3)").bind(&uid).bind(member).bind(now).execute(&mut *tx).await?;
        }
        invalidations(
            &mut tx,
            claims,
            &uid,
            "channel.created",
            None,
            &[other.to_owned()],
        )
        .await?;
        tx.commit().await?;
        Ok((uid, true))
    }
    pub(crate) async fn conversation_members(
        &self,
        claims: &Claims,
        channel: &str,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        access(&mut tx, claims, channel, false).await?;
        let result = member_details(&mut tx, channel).await?;
        tx.commit().await?;
        Ok(json!({"members":result}))
    }
    pub(crate) async fn change_conversation(
        &self,
        claims: &Claims,
        channel: &str,
        request: UpdateChannelRequest,
    ) -> Result<()> {
        self.require_ready()?;
        let name = clean(&request.name, 80);
        let description = clean(&request.description, 500);
        let policy = request.invite_policy.map(|p| p.trim().to_owned());
        if name.is_empty()
            || policy
                .as_deref()
                .is_some_and(|p| !matches!(p, "owner" | "admins" | "members"))
        {
            return Err(Error::Validation(
                "Enter a space name and a valid invitation policy.".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        let (kind, current, role) = access(&mut tx, claims, channel, true).await?;
        if kind == "direct"
            || !matches!(role.as_str(), "owner" | "admin")
            || policy
                .as_ref()
                .is_some_and(|p| p != &current && role != "owner")
        {
            return Err(Error::Forbidden);
        }
        if query("UPDATE mx_workspace.channels SET name=$2,description=$3,invite_policy=coalesce($4,invite_policy) WHERE uid=$1 AND archived_at IS NULL")
            .bind(channel).bind(name).bind(description).bind(policy).execute(&mut *tx).await?.rows_affected()!=1{return Err(Error::NotFound);}
        let recipients = members(&mut tx, channel).await?;
        invalidations(
            &mut tx,
            claims,
            channel,
            "channel.updated",
            None,
            &recipients,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn save_conversation_member(
        &self,
        claims: &Claims,
        channel: &str,
        request: AddMemberRequest,
    ) -> Result<Value> {
        self.require_ready()?;
        if !matches!(request.role.as_str(), "owner" | "admin" | "member") {
            return Err(Error::Validation(
                "Role must be owner, admin or member.".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        let (kind, policy, role) = access(&mut tx, claims, channel, true).await?;
        if kind == "direct" {
            return Err(Error::Forbidden);
        }
        if query("SELECT uid FROM mx_workspace.users WHERE uid=$1 FOR KEY SHARE")
            .bind(&request.user_uid)
            .fetch_optional(&mut *tx)
            .await?
            .is_none()
        {
            return Err(Error::NotFound);
        }
        let existing = query(
            "SELECT role FROM mx_workspace.channel_members WHERE channel_uid=$1 AND user_uid=$2",
        )
        .bind(channel)
        .bind(&request.user_uid)
        .fetch_optional(&mut *tx)
        .await?
        .map(|r| r.try_get::<String, _>(0))
        .transpose()?;
        let added = existing.is_none();
        if added && !crate::api::collaboration::can_invite_member(&role, &policy) {
            return Err(Error::Forbidden);
        }
        crate::api::collaboration::validate_member_save_permission(
            &role,
            &request.role,
            existing.as_deref(),
        )
        .map_err(|_| Error::Forbidden)?;
        if request.role == "owner" {
            query("UPDATE mx_workspace.channel_members SET role='admin' WHERE channel_uid=$1 AND user_uid=$2 AND role='owner'").bind(channel).bind(&claims.uid).execute(&mut *tx).await?;
            query("UPDATE mx_workspace.channel_members SET role='owner' WHERE channel_uid=$1 AND user_uid=$2").bind(channel).bind(&request.user_uid).execute(&mut *tx).await?;
        } else {
            query("INSERT INTO mx_workspace.channel_members(channel_uid,user_uid,role,joined_at) VALUES($1,$2,$3,$4) ON CONFLICT(channel_uid,user_uid) DO UPDATE SET role=excluded.role")
                .bind(channel).bind(&request.user_uid).bind(&request.role).bind(chrono::Utc::now().timestamp_millis()).execute(&mut *tx).await?;
        }
        let recipients = members(&mut tx, channel).await?;
        if added {
            let uid =
                membership_message(&mut tx, claims, channel, &request.user_uid, "member_added")
                    .await?;
            invalidations(
                &mut tx,
                claims,
                channel,
                "message.created",
                Some(&uid),
                &recipients,
            )
            .await?;
        }
        invalidations(
            &mut tx,
            claims,
            channel,
            if added {
                "channel.member_added"
            } else {
                "channel.member_updated"
            },
            Some(&request.user_uid),
            &recipients,
        )
        .await?;
        if added {
            let notice = crate::api::notifications::NewNotification {
                recipient_uid: request.user_uid.clone(),
                kind: "channel.member_added".into(),
                title: "Added to a collaboration channel".into(),
                body: "Open MX Collaboration to view the conversation.".into(),
                actor_uid: Some(claims.uid.clone()),
                target_type: Some("channel".into()),
                target_uid: Some(channel.into()),
                module_uid: None,
                data: json!({}),
                dedup_key: None,
                mandatory: false,
            };
            event(
                &mut tx,
                claims,
                Some(&request.user_uid),
                "notification.queued",
                serde_json::to_value(notice).map_err(|_| Error::Identity)?,
            )
            .await?;
        }
        let value = member_details(&mut tx, channel)
            .await?
            .into_iter()
            .find(|v| v["user_uid"] == request.user_uid)
            .ok_or(Error::NotFound)?;
        tx.commit().await?;
        Ok(json!({"response":"channel member saved","member":value}))
    }
    pub(crate) async fn remove_conversation_member(
        &self,
        claims: &Claims,
        channel: &str,
        target: &str,
    ) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let (kind, _, role) = access(&mut tx, claims, channel, true).await?;
        if kind == "direct" {
            return Err(Error::Forbidden);
        }
        let target_role: String = query(
            "SELECT role FROM mx_workspace.channel_members WHERE channel_uid=$1 AND user_uid=$2",
        )
        .bind(channel)
        .bind(target)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::NotFound)?
        .try_get(0)?;
        crate::api::collaboration::validate_member_remove_permission(
            &claims.uid,
            target,
            &role,
            &target_role,
        )
        .map_err(|_| Error::Forbidden)?;
        let recipients = members(&mut tx, channel).await?;
        let uid = membership_message(
            &mut tx,
            claims,
            channel,
            target,
            if target == claims.uid {
                "member_left"
            } else {
                "member_removed"
            },
        )
        .await?;
        query("DELETE FROM mx_workspace.channel_members WHERE channel_uid=$1 AND user_uid=$2")
            .bind(channel)
            .bind(target)
            .execute(&mut *tx)
            .await?;
        super::calls::evict(
            &mut tx,
            channel,
            target,
            None,
            Some(&claims.uid),
            "access_revoked",
        )
        .await?;
        invalidations(
            &mut tx,
            claims,
            channel,
            "channel.member_removed",
            Some(target),
            &recipients,
        )
        .await?;
        let remaining = members(&mut tx, channel).await?;
        invalidations(
            &mut tx,
            claims,
            channel,
            "message.created",
            Some(&uid),
            &remaining,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
