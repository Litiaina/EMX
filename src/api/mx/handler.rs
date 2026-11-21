use std::{
    collections::{HashMap, HashSet},
    env,
    sync::OnceLock,
    time::{Duration, Instant},
};

use axum::{
    Json,
    body::Body,
    extract::{Path, Query},
    http::{
        HeaderValue, StatusCode,
        header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE},
    },
    response::{IntoResponse, Response},
};
use reqwest::Client;
use rusqlite::{params, params_from_iter, types::Value as SqlValue};
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use tokio::sync::{RwLock, Semaphore};
use uuid::Uuid;

use crate::{
    api::{
        api_error::SqliteError,
        mx::{
            attachment_fields::ensure_attachment_fields_schema,
            model::{CreateEntryRequest, Entry, FileAttachment, UpdateEntryRequest},
        },
    },
    config::load_config::CONFIG,
    db::connector::{SqliteDatabaseError, with_sql_connection},
    middleware::auth::Claims,
};

/*
MX/N1 attachment boundary

SQLite owns record structure, dynamic values, attachment metadata, and revisions.
N1 owns attachment bytes. Every upload targets an Administrator-defined
File Attachment field from Record Structure. The resolved namespace is:

    records/<configured base folders>/<File Attachment field>/<file-name>

If no base folders are configured, storage.rs uses the stable record UID as
the base directory. MX has no built-in business attachment category.
*/

#[allow(dead_code)]
const DEFAULT_PAGE_LIMIT: usize = 256;
#[allow(dead_code)]
const MAX_PAGE_LIMIT: usize = 256;

static N1_CLIENT: OnceLock<Client> = OnceLock::new();
static N1_UPLOAD_SLOTS: OnceLock<Semaphore> = OnceLock::new();
static N1_TOKEN_CACHE: OnceLock<RwLock<Option<CachedN1Token>>> = OnceLock::new();

#[derive(Debug)]
pub enum MxOperationError {
    Sqlite(SqliteError),
    N1(String),
    N1Write {
        status: StatusCode,
        retry_after: Option<HeaderValue>,
    },
    #[cfg(test)]
    N1Stream {
        status: StatusCode,
        retry_after: Option<HeaderValue>,
    },
    InvalidRequest(String),
}

impl From<SqliteError> for MxOperationError {
    fn from(value: SqliteError) -> Self {
        Self::Sqlite(value)
    }
}

#[derive(Debug, Deserialize, Clone, Default)]
#[allow(dead_code)]
pub struct MxListQuery {
    pub page: Option<usize>,
    pub limit: Option<usize>,

    // Universal search.
    pub q: Option<String>,

    #[serde(rename = "match")]
    pub match_mode: Option<String>,

    // Advanced filters.
    pub control_no: Option<String>,
    pub date_from: Option<String>,
    pub date_to: Option<String>,
    pub office: Option<String>,
    pub requestor: Option<String>,
    pub subject: Option<String>,
    pub routed_to_div: Option<String>,
    pub remarks: Option<String>,
    pub file_name: Option<String>,
    pub attachments: Option<String>,

    // Sorting.
    pub sort_by: Option<String>,
    pub sort_dir: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AttachmentMutationQuery {
    pub base_revision: i64,
}

#[derive(Debug, Serialize)]
#[allow(dead_code)]
pub struct MxPage {
    pub data: Vec<Entry>,
    pub page: usize,
    pub limit: usize,
    pub has_next: bool,
    pub total: usize,
    pub total_pages: usize,
}

#[derive(Debug, Serialize)]
struct N1AuthRequest<'a> {
    fragment: &'a str,
    secret: &'a str,
    read: bool,
    write: bool,
    modify: bool,
    delete: bool,
    expires_in: u64,
}

#[derive(Debug, Deserialize)]
struct N1AuthResponse {
    access_token: String,
    expires_in: u64,
}

