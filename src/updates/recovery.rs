//! Operator-owned paired recovery for the restricted managed-update rehearsal.
use super::{
    UpdateConfig, package,
    store::{self, Activation, Result},
};
use crate::origin::postgres::runtime;
use serde::{Deserialize, Serialize};
use sqlx_postgres::PgConnectOptions;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    str::FromStr,
    time::Duration,
};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryConfig {
    pub script: PathBuf,
    pub capture_settings: PathBuf,
    pub restore_settings: PathBuf,
    pub primary_runtime: PathBuf,
    pub primary_setup: PathBuf,
    pub restored_runtime: PathBuf,
    pub restored_setup: PathBuf,
    pub primary_n1: BTreeMap<Uuid, String>,
    pub restored_n1: BTreeMap<Uuid, String>,
    pub timeout_seconds: u64,
}
#[derive(Debug, Deserialize, PartialEq, Eq)]
struct Target {
    socket: PathBuf,
    port: u16,
    database: String,
}
#[derive(Deserialize)]
struct OperatorSettings {
    postgres: Target,
    nodes: Vec<Node>,
}
#[derive(Deserialize)]
struct Node {
    uid: Uuid,
    config: Option<PathBuf>,
    output_config: Option<PathBuf>,
}
#[derive(Deserialize)]
struct DatabaseSettings {
    url: String,
    local_plaintext: bool,
}
#[derive(Deserialize)]
struct Manifest {
    format: String,
    product: String,
    database_sha256: String,
    points: BTreeMap<Uuid, String>,
}

const MODE: &str = "emx-offline-recovery-v1";

impl RecoveryConfig {
    pub(super) fn validate(&self, update: &UpdateConfig) -> Result<()> {
        let sandbox = update.root.parent().ok_or("Update root has no parent")?;
        if (!update.managed_deployment && update.scope != "user")
            || sandbox.parent().is_none()
            || update.deployment_dir.parent() != Some(sandbox)
            || !(10..=86400).contains(&self.timeout_seconds)
        {
            return Err("Managed recovery requires sibling update/deployment directories. A rehearsal requires user systemd.".into());
        }
        let mut units = std::collections::BTreeSet::from([update.service.as_str()]);
        if self.primary_n1.keys().ne(self.restored_n1.keys())
            || self.primary_n1.is_empty()
            || self
                .primary_n1
                .values()
                .chain(self.restored_n1.values())
                .any(|unit| !super::config::valid_unit(unit) || !units.insert(unit))
        {
            return Err(
                "Configure one distinct source and recovery systemd unit per N1 owner.".into(),
            );
        }
        for path in [
            &self.capture_settings,
            &self.restore_settings,
            &self.primary_runtime,
            &self.primary_setup,
            &self.restored_runtime,
            &self.restored_setup,
        ] {
            if !path.starts_with(sandbox) || fs::canonicalize(path).ok().as_ref() != Some(path) {
                return Err(
                    "Use physical, private recovery settings under the rehearsal directory.".into(),
                );
            }
        }
        if !self.script.is_absolute()
            || fs::canonicalize(&self.script).ok().as_ref() != Some(&self.script)
            || !self.script.is_file()
        {
            return Err(
                "Configure the trusted deployment recovery script by its physical path.".into(),
            );
        }
        let capture = settings(&self.capture_settings)?;
        let restore = settings(&self.restore_settings)?;
        if capture.postgres == restore.postgres
            || (!update.managed_deployment
                && (!preview_name(&capture.postgres.database)
                    || !preview_name(&restore.postgres.database)))
            || !capture.postgres.socket.starts_with(sandbox)
            || !restore.postgres.socket.starts_with(sandbox)
            || capture.postgres.socket == restore.postgres.socket
        {
            return Err("Managed recovery requires two separate local PostgreSQL clusters. Rehearsal databases must use preview names.".into());
        }
        for (settings_path, target) in [
            (&self.primary_runtime, &capture.postgres),
            (&self.primary_setup, &capture.postgres),
            (&self.restored_runtime, &restore.postgres),
            (&self.restored_setup, &restore.postgres),
        ] {
            if database_target(settings_path)? != *target {
                return Err(
                    "The recovery catalogue and EMX runtime or migration database differ.".into(),
                );
            }
        }
        for (plan, units, restoring) in [
            (&capture, &self.primary_n1, false),
            (&restore, &self.restored_n1, true),
        ] {
            if plan.nodes.len() != units.len() {
                return Err("Recovery settings and N1 service counts differ.".into());
            }
            let mut bindings = std::collections::BTreeSet::new();
            for node in &plan.nodes {
                let path = if restoring {
                    &node.output_config
                } else {
                    &node.config
                };
                if !units.contains_key(&node.uid)
                    || !bindings.insert(node.uid)
                    || path.as_ref().is_none_or(|p| {
                        !p.starts_with(sandbox)
                            || p.components().any(|c| c == std::path::Component::ParentDir)
                    })
                {
                    return Err("Each N1 recovery service needs an explicit configuration under the rehearsal directory.".into());
                }
            }
        }
        Ok(())
    }

