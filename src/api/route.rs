use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderName, Method, StatusCode};
use axum::response::{Html, IntoResponse};
use axum::routing::{any, delete, get, patch, post, put};
use tower_http::cors::{Any, CorsLayer};

use crate::api::admin::handler::execute_query;
use crate::origin::workspace::accounts::{
    admin_reset_user_password, admin_reset_user_security, begin_totp_enrollment,
    cancel_totp_enrollment, change_password, confirm_totp_enrollment, create_super_user,
    create_user, delete_super_user, delete_user, disable_totp, get_user, modify_super_user,
    modify_user, regenerate_recovery_codes, update_profile,
};
use crate::origin::workspace::assets::{
    delete_profile_photo, get_profile_photo, upload_profile_photo,
};

use crate::origin::workspace::files::{
    delete_mx_attachment, download_mx_attachment, issue_mx_attachment_preview_ticket,
    preview_mx_attachment, rename_mx_attachment, stream_mx_attachment, upload_mx_attachment_field,
};
use crate::origin::workspace::lifecycle::{
    delete_default_record, delete_module_record, get_trashed_record, list_trash,
    restore_default_record_version, restore_module_record_version, restore_trashed_record,
};
use crate::origin::workspace::records::{
    create_module_record, create_mx_record, get_module_record, get_mx_record, list_module_records,
    list_mx_records, patch_module_record, patch_mx_record, update_module_record, update_mx_record,
};
use crate::origin::workspace::records::{
    get_default_version as get_default_record_version,
    get_module_version as get_module_record_version,
    list_default_versions as list_default_record_versions,
    list_module_versions as list_module_record_versions,
};
use crate::origin::workspace::schema::{
    create_module_schema_field, create_schema_field, get_admin_record_schema, get_archive_check,
    get_module_record_schema, get_record_schema, update_module_schema_order, update_schema_field,
    update_schema_order, update_system_schema_field,
};

use crate::origin::workspace::storage_layout::{
    get_module_storage_layout, get_storage_layout, update_module_storage_layout,
    update_storage_layout,
};

use crate::api::backup::{create_backup, download_backup, list_backups, verify_backup};
use crate::api::modules::delete_module;
use crate::origin::workspace::assets::{
    delete_notification_sound, get_notification_sound, get_notification_sound_info,
    upload_notification_sound,
};
use crate::origin::workspace::assets::{get_deployment_logo, upload_deployment_logo};
use crate::origin::workspace::audit::{audit_request, get_audit_log};
use crate::origin::workspace::calls::{
    get_call_state, issue_seminar_token, join_call, leave_call, list_active_calls,
    relay_call_signal, update_call_participant,
};
use crate::origin::workspace::conversation_files::{
    download_message_file, issue_message_file_preview_ticket, preview_message_file,
    stream_message_file, upload_message_file,
};
use crate::origin::workspace::conversations::{
    add_channel_member, create_channel, create_direct_channel, delete_message, edit_message,
    list_channel_files, list_channel_members, list_channels, list_collaboration_people,
    list_messages, mark_channel_read, pin_message, remove_channel_member, search_channel,
    send_message, toggle_message_reaction, unpin_message, update_channel,
};
use crate::origin::workspace::dashboard::{
    export_report_csv, get_action_rate_report, get_dashboard_config, get_records_revision,
    get_user_performance_report, save_dashboard_config,
};
use crate::origin::workspace::live::{get_presence, issue_live_ticket, live_socket};
use crate::origin::workspace::modules::{
    create_module, get_account_module_grants, list_modules, save_account_module_grants,
    update_module,
};
use crate::origin::workspace::notifications::{
    list_notifications, mark_all_notifications_read, mark_notification_read,
};
use crate::origin::workspace::search::global_search;
use crate::origin::workspace::settings::{
    get_deployment_config, get_preferences, save_deployment_config, save_preferences,
};

use crate::middleware::auth::{
    auth, authorize, bootstrap_status, refresh_access_token, session_info, signup_auth,
};

pub fn api_route() -> Router {
    Router::new()
        .merge(bootstrap_routes())
        .merge(public_routes())
        .merge(admin_routes())
        .merge(user_routes())
        .merge(mx_routes())
        .merge(crate::origin::workspace::relationships::routes())
        .merge(crate::origin::workspace::imports::routes())
        .merge(crate::origin::workspace::workflows::routes())
        .merge(crate::origin::workspace::record_activity::routes())
        .merge(crate::origin::workspace::books::routes())
        .merge(crate::origin::workspace::file_browser::routes())
        .merge(crate::origin::workspace::file_browser::public_routes())
        .merge(crate::api::workspace_views::routes())
        .merge(crate::origin::workspace::configuration::routes())
        .merge(crate::api::drive::routes())
        .merge(crate::api::drive::public_routes())
        .layer(axum::middleware::from_fn(audit_request))
        .layer(cors_layer())
        .layer(axum::middleware::from_fn(
            crate::origin::workspace::port_gate,
        ))
}

