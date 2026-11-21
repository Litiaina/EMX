//! Shared WebRTC control state. Media never passes through PostgreSQL or N1.
use super::{Database, Error, Result, accounts::read_actor, conversations, query};
use crate::{
    api::calls::{CallSignalRequest, JoinCallRequest, UpdateCallRequest},
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::Postgres;
use uuid::Uuid;

fn session(value: &str) -> Result<Uuid> {
    Uuid::parse_str(value)
        .map_err(|_| Error::Validation("call session identifier is invalid".into()))
}
async fn emit(
    tx: &mut Transaction<'_, Postgres>,
    channel: &str,
    actor: Option<&str>,
    kind: &str,
    payload: Value,
    extra: Option<&str>,
) -> Result<()> {
    let mut recipients = conversations::members(tx, channel).await?;
    if let Some(extra) = extra {
        recipients.push(extra.to_owned());
        recipients.sort();
        recipients.dedup();
    }
    query("INSERT INTO mx_workspace.events(event_uid,recipient_uid,actor_uid,kind,payload,created_at) SELECT gen_random_uuid(),u.uid,$2,$3,$4,floor(extract(epoch FROM clock_timestamp())*1000)::bigint FROM unnest($1::text[]) selected(uid) JOIN mx_workspace.users u ON u.uid=selected.uid")
        .bind(recipients).bind(actor).bind(kind).bind(Json(payload)).execute(&mut **tx).await?;
    Ok(())
}
const VALID_PARTICIPANT: &str = "p.expires_at>clock_timestamp() AND p.auth_version=u.auth_version AND EXISTS(SELECT FROM mx_workspace.channel_members m WHERE m.channel_uid=p.channel_uid AND m.user_uid=p.user_uid)";
async fn participants(tx: &mut Transaction<'_, Postgres>, channel: &str) -> Result<Vec<Value>> {
    query(&format!("SELECT p.*,u.name,s.updated_at AS photo FROM mx_workspace.call_participants p JOIN mx_workspace.users u ON u.uid=p.user_uid LEFT JOIN mx_workspace.asset_slots s ON s.kind='profile_photo' AND s.owner_uid=p.user_uid AND s.object_uid IS NOT NULL WHERE p.channel_uid=$1 AND {VALID_PARTICIPANT} ORDER BY p.joined_at,u.name,p.user_uid"))
        .bind(channel).fetch_all(&mut **tx).await?.into_iter().map(|r|Ok(json!({"user_uid":r.try_get::<String,_>("user_uid")?,"session_uid":r.try_get::<Uuid,_>("session_uid")?.to_string(),"user_name":r.try_get::<String,_>("name")?,"profile_photo_updated_at":r.try_get::<Option<i64>,_>("photo")?,"audio_enabled":r.try_get::<bool,_>("audio_enabled")?,"video_enabled":r.try_get::<bool,_>("video_enabled")?,"screen_sharing":r.try_get::<bool,_>("screen_sharing")?,"joined_at":r.try_get::<i64,_>("joined_at")?}))).collect()
}
async fn state(tx: &mut Transaction<'_, Postgres>, channel: &str) -> Result<Value> {
    let room = query("SELECT started_at,mode FROM mx_workspace.call_rooms WHERE channel_uid=$1")
        .bind(channel)
        .fetch_optional(&mut **tx)
        .await?;
    let people = participants(tx, channel).await?;
    let active = !people.is_empty();
    Ok(
        json!({"channel_uid":channel,"active":active,"started_at":if active {room.as_ref().map(|r|r.try_get::<i64,_>("started_at")).transpose()?}else{None},"mode":if active {room.as_ref().map(|r|r.try_get::<String,_>("mode")).transpose()?}else{None},"participants":people,"ice_servers":crate::api::calls::ice_servers(),"max_participants":crate::config::load_config::CONFIG.webrtc.max_participants,"heartbeat_seconds":15}),
    )
}
// Caller owns the channel row, after current actor and membership checks (or
// bounded maintenance admission). All session changes use this same lock order.
async fn end_empty(
    tx: &mut Transaction<'_, Postgres>,
    channel: &str,
    actor: Option<&str>,
) -> Result<()> {
    let room=query("DELETE FROM mx_workspace.call_rooms r WHERE channel_uid=$1 AND NOT EXISTS(SELECT FROM mx_workspace.call_participants p WHERE p.channel_uid=r.channel_uid) RETURNING uid").bind(channel).fetch_optional(&mut **tx).await?;
    if let Some(room) = room {
        emit(tx,channel,actor,"call.ended",json!({"channel_uid":channel,"call_uid":room.try_get::<Uuid,_>("uid")?.to_string(),"reason":"empty"}),None).await?;
    }
    Ok(())
}
pub(super) async fn evict(
    tx: &mut Transaction<'_, Postgres>,
    channel: &str,
    user: &str,
    expected: Option<Uuid>,
    actor: Option<&str>,
    reason: &str,
) -> Result<()> {
    let removed=query("DELETE FROM mx_workspace.call_participants WHERE channel_uid=$1 AND user_uid=$2 AND ($3::uuid IS NULL OR session_uid=$3) RETURNING session_uid").bind(channel).bind(user).bind(expected).fetch_optional(&mut **tx).await?;
    if let Some(r) = removed {
        emit(tx,channel,actor,"call.participant.left",json!({"channel_uid":channel,"user_uid":user,"session_uid":r.try_get::<Uuid,_>("session_uid")?.to_string(),"reason":reason}),Some(user)).await?;
        end_empty(tx, channel, actor).await?;
    }
    Ok(())
}
async fn prune(tx: &mut Transaction<'_, Postgres>, channel: &str) -> Result<()> {
    let rows=query(&format!("SELECT p.user_uid,p.session_uid FROM mx_workspace.call_participants p JOIN mx_workspace.users u ON u.uid=p.user_uid WHERE p.channel_uid=$1 AND NOT ({VALID_PARTICIPANT}) ORDER BY p.user_uid")).bind(channel).fetch_all(&mut **tx).await?;
    for r in rows {
        evict(
            tx,
            channel,
            &r.try_get::<String, _>("user_uid")?,
            Some(r.try_get("session_uid")?),
            None,
            "timeout",
        )
        .await?;
    }
    end_empty(tx, channel, None).await
}
impl Database {
    pub(crate) async fn call_state(&self, claims: &Claims, channel: &str) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        conversations::access(&mut tx, claims, channel, true).await?;
        prune(&mut tx, channel).await?;
        let value = state(&mut tx, channel).await?;
        tx.commit().await?;
        Ok(value)
    }
    pub(crate) async fn active_calls(&self, claims: &Claims) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let rooms=query("SELECT c.uid,c.name,c.kind FROM mx_workspace.channels c JOIN mx_workspace.call_rooms r ON r.channel_uid=c.uid JOIN mx_workspace.channel_members m ON m.channel_uid=c.uid AND m.user_uid=$1 ORDER BY lower(c.name),c.uid").bind(&claims.uid).fetch_all(&mut *tx).await?;
        let mut calls = Vec::new();
        for r in rooms {
            let channel: String = r.try_get("uid")?;
            let s = state(&mut tx, &channel).await?;
            if s["active"] == true {
                calls.push(json!({"channel_uid":channel,"channel_name":r.try_get::<String,_>("name")?,"channel_kind":r.try_get::<String,_>("kind")?,"mode":s["mode"],"started_at":s["started_at"],"participants":s["participants"]}));
            }
        }
        tx.commit().await?;
        Ok(json!({"calls":calls}))
    }
    pub(crate) async fn join_call(
        &self,
        claims: &Claims,
        channel: &str,
        r: JoinCallRequest,
    ) -> Result<Value> {
        if !matches!(r.mode.as_str(), "voice" | "video") {
            return Err(Error::Validation("call mode must be voice or video".into()));
        }
        let session = session(&r.session_uid)?;
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        conversations::access(&mut tx, claims, channel, true).await?;
        prune(&mut tx, channel).await?;
        let existing=query("SELECT session_uid FROM mx_workspace.call_participants WHERE channel_uid=$1 AND user_uid=$2").bind(channel).bind(&claims.uid).fetch_optional(&mut *tx).await?.map(|v|v.try_get::<Uuid,_>(0)).transpose()?;
        let count: i64 =
            query("SELECT count(*) FROM mx_workspace.call_participants WHERE channel_uid=$1")
                .bind(channel)
                .fetch_one(&mut *tx)
                .await?
                .try_get(0)?;
        if existing.is_none()
            && count >= crate::config::load_config::CONFIG.webrtc.max_participants as i64
        {
            return Err(Error::Conflict(
                "this call has reached its participant limit",
            ));
        }
        let started=query("INSERT INTO mx_workspace.call_rooms(channel_uid,uid,mode,started_at) VALUES($1,$2,$3,floor(extract(epoch FROM clock_timestamp())*1000)::bigint) ON CONFLICT(channel_uid) DO NOTHING").bind(channel).bind(Uuid::new_v4()).bind(&r.mode).execute(&mut *tx).await?.rows_affected()>0;
        query("INSERT INTO mx_workspace.call_participants(channel_uid,user_uid,session_uid,auth_version,audio_enabled,video_enabled,screen_sharing,joined_at,expires_at) VALUES($1,$2,$3,$4,true,$5,false,floor(extract(epoch FROM clock_timestamp())*1000)::bigint,clock_timestamp()+interval '90 seconds') ON CONFLICT(channel_uid,user_uid) DO UPDATE SET session_uid=excluded.session_uid,auth_version=excluded.auth_version,audio_enabled=true,video_enabled=excluded.video_enabled,screen_sharing=false,joined_at=CASE WHEN call_participants.session_uid=excluded.session_uid THEN call_participants.joined_at ELSE excluded.joined_at END,expires_at=excluded.expires_at").bind(channel).bind(&claims.uid).bind(session).bind(claims.auth_version).bind(r.mode=="video").execute(&mut *tx).await?;
        let value = state(&mut tx, channel).await?;
        let participant = value["participants"]
            .as_array()
            .ok_or(Error::Identity)?
            .iter()
            .find(|v| v["user_uid"] == claims.uid)
            .cloned()
            .ok_or(Error::Identity)?;
        if started {
            let room=query("SELECT r.uid,c.name,c.kind FROM mx_workspace.call_rooms r JOIN mx_workspace.channels c ON c.uid=r.channel_uid WHERE r.channel_uid=$1").bind(channel).fetch_one(&mut *tx).await?;
            emit(&mut tx,channel,Some(&claims.uid),"call.started",json!({"channel_uid":channel,"call_uid":room.try_get::<Uuid,_>("uid")?.to_string(),"channel_name":room.try_get::<String,_>("name")?,"channel_kind":room.try_get::<String,_>("kind")?,"mode":r.mode,"started_at":value["started_at"],"participant":participant}),None).await?;
        }
        emit(
            &mut tx,
            channel,
            Some(&claims.uid),
            if existing == Some(session) {
                "call.participant.updated"
            } else {
                "call.participant.joined"
            },
            json!({"channel_uid":channel,"participant":participant}),
            None,
        )
        .await?;
        tx.commit().await?;
        Ok(value)
    }
    pub(crate) async fn update_call(
        &self,
        claims: &Claims,
        channel: &str,
        r: UpdateCallRequest,
    ) -> Result<Value> {
        let session = session(&r.session_uid)?;
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        conversations::access(&mut tx, claims, channel, true).await?;
        prune(&mut tx, channel).await?;
        let before = state(&mut tx, channel).await?;
        let old = before["participants"]
            .as_array()
            .ok_or(Error::Identity)?
            .iter()
            .find(|v| v["user_uid"] == claims.uid && v["session_uid"] == session.to_string())
            .ok_or(Error::Conflict(
                "this call session expired or was replaced; rejoin before updating",
            ))?;
        query("UPDATE mx_workspace.call_participants SET audio_enabled=coalesce($4,audio_enabled),video_enabled=CASE WHEN $6=true THEN true ELSE coalesce($5,video_enabled) END,screen_sharing=coalesce($6,screen_sharing),expires_at=clock_timestamp()+interval '90 seconds' WHERE channel_uid=$1 AND user_uid=$2 AND session_uid=$3").bind(channel).bind(&claims.uid).bind(session).bind(r.audio_enabled).bind(r.video_enabled).bind(r.screen_sharing).execute(&mut *tx).await?;
        let value = state(&mut tx, channel).await?;
        let participant = value["participants"]
            .as_array()
            .ok_or(Error::Identity)?
            .iter()
            .find(|v| v["user_uid"] == claims.uid)
            .ok_or(Error::Identity)?;
        if old != participant {
            emit(
                &mut tx,
                channel,
                Some(&claims.uid),
                "call.participant.updated",
                json!({"channel_uid":channel,"participant":participant}),
                None,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(value)
    }
    pub(crate) async fn leave_call(&self, claims: &Claims, channel: &str, s: &str) -> Result<()> {
        let expected = session(s)?;
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        // A removed member may still close its own old session, but cannot
        // observe channel state or evict another account/newer browser session.
        super::accounts::actor(&mut tx, claims, false).await?;
        if query("SELECT uid FROM mx_workspace.channels WHERE uid=$1 FOR UPDATE")
            .bind(channel)
            .fetch_optional(&mut *tx)
            .await?
            .is_some()
        {
            evict(
                &mut tx,
                channel,
                &claims.uid,
                Some(expected),
                Some(&claims.uid),
                "left",
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn signal_call(
        &self,
        claims: &Claims,
        channel: &str,
        r: CallSignalRequest,
    ) -> Result<()> {
        if !crate::api::calls::valid_signal_data(&r.data) {
            return Err(Error::Validation(
                "call signal is invalid or too large".into(),
            ));
        }
        if r.recipient_uid == claims.uid {
            return Err(Error::Validation(
                "call signals require another participant".into(),
            ));
        }
        if !matches!(r.kind.as_str(), "offer" | "answer" | "ice") {
            return Err(Error::Validation("unsupported call signal type".into()));
        }
        let sender = session(&r.sender_session_uid)?;
        let recipient = session(&r.recipient_session_uid)?;
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        conversations::access(&mut tx, claims, channel, true).await?;
        prune(&mut tx, channel).await?;
        if query("SELECT user_uid FROM mx_workspace.channel_members WHERE channel_uid=$1 AND user_uid=$2").bind(channel).bind(&r.recipient_uid).fetch_optional(&mut *tx).await?.is_none(){return Err(Error::Forbidden);}
        let n:i64=query("SELECT count(*) FROM mx_workspace.call_participants WHERE channel_uid=$1 AND ((user_uid=$2 AND session_uid=$3) OR (user_uid=$4 AND session_uid=$5))").bind(channel).bind(&claims.uid).bind(sender).bind(&r.recipient_uid).bind(recipient).fetch_one(&mut *tx).await?.try_get(0)?;
        if n != 2 {
            return Err(Error::Conflict(
                "both current call sessions must join before signaling",
            ));
        }
        let uid = Uuid::new_v4();
        query("INSERT INTO mx_workspace.call_signals(uid,room_uid,channel_uid,sender_uid,recipient_uid,sender_session_uid,recipient_session_uid,kind,data,expires_at) SELECT $1,uid,channel_uid,$3,$4,$5,$6,$7,$8,clock_timestamp()+interval '60 seconds' FROM mx_workspace.call_rooms WHERE channel_uid=$2").bind(uid).bind(channel).bind(&claims.uid).bind(&r.recipient_uid).bind(sender).bind(recipient).bind(&r.kind).bind(Json(r.data)).execute(&mut *tx).await?;
        query("UPDATE mx_workspace.call_participants SET expires_at=clock_timestamp()+interval '90 seconds' WHERE channel_uid=$1 AND user_uid=$2 AND session_uid=$3").bind(channel).bind(&claims.uid).bind(sender).execute(&mut *tx).await?;
        super::modules::event(
            &mut tx,
            claims,
            Some(&r.recipient_uid),
            "call.signal",
            json!({"channel_uid":channel,"signal_uid":uid.to_string()}),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn active_call_participant_count(&self) -> Result<i64> {
        self.require_ready()?;
        query(&format!("SELECT count(*) FROM mx_workspace.call_participants p JOIN mx_workspace.users u ON u.uid=p.user_uid WHERE {VALID_PARTICIPANT}")).fetch_one(&self.pool).await?.try_get(0).map_err(Into::into)
    }
    pub(crate) async fn reap_calls(&self) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let rooms=query(&format!("SELECT c.uid FROM mx_workspace.channels c JOIN mx_workspace.call_rooms r ON r.channel_uid=c.uid WHERE NOT EXISTS(SELECT FROM mx_workspace.call_participants p WHERE p.channel_uid=c.uid) OR EXISTS(SELECT FROM mx_workspace.call_participants p JOIN mx_workspace.users u ON u.uid=p.user_uid WHERE p.channel_uid=c.uid AND NOT ({VALID_PARTICIPANT})) ORDER BY c.uid LIMIT 32 FOR UPDATE OF c SKIP LOCKED")).fetch_all(&mut *tx).await?;
        for room in rooms {
            prune(&mut tx, &room.try_get::<String, _>(0)?).await?;
        }
        query("WITH expired AS(SELECT uid FROM mx_workspace.call_signals WHERE expires_at<=clock_timestamp() ORDER BY expires_at,uid LIMIT 256 FOR UPDATE SKIP LOCKED) DELETE FROM mx_workspace.call_signals s USING expired e WHERE s.uid=e.uid").execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
}
/// Hydrate transient signaling only for its exact still-authorized sessions.
/// Durable replay events contain an opaque ID, never persisted SDP/ICE bodies.
pub(super) async fn live_payload(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    kind: &str,
    payload: &Value,
) -> Result<Option<Value>> {
    let Some(channel) = payload["channel_uid"].as_str() else {
        return Ok(None);
    };
    let member = query(
        "SELECT user_uid FROM mx_workspace.channel_members WHERE channel_uid=$1 AND user_uid=$2",
    )
    .bind(channel)
    .bind(&claims.uid)
    .fetch_optional(&mut **tx)
    .await?
    .is_some();
    if kind == "call.participant.left" {
        if !member && payload["user_uid"] != claims.uid {
            return Ok(None);
        }
        return Ok(Some(
            json!({"channel_uid":channel,"user_uid":payload["user_uid"],"session_uid":payload["session_uid"],"reason":payload["reason"]}),
        ));
    }
    if !member {
        return Ok(None);
    }
    if kind == "call.signal" {
        let Some(uid) = payload["signal_uid"]
            .as_str()
            .and_then(|v| Uuid::parse_str(v).ok())
        else {
            return Ok(None);
        };
        let r=query(&format!("SELECT s.* FROM mx_workspace.call_signals s JOIN mx_workspace.call_rooms r ON r.uid=s.room_uid AND r.channel_uid=s.channel_uid JOIN mx_workspace.call_participants p ON p.channel_uid=s.channel_uid AND p.user_uid=s.sender_uid AND p.session_uid=s.sender_session_uid JOIN mx_workspace.users u ON u.uid=p.user_uid JOIN mx_workspace.call_participants receiver ON receiver.channel_uid=s.channel_uid AND receiver.user_uid=s.recipient_uid AND receiver.session_uid=s.recipient_session_uid WHERE s.uid=$1 AND s.channel_uid=$2 AND s.recipient_uid=$3 AND s.expires_at>clock_timestamp() AND receiver.expires_at>clock_timestamp() AND receiver.auth_version=$4 AND {VALID_PARTICIPANT}")).bind(uid).bind(channel).bind(&claims.uid).bind(claims.auth_version).fetch_optional(&mut **tx).await?;
        return r.map(|r|Ok(json!({"channel_uid":channel,"sender_uid":r.try_get::<String,_>("sender_uid")?,"sender_session_uid":r.try_get::<Uuid,_>("sender_session_uid")?.to_string(),"recipient_session_uid":r.try_get::<Uuid,_>("recipient_session_uid")?.to_string(),"kind":r.try_get::<String,_>("kind")?,"data":r.try_get::<Json<Value>,_>("data")?.0}))).transpose();
    }
    if kind == "call.ended" {
        if query("SELECT uid FROM mx_workspace.call_rooms WHERE channel_uid=$1")
            .bind(channel)
            .fetch_optional(&mut **tx)
            .await?
            .is_some()
        {
            return Ok(None);
        }
        return Ok(Some(json!({"channel_uid":channel,"reason":"empty"})));
    }
    if !matches!(
        kind,
        "call.started" | "call.participant.joined" | "call.participant.updated"
    ) {
        return Ok(None);
    }
    let people = participants(tx, channel).await?;
    let Some(person) = people.iter().find(|p| {
        p["user_uid"] == payload["participant"]["user_uid"]
            && p["session_uid"] == payload["participant"]["session_uid"]
    }) else {
        return Ok(None);
    };
    let mut safe = json!({"channel_uid":channel,"participant":person});
    if kind == "call.started" {
        let Some(room)=query("SELECT r.uid,r.mode,r.started_at,c.name,c.kind FROM mx_workspace.call_rooms r JOIN mx_workspace.channels c ON c.uid=r.channel_uid WHERE r.channel_uid=$1").bind(channel).fetch_optional(&mut **tx).await?else{return Ok(None);};
        if json!(room.try_get::<Uuid, _>("uid")?.to_string()) != payload["call_uid"] {
            return Ok(None);
        }
        safe["channel_name"] = json!(room.try_get::<String, _>("name")?);
        safe["channel_kind"] = json!(room.try_get::<String, _>("kind")?);
        safe["mode"] = json!(room.try_get::<String, _>("mode")?);
        safe["started_at"] = json!(room.try_get::<i64, _>("started_at")?);
    }
    Ok(Some(safe))
}
