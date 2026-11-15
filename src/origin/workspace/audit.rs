use super::WorkspaceDatabase;
use crate::{
    api::audit::{AuditEntry, AuditPage, AuditQuery, classify_action},
    middleware::auth::Claims,
    origin::postgres::{Database, query},
};
use axum::{
    Json,
    extract::{FromRequestParts, Query, Request},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde_json::json;
use sqlx_core::row::Row;

pub async fn audit_request(request: Request, next: Next) -> Response {
    let (mut parts, body) = request.into_parts();
    let db = parts.extensions.get::<Database>().cloned();
    let method = parts.method.clone();
    let path = parts.uri.path().to_owned();
    let agent = parts
        .headers
        .get("user-agent")
        .and_then(|h| h.to_str().ok())
        .map(str::to_owned);
    let claims = Claims::from_request_parts(&mut parts, &()).await.ok();
    let response = next.run(Request::from_parts(parts, body)).await;
    if let (Some(db), Some(claims), Some(classification)) =
        (db, claims, classify_action(&method, &path))
    {
        let result=query("INSERT INTO mx_workspace.audit_log(event_uid,actor_uid,actor_name,actor_email,access_level,action,method,path,target_type,target_uid,status_code,success,user_agent,created_at) VALUES($1,$2,coalesce((SELECT name FROM mx_workspace.users WHERE uid=$2),$3),$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)")
            .bind(uuid::Uuid::new_v4().to_string()).bind(&claims.uid).bind(&claims.email).bind(claims.access_level).bind(classification.action).bind(method.as_str()).bind(path).bind(classification.target_type).bind(classification.target_uid).bind(i64::from(response.status().as_u16())).bind(response.status().as_u16()<400).bind(agent).bind(chrono::Utc::now().timestamp_millis()).execute(&db.pool).await;
        if let Err(error) = result {
            tracing::error!(code=%crate::origin::postgres::Error::from(error),"Origin audit persistence failed");
        }
    }
    response
}
pub async fn get_audit_log(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Query(input): Query<AuditQuery>,
) -> Response {
    if !claims.can_manage_accounts() {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"response":"access denied"})),
        )
            .into_response();
    }
    let page = input.page.unwrap_or(1).max(1);
    let limit = input.limit.unwrap_or(100).clamp(1, 200);
    let result = match input.result.as_deref().map(str::trim).unwrap_or("all") {
        "" | "all" => None,
        "success" => Some(true),
        "failed" => Some(false),
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"response":"result must be 'all', 'success', or 'failed'"})),
            )
                .into_response();
        }
    };
    let user = input.user.unwrap_or_default().trim().to_owned();
    let action = input.action.unwrap_or_default().trim().to_owned();
    let predicate = "WHERE ($1='' OR actor_uid ILIKE $2 OR actor_name ILIKE $2 OR actor_email ILIKE $2) AND ($3='' OR action ILIKE $4 OR path ILIKE $4 OR coalesce(target_uid,'') ILIKE $4) AND ($5::boolean IS NULL OR success=$5)";
    let operation = async {
        let mut tx = db.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let count = query(&format!(
            "SELECT count(*) AS n FROM mx_workspace.audit_log {predicate}"
        ))
        .bind(&user)
        .bind(format!("%{user}%"))
        .bind(&action)
        .bind(format!("%{action}%"))
        .bind(result)
        .fetch_one(&mut *tx)
        .await?
        .try_get::<i64, _>("n")?;
        let rows = query(&format!(
            "SELECT * FROM mx_workspace.audit_log {predicate} ORDER BY id DESC LIMIT $6 OFFSET $7"
        ))
        .bind(&user)
        .bind(format!("%{user}%"))
        .bind(&action)
        .bind(format!("%{action}%"))
        .bind(result)
        .bind(limit as i64)
        .bind(
            page.saturating_sub(1)
                .saturating_mul(limit)
                .min(i64::MAX as usize) as i64,
        )
        .fetch_all(&mut *tx)
        .await?;
        let data = rows
            .into_iter()
            .map(|r| -> Result<_, sqlx_core::Error> {
                Ok(AuditEntry {
                    id: r.try_get("id")?,
                    event_uid: r.try_get("event_uid")?,
                    actor_uid: r.try_get("actor_uid")?,
                    actor_name: r.try_get("actor_name")?,
                    actor_email: r.try_get("actor_email")?,
                    access_level: r.try_get("access_level")?,
                    action: r.try_get("action")?,
                    method: r.try_get("method")?,
                    path: r.try_get("path")?,
                    target_type: r.try_get("target_type")?,
                    target_uid: r.try_get("target_uid")?,
                    status_code: r.try_get("status_code")?,
                    success: r.try_get("success")?,
                    user_agent: r.try_get("user_agent")?,
                    created_at: r.try_get("created_at")?,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        tx.commit().await?;
        let total = count.max(0) as usize;
        let total_pages = total.div_ceil(limit);
        Ok::<_, sqlx_core::Error>(AuditPage {
            data,
            page,
            limit,
            total,
            total_pages,
            has_next: page < total_pages,
        })
    }
    .await;
    match operation {
        Ok(page) => (StatusCode::OK, Json(json!(page))).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"response":"failed to read audit log"})),
        )
            .into_response(),
    }
}