fn public_routes() -> Router {
    Router::new()
        .route("/ping", get(ping))
        .route(
            "/mx/v1/system/update-health",
            get(crate::updates::api::health),
        )
        .route("/mx/v1/auth/bootstrap/status", get(bootstrap_status))
        .route("/mx/v1/auth/authenticate", post(authorize))
        .route("/mx/v1/auth/refresh", post(refresh_access_token))
        .route("/mx/v1/deployment/config", get(get_deployment_config))
        .route("/mx/v1/deployment/logo", get(get_deployment_logo))
        .route(
            "/mx/v1/collaboration/media/{ticket}",
            get(stream_message_file),
        )
        .route("/mx/v1/records/media/{ticket}", get(stream_mx_attachment))
        .route("/mx/v1/live", any(live_socket))
        .route(
            "/mx/v1/seminar/rtc",
            any(crate::origin::workspace::seminar::signal),
        )
        .route(
            "/mx/v1/seminar/rtc/validate",
            get(crate::origin::workspace::seminar::validate),
        )
        .route(
            "/mx/v1/seminar/rtc/v1",
            any(crate::origin::workspace::seminar::signal),
        )
        .route(
            "/mx/v1/seminar/rtc/v1/validate",
            get(crate::origin::workspace::seminar::validate),
        )
}

fn bootstrap_routes() -> Router {
    Router::new()
        .route("/mx/v1/auth/create", post(create_super_user))
        .layer(axum::middleware::from_fn(signup_auth))
}

fn admin_routes() -> Router {
    Router::new()
        .route(
            "/mx/v1/admin/upload-limits",
            put(crate::origin::workspace::settings::save_upload_limits),
        )
        .route("/mx/v1/admin/updates", get(crate::updates::api::status))
        .route(
            "/mx/v1/admin/updates/policy",
            put(crate::updates::api::save_policy),
        )
        .route(
            "/mx/v1/admin/updates/{action}",
            post(crate::updates::api::action),
        )
        .route(
            "/mx/v1/admin/updates/package",
            post(crate::updates::api::upload).layer(DefaultBodyLimit::disable()),
        )
        .route("/mx/v1/admin/audit", get(get_audit_log))
        .route("/mx/v1/admin/trash", get(list_trash))
        .route("/mx/v1/admin/trash/{uid}", get(get_trashed_record))
        .route(
            "/mx/v1/admin/trash/{uid}/restore",
            post(restore_trashed_record),
        )
        .route("/mx/v1/admin/modules", post(create_module))
        .route(
            "/mx/v1/admin/modules/{uid}",
            put(update_module).delete(delete_module),
        )
        .route("/mx/v1/admin/schema", get(get_admin_record_schema))
        .route("/mx/v1/admin/schema/fields", post(create_schema_field))
        .route(
            "/mx/v1/admin/modules/{module_uid}/fields",
            post(create_module_schema_field),
        )
        .route("/mx/v1/admin/schema/order", put(update_schema_order))
        .route(
            "/mx/v1/admin/modules/{module_uid}/schema/order",
            put(update_module_schema_order),
        )
        .route("/mx/v1/admin/schema/fields/{uid}", put(update_schema_field))
        .route(
            "/mx/v1/admin/schema/fields/{uid}/archive-check",
            get(get_archive_check),
        )
        .route(
            "/mx/v1/admin/schema/system/{key}",
            put(update_system_schema_field),
        )
        .route("/mx/v1/admin/dashboard-config", put(save_dashboard_config))
        .route(
            "/mx/v1/admin/deployment-config",
            put(save_deployment_config),
        )
        .route(
            "/mx/v1/admin/deployment-logo",
            post(upload_deployment_logo).layer(DefaultBodyLimit::max(6 * 1024 * 1024)),
        )
        .route(
            "/mx/v1/admin/storage-layout",
            get(get_storage_layout).put(update_storage_layout),
        )
        .route(
            "/mx/v1/admin/modules/{module_uid}/storage-layout",
            get(get_module_storage_layout).put(update_module_storage_layout),
        )
        .route(
            "/mx/v1/admin/backups",
            get(list_backups).post(create_backup),
        )
        .route("/mx/v1/admin/backups/{uid}/verify", post(verify_backup))
        .route("/mx/v1/admin/backups/{uid}/download", get(download_backup))
        .route("/mx/v1/auth/get", post(get_user))
        .route("/mx/v1/auth/modify", patch(modify_super_user))
        .route("/mx/v1/auth/delete", delete(delete_super_user))
        .route(
            "/mx/v1/admin/accounts/{uid}/password-reset",
            post(admin_reset_user_password),
        )
        .route(
            "/mx/v1/admin/accounts/{uid}/security-reset",
            post(admin_reset_user_security),
        )
        .route(
            "/mx/v1/admin/accounts/{uid}/modules",
            get(get_account_module_grants).put(save_account_module_grants),
        )
        .route("/mx/v1/db/query", post(execute_query))
        .layer(axum::middleware::from_fn(auth))
}

