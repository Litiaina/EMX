//! Native bounded workflow windows. Counts and rows share one authorization
//! predicate/snapshot; cursor filtering never changes stage totals.
use super::{
    Database, Error, Result, configuration, query,
    workflow_decisions::{Position, admission, describe, missing_for_records},
};
use crate::{api::workflows::QueueQuery, middleware::auth::Claims};
use serde_json::{Value, json};
use sqlx_core::{row::Row, types::Json};

impl Database {
    pub(crate) async fn workspace_work_queue(
        &self,
        claims: &Claims,
        module: &str,
        options: QueueQuery,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await?;
        admission(&mut tx, claims, module, "read").await?;
        let cfg = configuration::workflow(&mut tx, module).await?;
        let d = &cfg.definition;
        if !d.enabled {
            return Ok(json!({"enabled":false,"items":[],"has_next":false,"next_cursor":null}));
        }
        let stage = options.state.as_deref().unwrap_or("");
        if !stage.is_empty() && !d.states.iter().any(|s| s.key == stage) {
            return Err(Error::Validation(
                "Choose an existing process stage.".into(),
            ));
        }
        let after = options.after.as_deref().unwrap_or("");
        let search = options.q.as_deref().unwrap_or("");
        if after.len() > 128 {
            return Err(Error::Validation("The queue cursor is invalid.".into()));
        }
        if search.chars().count() > 200 {
            return Err(Error::Validation(
                "Use up to 200 characters for pipeline search.".into(),
            ));
        }
        let editable = super::modules::can(&mut tx, claims, module, "update").await?;
        let eligible: Vec<_> = d
            .actions
            .iter()
            .filter(|a| editable && a.access_levels.contains(&claims.access_level))
            .map(|a| json!({"from":a.from,"policy":a.creator_policy}))
            .collect();
        let state =
            "CASE WHEN $5 AND i.record_revision<>r.revision THEN $4 ELSE coalesce(i.state,$4) END";
        // All interpolation is static SQL. Every actor, title, state, search and
        // cursor value is bound; title/creator privacy applies before LIMIT.
        let from = format!("FROM mx_workspace.records r
            JOIN mx_workspace.modules m ON m.uid=r.module_uid
            LEFT JOIN mx_workspace.workflow_instances i ON i.record_uid=r.uid
            LEFT JOIN mx_workspace.fields f ON f.module_uid=r.module_uid AND f.active AND f.key=$3
            LEFT JOIN mx_workspace.record_values v ON v.record_uid=r.uid AND v.field_uid=f.uid
            WHERE r.module_uid=$1 AND r.deleted_at IS NULL AND ($2='' OR r.uid COLLATE \"C\">$2)
            AND ($11 OR coalesce(m.config->>'record_visibility','module')='module' OR r.creator_uid=$9)
            AND ($11 OR coalesce(f.config->>'access_scope','module')='module' OR (f.config->>'access_scope'='creator' AND r.creator_uid=$9))
            AND ($10='' OR strpos(lower(coalesce(v.value#>>'{{}}','')),lower($10))>0)
            AND ($6='' OR ({state})=$6)
            AND (NOT $7 OR EXISTS(SELECT 1 FROM jsonb_array_elements($8) a WHERE a->>'from'=({state}) AND
                (a->>'policy'='any' OR (a->>'policy'='creator' AND r.creator_uid=$9) OR (a->>'policy'='not_creator' AND r.creator_uid<>$9))))");
        macro_rules! scoped {
            ($sql:expr,$cursor:expr) => {
                query($sql)
                    .bind(module)
                    .bind($cursor)
                    .bind(&d.title_field)
                    .bind(&d.initial_state)
                    .bind(d.restart_on_edit)
                    .bind(stage)
                    .bind(options.actionable.unwrap_or(false))
                    .bind(Json(&eligible))
                    .bind(&claims.uid)
                    .bind(search)
                    .bind(claims.access_level == 0)
            };
        }
        let count = options.counts_only.unwrap_or(false) || options.include_total.unwrap_or(false);
        let mut totals = Vec::new();
        let mut total = 0i64;
        if count {
            let sql = format!(
                "SELECT ({state}) state,count(*) total {from} GROUP BY ({state}) ORDER BY ({state})"
            );
            for r in scoped!(&sql, "").fetch_all(&mut *tx).await? {
                let n: i64 = r.try_get("total")?;
                total = total
                    .checked_add(n)
                    .ok_or(Error::Configuration("queue count exhausted"))?;
                totals.push(json!({"state":r.try_get::<String,_>("state")?,"total":n}));
            }
        }
        if options.counts_only.unwrap_or(false) {
            tx.commit().await?;
            return Ok(
                json!({"enabled":true,"name":d.name,"states":d.states,"configuration_revision":cfg.revision,"items":[],"total":total,"stage_totals":totals,"has_next":false,"next_cursor":null}),
            );
        }
        let sql = format!(
            "SELECT r.uid,r.creator_uid,r.revision,({state}) state,coalesce(i.revision,0) workflow_revision,coalesce(i.record_revision<>r.revision,false) changed,coalesce(v.value#>>'{{}}','') title {from} ORDER BY r.uid COLLATE \"C\" LIMIT 41"
        );
        let rows = scoped!(&sql, after).fetch_all(&mut *tx).await?;
        let has_next = rows.len() > 40;
        let uids: Vec<String> = rows
            .iter()
            .take(40)
            .map(|r| r.try_get("uid"))
            .collect::<std::result::Result<_, _>>()?;
        let missing = missing_for_records(&mut tx, module, &uids, d).await?;
        let mut items = Vec::new();
        for r in rows.into_iter().take(40) {
            let uid: String = r.try_get("uid")?;
            let title: String = r.try_get("title")?;
            let changed: bool = r.try_get("changed")?;
            let p = Position {
                state: r.try_get("state")?,
                revision: r.try_get("workflow_revision")?,
                changed,
                restarted: changed && d.restart_on_edit,
            };
            let mut item = describe(
                claims,
                &cfg,
                &r.try_get::<String, _>("creator_uid")?,
                r.try_get("revision")?,
                p,
                editable,
                missing.get(&uid).map(Vec::as_slice).unwrap_or(&[]),
            );
            item["uid"] = json!(uid);
            item["title"] = json!(if title.trim().is_empty() {
                format!("Record · {}", uid.chars().take(8).collect::<String>())
            } else {
                title.chars().take(200).collect()
            });
            items.push(item);
        }
        tx.commit().await?;
        Ok(
            json!({"enabled":true,"name":d.name,"states":d.states,"configuration_revision":cfg.revision,"items":items,"total":if count {Some(total)} else {None},"has_next":has_next,"next_cursor":if has_next {items.last().map(|i|i["uid"].clone())} else {None}}),
        )
    }
}
