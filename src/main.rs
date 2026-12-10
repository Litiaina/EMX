use anyhow::Context;
use axum::handler::HandlerWithoutStateExt;
use axum::http::uri::Authority;
use axum::http::{StatusCode, Uri};
use axum::response::Redirect;
use axum::{BoxError, Router};

use axum_extra::extract::Host;
use axum_server::tls_rustls::RustlsConfig;

use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::time::Duration;

use tokio::signal;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use crate::api::hosting::handler::serve_static_files;
use crate::api::route::{api_route, handler_404};
use crate::config::init_config::init_default_config;
use crate::config::init_env::create_env_file;
use crate::config::load_config::CONFIG;

mod api;
mod config;
mod db;
mod macros;
mod middleware;
mod origin;
mod updates;
mod util;

pub const ENV_FILE: &str = "mx-origin.env";
pub const CONFIG_FILE: &str = "mx-origin.config";

#[derive(Debug, Clone, Copy)]
pub struct Ports {
    http: u16,
    https: u16,
}

#[tokio::main]
async fn main() {
    // Release identification must not initialize TLS, create configuration,
    // open the database or contact N1.
    if std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--version" || arg == "-V")
    {
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
        return;
    }

    let arguments = std::env::args_os()
        .skip(1)
        .map(|argument| argument.into_string())
        .collect::<Result<Vec<_>, _>>()
        .unwrap_or_else(|_| {
            eprintln!(
                "MX command-line arguments must be UTF-8. Use --help for supported commands."
            );
            std::process::exit(2);
        });
    if arguments.len() == 1 && matches!(arguments[0].as_str(), "--help" | "-h") {
        println!(
            "Litiaina EMX {} — development, unreleased\n\nUsage:\n  litiaina-mx-origin --version | -V\n  litiaina-mx-origin --origin-status\n  litiaina-mx-origin --origin-storage-check NATIVE_URL FRAGMENT [CA_PEM]\n  litiaina-mx-origin --help | -h\n\nThe read-only storage check reads N1_MX_ORIGIN_SECRET from the environment.\nNormal server startup, update activation and package signing are held until\ndirect LINK workspace integration and release qualification are complete.\nSee docs/origin-status.md and docs/origin-qualification.md.",
            env!("CARGO_PKG_VERSION")
        );
        println!(
            "\nExplicit deployment preparation only:\n  litiaina-mx-origin --origin-database-prepare PRIVATE_SETTINGS_JSON\n  litiaina-mx-origin --origin-database-check PRIVATE_RUNTIME_SETTINGS_JSON\n  litiaina-mx-origin --origin-recovery-verify PRIVATE_RUNTIME_SETTINGS_JSON\n\nThe check verifies the installed schema without migrations or server startup.\nThe offline preparation tool is deploy/origin_setup.py; production service activation remains held."
        );
        println!(
            "\nExplicit native registry preparation:\n  litiaina-mx-origin --origin-storage-configure PRIVATE_RUNTIME_JSON PRIVATE_STORAGE_JSON\n\nSee docs/origin-storage-configuration.md. Enrollment does not activate a node or start the server."
        );
        println!(
            "\nExplicit isolated development preview:\n  litiaina-mx-origin --origin-preview PRIVATE_RUNTIME_JSON\n\nManaged EMX service and independent worker:\n  litiaina-mx-origin --origin-managed\n  litiaina-mx-origin --origin-managed-preview\n  litiaina-mx-origin --update-worker --config PRIVATE_UPDATE_CONFIG\n\nRelease tools:\n  litiaina-mx-origin --update-bootstrap PRIVATE_UPDATE_CONFIG SIGNED_PACKAGE\n  litiaina-mx-origin --update-keygen PRIVATE_KEY_FILE\n  litiaina-mx-origin --update-package RELEASE_DIRECTORY PRIVATE_KEY_FILE OUTPUT.mxupdate CHANNEL\n\nSee docs/updates.md for managed service configuration."
        );
        return;
    }
    if arguments.as_slice() == ["--origin-status"] {
        println!("{}", origin::status());
        return;
    }
    if arguments
        .first()
        .is_some_and(|arg| arg == "--origin-storage-configure")
    {
        if arguments.len() != 3 {
            eprintln!("Use --origin-storage-configure PRIVATE_RUNTIME_JSON PRIVATE_STORAGE_JSON");
            std::process::exit(2);
        }
        match origin::postgres::storage_setup::configure(
            Path::new(&arguments[1]),
            Path::new(&arguments[2]),
        )
        .await
        {
            Ok(report) => println!("{report}"),
            Err(error) => {
                eprintln!("Origin storage configuration failed: {error}");
                std::process::exit(1);
            }
        }
        return;
    }
    if arguments
        .first()
        .is_some_and(|arg| arg == "--origin-recovery-verify")
    {
        if arguments.len() != 2 {
            eprintln!("Use --origin-recovery-verify PRIVATE_RUNTIME_SETTINGS_JSON");
            std::process::exit(2);
        }
        match origin::postgres::recovery::verify_recovery(Path::new(&arguments[1])).await {
            Ok(report) => println!("{report}"),
            Err(error) => {
                eprintln!("EMX recovery verification failed: {error}");
                std::process::exit(1);
            }
        }
        return;
    }
    if arguments
        .first()
        .is_some_and(|arg| arg == "--origin-database-check")
    {
        if arguments.len() != 2 {
            eprintln!("Use --origin-database-check PRIVATE_RUNTIME_SETTINGS_JSON");
            std::process::exit(2);
        }
        match origin::postgres::runtime::open(Path::new(&arguments[1])).await {
            Ok(database) => {
                database.close().await;
                println!(
                    "{}",
                    serde_json::json!({"product":origin::PRODUCT,"database_runtime_verified":true,"read_only_schema_check":true,"server_started":false})
                );
            }
            Err(error) => {
                eprintln!("Origin database runtime check failed: {error}");
                std::process::exit(1);
            }
        }
        return;
    }
    if arguments
        .first()
        .is_some_and(|arg| arg == "--origin-database-prepare")
    {
        if arguments.len() != 2 {
            eprintln!(
                "Use --origin-database-prepare PRIVATE_SETTINGS_JSON; this is explicit deployment preparation, not normal startup."
            );
            std::process::exit(2);
        }
        if let Err(error) = origin::postgres::setup::prepare(Path::new(&arguments[1])).await {
            eprintln!("EMX database preparation failed: {error}");
            std::process::exit(1);
        }
        println!(
            "{}",
            serde_json::json!({"product":origin::PRODUCT,"database_schema_prepared":true,"production_qualified":false,"server_started":false})
        );
        return;
    }
    if arguments
        .first()
        .is_some_and(|arg| arg == "--origin-storage-check")
    {
        let result = async {
            if !matches!(arguments.len(), 3 | 4) {
                return Err("Use --origin-storage-check NATIVE_URL FRAGMENT [CA_PEM]".to_owned());
            }
            let secret = std::env::var("N1_MX_ORIGIN_SECRET")
                .map_err(|_| "N1_MX_ORIGIN_SECRET must be set privately in the environment".to_owned())?;
            let ca = arguments.get(3).map(Path::new);
            let client = origin::link::Client::new(arguments[1].clone(), arguments[2].clone(), secret, ca, 1).map_err(|e| e.to_string())?;
            let inspection = client.inspect().await.map_err(|e| e.to_string())?;
            println!("{}", serde_json::json!({"product":origin::PRODUCT,"status":origin::STATUS,"inspection":inspection}));
            Ok::<(),String>(())
        }.await;
        if let Err(message) = result {
            eprintln!("EMX read-only N1 check failed: {message}");
            std::process::exit(1);
        }
        return;
    }
    if arguments
        .first()
        .is_some_and(|arg| arg == "--origin-update-rehearsal")
    {
        if arguments.len() != 2 {
            eprintln!("Use --origin-update-rehearsal PRIVATE_UPDATE_CONFIG");
            std::process::exit(2);
        }
        if let Err(error) = updates::rehearsal(Path::new(&arguments[1])).await {
            eprintln!("EMX managed update rehearsal failed: {error}");
            std::process::exit(1);
        }
        return;
    }
    if let Some(result) = updates::cli(&arguments).await {
        if let Err(error) = result {
            eprintln!("EMX updater: {error}");
            std::process::exit(1);
        }
        return;
    }
    let mut managed_identity = None;
    let managed_deployment = arguments.as_slice() == ["--origin-managed"];
    let preview = if managed_deployment || arguments.as_slice() == ["--origin-managed-preview"] {
        let runtime = updates::managed_runtime(managed_deployment).unwrap_or_else(|error| {
            eprintln!("EMX managed startup refused: {error}");
            std::process::exit(1);
        });
        managed_identity = Some(updates::runtime_identity(&runtime).unwrap_or_else(|error| {
            eprintln!("EMX managed preview refused: {error}");
            std::process::exit(1);
        }));
        let db = if managed_deployment {
            origin::postgres::runtime::open_managed(&runtime).await
        } else {
            origin::postgres::runtime::open_preview(&runtime).await
        };
        Some(db.unwrap_or_else(|error| {
            eprintln!("EMX managed startup refused: {error}");
            std::process::exit(1);
        }))
    } else if arguments.first().is_some_and(|a| a == "--origin-preview") {
        if arguments.len() != 2 {
            eprintln!("Use --origin-preview PRIVATE_RUNTIME_JSON");
            std::process::exit(2);
        }
        match origin::postgres::runtime::open_preview(Path::new(&arguments[1])).await {
            Ok(db) => Some(db),
            Err(error) => {
                eprintln!("Origin development preview refused: {error}");
                std::process::exit(1);
            }
        }
    } else {
        if let Err(message) = origin::server_gate() {
            eprintln!("{message}");
            std::process::exit(2);
        }
        if !arguments.is_empty() {
            eprintln!("Unknown MX command. Use --help; the server was not started.");
            std::process::exit(2);
        }
        None
    };

    rustls::crypto::ring::default_provider()
        .install_default()
        .unwrap_or_else(|_| {
            crate::fatal_error!(
                "failed to install 'ring' as the default TLS provider",
                "function",
                "main()"
            )
        });

    jsonwebtoken::crypto::rust_crypto::DEFAULT_PROVIDER
        .install_default()
        .expect("failed to install jsonwebtoken crypto provider");

    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| format!("{}=trace", env!("CARGO_CRATE_NAME")).into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    if !Path::new(ENV_FILE).exists() {
        match create_env_file(ENV_FILE) {
            Ok(_) => {
                tracing::info!("Created environment file '{}'.", ENV_FILE);
            }

            Err(error) => {
                crate::report_error!(
                    format!(
                        "failed to create environment file '{}': {}",
                        ENV_FILE, error
                    ),
                    "function",
                    "main()"
                );

                return;
            }
        }
    } else {
        match dotenv::from_filename(ENV_FILE) {
            Ok(_) => {
                tracing::info!("Loaded environment variables from '{}'.", ENV_FILE);
            }

            Err(error) => {
                crate::report_error!(
                    format!("failed to load environment file '{}': {}", ENV_FILE, error),
                    "function",
                    "main()"
                );

                return;
            }
        }
    }

    if !Path::new(CONFIG_FILE).exists() {
        match init_default_config(CONFIG_FILE) {
            Ok(_) => {
                tracing::info!("Created default configuration file '{}'.", CONFIG_FILE);
            }

            Err(error) => {
                crate::report_error!(
                    format!(
                        "failed to create configuration file '{}': {}",
                        CONFIG_FILE, error
                    ),
                    "function",
                    "main()"
                );

                return;
            }
        }
    } else {
        tracing::info!("Configuration file '{}' exists.", CONFIG_FILE);
    }

    if let Err(error) = server(preview, managed_identity, managed_deployment).await {
        tracing::error!(error=%format!("{error:#}"), "EMX server stopped");
        std::process::exit(1);
    }
}