fn user_routes() -> Router {
    Router::new()
        .route(
            "/mx/v1/uploads/limits",
            get(crate::origin::workspace::settings::get_upload_limits),
        )
        .route("/mx/v1/auth/session", get(session_info))
        .route("/mx/v1/modules", get(list_modules))
        .route("/mx/v1/notifications", get(list_notifications))
        .route(
            "/mx/v1/notifications/read-all",
            post(mark_all_notifications_read),
        )
        .route(
            "/mx/v1/notifications/{uid}/read",
            post(mark_notification_read),
        )
        .route(
            "/mx/v1/collaboration/channels",
            get(list_channels).post(create_channel),
        )
        .route("/mx/v1/collaboration/channels/{uid}", put(update_channel))
        .route(
            "/mx/v1/collaboration/people",
            get(list_collaboration_people),
        )
        .route("/mx/v1/collaboration/direct", post(create_direct_channel))
        .route(
            "/mx/v1/collaboration/channels/{uid}/messages",
            get(list_messages).post(send_message),
        )
        .route(
            "/mx/v1/collaboration/channels/{uid}/read",
            post(mark_channel_read),
        )
        .route(
            "/mx/v1/collaboration/channels/{uid}/members",
            get(list_channel_members).post(add_channel_member),
        )
        .route(
            "/mx/v1/collaboration/channels/{uid}/members/{user_uid}",
            delete(remove_channel_member),
        )
        .route(
            "/mx/v1/collaboration/channels/{uid}/search",
            get(search_channel),
        )
        .route(
            "/mx/v1/collaboration/channels/{uid}/files",
            get(list_channel_files),
        )
        .route("/mx/v1/collaboration/calls", get(list_active_calls))
        .route(
            "/mx/v1/collaboration/channels/{uid}/call",
            get(get_call_state)
                .post(join_call)
                .patch(update_call_participant)
                .delete(leave_call),
        )
        .route(
            "/mx/v1/collaboration/channels/{uid}/call/signal",
            post(relay_call_signal).layer(DefaultBodyLimit::max(128 * 1024)),
        )
        .route(
            "/mx/v1/collaboration/channels/{uid}/call/seminar-token",
            post(issue_seminar_token),
        )
        .route(
            "/mx/v1/collaboration/messages/{uid}",
            put(edit_message).delete(delete_message),
        )
        .route(
            "/mx/v1/collaboration/messages/{uid}/reactions",
            post(toggle_message_reaction),
        )
        .route(
            "/mx/v1/collaboration/messages/{uid}/pin",
            put(pin_message).delete(unpin_message),
        )
        .route(
            "/mx/v1/collaboration/messages/{uid}/files",
            post(upload_message_file)
                .layer(DefaultBodyLimit::disable())
                .layer(axum::middleware::from_fn(
                    crate::api::upload_limits::chat_body,
                )),
        )
        .route(
            "/mx/v1/collaboration/files/{uid}/download",
            get(download_message_file),
        )
        .route(
            "/mx/v1/collaboration/files/{uid}/preview",
            get(preview_message_file),
        )
        .route(
            "/mx/v1/collaboration/files/{uid}/preview-ticket",
            post(issue_message_file_preview_ticket),
        )
        .route("/mx/v1/account/profile", patch(update_profile))
        .route(
            "/mx/v1/account/profile-photo",
            post(upload_profile_photo)
                .delete(delete_profile_photo)
                .layer(DefaultBodyLimit::max(6 * 1024 * 1024)),
        )
        .route("/mx/v1/account/profile-photo/{uid}", get(get_profile_photo))
        .route(
            "/mx/v1/account/preferences",
            get(get_preferences).put(save_preferences),
        )
        .route(
            "/mx/v1/account/notification-sound",
            get(get_notification_sound)
                .post(upload_notification_sound)
                .delete(delete_notification_sound)
                .layer(DefaultBodyLimit::max(6 * 1024 * 1024)),
        )
        .route(
            "/mx/v1/account/notification-sound/info",
            get(get_notification_sound_info),
        )
        .route("/mx/v1/account/password", post(change_password))
        .route(
            "/mx/v1/account/totp/enroll",
            post(begin_totp_enrollment).delete(cancel_totp_enrollment),
        )
        .route("/mx/v1/account/totp/confirm", post(confirm_totp_enrollment))
        .route("/mx/v1/account/totp", delete(disable_totp))
        .route(
            "/mx/v1/account/recovery-codes/regenerate",
            post(regenerate_recovery_codes),
        )
        .route("/mx/v1/user/create", post(create_user))
        .route("/mx/v1/user/modify", patch(modify_user))
        .route("/mx/v1/user/delete", delete(delete_user))
        .layer(axum::middleware::from_fn(auth))
}

