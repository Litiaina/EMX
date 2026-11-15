use super::WorkspaceDatabase;
use crate::{
    api::{
        live::publish_live_event,
        modules::DEFAULT_MODULE_UID,
        mx::schema::{CreateFieldRequest, UpdateSchemaOrderRequest},
    },
    middleware::auth::Claims,
    origin::postgres::{Error, schema::CreateField},
};
use axum::{
    Json,
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
pub(super) fn reply(status: StatusCode, value: Value) -> Response {
    (status, Json(value)).into_response()
}
pub(super) fn failure(error: Error) -> Response {
    match error {
        Error::Duplicate(message) => reply(StatusCode::CONFLICT, json!({"response":message})),
        Error::Validation(message) => reply(StatusCode::BAD_REQUEST, json!({"response":message})),
        Error::Configuration(message) => {
            reply(StatusCode::BAD_REQUEST, json!({"response":message}))
        }
        Error::NotFound => reply(
            StatusCode::NOT_FOUND,
            json!({"response":"module or field was not found"}),
        ),
        Error::Forbidden => reply(
            StatusCode::FORBIDDEN,
            json!({"response":"your account does not have permission for this MX operation"}),
        ),
        Error::Conflict("account authority changed") => reply(
            StatusCode::UNAUTHORIZED,
            json!({"response":"invalid or expired token"}),
        ),
        Error::Conflict(message) => reply(StatusCode::CONFLICT, json!({"response":message})),
        _ => reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"response":"record structure operation failed; no SQLite fallback was used"}),
        ),
    }
}
async fn get(
    db: crate::origin::postgres::Database,
    claims: Claims,
    module: String,
    archived: bool,
) -> Response {
    match db.workspace_schema(&claims, &module, archived).await {
        Ok(schema) => {
            let mut value = json!(schema);
            value["viewer_access_level"] = json!(claims.access_level);
            reply(StatusCode::OK, value)
        }
        Err(error) => failure(error),
    }
}
pub async fn get_record_schema(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
) -> Response {
    get(db, claims, DEFAULT_MODULE_UID.into(), false).await
}
pub async fn get_admin_record_schema(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
) -> Response {
    if !claims.can_manage_accounts() {
        return failure(Error::Forbidden);
    }
    get(db, claims, DEFAULT_MODULE_UID.into(), true).await
}
pub async fn get_module_record_schema(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
) -> Response {
    let archived = claims.can_manage_accounts();
    get(db, claims, module, archived).await
}
pub async fn create_schema_field(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<CreateFieldRequest>,
) -> Response {
    let module = request
        .module_uid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_MODULE_UID)
        .to_owned();
    create(db, claims, module, request).await
}
pub async fn create_module_schema_field(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
    Json(request): Json<CreateFieldRequest>,
) -> Response {
    create(db, claims, module, request).await
}
async fn create(
    db: crate::origin::postgres::Database,
    claims: Claims,
    module: String,
    request: CreateFieldRequest,
) -> Response {
    if !claims.can_manage_accounts() {
        return failure(Error::Forbidden);
    }
    match db.create_workspace_field(&claims, &module, request).await {
        Ok(CreateField::Created(field)) => {
            publish_live_event(
                "schema.updated",
                Some(&claims.uid),
                json!({"reason":"field.created","field_uid":field.uid,"module_uid":module}),
            );
            reply(StatusCode::CREATED, json!(field))
        }
        Ok(CreateField::KeyConflict {
            field,
            module_name,
            module_uid,
            suggested_key,
        }) => {
            let state = if field.active { "active" } else { "archived" };
            reply(
                StatusCode::CONFLICT,
                json!({"error":"field_key_conflict","response":format!("Cannot create this field: key '{}' is already used by the {state} field '{}' ({}) in '{}'. Archiving keeps its key and historical data. Use a different key for the new datatype, or review the existing field.",field.key,field.label,field.field_type,module_name),
                "field_key_conflict":{"field":{"uid":field.uid,"key":field.key,"label":field.label,"field_type":field.field_type,"active":field.active,"module_uid":module_uid,"module_name":module_name},"suggested_key":suggested_key}}),
            )
        }
        Err(error) => failure(error),
    }
}
pub async fn update_schema_order(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<UpdateSchemaOrderRequest>,
) -> Response {
    order(db, claims, DEFAULT_MODULE_UID.into(), request, true).await
}
pub async fn update_module_schema_order(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
    Json(request): Json<UpdateSchemaOrderRequest>,
) -> Response {
    order(db, claims, module, request, false).await
}
async fn order(
    db: crate::origin::postgres::Database,
    claims: Claims,
    module: String,
    request: UpdateSchemaOrderRequest,
    system: bool,
) -> Response {
    if !claims.can_manage_accounts() {
        return failure(Error::Forbidden);
    }
    match db
        .order_workspace_fields(&claims, &module, request, system)
        .await
    {
        Ok(revision) => {
            publish_live_event(
                "schema.updated",
                Some(&claims.uid),
                json!({"reason":"field_order.updated","revision":revision,"module_uid":module}),
            );
            reply(
                StatusCode::OK,
                json!({"response":"field order updated","revision":revision}),
            )
        }
        Err(error) => failure(error),
    }
}