#[derive(Debug)]
struct CachedN1Token {
    access_token: String,
    expires_at: Instant,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct StoredEntry {
    entry: Entry,
    control_year: i32,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct StorageIdentity {
    control_no: u64,
    date: String,
    office: String,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct AttachmentMove {
    attachment_uid: String,
    old_key: String,
    new_key: String,
}

/* -------------------------------------------------------------------------- */
/* API helpers                                                                */
/* -------------------------------------------------------------------------- */

fn api_json(status: StatusCode, body: JsonValue) -> Response {
    (status, Json(body)).into_response()
}

fn mx_access_denied() -> Response {
    api_json(
        StatusCode::FORBIDDEN,
        json!({
            "response": "your account does not have permission for this MX operation"
        }),
    )
}

pub(crate) fn map_mx_error(error: MxOperationError) -> Response {
    match error {
        MxOperationError::N1Write {
            status,
            retry_after,
        } => {
            let message = if status == StatusCode::TOO_MANY_REQUESTS {
                "Object storage is limiting requests. This upload is not confirmed; keep the file selected and retry shortly."
            } else {
                "Object storage is busy or temporarily unavailable. This upload is not confirmed; keep the file selected and retry shortly."
            };
            let mut response = api_json(status, json!({"response":message,"retryable":true}));
            response
                .headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
            if let Some(value) = retry_after {
                response
                    .headers_mut()
                    .insert(axum::http::header::RETRY_AFTER, value);
            }
            response
        }
        #[cfg(test)]
        MxOperationError::N1Stream {
            status,
            retry_after,
        } => {
            let message = match status {
                StatusCode::TOO_MANY_REQUESTS => {
                    "Storage is temporarily limiting requests. Retry playback shortly; your file is unchanged."
                }
                StatusCode::SERVICE_UNAVAILABLE => {
                    "Storage is temporarily unavailable. Retry playback shortly."
                }
                StatusCode::GATEWAY_TIMEOUT => {
                    "Storage took too long to respond. Retry playback or check the server connection."
                }
                StatusCode::NOT_FOUND => {
                    "The file bytes are unavailable in storage. Contact your administrator."
                }
                _ => "Storage could not stream this file. Try again.",
            };
            let mut response = api_json(status, json!({"response":message}));
            response
                .headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
            if let Some(value) = retry_after {
                response
                    .headers_mut()
                    .insert(axum::http::header::RETRY_AFTER, value);
            }
            response
        }
        MxOperationError::Sqlite(SqliteError::Conflict) => api_json(
            StatusCode::CONFLICT,
            json!({
                "response": "MX entry or attachment conflicts with an existing record."
            }),
        ),

        MxOperationError::Sqlite(SqliteError::NotFound) => api_json(
            StatusCode::NOT_FOUND,
            json!({
                "response": "MX entry or attachment was not found."
            }),
        ),

        MxOperationError::InvalidRequest(reason) => {
            api_json(StatusCode::BAD_REQUEST, json!({ "response": reason }))
        }

        MxOperationError::N1(reason) => {
            crate::report_error!(reason.clone(), "n1", "MX attachment operation");

            api_json(
                StatusCode::BAD_GATEWAY,
                json!({
                    "response":
                        "The MX database is available, but N1 could not complete the attachment operation."
                }),
            )
        }

        MxOperationError::Sqlite(_) => api_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({
                "response": "SQLite database operation failed."
            }),
        ),
    }
}

#[allow(dead_code)]
fn validate_required_fields(
    date: &str,
    office: &str,
    requestor: &str,
    subject: &str,
    routed_to_div: &str,
) -> Result<(), MxOperationError> {
    if date.trim().is_empty()
        || office.trim().is_empty()
        || requestor.trim().is_empty()
        || subject.trim().is_empty()
        || routed_to_div.trim().is_empty()
    {
        return Err(MxOperationError::InvalidRequest(
            "Date, office, requestor, subject, and routed-to division are required.".to_string(),
        ));
    }

    parse_entry_year(date)?;

    Ok(())
}

#[allow(dead_code)]
fn parse_entry_year(date: &str) -> Result<i32, MxOperationError> {
    let bytes = date.as_bytes();

    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes[0..4].iter().all(|byte| byte.is_ascii_digit())
        || !bytes[5..7].iter().all(|byte| byte.is_ascii_digit())
        || !bytes[8..10].iter().all(|byte| byte.is_ascii_digit())
    {
        return Err(MxOperationError::InvalidRequest(
            "Date must use YYYY-MM-DD format.".to_string(),
        ));
    }

    let year = date[0..4]
        .parse::<i32>()
        .map_err(|_| MxOperationError::InvalidRequest("Invalid MX entry year.".to_string()))?;

    if !(1900..=9999).contains(&year) {
        return Err(MxOperationError::InvalidRequest(
            "Invalid MX entry year.".to_string(),
        ));
    }

    Ok(year)
}

/* -------------------------------------------------------------------------- */
/* N1 configuration/auth                                                      */
/* -------------------------------------------------------------------------- */

fn n1_base_url() -> Result<String, MxOperationError> {
    let value = CONFIG.n1.base_url.trim();

    if value.is_empty() {
        return Err(MxOperationError::N1(
            "config.ini [n1].base_url is empty.".to_string(),
        ));
    }

    Ok(value.trim_end_matches('/').to_string())
}

fn n1_fragment() -> Result<String, MxOperationError> {
    let value = CONFIG.n1.fragment.trim();

    if value.is_empty() {
        return Err(MxOperationError::N1(
            "config.ini [n1].fragment is empty.".to_string(),
        ));
    }

    Ok(value.to_string())
}

fn n1_secret() -> Result<String, MxOperationError> {
    env::var("N1_MX_ORIGIN_SECRET")
        .map(|value| value.trim().to_string())
        .map_err(|_| {
            MxOperationError::N1(
                "N1_MX_ORIGIN_SECRET is missing from the MX Origin environment.".to_string(),
            )
        })
        .and_then(|value| {
            if value.is_empty() {
                Err(MxOperationError::N1(
                    "N1_MX_ORIGIN_SECRET is empty.".to_string(),
                ))
            } else {
                Ok(value)
            }
        })
}

fn n1_client() -> Result<&'static Client, MxOperationError> {
    if let Some(client) = N1_CLIENT.get() {
        return Ok(client);
    }

    let builder = Client::builder()
        .danger_accept_invalid_certs(CONFIG.n1.insecure_tls)
        .connect_timeout(Duration::from_secs(10))
        // Per-read, not a total download deadline: long range/media streams
        // may remain open as long as bytes keep arriving.
        .read_timeout(Duration::from_secs(60));
    // reqwest defaults TCP_USER_TIMEOUT to 30s on Linux. N1 can deliberately
    // stop reading a queued upload's body while waiting for disk admission.
    // A closed TCP window is backpressure, not a failed durable write. Do not
    // let the kernel discard that connection before our explicit request/read
    // deadlines; retain the OS TCP policy instead. Never blindly replay a
    // one-shot write whose outcome is uncertain.
    #[cfg(any(target_os = "android", target_os = "fuchsia", target_os = "linux"))]
    let builder = builder.tcp_user_timeout(None);
    let client = builder.build().map_err(|error| {
        MxOperationError::N1(format!("failed to build N1 HTTP client: {error}"))
    })?;

    let _ = N1_CLIENT.set(client);

    N1_CLIENT
        .get()
        .ok_or_else(|| MxOperationError::N1("failed to initialize N1 HTTP client".to_string()))
}

fn n1_token_cache() -> &'static RwLock<Option<CachedN1Token>> {
    N1_TOKEN_CACHE.get_or_init(|| RwLock::new(None))
}

