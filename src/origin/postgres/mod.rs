//! PostgreSQL-only Origin foundation. Never falls back to inherited SQLite.
//! Identity/configuration routes use this repository in isolated HTTP tests.
//! Full workspace integration and ordinary server startup remain held.
pub(crate) use federation::*;
pub(crate) mod accounts;
#[cfg(test)]
mod asset_tests;
pub(crate) mod assets;
mod books;
#[cfg(test)]
mod call_tests;
pub(crate) mod calls;
pub(crate) mod configuration;
#[cfg(test)]
mod configuration_tests;
#[cfg(test)]
mod conversation_file_tests;
pub(crate) mod conversation_files;
mod conversation_messages;
#[cfg(test)]
mod conversation_tests;
mod conversations;
pub(crate) mod dashboard;
#[cfg(test)]
mod dashboard_tests;
pub(crate) mod drive;
#[cfg(test)]
mod drive_tests;
mod federation;
pub(crate) mod field_changes;
pub(crate) mod file_browser;
#[cfg(test)]
mod file_browser_tests;
#[cfg(test)]
mod file_tests;
pub(crate) mod files;
#[cfg(test)]
mod import_tests;
pub(crate) mod imports;
#[cfg(test)]
mod lifecycle_tests;
pub(crate) mod live;
mod live_signals;
#[cfg(test)]
mod live_tests;
pub(crate) mod modules;
#[cfg(test)]
mod notification_tests;
pub(crate) mod notifications;
mod payloads;
pub(crate) mod plan_views;
pub(crate) mod record_activity;
mod record_history;
mod record_lifecycle;
mod record_list;
mod record_read;
#[cfg(test)]
mod record_tests;
pub(crate) mod records;
mod relationship_reads;
pub(crate) mod recovery;
mod retirement;
pub(crate) mod runtime;
pub(crate) mod schema;
#[cfg(test)]
mod schema_tests;
pub(crate) mod search;
pub(crate) mod file_index;
#[cfg(test)]
mod seminar_tests;
pub(crate) mod settings;
pub(crate) mod setup;
mod storage_layout;
pub(crate) mod storage_setup;
#[cfg(test)]
mod tests;
mod workflow_decisions;
mod workflow_queue;
#[cfg(test)]
mod workflow_tests;
#[cfg(test)]
mod workspace_tests;
use sha2::{Digest, Sha256};
use sqlx_core::{connection::ConnectOptions, pool::PoolOptions, raw_sql::raw_sql, row::Row};
use sqlx_postgres::{PgConnectOptions, PgPool, PgSslMode, Postgres};
use std::{
    path::PathBuf,
    str::FromStr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub(crate) use sqlx_core::query::query;
pub(crate) type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Configuration(&'static str),
    Validation(String),
    Quota,
    Gone,
    Duplicate(String),
    ConflictDetail(String),
    NotFound,
    Forbidden,
    Identity,
    Conflict(&'static str),
    NoPlacement,
    StorageCapacity { requested: i64, available: i64 },
    LeaseLost,
    Database(String),
    Storage(u16),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Quota => write!(f, "Drive owner quota would be exceeded"),
            Self::Gone => write!(
                f,
                "This operation was cancelled or its destination was permanently removed"
            ),
            Self::Storage(status) => write!(
                f,
                "Origin native storage operation failed ({status}); preserve the upload operation identity"
            ),
            Self::Configuration(message) => write!(f, "Origin PostgreSQL configuration: {message}"),
            Self::Validation(_) => write!(
                f,
                "Origin workspace validation failed; inspect the authorized API response"
            ),
            Self::NotFound => write!(f, "Origin workspace resource not found"),
            Self::Duplicate(_) => write!(
                f,
                "Origin workspace unique field conflict; inspect the authorized API response"
            ),
            Self::ConflictDetail(_) => write!(
                f,
                "Origin workspace conflict; inspect the authorized API response"
            ),
            Self::Forbidden => write!(f, "Origin workspace access denied"),
            Self::Identity => write!(
                f,
                "The database is not the expected EMX schema/version; no automatic import is permitted"
            ),
            Self::Conflict(message) => write!(f, "Origin storage conflict: {message}"),
            Self::NoPlacement => write!(
                f,
                "No verified writable N1 pool is available for placement"
            ),
            Self::StorageCapacity { requested, available } => write!(
                f,
                "N1 pool budget is insufficient for {requested} bytes ({available} bytes available on the largest writable pool)"
            ),
            Self::LeaseLost => write!(
                f,
                "Origin worker claim is stale or expired; preserve and reconcile the existing allocation"
            ),
            Self::Database(code) => write!(
                f,
                "Origin PostgreSQL operation failed ({code}); preserve the operation ID before retrying"
            ),
        }
    }
}
impl std::error::Error for Error {}
impl From<sqlx_core::Error> for Error {
    fn from(error: sqlx_core::Error) -> Self {
        // PostgreSQL error detail can contain keys, credentials or field values.
        // Retain SQLSTATE, not the statement, URL, detail or untrusted message.
        let code = match error {
            sqlx_core::Error::Database(e) => e
                .code()
                .map(|s| s.into_owned())
                .unwrap_or_else(|| "database".into()),
            sqlx_core::Error::PoolTimedOut => "pool_timeout".into(),
            sqlx_core::Error::RowNotFound => "not_found".into(),
            _ => "connection_or_protocol".into(),
        };
        Self::Database(code)
    }
}

