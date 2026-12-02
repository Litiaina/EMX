//! Native Drive parity checks with two HTTP routers and DML-only PostgreSQL
//! pools. Real N1 bytes; no SQLite and no production data or deployment.
use super::{
    file_tests::nodes,
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
    *,
};
use crate::middleware::auth::Claims;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx_core::row::Row;
use uuid::Uuid;
fn batch_body(metadata: Value, name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut body=format!("--drive-fixture\r\nContent-Disposition: form-data; name=\"metadata\"\r\n\r\n{metadata}\r\n--drive-fixture\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: text/plain\r\n\r\n").into_bytes();
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n--drive-fixture--\r\n");
    body
}
async fn batch_file(
    c: &Client,
    base: &str,
    token: &str,
    operation: &str,
    parent: Option<&str>,
    name: &str,
    bytes: &[u8],
) -> Value {
    let body = batch_body(
        json!([{"operation_uid":operation,"parent_uid":parent}]),
        name,
        bytes,
    );
    let r = c
        .post(format!("{base}/mx/v1/drive/batch"))
        .bearer_auth(token)
        .header(
            "content-type",
            "multipart/form-data; boundary=drive-fixture",
        )
        .body(body)
        .send()
        .await
        .unwrap();
    let status = r.status();
    let text = r.text().await.unwrap();
    assert_eq!(status, StatusCode::OK, "{text}");
    serde_json::from_str(&text).unwrap()
}
fn signed(c: &Claims) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::default(),
        c,
        &jsonwebtoken::EncodingKey::from_secret(std::env::var("JWT_SECRET").unwrap().as_bytes()),
    )
    .unwrap()
}
async fn part(
    c: &Client,
    base: &str,
    token: &str,
    op: &str,
    index: u64,
    bytes: &[u8],
    expected: StatusCode,
) {
    let r = c
        .put(format!("{base}/mx/v1/drive/uploads/{op}/parts/{index}"))
        .bearer_auth(token)
        .body(bytes.to_vec())
        .send()
        .await
        .unwrap();
    let status = r.status();
    let payload = r.text().await.unwrap();
    assert_eq!(status, expected, "{payload}");
}
async fn download(c: &Client, base: &str, token: &str, item: &str, bytes: &[u8]) {
    let r = c
        .get(format!("{base}/mx/v1/drive/items/{item}/download"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.bytes().await.unwrap().as_ref(), bytes);
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated PostgreSQL, native owners and HTTP identities"]
async fn real_postgres_drive_batches_transfers_versions_public_scope_and_retention() {
    let root = fixture_root();
    let (owner, name) = fresh(&root, "drivetransfers").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_drivetransfers_{}", Uuid::new_v4().simple());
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
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .unwrap();
    let password = "Origin transfer fixture password 2026";
    call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&std::env::var("AUTH_KEYS").unwrap()),
        json!({"email":"admin@transfers.test","name":"Admin","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let admin = login(
        &c,
        &a,
        "admin@transfers.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let mut people = Vec::new();
    for label in ["owner", "recipient", "outsider"] {
        let uid = Uuid::new_v4().to_string();
        let email = format!("{label}@transfers.test");
        query("INSERT INTO mx_workspace.users(uid,email,name,password_hash,access_level,created_at) SELECT $1,$2,$3,password_hash,3,0 FROM mx_workspace.users WHERE uid=$4").bind(&uid).bind(&email).bind(label).bind(admin["uid"].as_str().unwrap()).execute(&owner.pool).await.unwrap();
        let claims = Claims {
            uid,
            email,
            access_level: 3,
            auth_version: 1,
            token_kind: "access".into(),
            exp: (chrono::Utc::now().timestamp() + 3600) as usize,
        };
        let token = signed(&claims);
        people.push((claims, token));
    }
    let (alice, at) = &people[0];
    let (bob, bt) = &people[1];
    let (_, ct) = &people[2];
    let parent = Uuid::new_v4().to_string();
    let folder = Uuid::new_v4().to_string();
    for (id, label, dest) in [
        (&parent, "Private ancestor", None),
        (&folder, "Shared documents", Some(&parent)),
    ] {
        call(
            &c,
            &a,
            Method::POST,
            "/mx/v1/drive/folders",
            Some(at),
            json!({"operation_uid":id,"name":label,"parent_uid":dest}),
            StatusCode::OK,
        )
        .await;
    }
    let op = Uuid::new_v4().to_string();
    let payload = b"Native immutable copy fixture\n";
    let first = batch_file(&c, &a, at, &op, Some(&folder), "Original.txt", payload).await;
    assert_eq!(first["results"][0]["status"], 200, "{first}");
    let file = first["results"][0]["item"].clone();
    let uid = file["uid"].as_str().unwrap();
    let replay = batch_file(&c, &b, at, &op, Some(&folder), "Original.txt", payload).await;
    assert_eq!(first, replay);
    let changed = batch_file(&c, &b, at, &op, Some(&folder), "Original.txt", b"changed").await;
    assert_eq!(changed["results"][0]["status"], 409);
    let objects = query("SELECT count(*) FROM mx_origin.objects")
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .try_get::<i64, _>(0)
        .unwrap();
    // A malformed/incomplete small batch publishes no earlier complete entry.
    let count = query("SELECT count(*) FROM mx_workspace.drive_items")
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .try_get::<i64, _>(0)
        .unwrap();
    let malformed = batch_body(
        json!([{"operation_uid":Uuid::new_v4().to_string()},{"operation_uid":Uuid::new_v4().to_string()}]),
        "Never published.txt",
        b"first",
    );
    assert_eq!(
        c.post(format!("{a}/mx/v1/drive/batch"))
            .bearer_auth(at)
            .header(
                "content-type",
                "multipart/form-data; boundary=drive-fixture"
            )
            .body(malformed)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        query("SELECT count(*) FROM mx_workspace.drive_items")
            .fetch_one(&owner.pool)
            .await
            .unwrap()
            .try_get::<i64, _>(0)
            .unwrap(),
        count
    );
    let copy_request = json!({"operation_uid":Uuid::new_v4().to_string(),"action":"copy","items":[{"uid":folder,"base_revision":1},{"uid":uid,"base_revision":1}]});
    call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/drive/transfers",
        Some(bt),
        copy_request.clone(),
        StatusCode::NOT_FOUND,
    )
    .await;
    let shared = call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/drive/items/{folder}/sharing"),
        Some(at),
        json!({"user_uid":bob.uid,"role":"viewer"}),
        StatusCode::OK,
    )
    .await;
    let channel = shared["channel_uid"].as_str().unwrap();
    let list = call(
        &c,
        &b,
        Method::GET,
        &format!("/mx/v1/drive/conversations/{channel}/items"),
        Some(bt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(list["total"], 1);
    assert_eq!(list["items"][0]["uid"], folder);
    assert!(!list.to_string().contains("Private ancestor"));
    call(
        &c,
        &b,
        Method::GET,
        &format!("/mx/v1/drive/conversations/{channel}/items"),
        Some(ct),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    let copied = call(
        &c,
        &b,
        Method::POST,
        "/mx/v1/drive/transfers",
        Some(bt),
        copy_request.clone(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(copied["items"].as_array().unwrap().len(), 1);
    let copy_root = copied["items"][0]["uid"].as_str().unwrap();
    let copy_children = call(
        &c,
        &a,
        Method::GET,
        &format!("/mx/v1/drive?parent_uid={copy_root}"),
        Some(bt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let copied_uid = copy_children["items"][0]["uid"].as_str().unwrap();
    download(&c, &a, bt, copied_uid, payload).await;
    call(
        &c,
        &a,
        Method::GET,
        &format!("/mx/v1/drive/items/{copied_uid}"),
        Some(at),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    assert_eq!(
        query("SELECT count(*) FROM mx_origin.objects")
            .fetch_one(&owner.pool)
            .await
            .unwrap()
            .try_get::<i64, _>(0)
            .unwrap(),
        objects,
        "copy must not allocate another native object"
    );
    // Restore references the selected retained bytes, adds exactly one immutable
    // version and replays its original receipt rather than restoring twice.
    let history = call(
        &c,
        &a,
        Method::GET,
        &format!("/mx/v1/drive/items/{uid}/history"),
        Some(at),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let original_version = history["versions"][0]["uid"].as_str().unwrap();
    let restore = json!({"operation_uid":Uuid::new_v4().to_string(),"base_revision":1,"version_uid":original_version});
    call(
        &c,
        &b,
        Method::POST,
        &format!("/mx/v1/drive/items/{uid}/restore-version"),
        Some(bt),
        restore.clone(),
        StatusCode::FORBIDDEN,
    )
    .await;
    let restored = call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/drive/items/{uid}/restore-version"),
        Some(at),
        restore.clone(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(restored["revision"], 2);
    assert_eq!(
        restored,
        call(
            &c,
            &b,
            Method::POST,
            &format!("/mx/v1/drive/items/{uid}/restore-version"),
            Some(at),
            restore,
            StatusCode::OK
        )
        .await
    );
    // Quota is per owner, including all retained versions and pending bytes.
    call(
        &c,
        &a,
        Method::PUT,
        &format!("/mx/v1/drive/admin/quotas/{}", bob.uid),
        Some(admin["access_token"].as_str().unwrap()),
        json!({"base_revision":0,"quota_bytes":payload.len()}),
        StatusCode::OK,
    )
    .await;
    let extra = json!({"operation_uid":Uuid::new_v4().to_string(),"action":"copy","items":[{"uid":uid,"base_revision":2}]});
    call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/drive/transfers",
        Some(bt),
        extra.clone(),
        StatusCode::PAYLOAD_TOO_LARGE,
    )
    .await;
    call(
        &c,
        &a,
        Method::PUT,
        &format!("/mx/v1/drive/admin/quotas/{}", bob.uid),
        Some(admin["access_token"].as_str().unwrap()),
        json!({"base_revision":1,"quota_bytes":null}),
        StatusCode::OK,
    )
    .await;
    let copied_again = call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/drive/transfers",
        Some(bt),
        extra.clone(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        copied_again,
        call(
            &c,
            &b,
            Method::POST,
            "/mx/v1/drive/transfers",
            Some(bt),
            extra,
            StatusCode::OK
        )
        .await
    );
    // Multi-move is atomic: collision on the second selected root rolls the
    // earlier move back as well.
    let destination = Uuid::new_v4().to_string();
    let one = Uuid::new_v4().to_string();
    let two = Uuid::new_v4().to_string();
    let collision = Uuid::new_v4().to_string();
    for (id, label, dest) in [
        (&destination, "Destination", None),
        (&one, "One", None),
        (&two, "Two", None),
        (&collision, "Two", Some(&destination)),
    ] {
        call(
            &c,
            &a,
            Method::POST,
            "/mx/v1/drive/folders",
            Some(bt),
            json!({"operation_uid":id,"name":label,"parent_uid":dest}),
            StatusCode::OK,
        )
        .await;
    }
    let movement = json!({"operation_uid":Uuid::new_v4().to_string(),"action":"move","parent_uid":destination,"items":[{"uid":one,"base_revision":1},{"uid":two,"base_revision":1}]});
    call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/drive/transfers",
        Some(bt),
        movement,
        StatusCode::CONFLICT,
    )
    .await;
    assert!(
        call(
            &c,
            &b,
            Method::GET,
            &format!("/mx/v1/drive/items/{one}"),
            Some(bt),
            Value::Null,
            StatusCode::OK
        )
        .await["parent_uid"]
            .is_null()
    );
    call(&c,&a,Method::POST,"/mx/v1/drive/transfers",Some(bt),json!({"operation_uid":Uuid::new_v4().to_string(),"action":"move","parent_uid":one,"items":[{"uid":one,"base_revision":1}]}),StatusCode::CONFLICT).await;
    // Folder bearer links expose no private ancestor or other branch. Guests
    // cannot choose historical versions and ranges require the current revision.
    call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/drive/items/{folder}/links"),
        Some(bt),
        json!({}),
        StatusCode::FORBIDDEN,
    )
    .await;
    let link = call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/drive/items/{folder}/links"),
        Some(at),
        json!({}),
        StatusCode::OK,
    )
    .await;
    let token = link["token"].as_str().unwrap();
    let guest = call(
        &c,
        &b,
        Method::GET,
        &format!("/mx/v1/drive/guest/{token}"),
        None,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(guest["total"], 1);
    assert_eq!(guest["breadcrumbs"].as_array().unwrap().len(), 1);
    for secret in [
        "owner_uid",
        "actor_uid",
        "sha256",
        "object_uid",
        "LINK",
        "Private ancestor",
    ] {
        assert!(!guest.to_string().contains(secret));
    }
    call(
        &c,
        &a,
        Method::GET,
        &format!("/mx/v1/drive/guest/{token}?item_uid={parent}"),
        None,
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    let n = call(
        &c,
        &a,
        Method::GET,
        &format!("/mx/v1/drive/guest/{token}/neighbors?item_uid={uid}"),
        None,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(n["total"], 1);
    assert!(n["previous"].is_null());
    assert!(n["next"].is_null());
    call(
        &c,
        &a,
        Method::GET,
        &format!("/mx/v1/drive/guest/{token}/media/{uid}?revision=1"),
        None,
        Value::Null,
        StatusCode::CONFLICT,
    )
    .await;
    let r = c
        .get(format!(
            "{a}/mx/v1/drive/guest/{token}/media/{uid}?revision=2&version_uid={original_version}"
        ))
        .header("range", "bytes=2-9")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(r.bytes().await.unwrap().as_ref(), &payload[2..10]);
    call(
        &c,
        &a,
        Method::DELETE,
        &format!(
            "/mx/v1/drive/items/{folder}/links/{}",
            link["uid"].as_str().unwrap()
        ),
        Some(at),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &c,
        &b,
        Method::GET,
        &format!("/mx/v1/drive/guest/{token}"),
        None,
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    let link = call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/drive/items/{folder}/links"),
        Some(at),
        json!({"expires_at":chrono::Utc::now().timestamp_millis()+60000}),
        StatusCode::OK,
    )
    .await;
    query("UPDATE mx_workspace.drive_links SET expires_at=0 WHERE uid=$1")
        .bind(link["uid"].as_str().unwrap())
        .execute(&owner.pool)
        .await
        .unwrap();
    call(
        &c,
        &b,
        Method::GET,
        &format!("/mx/v1/drive/guest/{}", link["token"].as_str().unwrap()),
        None,
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    let trash_link = call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/drive/items/{folder}/links"),
        Some(at),
        json!({}),
        StatusCode::OK,
    )
    .await;
    call(
        &c,
        &a,
        Method::PATCH,
        &format!("/mx/v1/drive/items/{folder}"),
        Some(at),
        json!({"base_revision":1,"action":"trash"}),
        StatusCode::OK,
    )
    .await;
    call(
        &c,
        &a,
        Method::PATCH,
        &format!("/mx/v1/drive/items/{folder}"),
        Some(at),
        json!({"base_revision":2,"action":"restore"}),
        StatusCode::OK,
    )
    .await;
    call(
        &c,
        &b,
        Method::GET,
        &format!(
            "/mx/v1/drive/guest/{}",
            trash_link["token"].as_str().unwrap()
        ),
        None,
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    // Purging the original releases only its own versions. Copies keep the
    // same immutable native bytes live; operation replay never resurrects them.
    call(
        &c,
        &a,
        Method::PATCH,
        &format!("/mx/v1/drive/items/{folder}"),
        Some(at),
        json!({"base_revision":3,"action":"trash"}),
        StatusCode::OK,
    )
    .await;
    call(
        &c,
        &a,
        Method::DELETE,
        &format!("/mx/v1/drive/items/{folder}"),
        Some(at),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        copied,
        call(
            &c,
            &b,
            Method::POST,
            "/mx/v1/drive/transfers",
            Some(bt),
            copy_request,
            StatusCode::OK
        )
        .await
    );
    db.schedule_retirements().await.unwrap();
    download(&c, &b, bt, copied_uid, payload).await;
    assert_eq!(
        query("SELECT count(*) FROM mx_origin.objects WHERE state='ready'")
            .fetch_one(&owner.pool)
            .await
            .unwrap()
            .try_get::<i64, _>(0)
            .unwrap(),
        objects
    );
    assert_eq!(
        query("SELECT count(*) FROM mx_origin.retention_pins")
            .fetch_one(&owner.pool)
            .await
            .unwrap()
            .try_get::<i64, _>(0)
            .unwrap(),
        0
    );
    assert_eq!(
        query("SELECT owner_uid FROM mx_workspace.drive_items WHERE uid=$1")
            .bind(copy_root)
            .fetch_one(&owner.pool)
            .await
            .unwrap()
            .try_get::<String, _>(0)
            .unwrap(),
        bob.uid
    );
    assert_ne!(alice.uid, bob.uid);
    eprintln!(
        "Origin Drive batch/transfer correctness passed: DML-only two-router publication/replay, incomplete batch rollback, copy ACL/quota/reference retention, subtree selection deduplication, atomic move rollback, restore receipts, public scope/revision/expiry/revocation, conversation membership and source purge with copies retained. Retained {name}. No concurrency capacity claim."
    );
    sa.send(()).unwrap();
    sb.send(()).unwrap();
    ta.await.unwrap();
    tb.await.unwrap();
    db.close().await;
    other.close().await;
    owner.close().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated PostgreSQL, two native owners and HTTP identities"]
async fn real_postgres_drive_resume_office_versions_permissions_quota_cancel_and_recovery() {
    let root = fixture_root();
    let (owner, name) = fresh(&root, "drive").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_drive_{}", Uuid::new_v4().simple());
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
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .unwrap();
    let password = "Origin native Drive test password 2026";
    call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&std::env::var("AUTH_KEYS").unwrap()),
        json!({"email":"admin@drive.test","name":"Admin","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let auth = login(
        &c,
        &a,
        "admin@drive.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let admin = auth["access_token"].as_str().unwrap();
    let admin_uid = auth["uid"].as_str().unwrap();
    let mut people = Vec::new();
    for label in ["owner", "editor", "outsider"] {
        let uid = Uuid::new_v4().to_string();
        let email = format!("{label}@drive.test");
        query("INSERT INTO mx_workspace.users(uid,email,name,password_hash,access_level,created_at) SELECT $1,$2,$3,password_hash,3,0 FROM mx_workspace.users WHERE uid=$4").bind(&uid).bind(&email).bind(label).bind(admin_uid).execute(&owner.pool).await.unwrap();
        let claims = Claims {
            uid,
            email,
            access_level: 3,
            auth_version: 1,
            token_kind: "access".into(),
            exp: (chrono::Utc::now().timestamp() + 3600) as usize,
        };
        let token = signed(&claims);
        people.push((claims, token));
    }
    let (alice, at) = &people[0];
    let (bob, bt) = &people[1];
    let (_, ct) = &people[2];
    let folder = Uuid::new_v4().to_string();
    call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/drive/folders",
        Some(at),
        json!({"operation_uid":folder,"name":"Documents"}),
        StatusCode::OK,
    )
    .await;
    let op = Uuid::new_v4().to_string();
    let bytes: Vec<u8> = (0..9 * 1024 * 1024 + 17).map(|n| (n % 251) as u8).collect();
    let init = json!({"operation_uid":op,"parent_uid":folder,"file_name":"fixture.xlsx","mime_type":"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet","size":bytes.len(),"last_modified":1700000000000i64});
    let state = call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/drive/uploads",
        Some(at),
        init.clone(),
        StatusCode::OK,
    )
    .await;
    let size = state["part_size"].as_u64().unwrap() as usize;
    assert_eq!(size, 8 * 1024 * 1024);
    assert_eq!(state["completed"], false);
    assert!(!state.to_string().contains("N1A1."));
    let mut changed = init.clone();
    changed["file_name"] = json!("other.xlsx");
    call(
        &c,
        &b,
        Method::POST,
        "/mx/v1/drive/uploads",
        Some(at),
        changed,
        StatusCode::CONFLICT,
    )
    .await;
    part(&c, &a, at, &op, 0, &bytes[..size], StatusCode::OK).await;
    part(&c, &b, at, &op, 0, &bytes[..size], StatusCode::OK).await;
    let mut wrong = bytes[..size].to_vec();
    wrong[0] ^= 1;
    part(&c, &b, at, &op, 0, &wrong, StatusCode::CONFLICT).await;
    call(
        &c,
        &b,
        Method::POST,
        &format!("/mx/v1/drive/uploads/{op}/finish"),
        Some(at),
        Value::Null,
        StatusCode::CONFLICT,
    )
    .await;
    // A newly selected browser operation after reload resolves the same pending
    // fingerprint. A new DML-only pool sees persisted native receipts too.
    let mut resumed = init.clone();
    resumed["operation_uid"] = json!(Uuid::new_v4().to_string());
    let resumed = call(
        &c,
        &b,
        Method::POST,
        "/mx/v1/drive/uploads",
        Some(at),
        resumed,
        StatusCode::OK,
    )
    .await;
    assert_eq!(resumed["operation_uid"], op);
    assert_eq!(resumed["uploaded_parts"], json!([0]));
    assert_eq!(
        resumed["part_sha256"]["0"],
        super::super::storage::hex(&Sha256::digest(&bytes[..size]))
    );
    let third = Database::connect(&cfg()).await.unwrap();
    third.verify_schema().await.unwrap();
    let actor_upload = third
        .drive_upload(alice, Uuid::parse_str(&op).unwrap())
        .await
        .unwrap();
    assert_eq!(
        third
            .drive_receipts(
                third
                    .object_for_operation(actor_upload.native)
                    .await
                    .unwrap()
                    .unwrap()
                    .uid
            )
            .await
            .unwrap()
            .len(),
        1
    );
    third.close().await;
    part(&c, &b, at, &op, 1, &bytes[size..], StatusCode::OK).await;
    // Native finalize precedes the atomic business transaction. A failed activity
    // insert rolls back the item/version, keeping the exact ready object retained.
    sqlx_core::raw_sql::raw_sql("CREATE FUNCTION mx_workspace.reject_drive_activity() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.action='file.uploaded' THEN RAISE EXCEPTION 'injected Drive activity failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER fixture_drive_activity BEFORE INSERT ON mx_workspace.drive_activity FOR EACH ROW EXECUTE FUNCTION mx_workspace.reject_drive_activity();").execute(&owner.pool).await.unwrap();
    call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/drive/uploads/{op}/finish"),
        Some(at),
        Value::Null,
        StatusCode::INTERNAL_SERVER_ERROR,
    )
    .await;
    let object = db
        .object_for_operation(actor_upload.native)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(object.state, "ready");
    let count: i64 = query("SELECT count(*) FROM mx_workspace.drive_items WHERE kind='file'")
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap();
    assert_eq!(count, 0);
    sqlx_core::raw_sql::raw_sql("DROP TRIGGER fixture_drive_activity ON mx_workspace.drive_activity; DROP FUNCTION mx_workspace.reject_drive_activity();").execute(&owner.pool).await.unwrap();
    let item = call(
        &c,
        &b,
        Method::POST,
        &format!("/mx/v1/drive/uploads/{op}/finish"),
        Some(at),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let uid = item["uid"].as_str().unwrap();
    assert_eq!(item["revision"], 1);
    assert_eq!(
        call(
            &c,
            &a,
            Method::POST,
            &format!("/mx/v1/drive/uploads/{op}/finish"),
            Some(at),
            Value::Null,
            StatusCode::OK
        )
        .await["uid"],
        uid
    );
    assert_eq!(
        db.object_for_operation(actor_upload.native)
            .await
            .unwrap()
            .unwrap()
            .uid,
        object.uid
    );
    download(&c, &b, at, uid, &bytes).await;
    call(
        &c,
        &b,
        Method::GET,
        &format!("/mx/v1/drive/items/{uid}"),
        Some(ct),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    call(
        &c,
        &b,
        Method::GET,
        &format!("/mx/v1/drive/items/{uid}"),
        Some(admin),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    let ticket = call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/drive/items/{uid}/ticket"),
        Some(at),
        json!({}),
        StatusCode::OK,
    )
    .await;
    let url = ticket["url"].as_str().unwrap();
    let r = c
        .get(format!("{b}{url}"))
        .header("range", "bytes=31-129")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(r.bytes().await.unwrap().as_ref(), &bytes[31..130]);
    call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/drive/items/{uid}/sharing"),
        Some(at),
        json!({"user_uid":bob.uid,"role":"editor"}),
        StatusCode::OK,
    )
    .await;
    let open = call(
        &c,
        &b,
        Method::GET,
        &format!("/mx/v1/drive/items/{uid}/office"),
        Some(bt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(open["editing_supported"], true);
    assert_eq!(open["item"]["permission"], "editor");
    let old_version = open["version_uid"].as_str().unwrap();
    let edit = Uuid::new_v4().to_string();
    let new_bytes = b"Synthetic second workbook version";
    let edit_init = json!({"operation_uid":edit,"item_uid":uid,"base_revision":1,"file_name":"fixture.xlsx","mime_type":item["mime_type"],"size":new_bytes.len()});
    call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/drive/uploads",
        Some(bt),
        edit_init.clone(),
        StatusCode::OK,
    )
    .await;
    part(&c, &b, bt, &edit, 0, new_bytes, StatusCode::OK).await;
    let new_item = call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/drive/uploads/{edit}/finish"),
        Some(bt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(new_item["revision"], 2);
    download(&c, &b, at, uid, new_bytes).await;
    let r = c
        .get(format!("{a}{url}"))
        .header("range", "bytes=31-129")
        .send()
        .await
        .unwrap();
    assert_eq!(
        r.bytes().await.unwrap().as_ref(),
        &bytes[31..130],
        "old ticket must keep its exact immutable version"
    );
    let history = call(
        &c,
        &b,
        Method::GET,
        &format!("/mx/v1/drive/items/{uid}/history"),
        Some(bt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(history["versions"].as_array().unwrap().len(), 2);
    let r = c
        .get(format!(
            "{a}/mx/v1/drive/items/{uid}/download?version_uid={old_version}"
        ))
        .bearer_auth(bt)
        .send()
        .await
        .unwrap();
    assert_eq!(r.bytes().await.unwrap().as_ref(), bytes);
    // Two saves from one base: one publishes, the other never forces an overwrite.
    let mut pending = Vec::new();
    for n in 0..2 {
        let op = Uuid::new_v4().to_string();
        let data = format!("competing save {n}").into_bytes();
        call(&c,&a,Method::POST,"/mx/v1/drive/uploads",Some(bt),json!({"operation_uid":op,"item_uid":uid,"base_revision":2,"file_name":"fixture.xlsx","mime_type":item["mime_type"],"size":data.len()}),StatusCode::OK).await;
        part(&c, &b, bt, &op, 0, &data, StatusCode::OK).await;
        pending.push((op, data));
    }
    let f1 = c
        .post(format!("{a}/mx/v1/drive/uploads/{}/finish", pending[0].0))
        .bearer_auth(bt)
        .send();
    let f2 = c
        .post(format!("{b}/mx/v1/drive/uploads/{}/finish", pending[1].0))
        .bearer_auth(bt)
        .send();
    let (r1, r2) = tokio::join!(f1, f2);
    let mut statuses = vec![r1.unwrap().status(), r2.unwrap().status()];
    statuses.sort();
    assert_eq!(statuses, vec![StatusCode::OK, StatusCode::CONFLICT]);
    for (op, _) in pending {
        call(
            &c,
            &a,
            Method::DELETE,
            &format!("/mx/v1/drive/uploads/{op}"),
            Some(bt),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    }
    // Account quota is separate from the upload limit. Editor versions consume
    // the owner's allowance; refusal happens before allocating another object.
    let quota = call(
        &c,
        &a,
        Method::GET,
        &format!("/mx/v1/drive/admin/quotas/{}", alice.uid),
        Some(admin),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &c,
        &a,
        Method::PUT,
        &format!("/mx/v1/drive/admin/quotas/{}", alice.uid),
        Some(admin),
        json!({"base_revision":quota["revision"],"quota_bytes":quota["used_bytes"]}),
        StatusCode::OK,
    )
    .await;
    let before: i64 = query("SELECT count(*) FROM mx_origin.objects")
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap();
    call(&c,&b,Method::POST,"/mx/v1/drive/uploads",Some(bt),json!({"operation_uid":Uuid::new_v4().to_string(),"item_uid":uid,"base_revision":3,"file_name":"fixture.xlsx","mime_type":item["mime_type"],"size":5}),StatusCode::PAYLOAD_TOO_LARGE).await;
    assert_eq!(
        query("SELECT count(*) FROM mx_origin.objects")
            .fetch_one(&owner.pool)
            .await
            .unwrap()
            .try_get::<i64, _>(0)
            .unwrap(),
        before
    );
    // Cancel after an acknowledged part, while metadata publication is still
    // absent. The original native owner must confirm cancellation before budget
    // release. Repeated DELETE remains harmless and cannot resurrect the upload.
    let cancel = Uuid::new_v4().to_string();
    call(&c,&a,Method::POST,"/mx/v1/drive/uploads",Some(bt),json!({"operation_uid":cancel,"file_name":"cancel.bin","mime_type":"application/octet-stream","size":bytes.len()}),StatusCode::OK).await;
    part(&c, &b, bt, &cancel, 0, &bytes[..size], StatusCode::OK).await;
    let upload = other
        .drive_upload(bob, Uuid::parse_str(&cancel).unwrap())
        .await
        .unwrap();
    let cancelled = db
        .object_for_operation(upload.native)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cancelled.state, "allocated");
    call(
        &c,
        &a,
        Method::DELETE,
        &format!("/mx/v1/drive/uploads/{cancel}"),
        Some(bt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &c,
        &b,
        Method::DELETE,
        &format!("/mx/v1/drive/uploads/{cancel}"),
        Some(bt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &c,
        &b,
        Method::GET,
        &format!("/mx/v1/drive/uploads/{cancel}"),
        Some(bt),
        Value::Null,
        StatusCode::GONE,
    )
    .await;
    assert_eq!(
        db.get_object(cancelled.uid).await.unwrap().state,
        "allocated"
    );
    // A configured-offline owner cannot acknowledge cancellation. Preserve the
    // key, reservation and retry job instead of treating refusal as removal.
    query("UPDATE mx_origin.storage_nodes SET state='offline' WHERE uid=$1")
        .bind(cancelled.node_uid)
        .execute(&owner.pool)
        .await
        .unwrap();
    db.cancel_drive_storage_batch().await.unwrap();
    assert_eq!(
        db.get_object(cancelled.uid).await.unwrap().state,
        "allocated"
    );
    let deferred=query("SELECT attempts,next_attempt_at>clock_timestamp() AS delayed FROM mx_workspace.drive_cancel_jobs WHERE native_operation=$1").bind(cancelled.operation_uid).fetch_one(&owner.pool).await.unwrap();
    assert_eq!(deferred.try_get::<i64, _>("attempts").unwrap(), 1);
    assert!(deferred.try_get::<bool, _>("delayed").unwrap());
    query("UPDATE mx_origin.storage_nodes SET state='active' WHERE uid=$1")
        .bind(cancelled.node_uid)
        .execute(&owner.pool)
        .await
        .unwrap();
    // Explicit fixture clock advancement for the recovery check, not a hidden
    // retry of failed load-test work.
    query("UPDATE mx_workspace.drive_cancel_jobs SET next_attempt_at=clock_timestamp() WHERE native_operation=$1").bind(cancelled.operation_uid).execute(&owner.pool).await.unwrap();
    for _ in 0..4 {
        db.cancel_drive_storage_batch().await.unwrap();
    }
    assert_eq!(db.get_object(cancelled.uid).await.unwrap().state, "purged");
    let held:i64=query("SELECT count(*) FROM mx_origin.part_receipts p JOIN mx_origin.objects o ON o.uid=p.object_uid WHERE o.uid=$1").bind(cancelled.uid).fetch_one(&owner.pool).await.unwrap().try_get(0).unwrap();
    assert_eq!(held, 1, "cancel retains immutable receipt evidence");
    // Empty files use zero native parts while preserving the browser's empty
    // part acknowledgement convention.
    let empty = Uuid::new_v4().to_string();
    call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/drive/uploads",
        Some(bt),
        json!({"operation_uid":empty,"file_name":"empty.txt","mime_type":"text/plain","size":0}),
        StatusCode::OK,
    )
    .await;
    part(&c, &a, bt, &empty, 0, b"", StatusCode::OK).await;
    let empty_item = call(
        &c,
        &b,
        Method::POST,
        &format!("/mx/v1/drive/uploads/{empty}/finish"),
        Some(bt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    download(&c, &a, bt, empty_item["uid"].as_str().unwrap(), b"").await;
    // Cancel before reservation, acknowledge the no-object job, then simulate
    // a late initializer dying immediately after reserving. The durable intent
    // re-discovers that original placement; no replacement allocation is made.
    let late = Uuid::new_v4();
    let intent=db.begin_drive_upload(bob,serde_json::from_value(json!({"operation_uid":late.to_string(),"file_name":"late.txt","mime_type":"text/plain","size":1})).unwrap()).await.unwrap();
    db.cancel_drive_upload(bob, late).await.unwrap();
    db.cancel_drive_storage_batch().await.unwrap();
    let held = db
        .reserve(
            intent.native,
            &format!("drive-version/{}", intent.version),
            1,
            "text/plain",
        )
        .await
        .unwrap();
    db.cancel_drive_storage_batch().await.unwrap();
    assert_eq!(db.get_object(held.uid).await.unwrap().state, "abandoned");
    // Expired known identities use the same acknowledged cancellation worker;
    // neither their receipts nor operation IDs silently disappear.
    let expired = Uuid::new_v4().to_string();
    call(&c,&a,Method::POST,"/mx/v1/drive/uploads",Some(bt),json!({"operation_uid":expired,"file_name":"expired.txt","mime_type":"text/plain","size":1}),StatusCode::OK).await;
    let expiring = db
        .drive_upload(bob, Uuid::parse_str(&expired).unwrap())
        .await
        .unwrap();
    let expired_object = db
        .object_for_operation(expiring.native)
        .await
        .unwrap()
        .unwrap();
    query("UPDATE mx_workspace.drive_uploads SET attempted_at=0 WHERE native_operation=$1")
        .bind(expiring.native)
        .execute(&owner.pool)
        .await
        .unwrap();
    db.cancel_drive_storage_batch().await.unwrap();
    call(
        &c,
        &b,
        Method::GET,
        &format!("/mx/v1/drive/uploads/{expired}"),
        Some(bt),
        Value::Null,
        StatusCode::GONE,
    )
    .await;
    assert_eq!(
        db.get_object(expired_object.uid).await.unwrap().state,
        "purged"
    );
    // A ticket is never an ACL bypass after an editor's share is removed.
    let editor_ticket = call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/drive/items/{uid}/ticket"),
        Some(bt),
        json!({}),
        StatusCode::OK,
    )
    .await;
    call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/drive/items/{uid}/sharing"),
        Some(at),
        json!({"user_uid":bob.uid,"role":null}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        c.get(format!("{b}{}", editor_ticket["url"].as_str().unwrap()))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        query("SELECT count(*) FROM mx_origin.retention_pins")
            .fetch_one(&owner.pool)
            .await
            .unwrap()
            .try_get::<i64, _>(0)
            .unwrap(),
        0
    );
    eprintln!(
        "Origin Drive native correctness passed: two DML-only HTTP pools, multi-part bytes/whole-source identity, reselection/reopen receipts, changed-part denial, database publication rollback/replay, private default even for administrators, current/historical ranges and tickets, Office open/version saves, competing saves, owner quota admission, acknowledged cancellation cleanup, empty files and revoked shared access. Retained {name}. Not Office browser rendering or 100-user qualification."
    );
    sa.send(()).unwrap();
    sb.send(()).unwrap();
    ta.await.unwrap();
    tb.await.unwrap();
    db.close().await;
    other.close().await;
    owner.close().await;
}