async fn server(
    preview: Option<origin::postgres::Database>,
    managed_identity: Option<String>,
    managed_deployment: bool,
) -> anyhow::Result<()> {
    let development_preview = preview.is_some() && !managed_deployment;
    if managed_deployment {
        let config = updates::configuration().map_err(anyhow::Error::msg)?
            .context("managed EMX requires updater configuration")?;
        anyhow::ensure!(updates::api::managed(config),
            "managed EMX must serve its current executable and frontend from the same release slot");
    }
    if !development_preview && let Err(error) = updates::validate_startup() {
        eprintln!("MX updater configuration: {error}");
        std::process::exit(1);
    }
    let ip: IpAddr = CONFIG
        .server
        .host
        .parse()
        .context("invalid EMX bind address")?;
    let ports = Ports {
        http: CONFIG.server.http_port,
        https: CONFIG.server.https_port,
    };
    let certificate =
        RustlsConfig::from_pem_file(&CONFIG.server.cert_path, &CONFIG.server.key_path)
            .await
            .context("failed to load the EMX TLS certificate or key")?;
    // Own both listeners before we start workers or announce readiness.
    let https = bind_listener(ip, ports.https, "HTTPS")?;
    let http = tokio::net::TcpListener::from_std(bind_listener(ip, ports.http, "HTTP redirect")?)?;

    let database_settings = std::env::var_os("MX_ORIGIN_DATABASE_CONFIG")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "config/database-runtime.json".into());
    let database = match preview {
        Some(db) => db,
        None => origin::postgres::runtime::open(&database_settings)
            .await
            .unwrap_or_else(|error| {
                eprintln!("EMX database startup refused: {error}");
                std::process::exit(1);
            }),
    };
    if development_preview {
        tracing::warn!(
            "Isolated EMX development preview: unported APIs, updates and production qualification remain held"
        );
    }
    // Legacy SQLite checkpoint/outbox/Drive cleanup workers MUST NOT be started.
    // Their PostgreSQL/durable-worker ports remain required release gates.
    tracing::info!("Origin PostgreSQL schema verified; legacy workers remain disabled");
    let managed = managed_identity.is_some();
    let notifications = tokio::spawn({
        let db = database.clone();
        async move {
            updates::wait_for_activation(managed).await;
            origin::workspace::notifications::delivery_worker(db).await
        }
    });
    let storage_health = tokio::spawn({
        let db = database.clone();
        async move {
            updates::wait_for_activation(managed).await;
            origin::storage::health_worker(db).await
        }
    });
    let (cleanup_stop, mut cleanup_stopped) = tokio::sync::oneshot::channel();
    let native_cleanup = tokio::spawn({
        let db = database.clone();
        async move {
            tokio::select! {
                _ = &mut cleanup_stopped => return,
                _ = updates::wait_for_activation(managed) => {}
            }
            origin::reclamation::worker(db, cleanup_stopped).await
        }
    });
    let live_publication = tokio::spawn({
        let db = database.clone();
        async move {
            updates::wait_for_activation(managed).await;
            origin::workspace::live::publication_worker(db).await
        }
    });

    let file_index = tokio::spawn({
        let db = database.clone();
        async move {
            updates::wait_for_activation(managed).await;
            origin::postgres::file_index::worker(db).await
        }
    });

    let application = Router::new()
        .merge(api_route())
        .layer(axum::Extension(database))
        .fallback_service(serve_static_files().not_found_service(handler_404.into_service()))
        .layer(axum::middleware::from_fn(
            crate::api::hosting::handler::office_isolation,
        ))
        .layer(axum::middleware::from_fn(updates::api::maintenance_gate));

    let application = if let Some(identity) = managed_identity {
        application.layer(axum::Extension(updates::api::ManagedPreview(identity)))
    } else {
        application
    };
    let result = serve(http, https, application, ports.https, certificate).await;
    let _ = cleanup_stop.send(());
    let _ = native_cleanup.await;
    storage_health.abort();
    live_publication.abort();
    file_index.abort();
    let _ = file_index.await;
    let _ = live_publication.await;
    let _ = storage_health.await;
    notifications.abort();
    let _ = notifications.await;
    result
}