pub(crate) async fn n1_access_token() -> Result<String, MxOperationError> {
    let safety_window = Duration::from_secs(30);

    {
        let guard = tokio::time::timeout(Duration::from_secs(20), n1_token_cache().read())
            .await
            .map_err(|_| MxOperationError::N1("Timed out waiting for N1 authentication".into()))?;

        if let Some(cached) = guard.as_ref()
            && cached.expires_at > Instant::now() + safety_window
        {
            return Ok(cached.access_token.clone());
        }
    }

    let mut guard = tokio::time::timeout(Duration::from_secs(20), n1_token_cache().write())
        .await
        .map_err(|_| MxOperationError::N1("Timed out waiting for N1 authentication".into()))?;

    // Another request may have refreshed the token while this request waited.
    if let Some(cached) = guard.as_ref()
        && cached.expires_at > Instant::now() + safety_window
    {
        return Ok(cached.access_token.clone());
    }

    let base_url = n1_base_url()?;
    let fragment = n1_fragment()?;
    let secret = n1_secret()?;
    if fragment == secret {
        tracing::warn!(
            "N1 fragment contains the raw secret; using its SHA-256 identifier. Configure [n1].fragment with the identifier, not the secret."
        );
    }
    let fragment = super::n1::fragment_identifier(&fragment, &secret);

    let response = n1_client()?
        .post(format!("{base_url}/noa/v1/auth/fragment"))
        .timeout(Duration::from_secs(20))
        .json(&N1AuthRequest {
            fragment: &fragment,
            secret: &secret,
            read: true,
            write: true,
            modify: true,
            delete: true,
            expires_in: 3600,
        })
        .send()
        .await
        .map_err(|error| MxOperationError::N1(format!("failed to authenticate to N1: {error}")))?;

    let status = response.status();
    let text = response.text().await.unwrap_or_default();

    if !status.is_success() {
        return Err(MxOperationError::N1(format!(
            "N1 fragment authentication failed with HTTP {status}; check [n1].fragment (SHA-256 identifier) and N1_MX_ORIGIN_SECRET"
        )));
    }

    let auth: N1AuthResponse = serde_json::from_str(&text).map_err(|error| {
        MxOperationError::N1(format!("invalid N1 authentication response: {error}"))
    })?;

    let usable_seconds = auth.expires_in.saturating_sub(30).max(1);

    *guard = Some(CachedN1Token {
        access_token: auth.access_token.clone(),
        expires_at: Instant::now() + Duration::from_secs(usable_seconds),
    });

    Ok(auth.access_token)
}

/* -------------------------------------------------------------------------- */
/* N1 namespace                                                               */
/* -------------------------------------------------------------------------- */

fn sanitize_namespace_component(value: &str, fallback: &str) -> String {
    let mut output = String::with_capacity(value.len());

    for character in value.trim().chars() {
        if character.is_ascii_alphanumeric()
            || character == '.'
            || character == '-'
            || character == '_'
        {
            output.push(character);
        } else {
            output.push('_');
        }
    }

    while output.contains("__") {
        output = output.replace("__", "_");
    }

    let output = output
        .trim_matches(|character| character == '.' || character == '_' || character == '-')
        .to_string();

    if output.is_empty() {
        fallback.to_string()
    } else {
        output
    }
}

fn sanitize_file_name(file_name: &str) -> String {
    sanitize_namespace_component(file_name, "attachment.bin")
}

#[allow(dead_code)]
fn office_folder(office: &str) -> String {
    sanitize_namespace_component(office, "UNKNOWN_OFFICE")
}

#[allow(dead_code)]
fn attachment_object_key(identity: &StorageIdentity, file_name: &str) -> String {
    format!(
        "{}/{}/{:06}__{}",
        office_folder(&identity.office),
        identity.date,
        identity.control_no,
        sanitize_file_name(file_name)
    )
}

pub(crate) fn n1_storage(token: &str) -> Result<super::n1::N1Storage<'_>, MxOperationError> {
    Ok(super::n1::N1Storage::new(
        n1_client()?,
        &n1_base_url()?,
        token,
        CONFIG.n1.multipart_part_size_mb,
    )
    .with_upload_slots(
        N1_UPLOAD_SLOTS.get_or_init(|| Semaphore::new(CONFIG.n1.max_concurrent_uploads)),
    ))
}

pub(crate) async fn n1_upload(
    object_key: &str,
    mime_type: &str,
    bytes: Vec<u8>,
    token: &str,
) -> Result<(), MxOperationError> {
    n1_storage(token)?
        .upload(object_key, mime_type, bytes)
        .await
}

pub(crate) async fn n1_soft_delete(object_key: &str) -> Result<(), MxOperationError> {
    let token = n1_access_token().await?;
    n1_storage(&token)?.soft_delete(object_key).await
}

pub(crate) async fn n1_recover(object_key: &str) -> Result<(), MxOperationError> {
    let token = n1_access_token().await?;
    n1_storage(&token)?.recover(object_key).await
}

#[allow(dead_code)]
async fn n1_rename(
    source_key: &str,
    destination_key: &str,
    token: &str,
) -> Result<(), MxOperationError> {
    n1_storage(token)?.rename(source_key, destination_key).await
}

pub(crate) async fn n1_download(
    object_key: &str,
    file_name: &str,
) -> Result<Vec<u8>, MxOperationError> {
    let token = n1_access_token().await?;
    n1_storage(&token)?.download(object_key, file_name).await
}

fn attachment_extension(file_name: &str) -> Option<String> {
    let extension = file_name
        .rsplit_once('.')
        .map(|(_, extension)| extension.trim().to_ascii_lowercase())?;

    if extension.is_empty() {
        None
    } else {
        Some(extension)
    }
}

pub(crate) fn office_preview_supported(file_name: &str) -> bool {
    matches!(
        attachment_extension(file_name).as_deref(),
        Some(
            "doc"
                | "docx"
                | "docm"
                | "rtf"
                | "odt"
                | "xls"
                | "xlsx"
                | "xlsm"
                | "ods"
                | "ppt"
                | "pptx"
                | "pptm"
                | "odp"
        )
    )
}

pub(crate) async fn generate_office_pdf_preview(
    attachment: FileAttachment,
    original_bytes: Vec<u8>,
) -> Result<Vec<u8>, String> {
    super::office_previews::generate(attachment, original_bytes).await
}
pub(crate) fn check_office_preview_size(size: u64) -> Result<(), String> {
    super::office_previews::check_size(size)
}

