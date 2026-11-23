//! Native, revision-checked decisions. Never fall back to the inherited store.
use super::{
    Database, Error, Result,
    accounts::actor,
    configuration,
    modules::{can, event},
    query,
    record_activity::{self, ReviewRecipients},
    records,
    schema::{self, STRUCTURE_LOCK},
};
use crate::{
    api::{
        notifications::NewNotification,
        workflows::{self, Action, Definition, Execute},
    },
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction};
use sqlx_postgres::Postgres;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(super) async fn admission(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    capability: &str,
) -> Result<()> {
    query("SELECT pg_advisory_xact_lock_shared($1)")
        .bind(STRUCTURE_LOCK)
        .execute(&mut **tx)
        .await?;
    actor(tx, claims, false).await?;
    if !can(tx, claims, module, capability).await? {
        return Err(Error::Forbidden);
    }
    Ok(())
}
pub(super) struct Position {
    pub state: String,
    pub revision: i64,
    pub changed: bool,
    pub restarted: bool,
}
pub(super) async fn position(
    tx: &mut Transaction<'_, Postgres>,
    uid: &str,
    revision: i64,
    d: &Definition,
) -> Result<Position> {
    let stored = query("SELECT state,revision,record_revision FROM mx_workspace.workflow_instances WHERE record_uid=$1").bind(uid).fetch_optional(&mut **tx).await?;
    let (state, workflow_revision, changed) = match stored {
        Some(r) => (
            r.try_get::<String, _>("state")?,
            r.try_get::<i64, _>("revision")?,
            r.try_get::<i64, _>("record_revision")? != revision,
        ),
        None => (d.initial_state.clone(), 0, false),
    };
    let restarted = changed && d.restart_on_edit;
    Ok(Position {
        state: if restarted {
            d.initial_state.clone()
        } else {
            state
        },
        revision: workflow_revision,
        changed,
        restarted,
    })
}
async fn missing(
    tx: &mut Transaction<'_, Postgres>,
    module: &str,
    uid: &str,
    action: &Action,
) -> Result<Vec<String>> {
    Ok(
        missing_for_keys(tx, module, &[uid.to_owned()], &action.required_fields)
            .await?
            .remove(uid)
            .unwrap_or_default()
            .into_iter()
            .map(|(_, label)| label)
            .collect(),
    )
}
pub(super) type MissingFields = BTreeMap<String, Vec<(String, String)>>;
pub(super) async fn missing_for_records(
    tx: &mut Transaction<'_, Postgres>,
    module: &str,
    uids: &[String],
    d: &Definition,
) -> Result<MissingFields> {
    let keys: Vec<String> = d
        .actions
        .iter()
        .flat_map(|a| a.required_fields.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    missing_for_keys(tx, module, uids, &keys).await
}
async fn missing_for_keys(
    tx: &mut Transaction<'_, Postgres>,
    module: &str,
    uids: &[String],
    keys: &[String],
) -> Result<MissingFields> {
    let mut result = MissingFields::new();
    if keys.is_empty() || uids.is_empty() {
        return Ok(result);
    }
    // One bounded query per page, not one query per action per row.
    // 0/false remain present. An attachment requirement is satisfied only by
    // a current business reference to a confirmed native object, not staging.
    let rows=query("SELECT r.record_uid,f.key,f.label FROM unnest($2::text[]) AS r(record_uid) CROSS JOIN mx_workspace.fields f LEFT JOIN mx_workspace.record_values v ON v.field_uid=f.uid AND v.record_uid=r.record_uid WHERE f.module_uid=$1 AND f.active AND f.key=ANY($3) AND CASE WHEN f.field_type='attachments' THEN NOT EXISTS(SELECT FROM mx_workspace.record_files a JOIN mx_origin.objects o ON o.uid=a.object_uid WHERE a.record_uid=r.record_uid AND a.field_uid=f.uid AND a.deleted_at IS NULL AND o.state='ready') ELSE (v.record_uid IS NULL OR v.value='null'::jsonb OR v.value='[]'::jsonb OR (jsonb_typeof(v.value)='string' AND btrim(v.value#>>'{}')='')) END ORDER BY r.record_uid,f.position,f.uid")
        .bind(module).bind(uids).bind(keys).fetch_all(&mut **tx).await?;
    for r in rows {
        result
            .entry(r.try_get("record_uid")?)
            .or_default()
            .push((r.try_get("key")?, r.try_get("label")?));
    }
    Ok(result)
}
pub(super) fn describe(
    claims: &Claims,
    cfg: &workflows::Configuration,
    creator: &str,
    revision: i64,
    p: Position,
    editable: bool,
    missing: &[(String, String)],
) -> Value {
    let d = &cfg.definition;
    if !d.enabled && d.states.is_empty() {
        return json!({"enabled":false,"configuration_revision":cfg.revision});
    }
    if !d.enabled {
        return json!({"enabled":false,"has_history":p.revision>0,"name":d.name,"kind":d.kind,"configuration_revision":cfg.revision,"workflow_revision":p.revision,"record_revision":revision,"state_name":workflows::state_name(d,&p.state),"state_tone":workflows::state_tone(d,&p.state),"changed_since_action":p.changed,"restarted":p.restarted,"actions":[]});
    }
    let actions:Vec<_>=d.actions.iter().filter(|a| editable && a.from==p.state && a.access_levels.contains(&claims.access_level)).map(|a| {
        let blocked=if workflows::actor_allowed(a,claims,Some(creator)) {None} else if a.creator_policy=="not_creator" {Some("A different person from the record creator must take this action.")} else {Some("Only the record creator may take this action.")};
        let missing:Vec<_>=missing.iter().filter(|(key,_)| a.required_fields.contains(key)).map(|(_,label)|label).collect();
        json!({"key":a.key,"name":a.name,"to":a.to,"to_name":workflows::state_name(d,&a.to),"note_required":a.note_required,"missing_fields":missing,"blocked_reason":blocked})
    }).collect();
    json!({"enabled":true,"name":d.name,"kind":d.kind,"state":p.state,"state_name":workflows::state_name(d,&p.state),"state_tone":workflows::state_tone(d,&p.state),"workflow_revision":p.revision,"configuration_revision":cfg.revision,"record_revision":revision,"changed_since_action":p.changed,"restarted":p.restarted,"actions":actions})
}
pub(super) async fn status(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    uid: &str,
) -> Result<Value> {
    let (creator, revision) = records::visible(tx, claims, module, uid, false).await?;
    let cfg = configuration::workflow(tx, module).await?;
    let d = &cfg.definition;
    let p = position(tx, uid, revision, d).await?;
    let editable = can(tx, claims, module, "update").await?;
    let missing = missing_for_records(tx, module, &[uid.to_owned()], d).await?;
    Ok(describe(
        claims,
        &cfg,
        &creator,
        revision,
        p,
        editable,
        missing.get(uid).map(Vec::as_slice).unwrap_or(&[]),
    ))
}
async fn notify(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    uid: &str,
    creator: &str,
    d: &Definition,
    action: &Action,
    event_uid: &str,
) -> Result<()> {
    let (_, policy) = record_activity::policy(tx, module).await?;
    let assigned = if policy.review_recipients == ReviewRecipients::Assigned {
        record_activity::assignee(tx, uid).await?
    } else {
        None
    };
    let levels: Vec<i64> = d
        .actions
        .iter()
        .filter(|a| policy.review_recipients == ReviewRecipients::Eligible && a.from == action.to)
        .flat_map(|a| a.access_levels.iter().copied())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let candidates = query(
        "SELECT uid,access_level FROM mx_workspace.users WHERE uid<>$1
        AND (($2::boolean AND uid=$3) OR uid=$4 OR access_level=ANY($5)) ORDER BY uid",
    )
    .bind(&claims.uid)
    .bind(policy.decision_creator)
    .bind(creator)
    .bind(&assigned)
    .bind(levels)
    .fetch_all(&mut **tx)
    .await?;
    for candidate in candidates {
        let mut recipient = claims.clone();
        recipient.uid = candidate.try_get("uid")?;
        recipient.access_level = candidate.try_get("access_level")?;
        if !can(tx, &recipient, module, "read").await? {
            continue;
        }
        match records::visible(tx, &recipient, module, uid, false).await {
            Err(Error::NotFound) => continue,
            Err(e) => return Err(e),
            Ok(_) => {}
        }
        let is_creator = recipient.uid == creator && policy.decision_creator;
        let can_act = policy.review_recipients != ReviewRecipients::Off
            && (policy.review_recipients == ReviewRecipients::Eligible
                || assigned.as_deref() == Some(recipient.uid.as_str()))
            && can(tx, &recipient, module, "update").await?
            && d.actions.iter().any(|a| {
                a.from == action.to && workflows::actor_allowed(a, &recipient, Some(creator))
            });
        if !is_creator && !can_act {
            continue;
        }
        let notification = NewNotification {
            recipient_uid: recipient.uid.clone(),
            kind: "workflow.changed".into(),
            title: if can_act {
                "Your review is requested".to_owned()
            } else {
                format!("{} · {}", d.name, workflows::state_name(d, &action.to))
            },
            body: format!(
                "{} was recorded. Open the saved record to review its process and decision history.",
                action.name
            ),
            actor_uid: Some(claims.uid.clone()),
            target_type: Some("record".into()),
            target_uid: Some(uid.into()),
            module_uid: Some(module.into()),
            data: json!({"event_uid":event_uid,"record_uid":uid,"module_uid":module}),
            dedup_key: Some(format!("workflow:{event_uid}")),
            mandatory: false,
        };
        // Durable recipient-scoped delivery intent. The shared notification
        // consumer is a separate held gate; committing this is not delivery.
        record_activity::queue(tx, claims, notification).await?;
    }
    Ok(())
}
impl Database {
    pub(crate) async fn workspace_workflow_status(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await?;
        admission(&mut tx, claims, module, "read").await?;
        let result = status(&mut tx, claims, module, uid).await?;
        tx.commit().await?;
        Ok(result)
    }
    pub(crate) async fn take_workspace_workflow_action(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
        request: Execute,
    ) -> Result<Value> {
        self.require_ready()?;
        if request.note.chars().count() > 2000 {
            return Err(Error::Validation(
                "Keep the action note to 2,000 characters.".into(),
            ));
        }
        let operation = crate::api::operations::ClientOperation::parse(
            Some(request.operation_uid.clone()),
            &json!(&request),
        )
        .map_err(Error::Validation)?
        .ok_or(Error::Configuration("decision operation identity missing"))?;
        let operation_uid = Uuid::parse_str(&operation.key)
            .map_err(|_| Error::Validation("operation_uid must be a UUID".into()))?;
        let mut tx = self.pool.begin().await?;
        admission(&mut tx, claims, module, "update").await?;
        let (creator, revision) = records::visible(&mut tx, claims, module, uid, true).await?;
        // The record lock serializes decisions across instances. It also
        // serializes value edits/Trash without a global workflow writer.
        let scope = format!("workflow:{module}:{uid}");
        if let Some(r) = query("SELECT fingerprint,resource_uid FROM mx_workspace.client_operations WHERE actor_uid=$1 AND scope=$2 AND operation_uid=$3").bind(&claims.uid).bind(&scope).bind(operation_uid).fetch_optional(&mut *tx).await? {
            if r.try_get::<String,_>("fingerprint")? != operation.fingerprint { return Err(Error::Conflict("This operation was already submitted with different entries. Reconcile the previous save before starting a new one.")); }
            let result = json!({"event_uid":r.try_get::<String,_>("resource_uid")?,"replayed":true,"status":status(&mut tx,claims,module,uid).await?});
            tx.commit().await?;
            return Ok(result);
        }
        let cfg = configuration::workflow(&mut tx, module).await?;
        let d = &cfg.definition;
        if !d.enabled {
            return Err(Error::Validation("This process is not enabled.".into()));
        }
        let p = position(&mut tx, uid, revision, d).await?;
        if request.configuration_revision != cfg.revision
            || request.workflow_revision != p.revision
            || request.record_revision != revision
        {
            return Err(Error::Conflict(
                "This record or its process changed while you were reviewing it. Reload and review the latest values before taking action.",
            ));
        }
        workflows::validate_catalog(&schema::fields(&mut tx, module, false).await?, d)
            .map_err(Error::Validation)?;
        let action = d
            .actions
            .iter()
            .find(|a| a.key == request.action && a.from == p.state)
            .ok_or(Error::Conflict(
                "This action is not available from the current stage.",
            ))?;
        if !workflows::actor_allowed(action, claims, Some(&creator)) {
            return Err(Error::Forbidden);
        }
        let missing = missing(&mut tx, module, uid, action).await?;
        if !missing.is_empty() {
            return Err(Error::Validation(format!(
                "Complete these fields before {}: {}.",
                action.name,
                missing.join(", ")
            )));
        }
        if action.note_required && request.note.trim().is_empty() {
            return Err(Error::Validation(
                "Add a note explaining this action.".into(),
            ));
        }
        let next = p
            .revision
            .checked_add(1)
            .ok_or(Error::Configuration("workflow revision exhausted"))?;
        let event_uid = Uuid::new_v4().to_string();
        let snapshot = records::version(&mut tx, uid, claims, "workflow_action").await?;
        query("INSERT INTO mx_workspace.workflow_instances(record_uid,module_uid,state,revision,record_revision,configuration_revision) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(record_uid) DO UPDATE SET state=excluded.state,revision=excluded.revision,record_revision=excluded.record_revision,configuration_revision=excluded.configuration_revision")
            .bind(uid).bind(module).bind(&action.to).bind(next).bind(revision).bind(cfg.revision).execute(&mut *tx).await?;
        query("INSERT INTO mx_workspace.workflow_events(uid,record_uid,module_uid,sequence,configuration_revision,action_key,action_name,from_state,from_name,to_state,to_name,actor_uid,note,record_revision,snapshot_uid,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16)")
            .bind(&event_uid).bind(uid).bind(module).bind(next).bind(cfg.revision).bind(&action.key).bind(&action.name).bind(&p.state).bind(workflows::state_name(d,&p.state)).bind(&action.to).bind(workflows::state_name(d,&action.to)).bind(&claims.uid).bind(request.note.trim()).bind(revision).bind(&snapshot).bind(chrono::Utc::now().timestamp_millis()).execute(&mut *tx).await?;
        notify(
            &mut tx, claims, module, uid, &creator, d, action, &event_uid,
        )
        .await?;
        query("INSERT INTO mx_workspace.client_operations(actor_uid,scope,operation_uid,fingerprint,resource_uid,created_at) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(&claims.uid).bind(&scope).bind(operation_uid).bind(&operation.fingerprint).bind(&event_uid).bind(chrono::Utc::now().timestamp_millis()).execute(&mut *tx).await?;
        event(&mut tx,claims,None,"record.workflow.updated",json!({"module_uid":module,"record_uid":uid,"event_uid":event_uid,"requires_refresh":true})).await?;
        let result = json!({"event_uid":event_uid,"replayed":false,"status":status(&mut tx,claims,module,uid).await?});
        tx.commit().await?;
        Ok(result)
    }
    pub(crate) async fn workspace_workflow_history(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
        before: i64,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await?;
        admission(&mut tx, claims, module, "read").await?;
        records::visible(&mut tx, claims, module, uid, false).await?;
        let rows = query("SELECT e.*,coalesce(u.name,'Former account') actor_name FROM mx_workspace.workflow_events e LEFT JOIN mx_workspace.users u ON u.uid=e.actor_uid WHERE e.record_uid=$1 AND e.sequence<$2 ORDER BY e.sequence DESC LIMIT 41").bind(uid).bind(before).fetch_all(&mut *tx).await?;
        let has_next = rows.len() > 40;
        let mut items = Vec::new();
        for r in rows.into_iter().take(40) {
            items.push(json!({"uid":r.try_get::<String,_>("uid")?,"sequence":r.try_get::<i64,_>("sequence")?,"action_name":r.try_get::<String,_>("action_name")?,"from_name":r.try_get::<String,_>("from_name")?,"to_name":r.try_get::<String,_>("to_name")?,"actor_uid":r.try_get::<String,_>("actor_uid")?,"actor_name":r.try_get::<String,_>("actor_name")?,"note":r.try_get::<String,_>("note")?,"record_revision":r.try_get::<i64,_>("record_revision")?,"snapshot_uid":r.try_get::<String,_>("snapshot_uid")?,"created_at":r.try_get::<i64,_>("created_at")?,"configuration_revision":r.try_get::<i64,_>("configuration_revision")?}));
        }
        tx.commit().await?;
        Ok(
            json!({"items":items,"has_next":has_next,"next_cursor":if has_next {items.last().map(|i|i["sequence"].clone())} else {None}}),
        )
    }
}
