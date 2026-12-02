use super::{
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
    *,
};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

/// Byte-transparent loopback fault proxy. This fixture's payloads contain no
/// command names. Match the public marker across TCP boundaries, then drop
/// only finalize's response AFTER N1 actually sends its acknowledgement.
struct FaultProxy {
    accepted: Arc<AtomicUsize>,
    port: u16,
    dropping: Arc<AtomicBool>,
    drops: Arc<AtomicUsize>,
    refusing: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    finalized: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}
async fn finalize_loss_proxy() -> FaultProxy {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepted = Arc::new(AtomicUsize::new(0));
    let admissions = accepted.clone();
    let dropping = Arc::new(AtomicBool::new(true));
    let drops = Arc::new(AtomicUsize::new(0));
    let d = dropping.clone();
    let count = drops.clone();
    let refusing = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));
    let finalized = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let deny = refusing.clone();
    let pause = paused.clone();
    let reached = finalized.clone();
    let unblock = release.clone();
    let (close, mut closed) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        let mut connections = tokio::task::JoinSet::new();
        loop {
            let socket = tokio::select! {_=&mut closed=>break,s=listener.accept()=>s.unwrap().0};
            admissions.fetch_add(1, Ordering::SeqCst);
            let d = d.clone();
            let count = count.clone();
            let deny = deny.clone();
            let pause = pause.clone();
            let reached = reached.clone();
            let unblock = unblock.clone();
            connections.spawn(async move {
                if deny.load(Ordering::SeqCst) {
                    return;
                }
                let upstream = tokio::net::TcpStream::connect("127.0.0.1:49241")
                    .await
                    .unwrap();
                let (mut request, mut client) = socket.into_split();
                let (mut response, mut native) = upstream.into_split();
                let finalize = Arc::new(AtomicBool::new(false));
                let f = finalize.clone();
                let sending = async move {
                    let mut buffer = [0u8; 65536];
                    let mut tail = Vec::new();
                    loop {
                        let n = request.read(&mut buffer).await?;
                        if n == 0 {
                            return Ok::<_, std::io::Error>(());
                        }
                        // An owner outage must also refuse traffic on an
                        // already pooled socket, not merely new TCP accepts.
                        if deny.load(Ordering::SeqCst) {
                            return Ok(());
                        }
                        tail.extend_from_slice(&buffer[..n]);
                        if [b"upload.finalize".as_slice(), b"upload.put".as_slice()]
                            .iter()
                            .any(|command| tail.windows(command.len()).any(|frame| frame == *command))
                        {
                            f.store(true, Ordering::SeqCst);
                        }
                        if tail.len() > 64 {
                            tail.drain(..tail.len() - 64);
                        }
                        native.write_all(&buffer[..n]).await?;
                    }
                };
                let receiving = async move {
                    let mut buffer = [0u8; 65536];
                    loop {
                        let n = response.read(&mut buffer).await?;
                        if n == 0 {
                            return Ok::<_, std::io::Error>(());
                        }
                        // One response belongs to this publication. A persistent
                        // connection's later Ping/part frames are different RPCs.
                        let finalizing = finalize.swap(false, Ordering::SeqCst);
                        if finalizing && d.load(Ordering::SeqCst) {
                            count.fetch_add(1, Ordering::SeqCst);
                            return Ok(());
                        }
                        if finalizing && pause.load(Ordering::SeqCst) {
                            reached.notify_one();
                            unblock.notified().await;
                        }
                        client.write_all(&buffer[..n]).await?;
                    }
                };
                tokio::select! {_=sending=>{},_=receiving=>{}}
            });
        }
        // Tests stop only after their transfer assertions/workers finish. A
        // native client pool deliberately keeps healthy idle sockets open;
        // closing the fixture must not wait for those idle sockets forever.
        connections.abort_all();
        while let Some(result) = connections.join_next().await {
            if let Err(e) = result {
                assert!(e.is_cancelled());
            }
        }
    });
    FaultProxy {
        accepted,
        port,
        dropping,
        drops,
        refusing,
        paused,
        finalized,
        release,
        stop: close,
        task,
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires an isolated native N1 owner; tests reuse/cancellation, not capacity"]
async fn real_postgres_native_connection_reuse_and_cancelled_frame_isolation() {
    let _root = fixture_root();
    let proxy = finalize_loss_proxy().await;
    proxy.dropping.store(false, Ordering::SeqCst);
    let client = Arc::new(
        crate::origin::link::Client::new(
            format!("n1://127.0.0.1:{}", proxy.port),
            "origin-federation-a".into(),
            std::env::var("ORIGIN_TEST_N1_A").unwrap(),
            None,
            1,
        )
        .unwrap(),
    );
    let mut pools = None;
    for _ in 0..3 {
        let mut connection = client.connect().await.unwrap();
        assert_eq!(
            connection
                .control(n1_native_client::Command::Ping)
                .await
                .unwrap()["noa"],
            2
        );
        pools = Some(
            connection
                .control(n1_native_client::Command::Pools)
                .await
                .unwrap(),
        );
    }
    assert_eq!(
        proxy.accepted.load(Ordering::SeqCst),
        1,
        "healthy authenticated connections must be reused"
    );
    let pools: Vec<crate::origin::link::Pool> =
        serde_json::from_value(pools.unwrap()["pools"].clone()).unwrap();
    let mut connection = client.connect().await.unwrap();
    // One held native lease still bounds admission; cancelling a waiter does
    // not open a second connection or consume the permit permanently.
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(20), client.connect())
            .await
            .is_err()
    );
    assert_eq!(proxy.accepted.load(Ordering::SeqCst), 1);
    let bytes = b"Native pooled stream fixture";
    let upload = connection
        .begin(&pools[0], bytes.len() as u64, 8 << 20)
        .await
        .unwrap();
    connection
        .write(&upload, 0, &mut std::io::Cursor::new(bytes))
        .await
        .unwrap();
    proxy.paused.store(true, Ordering::SeqCst);
    let original = upload.clone();
    let finalizing = tokio::spawn(async move { connection.finalize(&original).await });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        proxy.finalized.notified(),
    )
    .await
    .unwrap();
    finalizing.abort();
    assert!(finalizing.await.unwrap_err().is_cancelled());
    proxy.paused.store(false, Ordering::SeqCst);
    proxy.release.notify_waiters();
    let mut connection = client.connect().await.unwrap();
    assert_eq!(
        proxy.accepted.load(Ordering::SeqCst),
        2,
        "an interrupted response frame cannot be loaned to another request"
    );
    // N1 committed before the interrupted response. Retry only that identity.
    connection.finalize(&upload).await.unwrap();
    struct Reject;
    impl tokio::io::AsyncWrite for Reject {
        fn poll_write(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
            _: &[u8],
        ) -> std::task::Poll<std::io::Result<usize>> {
            std::task::Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "fixture destination closed",
            )))
        }
        fn poll_flush(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }
        fn poll_shutdown(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }
    }
    assert!(
        connection
            .download(upload.object_key.clone(), 0, None, &mut Reject)
            .await
            .is_err()
    );
    drop(connection);
    let mut connection = client.connect().await.unwrap();
    assert_eq!(
        proxy.accepted.load(Ordering::SeqCst),
        3,
        "a failed destination must discard any unconsumed native body"
    );
    let mut downloaded = Vec::new();
    connection
        .download(upload.object_key.clone(), 0, None, &mut downloaded)
        .await
        .unwrap();
    assert_eq!(downloaded, bytes);
    connection.purge(upload.object_key).await.unwrap();
    drop(connection);
    let mut connection = client.connect().await.unwrap();
    connection
        .control(n1_native_client::Command::Ping)
        .await
        .unwrap();
    drop(connection);
    assert_eq!(proxy.accepted.load(Ordering::SeqCst), 3);
    eprintln!(
        "Native pooled connections passed: healthy reuse, unchanged one-slot admission, cancelled-frame discard, exact finalize retry, failed destination discard and complete-byte next-reader isolation. Not a capacity test."
    );
    drop(client);
    proxy.stop.send(()).unwrap();
    proxy.task.await.unwrap();
}

