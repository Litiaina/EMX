use axum::handler::HandlerWithoutStateExt;
use axum::http::uri::Authority;
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Redirect};
use axum::{BoxError, Router};

use axum_extra::extract::Host;
use axum_server::tls_rustls::RustlsConfig;
use chrono::Local;

use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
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
            "Litiaina MX Origin {} — development, unreleased\n\nUsage:\n  litiaina-mx-origin --version | -V\n  litiaina-mx-origin --origin-status\n  litiaina-mx-origin --origin-storage-check NATIVE_URL FRAGMENT [CA_PEM]\n  litiaina-mx-origin --help | -h\n\nThe read-only storage check reads N1_MX_ORIGIN_SECRET from the environment.\nNormal server startup, update activation and package signing are held until\ndirect LINK workspace integration and release qualification are complete.\nSee docs/origin-status.md and docs/origin-qualification.md.",
            env!("CARGO_PKG_VERSION")
        );
        println!(
            "\nExplicit deployment preparation only:\n  litiaina-mx-origin --origin-database-prepare PRIVATE_SETTINGS_JSON\n  litiaina-mx-origin --origin-database-check PRIVATE_RUNTIME_SETTINGS_JSON\n\nThe check verifies the installed schema without migrations or server startup.\nThe offline preparation tool is deploy/origin_setup.py; production service activation remains held."
        );
        println!(
            "\nExplicit native registry preparation:\n  litiaina-mx-origin --origin-storage-configure PRIVATE_RUNTIME_JSON PRIVATE_STORAGE_JSON\n\nSee docs/origin-storage-configuration.md. Enrollment does not activate a node or start the server."
        );
        println!(
            "\nExplicit isolated development preview:\n  litiaina-mx-origin --origin-preview PRIVATE_RUNTIME_JSON\n\nRequires a prepared local origin_preview_<UUID hex> database and unprivileged runtime role. Unported APIs and ordinary production startup remain held."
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
            eprintln!("MX Origin database preparation failed: {error}");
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
            eprintln!("MX Origin read-only N1 check failed: {message}");
            std::process::exit(1);
        }
        return;
    }
    let preview = if arguments.first().is_some_and(|a| a == "--origin-preview") {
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
        if let Some(result) = updates::cli(arguments.clone()).await {
            if let Err(error) = result {
                eprintln!("MX updater: {error}");
                std::process::exit(1);
            }
            return;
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

    server(preview).await;
}

async fn server(preview: Option<origin::postgres::Database>) {
    let development_preview = preview.is_some();
    if !development_preview && let Err(error) = updates::validate_startup() {
        eprintln!("MX updater configuration: {error}");
        std::process::exit(1);
    }
    let host = &CONFIG.server.host;

    let ip = host.parse::<IpAddr>().unwrap_or_else(|error| {
        crate::fatal_error!(
            format!("invalid host IP address '{}': {}", host, error),
            "function",
            "server()"
        )
    });

    let database_settings = std::env::var_os("MX_ORIGIN_DATABASE_CONFIG")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "config/database-runtime.json".into());
    let database = match preview {
        Some(db) => db,
        None => origin::postgres::runtime::open(&database_settings)
            .await
            .unwrap_or_else(|error| {
                eprintln!("MX Origin database startup refused: {error}");
                std::process::exit(1);
            }),
    };
    if development_preview {
        tracing::warn!(
            "Isolated MX Origin development preview: unported APIs, updates and production qualification remain held"
        );
    }
    // Legacy SQLite checkpoint/outbox/Drive cleanup workers MUST NOT be started.
    // Their PostgreSQL/durable-worker ports remain required release gates.
    tracing::info!("Origin PostgreSQL schema verified; legacy workers remain disabled");
    let notifications = tokio::spawn(origin::workspace::notifications::delivery_worker(
        database.clone(),
    ));
    let storage_health = tokio::spawn(origin::storage::health_worker(database.clone()));
    let (cleanup_stop, cleanup_stopped) = tokio::sync::oneshot::channel();
    let native_cleanup = tokio::spawn(origin::reclamation::worker(
        database.clone(),
        cleanup_stopped,
    ));
    let live_publication = tokio::spawn(origin::workspace::live::publication_worker(
        database.clone(),
    ));

    let current_time = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    tracing::info!("╔════════════════════════════════════╗");
    tracing::info!("║        L I T I A I N A  M X        ║");
    tracing::info!("╚════════════════════════════════════╝");
    tracing::info!("{} - Status: ONLINE", current_time);
    tracing::info!("Press CTRL+C to terminate");
    tracing::info!("══════════════ ACTIVE CONNECTIONS ══════════════");

    let ports = Ports {
        http: CONFIG.server.http_port,
        https: CONFIG.server.https_port,
    };

    let certificate =
        RustlsConfig::from_pem_file(&CONFIG.server.cert_path, &CONFIG.server.key_path)
            .await
            .unwrap_or_else(|error| {
                crate::fatal_error!(
                    format!(
                        "failed to load TLS certificate '{}' or key '{}': {}",
                        CONFIG.server.cert_path, CONFIG.server.key_path, error
                    ),
                    "function",
                    "server()"
                )
            });

    let api_socket = SocketAddr::from((ip, ports.https));

    let application = Router::new()
        .merge(api_route())
        .route(
            "/mx/v1/system/update-health",
            axum::routing::get(move |db: origin::workspace::WorkspaceDatabase| async move {
                if development_preview {
                    (StatusCode::SERVICE_UNAVAILABLE,axum::Json(serde_json::json!({"response":"Updates are unavailable in this isolated Origin development preview.","production_qualified":false}))).into_response()
                } else {updates::api::health(db).await}
            }),
        )
        .layer(axum::Extension(database))
        .fallback_service(serve_static_files().not_found_service(handler_404.into_service()))
        .layer(axum::middleware::from_fn(
            crate::api::hosting::handler::office_isolation,
        ))
        .layer(axum::middleware::from_fn(updates::api::maintenance_gate));

    let api_task = tokio::spawn(serve(
        ip,
        api_socket,
        application,
        Arc::new("api".to_string()),
        ports,
        certificate,
    ));

    if let Err(error) = api_task.await {
        crate::report_error!(
            format!("API server task failed: {}", error),
            "function",
            "server()"
        );
    }
    let _ = cleanup_stop.send(());
    let _ = native_cleanup.await;
    storage_health.abort();
    live_publication.abort();
    let _ = live_publication.await;
    let _ = storage_health.await;
    notifications.abort();
    let _ = notifications.await;
}