    pub(super) fn identity(&self) -> Result<String> {
        use sha2::Digest;
        let mut digest = sha2::Sha256::new();
        digest.update(serde_json::to_vec(self).map_err(|e| e.to_string())?);
        for path in [
            &self.script,
            &self.capture_settings,
            &self.restore_settings,
            &self.primary_runtime,
            &self.primary_setup,
            &self.restored_runtime,
            &self.restored_setup,
        ] {
            digest.update(package::hash_file(path)?);
        }
        Ok(package::hex(&digest.finalize()))
    }
    pub(super) fn check_identity(&self, job: &Activation) -> Result<()> {
        if job.recovery_sha256.as_deref() != Some(self.identity()?.as_str()) {
            return Err("The paired recovery plan changed during activation. Preserve maintenance and recover with the original plan.".into());
        }
        Ok(())
    }

    pub(super) async fn assert_n1_services(&self, update: &UpdateConfig) -> Result<()> {
        for (file, units, restoring) in [
            (&self.capture_settings, &self.primary_n1, false),
            (&self.restore_settings, &self.restored_n1, true),
        ] {
            for node in settings(file)?.nodes {
                let path = if restoring {
                    node.output_config
                } else {
                    node.config
                }
                .ok_or("Missing N1 configuration")?;
                let start = super::worker::systemctl_unit(
                    update,
                    &units[&node.uid],
                    &["show", "--value", "--property=ExecStart"],
                )
                .await?;
                let args = start
                    .split_once("argv[]=")
                    .and_then(|(_, rest)| rest.split_once(" ;"));
                let valid = args.is_some_and(|(argv, rest)| {
                    !rest.contains("argv[]=")
                        && argv
                            .rsplit_once(" serve --config ")
                            .is_some_and(|(exe, file)| {
                                Path::new(exe).is_absolute() && Path::new(file) == path
                            })
                });
                if !valid {
                    return Err(
                        "Each N1 service must serve its exact configured recovery path.".into(),
                    );
                }
            }
        }
        Ok(())
    }

