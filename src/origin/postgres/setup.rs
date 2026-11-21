//! Explicit deployment-time schema preparation, never an application fallback.
use super::{Config, Database, Error, Result, Transport, query};
use serde::Deserialize;
use std::{io::Read, path::PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    url: String,
    local_plaintext: bool,
    ca_file: Option<PathBuf>,
    runtime_role: String,
}

/// The installer generates this private file. Do not accept a database URL on
/// the command line, where another local user could read the password.
pub(crate) async fn prepare(path: &std::path::Path) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|_| Error::Configuration("cannot open the private database setup file"))?;
    let metadata = file
        .metadata()
        .map_err(|_| Error::Configuration("cannot inspect database setup file"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if metadata.permissions().mode() & 0o077 != 0
            || metadata.uid() != unsafe { libc::geteuid() }
        {
            return Err(Error::Configuration(
                "database setup file must be owned by the current user with mode 600",
            ));
        }
    }
    if !metadata.is_file() || metadata.len() > 16 * 1024 {
        return Err(Error::Configuration(
            "database setup requires a small regular file",
        ));
    }
    let mut data = Vec::new();
    file.take(16 * 1024 + 1)
        .read_to_end(&mut data)
        .map_err(|_| Error::Configuration("cannot read database setup file"))?;
    if data.len() > 16 * 1024 {
        return Err(Error::Configuration("database setup file is too large"));
    }
    let settings: Settings = serde_json::from_slice(&data)
        .map_err(|_| Error::Configuration("invalid database setup file (values withheld)"))?;
    if !valid_role(&settings.runtime_role) || settings.local_plaintext && settings.ca_file.is_some()
    {
        return Err(Error::Configuration(
            "invalid runtime role or contradictory transport settings",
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
        max_connections: 2,
        min_connections: 0,
        acquire_timeout_seconds: 10,
    })
    .await?;
    let result = async {
        db.migrate_empty().await?;
        grant_runtime(&db, &settings.runtime_role).await
    }
    .await;
    db.close().await;
    result
}

fn valid_role(role: &str) -> bool {
    !role.is_empty()
        && role.len() <= 63
        && role
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Separate runtime DML privileges from migration/schema ownership. No role
/// creation or superuser credentials are needed by an application process.
pub(super) async fn grant_runtime(db: &Database, role: &str) -> Result<()> {
    if !valid_role(role) {
        return Err(Error::Configuration("invalid runtime role"));
    }
    let mut tx = db.pool.begin().await?;
    let safe_role = format!("\"{role}\"");
    query(&format!("GRANT USAGE ON SCHEMA mx_origin TO {safe_role}"))
        .execute(&mut *tx)
        .await?;
    query(&format!(
        "GRANT SELECT ON ALL TABLES IN SCHEMA mx_origin TO {safe_role}"
    ))
    .execute(&mut *tx)
    .await?;
    // Keep product identity and migration checksums read-only to the service.
    for table in [
        "storage_nodes",
        "storage_pools",
        "objects",
        "part_receipts",
        "object_references",
        "retention_pins",
        "purge_jobs",
        "allocation_observations",
        "object_payloads",
        "retirement_candidates",
    ] {
        query(&format!(
            "GRANT INSERT,UPDATE,DELETE ON mx_origin.{table} TO {safe_role}"
        ))
        .execute(&mut *tx)
        .await?;
    }
    query(&format!(
        "GRANT USAGE ON SCHEMA mx_workspace TO {safe_role}"
    ))
    .execute(&mut *tx)
    .await?;
    query(&format!(
        "GRANT SELECT,INSERT,UPDATE,DELETE ON ALL TABLES IN SCHEMA mx_workspace TO {safe_role}"
    ))
    .execute(&mut *tx)
    .await?;
    query(&format!(
        "GRANT USAGE ON ALL SEQUENCES IN SCHEMA mx_workspace TO {safe_role}"
    ))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn runtime_role_is_an_identifier_not_sql() {
        for role in ["mx_origin_app", "origin_42"] {
            assert!(super::valid_role(role));
        }
        for role in ["", "x;DROP ROLE x", "a\"b", "A", "a b", &"x".repeat(64)] {
            assert!(!super::valid_role(role));
        }
    }
}
