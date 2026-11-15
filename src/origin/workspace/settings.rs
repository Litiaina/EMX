use super::WorkspaceDatabase;
use crate::api::upload_limits::{SaveLimits, effective};
use crate::config::load_config::CONFIG;
use crate::{
    api::{
        deployment::{DeploymentConfig, SaveDeploymentConfigRequest, normalize_config},
        live::{publish_live_event, publish_user_event},
        preferences::SavePreferencesRequest,
    },
    middleware::auth::Claims,
    origin::postgres::Error,
};
use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
fn limits_snapshot(revision: i64, config: DeploymentConfig) -> Value {
    let (record, chat) = effective(
        &config.uploads,
        CONFIG.n1.attachment_max_size_mb,
        CONFIG.n1.collaboration_file_max_size_mb,
    );
    json!({"revision":revision,"settings":config.uploads,"defaults":{"record_max_size_mb":CONFIG.n1.attachment_max_size_mb,"collaboration_max_size_mb":CONFIG.n1.collaboration_file_max_size_mb},"record_max_size_bytes":record,"collaboration_max_size_bytes":chat})
}
pub async fn get_upload_limits(
    WorkspaceDatabase(db): WorkspaceDatabase,
    _claims: Claims,
) -> Response {
    match db.deployment_settings().await {
        Ok((revision, config, _)) => (
            [(axum::http::header::CACHE_CONTROL, "no-store")],
            Json(limits_snapshot(revision, config)),
        )
            .into_response(),
        Err(error) => failure(error),
    }
}
pub async fn save_upload_limits(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    payload: Result<Json<SaveLimits>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if !claims.can_manage_accounts() {
        return reply(
            StatusCode::FORBIDDEN,
            json!({"response":"Only an administrator can change upload limits."}),
        );
    }
    let request = match payload {
        Ok(Json(request)) => request,
        Err(_) => {
            return reply(
                StatusCode::BAD_REQUEST,
                json!({"response":"Enter positive whole MiB values, 0 for No file-size limit, or null for Server default, together with the loaded settings revision."}),
            );
        }
    };
    match db
        .save_upload_policy(&claims, request.revision, request.settings)
        .await
    {
        Ok(Some((revision, config, _))) => {
            publish_live_event(
                "deployment.updated",
                Some(&claims.uid),
                json!({"revision":revision}),
            );
            reply(StatusCode::OK, limits_snapshot(revision, config))
        }
        Ok(None) => reply(
            StatusCode::CONFLICT,
            json!({"response":"Deployment settings changed in another session. Refresh the current limits, review your entries and save again. Nothing was overwritten."}),
        ),
        Err(error) => failure(error),
    }
}
fn reply(code: StatusCode, value: Value) -> Response {
    (code, Json(value)).into_response()
}
fn failure(error: Error) -> Response {
    match error {
        Error::Configuration(message) => {
            reply(StatusCode::BAD_REQUEST, json!({"response":message}))
        }
        Error::Conflict("account authority changed") => reply(
            StatusCode::UNAUTHORIZED,
            json!({"response":"invalid or expired token"}),
        ),
        _ => reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"response":"settings operation failed"}),
        ),
    }
}
pub async fn get_deployment_config(WorkspaceDatabase(db): WorkspaceDatabase) -> Response {
    match db.deployment_settings().await {
        Ok((revision, config, updated_at)) => reply(
            StatusCode::OK,
            json!({"revision":revision,"config":config,"updated_at":updated_at}),
        ),
        Err(error) => failure(error),
    }
}
pub async fn save_deployment_config(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<SaveDeploymentConfigRequest>,
) -> Response {
    if !claims.can_manage_accounts() {
        return reply(
            StatusCode::FORBIDDEN,
            json!({"response":"administrator access is required"}),
        );
    }
    let config = match serde_json::from_value::<DeploymentConfig>(request.config) {
        Ok(config) => normalize_config(config),
        Err(_) => {
            return reply(
                StatusCode::BAD_REQUEST,
                json!({"response":"invalid deployment configuration"}),
            );
        }
    };
    match db.save_deployment_settings(&claims, config).await {
        Ok((revision, config, _)) => {
            publish_live_event(
                "deployment.updated",
                Some(&claims.uid),
                json!({"revision":revision}),
            );
            reply(
                StatusCode::OK,
                json!({"response":"deployment configuration saved","revision":revision,"config":config}),
            )
        }
        Err(error) => failure(error),
    }
}
pub async fn get_preferences(WorkspaceDatabase(db): WorkspaceDatabase, claims: Claims) -> Response {
    match db.account_preferences(&claims).await {
        Ok((revision, preferences, updated_at)) => reply(
            StatusCode::OK,
            json!({"revision":revision,"preferences":preferences,"updated_at":updated_at}),
        ),
        Err(error) => failure(error),
    }
}
pub async fn save_preferences(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<SavePreferencesRequest>,
) -> Response {
    match db
        .save_account_preferences(&claims, &request.preferences, request.revision)
        .await
    {
        Ok(Some((revision, updated_at))) => {
            publish_user_event(
                &claims.uid,
                "preferences.updated",
                Some(&claims.uid),
                json!({"revision":revision}),
            );
            reply(
                StatusCode::OK,
                json!({"response":"preferences saved","revision":revision,"preferences":request.preferences,"updated_at":updated_at}),
            )
        }
        Ok(None) => reply(
            StatusCode::CONFLICT,
            json!({"response":"Your preferences changed in another window. Reload the latest settings before saving; your changes have not been applied."}),
        ),
        Err(error) => failure(error),
    }
}
