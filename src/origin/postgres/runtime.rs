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

pub(crate) fn read_private(path: &Path) -> Result<Vec<u8>> {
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

pub(crate) async fn open_managed(path: &Path) -> Result<Database> {
    use sqlx_core::row::Row;
    let db = open(path).await?;
    let result = async {
        let row = super::query(
            "SELECT NOT (rolsuper OR rolcreatedb OR rolcreaterole OR rolbypassrls
             OR has_schema_privilege('mx_origin','CREATE')
             OR has_schema_privilege('mx_workspace','CREATE')
             OR has_database_privilege(current_database(),'CREATE')) AS runtime_role
             FROM pg_roles WHERE rolname=current_user",
        )
        .fetch_one(&db.pool)
        .await?;
        if !row.try_get::<bool, _>("runtime_role")? {
            return Err(Error::Configuration(
                "managed EMX requires a restricted PostgreSQL runtime role",
            ));
        }
        Ok(())
    }
    .await;
    if let Err(error) = result {
        db.close().await;
        return Err(error);
    }
    Ok(db)
}

/// Explicit development preview only. This never opens the ordinary server
/// gate, runs migrations, or adopts an original MX/production database.
pub(crate) async fn open_preview(path: &Path) -> Result<Database> {
    use sqlx_core::row::Row;
    let db = open(path).await?;
    let result=async {
        let r=super::query("SELECT current_database() AS name, inet_server_addr() IS NULL AS local_socket, rolsuper,rolcreatedb,rolcreaterole,rolbypassrls FROM pg_roles WHERE rolname=current_user")
            .fetch_one(&db.pool).await?;
        let name:String=r.try_get("name")?;
        let suffix=name.strip_prefix("origin_preview_").unwrap_or("");
        let isolated=suffix.len()==32 && suffix.bytes().all(|b|b.is_ascii_hexdigit()) && r.try_get::<bool,_>("local_socket")?
            && !r.try_get::<bool,_>("rolsuper")? && !r.try_get::<bool,_>("rolcreatedb")?
            && !r.try_get::<bool,_>("rolcreaterole")? && !r.try_get::<bool,_>("rolbypassrls")?;
        if !isolated {return Err(Error::Configuration("preview requires an explicitly prepared origin_preview_<UUID hex> database on a local Unix socket with an unprivileged runtime role"));}
        Ok(())
    }.await;
    if let Err(error) = result {
        db.close().await;
        return Err(error);
    }
    Ok(db)
}
