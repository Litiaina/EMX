//! Signed, opt-in updates. The independent worker survives stopping MX.
pub mod api;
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
        Ok(Some(config)) => config.root.join("maintenance.json").exists(),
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
    if std::fs::canonicalize(&config.root).ok().as_ref() != Some(&config.root)
        || std::fs::canonicalize(&config.deployment_dir).ok().as_ref()
            != Some(&config.deployment_dir)
    {
        return Err("Use existing, physical managed preview directories.".into());
    }
    dotenv::from_path(config.deployment_dir.join(crate::ENV_FILE))
        .map_err(|_| "Cannot load the private managed preview environment.")?;
    worker::run(&config).await
}

pub(crate) fn managed_runtime() -> Result<std::path::PathBuf, String> {
    let config =
        configuration()?.ok_or("Managed preview requires an explicit updater configuration.")?;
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

pub async fn cli(args: Vec<String>) -> Option<Result<(), String>> {
    let command = args.first()?.as_str();
    if !matches!(
        command,
        "--update-worker" | "--update-keygen" | "--update-package"
    ) {
        return None;
    }
    Some(match (command,args.as_slice()) {
        ("--update-worker",[_,flag,path]) if flag=="--config" => match UpdateConfig::load(path.as_ref()) {
            Ok(config)=>worker::run(&config).await,
            Err(error)=>Err(error),
        },
        ("--update-keygen",[_,path])=>package::keygen(path.as_ref()),
        ("--update-package",[_,source,key,output,channel])=>package::build(source.as_ref(),key.as_ref(),output.as_ref(),channel).await,
        _=>Err("Usage: --update-worker --config FILE | --update-keygen PRIVATE_KEY_FILE | --update-package RELEASE_DIRECTORY PRIVATE_KEY_FILE OUTPUT.mxupdate CHANNEL".into()),
    })
}

#[cfg(test)]
mod tests;
