//! Real two-pool HTTP scenarios. Fixture-signed identities are not a browser
//! or password-login capacity claim; that boundary has a separate native test.
use super::{
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
    *,
};
use crate::middleware::auth::Claims;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use sqlx_core::row::Row;
use std::collections::BTreeSet;
use uuid::Uuid;

fn signed(claims: &Claims) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::default(),
        claims,
        &jsonwebtoken::EncodingKey::from_secret(std::env::var("JWT_SECRET").unwrap().as_bytes()),
    )
    .unwrap()
}
async fn deliver(db: &Database) {
    for _ in 0..2000 {
        if !db.deliver_notification_batch().await.unwrap() {
            let pending: i64 = query("SELECT count(*) FROM mx_workspace.notification_jobs")
                .fetch_one(&db.pool)
                .await
                .unwrap()
                .try_get(0)
                .unwrap();
            assert_eq!(
                pending, 0,
                "failed/backed-off delivery work must not be mistaken for a drained queue"
            );
            return;
        }
    }
    panic!("bounded fixture delivery did not drain");
}
async fn publish(db: &Database) {
    while db.publish_live_batch().await.unwrap() {}
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated PostgreSQL and HTTP identities"]
async fn real_postgres_conversations_messages_permissions_recovery_and_hundred_senders() {
    let root = fixture_root();
    let (owner, name) = fresh(&root, "conversations").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_chat_{}", Uuid::new_v4().simple());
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
    let password = "Origin conversation test password 2026";
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&std::env::var("AUTH_KEYS").unwrap()),
        json!({"email":"admin@conversations.test","name":"Admin","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let auth = login(
        &client,
        &a,
        "admin@conversations.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let root_token = auth["access_token"].as_str().unwrap();
    let root_uid = auth["uid"].as_str().unwrap().to_owned();
    let root_claims = Claims {
        uid: root_uid.clone(),
        email: "admin@conversations.test".into(),
        access_level: 0,
        auth_version: 1,
        token_kind: "access".into(),
        exp: (chrono::Utc::now().timestamp() + 3600) as usize,
    };
    let mut identities = vec![(root_claims.clone(), root_token.to_owned())];
    let mut tx = owner.pool.begin().await.unwrap();
    for n in 1..=100 {
        let uid = Uuid::new_v4().to_string();
        let email = format!("person-{n}@conversations.test");
        query("INSERT INTO mx_workspace.users(uid,email,name,password_hash,access_level,created_at) SELECT $1,$2,$3,password_hash,2,0 FROM mx_workspace.users WHERE uid=$4")
            .bind(&uid).bind(&email).bind(format!("Person {n:03}")).bind(&root_uid).execute(&mut *tx).await.unwrap();
        let claims = Claims {
            uid,
            email,
            access_level: 2,
            auth_version: 1,
            token_kind: "access".into(),
            exp: root_claims.exp,
        };
        let token = signed(&claims);
        identities.push((claims, token));
    }
    tx.commit().await.unwrap();
    let outsider = identities.pop().unwrap();
    assert_eq!(identities.len(), 100);
    let staff = identities[1].clone();
    let staff2 = identities[2].clone();
    let selected: Vec<String> = identities.iter().map(|(c, _)| c.uid.clone()).collect();
    let group=call(&client,&a,Method::POST,"/mx/v1/collaboration/channels",Some(root_token),json!({"name":"Native group","kind":"group","description":"Fixture only","member_uids":selected}),StatusCode::CREATED).await;
    let channel = group["uid"].as_str().unwrap().to_owned();
    let path = format!("/mx/v1/collaboration/channels/{channel}");
    let people = call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/collaboration/people?q=Person%20001&limit=1",
        Some(root_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(people["people"].as_array().unwrap().len(), 1);
    assert_eq!(people["has_more"], false);
    let members = call(
        &client,
        &b,
        Method::GET,
        &format!("{path}/members"),
        Some(root_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(members["members"].as_array().unwrap().len(), 100);
    call(
        &client,
        &a,
        Method::GET,
        &format!("{path}/messages"),
        Some(&outsider.1),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    // A member cannot rename a group or assign themselves administrative roles.
    call(
        &client,
        &a,
        Method::PUT,
        &path,
        Some(&staff.1),
        json!({"name":"Denied"}),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        &format!("{path}/members"),
        Some(&staff.1),
        json!({"user_uid":staff.0.uid,"role":"owner"}),
        StatusCode::FORBIDDEN,
    )
    .await;
    // Every sender starts at once against the SAME group through two routers.
    // The payload includes a real mention; fan-out is durable and page bounded.
    let mut tasks = tokio::task::JoinSet::new();
    let mut operations = Vec::new();
    let start = std::time::Instant::now();
    for (n, (_, token)) in identities.iter().enumerate() {
        let client = client.clone();
        let base = if n % 2 == 0 { a.clone() } else { b.clone() };
        let route = format!("{path}/messages");
        let token = token.clone();
        let op = Uuid::new_v4().to_string();
        operations.push(op.clone());
        let mentions = vec![staff.0.uid.clone()];
        tasks.spawn(async move {
            call(&client,&base,Method::POST,&route,Some(&token),json!({"body":format!("Message {n:03}"),"mention_uids":mentions,"operation_uid":op}),StatusCode::CREATED).await
        });
    }
    let mut messages = BTreeSet::new();
    while let Some(r) = tasks.join_next().await {
        let r = r.unwrap();
        assert!(messages.insert(r["uid"].as_str().unwrap().to_owned()));
    }
    let concurrent = start.elapsed();
    assert_eq!(messages.len(), 100);
    let page = call(
        &client,
        &b,
        Method::GET,
        &format!("{path}/messages"),
        Some(root_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let rows = page["messages"].as_array().unwrap();
    assert_eq!(rows.len(), 100);
    assert_eq!(page["has_more"], false);
    assert_eq!(
        rows.iter()
            .map(|v| v["sequence"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        (1..=100).collect::<Vec<_>>()
    );
    let replay = call(
        &client,
        &a,
        Method::POST,
        &format!("{path}/messages"),
        Some(root_token),
        json!({"body":"Message 000","mention_uids":[staff.0.uid],"operation_uid":operations[0]}),
        StatusCode::OK,
    )
    .await;
    assert!(messages.contains(replay["uid"].as_str().unwrap()));
    call(
        &client,
        &b,
        Method::POST,
        &format!("{path}/messages"),
        Some(root_token),
        json!({"body":"Changed replay","mention_uids":[staff.0.uid],"operation_uid":operations[0]}),
        StatusCode::CONFLICT,
    )
    .await;
    let root_message = replay["uid"].as_str().unwrap();
    // Current exact context read receipts cover queued-but-not-yet-delivered
    // notices. They must not reappear as unread/desktop alerts after delivery.
    call(
        &client,
        &b,
        Method::POST,
        &format!("{path}/read"),
        Some(&staff.1),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    deliver(&db).await;
    let inbox = call(
        &client,
        &a,
        Method::GET,
        "/mx/v1/notifications?limit=100",
        Some(&staff.1),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(inbox["unread"], 0);
    assert_eq!(inbox["notifications"].as_array().unwrap().len(), 99);
    assert!(
        inbox["notifications"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| !n["read_at"].is_null())
    );
    assert!(
        inbox["notifications"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["kind"] == "mention.created")
    );
    let channels = call(
        &client,
        &a,
        Method::GET,
        "/mx/v1/collaboration/channels",
        Some(&staff.1),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(channels["channels"][0]["unread_count"], 0);
    // The message transaction must roll back its sequence, receipt and event
    // together when a delivery intent cannot be stored.
    query("CREATE FUNCTION mx_workspace.test_chat_failure() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.kind='message.notice' THEN RAISE EXCEPTION 'injected conversation intent failure'; END IF; RETURN NEW; END $$").execute(&owner.pool).await.unwrap();
    query("CREATE TRIGGER test_chat_failure BEFORE INSERT ON mx_workspace.events FOR EACH ROW EXECUTE FUNCTION mx_workspace.test_chat_failure()").execute(&owner.pool).await.unwrap();
    let retry = Uuid::new_v4().to_string();
    call(
        &client,
        &a,
        Method::POST,
        &format!("{path}/messages"),
        Some(&staff2.1),
        json!({"body":"Retry original","operation_uid":retry}),
        StatusCode::INTERNAL_SERVER_ERROR,
    )
    .await;
    let sequence: i64 = query("SELECT sequence FROM mx_workspace.channels WHERE uid=$1")
        .bind(&channel)
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap();
    assert_eq!(sequence, 100);
    query("DROP TRIGGER test_chat_failure ON mx_workspace.events")
        .execute(&owner.pool)
        .await
        .unwrap();
    let recovered = call(
        &client,
        &b,
        Method::POST,
        &format!("{path}/messages"),
        Some(&staff2.1),
        json!({"body":"Retry original","operation_uid":retry}),
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(recovered["message"]["sequence"], 101);
    // Existing edit/moderator/reaction/pin rules are preserved.
    call(
        &client,
        &a,
        Method::PUT,
        &format!("/mx/v1/collaboration/messages/{root_message}"),
        Some(&staff.1),
        json!({"body":"Denied edit"}),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &format!("/mx/v1/collaboration/messages/{root_message}/pin"),
        Some(&staff.1),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &b,
        Method::PUT,
        &format!("/mx/v1/collaboration/messages/{root_message}/pin"),
        Some(root_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &b,
        Method::POST,
        &format!("/mx/v1/collaboration/messages/{root_message}/reactions"),
        Some(&staff.1),
        json!({"emoji":"unsupported"}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let reaction = call(
        &client,
        &b,
        Method::POST,
        &format!("/mx/v1/collaboration/messages/{root_message}/reactions"),
        Some(&staff.1),
        json!({"emoji":"👍"}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        reaction["message"]["reactions"][0]["users"][0]["uid"],
        staff.0.uid
    );
    let reply = call(
        &client,
        &a,
        Method::POST,
        &format!("{path}/messages"),
        Some(&staff.1),
        json!({"body":"Reply evidence","reply_to_uid":root_message}),
        StatusCode::CREATED,
    )
    .await;
    call(
        &client,
        &a,
        Method::DELETE,
        &format!("/mx/v1/collaboration/messages/{root_message}"),
        Some(root_token),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    let page = call(
        &client,
        &b,
        Method::GET,
        &format!("{path}/messages"),
        Some(&staff.1),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let child = page["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["uid"] == reply["uid"])
        .unwrap();
    assert_eq!(child["reply_preview"]["body"], "");
    assert!(!child["reply_preview"]["deleted_at"].is_null());
    assert!(
        page["pinned_messages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["uid"] != root_message)
    );
    let found = call(
        &client,
        &b,
        Method::GET,
        &format!("{path}/search?q=Reply%20evidence"),
        Some(root_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(found["messages"].as_array().unwrap().len(), 1);
    let older = call(
        &client,
        &a,
        Method::GET,
        &format!("{path}/messages?before=50"),
        Some(root_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(older["messages"].as_array().unwrap().len(), 49);
    // Concurrent direct-chat opens must find the same pair-owned conversation.
    let mut direct_tasks = tokio::task::JoinSet::new();
    for n in 0..20 {
        let c = client.clone();
        let base = if n % 2 == 0 { a.clone() } else { b.clone() };
        let token = root_token.to_owned();
        let other = staff.0.uid.clone();
        direct_tasks.spawn(async move {
            let r = c
                .post(format!("{base}/mx/v1/collaboration/direct"))
                .bearer_auth(token)
                .json(&json!({"user_uid":other}))
                .send()
                .await
                .unwrap();
            assert!(matches!(r.status(), StatusCode::OK | StatusCode::CREATED));
            r.json::<Value>().await.unwrap()
        });
    }
    let mut directs = BTreeSet::new();
    while let Some(r) = direct_tasks.join_next().await {
        directs.insert(r.unwrap()["uid"].as_str().unwrap().to_owned());
    }
    assert_eq!(directs.len(), 1);
    let direct = directs.into_iter().next().unwrap();
    call(
        &client,
        &b,
        Method::POST,
        &format!("/mx/v1/collaboration/channels/{direct}/members"),
        Some(root_token),
        json!({"user_uid":staff2.0.uid}),
        StatusCode::FORBIDDEN,
    )
    .await;
    // Linked cards resolve with each reader's CURRENT creator/field/module
    // scope, not the sender's label or a cached message snapshot.
    let module = call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/admin/modules",
        Some(root_token),
        json!({"name":"Conversation record context","config":{"record_visibility":"creator"}}),
        StatusCode::CREATED,
    )
    .await;
    let module = module["module"]["uid"].as_str().unwrap();
    for (key, label, config) in [
        (
            "private_label",
            "Private label",
            json!({"access_scope":"administrators"}),
        ),
        ("public_ref", "Public reference", json!({})),
    ] {
        call(
            &client,
            &a,
            Method::POST,
            &format!("/mx/v1/admin/modules/{module}/fields"),
            Some(root_token),
            json!({"key":key,"label":label,"field_type":"text","config":config}),
            StatusCode::CREATED,
        )
        .await;
    }
    query("UPDATE mx_workspace.module_permissions SET can_read=true WHERE module_uid=$1 AND access_level=2").bind(module).execute(&owner.pool).await.unwrap();
    query("INSERT INTO mx_workspace.module_account_permissions(module_uid,user_uid,can_read,updated_at) VALUES($1,$2,true,0)").bind(module).bind(&staff.0.uid).execute(&owner.pool).await.unwrap();
    let record=call(&client,&a,Method::POST,&format!("/mx/v1/modules/{module}/records"),Some(root_token),json!({"values":{"private_label":"Private fixture label","public_ref":"Public fixture reference"}}),StatusCode::CREATED).await;
    let record = record["uid"].as_str().unwrap();
    let linked = call(
        &client,
        &a,
        Method::POST,
        &format!("{path}/messages"),
        Some(root_token),
        json!({"body":"Record context","record_uids":[record]}),
        StatusCode::CREATED,
    )
    .await;
    let linked_uid = linked["uid"].as_str().unwrap();
    assert_eq!(
        linked["message"]["record_links"][0]["label"],
        "Private fixture label"
    );
    let page = call(
        &client,
        &b,
        Method::GET,
        &format!("{path}/messages"),
        Some(&staff.1),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        page["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["uid"] == linked_uid)
            .unwrap()["record_links"],
        json!([])
    );
    query("UPDATE mx_workspace.modules SET config=jsonb_set(config,'{record_visibility}',$2) WHERE uid=$1").bind(module).bind(sqlx_core::types::Json(json!("module"))).execute(&owner.pool).await.unwrap();
    let page = call(
        &client,
        &a,
        Method::GET,
        &format!("{path}/messages"),
        Some(&staff.1),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let card = &page["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["uid"] == linked_uid)
        .unwrap()["record_links"][0];
    assert_eq!(card["label"], "Public fixture reference");
    assert!(!page.to_string().contains("Private fixture label"));
    query("UPDATE mx_workspace.module_account_permissions SET can_read=false WHERE module_uid=$1 AND user_uid=$2").bind(module).bind(&staff.0.uid).execute(&owner.pool).await.unwrap();
    let page = call(
        &client,
        &b,
        Method::GET,
        &format!("{path}/messages"),
        Some(&staff.1),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        page["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["uid"] == linked_uid)
            .unwrap()["record_links"],
        json!([])
    );
    // Remove a member after notices are queued. Later delivery and shared
    // replay must enforce the new membership, not the original recipient list.
    call(
        &client,
        &a,
        Method::DELETE,
        &format!("{path}/members/{}", staff2.0.uid),
        Some(root_token),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    call(
        &client,
        &b,
        Method::GET,
        &format!("{path}/messages"),
        Some(&staff2.1),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    deliver(&other).await;
    publish(&db).await;
    let mut after = 0;
    let mut seen_removed = false;
    loop {
        let page = other.live_page(&staff2.0, after).await.unwrap();
        assert!(!page.resync);
        for message in &page.messages {
            if message["payload"]["channel_uid"] == channel {
                assert_eq!(message["type"], "channel.member_removed");
                seen_removed = true;
            }
        }
        after = page.through;
        if after >= page.latest {
            break;
        }
    }
    assert!(seen_removed);
    // A leave/rejoin resets conversation receipts but must not resurrect
    // already-read notices which were pending at the original read action.
    call(
        &client,
        &a,
        Method::DELETE,
        &format!("{path}/members/{}", staff.0.uid),
        Some(&staff.1),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    call(
        &client,
        &b,
        Method::POST,
        &format!("{path}/members"),
        Some(root_token),
        json!({"user_uid":staff.0.uid,"role":"member"}),
        StatusCode::OK,
    )
    .await;
    let inbox = call(
        &client,
        &a,
        Method::GET,
        "/mx/v1/notifications?limit=100",
        Some(&staff.1),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let original_notices: Vec<_> = inbox["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| {
            n["data"]["message_uid"]
                .as_str()
                .is_some_and(|uid| messages.contains(uid))
        })
        .collect();
    assert!(original_notices.len() > 90);
    assert!(original_notices.iter().all(|n| !n["read_at"].is_null()));
    // Ownership transfer remains single-owner under concurrent attempts.
    let mut transfers = tokio::task::JoinSet::new();
    for user in [&staff.0.uid, &identities[3].0.uid] {
        let c = client.clone();
        let base = a.clone();
        let token = root_token.to_owned();
        let p = format!("{path}/members");
        let user = user.clone();
        transfers.spawn(async move {
            c.post(format!("{base}{p}"))
                .bearer_auth(token)
                .json(&json!({"user_uid":user,"role":"owner"}))
                .send()
                .await
                .unwrap()
                .status()
        });
    }
    let mut statuses = Vec::new();
    while let Some(s) = transfers.join_next().await {
        statuses.push(s.unwrap());
    }
    assert_eq!(
        statuses.iter().filter(|s| **s == StatusCode::OK).count(),
        1,
        "{statuses:?}"
    );
    assert_eq!(
        statuses
            .iter()
            .filter(|s| **s == StatusCode::FORBIDDEN)
            .count(),
        1,
        "{statuses:?}"
    );
    let owners: i64 = query(
        "SELECT count(*) FROM mx_workspace.channel_members WHERE channel_uid=$1 AND role='owner'",
    )
    .bind(&channel)
    .fetch_one(&db.pool)
    .await
    .unwrap()
    .try_get(0)
    .unwrap();
    assert_eq!(owners, 1);
    stop_a.send(()).unwrap();
    stop_b.send(()).unwrap();
    task_a.await.unwrap();
    task_b.await.unwrap();
    db.close().await;
    other.close().await;
    owner.close().await;
    println!(
        "Origin conversation metadata: 100 distinct authenticated senders to one shared group through two HTTP routers/DML pools in {concurrent:?}; exact replay/rollback/order, scoped membership/roles, context-read-before-delivery, mentions/reactions/pins/replies/deletion, direct-pair races, revoked-member inbox/live filtering and owner-transfer race passed. Retained {name}. Not native chat-file/Drive/call/browser or whole-workspace qualification."
    );
}
