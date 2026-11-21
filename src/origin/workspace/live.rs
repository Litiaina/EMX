use super::{
    WorkspaceDatabase,
    schema::{failure, reply},
};
use crate::{
    middleware::auth::Claims,
    origin::postgres::{
        Database, Error,
        live::{LiveIdentity, hello},
    },
};
use axum::{
    extract::{
        Query,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::StatusCode,
    response::Response,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Deserialize)]
pub(crate) struct LiveQuery {
    ticket: String,
    after: Option<i64>,
}
pub async fn issue_live_ticket(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
) -> Response {
    match db.new_live_ticket(&claims).await {
        Ok(v) => reply(StatusCode::CREATED, v),
        Err(e) => failure(e),
    }
}
pub async fn get_presence(WorkspaceDatabase(db): WorkspaceDatabase, claims: Claims) -> Response {
    match db.live_presence(&claims).await {
        Ok(v) => reply(StatusCode::OK, v),
        Err(e) => failure(e),
    }
}
pub async fn live_socket(
    WorkspaceDatabase(db): WorkspaceDatabase,
    ws: WebSocketUpgrade,
    Query(q): Query<LiveQuery>,
) -> Response {
    let Ok(ticket) = Uuid::parse_str(q.ticket.trim()) else {
        return reply(
            StatusCode::UNAUTHORIZED,
            json!({"response":"invalid or expired live ticket"}),
        );
    };
    match db.consume_live_ticket(ticket).await {
        Ok(identity) => ws
            .max_message_size(65536)
            .max_frame_size(65536)
            .on_upgrade(move |socket| run(socket, db, identity, q.after)),
        Err(Error::NotFound) => reply(
            StatusCode::UNAUTHORIZED,
            json!({"response":"invalid, consumed or expired live ticket"}),
        ),
        Err(e) => failure(e),
    }
}
async fn send(socket: &mut WebSocket, message: Value) -> bool {
    tokio::time::timeout(
        Duration::from_secs(5),
        socket.send(Message::Text(message.to_string().into())),
    )
    .await
    .is_ok_and(|r| r.is_ok())
}
async fn run(mut socket: WebSocket, db: Database, identity: LiveIdentity, after: Option<i64>) {
    let Ok((connection, initial)) = db.connect_live(&identity.claims).await else {
        return;
    };
    let mut cursor = after.unwrap_or(initial);
    let (mut public, mut private) = db.watch_live(&identity.claims.uid);
    let mut heartbeat = tokio::time::interval(Duration::from_secs(20));
    let mut fallback = tokio::time::interval(Duration::from_secs(5));
    heartbeat.tick().await;
    fallback.tick().await;
    let mut pending = true;
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    fallback.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut activity = Instant::now();
    let mut grace = true;
    let started=send(&mut socket,hello(&identity,initial)).await && (after.is_some() || send(&mut socket,json!({"type":"sync.required","sequence":initial,"at":chrono::Utc::now().timestamp_millis(),"actor_uid":null,"payload":{"reason":"shared_connection_snapshot"}})).await);
    if started {
        loop {
            tokio::select! {
                message=socket.recv()=>match message {Some(Ok(Message::Close(_)))=>{grace=false;break;},Some(Ok(_))=>activity=Instant::now(),_=>break},
                _=async {if pending {return;}tokio::select!{_=public.changed()=>{},_=private.changed()=>{},_=fallback.tick()=>{}}}=>{
                    let page=match db.live_page(&identity.claims,cursor).await {Ok(p)=>p,Err(_)=>{grace=false;break;}};
                    if page.resync && !send(&mut socket,json!({"type":"sync.required","sequence":page.latest,"at":chrono::Utc::now().timestamp_millis(),"actor_uid":null,"payload":{"reason":"bounded_shared_replay"}})).await {break;}
                    let mut failed=false;for message in page.messages {if !send(&mut socket,message).await{failed=true;break;}}
                    if failed {break;}cursor=page.through;pending=cursor<page.latest;
                },
                _=heartbeat.tick()=>{
                    if activity.elapsed()>Duration::from_secs(65) || db.heartbeat_live(&identity.claims,connection).await.is_err(){grace=false;break;}
                    if !send(&mut socket,json!({"type":"live.heartbeat","sequence":cursor,"at":chrono::Utc::now().timestamp_millis(),"actor_uid":null,"payload":{}})).await {break;}
                    if !tokio::time::timeout(Duration::from_secs(5),socket.send(Message::Ping(Vec::new().into()))).await.is_ok_and(|r|r.is_ok()){break;}
                }
            }
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(2), socket.send(Message::Close(None))).await;
    if let Err(e) = db
        .disconnect_live(&identity.claims, connection, grace)
        .await
    {
        tracing::error!(error=%e,"Origin shared presence disconnect deferred; lease will expire");
    }
}
pub(crate) async fn publication_worker(db: Database) {
    tokio::join!(publish(db.clone()), listen(db));
}
async fn listen(db: Database) {
    loop {
        if let Err(e) = db.listen_live().await {
            tracing::error!(error=%e,"Origin shared live listener reconnecting; durable replay and periodic catch-up retained");
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
async fn publish(db: Database) {
    let mut next_reap = Instant::now();
    loop {
        if Instant::now() >= next_reap {
            if let Err(e) = db.reap_live_sessions().await {
                tracing::error!(error=%e,"Origin expired presence cleanup deferred");
            }
            if let Err(e) = db.reap_calls().await {
                tracing::error!(error=%e,"Origin expired call cleanup deferred");
            }
            next_reap = Instant::now() + Duration::from_secs(5);
        }
        match db.publish_live_batch().await {
            Ok(true) => tokio::task::yield_now().await,
            Ok(false) => tokio::time::sleep(Duration::from_millis(100)).await,
            Err(e) => {
                tracing::error!(error=%e,"Origin live publication deferred; durable jobs retained");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}