pub(crate) fn inline_attachment_response(
    bytes: Vec<u8>,
    content_type: &str,
    file_name: &str,
) -> Response {
    let safe_name = file_name.replace('"', "_");

    let mut response = Response::new(Body::from(bytes));

    *response.status_mut() = StatusCode::OK;

    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_str(content_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );

    if let Ok(value) = HeaderValue::from_str(&format!("inline; filename=\"{safe_name}\"")) {
        response.headers_mut().insert(CONTENT_DISPOSITION, value);
    }

    response
}

/* -------------------------------------------------------------------------- */
/* SQLite: MX record schema                                                 */
/* -------------------------------------------------------------------------- */

pub(crate) fn ensure_mx_record_schema(
    connection: &rusqlite::Connection,
) -> Result<(), rusqlite::Error> {
    if crate::db::schema::initialized(connection) {
        return Ok(());
    }
    crate::api::mx::migration::migrate_legacy_schema(connection)?;
    connection.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS mx_control_sequence (
            year        INTEGER PRIMARY KEY NOT NULL,
            last_value  INTEGER NOT NULL DEFAULT 0 CHECK(last_value >= 0)
        );

        CREATE TABLE IF NOT EXISTS mx_records (
            uid             TEXT PRIMARY KEY NOT NULL,
            control_year    INTEGER NOT NULL,
            control_no      INTEGER NOT NULL CHECK(control_no > 0),
            date            TEXT NOT NULL,
            office          TEXT NOT NULL,
            requestor       TEXT NOT NULL,
            subject         TEXT NOT NULL,
            routed_to_div   TEXT NOT NULL,
            remarks         TEXT NOT NULL,
            UNIQUE(control_year, control_no)
        );

        CREATE TABLE IF NOT EXISTS mx_attachments (
            uid                           TEXT PRIMARY KEY NOT NULL,
            entry_uid                     TEXT NOT NULL,
            file_name                     TEXT NOT NULL COLLATE NOCASE,
            mime_type                     TEXT NOT NULL,
            size                          INTEGER NOT NULL CHECK(size >= 0),
            object_key                    TEXT NOT NULL UNIQUE,
            version_id                    TEXT,
            attachment_field_uid          TEXT,
            attachment_field_label        TEXT NOT NULL DEFAULT '',
            attachment_field_storage_name TEXT NOT NULL DEFAULT '',
            created_at                    INTEGER NOT NULL DEFAULT 0,
            FOREIGN KEY (entry_uid)
                REFERENCES mx_records(uid)
                ON DELETE CASCADE,
            UNIQUE(entry_uid, attachment_field_uid, file_name)
        );

        CREATE INDEX IF NOT EXISTS idx_mx_records_date
            ON mx_records(date DESC, control_no DESC);

        CREATE INDEX IF NOT EXISTS idx_mx_records_office
            ON mx_records(office COLLATE NOCASE);

        CREATE INDEX IF NOT EXISTS idx_mx_records_requestor
            ON mx_records(requestor COLLATE NOCASE);

        CREATE INDEX IF NOT EXISTS idx_mx_attachments_entry_uid
            ON mx_attachments(entry_uid);

        CREATE INDEX IF NOT EXISTS idx_mx_attachments_file_name
            ON mx_attachments(file_name COLLATE NOCASE);

        CREATE INDEX IF NOT EXISTS idx_mx_records_office_date
            ON mx_records(office COLLATE NOCASE, date DESC, control_no DESC);

        CREATE INDEX IF NOT EXISTS idx_mx_records_route_date
            ON mx_records(routed_to_div COLLATE NOCASE, date DESC, control_no DESC);

        CREATE INDEX IF NOT EXISTS idx_mx_records_requestor_date
            ON mx_records(requestor COLLATE NOCASE, date DESC, control_no DESC);

        CREATE TABLE IF NOT EXISTS mx_revision (
            id               INTEGER PRIMARY KEY NOT NULL CHECK(id = 1),
            records_revision INTEGER NOT NULL DEFAULT 0 CHECK(records_revision >= 0)
        );

        INSERT OR IGNORE INTO mx_revision (
            id,
            records_revision
        ) VALUES (
            1,
            0
        );

        CREATE TRIGGER IF NOT EXISTS trg_mx_records_revision_insert
        AFTER INSERT ON mx_records
        BEGIN
            UPDATE mx_revision
            SET records_revision = records_revision + 1
            WHERE id = 1;
        END;

        CREATE TRIGGER IF NOT EXISTS trg_mx_records_revision_update
        AFTER UPDATE ON mx_records
        BEGIN
            UPDATE mx_revision
            SET records_revision = records_revision + 1
            WHERE id = 1;
        END;

        CREATE TRIGGER IF NOT EXISTS trg_mx_records_revision_delete
        AFTER DELETE ON mx_records
        BEGIN
            UPDATE mx_revision
            SET records_revision = records_revision + 1
            WHERE id = 1;
        END;

        CREATE TRIGGER IF NOT EXISTS trg_mx_attachments_revision_insert
        AFTER INSERT ON mx_attachments
        BEGIN
            UPDATE mx_revision
            SET records_revision = records_revision + 1
            WHERE id = 1;
        END;

        CREATE TRIGGER IF NOT EXISTS trg_mx_attachments_revision_update
        AFTER UPDATE ON mx_attachments
        BEGIN
            UPDATE mx_revision
            SET records_revision = records_revision + 1
            WHERE id = 1;
        END;

        CREATE TRIGGER IF NOT EXISTS trg_mx_attachments_revision_delete
        AFTER DELETE ON mx_attachments
        BEGIN
            UPDATE mx_revision
            SET records_revision = records_revision + 1
            WHERE id = 1;
        END;
        "#,
    )
}

/* -------------------------------------------------------------------------- */
/* Search SQL                                                                 */
/* -------------------------------------------------------------------------- */

#[allow(dead_code)]
fn normalize_match_mode(value: Option<&str>) -> &'static str {
    match value
        .unwrap_or("contains")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "exact" => "exact",
        "prefix" => "prefix",
        _ => "contains",
    }
}

