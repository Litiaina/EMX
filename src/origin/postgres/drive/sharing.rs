use super::super::{conversations, modules::event};
use super::*;
use crate::api::notifications::NewNotification;

async fn details(tx: &mut Transaction<'_, Postgres>, uid: &str) -> Result<Vec<Value>> {
    query("SELECT g.space_uid,s.name,s.kind,g.role,s.archived_at,(SELECT count(*) FROM mx_workspace.channel_members m WHERE m.channel_uid=s.uid) AS members FROM mx_workspace.drive_space_grants g JOIN mx_workspace.channels s ON s.uid=g.space_uid WHERE g.item_uid=$1 ORDER BY lower(s.name COLLATE \"C\"),s.uid")
 .bind(uid).fetch_all(&mut **tx).await?.iter().map(|r|->Result<Value>{Ok(json!({"space_uid":r.try_get::<String,_>("space_uid")?,"name":r.try_get::<String,_>("name")?,"kind":r.try_get::<String,_>("kind")?,"role":r.try_get::<String,_>("role")?,"archived":r.try_get::<Option<i64>,_>("archived_at")?.is_some(),"members":r.try_get::<i64,_>("members")?}))}).collect()
}
async fn users(tx: &mut Transaction<'_, Postgres>, uid: &str) -> Result<Vec<Value>> {
    query("SELECT g.user_uid,u.name,u.email,g.role FROM mx_workspace.drive_grants g JOIN mx_workspace.users u ON u.uid=g.user_uid WHERE g.item_uid=$1 ORDER BY lower(u.name COLLATE \"C\"),u.uid")
 .bind(uid).fetch_all(&mut **tx).await?.iter().map(|r|->Result<Value>{Ok(json!({"user_uid":r.try_get::<String,_>("user_uid")?,"name":r.try_get::<String,_>("name")?,"email":r.try_get::<String,_>("email")?,"role":r.try_get::<String,_>("role")?}))}).collect()
}
async fn direct(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    target: &str,
    create: bool,
) -> Result<Option<String>> {
    let mut pair = [claims.uid.as_str(), target];
    pair.sort();
    let key = serde_json::to_string(&pair).map_err(|_| Error::Identity)?;
    query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(format!("origin:direct:{key}"))
        .execute(&mut **tx)
        .await?;
    if let Some(r) = query("SELECT uid FROM mx_workspace.channels WHERE direct_key=$1")
        .bind(&key)
        .fetch_optional(&mut **tx)
        .await?
    {
        return Ok(Some(r.try_get(0)?));
    }
    if !create {
        return Ok(None);
    }
    let uid = Uuid::new_v4().to_string();
    query("INSERT INTO mx_workspace.channels(uid,kind,name,direct_key,created_by,created_at) VALUES($1,'direct','Direct message',$2,$3,$4)").bind(&uid).bind(&key).bind(&claims.uid).bind(now()).execute(&mut **tx).await?;
    for user in pair {
        query("INSERT INTO mx_workspace.channel_members(channel_uid,user_uid,joined_at) VALUES($1,$2,$3)").bind(&uid).bind(user).bind(now()).execute(&mut **tx).await?;
    }
    Ok(Some(uid))
}
pub(in crate::origin::postgres) async fn message_links(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    message: &str,
) -> Result<Vec<Value>> {
    let rows=query("SELECT item_uid FROM mx_workspace.message_drive_links WHERE message_uid=$1 ORDER BY item_uid").bind(message).fetch_all(&mut **tx).await?;
    let mut links = Vec::new();
    for r in rows {
        let uid: String = r.try_get(0)?;
        links.push(match accessible(tx, &uid, &claims.uid, false).await {
            Ok(item) => json!({"uid":uid,"item":item,"unavailable":false}),
            Err(Error::NotFound) => json!({"uid":uid,"unavailable":true}),
            Err(e) => return Err(e),
        });
    }
    Ok(links)
}
impl Database {
    pub(crate) async fn conversation_drive_items(
        &self,
        claims: &Claims,
        channel: &str,
        needle: &str,
        offset: usize,
    ) -> Result<Value> {
        self.require_ready()?;
        if needle.len() > 240 {
            return Err(Error::Validation(
                "Search must be at most 240 bytes.".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        conversations::access(&mut tx, claims, channel, false).await?;
        let archived: Option<i64> =
            query("SELECT archived_at FROM mx_workspace.channels WHERE uid=$1")
                .bind(channel)
                .fetch_one(&mut *tx)
                .await?
                .try_get(0)?;
        if archived.is_some() {
            return Err(Error::NotFound);
        }
        let cte = "WITH roots(uid) AS (SELECT item_uid FROM mx_workspace.drive_space_grants WHERE space_uid=$1 UNION SELECT g.item_uid FROM mx_workspace.drive_grants g JOIN mx_workspace.drive_items i ON i.uid=g.item_uid JOIN mx_workspace.channels s ON s.uid=$1 AND s.kind='direct' JOIN mx_workspace.channel_members a ON a.channel_uid=s.uid AND a.user_uid=i.owner_uid JOIN mx_workspace.channel_members b ON b.channel_uid=s.uid AND b.user_uid=g.user_uid WHERE a.user_uid<>b.user_uid)";
        let filter = "i.uid IN (SELECT uid FROM roots) AND mx_workspace.drive_role(i.uid,$2) IS NOT NULL AND ($3='' OR strpos(lower(i.name COLLATE \"C\"),lower($3 COLLATE \"C\"))>0)";
        let total: i64 = query(&format!(
            "{cte} SELECT count(*) FROM mx_workspace.drive_items i WHERE {filter}"
        ))
        .bind(channel)
        .bind(&claims.uid)
        .bind(needle)
        .fetch_one(&mut *tx)
        .await?
        .try_get(0)?;
        let offset = offset.min(total.saturating_sub(1).max(0) as usize / 50 * 50);
        let rows=query(&format!("{cte} SELECT i.uid FROM mx_workspace.drive_items i WHERE {filter} ORDER BY i.kind DESC,i.updated_at DESC,i.uid LIMIT 50 OFFSET $4"))
            .bind(channel).bind(&claims.uid).bind(needle).bind(offset as i64).fetch_all(&mut *tx).await?;
        let mut items = Vec::new();
        for r in rows {
            items.push(accessible(&mut tx, &r.try_get::<String, _>(0)?, &claims.uid, false).await?);
        }
        let result = json!({"items":items,"total":total,"offset":offset,"limit":50,"has_more":offset+items.len()<total as usize});
        tx.commit().await?;
        Ok(result)
    }
    pub(crate) async fn drive_sharing(&self, claims: &Claims, uid: &str) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        owner(&mut tx, uid, &claims.uid, false).await?;
        let users = users(&mut tx, uid).await?;
        let spaces = details(&mut tx, uid).await?;
        let links=query("SELECT uid,expires_at,created_at FROM mx_workspace.drive_links WHERE item_uid=$1 AND revoked_at IS NULL ORDER BY created_at DESC,uid").bind(uid).fetch_all(&mut *tx).await?.iter().map(|r|->Result<Value>{Ok(json!({"uid":r.try_get::<String,_>("uid")?,"expires_at":r.try_get::<Option<i64>,_>("expires_at")?,"created_at":r.try_get::<i64,_>("created_at")?}))}).collect::<Result<Vec<_>>>()?;
        let mut inherited = Vec::new();
        for r in ancestors(&mut tx, uid).await?.into_iter().skip(1) {
            let id: String = r.try_get("uid")?;
            let from: String = r.try_get("name")?;
            for user in self::users(&mut tx, &id).await? {
                inherited.push(json!({"name":user["name"],"detail":user["email"],"role":user["role"],"kind":"account","from":from}));
            }
            for space in details(&mut tx, &id).await? {
                if space["archived"] != true {
                    inherited.push(json!({"name":space["name"],"detail":"Collaboration space","role":space["role"],"kind":"space","from":from}));
                }
            }
        }
        tx.commit().await?;
        Ok(json!({"users":users,"spaces":spaces,"links":links,"inherited":inherited}))
    }
    pub(crate) async fn grant_drive(
        &self,
        claims: &Claims,
        uid: &str,
        user: Option<&str>,
        space: Option<&str>,
        role: Option<&str>,
    ) -> Result<Value> {
        self.require_ready()?;
        if user.is_some() == space.is_some()
            || role.is_some_and(|v| !matches!(v, "viewer" | "editor"))
        {
            return Err(Error::Validation(
                "Choose exactly one account or space and viewer or editor access.".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        lock_owner(&mut tx, &claims.uid).await?;
        let item = owner(&mut tx, uid, &claims.uid, false).await?;
        let (table, column, target) = if let Some(user) = user {
            if user == claims.uid {
                return Err(Error::Validation(
                    "The owner already has full access.".into(),
                ));
            }
            if query("SELECT uid FROM mx_workspace.users WHERE uid=$1 FOR KEY SHARE")
                .bind(user)
                .fetch_optional(&mut *tx)
                .await?
                .is_none()
            {
                return Err(Error::NotFound);
            }
            ("drive_grants", "user_uid", user)
        } else {
            ("drive_space_grants", "space_uid", space.unwrap())
        };
        let previous = query(&format!(
            "SELECT role FROM mx_workspace.{table} WHERE item_uid=$1 AND {column}=$2"
        ))
        .bind(uid)
        .bind(target)
        .fetch_optional(&mut *tx)
        .await?
        .map(|r| r.try_get::<String, _>(0))
        .transpose()?;
        if previous.as_deref() == role {
            tx.commit().await?;
            return Ok(json!({"ok":true,"changed":false,"channel_uid":null,"message_uid":null}));
        }
        if let Some(space) = space {
            if role.is_some() {
                let (kind, _, _) = conversations::access(&mut tx, claims, space, true).await?;
                let archived: Option<i64> =
                    query("SELECT archived_at FROM mx_workspace.channels WHERE uid=$1")
                        .bind(space)
                        .fetch_one(&mut *tx)
                        .await?
                        .try_get(0)?;
                if kind == "direct" || archived.is_some() {
                    return Err(Error::NotFound);
                }
            }
        }
        if let Some(role) = role {
            query(&format!("INSERT INTO mx_workspace.{table}(item_uid,{column},role) VALUES($1,$2,$3) ON CONFLICT(item_uid,{column}) DO UPDATE SET role=excluded.role")).bind(uid).bind(target).bind(role).execute(&mut *tx).await?;
        } else {
            query(&format!(
                "DELETE FROM mx_workspace.{table} WHERE item_uid=$1 AND {column}=$2"
            ))
            .bind(uid)
            .bind(target)
            .execute(&mut *tx)
            .await?;
        }
        activity(
            &mut tx,
            uid,
            &claims.uid,
            "sharing.changed",
            json!({"user_uid":user,"space_uid":space,"previous_role":previous,"new_role":role}),
        )
        .await?;
        let channel = if let Some(space) = space {
            Some(space.to_owned())
        } else {
            direct(&mut tx, claims, user.unwrap(), role.is_some()).await?
        };
        let mut message = None;
        if let Some(channel) = &channel {
            query("SELECT uid FROM mx_workspace.channels WHERE uid=$1 FOR UPDATE")
                .bind(channel)
                .fetch_one(&mut *tx)
                .await?;
            if let Some(role) = role {
                let body = format!(
                    "{} EMX Drive {} · {role} access",
                    if previous.is_none() {
                        "Shared an"
                    } else {
                        "Updated an"
                    },
                    item["kind"].as_str().unwrap_or("item")
                );
                let id = conversations::insert_message(&mut tx, claims, channel, &body, None, None)
                    .await?;
                query("INSERT INTO mx_workspace.message_drive_links VALUES($1,$2)")
                    .bind(&id)
                    .bind(uid)
                    .execute(&mut *tx)
                    .await?;
                let actor_name: String = query("SELECT name FROM mx_workspace.users WHERE uid=$1")
                    .bind(&claims.uid)
                    .fetch_one(&mut *tx)
                    .await?
                    .try_get(0)?;
                let members=query("SELECT user_uid,notification_level FROM mx_workspace.channel_members WHERE channel_uid=$1 ORDER BY user_uid").bind(channel).fetch_all(&mut *tx).await?;
                for member in members {
                    let recipient: String = member.try_get("user_uid")?;
                    let level: String = member.try_get("notification_level")?;
                    if recipient == claims.uid
                        || level == "muted"
                        || (space.is_some() && level == "mentions")
                    {
                        continue;
                    }
                    let request = NewNotification {
                        recipient_uid: recipient.clone(),
                        kind: "file.shared".into(),
                        title: format!(
                            "{actor_name} {} a Drive {}",
                            if previous.is_none() {
                                "shared"
                            } else {
                                "updated"
                            },
                            item["kind"].as_str().unwrap_or("item")
                        ),
                        body: format!("{} · {role} access", item["name"].as_str().unwrap_or("")),
                        actor_uid: Some(claims.uid.clone()),
                        target_type: Some("channel".into()),
                        target_uid: Some(channel.clone()),
                        module_uid: None,
                        data: json!({"message_uid":id,"channel_uid":channel,"drive_item_uid":uid}),
                        dedup_key: Some(format!("drive-share:{id}")),
                        mandatory: false,
                    };
                    event(
                        &mut tx,
                        claims,
                        Some(&recipient),
                        "notification.queued",
                        serde_json::to_value(request).map_err(|_| Error::Identity)?,
                    )
                    .await?;
                }
                let recipients = conversations::members(&mut tx, channel).await?;
                conversations::invalidations(
                    &mut tx,
                    claims,
                    channel,
                    "message.created",
                    Some(&id),
                    &recipients,
                )
                .await?;
                message = Some(id);
            }
            let mut recipients = conversations::members(&mut tx, channel).await?;
            if !recipients.contains(&claims.uid) {
                recipients.push(claims.uid.clone());
            }
            for recipient in recipients {
                event(
                    &mut tx,
                    claims,
                    Some(&recipient),
                    "file.sharing.changed",
                    json!({"channel_uid":channel}),
                )
                .await?;
            }
        } else {
            for recipient in [claims.uid.as_str(), user.unwrap()] {
                event(
                    &mut tx,
                    claims,
                    Some(recipient),
                    "file.sharing.changed",
                    json!({"channel_uid":null}),
                )
                .await?;
            }
        }
        tx.commit().await?;
        Ok(json!({"ok":true,"changed":true,"channel_uid":channel,"message_uid":message}))
    }
    pub(crate) async fn drive_people(&self, claims: &Claims, needle: &str) -> Result<Value> {
        self.require_ready()?;
        if needle.len() > 240 {
            return Err(Error::Validation(
                "Search must be at most 240 bytes.".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        read_actor(&mut tx, claims).await?;
        let people=query("SELECT uid,name,email FROM mx_workspace.users WHERE strpos(lower(name COLLATE \"C\"),lower($1 COLLATE \"C\"))>0 OR strpos(lower(email COLLATE \"C\"),lower($1 COLLATE \"C\"))>0 ORDER BY lower(name COLLATE \"C\"),uid LIMIT 30").bind(needle).fetch_all(&mut *tx).await?.iter().map(|r|->Result<Value>{Ok(json!({"uid":r.try_get::<String,_>("uid")?,"name":r.try_get::<String,_>("name")?,"email":r.try_get::<String,_>("email")?}))}).collect::<Result<Vec<_>>>()?;
        tx.commit().await?;
        Ok(json!({"people":people}))
    }
    pub(crate) async fn drive_spaces(&self, claims: &Claims, needle: &str) -> Result<Value> {
        self.require_ready()?;
        if needle.len() > 240 {
            return Err(Error::Validation(
                "Search must be at most 240 bytes.".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        read_actor(&mut tx, claims).await?;
        let spaces=query("SELECT c.uid,c.name,c.kind,(SELECT count(*) FROM mx_workspace.channel_members cm WHERE cm.channel_uid=c.uid) AS members FROM mx_workspace.channels c JOIN mx_workspace.channel_members m ON m.channel_uid=c.uid AND m.user_uid=$1 WHERE c.kind<>'direct' AND c.archived_at IS NULL AND strpos(lower(c.name COLLATE \"C\"),lower($2 COLLATE \"C\"))>0 ORDER BY lower(c.name COLLATE \"C\"),c.uid LIMIT 30").bind(&claims.uid).bind(needle).fetch_all(&mut *tx).await?.iter().map(|r|->Result<Value>{Ok(json!({"uid":r.try_get::<String,_>("uid")?,"name":r.try_get::<String,_>("name")?,"kind":r.try_get::<String,_>("kind")?,"members":r.try_get::<i64,_>("members")?}))}).collect::<Result<Vec<_>>>()?;
        tx.commit().await?;
        Ok(json!({"spaces":spaces}))
    }
}
