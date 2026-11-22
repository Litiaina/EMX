use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    api::reports::{ExportQuery, ReportQuery, SaveDashboardConfigRequest, UserPerformanceQuery},
    middleware::auth::Claims,
    origin::postgres::{Error, Result, dashboard::ReportCsv},
};
use axum::{
    Json,
    extract::Query,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

fn response(result: Result<Value>) -> Response {
    match result {
        Ok(value) => reply(StatusCode::OK, value),
        Err(e) => failure(e),
    }
}
pub async fn get_dashboard_config(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
) -> Response {
    response(db.dashboard_config(&claims).await)
}
pub async fn save_dashboard_config(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<SaveDashboardConfigRequest>,
) -> Response {
    response(db.save_dashboard(&claims, request.config).await)
}
pub async fn get_records_revision(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
) -> Response {
    response(db.dashboard_revision(&claims).await)
}
pub async fn get_action_rate_report(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Query(q): Query<ReportQuery>,
) -> Response {
    response(
        db.dashboard_measure(&claims, &q)
            .await
            .map(|rows| json!({"rows":rows})),
    )
}
pub async fn get_user_performance_report(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Query(q): Query<UserPerformanceQuery>,
) -> Response {
    response(
        db.dashboard_performance(&claims, &q)
            .await
            .map(|rows| json!({"rows":rows})),
    )
}
pub async fn export_report_csv(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Query(q): Query<ExportQuery>,
) -> Response {
    let kind = q.kind.trim().to_ascii_lowercase();
    let query = ReportQuery::from(q);
    let result: Result<Vec<u8>> = async {
        let mut csv = ReportCsv::new();
        match kind.as_str() {
            "records" | "detailed_records" => {
                return db.dashboard_data_export(&claims, &query, false).await;
            }
            "attachments" => return db.dashboard_data_export(&claims, &query, true).await,
            "action_rate" => {
                csv.row([
                    "group",
                    "total_records",
                    "matched_records",
                    "not_matched",
                    "match_rate_percent",
                ])?;
                for row in db.dashboard_measure(&claims, &query).await? {
                    csv.row([
                        row.group,
                        row.total.to_string(),
                        row.actioned.to_string(),
                        row.pending.to_string(),
                        format!("{:.2}", row.rate),
                    ])?;
                }
            }
            "user_performance" => {
                csv.row([
                    "user_uid",
                    "name",
                    "email",
                    "records_created",
                    "records_updated",
                    "attachments_uploaded",
                    "records_deleted",
                    "attachment_downloads",
                    "successful_actions",
                    "failed_actions",
                    "unique_records_touched",
                    "last_activity_ms",
                ])?;
                for row in db
                    .dashboard_performance(
                        &claims,
                        &UserPerformanceQuery {
                            date_from: query.date_from,
                            date_to: query.date_to,
                        },
                    )
                    .await?
                {
                    csv.row([
                        row.actor_uid,
                        row.actor_name,
                        row.actor_email,
                        row.records_created.to_string(),
                        row.records_updated.to_string(),
                        row.attachments_uploaded.to_string(),
                        row.records_deleted.to_string(),
                        row.attachment_downloads.to_string(),
                        row.successful_actions.to_string(),
                        row.failed_actions.to_string(),
                        row.unique_records_touched.to_string(),
                        row.last_activity.to_string(),
                    ])?;
                }
            }
            _ => {
                return Err(Error::Validation(
                    "Choose records, attachments, user_performance or action_rate.".into(),
                ));
            }
        }
        csv.finish()
    }
    .await;
    match result {
        Ok(csv) => (
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"mx-{}.csv\"", kind.replace('_', "-")),
                ),
                (header::CACHE_CONTROL, "private, no-store".to_string()),
            ],
            csv,
        )
            .into_response(),
        Err(e) => failure(e),
    }
}