pub(super) async fn upload(
    c: &Client,
    base: &str,
    path: &str,
    token: &str,
    revision: i64,
    operation: Uuid,
    name: &str,
    bytes: &[u8],
    expected: StatusCode,
) -> Value {
    let mime = if name.ends_with(".pdf") {
        "application/pdf"
    } else {
        "application/octet-stream"
    };
    let mut body=format!("--file-boundary\r\nContent-Disposition: form-data; name=\"base_revision\"\r\n\r\n{revision}\r\n--file-boundary\r\nContent-Disposition: form-data; name=\"operation_uid\"\r\n\r\n{operation}\r\n--file-boundary\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{name}\"\r\nContent-Type: {mime}\r\n\r\n").into_bytes();
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n--file-boundary--\r\n");
    let response = c
        .post(format!("{base}{path}"))
        .bearer_auth(token)
        .header(
            "content-type",
            "multipart/form-data; boundary=file-boundary",
        )
        .body(body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let payload = response.text().await.unwrap();
    assert_eq!(status, expected, "{payload}");
    serde_json::from_str(&payload).unwrap()
}
pub(super) async fn nodes(db: &Database) {
    for (label, port) in [("a", 49241), ("b", 49242)] {
        let secret_name = format!("ORIGIN_TEST_N1_{}", label.to_uppercase());
        let endpoint = format!("n1://127.0.0.1:{port}");
        let fragment = format!("origin-federation-{label}");
        let client = crate::origin::link::Client::new(
            endpoint.clone(),
            fragment.clone(),
            std::env::var(&secret_name).expect("native fixture credential provisioned out of band"),
            None,
            2,
        )
        .unwrap();
        let pools: Vec<crate::origin::link::Pool> =
            serde_json::from_value(client.inspect().await.unwrap()["pools"].clone()).unwrap();
        let uid = Uuid::new_v4();
        db.register_node(&NodeSpec {
            uid,
            endpoint,
            fragment,
            credential_ref: format!("env:{secret_name}"),
            ca_ref: None,
        })
        .await
        .unwrap();
        for pool in pools {
            db.observe_pool(uid, &pool, 1_000_000_000).await.unwrap();
        }
        db.set_node_state(uid, 1, "active").await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated PostgreSQL, two native owners and HTTP identities"]
async fn real_postgres_record_native_files_history_permissions_and_recovery() {
    native_files_case(100).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated PostgreSQL, two native owners and HTTP identities"]
async fn real_postgres_native_file_faults_and_workflow_evidence() {
    // Focused diagnostic, not a 100-user capacity pass. The full scenario
    // above always uses 100 identities; its load is never reduced by env vars.
    native_files_case(1).await;
}
async fn native_files_case(users: usize) {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("litiaina_mx_origin::origin=warn")
        .with_ansi(false)
        .try_init();
    let root = fixture_root();
    assert_eq!(
        std::env::var("MX_ORIGIN_PG_N1_TEST_CONFIRM").unwrap(),
        "two-disposable-native-owners"
    );
    let (owner, name) = fresh(&root, "files").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_files_{}", Uuid::new_v4().simple());
    query(&format!(
        "CREATE ROLE {role} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS"
    ))
    .execute(&owner.pool)
    .await
    .unwrap();
    setup::grant_runtime(&owner, &role).await.unwrap();
    let runtime = || {
        let mut c = config(&root, &name);
        c.url = c.url.replace("user=origin_test", &format!("user={role}"));
        c
    };
    let db = Database::connect(&runtime()).await.unwrap();
    db.verify_schema().await.unwrap();
    let other = Database::connect(&runtime()).await.unwrap();
    other.verify_schema().await.unwrap();
    nodes(&db).await;
    let (a, stop_a, task_a) = api(db.clone()).await;
    let (b, stop_b, task_b) = api(other.clone()).await;
    let c = Client::new();
    let password = "Origin native file test password 2026";
    call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&std::env::var("AUTH_KEYS").unwrap()),
        json!({"email":"admin@files.test","name":"Admin","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let auth = login(
        &c,
        &a,
        "admin@files.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let token = auth["access_token"].as_str().unwrap();
    let module = call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/admin/modules",
        Some(token),
        json!({"name":"Native file records"}),
        StatusCode::CREATED,
    )
    .await;
    let module = module["module"]["uid"].as_str().unwrap();
    let field=call(&c,&a,Method::POST,&format!("/mx/v1/admin/modules/{module}/fields"),Some(token),json!({"key":"documents","label":"Documents","field_type":"attachments","config":{"multiple":true}}),StatusCode::CREATED).await;
    let field = field["uid"].as_str().unwrap();
    let record_path = format!("/mx/v1/modules/{module}/records");
    let r = call(
        &c,
        &a,
        Method::POST,
        &record_path,
        Some(token),
        json!({"values":{}}),
        StatusCode::CREATED,
    )
    .await;
    let record = r["uid"].as_str().unwrap();
    let upload_path = format!("/mx/v1/records/{record}/attachments/fields/{field}");
    let bytes: Vec<u8> = (0..70_001).map(|n| (n % 251) as u8).collect();
    let op = Uuid::new_v4();
    let saved = upload(
        &c,
        &a,
        &upload_path,
        token,
        1,
        op,
        "sample.bin",
        &bytes,
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(saved["record_revision"], 2);
    let attachment = saved["attachments"][0]["uid"].as_str().unwrap();
    assert!(!saved.to_string().contains("N1A1."));
    assert_eq!(
        upload(
            &c,
            &b,
            &upload_path,
            token,
            1,
            op,
            "sample.bin",
            &bytes,
            StatusCode::CREATED
        )
        .await["attachments"][0]["uid"],
        attachment
    );
    upload(
        &c,
        &b,
        &upload_path,
        token,
        1,
        op,
        "sample.bin",
        b"different",
        StatusCode::CONFLICT,
    )
    .await;
    let download = format!("/mx/v1/records/{record}/attachments/{attachment}/download");
    let mut changed = bytes.clone();
    changed[0] ^= 0xff;
    upload(
        &c,
        &b,
        &upload_path,
        token,
        1,
        op,
        "sample.bin",
        &changed,
        StatusCode::CONFLICT,
    )
    .await;
    let result = c
        .get(format!("{b}{download}"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::OK);
    assert_eq!(result.bytes().await.unwrap().as_ref(), bytes);
    let result = c
        .get(format!("{a}{download}"))
        .bearer_auth(token)
        .header("range", "bytes=137-701")
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(result.headers()["content-range"], "bytes 137-701/70001");
    assert_eq!(result.bytes().await.unwrap().as_ref(), &bytes[137..702]);
    let ticket = call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/records/{record}/attachments/{attachment}/preview-ticket"),
        Some(token),
        Value::Null,
        StatusCode::CREATED,
    )
    .await;
    let result = c
        .get(format!("{b}{}", ticket["url"].as_str().unwrap()))
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::OK);
    assert_eq!(result.bytes().await.unwrap().as_ref(), bytes);
    let versions = call(
        &c,
        &a,
        Method::GET,
        &format!("{record_path}/{record}/versions"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let version = versions["versions"][0]["uid"].as_str().unwrap();
    let object: Uuid = query("SELECT object_uid FROM mx_workspace.record_files WHERE uid=$1")
        .bind(attachment)
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .try_get("object_uid")
        .unwrap();
    call(
        &c,
        &a,
        Method::DELETE,
        &format!("/mx/v1/records/{record}/attachments/{attachment}?base_revision=2"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(
        db.retire(object, db.get_object(object).await.unwrap().revision)
            .await
            .is_err(),
        "history must retain immutable bytes"
    );
    call(
        &c,
        &b,
        Method::POST,
        &format!("{record_path}/{record}/versions/{version}"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let result = c
        .get(format!("{b}{download}"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::OK);
    assert_eq!(result.bytes().await.unwrap().as_ref(), bytes);
    assert_eq!(
        query("SELECT count(*) n FROM mx_origin.retention_pins")
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .try_get::<i64, _>("n")
            .unwrap(),
        0
    );

    // Lost catalogue publication after N1 finalize: the next request must stat
    // and publish this SAME allocation, not allocate or upload another object.
    let interrupted = call(
        &c,
        &a,
        Method::POST,
        &record_path,
        Some(token),
        json!({"values":{}}),
        StatusCode::CREATED,
    )
    .await;
    let interrupted = interrupted["uid"].as_str().unwrap();
    let interrupted_path = format!("/mx/v1/records/{interrupted}/attachments/fields/{field}");
    query("CREATE FUNCTION mx_origin.test_file_publish_failure() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.state='ready' THEN RAISE EXCEPTION 'injected publication failure'; END IF; RETURN NEW; END $$").execute(&owner.pool).await.unwrap();
    query("CREATE TRIGGER test_file_publish_failure BEFORE UPDATE ON mx_origin.objects FOR EACH ROW EXECUTE FUNCTION mx_origin.test_file_publish_failure()").execute(&owner.pool).await.unwrap();
    let interrupted_op = Uuid::new_v4();
    upload(
        &c,
        &a,
        &interrupted_path,
        token,
        1,
        interrupted_op,
        "interrupted.bin",
        b"durably finalized original",
        StatusCode::INTERNAL_SERVER_ERROR,
    )
    .await;
    let allocated = db
        .get_object(
            query("SELECT uid FROM mx_origin.objects WHERE operation_uid=$1")
                .bind(interrupted_op)
                .fetch_one(&db.pool)
                .await
                .unwrap()
                .try_get("uid")
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(allocated.state, "allocated");
    let original_key = allocated.link_key.clone();
    query("DROP TRIGGER test_file_publish_failure ON mx_origin.objects")
        .execute(&owner.pool)
        .await
        .unwrap();
    upload(
        &c,
        &b,
        &interrupted_path,
        token,
        1,
        interrupted_op,
        "interrupted.bin",
        b"durably finalized original",
        StatusCode::CREATED,
    )
    .await;
    let recovered = db.get_object(allocated.uid).await.unwrap();
    assert_eq!(recovered.state, "ready");
    assert_eq!(recovered.link_key, original_key);

    // Business/event failure rolls back metadata, revision AND history refs.
    // The confirmed native upload keeps its staging owner for an exact retry.
    let pending = call(
        &c,
        &a,
        Method::POST,
        &record_path,
        Some(token),
        json!({"values":{}}),
        StatusCode::CREATED,
    )
    .await;
    let pending = pending["uid"].as_str().unwrap();
    let pending_path = format!("/mx/v1/records/{pending}/attachments/fields/{field}");
    query("CREATE FUNCTION mx_workspace.test_file_event_failure() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.kind='attachment.created' THEN RAISE EXCEPTION 'injected attachment event failure'; END IF; RETURN NEW; END $$").execute(&owner.pool).await.unwrap();
    query("CREATE TRIGGER test_file_event_failure BEFORE INSERT ON mx_workspace.events FOR EACH ROW EXECUTE FUNCTION mx_workspace.test_file_event_failure()").execute(&owner.pool).await.unwrap();
    let pending_op = Uuid::new_v4();
    upload(
        &c,
        &a,
        &pending_path,
        token,
        1,
        pending_op,
        "pending.bin",
        b"pending business commit",
        StatusCode::INTERNAL_SERVER_ERROR,
    )
    .await;
    let row=query("SELECT revision,(SELECT count(*) FROM mx_workspace.record_files WHERE record_uid=r.uid) n FROM mx_workspace.records r WHERE uid=$1").bind(pending).fetch_one(&db.pool).await.unwrap();
    assert_eq!(row.try_get::<i64, _>("revision").unwrap(), 1);
    assert_eq!(row.try_get::<i64, _>("n").unwrap(), 0);
    query("DROP TRIGGER test_file_event_failure ON mx_workspace.events")
        .execute(&owner.pool)
        .await
        .unwrap();
    upload(
        &c,
        &b,
        &pending_path,
        token,
        1,
        pending_op,
        "pending.bin",
        b"pending business commit",
        StatusCode::CREATED,
    )
    .await;

    // Independent authenticated users and different records cross two HTTP
    // instances; no process-local record writer serializes the workload.
    let hash = query("SELECT password_hash FROM mx_workspace.users WHERE email='admin@files.test'")
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .try_get::<String, _>("password_hash")
        .unwrap();
    let mut work = Vec::new();
    for i in 0..users {
        let uid = Uuid::new_v4().to_string();
        let email = format!("writer-{i}@files.test");
        query("INSERT INTO mx_workspace.users(uid,email,password_hash,name,created_at,access_level) VALUES($1,$2,$3,$2,0,2)").bind(&uid).bind(&email).bind(&hash).execute(&db.pool).await.unwrap();
        query("INSERT INTO mx_workspace.module_account_permissions(module_uid,user_uid,can_read,can_create,can_update,can_attachments,updated_at) VALUES($1,$2,true,true,true,true,0)").bind(module).bind(&uid).execute(&db.pool).await.unwrap();
        let user_auth = login(&c, &a, &email, password, Value::Null, StatusCode::OK).await;
        let ut = user_auth["access_token"].as_str().unwrap().to_owned();
        let record = call(
            &c,
            &a,
            Method::POST,
            &record_path,
            Some(&ut),
            json!({"values":{}}),
            StatusCode::CREATED,
        )
        .await;
        work.push((ut, record["uid"].as_str().unwrap().to_owned()));
    }
    db.refresh_native_health().await.unwrap();
    let start = std::time::Instant::now();
    let first_actor = work[0].0.clone();
    let mut tasks = tokio::task::JoinSet::new();
    for (i, (token, record)) in work.into_iter().enumerate() {
        let c = c.clone();
        let base = if i % 2 == 0 { a.clone() } else { b.clone() };
        let field = field.to_owned();
        tasks.spawn(async move {
            let data = format!("native-user-{i}:{}", "data".repeat(128)).into_bytes();
            let saved = upload(
                &c,
                &base,
                &format!("/mx/v1/records/{record}/attachments/fields/{field}"),
                &token,
                1,
                Uuid::new_v4(),
                "record.bin",
                &data,
                StatusCode::CREATED,
            )
            .await;
            let uid = saved["attachments"][0]["uid"].as_str().unwrap();
            let response = c
                .get(format!(
                    "{base}/mx/v1/records/{record}/attachments/{uid}/download"
                ))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap();
            if response.status() != StatusCode::OK {
                let status = response.status();
                let body: Value = response.json().await.unwrap_or(Value::Null);
                panic!(
                    "native concurrent download failed: HTTP {status}, storage_status={}, error={}",
                    body["storage_status"], body["error"]
                );
            }
            assert_eq!(response.bytes().await.unwrap().as_ref(), data);
        });
    }
    while let Some(t) = tasks.join_next().await {
        t.unwrap();
    }
    let concurrent_elapsed = start.elapsed();
    let ticket = call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/records/{record}/attachments/{attachment}/preview-ticket"),
        Some(&first_actor),
        Value::Null,
        StatusCode::CREATED,
    )
    .await;
    query("UPDATE mx_workspace.fields SET config=jsonb_set(config,'{access_scope}','\"administrators\"'::jsonb) WHERE uid=$1").bind(field).execute(&owner.pool).await.unwrap();
    let hidden = call(
        &c,
        &b,
        Method::GET,
        &format!("{record_path}/{record}"),
        Some(&first_actor),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(hidden["attached_files"], json!([]));
    let response = c
        .get(format!("{b}{download}"))
        .bearer_auth(&first_actor)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = c
        .get(format!("{b}{}", ticket["url"].as_str().unwrap()))
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        StatusCode::NOT_FOUND,
        "tickets cannot retain revoked field access"
    );
    let hidden = call(
        &c,
        &b,
        Method::GET,
        &format!("{record_path}/{record}/versions/{version}"),
        Some(&first_actor),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(hidden["attachments"], json!([]));
    let page = call(
        &c,
        &b,
        Method::GET,
        &format!("{record_path}?attachments=with"),
        Some(&first_actor),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(page["total"], 0);
    query("UPDATE mx_workspace.fields SET config=jsonb_set(config,'{access_scope}','\"module\"'::jsonb) WHERE uid=$1").bind(field).execute(&owner.pool).await.unwrap();
    call(
        &c,
        &a,
        Method::DELETE,
        &format!("/mx/v1/records/{record}/attachments/{attachment}?base_revision=4"),
        Some(&first_actor),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;

    // Configurable folders and filename prefixes remain real metadata, not a
    // hardcoded path mask. A used record freezes its layout before allocation.
    let department = call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/admin/modules/{module}/fields"),
        Some(token),
        json!({"key":"department","label":"Department","field_type":"text"}),
        StatusCode::CREATED,
    )
    .await;
    let department = department["uid"].as_str().unwrap();
    let layout_path = format!("/mx/v1/admin/modules/{module}/storage-layout");
    let layout = call(
        &c,
        &a,
        Method::PUT,
        &layout_path,
        Some(token),
        json!({"folder_field_uids":[department],"file_prefix_field_uid":department}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(layout["revision"], 1);
    assert!(layout["frozen_records"].as_u64().unwrap() >= users as u64);
    let check = call(
        &c,
        &a,
        Method::GET,
        &format!("/mx/v1/admin/schema/fields/{department}/archive-check"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(check["can_archive"], false);
    let layout_record = call(
        &c,
        &a,
        Method::POST,
        &record_path,
        Some(token),
        json!({"values":{}}),
        StatusCode::CREATED,
    )
    .await;
    let layout_record = layout_record["uid"].as_str().unwrap();
    let layout_upload = format!("/mx/v1/records/{layout_record}/attachments/fields/{field}");
    upload(
        &c,
        &a,
        &layout_upload,
        token,
        1,
        Uuid::new_v4(),
        "layout.bin",
        b"missing layout field",
        StatusCode::BAD_REQUEST,
    )
    .await;
    call(
        &c,
        &a,
        Method::PATCH,
        &format!("{record_path}/{layout_record}"),
        Some(token),
        json!({"base_revision":1,"changes":{"department":"Private folder value"}}),
        StatusCode::OK,
    )
    .await;
    let saved = upload(
        &c,
        &a,
        &layout_upload,
        token,
        2,
        Uuid::new_v4(),
        "layout.bin",
        b"configured folder and prefix",
        StatusCode::CREATED,
    )
    .await;
    assert!(
        !saved.to_string().contains("Private_folder_value"),
        "internal paths can contain restricted fields and must not escape in public locators"
    );
    call(
        &c,
        &a,
        Method::PATCH,
        &format!("{record_path}/{layout_record}"),
        Some(token),
        json!({"base_revision":3,"changes":{"department":"New value"}}),
        StatusCode::OK,
    )
    .await;
    upload(
        &c,
        &b,
        &layout_upload,
        token,
        4,
        Uuid::new_v4(),
        "later.bin",
        b"frozen folder and prefix",
        StatusCode::CREATED,
    )
    .await;
    let paths=query("SELECT logical_key FROM mx_origin.objects WHERE operation_uid IN(SELECT operation_uid FROM mx_workspace.record_file_uploads WHERE record_uid=$1)").bind(layout_record).fetch_all(&db.pool).await.unwrap();
    assert_eq!(paths.len(), 2);
    for p in paths {
        let path: String = p.try_get("logical_key").unwrap();
        assert!(
            path.contains("/Private_folder_value/Documents/")
                && path.contains("/Private_folder_value__")
        );
        assert!(!path.contains("New_value"));
    }
    // Drop the first single-request publication ACK and the next finalize ACK.
    // Retry must receive a strict native ACK before publishing metadata.
    let proxy = finalize_loss_proxy().await;
    let enrolled = query("SELECT * FROM mx_origin.storage_nodes ORDER BY endpoint")
        .fetch_all(&db.pool)
        .await
        .unwrap();
    let first = &enrolled[0];
    let second = &enrolled[1];
    let first_uid = first.try_get::<Uuid, _>("uid").unwrap();
    let second_uid = second.try_get::<Uuid, _>("uid").unwrap();
    db.set_node_state(second_uid, second.try_get("revision").unwrap(), "draining")
        .await
        .unwrap();
    let revision = db
        .set_node_state(first_uid, first.try_get("revision").unwrap(), "draining")
        .await
        .unwrap();
    let mut spec = NodeSpec {
        uid: first_uid,
        endpoint: format!("n1://127.0.0.1:{}", proxy.port),
        fragment: first.try_get("fragment").unwrap(),
        credential_ref: first.try_get("credential_ref").unwrap(),
        ca_ref: None,
    };
    let native = crate::origin::link::Client::new(
        spec.endpoint.clone(),
        spec.fragment.clone(),
        std::env::var(spec.credential_ref.strip_prefix("env:").unwrap()).unwrap(),
        None,
        2,
    )
    .unwrap();
    let observed = serde_json::from_value::<Vec<crate::origin::link::Pool>>(
        native.inspect().await.unwrap()["pools"].clone(),
    )
    .unwrap();
    let revision = db
        .reconfigure_node_verified(&spec, revision, &observed)
        .await
        .unwrap();
    db.set_node_state(first_uid, revision, "active")
        .await
        .unwrap();
    db.refresh_native_health().await.unwrap();
    let fault_record = call(
        &c,
        &a,
        Method::POST,
        &record_path,
        Some(token),
        json!({"values":{"department":"Fault fixture"}}),
        StatusCode::CREATED,
    )
    .await;
    let fault_record = fault_record["uid"].as_str().unwrap();
    let fault_path = format!("/mx/v1/records/{fault_record}/attachments/fields/{field}");
    let fault_op = Uuid::new_v4();
    proxy.refusing.store(true, Ordering::SeqCst);
    upload(
        &c,
        &a,
        &fault_path,
        token,
        1,
        fault_op,
        "fault.bin",
        b"finalize reply loss fixture",
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    let reserved_uid: Uuid = query("SELECT uid FROM mx_origin.objects WHERE operation_uid=$1")
        .bind(fault_op)
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .try_get("uid")
        .unwrap();
    let reserved = db.get_object(reserved_uid).await.unwrap();
    assert_eq!(reserved.state, "reserved");
    assert!(
        reserved.link_key.is_none(),
        "pre-init authentication/transport failure is retryable, not ambiguous allocation"
    );
    proxy.refusing.store(false, Ordering::SeqCst);
    upload(
        &c,
        &a,
        &fault_path,
        token,
        1,
        fault_op,
        "fault.bin",
        b"finalize reply loss fixture",
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    let fault_uid: Uuid = query("SELECT uid FROM mx_origin.objects WHERE operation_uid=$1")
        .bind(fault_op)
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .try_get("uid")
        .unwrap();
    let original = db.get_object(fault_uid).await.unwrap();
    assert_eq!(fault_uid, reserved_uid);
    assert_eq!(original.state, "allocated");
    upload(
        &c,
        &b,
        &fault_path,
        token,
        1,
        fault_op,
        "fault.bin",
        b"finalize reply loss fixture",
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    assert_eq!(db.get_object(fault_uid).await.unwrap().state, "allocated");
    assert_eq!(proxy.drops.load(Ordering::SeqCst), 2);
    proxy.dropping.store(false, Ordering::SeqCst);
    upload(
        &c,
        &b,
        &fault_path,
        token,
        1,
        fault_op,
        "fault.bin",
        b"finalize reply loss fixture",
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(
        db.get_object(fault_uid).await.unwrap().link_key,
        original.link_key
    );
    // Complete body + durable intent survive cancellation of the HTTP caller.
    let detached = call(
        &c,
        &a,
        Method::POST,
        &record_path,
        Some(token),
        json!({"values":{"department":"Detached upload"}}),
        StatusCode::CREATED,
    )
    .await;
    let detached = detached["uid"].as_str().unwrap();
    call(&c,&a,Method::PUT,&format!("/mx/v1/modules/{module}/workflow"),Some(token),json!({"revision":0,"confirm_existing_records":true,"definition":{"enabled":true,"name":"File evidence","kind":"erp","initial_state":"draft","title_field":"department","restart_on_edit":true,"states":[{"key":"draft","name":"Draft"},{"key":"approved","name":"Approved"}],"actions":[{"key":"approve","name":"Approve","from":"draft","to":"approved","access_levels":[0],"creator_policy":"any","required_fields":["documents"],"note_required":false}]}}),StatusCode::OK).await;
    let workflow_path = format!("{record_path}/{detached}/workflow");
    let request_client = c.clone();
    let request_base = b.clone();
    let request_path = format!("/mx/v1/records/{detached}/attachments/fields/{field}");
    let request_token = token.to_owned();
    let detached_op = Uuid::new_v4();
    proxy.paused.store(true, Ordering::SeqCst);
    let request = tokio::spawn(async move {
        upload(
            &request_client,
            &request_base,
            &request_path,
            &request_token,
            1,
            detached_op,
            "detached.bin",
            b"accepted body survives HTTP cancellation",
            StatusCode::CREATED,
        )
        .await
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        proxy.finalized.notified(),
    )
    .await
    .unwrap();
    let staged = call(
        &c,
        &a,
        Method::GET,
        &workflow_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        staged["actions"][0]["missing_fields"],
        json!(["Documents"]),
        "native bytes alone must not satisfy a business file requirement"
    );
    request.abort();
    let _ = request.await;
    proxy.paused.store(false, Ordering::SeqCst);
    proxy.release.notify_one();
    tokio::time::timeout(std::time::Duration::from_secs(5),async {loop {let n:i64=query("SELECT count(*) n FROM mx_workspace.record_files WHERE record_uid=$1 AND deleted_at IS NULL").bind(detached).fetch_one(&db.pool).await.unwrap().try_get("n").unwrap();if n==1{break;}tokio::time::sleep(std::time::Duration::from_millis(20)).await;}}).await.expect("accepted owned transfer must finish after the client disconnects");
    assert_eq!(query("SELECT count(*) n FROM mx_origin.object_references r JOIN mx_origin.objects o ON o.uid=r.object_uid WHERE o.operation_uid=$1 AND r.owner_kind='record_attachment'").bind(detached_op).fetch_one(&db.pool).await.unwrap().try_get::<i64,_>("n").unwrap(),1);
    let committed = call(
        &c,
        &b,
        Method::GET,
        &workflow_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(committed["actions"][0]["missing_fields"], json!([]));
    call(&c,&a,Method::POST,&format!("{workflow_path}/actions"),Some(token),json!({"operation_uid":Uuid::new_v4().to_string(),"action":"approve","configuration_revision":committed["configuration_revision"],"workflow_revision":committed["workflow_revision"],"record_revision":committed["record_revision"],"note":"Verified retained file evidence"}),StatusCode::OK).await;
    let history = call(
        &c,
        &b,
        Method::GET,
        &format!("{record_path}/{detached}/versions"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let approved_snapshot = history["versions"][0]["uid"].as_str().unwrap();
    let snapshot = call(
        &c,
        &b,
        Method::GET,
        &format!("{record_path}/{detached}/versions/{approved_snapshot}"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(snapshot["event"], "workflow_action");
    assert_eq!(snapshot["attachments"].as_array().unwrap().len(), 1);
    let revision = query("SELECT revision FROM mx_origin.storage_nodes WHERE uid=$1")
        .bind(first_uid)
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .try_get("revision")
        .unwrap();
    let revision = db
        .set_node_state(first_uid, revision, "draining")
        .await
        .unwrap();
    spec.endpoint = first.try_get("endpoint").unwrap();
    let restored = crate::origin::link::Client::new(
        spec.endpoint.clone(),
        spec.fragment.clone(),
        std::env::var(spec.credential_ref.strip_prefix("env:").unwrap()).unwrap(),
        None,
        2,
    )
    .unwrap();
    let observed = serde_json::from_value::<Vec<crate::origin::link::Pool>>(
        restored.inspect().await.unwrap()["pools"].clone(),
    )
    .unwrap();
    let revision = db
        .reconfigure_node_verified(&spec, revision, &observed)
        .await
        .unwrap();
    db.set_node_state(first_uid, revision, "active")
        .await
        .unwrap();
    proxy.stop.send(()).unwrap();
    proxy.task.await.unwrap();
    let owners: BTreeSet<Uuid> =
        query("SELECT DISTINCT node_uid FROM mx_origin.objects WHERE state='ready'")
            .fetch_all(&db.pool)
            .await
            .unwrap()
            .iter()
            .map(|r| r.try_get("node_uid").unwrap())
            .collect();
    assert_eq!(owners.len(), 2);
    eprintln!(
        "Native record attachments: {users} distinct concurrent users uploaded and hash-equivalent downloaded across two DML-only PostgreSQL pools and two native N1 owners in {concurrent_elapsed:?}; replay/changed-content rejection, range, shared ticket, deletion/history retention and historical restore passed. Retained {name}. Not full workspace/production qualification."
    );
    stop_a.send(()).unwrap();
    stop_b.send(()).unwrap();
    task_a.await.unwrap();
    task_b.await.unwrap();
    db.close().await;
    other.close().await;
    owner.close().await;
}