async fn serve(
    ip: IpAddr,
    socket: SocketAddr,
    app: Router,
    name: Arc<String>,
    ports: Ports,
    certificate: RustlsConfig,
) {
    tracing::info!("{} on port => {} type: https", name, socket);

    let handle = axum_server::Handle::new();

    let redirect_server_name = Arc::clone(&name);

    let shutdown_future = shutdown_signal(Arc::clone(&redirect_server_name), handle.clone());

    tokio::spawn(redirect_http_to_https(
        ip,
        redirect_server_name,
        ports,
        shutdown_future,
    ));

    let mut server = axum_server::bind_rustls(socket, certificate).handle(handle);

    server.http_builder().http2().enable_connect_protocol();

    if let Err(error) = server.serve(app.into_make_service()).await {
        crate::report_error!(
            format!("HTTPS server failed: {}", error),
            "function",
            "serve()"
        );
    }
}

async fn redirect_http_to_https<F>(ip: IpAddr, name: Arc<String>, ports: Ports, signal: F)
where
    F: Future<Output = ()> + Send + 'static,
{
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

    let http_port = ports.http;
    let https_port = ports.https;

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

    let address = SocketAddr::from((ip, http_port));

    let listener = tokio::net::TcpListener::bind(address)
        .await
        .unwrap_or_else(|error| {
            crate::fatal_error!(
                format!(
                    "failed to bind HTTP redirect listener to '{}': {}",
                    address, error
                ),
                "function",
                "redirect_http_to_https()"
            )
        });

    tracing::info!("{} on port => {} type: http", name, address);

    if let Err(error) = axum::serve(listener, redirect.into_make_service())
        .with_graceful_shutdown(signal)
        .await
    {
        crate::report_error!(
            format!("HTTP redirect server failed: {}", error),
            "function",
            "redirect_http_to_https()"
        );
    }
}

async fn shutdown_signal(name: Arc<String>, handle: axum_server::Handle) {
    let ctrl_c = async {
        signal::ctrl_c().await.unwrap_or_else(|error| {
            crate::fatal_error!(
                format!("failed to install Ctrl+C signal handler: {}", error),
                "function",
                "shutdown_signal()"
            )
        });
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .unwrap_or_else(|error| {
                crate::fatal_error!(
                    format!("failed to install termination signal handler: {}", error),
                    "function",
                    "shutdown_signal()"
                )
            })
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    tracing::info!("{} => shutdown received", name);

    handle.graceful_shutdown(Some(Duration::from_secs(10)));
}
