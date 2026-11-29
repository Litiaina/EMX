use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    middleware::auth::Claims,
    origin::postgres::{Error, search::WorkspaceSearchScope},
};
use axum::{
    extract::Query,
    http::{HeaderValue, StatusCode, header::CACHE_CONTROL},
    response::Response,
};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
pub(crate) struct SearchQuery {
    q: String,
    limit: Option<usize>,
    scope: Option<WorkspaceSearchScope>,
    offset: Option<usize>,
}

pub(crate) async fn global_search(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Query(search): Query<SearchQuery>,
) -> Response {
    let limit = search.limit.unwrap_or(30);
    let results = match search.scope {
        Some(scope) => {
            db.search_workspace(&claims, &search.q, limit, search.offset.unwrap_or(0), scope)
                .await
        }
        None => db.workspace_search(&claims, &search.q, limit).await,
    };
    let mut response = match results {
        Ok(results) => reply(StatusCode::OK, results),
        Err(Error::Database(code)) if code == "57014" => reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "response": "Workspace search timed out. Try a more specific search or search within a module." }),
        ),
        Err(error) => failure(error),
    };
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