fn bind_listener(ip: IpAddr, port: u16, name: &str) -> anyhow::Result<std::net::TcpListener> {
    let address = SocketAddr::from((ip, port));
    let listener = std::net::TcpListener::bind(address)
        .with_context(|| format!("cannot bind the EMX {name} listener at {address}"))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

async fn serve(
    http: tokio::net::TcpListener,
    https: std::net::TcpListener,
    app: Router,
    https_port: u16,
    certificate: RustlsConfig,
) -> anyhow::Result<()> {
    tracing::info!(http=?http.local_addr(), https=?https.local_addr(), "EMX listening");

    let handle = axum_server::Handle::new();
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let mut server = axum_server::from_tcp_rustls(https, certificate).handle(handle.clone());
    server.http_builder().http2().enable_connect_protocol();
    let https = server.serve(app.into_make_service());
    let http = redirect_http_to_https(http, https_port, async {
        let _ = stopped.await;
    });
    tokio::pin!(http, https);

    tokio::select! {
        result = &mut https => {
            result.context("EMX HTTPS listener failed")?;
            anyhow::bail!("EMX HTTPS listener stopped unexpectedly")
        }
        result = &mut http => {
            result.context("EMX HTTP redirect listener failed")?;
            anyhow::bail!("EMX HTTP redirect listener stopped unexpectedly")
        }
        signal = shutdown_signal() => {
            signal.context("could not monitor EMX shutdown signals")?;
            tracing::info!("EMX shutdown received");
            handle.graceful_shutdown(Some(Duration::from_secs(10)));
            let _ = stop.send(());
            tokio::time::timeout(Duration::from_secs(12), async {
                tokio::try_join!(&mut https, &mut http)
            }).await.context("EMX listener shutdown timed out")??;
            Ok(())
        }
    }
}

async fn redirect_http_to_https(
    listener: tokio::net::TcpListener,
    https_port: u16,
    signal: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    fn make_https(host: &str, uri: Uri, https_port: u16) -> Result<Uri, BoxError> {
        let mut parts = uri.into_parts();

        parts.scheme = Some(axum::http::uri::Scheme::HTTPS);

        if parts.path_and_query.is_none() {
            parts.path_and_query = Some("/".parse().expect("failed to parse root URI"));
        }

        let authority: Authority = host.parse()?;

        let bare_host = match authority.port() {
            Some(port) => authority
                .as_str()
                .strip_suffix(port.as_str())
                .and_then(|value| value.strip_suffix(':'))
                .unwrap_or(authority.as_str()),

            None => authority.as_str(),
        };

        parts.authority = Some(format!("{}:{}", bare_host, https_port).parse()?);

        Ok(Uri::from_parts(parts)?)
    }

    let redirect = move |Host(host): Host, uri: Uri| async move {
        match make_https(&host, uri, https_port) {
            Ok(uri) => Ok(Redirect::permanent(&uri.to_string())),

            Err(error) => {
                crate::report_error!(
                    format!("failed to construct HTTPS redirect URI: {}", error),
                    "function",
                    "redirect_http_to_https()"
                );

                Err(StatusCode::BAD_REQUEST)
            }
        }
    };

    axum::serve(listener, redirect.into_make_service())
        .with_graceful_shutdown(signal)
        .await
}

async fn shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())?
            .recv()
            .await;
        Ok(())
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<std::io::Result<()>>();

    tokio::select! {
        result = signal::ctrl_c() => result,
        result = terminate => result,
    }
}