#[allow(dead_code)]
fn escape_like(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

#[allow(dead_code)]
fn build_text_condition(
    column: &str,
    value: &str,
    match_mode: &str,
    sql_params: &mut Vec<SqlValue>,
) -> String {
    match match_mode {
        "exact" => {
            sql_params.push(SqlValue::Text(value.to_string()));

            format!("LOWER({column}) = LOWER(?)")
        }

        "prefix" => {
            sql_params.push(SqlValue::Text(format!("{}%", escape_like(value))));

            format!("LOWER({column}) LIKE LOWER(?) ESCAPE '\\'")
        }

        _ => {
            sql_params.push(SqlValue::Text(format!("%{}%", escape_like(value))));

            format!("LOWER({column}) LIKE LOWER(?) ESCAPE '\\'")
        }
    }
}

#[allow(dead_code)]
fn build_attachment_name_condition(
    value: &str,
    match_mode: &str,
    sql_params: &mut Vec<SqlValue>,
) -> String {
    let inner = build_text_condition("af.file_name", value, match_mode, sql_params);

    format!(
        "EXISTS (
            SELECT 1
            FROM mx_attachments af
            WHERE af.entry_uid = e.uid
              AND {inner}
        )"
    )
}

#[allow(dead_code)]
fn build_mx_where_clause(query: &MxListQuery) -> (String, Vec<SqlValue>) {
    let mut conditions: Vec<String> = Vec::new();
    let mut sql_params: Vec<SqlValue> = Vec::new();

    let match_mode = normalize_match_mode(query.match_mode.as_deref());

    if let Some(value) = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let mut universal: Vec<String> = Vec::new();

        for column in [
            "CAST(e.control_no AS TEXT)",
            "CAST(e.control_year AS TEXT)",
            "e.date",
            "e.office",
            "e.requestor",
            "e.subject",
            "e.routed_to_div",
            "e.remarks",
        ] {
            universal.push(build_text_condition(
                column,
                value,
                match_mode,
                &mut sql_params,
            ));
        }

        universal.push(build_attachment_name_condition(
            value,
            match_mode,
            &mut sql_params,
        ));

        conditions.push(format!("({})", universal.join(" OR ")));
    }

    if let Some(value) = query
        .control_no
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        conditions.push(build_text_condition(
            "CAST(e.control_no AS TEXT)",
            value,
            match_mode,
            &mut sql_params,
        ));
    }

    if let Some(value) = query
        .office
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        conditions.push(build_text_condition(
            "e.office",
            value,
            match_mode,
            &mut sql_params,
        ));
    }

    if let Some(value) = query
        .requestor
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        conditions.push(build_text_condition(
            "e.requestor",
            value,
            match_mode,
            &mut sql_params,
        ));
    }

    if let Some(value) = query
        .subject
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        conditions.push(build_text_condition(
            "e.subject",
            value,
            match_mode,
            &mut sql_params,
        ));
    }

    if let Some(value) = query
        .routed_to_div
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        conditions.push(build_text_condition(
            "e.routed_to_div",
            value,
            match_mode,
            &mut sql_params,
        ));
    }

    if let Some(value) = query
        .remarks
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        conditions.push(build_text_condition(
            "e.remarks",
            value,
            match_mode,
            &mut sql_params,
        ));
    }

    if let Some(value) = query
        .file_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        conditions.push(build_attachment_name_condition(
            value,
            match_mode,
            &mut sql_params,
        ));
    }

    if let Some(value) = query
        .date_from
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        sql_params.push(SqlValue::Text(value.to_string()));
        conditions.push("e.date >= ?".to_string());
    }

    if let Some(value) = query
        .date_to
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        sql_params.push(SqlValue::Text(value.to_string()));
        conditions.push("e.date <= ?".to_string());
    }

    match query
        .attachments
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "with" => {
            conditions.push(
                "EXISTS (
                    SELECT 1
                    FROM mx_attachments af
                    WHERE af.entry_uid = e.uid
                )"
                .to_string(),
            );
        }

        "without" => {
            conditions.push(
                "NOT EXISTS (
                    SELECT 1
                    FROM mx_attachments af
                    WHERE af.entry_uid = e.uid
                )"
                .to_string(),
            );
        }

        _ => {}
    }

    if conditions.is_empty() {
        ("".to_string(), sql_params)
    } else {
        (format!("WHERE {}", conditions.join(" AND ")), sql_params)
    }
}

#[allow(dead_code)]
fn build_order_clause(query: &MxListQuery) -> String {
    let direction = match query
        .sort_dir
        .as_deref()
        .unwrap_or("desc")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "asc" => "ASC",
        _ => "DESC",
    };

    match query
        .sort_by
        .as_deref()
        .unwrap_or("date")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "control_no" => format!("ORDER BY e.control_year {direction}, e.control_no {direction}"),

        "office" => format!("ORDER BY e.office {direction}, e.date DESC, e.control_no DESC"),

        "requestor" => format!("ORDER BY e.requestor {direction}, e.date DESC, e.control_no DESC"),

        "subject" => format!("ORDER BY e.subject {direction}, e.date DESC, e.control_no DESC"),

        "routed_to_div" => {
            format!("ORDER BY e.routed_to_div {direction}, e.date DESC, e.control_no DESC")
        }

        _ => format!("ORDER BY e.date {direction}, e.control_no {direction}"),
    }
}

/* -------------------------------------------------------------------------- */
/* SQLite: create/update/list                                                 */
/* -------------------------------------------------------------------------- */

