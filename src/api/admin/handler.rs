use axum::{Json, response::IntoResponse};
use reqwest::StatusCode;
use serde_json::json;

use crate::{
    api::{
        admin::model::ExecuteQueryRequest, api_error::SqliteQueryError,
        query_handler::execute_sql_qeury,
    },
    middleware::auth::Claims,
};

/*
ACCESS LEVEL
0 = Administrator
1 = Manager
2 = Editor
3 = Viewer
*/

pub async fn execute_query(
    claims: Claims,
    Json(request): Json<ExecuteQueryRequest>,
) -> Result<impl IntoResponse, impl IntoResponse> {
    if !claims.can_manage_accounts() {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "response": "access denied" })),
        ));
    }

    let query = request.query;

    let command = query
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if !matches!(command.as_str(), "SELECT" | "EXPLAIN") {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({
                "response": "the administrator query endpoint is read-only"
            })),
        ));
    }

    let identifiers = query
        .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>();
    if identifiers
        .iter()
        .any(|identifier| matches!(identifier.as_str(), "users" | "user_recovery_codes"))
    {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "response": "authentication tables are unavailable through the query endpoint"
            })),
        ));
    }

    match execute_sql_qeury(query).await {
        SqliteQueryError::Result(result) => Ok((StatusCode::OK, Json(result))),
        SqliteQueryError::Error(err_value) => Err((StatusCode::BAD_REQUEST, Json(err_value))),
        SqliteQueryError::BadRequest(message) => Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "response": message.to_string() })),
        )),
        SqliteQueryError::InternalError => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "response": "internal server error" })),
        )),
    }
}