/// No Debug: a DSN may contain a password. TLS is never inferred from a URL's
/// downgrade options. LocalPlaintext must be explicitly chosen for Unix sockets
/// or numeric loopback; remote servers always use peer/name verification.
pub(crate) enum Transport {
    VerifiedTls { ca: Option<PathBuf> },
    LocalPlaintext,
}
pub(crate) struct Config {
    pub url: String,
    pub transport: Transport,
    pub max_connections: u32,
    pub min_connections: u32,
    pub acquire_timeout_seconds: u64,
}
impl Config {
    fn options(&self) -> Result<PgConnectOptions> {
        if !(1..=256).contains(&self.max_connections)
            || self.min_connections > self.max_connections
            || !(1..=60).contains(&self.acquire_timeout_seconds)
        {
            return Err(Error::Configuration("invalid bounded connection pool"));
        }
        let mut options = PgConnectOptions::from_str(&self.url)
            .map_err(|_| Error::Configuration("invalid PostgreSQL connection URL"))?;
        if options.get_database().is_none_or(|s| s.is_empty()) {
            return Err(Error::Configuration(
                "an explicit Origin database is required",
            ));
        }
        options = match &self.transport {
            Transport::LocalPlaintext => {
                if !matches!(options.get_host(), "127.0.0.1" | "::1")
                    && options.get_socket().is_none()
                {
                    return Err(Error::Configuration(
                        "plaintext PostgreSQL is restricted to explicit loopback or Unix sockets",
                    ));
                }
                options.ssl_mode(PgSslMode::Disable)
            }
            Transport::VerifiedTls { ca } => {
                let options = options.ssl_mode(PgSslMode::VerifyFull);
                if let Some(ca) = ca {
                    options.ssl_root_cert(ca)
                } else {
                    options
                }
            }
        };
        Ok(options
            .application_name("mx-origin")
            .disable_statement_logging())
    }
}

