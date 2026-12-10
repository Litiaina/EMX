//! Signed, opt-in updates. The independent worker survives stopping MX.
pub mod api;
pub(crate) mod backup;
mod config;
mod health;
mod package;
mod recovery;
mod store;
mod worker;

pub(crate) use config::UpdateConfig;
use std::sync::LazyLock;
static CONFIG: LazyLock<Result<Option<UpdateConfig>, String>> =
    LazyLock::new(config::server_config);
pub fn configuration() -> Result<Option<&'static UpdateConfig>, String> {
    CONFIG.as_ref().map(Option::as_ref).map_err(Clone::clone)
}
pub fn validate_startup() -> Result<(), String> {
    configuration().map(|_| ())
}
pub fn in_maintenance() -> bool {
    match configuration() {
        Ok(Some(config)) => match std::fs::symlink_metadata(config.root.join("maintenance.json")) {
            Ok(_) => true,
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
        },
        Ok(None) => false,
        Err(_) => true,
    }
}

pub(crate) async fn rehearsal(config_path: &std::path::Path) -> Result<(), String> {
    let bytes = crate::origin::postgres::runtime::read_private(config_path)
        .map_err(|error| error.to_string())?;
    let config: UpdateConfig = serde_json::from_slice(&bytes)
        .map_err(|_| "Invalid private rehearsal configuration.".to_string())?;
    config.validate()?;
    if config.managed_deployment {
        return Err("Use --update-worker for a managed deployment.".into());
    }
    run_worker(&config).await
}

async fn run_worker(config: &UpdateConfig) -> Result<(), String> {
    if std::fs::canonicalize(&config.root).ok().as_ref() != Some(&config.root)
        || std::fs::canonicalize(&config.deployment_dir).ok().as_ref()
            != Some(&config.deployment_dir)
    {
        return Err("Use existing, physical managed directories.".into());
    }
    let env = config.deployment_dir.join(crate::ENV_FILE);
    crate::origin::postgres::runtime::read_private(&env)
        .map_err(|_| "The managed deployment environment must be a private, owner-only file.")?;
    dotenv::from_path(env)
        .map_err(|_| "Cannot load the private managed deployment environment.")?;
    worker::run(config).await
}

pub(crate) fn managed_runtime(deployment: bool) -> Result<std::path::PathBuf, String> {
    let config =
        configuration()?.ok_or("Managed preview requires an explicit updater configuration.")?;
    if config.managed_deployment != deployment {
        return Err(
            "The service entry point must match managed_deployment in the update configuration."
                .into(),
        );
    }
    if std::env::current_dir().ok().as_ref() != Some(&config.deployment_dir) {
        return Err("Start the managed service from its configured physical working directory.".into());
    }
    if deployment {
        crate::origin::postgres::runtime::read_private(&config.deployment_dir.join(crate::ENV_FILE))
            .map_err(|_| "Provision a private, owner-only mx-origin.env before starting EMX.")?;
        config.live()?;
    }
    config
        .recovery
        .as_ref()
        .ok_or("Managed preview requires a paired recovery configuration.")?
        .validate(config)?;
    recovery::runtime_path(config)
}

pub(crate) fn runtime_identity(path: &std::path::Path) -> Result<String, String> {
    health::database_id(path)
}

pub(crate) async fn wait_for_activation(managed: bool) {
    while managed && in_maintenance() {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

pub async fn cli(args: &[String]) -> Option<Result<(), String>> {
    let command = args.first()?.as_str();
    if !matches!(
        command,
        "--update-worker" | "--update-keygen" | "--update-package" | "--update-bootstrap"
    ) {
        return None;
    }
    Some(match (command,args) {
        ("--update-worker",[_,flag,path]) if flag=="--config" => match UpdateConfig::load(path.as_ref()) {
            Ok(config)=>run_worker(&config).await,
            Err(error)=>Err(error),
        },
        ("--update-keygen",[_,path])=>package::keygen(path.as_ref()),
        ("--update-package",[_,source,key,output,channel])=>package::build(source.as_ref(),key.as_ref(),output.as_ref(),channel).await,
        ("--update-bootstrap",[_,path,archive])=>match UpdateConfig::load(path.as_ref()) {
            Ok(config)=>worker::bootstrap(&config,archive.as_ref()).await,
            Err(error)=>Err(error),
        },
        _=>Err("Usage: --update-worker --config FILE | --update-keygen PRIVATE_KEY_FILE | --update-package RELEASE_DIRECTORY PRIVATE_KEY_FILE OUTPUT.mxupdate CHANNEL | --update-bootstrap CONFIG PACKAGE".into()),
    })
}

#[cfg(test)]
mod tests;
