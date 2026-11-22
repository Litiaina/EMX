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
use tokio::time::{MissedTickBehavior, interval_at, timeout};
use uuid::Uuid;

const SEND_DEADLINE: Duration = Duration::from_secs(5);
const HEARTBEAT: Duration = Duration::from_secs(20);
const FALLBACK: Duration = Duration::from_secs(5);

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
            .max_message_size(1024)
            .max_frame_size(1024)
            .max_write_buffer_size(256 * 1024)
            .on_upgrade(move |socket| run(socket, db, identity, q.after)),
        Err(Error::NotFound) => reply(
            StatusCode::UNAUTHORIZED,
            json!({"response":"invalid, consumed or expired live ticket"}),
        ),
        Err(e) => failure(e),
    }
}
async fn send_page(socket: &mut WebSocket, messages: impl IntoIterator<Item = Value>) -> bool {
    timeout(SEND_DEADLINE, async {
        for message in messages {
            socket
                .send(Message::Text(message.to_string().into()))
                .await?;
        }
        Ok::<_, axum::Error>(())
    })
    .await
    .is_ok_and(|r| r.is_ok())
}
fn staggered_interval(period: Duration, seed: u8) -> tokio::time::Interval {
    let offset = FALLBACK * u32::from(seed) / 256;
    let mut interval = interval_at(tokio::time::Instant::now() + period + offset, period);
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    interval
}
async fn run(mut socket: WebSocket, db: Database, identity: LiveIdentity, after: Option<i64>) {
    let Ok((connection, initial)) = db.connect_live(&identity.claims).await else {
        return;
    };
    let mut cursor = after.unwrap_or(initial);
    let (mut public, mut private) = db.watch_live(&identity.claims.uid);
    let mut heartbeat = staggered_interval(HEARTBEAT, connection.as_bytes()[0]);
    let mut fallback = staggered_interval(FALLBACK, connection.as_bytes()[1]);
    let mut pending = true;
    let mut activity = Instant::now();
    let mut grace = true;
    let snapshot = after.is_none().then(|| json!({"type":"sync.required","sequence":initial,"at":chrono::Utc::now().timestamp_millis(),"actor_uid":null,"payload":{"reason":"shared_connection_snapshot"}}));
    let started = send_page(
        &mut socket,
        std::iter::once(hello(&identity, initial)).chain(snapshot),
    )
    .await;
    if started {
        loop {
            tokio::select! {
                message=socket.recv()=>match message {
                    Some(Ok(Message::Pong(_) | Message::Ping(_)))=>activity=Instant::now(),
                    Some(Ok(_))=>{grace=false;break;},
                    _=>break,
                },
                _=async {if pending {return;}tokio::select!{_=public.changed()=>{},_=private.changed()=>{},_=fallback.tick()=>{}}}=>{
                    let page=match db.live_page(&identity.claims,cursor).await {Ok(p)=>p,Err(_)=>{grace=false;break;}};
                    let resync = page.resync.then(|| json!({"type":"sync.required","sequence":page.latest,"at":chrono::Utc::now().timestamp_millis(),"actor_uid":null,"payload":{"reason":"bounded_shared_replay"}}));
                    if !send_page(&mut socket, resync.into_iter().chain(page.messages)).await {break;}
                    cursor=page.through;pending=cursor<page.latest;
                },
                _=heartbeat.tick()=>{
                    if activity.elapsed()>Duration::from_secs(65) || db.heartbeat_live(&identity.claims,connection).await.is_err(){grace=false;break;}
                    if !send_page(&mut socket, [json!({"type":"live.heartbeat","sequence":cursor,"at":chrono::Utc::now().timestamp_millis(),"actor_uid":null,"payload":{}})]).await {break;}
                    if !timeout(SEND_DEADLINE,socket.send(Message::Ping(Vec::new().into()))).await.is_ok_and(|r|r.is_ok()){break;}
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
    tokio::join!(
        publish(db.clone()),
        listen(db.clone()),
        super::seminar::disconnect_worker(db)
    );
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