#[allow(dead_code)]
pub async fn execute_create_mx_record(
    request: CreateEntryRequest,
    year: i32,
    content_type: &str,
    function_name: &str,
) -> Result<Entry, SqliteError> {
    let uid = Uuid::new_v4().to_string();

    let content_type = content_type.to_string();
    let function_name = function_name.to_string();

    let database_result =
        tokio::task::spawn_blocking(move || -> Result<Entry, SqliteDatabaseError> {
            with_sql_connection(|connection| {
                ensure_mx_record_schema(connection)?;
                /*
                The sequence increment and the new MX row live in the same
                SQLite transaction.

                SQLite serializes writers. With WAL + busy_timeout this is a
                very short write section, so concurrent creates cannot receive
                the same number.

                If the entry insert fails, the transaction rolls back the
                sequence increment too.
                */
                let transaction = connection.unchecked_transaction()?;

                transaction.execute(
                    r#"
                        INSERT OR IGNORE INTO mx_control_sequence (
                            year,
                            last_value
                        ) VALUES (?1, 0)
                        "#,
                    params![year],
                )?;

                transaction.execute(
                    r#"
                        UPDATE mx_control_sequence
                        SET last_value = last_value + 1
                        WHERE year = ?1
                        "#,
                    params![year],
                )?;

                let control_no: i64 = transaction.query_row(
                    r#"
                        SELECT last_value
                        FROM mx_control_sequence
                        WHERE year = ?1
                        "#,
                    params![year],
                    |row| row.get(0),
                )?;

                transaction.execute(
                    r#"
                        INSERT INTO mx_records (
                            uid,
                            control_year,
                            control_no,
                            date,
                            office,
                            requestor,
                            subject,
                            routed_to_div,
                            remarks
                        ) VALUES (
                            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9
                        )
                        "#,
                    params![
                        &uid,
                        year,
                        control_no,
                        &request.date,
                        &request.office,
                        &request.requestor,
                        &request.subject,
                        &request.routed_to_div,
                        &request.remarks,
                    ],
                )?;

                transaction.commit()?;

                Ok(Entry {
                    uid,
                    control_no: control_no.max(0) as u64,
                    date: request.date,
                    office: request.office,
                    requestor: request.requestor,
                    subject: request.subject,
                    routed_to_div: request.routed_to_div,
                    attached_files: Vec::new(),
                    remarks: request.remarks,
                })
            })
        })
        .await;

    match database_result {
        Ok(Ok(entry)) => Ok(entry),

        Ok(Err(SqliteDatabaseError::Sqlite(rusqlite::Error::SqliteFailure(error, _))))
            if error.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            Err(SqliteError::Conflict)
        }

        Ok(Err(error)) => {
            crate::report_error!(format!("{error}"), &content_type, &function_name);

            Err(SqliteError::SqliteDatabaseError)
        }

        Err(error) => {
            crate::report_error!(format!("{error}"), &content_type, &function_name);

            Err(SqliteError::JoinError)
        }
    }
}

#[allow(dead_code)]
async fn execute_update_mx_record_db(
    uid: String,
    request: UpdateEntryRequest,
    attachment_moves: Vec<AttachmentMove>,
) -> Result<(), SqliteError> {
    let database_result =
        tokio::task::spawn_blocking(move || -> Result<(), SqliteDatabaseError> {
            with_sql_connection(|connection| {
                ensure_mx_record_schema(connection)?;
                let transaction = connection.unchecked_transaction()?;

                let affected = transaction.execute(
                    r#"
                        UPDATE mx_records
                        SET
                            date = ?2,
                            office = ?3,
                            requestor = ?4,
                            subject = ?5,
                            routed_to_div = ?6,
                            remarks = ?7
                        WHERE uid = ?1
                        "#,
                    params![
                        &uid,
                        &request.date,
                        &request.office,
                        &request.requestor,
                        &request.subject,
                        &request.routed_to_div,
                        &request.remarks,
                    ],
                )?;

                if affected == 0 {
                    return Err(rusqlite::Error::QueryReturnedNoRows);
                }

                for moved in attachment_moves {
                    transaction.execute(
                        r#"
                            UPDATE mx_attachments
                            SET object_key = ?2
                            WHERE uid = ?1
                            "#,
                        params![moved.attachment_uid, moved.new_key,],
                    )?;
                }

                transaction.commit()?;

                Ok(())
            })
        })
        .await;

    match database_result {
        Ok(Ok(())) => Ok(()),

        Ok(Err(SqliteDatabaseError::Sqlite(rusqlite::Error::QueryReturnedNoRows))) => {
            Err(SqliteError::NotFound)
        }

        Ok(Err(SqliteDatabaseError::Sqlite(rusqlite::Error::SqliteFailure(error, _))))
            if error.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            Err(SqliteError::Conflict)
        }

        Ok(Err(_)) => Err(SqliteError::SqliteDatabaseError),
        Err(_) => Err(SqliteError::JoinError),
    }
}

