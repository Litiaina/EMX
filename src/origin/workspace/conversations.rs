//! Existing Collaboration HTTP contracts, PostgreSQL-only conversation metadata.
use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    api::collaboration::{
        AddMemberRequest, ChannelFileQuery, ChannelSearchQuery, CreateChannelRequest,
        CreateDirectRequest, EditMessageRequest, MessageQuery, SendMessageRequest,
        ToggleReactionRequest, UpdateChannelRequest,
    },
    middleware::auth::Claims,
    origin::postgres::Error,
};
use axum::{
    Json,
    extract::{Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};

fn response(result: Result<Value, Error>) -> Response {
    match result {
        Ok(v) => reply(StatusCode::OK, v),
        Err(Error::NotFound) => reply(
            StatusCode::NOT_FOUND,
            json!({"response":"The conversation, message or account was not found."}),
        ),
        Err(e) => failure(e),
    }
}
#[derive(Deserialize, Default)]
pub struct People {
    q: Option<String>,
    limit: Option<usize>,
}
pub async fn list_collaboration_people(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Query(q): Query<People>,
) -> Response {
    response(
        db.conversation_people(
            &claims,
            q.q.as_deref().unwrap_or(""),
            q.limit.unwrap_or(1000),
        )
        .await,
    )
}
pub async fn list_channels(WorkspaceDatabase(db): WorkspaceDatabase, claims: Claims) -> Response {
    response(db.conversations(&claims).await)
}
pub async fn create_channel(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(r): Json<CreateChannelRequest>,
) -> Response {
    match db.create_conversation(&claims, r).await {
        Ok(uid) => reply(
            StatusCode::CREATED,
            json!({"response":"channel created","uid":uid}),
        ),
        Err(e) => failure(e),
    }
}
pub async fn create_direct_channel(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(r): Json<CreateDirectRequest>,
) -> Response {
    match db.direct_conversation(&claims, &r.user_uid).await {
        Ok((uid, created)) => reply(
            if created {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            },
            json!({"uid":uid,"created":created}),
        ),
        Err(e) => response(Err(e)),
    }
}
pub async fn update_channel(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Json(r): Json<UpdateChannelRequest>,
) -> Response {
    response(
        db.change_conversation(&claims, &uid, r)
            .await
            .map(|()| json!({"response":"space updated"})),
    )
}
pub async fn list_channel_members(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    response(db.conversation_members(&claims, &uid).await)
}
pub async fn add_channel_member(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Json(r): Json<AddMemberRequest>,
) -> Response {
    response(db.save_conversation_member(&claims, &uid, r).await)
}
pub async fn remove_channel_member(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path((uid, user)): Path<(String, String)>,
) -> Response {
    match db.remove_conversation_member(&claims, &uid, &user).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => response(Err(e)),
    }
}
pub async fn list_messages(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Query(q): Query<MessageQuery>,
) -> Response {
    response(db.conversation_messages(&claims, &uid, q.before).await)
}
pub async fn search_channel(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Query(q): Query<ChannelSearchQuery>,
) -> Response {
    response(
        db.search_conversation(&claims, &uid, &q.q, q.limit.unwrap_or(50), q.message_uid.as_deref())
            .await,
    )
}
pub async fn list_channel_files(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Query(q): Query<ChannelFileQuery>,
) -> Response {
    response(
        db.conversation_files(
            &claims,
            &uid,
            &q.q,
            q.limit.unwrap_or(50),
            q.offset.unwrap_or(0),
        )
        .await,
    )
}
pub async fn send_message(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Json(r): Json<SendMessageRequest>,
) -> Response {
    match db.send_conversation_message(&claims, &uid, r).await {
        Ok((message, created)) => reply(
            if created {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            },
            json!({"uid":message["uid"],"message":message}),
        ),
        Err(e) => failure(e),
    }
}
pub async fn edit_message(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Json(r): Json<EditMessageRequest>,
) -> Response {
    response(
        db.change_conversation_message(&claims, &uid, Some(&r.body), None, None, false)
            .await
            .map(|message| json!({"message":message})),
    )
}
pub async fn toggle_message_reaction(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
    Json(r): Json<ToggleReactionRequest>,
) -> Response {
    response(
        db.change_conversation_message(&claims, &uid, None, Some(&r.emoji), None, false)
            .await
            .map(|message| json!({"uid":message["uid"],"message":message})),
    )
}
pub async fn pin_message(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    response(
        db.change_conversation_message(&claims, &uid, None, None, Some(true), false)
            .await
            .map(|message| json!({"message":message})),
    )
}
pub async fn unpin_message(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    response(
        db.change_conversation_message(&claims, &uid, None, None, Some(false), false)
            .await
            .map(|message| json!({"message":message})),
    )
}
pub async fn delete_message(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    match db
        .change_conversation_message(&claims, &uid, None, None, None, true)
        .await
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => response(Err(e)),
    }
}
pub async fn mark_channel_read(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(uid): Path<String>,
) -> Response {
    response(db.read_conversation(&claims, &uid).await)
}
