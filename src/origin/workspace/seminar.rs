use super::WorkspaceDatabase;
use crate::origin::{
    postgres::Database,
    seminar::{self, Config, Peer},
};
use axum::{
    extract::{
        OriginalUri, Query,
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use futures::{SinkExt, StreamExt, stream};
use serde::Deserialize;
use std::time::{Duration, Instant};
use tokio::{
    net::TcpStream,
    time::{MissedTickBehavior, interval_at, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config,
    tungstenite::{
        Message as SfuMessage,
        protocol::{CloseFrame as SfuClose, WebSocketConfig},
    },
};

const MAX_SIGNAL: usize = 512 * 1024;
const SIGNAL_DEADLINE: Duration = Duration::from_secs(5);
const AUTHORITY_CHECK: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
pub(crate) struct SignalQuery {
    access_token: Option<String>,
}

async fn admission(
    db: &Database,
    query: &SignalQuery,
    headers: &HeaderMap,
) -> Result<(&'static Config, Peer, bool), StatusCode> {
    let config = seminar::config().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token);
    let token = query
        .access_token
        .as_deref()
        .or(bearer)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let peer = config.decode_peer(token).ok_or(StatusCode::UNAUTHORIZED)?;
    let presenter = db
        .seminar_presenter(peer)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::FORBIDDEN)?;
    Ok((config, peer, presenter))
}

pub(crate) async fn validate(
    WorkspaceDatabase(db): WorkspaceDatabase,
    Query(query): Query<SignalQuery>,
    headers: HeaderMap,
) -> Response {
    let status = match admission(&db, &query, &headers).await {
        Ok(_) => StatusCode::OK,
        Err(error) => error,
    };
    (status, [(header::CACHE_CONTROL, "no-store")]).into_response()
}

pub(crate) async fn signal(
    WorkspaceDatabase(db): WorkspaceDatabase,
    ws: WebSocketUpgrade,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<SignalQuery>,
    headers: HeaderMap,
) -> Response {
    let (config, peer, presenter) = match admission(&db, &query, &headers).await {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    let Some(token) = config.join_token(peer, presenter) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let url = config.signal_url(
        uri.path().ends_with("/v1"),
        uri.query().unwrap_or_default(),
        &token,
    );
    ws.max_message_size(MAX_SIGNAL)
        .max_frame_size(MAX_SIGNAL)
        .max_write_buffer_size(2 * MAX_SIGNAL)
        .on_upgrade(move |socket| async move {
            bridge(socket, db, config, peer, presenter, url).await;
        })
}

async fn bridge(
    mut client: WebSocket,
    db: Database,
    config: &Config,
    peer: Peer,
    presenter: bool,
    url: reqwest::Url,
) {
    let limits = WebSocketConfig::default()
        .max_message_size(Some(MAX_SIGNAL))
        .max_frame_size(Some(MAX_SIGNAL))
        .max_write_buffer_size(2 * MAX_SIGNAL);
    let Ok(Ok((mut sfu, _))) = timeout(
        SIGNAL_DEADLINE,
        connect_async_with_config(url.as_str(), Some(limits), true),
    )
    .await
    else {
        let _ = timeout(
            SIGNAL_DEADLINE,
            client.send(Message::Close(Some(CloseFrame {
                code: 1013,
                reason: "Seminar media unavailable".into(),
            }))),
        )
        .await;
        return;
    };
    if !timeout(SIGNAL_DEADLINE, db.seminar_presenter(peer))
        .await
        .is_ok_and(|result| result.is_ok_and(|value| value == Some(presenter)))
    {
        let _ = config.disconnect(peer).await;
        return;
    }
    let authority_lost = tokio::select! {
        _ = forward_signals(&mut client, &mut sfu) => false,
        _ = watch_authority(&db, peer, presenter) => true,
    };
    if authority_lost {
        let _ = timeout(
            SIGNAL_DEADLINE,
            client.send(Message::Close(Some(CloseFrame {
                code: 1008,
                reason: "Seminar access ended".into(),
            }))),
        )
        .await;
        let _ = config.disconnect(peer).await;
    }
    let _ = timeout(SIGNAL_DEADLINE, sfu.close(None)).await;
}

async fn watch_authority(db: &Database, peer: Peer, presenter: bool) {
    let jitter = Duration::from_millis(u64::from(peer.peer_uid.as_bytes()[0]) * 8);
    let mut timer = interval_at(
        tokio::time::Instant::now() + AUTHORITY_CHECK + jitter,
        AUTHORITY_CHECK,
    );
    timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut confirmed = Instant::now();
    let mut renewed = confirmed;
    loop {
        timer.tick().await;
        match timeout(AUTHORITY_CHECK, db.seminar_presenter(peer)).await {
            Ok(Ok(Some(current))) if current == presenter => confirmed = Instant::now(),
            Ok(Ok(_)) => return,
            _ if confirmed.elapsed() >= Duration::from_secs(15) => return,
            _ => continue,
        }
        if renewed.elapsed() >= Duration::from_secs(20) {
            match timeout(AUTHORITY_CHECK, db.renew_seminar_media(peer)).await {
                Ok(Ok(true)) => renewed = Instant::now(),
                Ok(Ok(false)) => return,
                _ => {} // Recheck promptly while the current lease remains valid.
            }
        }
    }
}

async fn forward_signals(
    client: &mut WebSocket,
    sfu: &mut WebSocketStream<MaybeTlsStream<TcpStream>>,
) {
    loop {
        tokio::select! {
            incoming = client.recv() => {
                let msg = match incoming {
                    Some(Ok(Message::Binary(data))) => SfuMessage::Binary(data),
                    Some(Ok(Message::Text(text))) => SfuMessage::Text(text.to_string().into()),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => break,
                };
                if !timeout(SIGNAL_DEADLINE, sfu.send(msg)).await.is_ok_and(|r| r.is_ok()) { break; }
            }
            incoming = sfu.next() => {
                let msg = match incoming {
                    Some(Ok(SfuMessage::Binary(data))) => Message::Binary(data),
                    Some(Ok(SfuMessage::Text(text))) => Message::Text(text.to_string().into()),
                    Some(Ok(SfuMessage::Close(frame))) => Message::Close(frame.map(|SfuClose {code,reason}| CloseFrame {
                        code: code.into(), reason: reason.to_string().into(),
                    })),
                    Some(Ok(_)) => continue,
                    _ => break,
                };
                let closing = matches!(msg, Message::Close(_));
                if !timeout(SIGNAL_DEADLINE, client.send(msg)).await.is_ok_and(|r| r.is_ok()) || closing { break; }
            }
        }
    }
}

pub(super) async fn disconnect_worker(db: Database) {
    let Some(config) = seminar::config() else {
        return;
    };
    loop {
        match db.claim_seminar_disconnects().await {
            Ok(peers) => stream::iter(peers).for_each_concurrent(8, |peer| {
                let db = &db;
                async move {
                if config.disconnect(peer).await {
                    if let Err(error) = db.completed_seminar_disconnect(peer).await {
                        tracing::warn!(%error, "Seminar disconnect acknowledgement deferred");
                    }
                } else {
                    tracing::warn!("Seminar disconnect deferred by media server");
                }
                }
            }).await,
            Err(error) => tracing::warn!(%error, "Failed to load due seminar disconnects"),
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