#[allow(dead_code)]
pub async fn execute_list_mx_records(
    query: MxListQuery,
    content_type: &str,
    function_name: &str,
) -> Result<MxPage, SqliteError> {
    let page = query.page.unwrap_or(1).max(1);
    let limit = query
        .limit
        .unwrap_or(DEFAULT_PAGE_LIMIT)
        .clamp(1, MAX_PAGE_LIMIT);

    let offset = page.saturating_sub(1).saturating_mul(limit);

    let content_type = content_type.to_string();
    let function_name = function_name.to_string();

    let database_result =
        tokio::task::spawn_blocking(move || -> Result<MxPage, SqliteDatabaseError> {
            with_sql_connection(|connection| {
                ensure_mx_record_schema(connection)?;
                ensure_attachment_fields_schema(connection)?;
                let (where_clause, base_params) = build_mx_where_clause(&query);

                let count_sql = format!(
                    r#"
                        SELECT COUNT(*)
                        FROM mx_records e
                        {where_clause}
                        "#
                );

                let total: i64 = connection.query_row(
                    &count_sql,
                    params_from_iter(base_params.iter()),
                    |row| row.get(0),
                )?;

                let order_clause = build_order_clause(&query);

                let data_sql = format!(
                    r#"
                        SELECT
                            e.uid,
                            e.control_no,
                            e.date,
                            e.office,
                            e.requestor,
                            e.subject,
                            e.routed_to_div,
                            e.remarks
                        FROM mx_records e
                        {where_clause}
                        {order_clause}
                        LIMIT ? OFFSET ?
                        "#
                );

                let mut data_params = base_params.clone();
                data_params.push(SqlValue::Integer(limit as i64));
                data_params.push(SqlValue::Integer(offset as i64));

                let mut statement = connection.prepare(&data_sql)?;

                let mut entries = statement
                    .query_map(params_from_iter(data_params.iter()), |row| {
                        let control_no: i64 = row.get(1)?;

                        Ok(Entry {
                            uid: row.get(0)?,
                            control_no: control_no.max(0) as u64,
                            date: row.get(2)?,
                            office: row.get(3)?,
                            requestor: row.get(4)?,
                            subject: row.get(5)?,
                            routed_to_div: row.get(6)?,
                            attached_files: Vec::new(),
                            remarks: row.get(7)?,
                        })
                    })?
                    .collect::<Result<Vec<_>, rusqlite::Error>>()?;

                /*
                Fetch all attachments for the current 256-row page in one
                SQL query instead of one query per MX entry.
                */
                if !entries.is_empty() {
                    let placeholders = std::iter::repeat_n("?", entries.len())
                        .collect::<Vec<_>>()
                        .join(",");

                    let attachment_sql = format!(
                        r#"
                            SELECT
                                entry_uid,
                                uid,
                                file_name,
                                mime_type,
                                size,
                                object_key,
                                version_id,
                                attachment_field_uid,
                                attachment_field_label,
                                attachment_field_storage_name
                            FROM mx_attachments
                            WHERE entry_uid IN ({placeholders})
                            ORDER BY entry_uid, rowid ASC
                            "#
                    );

                    let attachment_params = entries
                        .iter()
                        .map(|entry| SqlValue::Text(entry.uid.clone()))
                        .collect::<Vec<_>>();

                    let mut attachment_statement = connection.prepare(&attachment_sql)?;

                    let attachment_rows = attachment_statement.query_map(
                        params_from_iter(attachment_params.iter()),
                        |row| {
                            let size: i64 = row.get(4)?;

                            Ok((
                                row.get::<_, String>(0)?,
                                FileAttachment {
                                    uid: row.get(1)?,
                                    file_name: row.get(2)?,
                                    mime_type: row.get(3)?,
                                    size: size.max(0) as u64,
                                    object_key: row.get(5)?,
                                    version_id: row.get(6)?,
                                    attachment_field_uid: row.get(7)?,
                                    attachment_field_label: row.get(8)?,
                                    attachment_field_storage_name: row.get(9)?,
                                },
                            ))
                        },
                    )?;

                    let mut attachment_map: HashMap<String, Vec<FileAttachment>> = HashMap::new();

                    for row in attachment_rows {
                        let (entry_uid, attachment) = row?;

                        attachment_map
                            .entry(entry_uid)
                            .or_default()
                            .push(attachment);
                    }

                    for entry in &mut entries {
                        entry.attached_files =
                            attachment_map.remove(&entry.uid).unwrap_or_default();
                    }
                }

                let total = total.max(0) as usize;

                let total_pages = if total == 0 { 1 } else { total.div_ceil(limit) };

                let has_next = page < total_pages;

                Ok(MxPage {
                    data: entries,
                    page,
                    limit,
                    has_next,
                    total,
                    total_pages,
                })
            })
        })
        .await;

    match database_result {
        Ok(Ok(result)) => Ok(result),

        Ok(Err(error)) => {
            crate::report_error!(format!("{error}"), &content_type, &function_name);

            Err(SqliteError::SqliteDatabaseError)
        }

        Err(error) => {
            crate::report_error!(format!("{error}"), &content_type, &function_name);

            Err(SqliteError::JoinError)
        }
    }
}

/* -------------------------------------------------------------------------- */
/* SQLite: entry/attachment lookups                                           */
/* -------------------------------------------------------------------------- */

#[allow(dead_code)]
async fn execute_get_stored_entry(entry_uid: String) -> Result<StoredEntry, SqliteError> {
    let database_result =
        tokio::task::spawn_blocking(move || -> Result<StoredEntry, SqliteDatabaseError> {
            with_sql_connection(|connection| {
                ensure_mx_record_schema(connection)?;
                ensure_attachment_fields_schema(connection)?;
                let (
                    uid,
                    control_year,
                    control_no,
                    date,
                    office,
                    requestor,
                    subject,
                    routed_to_div,
                    remarks,
                ): (
                    String,
                    i32,
                    i64,
                    String,
                    String,
                    String,
                    String,
                    String,
                    String,
                ) = connection.query_row(
                    r#"
                        SELECT
                            uid,
                            control_year,
                            control_no,
                            date,
                            office,
                            requestor,
                            subject,
                            routed_to_div,
                            remarks
                        FROM mx_records
                        WHERE uid = ?1
                        "#,
                    params![entry_uid],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                            row.get(6)?,
                            row.get(7)?,
                            row.get(8)?,
                        ))
                    },
                )?;

                let mut statement = connection.prepare(
                    r#"
                            SELECT
                                uid,
                                file_name,
                                mime_type,
                                size,
                                object_key,
                                version_id,
                                attachment_field_uid,
                                attachment_field_label,
                                attachment_field_storage_name
                            FROM mx_attachments
                            WHERE entry_uid = ?1
                            ORDER BY rowid ASC
                            "#,
                )?;

                let attached_files = statement
                    .query_map(params![uid], |row| {
                        let size: i64 = row.get(3)?;

                        Ok(FileAttachment {
                            uid: row.get(0)?,
                            file_name: row.get(1)?,
                            mime_type: row.get(2)?,
                            size: size.max(0) as u64,
                            object_key: row.get(4)?,
                            version_id: row.get(5)?,
                            attachment_field_uid: row.get(6)?,
                            attachment_field_label: row.get(7)?,
                            attachment_field_storage_name: row.get(8)?,
                        })
                    })?
                    .collect::<Result<Vec<_>, rusqlite::Error>>()?;

                Ok(StoredEntry {
                    control_year,
                    entry: Entry {
                        uid,
                        control_no: control_no.max(0) as u64,
                        date,
                        office,
                        requestor,
                        subject,
                        routed_to_div,
                        attached_files,
                        remarks,
                    },
                })
            })
        })
        .await;

    match database_result {
        Ok(Ok(entry)) => Ok(entry),

        Ok(Err(SqliteDatabaseError::Sqlite(rusqlite::Error::QueryReturnedNoRows))) => {
            Err(SqliteError::NotFound)
        }

        Ok(Err(_)) => Err(SqliteError::SqliteDatabaseError),
        Err(_) => Err(SqliteError::JoinError),
    }
}