#[derive(Clone)]
pub(crate) struct Database {
    pub(super) pool: PgPool,
    ready: Arc<AtomicBool>,
    live_signals: Arc<live_signals::Signals>,
}
const SCHEMA: &str = include_str!("migrations/0001_federation.sql");
const MIGRATIONS: &[(i64, &str)] = &[
    (1, SCHEMA),
    (2, include_str!("migrations/0002_workspace_identity.sql")),
    (3, include_str!("migrations/0003_modules.sql")),
    (4, include_str!("migrations/0004_settings.sql")),
    (5, include_str!("migrations/0005_record_structure.sql")),
    (6, include_str!("migrations/0006_module_configuration.sql")),
    (7, include_str!("migrations/0007_record_lifecycle.sql")),
    (8, include_str!("migrations/0008_workflow_decisions.sql")),
    (9, include_str!("migrations/0009_operational_books.sql")),
    (10, include_str!("migrations/0010_notifications.sql")),
    (11, include_str!("migrations/0011_record_files.sql")),
    (12, include_str!("migrations/0012_storage_layout.sql")),
    (13, include_str!("migrations/0013_live_delivery.sql")),
    (14, include_str!("migrations/0014_workspace_assets.sql")),
    (15, include_str!("migrations/0015_retirement_backoff.sql")),
    (16, include_str!("migrations/0016_collaboration.sql")),
    (17, include_str!("migrations/0017_file_activity.sql")),
    (18, include_str!("migrations/0018_drive.sql")),
    (19, include_str!("migrations/0019_file_browser.sql")),
    (20, include_str!("migrations/0020_browser_delivery.sql")),
    (21, include_str!("migrations/0021_drive_cancellation.sql")),
    (
        22,
        include_str!("migrations/0022_drive_reconciliation_indexes.sql"),
    ),
    (
        23,
        include_str!("migrations/0023_live_foreground_admission.sql"),
    ),
    (24, include_str!("migrations/0024_calls.sql")),
    (25, include_str!("migrations/0025_dashboard.sql")),
    (26, include_str!("migrations/0026_seminars.sql")),
    (
        27,
        include_str!("migrations/0027_personal_record_notifications.sql"),
    ),
    (28, include_str!("migrations/0028_plan_images.sql")),
    (29, include_str!("migrations/0029_record_search.sql")),
    (30, include_str!("migrations/0030_attachment_names.sql")),
    (31, include_str!("migrations/0031_record_imports.sql")),
    (32, include_str!("migrations/0032_universal_search.sql")),
    (33, include_str!("migrations/0033_search_keys.sql")),
];
impl Database {
    /// Runtime validation is read-only. The deployment migrator, not an
    /// application's DML credentials, owns schema upgrades.
    pub(crate) async fn verify_schema(&self) -> Result<()> {
        self.ready.store(false, Ordering::Release);
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let identity = query("SELECT product FROM mx_origin.identity WHERE singleton")
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| Error::Identity)?
            .try_get::<String, _>("product")?;
        let versions = query("SELECT version,sha256 FROM mx_origin.migrations ORDER BY version")
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| Error::Identity)?;
        if identity != super::PRODUCT || versions.len() != MIGRATIONS.len() {
            return Err(Error::Identity);
        }
        for (row, (version, sql)) in versions.iter().zip(MIGRATIONS.iter()) {
            let checksum: String = Sha256::digest(sql.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            if row.try_get::<i64, _>("version")? != *version
                || row.try_get::<String, _>("sha256")? != checksum
            {
                return Err(Error::Identity);
            }
        }
        tx.commit().await?;
        self.ready.store(true, Ordering::Release);
        Ok(())
    }
    pub(crate) async fn connect(config: &Config) -> Result<Self> {
        let pool = PoolOptions::<Postgres>::new()
            .max_connections(config.max_connections).min_connections(config.min_connections)
            .acquire_timeout(Duration::from_secs(config.acquire_timeout_seconds))
            .after_connect(|connection, _| Box::pin(async move {
                query("SELECT set_config('statement_timeout','10s',false),set_config('lock_timeout','5s',false),set_config('idle_in_transaction_session_timeout','15s',false),set_config('synchronous_commit','on',false),set_config('search_path','pg_catalog',false)")
                    .execute(connection).await?;
                Ok(())
            })).connect_with(config.options()?).await?;
        Ok(Self {
            pool,
            ready: Arc::new(AtomicBool::new(false)),
            live_signals: Arc::new(live_signals::Signals::new()),
        })
    }
    pub(crate) fn require_ready(&self) -> Result<()> {
        if self.ready.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(Error::Identity)
        }
    }
    pub(crate) async fn close(&self) {
        self.pool.close().await;
    }

    /// Explicit, migration-only call. Refuses another populated application DB.
    /// Advisory serialization is limited to migrations, never normal writes.
    pub(crate) async fn migrate_empty(&self) -> Result<()> {
        self.ready.store(false, Ordering::Release);
        let mut tx = self.pool.begin().await?;
        query("SELECT pg_advisory_xact_lock(72020353187001)")
            .execute(&mut *tx)
            .await?;
        let exists: bool =
            query("SELECT EXISTS(SELECT 1 FROM pg_namespace WHERE nspname='mx_origin') AS present")
                .fetch_one(&mut *tx)
                .await?
                .try_get("present")?;
        let checksum = |sql: &str| -> String {
            Sha256::digest(sql.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        };
        let mut applied = 0;
        if exists {
            let identity: String = query("SELECT product FROM mx_origin.identity WHERE singleton")
                .fetch_one(&mut *tx)
                .await
                .map_err(|_| Error::Identity)?
                .try_get("product")?;
            let versions =
                query("SELECT version,sha256 FROM mx_origin.migrations ORDER BY version")
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(|_| Error::Identity)?;
            if identity != super::PRODUCT
                || versions.is_empty()
                || versions.len() > MIGRATIONS.len()
            {
                return Err(Error::Identity);
            }
            for (row, (version, sql)) in versions.iter().zip(MIGRATIONS.iter()) {
                if row.try_get::<i64, _>("version")? != *version
                    || row.try_get::<String, _>("sha256")? != checksum(sql)
                {
                    return Err(Error::Identity);
                }
            }
            applied = versions.len();
        } else {
            let populated: bool = query("SELECT EXISTS(SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname NOT LIKE 'pg_%' AND n.nspname<>'information_schema' AND c.relkind IN ('r','p','v','m','S','f')) AS present")
                .fetch_one(&mut *tx).await?.try_get("present")?;
            if populated {
                return Err(Error::Identity);
            }
        }
        for (version, sql) in &MIGRATIONS[applied..] {
            raw_sql(sql).execute(&mut *tx).await?;
            query("INSERT INTO mx_origin.migrations(version,sha256) VALUES($1,$2)")
                .bind(*version)
                .bind(checksum(sql))
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        self.ready.store(true, Ordering::Release);
        Ok(())
    }
}

#[cfg(test)]
mod unit {
    use super::*;
    fn config(url: &str) -> Config {
        Config {
            url: url.into(),
            transport: Transport::LocalPlaintext,
            max_connections: 8,
            min_connections: 0,
            acquire_timeout_seconds: 5,
        }
    }
    #[test]
    fn remote_plaintext_and_invalid_pool_are_refused_without_connecting() {
        assert!(config("postgresql://u@192.0.2.1/origin").options().is_err());
        assert!(config("postgresql://u@localhost/origin").options().is_err());
        assert!(config("postgresql://u@127.0.0.1/origin").options().is_ok());
        let mut c = config("postgresql://u@127.0.0.1/origin");
        c.max_connections = 0;
        assert!(c.options().is_err());
    }
    #[test]
    fn url_cannot_disable_verified_tls_or_echo_secrets() {
        let mut c = config("postgresql://u:SECRET@192.0.2.1/origin?sslmode=disable");
        c.transport = Transport::VerifiedTls { ca: None };
        assert!(matches!(
            c.options().unwrap().get_ssl_mode(),
            PgSslMode::VerifyFull
        ));
        let error = Error::from(sqlx_core::Error::Protocol("SECRET N1A1.object".into()));
        assert!(!error.to_string().contains("SECRET"));
        assert!(!error.to_string().contains("N1A1"));
    }
}
