//! Optional module presentation/process configuration on native PostgreSQL.
//! Revisions, immutable evidence and pending delivery commit in one transaction.
use super::{
    Database, Error, Result,
    accounts::{actor, read_actor},
    modules::{can, event},
    query,
    schema::{self, STRUCTURE_LOCK},
};
use crate::{
    api::{
        workflows::{self, Configuration as Workflow, Definition, SaveConfiguration},
        workspace_views::{self, Configuration as Workspace, Layout},
    },
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::Postgres;

pub(super) async fn layout(tx: &mut Transaction<'_, Postgres>, module: &str) -> Result<Workspace> {
    match query("SELECT revision,layout FROM mx_workspace.module_workspaces WHERE module_uid=$1")
        .bind(module)
        .fetch_optional(&mut **tx)
        .await?
    {
        Some(r) => Ok(Workspace {
            revision: r.try_get("revision")?,
            layout: r.try_get::<Json<Layout>, _>("layout")?.0,
        }),
        None => Ok(Workspace {
            revision: 0,
            layout: Layout::default(),
        }),
    }
}
pub(super) async fn workflow(tx: &mut Transaction<'_, Postgres>, module: &str) -> Result<Workflow> {
    match query("SELECT revision,definition FROM mx_workspace.workflows WHERE module_uid=$1")
        .bind(module)
        .fetch_optional(&mut **tx)
        .await?
    {
        Some(r) => Ok(Workflow {
            revision: r.try_get("revision")?,
            definition: r.try_get::<Json<Definition>, _>("definition")?.0,
        }),
        None => Ok(Workflow {
            revision: 0,
            definition: Definition::default(),
        }),
    }
}
pub(super) async fn books(tx: &mut Transaction<'_, Postgres>, module: &str) -> Result<Value> {
    Ok(
        query("SELECT settings FROM mx_workspace.books WHERE module_uid=$1")
            .bind(module)
            .fetch_optional(&mut **tx)
            .await?
            .map(|r| r.try_get::<Json<Value>, _>("settings").map(|v| v.0))
            .transpose()?
            .unwrap_or(json!({})),
    )
}
pub(super) async fn process_fields(
    tx: &mut Transaction<'_, Postgres>,
    module: &str,
    fields: &[crate::api::mx::schema::FieldDefinition],
) -> Result<()> {
    workflows::validate_catalog(fields, &workflow(tx, module).await?.definition)
        .map_err(|s| Error::Validation(format!("Process & actions: {s}")))
}
async fn admission(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    capability: &str,
) -> Result<()> {
    if capability == "read" {
        read_actor(tx, claims).await?;
    } else {
        actor(tx, claims, false).await?;
    }
    if !can(tx, claims, module, capability).await? {
        return Err(Error::Forbidden);
    }
    Ok(())
}
impl Database {
    pub(crate) async fn workspace_layout(
        &self,
        claims: &Claims,
        module: &str,
    ) -> Result<Workspace> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        admission(&mut tx, claims, module, "read").await?;
        let mut cfg = layout(&mut tx, module).await?;
        super::plan_views::restrict_areas(&mut tx, claims, module, &mut cfg.layout).await?;
        tx.commit().await?;
        Ok(cfg)
    }
    pub(crate) async fn save_workspace_layout(
        &self,
        claims: &Claims,
        module: &str,
        request: Workspace,
    ) -> Result<Workspace> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SELECT pg_advisory_xact_lock($1)")
            .bind(STRUCTURE_LOCK)
            .execute(&mut *tx)
            .await?;
        admission(&mut tx, claims, module, "configure").await?;
        if request.revision != layout(&mut tx, module).await?.revision {
            return Err(Error::Conflict(
                "Another administrator changed this workspace. Reload before saving; your draft has not been applied.",
            ));
        }
        workspace_views::validate_catalog(
            &schema::fields(&mut tx, module, false).await?,
            &request.layout,
            workflow(&mut tx, module).await?.definition.enabled,
            &books(&mut tx, module).await?,
        )
        .map_err(Error::Validation)?;
        super::plan_views::publish_images(&mut tx, claims, module, &request.layout).await?;
        let revision = request
            .revision
            .checked_add(1)
            .ok_or(Error::Configuration("workspace revision exhausted"))?;
        query("INSERT INTO mx_workspace.module_workspaces(module_uid,revision,layout) VALUES($1,$2,$3) ON CONFLICT(module_uid) DO UPDATE SET revision=excluded.revision,layout=excluded.layout")
            .bind(module).bind(revision).bind(Json(&request.layout)).execute(&mut *tx).await?;
        query("INSERT INTO mx_workspace.workspace_history(module_uid,revision,layout,actor_uid,created_at) VALUES($1,$2,$3,$4,$5)")
            .bind(module).bind(revision).bind(Json(&request.layout)).bind(&claims.uid).bind(chrono::Utc::now().timestamp_millis()).execute(&mut *tx).await?;
        event(
            &mut tx,
            claims,
            None,
            "module.workspace.updated",
            json!({"module_uid":module,"revision":revision}),
        )
        .await?;
        tx.commit().await?;
        Ok(Workspace {
            revision,
            layout: request.layout,
        })
    }
    pub(crate) async fn workspace_process(
        &self,
        claims: &Claims,
        module: &str,
        include_existing_records: bool,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let configure = can(&mut tx, claims, module, "configure").await?;
        if !configure && !can(&mut tx, claims, module, "read").await? {
            return Err(Error::Forbidden);
        }
        let cfg = workflow(&mut tx, module).await?;
        let count: Option<i64> = if configure && include_existing_records {
            Some(query("SELECT count(*) n FROM mx_workspace.records WHERE module_uid=$1 AND deleted_at IS NULL").bind(module).fetch_one(&mut *tx).await?.try_get("n")?)
        } else {
            None
        };
        tx.commit().await?;
        Ok(json!({"revision":cfg.revision,"definition":cfg.definition,"existing_records":count}))
    }
    pub(crate) async fn save_workspace_process(
        &self,
        claims: &Claims,
        module: &str,
        request: SaveConfiguration,
    ) -> Result<Workflow> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SELECT pg_advisory_xact_lock($1)")
            .bind(STRUCTURE_LOCK)
            .execute(&mut *tx)
            .await?;
        admission(&mut tx, claims, module, "configure").await?;
        let previous = workflow(&mut tx, module).await?;
        if request.revision != previous.revision {
            return Err(Error::Conflict(
                "Another administrator changed this process. Reload it before saving; your draft has not been applied.",
            ));
        }
        workflows::validate_catalog(
            &schema::fields(&mut tx, module, false).await?,
            &request.definition,
        )
        .map_err(Error::Validation)?;
        if !previous.definition.states.is_empty()
            && (request.definition.initial_state != previous.definition.initial_state
                || previous
                    .definition
                    .states
                    .iter()
                    .any(|s| !request.definition.states.iter().any(|n| n.key == s.key)))
        {
            return Err(Error::Validation("Keep the original starting stage and saved stage keys. You may rename their labels, add stages or disable the process without losing history.".into()));
        }
        if request.definition.enabled
            && !previous.definition.enabled
            && !request.confirm_existing_records
        {
            let count:i64=query("SELECT count(*) n FROM mx_workspace.records WHERE module_uid=$1 AND deleted_at IS NULL").bind(module).fetch_one(&mut *tx).await?.try_get("n")?;
            if count > 0 {
                return Err(Error::Validation(format!(
                    "Confirm enabling this process for {count} existing records. Records without workflow history will start in the configured starting stage."
                )));
            }
        }
        let revision = previous
            .revision
            .checked_add(1)
            .ok_or(Error::Configuration("process revision exhausted"))?;
        query("INSERT INTO mx_workspace.workflows(module_uid,revision,definition) VALUES($1,$2,$3) ON CONFLICT(module_uid) DO UPDATE SET revision=excluded.revision,definition=excluded.definition")
            .bind(module).bind(revision).bind(Json(&request.definition)).execute(&mut *tx).await?;
        query("INSERT INTO mx_workspace.workflow_config_history(module_uid,revision,definition,actor_uid,created_at) VALUES($1,$2,$3,$4,$5)")
            .bind(module).bind(revision).bind(Json(&request.definition)).bind(&claims.uid).bind(chrono::Utc::now().timestamp_millis()).execute(&mut *tx).await?;
        event(
            &mut tx,
            claims,
            None,
            "module.workflow.updated",
            json!({"module_uid":module,"revision":revision}),
        )
        .await?;
        tx.commit().await?;
        Ok(Workflow {
            revision,
            definition: request.definition,
        })
    }
}
