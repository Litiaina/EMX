use super::store;
use crate::api::notifications::{NewNotification, insert_notification};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct ShareDelivery {
    pub changed: bool,
    pub channel_uid: Option<String>,
    pub message_uid: Option<String>,
}

/// The caller owns an IMMEDIATE transaction: access, message, activity and
/// durable notifications either all commit or all roll back together.
pub(super) fn deliver(
    c: &Connection,
    actor: &str,
    item_uid: &str,
    user: Option<&str>,
    space: Option<&str>,
    role: Option<&str>,
    added: bool,
) -> rusqlite::Result<ShareDelivery> {
    let channel_uid = if let Some(space) = space {
        space.to_owned()
    } else {
        let user = user.ok_or_else(|| store::problem(400, "Choose a recipient."))?;
        let mut pair = [actor, user];
        pair.sort();
        let key = format!("{}:{}", pair[0], pair[1]);
        let existing: Option<String> = c
            .query_row(
                "SELECT uid FROM mx_channels WHERE direct_key=?1",
                [&key],
                |r| r.get(0),
            )
            .optional()?;
        match existing {
            Some(uid) => uid,
            None if role.is_some() => {
                let uid = Uuid::new_v4().to_string();
                c.execute("INSERT INTO mx_channels(uid,kind,name,direct_key,created_by,created_at) VALUES(?1,'direct','Direct message',?2,?3,?4)",params![uid,key,actor,store::now()])?;
                for member in pair {
                    c.execute("INSERT INTO mx_channel_members(channel_uid,user_uid,role,joined_at) VALUES(?1,?2,'member',?3)",params![uid,member,store::now()])?;
                }
                uid
            }
            None => {
                return Ok(ShareDelivery {
                    changed: true,
                    ..Default::default()
                });
            }
        }
    };
    let members = c
        .prepare("SELECT user_uid,notification_level FROM mx_channel_members WHERE channel_uid=?1")?
        .query_map([&channel_uid], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut delivery = ShareDelivery {
        changed: true,
        channel_uid: Some(channel_uid.clone()),
        ..Default::default()
    };
    let Some(role) = role else {
        return Ok(delivery);
    };
    let item = store::owner(c, item_uid, actor, false)?;
    let message_uid = Uuid::new_v4().to_string();
    let body = if added {
        format!("Shared an EMX Drive {} · {role} access", item.kind)
    } else {
        format!("Updated EMX Drive {} access to {role}", item.kind)
    };
    c.execute("INSERT INTO mx_messages(uid,channel_uid,sender_uid,body,created_at) VALUES(?1,?2,?3,?4,?5)",params![message_uid,channel_uid,actor,body,store::now()])?;
    c.execute(
        "INSERT INTO mx_message_drive_links(message_uid,item_uid) VALUES(?1,?2)",
        params![message_uid, item_uid],
    )?;
    let actor_name: String =
        c.query_row("SELECT name FROM users WHERE uid=?1", [actor], |r| r.get(0))?;
    for (recipient, level) in members {
        // A direct recipient is explicitly addressed. Group shares follow the
        // group's all/mentions/muted settings and the user's file preferences.
        if recipient == actor || level == "muted" || (space.is_some() && level == "mentions") {
            continue;
        }
        insert_notification(
            c,
            &NewNotification {
                recipient_uid: recipient.clone(),
                kind: "file.shared".into(),
                title: format!(
                    "{actor_name} {} a Drive {}",
                    if added { "shared" } else { "updated" },
                    item.kind
                ),
                body: format!("{} · {role} access", item.name),
                actor_uid: Some(actor.into()),
                target_type: Some("channel".into()),
                target_uid: Some(channel_uid.clone()),
                module_uid: None,
                data: json!({"message_uid":message_uid,"channel_uid":channel_uid,"drive_item_uid":item_uid}),
                dedup_key: Some(format!("drive-share:{message_uid}")),
                mandatory: false,
            },
        )?;
    }
    delivery.message_uid = Some(message_uid);
    Ok(delivery)
}

pub(crate) fn message_links(
    c: &Connection,
    message: &str,
    actor: &str,
) -> rusqlite::Result<Vec<Value>> {
    let uids = c
        .prepare(
            "SELECT item_uid FROM mx_message_drive_links WHERE message_uid=?1 ORDER BY item_uid",
        )?
        .query_map([message], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    uids.into_iter()
        .map(|uid| match store::accessible(c, &uid, actor, false) {
            Ok(item) => Ok(json!({"uid":uid,"item":item,"unavailable":false})),
            Err(rusqlite::Error::InvalidParameterName(error))
                if error.starts_with("DRIVE:404:") =>
            {
                Ok(json!({"uid":uid,"unavailable":true}))
            }
            Err(error) => Err(error),
        })
        .collect()
}
pub(super) fn grant(
    c: &Connection,
    actor: &str,
    uid: &str,
    space: &str,
    role: Option<&str>,
) -> rusqlite::Result<ShareDelivery> {
    crate::api::collaboration::ensure_collaboration_schema(c)?;
    let tx = rusqlite::Transaction::new_unchecked(c, TransactionBehavior::Immediate)?;
    store::owner(&tx, uid, actor, false)?;
    let previous: Option<String> = tx
        .query_row(
            "SELECT role FROM mx_drive_space_grants WHERE item_uid=?1 AND space_uid=?2",
            params![uid, space],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(role) = role {
        if !["viewer", "editor"].contains(&role) {
            return Err(store::problem(400, "Choose viewer or editor access."));
        }
        let member:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM mx_channel_members m JOIN mx_channels s ON s.uid=m.channel_uid WHERE m.user_uid=?1 AND s.uid=?2 AND s.kind<>'direct' AND s.archived_at IS NULL)",params![actor,space],|r|r.get(0))?;
        if !member {
            return Err(store::problem(
                404,
                "Choose an active collaboration space you belong to.",
            ));
        }
        if previous.as_deref() == Some(role) {
            return Ok(ShareDelivery::default());
        }
        tx.execute("INSERT INTO mx_drive_space_grants(item_uid,space_uid,role) VALUES(?1,?2,?3) ON CONFLICT(item_uid,space_uid) DO UPDATE SET role=excluded.role",params![uid,space,role])?;
    } else {
        if previous.is_none() {
            return Ok(ShareDelivery::default());
        }
        tx.execute(
            "DELETE FROM mx_drive_space_grants WHERE item_uid=?1 AND space_uid=?2",
            params![uid, space],
        )?;
    }
    store::activity_detail(
        &tx,
        uid,
        actor,
        "sharing.changed",
        &json!({"space_uid":space,"previous_role":previous,"new_role":role}),
    )?;
    let delivery = deliver(&tx, actor, uid, None, Some(space), role, previous.is_none())?;
    tx.commit()?;
    Ok(delivery)
}
