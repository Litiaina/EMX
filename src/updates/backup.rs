//! The maintenance worker owns the outage and recovery point, independently
//! of the browser and of the application process it must stop.
use super::{
    UpdateConfig, api, configuration, health, in_maintenance, recovery,
    store::{self, Activation, Request, Result},
    worker,
};
use crate::middleware::auth::Claims;
use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::Timelike;
use serde::Deserialize;
use serde_json::json;
use std::{path::PathBuf, time::Duration};
use uuid::Uuid;

#[derive(Deserialize)]
pub(crate) struct CreateBackup {
    operation_uid: String,
}

pub(crate) async fn status(claims: Claims) -> Response {
    if !claims.can_manage_accounts() {
        return api::failure(
            StatusCode::FORBIDDEN,
            "Only an administrator may view backup history.",
        );
    }
    let config = match configuration() {
        Ok(Some(config)) if config.recovery.is_some() && api::managed(config) => config,
        Ok(_) => return Json(json!({"configured":false})).into_response(),
        Err(error) => return api::failure(StatusCode::SERVICE_UNAVAILABLE, error),
    };
    match store::state(config) {
        Ok(state) => Json(json!({
            "configured": true,
            "busy": config.root.join("request.json").exists() || in_maintenance(),
            "scheduled_utc_hour": config.backup_utc_hour,
            "operation": state.operation.filter(|op| op.action == "backup"),
            "history": state.backup_history.iter().rev().collect::<Vec<_>>(),
        }))
        .into_response(),
        Err(error) => api::failure(StatusCode::SERVICE_UNAVAILABLE, error),
    }
}

pub(super) async fn schedule(config: &UpdateConfig, state: &store::State) -> Result<bool> {
    let now = chrono::Utc::now();
    let today = now.date_naive();
    if config.backup_utc_hour != Some(now.hour())
        || state.backup_history.iter().any(|op| {
            chrono::DateTime::from_timestamp_millis(op.started_at)
                .is_some_and(|start| start.date_naive() == today)
                && (op.phase == "completed" || op.actor_uid == "scheduled-backup")
        })
        || !worker::health(config).await.is_ok_and(|status| {
            status["managed"] == true && status["active_call_participants"].as_u64() == Some(0)
        })
    {
        return Ok(false);
    }
    store::queue(
        config,
        Request {
            uid: Uuid::new_v4().to_string(),
            action: "backup".into(),
            version: None,
            actor_uid: "scheduled-backup".into(),
            created_at: now.timestamp_millis(),
        },
    )?;
    Ok(true)
}

pub(crate) async fn create(claims: Claims, Json(body): Json<CreateBackup>) -> Response {
    let config = match api::config_for(&claims) {
        Ok(config) if config.recovery.is_some() && api::managed(config) => config,
        Ok(_) => {
            return api::failure(
                StatusCode::CONFLICT,
                "Configure managed paired recovery before requesting a backup.",
            );
        }
        Err(response) => return response,
    };
    if !store::canonical_id(&body.operation_uid) {
        return api::failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Invalid backup operation ID.",
        );
    }
    let request = Request {
        uid: body.operation_uid.clone(),
        action: "backup".into(),
        version: None,
        actor_uid: claims.uid,
        created_at: store::now(),
    };
    match tokio::task::spawn_blocking(move || {
        store::initialize(config)?;
        let _submit = store::Lock::acquire(&config.root.join("submit.lock"), false)?;
        store::queue(config, request)
    })
    .await
    {
        Ok(Ok(())) => (
            StatusCode::ACCEPTED,
            Json(json!({"operation_uid":body.operation_uid})),
        )
            .into_response(),
        Ok(Err(error)) => api::failure(StatusCode::CONFLICT, error),
        Err(_) => api::failure(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not confirm the backup request. Check backup status.",
        ),
    }
}

fn journal(config: &UpdateConfig) -> PathBuf {
    config.root.join("backup-activation.json")
}

fn phase(config: &UpdateConfig, job: &mut Activation, name: &str) -> Result<()> {
    job.phase = name.into();
    store::atomic(&journal(config), job)
}

async fn finish(config: &UpdateConfig, job: &Activation, error: Option<String>) -> Result<()> {
    if job.phase != "draining" {
        worker::n1_services(config, false, "start").await?;
        config
            .recovery
            .as_ref()
            .ok_or("Paired recovery is required.")?
            .wait_native_listeners(false)
            .await?;
        worker::start_previous(config).await?;
        worker::wait_healthy(config, &job.previous_version, job, true).await?;
    }
    let (status, message) = if error.is_some() {
        (
            "failed",
            "No completed recovery point was confirmed for this job.",
        )
    } else {
        (
            "completed",
            "PostgreSQL archive and every N1 recovery point were verified.",
        )
    };
    store::terminal(config, status, message, error)?;
    store::remove(&config.root.join("announcement.json"))?;
    store::remove(&config.root.join("request.json"))?;
    store::remove(&config.root.join("maintenance.json"))?;
    store::remove(&journal(config))
}

