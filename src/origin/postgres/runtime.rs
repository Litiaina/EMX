//! Independent runtime database configuration, produced by Origin deployment.
use super::{Config, Database, Error, Result, Transport};
use serde::Deserialize;
use std::{
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    url: String,
    local_plaintext: bool,
    ca_file: Option<PathBuf>,
    max_connections: u32,
    #[serde(default)]
    min_connections: u32,
    #[serde(default = "default_timeout")]
    acquire_timeout_seconds: u64,
}
fn default_timeout() -> u64 {
    10
}

pub(super) fn read_private(path: &Path) -> Result<Vec<u8>> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|_| {
        Error::Configuration("cannot open private Origin database runtime settings")
    })?;
    let metadata = file
        .metadata()
        .map_err(|_| Error::Configuration("cannot inspect runtime settings"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if metadata.permissions().mode() & 0o077 != 0
            || metadata.uid() != unsafe { libc::geteuid() }
        {
            return Err(Error::Configuration(
                "runtime database settings must be current-user-owned and owner-only",
            ));
        }
    }
    if !metadata.is_file() || metadata.len() > 16 * 1024 {
        return Err(Error::Configuration(
            "runtime database settings require a small regular file",
        ));
    }
    let mut data = Vec::new();
    file.take(16 * 1024 + 1)
        .read_to_end(&mut data)
        .map_err(|_| Error::Configuration("cannot read runtime settings"))?;
    if data.len() > 16 * 1024 {
        return Err(Error::Configuration(
            "runtime database settings are too large",
        ));
    }
    Ok(data)
}
pub(crate) async fn open(path: &Path) -> Result<Database> {
    let data = read_private(path)?;
    let settings: Settings = serde_json::from_slice(&data)
        .map_err(|_| Error::Configuration("invalid runtime settings; values withheld"))?;
    if settings.local_plaintext && settings.ca_file.is_some() {
        return Err(Error::Configuration(
            "contradictory database transport settings",
        ));
    }
    let db = Database::connect(&Config {
        url: settings.url,
        transport: if settings.local_plaintext {
            Transport::LocalPlaintext
        } else {
            Transport::VerifiedTls {
                ca: settings.ca_file,
            }
        },
        max_connections: settings.max_connections,
        min_connections: settings.min_connections,
        acquire_timeout_seconds: settings.acquire_timeout_seconds,
    })
    .await?;
    if let Err(error) = db.verify_schema().await {
        db.close().await;
        return Err(error);
    }
    Ok(db)
}