fn mx_routes() -> Router {
    Router::new()
        .route("/mx/v1/schema", get(get_record_schema))
        .route(
            "/mx/v1/modules/{module_uid}/schema",
            get(get_module_record_schema),
        )
        .route("/mx/v1/dashboard/config", get(get_dashboard_config))
        .route("/mx/v1/reports/action-rate", get(get_action_rate_report))
        .route(
            "/mx/v1/reports/user-performance",
            get(get_user_performance_report),
        )
        .route("/mx/v1/reports/export.csv", get(export_report_csv))
        .route("/mx/v1/status/revision", get(get_records_revision))
        .route("/mx/v1/search", get(global_search))
        .route("/mx/v1/live/ticket", post(issue_live_ticket))
        .route("/mx/v1/presence", get(get_presence))
        .route(
            "/mx/v1/records",
            get(list_mx_records).post(create_mx_record),
        )
        .route(
            "/mx/v1/modules/{module_uid}/records",
            get(list_module_records).post(create_module_record),
        )
        .route(
            "/mx/v1/records/{uid}",
            get(get_mx_record)
                .patch(patch_mx_record)
                .put(update_mx_record)
                .delete(delete_default_record),
        )
        .route(
            "/mx/v1/records/{uid}/versions",
            get(list_default_record_versions),
        )
        .route(
            "/mx/v1/records/{uid}/versions/{version_uid}",
            get(get_default_record_version).post(restore_default_record_version),
        )
        .route(
            "/mx/v1/modules/{module_uid}/records/{uid}",
            get(get_module_record)
                .patch(patch_module_record)
                .put(update_module_record)
                .delete(delete_module_record),
        )
        .route(
            "/mx/v1/modules/{module_uid}/records/{uid}/versions",
            get(list_module_record_versions),
        )
        .route(
            "/mx/v1/modules/{module_uid}/records/{uid}/versions/{version_uid}",
            get(get_module_record_version).post(restore_module_record_version),
        )
        .route(
            "/mx/v1/records/{uid}/attachments/fields/{field_uid}",
            post(upload_mx_attachment_field)
                .layer(DefaultBodyLimit::disable())
                .layer(axum::middleware::from_fn(
                    crate::api::upload_limits::record_body,
                )),
        )
        .route(
            "/mx/v1/records/{record_uid}/attachments/{attachment_uid}",
            delete(delete_mx_attachment).patch(rename_mx_attachment),
        )
        .route(
            "/mx/v1/records/{record_uid}/attachments/{attachment_uid}/preview",
            get(preview_mx_attachment),
        )
        .route(
            "/mx/v1/records/{record_uid}/attachments/{attachment_uid}/preview-ticket",
            post(issue_mx_attachment_preview_ticket),
        )
        .route(
            "/mx/v1/records/{record_uid}/attachments/{attachment_uid}/download",
            get(download_mx_attachment),
        )
        .layer(axum::middleware::from_fn(auth))
}

fn cors_layer() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(Any)
        .allow_headers([
            HeaderName::from_static("authorization"),
            HeaderName::from_static("content-type"),
            HeaderName::from_static("if-none-match"),
        ])
        .expose_headers([
            HeaderName::from_static("etag"),
            HeaderName::from_static("content-disposition"),
        ])
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PATCH,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
}

async fn ping() -> &'static str {
    "pong"
}

pub async fn handler_404() -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        Html(
            r#"
            <!doctype html>
            <html>
            <head>
                <meta charset="utf-8">
                <title>404</title>
                <style>
                    body {
                        margin: 0;
                        min-height: 100vh;
                        display: grid;
                        place-items: center;
                        background: #000;
                        color: #fff;
                        font-family: Arial, Helvetica, sans-serif;
                    }

                    .card {
                        padding: 40px;
                        background: #212121;
                        border-radius: 12px;
                        text-align: center;
                    }

                    h1 {
                        margin: 0;
                        font-size: 72px;
                        color: #ad2121;
                    }

                    p {
                        color: #ccc;
                    }
                </style>
            </head>

            <body>
                <div class="card">
                    <h1>404</h1>
                    <p>Page not found</p>
                </div>
            </body>
            </html>
            "#,
        ),
    )
}