fn plan(config: &UpdateConfig) -> Result<&recovery::RecoveryConfig> {
    let plan = config
        .recovery
        .as_ref()
        .ok_or("Paired recovery is required.")?;
    if recovery::runtime_path(config)? != plan.primary_runtime {
        return Err(
            "Provision a recovery plan for the restored deployment before capturing a new backup."
                .into(),
        );
    }
    Ok(plan)
}

pub(super) async fn resume(config: &UpdateConfig) -> Result<bool> {
    let path = journal(config);
    if !path.exists() {
        return Ok(false);
    }
    let job: Activation = store::read(&path)?;
    let plan = plan(config)?;
    plan.check_identity(&job)?;
    // A crash after reopening leaves a terminal result and at most the journal.
    if !config.root.join("maintenance.json").exists() && !config.root.join("request.json").exists()
    {
        store::remove(&path)?;
        return Ok(true);
    }
    worker::assert_service(config).await?;
    plan.assert_n1_services(config).await?;
    let captured = match job.phase.as_str() {
        "draining" => false,
        "stopping" | "captured" => {
            set_maintenance(config, &job)?;
            tokio::task::block_in_place(|| recovery::verified_bundle(config, &job)).is_ok()
        }
        _ => {
            return Err(
                "Invalid backup recovery journal. Maintenance needs operator attention.".into(),
            );
        }
    };
    finish(
        config,
        &job,
        (!captured).then(|| {
            "Backup was interrupted before the paired recovery point could be confirmed.".into()
        }),
    )
    .await?;
    Ok(true)
}

fn set_maintenance(config: &UpdateConfig, job: &Activation) -> Result<()> {
    store::atomic(
        &config.root.join("maintenance.json"),
        &json!({
            "uid":job.uid,"version":job.version,"started_at":job.started_at,"health_secret":job.health_secret,"action":"backup",
        }),
    )
}

pub(super) async fn run(config: &UpdateConfig, request: &Request) -> Result<()> {
    let plan = plan(config)?;
    worker::assert_service(config).await?;
    plan.assert_n1_services(config).await?;
    let version = worker::installed_version(config).await?;
    let slot = worker::current_slot(config)?;
    let expected_database = health::database_id(&plan.primary_runtime)?;
    let status = worker::health(config).await?;
    if status["managed"] != true
        || status["version"].as_str() != Some(version.as_str())
        || status["database_id"].as_str() != Some(expected_database.as_str())
    {
        return Err(
            "EMX is not serving the release and PostgreSQL runtime selected for capture.".into(),
        );
    }
    if status["active_call_participants"].as_u64() != Some(0) {
        return Err(
            "An active call prevents the backup outage. Retry when calls have ended.".into(),
        );
    }
    if config.notice_seconds > 0 {
        let scheduled = store::now() + (config.notice_seconds * 1000) as i64;
        store::atomic(
            &config.root.join("announcement.json"),
            &json!({
                "uid":request.uid,"version":version,"scheduled_at":scheduled,"action":"backup",
            }),
        )?;
        store::progress(
            config,
            "announced",
            "Workspace access will pause for the paired backup.",
            0,
            0,
        )?;
        tokio::time::sleep(Duration::from_secs(config.notice_seconds)).await;
        store::remove(&config.root.join("announcement.json"))?;
    }
    let mut job = Activation {
        uid: request.uid.clone(),
        phase: "draining".into(),
        previous_slot: slot.clone(),
        candidate_slot: slot,
        version: version.clone(),
        previous_version: version,
        snapshot: None,
        snapshot_sha256: None,
        recovery_sha256: Some(plan.identity()?),
        started_at: store::now(),
        health_secret: format!("{}{}", Uuid::new_v4(), Uuid::new_v4()),
    };
    store::atomic(&journal(config), &job)?;
    set_maintenance(config, &job)?;
    let result: Result<()> = async {
        store::progress(
            config,
            "draining",
            "Waiting for active workspace requests to finish.",
            0,
            0,
        )?;
        tokio::time::timeout(Duration::from_secs(config.drain_timeout_seconds), async {
            loop {
                let status = worker::health(config).await?;
                if status["active_call_participants"].as_u64() != Some(0) {
                    return Err("An active call prevents the backup outage.".to_string());
                }
                if status["inflight"].as_u64() == Some(0) {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        })
        .await
        .map_err(|_| "Active requests did not drain before the backup deadline.")??;
        phase(config, &mut job, "stopping")?;
        worker::stopped(config).await?;
        store::progress(
            config,
            "backing_up",
            "Capturing the PostgreSQL archive and verifying the N1 recovery points.",
            0,
            0,
        )?;
        worker::capture_pair(config, &mut job).await?;
        phase(config, &mut job, "captured")?;
        Ok(())
    }
    .await;
    plan.check_identity(&job)?;
    finish(config, &job, result.err()).await
}
