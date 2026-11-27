//! Record discussions and responsibility share the record's authorization boundary.
use super::{
    Database, Error, Result,
    accounts::actor,
    modules::{can, event},
    query, records,
};
use crate::{api::notifications::NewNotification, middleware::auth::Claims};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::Postgres;
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum ReviewRecipients {
    Assigned,
    Eligible,
    Off,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    pub direct_replies: bool,
    pub reply_creator: bool,
    pub reply_assignee: bool,
    pub assignment: bool,
    pub decision_creator: bool,
    pub review_recipients: ReviewRecipients,
    #[serde(default)]
    pub status_field: String,
    #[serde(default)]
    pub status_creator: bool,
    #[serde(default)]
    pub status_assignee: bool,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            direct_replies: true,
            reply_creator: true,
            reply_assignee: true,
            assignment: true,
            decision_creator: true,
            review_recipients: ReviewRecipients::Assigned,
            status_field: String::new(),
            status_creator: false,
            status_assignee: false,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PolicyChange {
    revision: i64,
    policy: Policy,
}
#[derive(Default, Deserialize)]
pub(crate) struct DiscussionQuery {
    before: Option<i64>,
    focus: Option<Uuid>,
}
#[derive(Deserialize)]
pub(crate) struct PeopleQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    editable: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply {
    operation_uid: Uuid,
    reply_to: Option<Uuid>,
    mention_uid: Option<String>,
    body: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Assign {
    revision: i64,
    assignee_uid: Option<String>,
}

pub(super) async fn policy(
    tx: &mut Transaction<'_, Postgres>,
    module: &str,
) -> Result<(i64, Policy)> {
    let row = query(
        "SELECT revision,policy FROM mx_workspace.module_notification_policy WHERE module_uid=$1",
    )
    .bind(module)
    .fetch_optional(&mut **tx)
    .await?;
    match row {
        Some(row) => Ok((
            row.try_get("revision")?,
            row.try_get::<Json<Policy>, _>("policy")?.0,
        )),
        None => Ok((0, Policy::default())),
    }
}

pub(super) async fn assignee(
    tx: &mut Transaction<'_, Postgres>,
    record: &str,
) -> Result<Option<String>> {
    Ok(
        query("SELECT assignee_uid FROM mx_workspace.record_assignments WHERE record_uid=$1")
            .bind(record)
            .fetch_optional(&mut **tx)
            .await?
            .map(|row| row.try_get::<Option<String>, _>("assignee_uid"))
            .transpose()?
            .flatten(),
    )
}

pub(super) async fn queue(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    notification: NewNotification,
) -> Result<()> {
    if notification.recipient_uid == claims.uid {
        return Ok(());
    }
    // A referenced account can have been removed since it contributed a reply.
    query(
        "INSERT INTO mx_workspace.events(event_uid,recipient_uid,actor_uid,kind,payload,created_at)
           SELECT $1,u.uid,$2,'notification.queued',$3,$4 FROM mx_workspace.users u WHERE u.uid=$5",
    )
    .bind(Uuid::new_v4())
    .bind(&claims.uid)
    .bind(Json(&notification))
    .bind(chrono::Utc::now().timestamp_millis())
    .bind(&notification.recipient_uid)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn notice(
    claims: &Claims,
    module: &str,
    record: &str,
    who: String,
    kind: &str,
    title: &str,
) -> NewNotification {
    NewNotification {
        recipient_uid: who,
        kind: kind.into(),
        title: title.into(),
        body: String::new(),
        actor_uid: Some(claims.uid.clone()),
        target_type: Some("record".into()),
        target_uid: Some(record.into()),
        module_uid: Some(module.into()),
        data: json!({ "record_uid": record, "module_uid": module }),
        dedup_key: None,
        mandatory: false,
    }
}

fn public_status(field: &crate::api::mx::schema::FieldDefinition, key: &str) -> bool {
    field.active
        && field.key == key
        && field.field_type == "select"
        && field.config["access_scope"].as_str().unwrap_or("module") == "module"
}

pub(super) async fn status_changed(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    record: &str,
    creator: &str,
    revision: i64,
    fields: &[crate::api::mx::schema::FieldDefinition],
    current: &BTreeMap<String, Value>,
    next: &BTreeMap<String, Value>,
) -> Result<()> {
    let (_, policy) = policy(tx, module).await?;
    if policy.status_field.is_empty() || (!policy.status_creator && !policy.status_assignee) {
        return Ok(());
    }
    let Some(field) = fields
        .iter()
        .find(|f| public_status(f, &policy.status_field))
    else {
        return Ok(());
    };
    let previous = current.get(&field.key).and_then(Value::as_str);
    let changed = next.get(&field.key).and_then(Value::as_str);
    if previous == changed {
        return Ok(());
    }
    let mut recipients = std::collections::BTreeSet::new();
    if policy.status_creator {
        recipients.insert(creator.to_owned());
    }
    if policy.status_assignee {
        recipients.extend(assignee(tx, record).await?);
    }
    let label = changed
        .map(|value| {
            field.config["option_details"]
                .as_array()
                .and_then(|options| {
                    options
                        .iter()
                        .find(|option| option["value"].as_str() == Some(value))
                })
                .and_then(|option| option["label"].as_str())
                .unwrap_or(value)
        })
        .unwrap_or("No status");
    for recipient in recipients {
        let mut notification = notice(
            claims,
            module,
            record,
            recipient,
            "record.status.changed",
            "Record status changed",
        );
        notification.body = format!("{} · {}", field.label, label);
        notification.data["status_field_uid"] = json!(field.uid);
        notification.dedup_key = Some(format!("record-status:{record}:{revision}"));
        queue(tx, claims, notification).await?;
    }
    Ok(())
}

async fn can_target(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    record: &str,
    uid: &str,
    write: bool,
) -> Result<bool> {
    let Some(row) = query("SELECT access_level FROM mx_workspace.users WHERE uid=$1")
        .bind(uid)
        .fetch_optional(&mut **tx)
        .await?
    else {
        return Ok(false);
    };
    let mut member = claims.clone();
    member.uid = uid.to_owned();
    member.access_level = row.try_get("access_level")?;
    if (write && !member.can_write_records())
        || !can(tx, &member, module, if write { "update" } else { "read" }).await?
    {
        return Ok(false);
    }
    match records::visible(tx, &member, module, record, false).await {
        Ok(_) => Ok(true),
        Err(Error::NotFound) => Ok(false),
        Err(error) => Err(error),
    }
}

async fn assignment(tx: &mut Transaction<'_, Postgres>, record: &str) -> Result<Value> {
    let row = query(
        "SELECT a.revision,u.uid,u.name FROM mx_workspace.record_assignments a
                     LEFT JOIN mx_workspace.users u ON u.uid=a.assignee_uid WHERE a.record_uid=$1",
    )
    .bind(record)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(row) = row else {
        return Ok(json!({"revision":0,"person":null}));
    };
    let uid: Option<String> = row.try_get("uid")?;
    let person = match uid {
        Some(uid) => json!({"uid":uid,"name":row.try_get::<String,_>("name")?}),
        None => Value::Null,
    };
    Ok(json!({"revision":row.try_get::<i64,_>("revision")?,"person":person}))
}

impl Database {
    pub(crate) async fn module_notification_policy(
        &self,
        claims: &Claims,
        module: &str,
        change: Option<PolicyChange>,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        if change.is_some() {
            query("SELECT uid FROM mx_workspace.modules WHERE uid=$1 FOR NO KEY UPDATE")
                .bind(module)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(Error::NotFound)?;
        }
        if !can(&mut tx, claims, module, "configure").await? {
            return Err(Error::Forbidden);
        }
        let (mut revision, mut current) = policy(&mut tx, module).await?;
        if let Some(change) = change {
            if revision != change.revision {
                return Err(Error::Conflict(
                    "Someone changed these notification settings. Reload before saving.",
                ));
            }
            let configured = &change.policy.status_field;
            if !configured.is_empty()
                && !super::schema::fields(&mut tx, module, false)
                    .await?
                    .iter()
                    .any(|field| public_status(field, configured))
            {
                return Err(Error::Validation(
                    "Choose a module-visible Select field for status notifications.".into(),
                ));
            }
            if configured.is_empty()
                && (change.policy.status_creator || change.policy.status_assignee)
            {
                return Err(Error::Validation(
                    "Choose which status change to notify people about.".into(),
                ));
            }
            revision += 1;
            current = change.policy;
            query("INSERT INTO mx_workspace.module_notification_policy(module_uid,revision,policy) VALUES($1,$2,$3)
                   ON CONFLICT(module_uid) DO UPDATE SET revision=excluded.revision,policy=excluded.policy")
                .bind(module).bind(revision).bind(Json(&current)).execute(&mut *tx).await?;
            event(
                &mut tx,
                claims,
                Some(&claims.uid),
                "module.notifications.changed",
                json!({"module_uid":module}),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(json!({"revision":revision,"policy":current}))
    }

    pub(crate) async fn record_discussion(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
        options: DiscussionQuery,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await?;
        records::admission(&mut tx, claims, module, "read").await?;
        records::visible(&mut tx, claims, module, uid, false).await?;
        let focus = if let Some(target) = options.focus {
            query("SELECT sequence FROM mx_workspace.record_replies WHERE record_uid=$1 AND uid=$2")
                .bind(uid)
                .bind(target)
                .fetch_optional(&mut *tx)
                .await?
                .map(|row| row.try_get::<i64, _>("sequence"))
                .transpose()?
        } else {
            None
        };
        let rows = query("SELECT r.*,u.name AS author_name,p.name AS parent_name,m.name AS mention_name
            FROM mx_workspace.record_replies r
            LEFT JOIN mx_workspace.users u ON u.uid=r.author_uid
            LEFT JOIN mx_workspace.record_replies parent ON parent.uid=r.parent_uid AND parent.record_uid=r.record_uid
            LEFT JOIN mx_workspace.users p ON p.uid=parent.author_uid
            LEFT JOIN mx_workspace.users m ON m.uid=r.mention_uid
            WHERE r.record_uid=$1 AND ($2::bigint IS NULL OR r.sequence<$2)
              AND ($3::bigint IS NULL OR r.sequence<=$3)
            ORDER BY r.sequence DESC LIMIT 31")
            .bind(uid).bind(options.before).bind(focus).fetch_all(&mut *tx).await?;
        let has_more = rows.len() > 30;
        let replies = rows.into_iter().take(30).map(|r| -> Result<Value> {
            Ok(json!({
                "uid":r.try_get::<Uuid,_>("uid")?,"sequence":r.try_get::<i64,_>("sequence")?,
                "author_name":r.try_get::<Option<String>,_>("author_name")?,
                "parent_name":r.try_get::<Option<String>,_>("parent_name")?,
                "parent_uid":r.try_get::<Option<Uuid>,_>("parent_uid")?,
                "mention_name":r.try_get::<Option<String>,_>("mention_name")?,
                "body":r.try_get::<String,_>("body")?,"created_at":r.try_get::<i64,_>("created_at")?
            }))
        }).collect::<Result<Vec<_>>>()?;
        let assigned = assignment(&mut tx, uid).await?;
        let editable = claims.can_write_records() && can(&mut tx, claims, module, "update").await?;
        tx.commit().await?;
        Ok(
            json!({"replies":replies,"has_more":has_more,"anchored":focus.is_some(),"assignment":assigned,"editable":editable}),
        )
    }

    pub(crate) async fn record_people(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
        options: PeopleQuery,
    ) -> Result<Value> {
        self.require_ready()?;
        if options.q.chars().count() > 120 {
            return Err(Error::Validation(
                "Use up to 120 characters to find a person.".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        records::admission(&mut tx, claims, module, "update").await?;
        let (creator, _) = records::visible(&mut tx, claims, module, uid, false).await?;
        let rows=query("SELECT u.uid,u.name FROM mx_workspace.users u
            JOIN mx_workspace.modules m ON m.uid=$1
            LEFT JOIN mx_workspace.module_permissions p ON p.module_uid=m.uid AND p.access_level=u.access_level
            LEFT JOIN mx_workspace.module_account_permissions g ON g.module_uid=m.uid AND g.user_uid=u.uid
            WHERE m.active AND (u.access_level=0 OR (p.can_read AND g.can_read
                   AND (coalesce(m.config->>'record_visibility','module')<>'creator' OR u.uid=$2)
                   AND (NOT $3 OR (u.access_level<3 AND p.can_update AND g.can_update))))
              AND ($4='' OR strpos(lower(u.name),lower($4))>0)
            ORDER BY lower(u.name),u.uid LIMIT 25")
            .bind(module).bind(creator).bind(options.editable).bind(options.q.trim()).fetch_all(&mut *tx).await?;
        let people=rows.into_iter().map(|r| -> Result<Value> { Ok(json!({"uid":r.try_get::<String,_>("uid")?,"name":r.try_get::<String,_>("name")?})) }).collect::<Result<Vec<_>>>()?;
        tx.commit().await?;
        Ok(json!({"people":people}))
    }

    pub(crate) async fn add_record_reply(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
        request: Reply,
    ) -> Result<Value> {
        self.require_ready()?;
        let body = request.body.trim();
        if body.is_empty() || body.chars().count() > 4000 {
            return Err(Error::Validation(
                "Write 1–4,000 characters for your reply.".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        records::admission(&mut tx, claims, module, "update").await?;
        let (creator, _) = records::visible(&mut tx, claims, module, uid, true).await?;
        if let Some(row)=query("SELECT * FROM mx_workspace.record_replies WHERE uid=$1 AND record_uid=$2 AND author_uid=$3")
            .bind(request.operation_uid).bind(uid).bind(&claims.uid).fetch_optional(&mut *tx).await? {
            if row.try_get::<String,_>("body")?!=body
                || row.try_get::<Option<Uuid>,_>("parent_uid")?!=request.reply_to
                || row.try_get::<Option<String>,_>("mention_uid")?!=request.mention_uid
            { return Err(Error::Conflict("This reply was already submitted with different text or recipients.")); }
            tx.commit().await?;
            return Ok(json!({"uid":request.operation_uid,"replayed":true}));
        }
        let parent = if let Some(parent) = request.reply_to {
            Some(query("SELECT author_uid FROM mx_workspace.record_replies WHERE uid=$1 AND record_uid=$2")
                .bind(parent).bind(uid).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?
                .try_get::<String,_>("author_uid")?)
        } else {
            None
        };
        if let Some(person) = &request.mention_uid
            && !can_target(&mut tx, claims, module, uid, person, false).await?
        {
            return Err(Error::Validation(
                "The person mentioned must have access to this record.".into(),
            ));
        }
        let now = chrono::Utc::now().timestamp_millis();
        let inserted=query("INSERT INTO mx_workspace.record_replies(uid,record_uid,author_uid,parent_uid,mention_uid,body,created_at)
                            VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT(uid) DO NOTHING")
            .bind(request.operation_uid).bind(uid).bind(&claims.uid).bind(request.reply_to)
            .bind(&request.mention_uid).bind(body).bind(now).execute(&mut *tx).await?;
        if inserted.rows_affected() != 1 {
            return Err(Error::Conflict("This reply identifier is already in use."));
        }
        let (_, policy) = policy(&mut tx, module).await?;
        let mut recipients = BTreeMap::new();
        if policy.reply_creator {
            recipients.insert(creator, ("record.reply", "New reply on your record"));
        }
        if policy.reply_assignee
            && let Some(assigned) = assignee(&mut tx, uid).await?
        {
            recipients.insert(
                assigned,
                ("record.reply", "New reply on an assigned record"),
            );
        }
        if policy.direct_replies {
            if let Some(parent) = parent {
                recipients.insert(parent, ("record.reply", "Someone replied to you"));
            }
            if let Some(mention) = request.mention_uid {
                recipients.insert(mention, ("mention.record", "You were mentioned in a reply"));
            }
        }
        for (who, (kind, title)) in recipients {
            let mut notification = notice(claims, module, uid, who, kind, title);
            notification.data["reply_uid"] = json!(request.operation_uid);
            queue(&mut tx, claims, notification).await?;
        }
        event(
            &mut tx,
            claims,
            None,
            "record.discussion.changed",
            json!({"module_uid":module,"record_uid":uid}),
        )
        .await?;
        tx.commit().await?;
        Ok(json!({"uid":request.operation_uid,"replayed":false}))
    }

    pub(crate) async fn assign_record(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
        request: Assign,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        records::admission(&mut tx, claims, module, "update").await?;
        records::visible(&mut tx, claims, module, uid, true).await?;
        let current = assignment(&mut tx, uid).await?;
        if current["person"]["uid"].as_str() == request.assignee_uid.as_deref() {
            tx.commit().await?;
            return Ok(current);
        }
        let revision = current["revision"].as_i64().ok_or(Error::Identity)?;
        if revision != request.revision {
            return Err(Error::Conflict(
                "The assignment changed. Reload the discussion and try again.",
            ));
        }
        if let Some(person) = &request.assignee_uid
            && !can_target(&mut tx, claims, module, uid, person, true).await?
        {
            return Err(Error::Validation(
                "Choose someone who can edit this record.".into(),
            ));
        }
        query("INSERT INTO mx_workspace.record_assignments(record_uid,assignee_uid,revision) VALUES($1,$2,$3)
               ON CONFLICT(record_uid) DO UPDATE SET assignee_uid=excluded.assignee_uid,revision=excluded.revision")
            .bind(uid).bind(&request.assignee_uid).bind(revision+1).execute(&mut *tx).await?;
        if let Some(who) = request.assignee_uid
            && policy(&mut tx, module).await?.1.assignment
        {
            queue(
                &mut tx,
                claims,
                notice(
                    claims,
                    module,
                    uid,
                    who,
                    "record.assigned",
                    "A record was assigned to you",
                ),
            )
            .await?;
        }
        event(
            &mut tx,
            claims,
            None,
            "record.discussion.changed",
            json!({"module_uid":module,"record_uid":uid}),
        )
        .await?;
        let result = assignment(&mut tx, uid).await?;
        tx.commit().await?;
        Ok(result)
    }
}
