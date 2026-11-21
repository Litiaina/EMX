//! Real PostgreSQL call control/replay. This does not claim WebRTC media quality.
use super::{
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call as workspace_call, login},
    *,
};
use crate::middleware::auth::Claims;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;
async fn call(
    client: &Client,
    base: &str,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Value,
    status: StatusCode,
) -> Value {
    if status != StatusCode::ACCEPTED {
        return workspace_call(client, base, method, path, token, body, status).await;
    }
    let mut request = client.request(method, format!("{base}{path}"));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    if !body.is_null() {
        request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    assert_eq!(
        response.status(),
        status,
        "call signaling status mismatch (request data withheld)"
    );
    assert!(
        response.bytes().await.unwrap().is_empty(),
        "accepted call signaling has no response body"
    );
    Value::Null
}
fn signed(c: &Claims) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::default(),
        c,
        &jsonwebtoken::EncodingKey::from_secret(std::env::var("JWT_SECRET").unwrap().as_bytes()),
    )
    .unwrap()
}
async fn publish(db: &Database) {
    while db.publish_live_batch().await.unwrap() {}
}
async fn scalar(db: &Database, sql: &str) -> i64 {
    query(sql)
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap()
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated PostgreSQL and HTTP identities"]
async fn real_postgres_calls_cross_router_sessions_signals_revocation_and_capacity() {
    let root = fixture_root();
    let (owner, name) = fresh(&root, "calls").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_call_{}", Uuid::new_v4().simple());
    query(&format!(
        "CREATE ROLE {role} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS"
    ))
    .execute(&owner.pool)
    .await
    .unwrap();
    setup::grant_runtime(&owner, &role).await.unwrap();
    let cfg = || {
        let mut c = config(&root, &name);
        c.url = c.url.replace("user=origin_test", &format!("user={role}"));
        c
    };
    let db = Database::connect(&cfg()).await.unwrap();
    db.verify_schema().await.unwrap();
    let other = Database::connect(&cfg()).await.unwrap();
    other.verify_schema().await.unwrap();
    let (a, stop_a, task_a) = api(db.clone()).await;
    let (b, stop_b, task_b) = api(other.clone()).await;
    let client = Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .unwrap();
    let password = "Origin call fixture password 2026";
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&std::env::var("AUTH_KEYS").unwrap()),
        json!({"email":"admin@calls.test","name":"Call Admin","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let auth = login(
        &client,
        &a,
        "admin@calls.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let token = auth["access_token"].as_str().unwrap();
    let admin = Claims {
        uid: auth["uid"].as_str().unwrap().into(),
        email: "admin@calls.test".into(),
        access_level: 0,
        auth_version: 1,
        token_kind: "access".into(),
        exp: (chrono::Utc::now().timestamp() + 3600) as usize,
    };
    let mut people = Vec::new();
    for i in 0..17 {
        let c = Claims {
            uid: Uuid::new_v4().to_string(),
            email: format!("person-{i}@calls.test"),
            access_level: 2,
            auth_version: 1,
            token_kind: "access".into(),
            exp: admin.exp,
        };
        query("INSERT INTO mx_workspace.users(uid,email,name,password_hash,access_level,created_at) SELECT $1,$2,$3,password_hash,2,0 FROM mx_workspace.users WHERE uid=$4").bind(&c.uid).bind(&c.email).bind(format!("Person {i:02}")).bind(&admin.uid).execute(&owner.pool).await.unwrap();
        let t = signed(&c);
        people.push((c, t));
    }
    let member = &people[0];
    let outsider = &people[16];
    let group = call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/collaboration/channels",
        Some(token),
        json!({"name":"Shared calls","kind":"group","member_uids":[member.0.uid,people[1].0.uid]}),
        StatusCode::CREATED,
    )
    .await;
    let channel = group["uid"].as_str().unwrap();
    let path = format!("/mx/v1/collaboration/channels/{channel}/call");
    call(
        &client,
        &b,
        Method::GET,
        &path,
        Some(&outsider.1),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        &path,
        Some(token),
        json!({"mode":"invalid","session_uid":Uuid::new_v4().to_string()}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        &path,
        Some(token),
        json!({"mode":"voice","session_uid":"invalid"}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let s1 = Uuid::new_v4().to_string();
    let s2 = Uuid::new_v4().to_string();
    let state = call(
        &client,
        &a,
        Method::POST,
        &path,
        Some(token),
        json!({"mode":"voice","session_uid":s1}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(state["active"], true);
    let start = state["started_at"].clone();
    let state = call(
        &client,
        &b,
        Method::POST,
        &path,
        Some(&member.1),
        json!({"mode":"video","session_uid":s2}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(state["mode"], "voice");
    assert_eq!(state["participants"].as_array().unwrap().len(), 2);
    assert_eq!(db.active_call_participant_count().await.unwrap(), 2);
    let listed = call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/collaboration/calls",
        Some(&member.1),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(listed["calls"].as_array().unwrap().len(), 1);
    assert_eq!(
        listed["calls"][0]["participants"].as_array().unwrap().len(),
        2
    );
    assert!(
        listed["calls"][0].get("ice_servers").is_none(),
        "call summaries preserve the existing limited response shape"
    );
    let state = call(
        &client,
        &b,
        Method::PATCH,
        &path,
        Some(token),
        json!({"session_uid":s1,"screen_sharing":true,"audio_enabled":false}),
        StatusCode::OK,
    )
    .await;
    let p = state["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["user_uid"] == admin.uid)
        .unwrap();
    assert_eq!(p["video_enabled"], true);
    assert_eq!(p["audio_enabled"], false);
    let count = scalar(
        &db,
        "SELECT count(*) FROM mx_workspace.events WHERE kind='call.participant.updated'",
    )
    .await;
    call(
        &client,
        &a,
        Method::PATCH,
        &path,
        Some(token),
        json!({"session_uid":s1}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        count,
        scalar(
            &db,
            "SELECT count(*) FROM mx_workspace.events WHERE kind='call.participant.updated'"
        )
        .await,
        "heartbeat must not publish media changes"
    );
    publish(&db).await;
    let signal = || json!({"recipient_uid":member.0.uid,"sender_session_uid":s1,"recipient_session_uid":s2,"kind":"offer","data":{"sdp":"private-fixture-sdp"}});
    call(
        &client,
        &a,
        Method::POST,
        &format!("{path}/signal"),
        Some(token),
        signal(),
        StatusCode::ACCEPTED,
    )
    .await;
    publish(&other).await;
    let received = other.live_page(&member.0, 0).await.unwrap();
    assert!(received.messages.iter().any(
        |m| m["type"] == "call.signal" && m["payload"]["data"]["sdp"] == "private-fixture-sdp"
    ));
    assert!(
        !db.live_page(&admin, 0)
            .await
            .unwrap()
            .messages
            .iter()
            .any(|m| m["type"] == "call.signal")
    );
    assert!(
        !db.live_page(&people[1].0, 0)
            .await
            .unwrap()
            .messages
            .iter()
            .any(|m| m["type"] == "call.signal")
    );
    assert!(
        !db.live_page(&outsider.0, 0)
            .await
            .unwrap()
            .messages
            .iter()
            .any(|m| m["type"].as_str().is_some_and(|k| k.starts_with("call.")))
    );
    assert_eq!(scalar(&db,"SELECT count(*) FROM mx_workspace.events WHERE kind='call.signal' AND payload::text LIKE '%private-fixture-sdp%'").await,0,"durable replay must contain an opaque reference, not SDP");
    let new = Uuid::new_v4().to_string();
    call(
        &client,
        &b,
        Method::POST,
        &path,
        Some(&member.1),
        json!({"mode":"video","session_uid":new}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &a,
        Method::PATCH,
        &path,
        Some(&member.1),
        json!({"session_uid":s2,"video_enabled":false}),
        StatusCode::CONFLICT,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        &format!("{path}/signal"),
        Some(token),
        signal(),
        StatusCode::CONFLICT,
    )
    .await;
    call(
        &client,
        &a,
        Method::DELETE,
        &format!("{path}?session_uid={s2}"),
        Some(&member.1),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    let state = call(
        &client,
        &b,
        Method::GET,
        &path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(state["started_at"], start);
    assert!(
        state["participants"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["session_uid"] == new.to_string())
    );
    assert!(
        !other
            .live_page(&member.0, 0)
            .await
            .unwrap()
            .messages
            .iter()
            .any(|m| m["type"] == "call.signal"),
        "old recipient session cannot receive replay after replacement"
    );
    let mut signal = signal();
    signal["recipient_session_uid"] = json!(new);
    // Fail the transaction after the private signal row is inserted. Neither
    // signaling nor its event may be partially published.
    query("CREATE FUNCTION mx_workspace.test_signal_failure() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.kind='call.signal' THEN RAISE EXCEPTION 'injected signal publication failure'; END IF; RETURN NEW; END $$").execute(&owner.pool).await.unwrap();
    query("CREATE TRIGGER test_signal_failure BEFORE INSERT ON mx_workspace.events FOR EACH ROW EXECUTE FUNCTION mx_workspace.test_signal_failure()").execute(&owner.pool).await.unwrap();
    let before = scalar(&db, "SELECT count(*) FROM mx_workspace.call_signals").await;
    call(
        &client,
        &a,
        Method::POST,
        &format!("{path}/signal"),
        Some(token),
        signal.clone(),
        StatusCode::INTERNAL_SERVER_ERROR,
    )
    .await;
    assert_eq!(
        before,
        scalar(&db, "SELECT count(*) FROM mx_workspace.call_signals").await
    );
    query("DROP TRIGGER test_signal_failure ON mx_workspace.events")
        .execute(&owner.pool)
        .await
        .unwrap();
    call(
        &client,
        &b,
        Method::POST,
        &format!("{path}/signal"),
        Some(token),
        signal.clone(),
        StatusCode::ACCEPTED,
    )
    .await;
    publish(&db).await;
    query("UPDATE mx_workspace.call_signals SET expires_at=clock_timestamp()-interval '1 second'")
        .execute(&owner.pool)
        .await
        .unwrap();
    assert!(
        !db.live_page(&member.0, 0)
            .await
            .unwrap()
            .messages
            .iter()
            .any(|m| m["type"] == "call.signal")
    );
    other.reap_calls().await.unwrap();
    assert_eq!(
        scalar(&db, "SELECT count(*) FROM mx_workspace.call_signals").await,
        0
    );
    let mut oversized = signal.clone();
    oversized["data"] = json!({"sdp":"x".repeat(crate::api::calls::MAX_SIGNAL_BYTES+1)});
    call(
        &client,
        &a,
        Method::POST,
        &format!("{path}/signal"),
        Some(token),
        oversized,
        StatusCode::PAYLOAD_TOO_LARGE,
    )
    .await;
    // Membership removal and call eviction are one transaction. The removed
    // account receives only its own departure, never later private signaling.
    call(
        &client,
        &b,
        Method::DELETE,
        &format!(
            "/mx/v1/collaboration/channels/{channel}/members/{}",
            member.0.uid
        ),
        Some(token),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    assert_eq!(other.active_call_participant_count().await.unwrap(), 1);
    publish(&other).await;
    let page = db.live_page(&member.0, 0).await.unwrap();
    assert!(
        page.messages
            .iter()
            .any(|m| m["type"] == "call.participant.left"
                && m["payload"]["user_uid"] == member.0.uid)
    );
    assert!(
        !page
            .messages
            .iter()
            .any(|m| m["type"] == "call.signal" || m["type"] == "call.started")
    );
    call(
        &client,
        &a,
        Method::GET,
        &path,
        Some(&member.1),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        &format!("{path}/signal"),
        Some(token),
        signal,
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &a,
        Method::DELETE,
        &format!("{path}?session_uid={new}"),
        Some(&member.1),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    // A burst may fill the configured call, but may never exceed it. Separate
    // routers/pools use the same channel lock and room state.
    let group=call(&client,&a,Method::POST,"/mx/v1/collaboration/channels",Some(token),json!({"name":"Bounded shared room","kind":"group","member_uids":people[..16].iter().map(|p|p.0.uid.clone()).collect::<Vec<_>>()}),StatusCode::CREATED).await;
    let bounded = group["uid"].as_str().unwrap();
    let bounded_path = format!("/mx/v1/collaboration/channels/{bounded}/call");
    let mut joins = tokio::task::JoinSet::new();
    for (i, (_, t)) in people[..16].iter().enumerate() {
        let c = client.clone();
        let base = if i % 2 == 0 { a.clone() } else { b.clone() };
        let path = bounded_path.clone();
        let t = t.clone();
        joins.spawn(async move {
            c.post(format!("{base}{path}"))
                .bearer_auth(t)
                .json(&json!({"mode":"voice","session_uid":Uuid::new_v4().to_string()}))
                .send()
                .await
                .unwrap()
                .status()
        });
    }
    let mut accepted = 0;
    while let Some(r) = joins.join_next().await {
        let code = r.unwrap();
        assert!(
            code == StatusCode::OK || code == StatusCode::CONFLICT,
            "unexpected concurrent join status {code}"
        );
        accepted += usize::from(code == StatusCode::OK);
    }
    let maximum = crate::config::load_config::CONFIG.webrtc.max_participants;
    assert_eq!(accepted, maximum);
    let reopened = Database::connect(&cfg()).await.unwrap();
    reopened.verify_schema().await.unwrap();
    let state = reopened.call_state(&admin, bounded).await.unwrap();
    assert_eq!(state["participants"].as_array().unwrap().len(), maximum);
    assert_eq!(
        reopened.active_call_participant_count().await.unwrap(),
        maximum as i64 + 1
    );
    // Current account authority invalidates a stored participation immediately.
    let first = &state["participants"][0];
    let expired_user = first["user_uid"].as_str().unwrap();
    query("UPDATE mx_workspace.users SET auth_version=auth_version+1 WHERE uid=$1")
        .bind(expired_user)
        .execute(&owner.pool)
        .await
        .unwrap();
    let revoked = people.iter().find(|(c, _)| c.uid == expired_user).unwrap();
    call(
        &client,
        &a,
        Method::GET,
        &bounded_path,
        Some(&revoked.1),
        Value::Null,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    assert_eq!(
        db.active_call_participant_count().await.unwrap(),
        maximum as i64
    );
    // Independent reapers cannot publish duplicate endings; late replay of an
    // ended generation must not end a newly joined room.
    query("UPDATE mx_workspace.call_participants SET expires_at=clock_timestamp()-interval '1 second'").execute(&owner.pool).await.unwrap();
    let (x, y) = tokio::join!(db.reap_calls(), other.reap_calls());
    x.unwrap();
    y.unwrap();
    assert_eq!(db.active_call_participant_count().await.unwrap(), 0);
    assert_eq!(
        scalar(&db, "SELECT count(*) FROM mx_workspace.call_rooms").await,
        0
    );
    let ended:i64=query("SELECT count(*) FROM mx_workspace.events WHERE kind='call.ended' AND recipient_uid=$1 AND payload->>'channel_uid'=$2").bind(&admin.uid).bind(bounded).fetch_one(&db.pool).await.unwrap().try_get(0).unwrap();
    assert_eq!(ended, 1);
    call(
        &client,
        &b,
        Method::POST,
        &bounded_path,
        Some(token),
        json!({"mode":"video","session_uid":Uuid::new_v4().to_string()}),
        StatusCode::OK,
    )
    .await;
    publish(&db).await;
    assert!(
        !other
            .live_page(&admin, 0)
            .await
            .unwrap()
            .messages
            .iter()
            .any(|m| m["type"] == "call.ended" && m["payload"]["channel_uid"] == bounded)
    );
    let listed = call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/collaboration/calls",
        Some(&outsider.1),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(listed["calls"].as_array().unwrap().is_empty());
    assert!(crate::origin::server_gate().is_err());
    let _ = stop_a.send(());
    let _ = stop_b.send(());
    task_a.await.unwrap();
    task_b.await.unwrap();
    reopened.close().await;
    other.close().await;
    db.close().await;
    owner.close().await;
    println!(
        "Native calls: two DML-only pools/routers, stale-session fencing, private bounded/expiring signals, rollback, membership/account revocation, concurrent configured-capacity admission, reopened-pool state and bounded concurrent reapers passed. Database retained: {name}. Media/browser/full-workspace qualification remains held."
    );
}
