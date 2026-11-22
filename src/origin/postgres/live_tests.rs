use super::{
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
    *,
};
use crate::middleware::auth::Claims;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

async fn drain(db: &Database) {
    while db.publish_live_batch().await.unwrap() {}
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated PostgreSQL, HTTP identities and Node with native WebSocket"]
async fn real_postgres_shared_live_order_replay_privacy_and_hundred_sockets() {
    let root = fixture_root();
    let (owner, name) = fresh(&root, "live").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_live_{}", Uuid::new_v4().simple());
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
    let (a, close_a, task_a) = api(db.clone()).await;
    let (b, close_b, task_b) = api(other.clone()).await;
    let c = Client::new();
    let health_url = "/mx/v1/system/update-health";
    let ready = call(
        &c,
        &a,
        Method::GET,
        health_url,
        None,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(ready["ready"], true);
    assert_eq!(ready["configured"], false);
    assert_eq!(ready["active_call_participants"], 0);
    let password = "Origin live fixture password 2026";
    call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&std::env::var("AUTH_KEYS").unwrap()),
        json!({"email":"admin@live.test","name":"Live Administrator","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let auth = login(
        &c,
        &a,
        "admin@live.test",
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
        json!({"name":"Shared delivery","config":{"record_visibility":"creator"}}),
        StatusCode::CREATED,
    )
    .await;
    let module = module["module"]["uid"].as_str().unwrap();
    call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/admin/modules/{module}/fields"),
        Some(token),
        json!({"key":"status","label":"Status","field_type":"text"}),
        StatusCode::CREATED,
    )
    .await;
    let record = call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/modules/{module}/records"),
        Some(token),
        json!({"values":{}}),
        StatusCode::CREATED,
    )
    .await;
    let record = record["uid"].as_str().unwrap();
    let r = query("SELECT * FROM mx_workspace.users WHERE email='admin@live.test'")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let root_claims = Claims {
        uid: r.try_get("uid").unwrap(),
        email: r.try_get("email").unwrap(),
        access_level: 0,
        auth_version: 1,
        token_kind: "access".into(),
        exp: (chrono::Utc::now().timestamp() + 3600) as usize,
    };
    let hash: String = r.try_get("password_hash").unwrap();
    drain(&db).await;
    // An identity sequence assigned BEFORE commit cannot be a replay cursor.
    // Commit the later source event first, then publish the old uncommitted one.
    let mut early = db.pool.begin().await.unwrap();
    let early_id = Uuid::new_v4();
    let later_id = Uuid::new_v4();
    for (id, connection) in [(early_id, &mut *early)] {
        query("INSERT INTO mx_workspace.events(event_uid,actor_uid,kind,payload,created_at) VALUES($1,$2,'record.updated',$3,0)").bind(id).bind(&root_claims.uid).bind(sqlx_core::types::Json(json!({"module_uid":module,"record_uid":record}))).execute(connection).await.unwrap();
    }
    let mut later = other.pool.begin().await.unwrap();
    query("INSERT INTO mx_workspace.events(event_uid,actor_uid,kind,payload,created_at) VALUES($1,$2,'record.updated',$3,0)").bind(later_id).bind(&root_claims.uid).bind(sqlx_core::types::Json(json!({"module_uid":module,"record_uid":record}))).execute(&mut *later).await.unwrap();
    later.commit().await.unwrap();
    drain(&other).await;
    let before: i64 = query("SELECT sequence FROM mx_workspace.live_clock WHERE singleton")
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .try_get("sequence")
        .unwrap();
    early.commit().await.unwrap();
    drain(&db).await;
    let page = other.live_page(&root_claims, before).await.unwrap();
    assert!(
        page.messages
            .iter()
            .any(|m| m["type"] == "record.updated" && m["payload"]["record_uid"] == record),
        "a late commit with an earlier event ID must not be missed"
    );
    let ticket = db.new_live_ticket(&root_claims).await.unwrap();
    let ticket = Uuid::parse_str(ticket["ticket"].as_str().unwrap()).unwrap();
    let (x, y) = tokio::join!(
        db.consume_live_ticket(ticket),
        other.consume_live_ticket(ticket)
    );
    assert_ne!(x.is_ok(), y.is_ok());

    // Inject failure after selecting jobs: neither publication position nor
    // retirement may commit without its delivery rows.
    let before: i64 = query("SELECT sequence FROM mx_workspace.live_clock WHERE singleton")
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .try_get("sequence")
        .unwrap();
    let mut tx = db.pool.begin().await.unwrap();
    modules::event(&mut tx, &root_claims, None, "presence.changed", json!({}))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    query("CREATE FUNCTION mx_workspace.test_live_fail() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'injected live publication failure'; END $$").execute(&owner.pool).await.unwrap();
    query("CREATE TRIGGER test_live_fail BEFORE INSERT ON mx_workspace.live_publications FOR EACH ROW EXECUTE FUNCTION mx_workspace.test_live_fail()").execute(&owner.pool).await.unwrap();
    assert!(db.publish_live_batch().await.is_err());
    assert_eq!(
        query("SELECT sequence FROM mx_workspace.live_clock WHERE singleton")
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .try_get::<i64, _>("sequence")
            .unwrap(),
        before
    );
    assert_eq!(
        query("SELECT count(*) n FROM mx_workspace.live_pending")
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .try_get::<i64, _>("n")
            .unwrap(),
        1
    );
    query("DROP TRIGGER test_live_fail ON mx_workspace.live_publications")
        .execute(&owner.pool)
        .await
        .unwrap();
    drain(&other).await;

    // Distinct real accounts with signed fixture sessions. Login/password/TOTP
    // concurrency is covered separately; this scenario measures live delivery.
    let mut identities = Vec::new();
    let mut tx = db.pool.begin().await.unwrap();
    for i in 0..100 {
        let uid = Uuid::new_v4().to_string();
        let email = format!("live-{i}@origin.test");
        query("INSERT INTO mx_workspace.users(uid,email,password_hash,name,created_at,access_level) VALUES($1,$2,$3,$2,0,2)").bind(&uid).bind(&email).bind(&hash).execute(&mut *tx).await.unwrap();
        query("INSERT INTO mx_workspace.module_account_permissions(module_uid,user_uid,can_read,can_create,can_update,can_attachments,updated_at) VALUES($1,$2,true,true,true,true,0)").bind(module).bind(&uid).execute(&mut *tx).await.unwrap();
        let claims = Claims {
            uid: uid.clone(),
            email,
            access_level: 2,
            auth_version: 1,
            token_kind: "access".into(),
            exp: (chrono::Utc::now().timestamp() + 3600) as usize,
        };
        let token = jsonwebtoken::encode(
            &jsonwebtoken::Header::default(),
            &claims,
            &jsonwebtoken::EncodingKey::from_secret(
                std::env::var("JWT_SECRET").unwrap().as_bytes(),
            ),
        )
        .unwrap();
        identities.push(json!({"uid":uid,"token":token}));
    }
    tx.commit().await.unwrap();
    let mut workers = Vec::new();
    for db in [db.clone(), other.clone()] {
        workers.push(tokio::spawn(
            crate::origin::workspace::live::publication_worker(db.clone()),
        ));
        workers.push(tokio::spawn(
            crate::origin::workspace::notifications::delivery_worker(db),
        ));
    }
    let node = std::env::var("MX_ORIGIN_NODE")
        .expect("set MX_ORIGIN_NODE to the existing Node 24 executable; no downloads in tests");
    let mut child = tokio::process::Command::new(node);
    child
        .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("deploy/test_origin_live.mjs"))
        .env(
            "MX_ORIGIN_LIVE_FIXTURE",
            json!({"a":a,"b":b,"admin":token,"module":module,"users":identities}).to_string(),
        )
        .kill_on_drop(true);
    let result = tokio::time::timeout(std::time::Duration::from_secs(120), child.output())
        .await
        .expect("shared socket scenario exceeded its deadline")
        .unwrap();
    for worker in workers {
        worker.abort();
        let _ = worker.await;
    }
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    eprintln!(
        "Origin shared live: {}. Commit-order replay, one-time ticket race and publication rollback also passed. Retained {name}. Not browser/OS or full-workspace qualification.",
        String::from_utf8_lossy(&result.stdout)
    );
    db.close().await;
    let unavailable = call(
        &c,
        &a,
        Method::GET,
        health_url,
        None,
        Value::Null,
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    assert_eq!(unavailable["ready"], false);
    assert!(unavailable["active_call_participants"].is_null());
    let peer = call(
        &c,
        &b,
        Method::GET,
        health_url,
        None,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(peer["ready"], true);
    close_a.send(()).unwrap();
    close_b.send(()).unwrap();
    task_a.await.unwrap();
    task_b.await.unwrap();
    other.close().await;
    owner.close().await;
}
