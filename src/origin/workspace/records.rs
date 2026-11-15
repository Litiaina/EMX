use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    api::{
        live::publish_live_event,
        modules::DEFAULT_MODULE_UID,
        mx::records::{DynamicListQuery, DynamicPatchRequest, DynamicRecordRequest},
    },
    middleware::auth::Claims,
    origin::postgres::{Database, records::SaveRecord},
};
use axum::{
    Json,
    extract::{Path, Query},
    http::StatusCode,
    response::Response,
};
use serde_json::json;
async fn saved(
    db: Database,
    claims: Claims,
    module: String,
    outcome: crate::origin::postgres::Result<SaveRecord>,
    base: Option<i64>,
) -> Response {
    match outcome {
        Ok(SaveRecord::Saved {
            uid,
            created,
            changed,
        }) => match db.workspace_record(&claims, &module, &uid).await {
            Ok(record) => {
                if changed {
                    publish_live_event(
                        if created {
                            "record.created"
                        } else {
                            "record.updated"
                        },
                        Some(&claims.uid),
                        json!({"record_uid":uid,"module_uid":module}),
                    );
                }
                reply(
                    if created {
                        StatusCode::CREATED
                    } else {
                        StatusCode::OK
                    },
                    record,
                )
            }
            Err(error) => failure(error),
        },
        Ok(SaveRecord::Conflict {
            uid,
            conflicts,
            revision,
        }) => reply(
            StatusCode::CONFLICT,
            json!({"error":"field_conflict","response":"One or more of the submitted fields changed after you opened this record.","record_uid":uid,"base_revision":base,"current_record_revision":revision,"conflicts":conflicts}),
        ),
        Err(error) => failure(error),
    }
}
pub async fn create_module_record(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
    Json(request): Json<DynamicRecordRequest>,
) -> Response {
    let outcome = db.create_workspace_record(&claims, &module, request).await;
    saved(db, claims, module, outcome, None).await
}
pub async fn create_mx_record(
    db: WorkspaceDatabase,
    claims: Claims,
    request: Json<DynamicRecordRequest>,
) -> Response {
    create_module_record(db, claims, Path(DEFAULT_MODULE_UID.into()), request).await
}
pub async fn get_module_record(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, String)>,
) -> Response {
    match db.workspace_record(&claims, &module, &uid).await {
        Ok(value) => reply(StatusCode::OK, value),
        Err(error) => failure(error),
    }
}
pub async fn get_mx_record(
    db: WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    get_module_record(db, claims, Path((DEFAULT_MODULE_UID.into(), uid))).await
}
pub async fn patch_module_record(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, String)>,
    Json(request): Json<DynamicPatchRequest>,
) -> Response {
    let base = Some(request.base_revision);
    let outcome = db
        .patch_workspace_record(&claims, &module, &uid, request)
        .await;
    saved(db, claims, module, outcome, base).await
}
pub async fn patch_mx_record(
    db: WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    request: Json<DynamicPatchRequest>,
) -> Response {
    patch_module_record(db, claims, Path((DEFAULT_MODULE_UID.into(), uid)), request).await
}
pub async fn update_module_record(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, String)>,
    Json(request): Json<DynamicRecordRequest>,
) -> Response {
    let outcome = db
        .replace_workspace_record(&claims, &module, &uid, request)
        .await;
    saved(db, claims, module, outcome, None).await
}
pub async fn update_mx_record(
    db: WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    request: Json<DynamicRecordRequest>,
) -> Response {
    update_module_record(db, claims, Path((DEFAULT_MODULE_UID.into(), uid)), request).await
}
pub async fn list_module_records(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(module): Path<String>,
    Query(options): Query<DynamicListQuery>,
) -> Response {
    match db.workspace_records(&claims, &module, options).await {
        Ok(value) => reply(StatusCode::OK, value),
        Err(error) => failure(error),
    }
}
pub async fn list_mx_records(
    db: WorkspaceDatabase,
    claims: Claims,
    options: Query<DynamicListQuery>,
) -> Response {
    list_module_records(db, claims, Path(DEFAULT_MODULE_UID.into()), options).await
}
pub async fn list_module_versions(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid)): Path<(String, String)>,
) -> Response {
    match db.workspace_record_versions(&claims, &module, &uid).await {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failure(e),
    }
}
pub async fn list_default_versions(
    db: WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    list_module_versions(db, claims, Path((DEFAULT_MODULE_UID.into(), uid))).await
}
pub async fn get_module_version(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((module, uid, version)): Path<(String, String, String)>,
) -> Response {
    match db
        .workspace_record_version(&claims, &module, &uid, &version)
        .await
    {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failure(e),
    }
}
pub async fn get_default_version(
    db: WorkspaceDatabase,
    claims: Claims,
    Path((uid, version)): Path<(String, String)>,
) -> Response {
    get_module_version(db, claims, Path((DEFAULT_MODULE_UID.into(), uid, version))).await
}