/* -------------------------------------------------------------------------- */
/* Attachment operations                                                      */
/* -------------------------------------------------------------------------- */

/* -------------------------------------------------------------------------- */
/* Update entry + keep N1 console hierarchy synchronized                      */
/* -------------------------------------------------------------------------- */

#[allow(dead_code)]
async fn execute_update_entry_with_n1_moves(
    entry_uid: String,
    request: UpdateEntryRequest,
) -> Result<Entry, MxOperationError> {
    validate_required_fields(
        &request.date,
        &request.office,
        &request.requestor,
        &request.subject,
        &request.routed_to_div,
    )?;

    let new_year = parse_entry_year(&request.date)?;

    let existing = execute_get_stored_entry(entry_uid.clone()).await?;

    /*
    The control number belongs to the year in which it was assigned.

    Changing 2026 -> 2027 would require assigning a brand-new 2027 control
    number and would make an "edit" behave like a new record. We reject that
    operation instead of silently renumbering an existing MX record.
    */
    if new_year != existing.control_year {
        return Err(MxOperationError::InvalidRequest(format!(
            "The entry year cannot be changed from {} to {} after control number {} has been assigned. Create a new MX entry instead.",
            existing.control_year, new_year, existing.entry.control_no
        )));
    }

    let storage_changed =
        request.date != existing.entry.date || request.office != existing.entry.office;

    let mut moves: Vec<AttachmentMove> = Vec::new();

    if storage_changed && !existing.entry.attached_files.is_empty() {
        let token = n1_access_token().await?;

        let new_identity = StorageIdentity {
            control_no: existing.entry.control_no,
            date: request.date.clone(),
            office: request.office.clone(),
        };

        let mut unique_destinations: HashSet<String> = HashSet::new();

        for attachment in &existing.entry.attached_files {
            let new_key = attachment_object_key(&new_identity, &attachment.file_name);

            if !unique_destinations.insert(new_key.clone()) {
                return Err(MxOperationError::InvalidRequest(
                    "Two attachment names resolve to the same N1 destination path.".to_string(),
                ));
            }

            moves.push(AttachmentMove {
                attachment_uid: attachment.uid.clone(),
                old_key: attachment.object_key.clone(),
                new_key,
            });
        }

        let mut moved_count = 0usize;

        for moved in &moves {
            if moved.old_key == moved.new_key {
                moved_count += 1;
                continue;
            }

            if let Err(error) = n1_rename(&moved.old_key, &moved.new_key, &token).await {
                for rollback in moves[..moved_count].iter().rev() {
                    if rollback.old_key != rollback.new_key {
                        let _ = n1_rename(&rollback.new_key, &rollback.old_key, &token).await;
                    }
                }

                return Err(error);
            }

            moved_count += 1;
        }
    }

    if let Err(error) =
        execute_update_mx_record_db(entry_uid.clone(), request.clone(), moves.clone()).await
    {
        if !moves.is_empty()
            && let Ok(token) = n1_access_token().await
        {
            for moved in moves.iter().rev() {
                if moved.old_key != moved.new_key {
                    let _ = n1_rename(&moved.new_key, &moved.old_key, &token).await;
                }
            }
        }

        return Err(MxOperationError::Sqlite(error));
    }

    let mut result = existing.entry;

    result.date = request.date;
    result.office = request.office;
    result.requestor = request.requestor;
    result.subject = request.subject;
    result.routed_to_div = request.routed_to_div;
    result.remarks = request.remarks;

    if !moves.is_empty() {
        let move_map = moves
            .into_iter()
            .map(|moved| (moved.attachment_uid, moved.new_key))
            .collect::<HashMap<_, _>>();

        for attachment in &mut result.attached_files {
            if let Some(new_key) = move_map.get(&attachment.uid) {
                attachment.object_key = new_key.clone();
            }
        }
    }

    Ok(result)
}

/* -------------------------------------------------------------------------- */
/* Axum handlers                                                              */
/* -------------------------------------------------------------------------- */

#[allow(dead_code)]
pub async fn create_mx_record(claims: Claims, Json(request): Json<CreateEntryRequest>) -> Response {
    if !claims.can_write_records() {
        return mx_access_denied();
    }

    if let Err(error) = validate_required_fields(
        &request.date,
        &request.office,
        &request.requestor,
        &request.subject,
        &request.routed_to_div,
    ) {
        return map_mx_error(error);
    }

    let year = match parse_entry_year(&request.date) {
        Ok(year) => year,
        Err(error) => {
            return map_mx_error(error);
        }
    };

    match execute_create_mx_record(request, year, "api", "create_mx_record()").await {
        Ok(entry) => api_json(StatusCode::CREATED, json!(entry)),

        Err(error) => map_mx_error(MxOperationError::Sqlite(error)),
    }
}

#[allow(dead_code)]
pub async fn update_mx_record(
    claims: Claims,
    Path(uid): Path<String>,
    Json(request): Json<UpdateEntryRequest>,
) -> Response {
    if !claims.can_write_records() {
        return mx_access_denied();
    }

    match execute_update_entry_with_n1_moves(uid, request).await {
        Ok(entry) => api_json(StatusCode::OK, json!(entry)),

        Err(error) => map_mx_error(error),
    }
}

#[allow(dead_code)]
pub async fn list_mx_records(claims: Claims, Query(query): Query<MxListQuery>) -> Response {
    if !claims.can_read_records() {
        return mx_access_denied();
    }

    match execute_list_mx_records(query, "api", "list_mx_records()").await {
        Ok(result) => api_json(StatusCode::OK, json!(result)),

        Err(error) => map_mx_error(MxOperationError::Sqlite(error)),
    }
}
