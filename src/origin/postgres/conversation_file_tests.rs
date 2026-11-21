//! Real native bytes and current PostgreSQL authority, not mock storage.
use super::{
    file_tests::nodes,
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
    *,
};
use crate::middleware::auth::Claims;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use sqlx_core::row::Row;
use uuid::Uuid;

async fn upload(
    c: &Client,
    base: &str,
    message: &str,
    token: &str,
    op: Uuid,
    name: &str,
    bytes: &[u8],
    expected: StatusCode,
) -> Value {
    let mut body=format!("--chat-boundary\r\nContent-Disposition: form-data; name=\"operation_uid\"\r\n\r\n{op}\r\n--chat-boundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n--chat-boundary--\r\n");
    let r = c
        .post(format!(
            "{base}/mx/v1/collaboration/messages/{message}/files"
        ))
        .bearer_auth(token)
        .header(
            "content-type",
            "multipart/form-data; boundary=chat-boundary",
        )
        .body(body)
        .send()
        .await
        .unwrap();
    let status = r.status();
    let text = r.text().await.unwrap();
    assert_eq!(status, expected, "{text}");
    serde_json::from_str(&text).unwrap()
}
async fn deliver(db: &Database) {
    for _ in 0..3000 {
        if !db.deliver_notification_batch().await.unwrap() {
            let count: i64 = query("SELECT count(*) FROM mx_workspace.notification_jobs")
                .fetch_one(&db.pool)
                .await
                .unwrap()
                .try_get(0)
                .unwrap();
            assert_eq!(count, 0, "backed-off jobs are not completed delivery");
            return;
        }
    }
    panic!("fixture delivery did not drain");
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated PostgreSQL, two native N1 owners and HTTP identities"]
async fn real_postgres_conversation_native_files_hundred_members_replay_revocation_and_read_order()
{
    native_chat_files_case(100).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "focused file correctness diagnostic; NOT 100-user qualification"]
async fn real_postgres_conversation_native_file_correctness() {
    native_chat_files_case(1).await;
}
async fn native_chat_files_case(users: usize) {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("litiaina_mx_origin::origin=warn")
        .with_ansi(false)
        .try_init();
    let root = fixture_root();
    assert_eq!(
        std::env::var("MX_ORIGIN_PG_N1_TEST_CONFIRM").unwrap(),
        "two-disposable-native-owners"
    );
    let (owner, name) = fresh(&root, "chatfiles").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_chatfiles_{}", Uuid::new_v4().simple());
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
    nodes(&db).await;
    let (a, sa, ta) = api(db.clone()).await;
    let (b, sb, tb) = api(other.clone()).await;
    let c = Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .unwrap();
    let password = "Origin native chat file fixture password";
    call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&std::env::var("AUTH_KEYS").unwrap()),
        json!({"email":"admin@chatfiles.test","name":"Admin","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let auth = login(
        &c,
        &a,
        "admin@chatfiles.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let admin = auth["access_token"].as_str().unwrap().to_owned();
    let admin_uid = auth["uid"].as_str().unwrap().to_owned();
    let root_claims = Claims {
        uid: admin_uid.clone(),
        email: "admin@chatfiles.test".into(),
        access_level: 0,
        auth_version: 1,
        token_kind: "access".into(),
        exp: (chrono::Utc::now().timestamp() + 3600) as usize,
    };
    let mut identities = vec![(root_claims.clone(), admin.clone())];
    let mut tx = owner.pool.begin().await.unwrap();
    for n in 1..=100 {
        let uid = Uuid::new_v4().to_string();
        let email = format!("person-{n}@chatfiles.test");
        query("INSERT INTO mx_workspace.users(uid,email,name,password_hash,access_level,created_at) SELECT $1,$2,$3,password_hash,3,0 FROM mx_workspace.users WHERE uid=$4").bind(&uid).bind(&email).bind(format!("Member {n}")).bind(&admin_uid).execute(&mut *tx).await.unwrap();
        // Viewer accounts still have Collaboration attachment rights as channel
        // members; do not incorrectly require module record-write permission.
        let claims = Claims {
            uid,
            email,
            access_level: 3,
            auth_version: 1,
            token_kind: "access".into(),
            exp: root_claims.exp,
        };
        let token = jsonwebtoken::encode(
            &jsonwebtoken::Header::default(),
            &claims,
            &jsonwebtoken::EncodingKey::from_secret(
                std::env::var("JWT_SECRET").unwrap().as_bytes(),
            ),
        )
        .unwrap();
        identities.push((claims, token));
    }
    tx.commit().await.unwrap();
    let outsider = identities.pop().unwrap();
    let group=call(&c,&a,Method::POST,"/mx/v1/collaboration/channels",Some(&admin),json!({"name":"Native file group","kind":"group","member_uids":identities.iter().map(|(u,_)|u.uid.clone()).collect::<Vec<_>>()}),StatusCode::CREATED).await;
    let channel = group["uid"].as_str().unwrap();
    let channel_path = format!("/mx/v1/collaboration/channels/{channel}");
    let m = call(
        &c,
        &a,
        Method::POST,
        &format!("{channel_path}/messages"),
        Some(&admin),
        json!({"body":"Shared file context"}),
        StatusCode::CREATED,
    )
    .await;
    let message = m["uid"].as_str().unwrap();
    upload(
        &c,
        &a,
        message,
        &outsider.1,
        Uuid::new_v4(),
        "denied.bin",
        b"denied",
        StatusCode::FORBIDDEN,
    )
    .await;
    let op = Uuid::new_v4();
    let bytes: Vec<u8> = (0..70001).map(|n| (n % 251) as u8).collect();
    let saved = upload(
        &c,
        &a,
        message,
        &identities[1].1,
        op,
        "file.bin",
        &bytes,
        StatusCode::CREATED,
    )
    .await;
    let uid = saved["file"]["uid"].as_str().unwrap();
    let path = format!("/mx/v1/collaboration/files/{uid}");
    assert!(!saved.to_string().contains("N1A1."));
    assert_eq!(
        upload(
            &c,
            &b,
            message,
            &identities[1].1,
            op,
            "file.bin",
            &bytes,
            StatusCode::CREATED
        )
        .await["file"]["uid"],
        uid
    );
    upload(
        &c,
        &b,
        message,
        &identities[1].1,
        op,
        "file.bin",
        b"changed",
        StatusCode::CONFLICT,
    )
    .await;
    let mut changed = bytes.clone();
    changed[0] ^= 1;
    upload(
        &c,
        &b,
        message,
        &identities[1].1,
        op,
        "file.bin",
        &changed,
        StatusCode::CONFLICT,
    )
    .await;
    let file = |base: &str, suffix: &str| format!("{base}{path}/{suffix}");
    let result = c
        .get(file(&b, "download"))
        .bearer_auth(&admin)
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::OK);
    assert_eq!(result.bytes().await.unwrap().as_ref(), bytes);
    let result = c
        .get(file(&a, "download"))
        .bearer_auth(&admin)
        .header("range", "bytes=137-701")
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(result.headers()["content-range"], "bytes 137-701/70001");
    assert_eq!(result.bytes().await.unwrap().as_ref(), &bytes[137..702]);
    let result = c
        .get(file(&b, "preview"))
        .bearer_auth(&admin)
        .header("range", "bytes=-7")
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::PARTIAL_CONTENT);
    assert!(
        result.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .starts_with("inline;")
    );
    assert_eq!(
        result.bytes().await.unwrap().as_ref(),
        &bytes[bytes.len() - 7..]
    );
    let result = c
        .get(file(&b, "download"))
        .bearer_auth(&admin)
        .header("range", "bytes=999999-")
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    let ticket = call(
        &c,
        &a,
        Method::POST,
        &format!("{path}/preview-ticket"),
        Some(&identities[1].1),
        Value::Null,
        StatusCode::CREATED,
    )
    .await;
    let url = ticket["url"].as_str().unwrap();
    let result = c.get(format!("{b}{url}")).send().await.unwrap();
    assert_eq!(result.status(), StatusCode::OK);
    assert_eq!(result.bytes().await.unwrap().as_ref(), bytes);
    // Context read before delayed file delivery must settle it as read.
    call(
        &c,
        &b,
        Method::POST,
        &format!("{channel_path}/read"),
        Some(&admin),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    deliver(&db).await;
    let read = call(
        &c,
        &b,
        Method::GET,
        "/mx/v1/notifications?unread_only=true",
        Some(&admin),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(read["unread"], 0);
    // A NEW file on the OLD, already-read message must still alert.
    let empty = upload(
        &c,
        &b,
        message,
        &identities[1].1,
        Uuid::new_v4(),
        "empty.bin",
        b"",
        StatusCode::CREATED,
    )
    .await;
    let result = c
        .get(format!(
            "{a}/mx/v1/collaboration/files/{}/download",
            empty["file"]["uid"].as_str().unwrap()
        ))
        .bearer_auth(&admin)
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::OK);
    assert!(result.bytes().await.unwrap().is_empty());
    deliver(&other).await;
    let unread = call(
        &c,
        &b,
        Method::GET,
        "/mx/v1/notifications?unread_only=true",
        Some(&admin),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        unread["unread"], 1,
        "new file must not inherit its old message read watermark"
    );
    call(
        &c,
        &b,
        Method::POST,
        &format!("{channel_path}/read"),
        Some(&admin),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    // Native bytes can finish while the business metadata transaction fails.
    // Replay MUST reuse that exact immutable native object, not allocate anew.
    sqlx_core::raw_sql::raw_sql("CREATE FUNCTION mx_workspace.reject_file_notice() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.kind='file.notice' THEN RAISE EXCEPTION 'injected file notice failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER fixture_file_notice BEFORE INSERT ON mx_workspace.events FOR EACH ROW EXECUTE FUNCTION mx_workspace.reject_file_notice();").execute(&owner.pool).await.unwrap();
    let rollback = Uuid::new_v4();
    upload(
        &c,
        &a,
        message,
        &identities[2].1,
        rollback,
        "rollback.bin",
        b"retained native bytes",
        StatusCode::INTERNAL_SERVER_ERROR,
    )
    .await;
    let object:Uuid=query("SELECT o.uid FROM mx_origin.objects o JOIN mx_workspace.message_file_uploads u ON u.operation_uid=o.operation_uid WHERE u.operation_uid=$1 AND o.state='ready' AND NOT u.published").bind(rollback).fetch_one(&owner.pool).await.unwrap().try_get(0).unwrap();
    let retained:i64=query("SELECT count(*) FROM mx_origin.object_references WHERE object_uid=$1 AND owner_kind='workspace_upload'").bind(object).fetch_one(&owner.pool).await.unwrap().try_get(0).unwrap();
    assert_eq!(retained, 1);
    sqlx_core::raw_sql::raw_sql("DROP TRIGGER fixture_file_notice ON mx_workspace.events; DROP FUNCTION mx_workspace.reject_file_notice();").execute(&owner.pool).await.unwrap();
    call(
        &c,
        &a,
        Method::DELETE,
        &format!("{channel_path}/members/{}", identities[2].0.uid),
        Some(&admin),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    upload(
        &c,
        &b,
        message,
        &identities[2].1,
        rollback,
        "rollback.bin",
        b"retained native bytes",
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &c,
        &a,
        Method::POST,
        &format!("{channel_path}/members"),
        Some(&admin),
        json!({"user_uid":identities[2].0.uid,"role":"member"}),
        StatusCode::OK,
    )
    .await;
    let retry = upload(
        &c,
        &b,
        message,
        &identities[2].1,
        rollback,
        "rollback.bin",
        b"retained native bytes",
        StatusCode::CREATED,
    )
    .await;
    let reused: Uuid = query("SELECT object_uid FROM mx_workspace.message_files WHERE uid=$1")
        .bind(retry["file"]["uid"].as_str().unwrap())
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap();
    assert_eq!(reused, object);
    // Ticket identity is shared, but membership and auth version stay current.
    call(
        &c,
        &a,
        Method::DELETE,
        &format!("{channel_path}/members/{}", identities[1].0.uid),
        Some(&admin),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    assert_eq!(
        c.get(format!("{b}{url}")).send().await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    call(
        &c,
        &a,
        Method::POST,
        &format!("{channel_path}/members"),
        Some(&admin),
        json!({"user_uid":identities[1].0.uid,"role":"member"}),
        StatusCode::OK,
    )
    .await;
    query("UPDATE mx_workspace.users SET auth_version=auth_version+1 WHERE uid=$1")
        .bind(&identities[1].0.uid)
        .execute(&owner.pool)
        .await
        .unwrap();
    assert_eq!(
        c.get(format!("{b}{url}")).send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    // Only a fresh, current identity may participate after credential revocation.
    identities[1].0.auth_version += 1;
    identities[1].1 = jsonwebtoken::encode(
        &jsonwebtoken::Header::default(),
        &identities[1].0,
        &jsonwebtoken::EncodingKey::from_secret(std::env::var("JWT_SECRET").unwrap().as_bytes()),
    )
    .unwrap();
    // Independent file admissions coexist, but still fence membership and
    // message mutations. These bounded lock checks precede load measurement.
    let mut guarded = db.pool.begin().await.unwrap();
    conversation_messages::selected_message_for_file(&mut guarded, &identities[0].0, message)
        .await
        .unwrap();
    let mut concurrent = other.pool.begin().await.unwrap();
    query("SET LOCAL lock_timeout='200ms'")
        .execute(&mut *concurrent)
        .await
        .unwrap();
    conversation_messages::selected_message_for_file(&mut concurrent, &identities[0].0, message)
        .await
        .unwrap();
    let mut exclusive = other.pool.begin().await.unwrap();
    query("SET LOCAL lock_timeout='100ms'")
        .execute(&mut *exclusive)
        .await
        .unwrap();
    assert!(
        matches!(conversation_messages::selected_message(&mut exclusive,&identities[0].0,message,true).await,Err(Error::Database(code)) if code=="55P03")
    );
    exclusive.rollback().await.unwrap();
    concurrent.rollback().await.unwrap();
    guarded.rollback().await.unwrap();
    let mut exclusive = other.pool.begin().await.unwrap();
    conversation_messages::selected_message(&mut exclusive, &identities[0].0, message, true)
        .await
        .unwrap();
    exclusive.rollback().await.unwrap();
    // No compilation, DDL, artificial pacing or retries in this measured phase.
    db.refresh_native_health().await.unwrap();
    let start = std::time::Instant::now();
    let mut tasks = tokio::task::JoinSet::new();
    for (n, (_, token)) in identities.iter().take(users).enumerate() {
        let c = c.clone();
        let base = if n % 2 == 0 { a.clone() } else { b.clone() };
        let target = if n % 2 == 0 { b.clone() } else { a.clone() };
        let message = message.to_owned();
        let token = token.clone();
        tasks.spawn(async move {
            let bytes: Vec<u8> = (0..16384).map(|v| ((v + n) % 251) as u8).collect();
            let saved = upload(
                &c,
                &base,
                &message,
                &token,
                Uuid::new_v4(),
                &format!("load-{n}.bin"),
                &bytes,
                StatusCode::CREATED,
            )
            .await;
            let uid = saved["file"]["uid"].as_str().unwrap();
            let result = c
                .get(format!("{target}/mx/v1/collaboration/files/{uid}/download"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap();
            assert_eq!(result.status(), StatusCode::OK);
            assert_eq!(result.bytes().await.unwrap().as_ref(), bytes);
        });
    }
    let mut failures = Vec::new();
    while let Some(result) = tasks.join_next().await {
        if let Err(e) = result {
            failures.push(e.to_string());
        }
    }
    assert!(
        failures.is_empty(),
        "All admitted workers joined; {} failed: {failures:?}",
        failures.len()
    );
    let elapsed = start.elapsed();
    let count: i64 = query("SELECT count(*) FROM mx_workspace.message_files WHERE message_uid=$1")
        .bind(message)
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap();
    assert_eq!(count, 3 + users as i64);
    let pending: i64 =
        query("SELECT count(*) FROM mx_workspace.message_file_uploads WHERE NOT published")
            .fetch_one(&owner.pool)
            .await
            .unwrap()
            .try_get(0)
            .unwrap();
    assert_eq!(pending, 0);
    let pins: i64 = query("SELECT count(*) FROM mx_origin.retention_pins")
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap();
    assert_eq!(pins, 0);
    let list = call(
        &c,
        &b,
        Method::GET,
        &format!("{channel_path}/files?limit=100"),
        Some(&admin),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(list["total"], 3 + users as i64);
    // Deleting a message removes access, not another owner's retained bytes.
    call(
        &c,
        &b,
        Method::DELETE,
        &format!("/mx/v1/collaboration/messages/{message}"),
        Some(&admin),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    assert_eq!(
        c.get(file(&a, "download"))
            .bearer_auth(&admin)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    deliver(&db).await;
    let hidden = call(
        &c,
        &b,
        Method::GET,
        "/mx/v1/notifications",
        Some(&outsider.1),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(hidden["unread"], 0);
    eprintln!(
        "Origin native Collaboration files: {users} distinct members upload and exact-byte download through two HTTP routers/DML pools and two native owners in {elapsed:?}; exact replay, changed-source conflict, zero-byte files, ranges/preview, cross-instance tickets, revocation, durable publication rollback/recovery, old-message/new-file read ordering and tombstone access passed. Retained {name}. A run below 100 is correctness only. Not browser, separate-process or whole-workspace qualification. N1 engine identity requires independent build/launch evidence."
    );
    sa.send(()).unwrap();
    sb.send(()).unwrap();
    ta.await.unwrap();
    tb.await.unwrap();
    db.close().await;
    other.close().await;
    owner.close().await;
}