    pub(super) async fn wait_native_listeners(&self, restored: bool) -> Result<()> {
        let file = if restored {
            &self.restore_settings
        } else {
            &self.capture_settings
        };
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        for node in settings(file)?.nodes {
            let path = if restored {
                node.output_config
            } else {
                node.config
            }
            .ok_or("Missing N1 configuration")?;
            let config: serde_json::Value = read_private(&path)?;
            let address: std::net::SocketAddr = config["native_address"]
                .as_str()
                .ok_or("Missing native listener")?
                .parse()
                .map_err(|_| "Invalid native listener")?;
            if !address.ip().is_loopback() {
                return Err("Managed rehearsal N1 listeners must be loopback-only.".into());
            }
            loop {
                if tokio::time::timeout(
                    Duration::from_millis(250),
                    tokio::net::TcpStream::connect(address),
                )
                .await
                .is_ok_and(|connection| connection.is_ok())
                {
                    break;
                }
                if tokio::time::Instant::now() >= deadline {
                    return Err("An N1 listener did not become available.".into());
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        Ok(())
    }

    pub(super) async fn apply(
        &self,
        update: &UpdateConfig,
        action: &str,
        bundle: &Path,
    ) -> Result<()> {
        let plan = if action == "capture" {
            &self.capture_settings
        } else {
            &self.restore_settings
        };
        let mut command = tokio::process::Command::new("/usr/bin/python3");
        command
            .arg(&self.script)
            .arg(action)
            .arg("--settings")
            .arg(plan)
            .arg("--bundle")
            .arg(bundle)
            .current_dir(&update.deployment_dir)
            .env("PYTHONDONTWRITEBYTECODE", "1");
        output(
            command,
            self.timeout_seconds,
            &format!("Paired recovery {action}"),
        )
        .await?;
        Ok(())
    }
}

fn preview_name(name: &str) -> bool {
    name.strip_prefix("origin_preview_").is_some_and(|suffix| {
        suffix.len() == 32 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

fn settings(path: &Path) -> Result<OperatorSettings> {
    read_private(path)
}
fn read_private<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let contents = runtime::read_private(path).map_err(|e| e.to_string())?;
    serde_json::from_slice(&contents).map_err(|_| "Invalid private recovery configuration.".into())
}

fn database_target(path: &Path) -> Result<Target> {
    let file: DatabaseSettings = read_private(path)?;
    let target = PgConnectOptions::from_str(&file.url)
        .map_err(|_| "Invalid recovery database connection.")?;
    if !file.local_plaintext {
        return Err("Rehearsal must connect to local preview sockets.".into());
    }
    Ok(Target {
        socket: target
            .get_socket()
            .ok_or("Recovery database requires a local socket.")?
            .to_path_buf(),
        port: target.get_port(),
        database: target
            .get_database()
            .ok_or("Recovery database name is required.")?
            .into(),
    })
}

pub(super) fn runtime_link(config: &UpdateConfig) -> PathBuf {
    config.root.join("database-runtime.json")
}

pub(super) fn runtime_path(config: &UpdateConfig) -> Result<PathBuf> {
    let plan = config
        .recovery
        .as_ref()
        .ok_or("Paired recovery rehearsal is not configured.")?;
    let path = fs::read_link(runtime_link(config))
        .map_err(|_| "Managed preview requires an explicit runtime settings link.")?;
    if path != plan.primary_runtime && path != plan.restored_runtime {
        return Err("The managed runtime link does not select a configured database.".into());
    }
    Ok(path)
}

pub(super) fn switch_runtime(config: &UpdateConfig, path: &Path) -> Result<()> {
    let temporary = config.root.join(format!("runtime-{}.tmp", Uuid::new_v4()));
    std::os::unix::fs::symlink(path, &temporary).map_err(|e| e.to_string())?;
    fs::rename(temporary, runtime_link(config)).map_err(|e| e.to_string())?;
    store::sync_dir(&config.root)
}

pub(super) fn bundle(config: &UpdateConfig, job: &Activation) -> Result<PathBuf> {
    let uid = Uuid::parse_str(&job.uid).map_err(|_| "Invalid recovery job identifier.")?;
    if uid.to_string() != job.uid {
        return Err("Use a canonical recovery job UUID.".into());
    }
    Ok(config.root.join("backups").join(format!("{uid}.recovery")))
}

pub(super) fn verified_bundle(config: &UpdateConfig, job: &Activation) -> Result<PathBuf> {
    let dir = bundle(config, job)?;
    if let Some(name) = &job.snapshot {
        if dir.file_name().and_then(|name| name.to_str()) != Some(name)
            || package::hash_file(&dir.join("recovery.json"))?
                != job.snapshot_sha256.as_deref().unwrap_or("")
        {
            return Err(
                "Recovery manifest changed since activation; maintenance stays enabled.".into(),
            );
        }
    }
    let manifest: Manifest = store::read(&dir.join("recovery.json"))?;
    let plan = config
        .recovery
        .as_ref()
        .ok_or("Paired recovery rehearsal is not configured.")?;
    if manifest.product != crate::origin::PRODUCT
        || manifest.format != MODE
        || manifest.points.keys().ne(plan.primary_n1.keys())
        || package::hash_file(&dir.join("workspace.dump"))? != manifest.database_sha256
    {
        return Err("Paired recovery bundle is incomplete or its archive checksum changed.".into());
    }
    Ok(dir)
}

pub(super) async fn database_command(
    config: &UpdateConfig,
    binary: &Path,
    action: &str,
    identity: &Path,
) -> Result<()> {
    let timeout = config
        .recovery
        .as_ref()
        .ok_or("Paired recovery rehearsal is not configured.")?
        .timeout_seconds;
    let mut command = tokio::process::Command::new(binary);
    command
        .arg(action)
        .arg(identity)
        .current_dir(&config.deployment_dir);
    let response = output(command, timeout, action).await?;
    let result: serde_json::Value = serde_json::from_str(&response)
        .map_err(|_| "EMX database command returned an invalid receipt.")?;
    let field = if action == "--origin-database-prepare" {
        "database_schema_prepared"
    } else {
        "verified"
    };
    if result[field] != true {
        return Err(format!("{action} did not confirm completion."));
    }
    Ok(())
}

async fn output(mut command: tokio::process::Command, seconds: u64, label: &str) -> Result<String> {
    let result = tokio::time::timeout(
        Duration::from_secs(seconds),
        command.kill_on_drop(true).output(),
    )
    .await
    .map_err(|_| format!("{label} timed out"))?
    .map_err(|e| e.to_string())?;
    if !result.status.success() {
        // This output comes from the trusted recovery operator tooling or a
        // signed application CLI. Do not record unrestricted child output.
        let output = String::from_utf8_lossy(&result.stderr);
        let detail = output
            .lines()
            .find(|line| line.starts_with("EMX recovery: "));
        return Err(match detail {
            Some(line) => format!("{label} failed: {line}"),
            None => format!("{label} failed ({})", result.status),
        });
    }
    Ok(String::from_utf8_lossy(&result.stdout).into_owned())
}
