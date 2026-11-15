use super::WorkspaceDatabase;
use crate::{
    api::{
        live::{publish_live_event, publish_user_event},
        modules::{CreateModuleRequest, SaveAccountModuleGrantsRequest, UpdateModuleRequest},
    },
    middleware::auth::Claims,
    origin::postgres::{Error, modules::SaveGrants},
};
use axum::{
    Json,
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
fn reply(status: StatusCode, value: Value) -> Response {
    (status, Json(value)).into_response()
}
fn administrator(claims: &Claims) -> Option<Response> {
    (!claims.can_manage_accounts()).then(|| {
        reply(
            StatusCode::FORBIDDEN,
            json!({"response":"administrator access is required"}),
        )
    })
}
fn failure(error: Error) -> Response {
    match error {
        Error::Validation(message) => reply(StatusCode::BAD_REQUEST, json!({"response":message})),
        Error::NotFound => reply(
            StatusCode::NOT_FOUND,
            json!({"response":"module was not found"}),
        ),
        Error::Configuration(message) => {
            reply(StatusCode::BAD_REQUEST, json!({"response":message}))
        }
        Error::Conflict("account authority changed") => reply(
            StatusCode::UNAUTHORIZED,
            json!({"response":"invalid or expired token"}),
        ),
        _ => reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"response":"module operation failed"}),
        ),
    }
}
pub async fn update_module(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Json(request): Json<UpdateModuleRequest>,
) -> Response {
    if let Some(response) = administrator(&claims) {
        return response;
    }
    match db.update_workspace_module(&claims, &uid, request).await {
        Ok(module) => {
            publish_live_event(
                "module.updated",
                Some(&claims.uid),
                json!({"module_uid":uid}),
            );
            reply(StatusCode::OK, json!({"module":module}))
        }
        Err(e) => failure(e),
    }
}
pub async fn list_modules(WorkspaceDatabase(db): WorkspaceDatabase, claims: Claims) -> Response {
    match db.workspace_modules(&claims).await {
        Ok(modules) => reply(StatusCode::OK, json!({"modules":modules})),
        Err(error) => failure(error),
    }
}
pub async fn create_module(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<CreateModuleRequest>,
) -> Response {
    if let Some(response) = administrator(&claims) {
        return response;
    }
    match db.create_workspace_module(&claims, request).await {
        Ok(module) => {
            publish_live_event(
                "module.created",
                Some(&claims.uid),
                json!({"module_uid":module.uid}),
            );
            reply(StatusCode::CREATED, json!({"module":module}))
        }
        Err(error) => failure(error),
    }
}
pub async fn get_account_module_grants(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(user): Path<String>,
) -> Response {
    if let Some(response) = administrator(&claims) {
        return response;
    }
    match db.workspace_grants(&claims, &user).await {
        Ok(Some(view)) => reply(
            StatusCode::OK,
            json!({"account_name":view.name,"access_level":view.access_level,"revision":view.revision,"modules":view.modules}),
        ),
        Ok(None) => reply(
            StatusCode::NOT_FOUND,
            json!({"response":"account was not found"}),
        ),
        Err(error) => failure(error),
    }
}
pub async fn save_account_module_grants(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(user): Path<String>,
    Json(request): Json<SaveAccountModuleGrantsRequest>,
) -> Response {
    if let Some(response) = administrator(&claims) {
        return response;
    }
    match db.save_workspace_grants(&claims, &user, request).await {
        Ok(SaveGrants::Saved(revision)) => {
            publish_user_event(
                &user,
                "module.access.changed",
                Some(&claims.uid),
                json!({"user_uid":user,"revision":revision}),
            );
            reply(
                StatusCode::OK,
                json!({"response":"module access saved","revision":revision}),
            )
        }
        Ok(SaveGrants::RevisionConflict(revision)) => reply(
            StatusCode::CONFLICT,
            json!({"response":"Module access changed in another administrator session. Reload and review before saving.","revision":revision}),
        ),
        Ok(SaveGrants::Missing) => reply(
            StatusCode::NOT_FOUND,
            json!({"response":"account was not found"}),
        ),
        Ok(SaveGrants::Administrator) => reply(
            StatusCode::BAD_REQUEST,
            json!({"response":"administrators always have access to every active module"}),
        ),
        Err(error) => failure(error),
    }
}
