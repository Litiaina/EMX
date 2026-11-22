//! Explicitly enabled real PostgreSQL + existing HTTP contracts, not a release gate.
use super::{
    tests::{config, fixture_root, fresh},
    *,
};
use axum::Extension;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use tokio::sync::oneshot;

const PASSWORD: &str = "Origin test password 2026";

#[tokio::test]
#[ignore = "requires explicitly isolated PostgreSQL cluster"]
async fn real_postgres_isolated_preview_database_boundary() {
    use std::os::unix::fs::PermissionsExt;
    let root = fixture_root();
    let (owner, name) = fresh(&root, "preview").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_preview_app_{}", uuid::Uuid::new_v4().simple());
    query(&format!(
        "CREATE ROLE {role} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS"
    ))
    .execute(&owner.pool)
    .await
    .unwrap();
    setup::grant_runtime(&owner, &role).await.unwrap();
    let folder = root.join(format!(
        "preview-boundary-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir(&folder).unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = folder.join("runtime.json");
    let write = |url: String| {
        std::fs::write(&path,serde_json::to_vec(&json!({"url":url,"local_plaintext":true,"ca_file":null,"max_connections":4,"min_connections":0})).unwrap()).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    };
    write(config(&root, &name).url);
    assert!(
        matches!(
            runtime::open_preview(&path).await,
            Err(Error::Configuration(_))
        ),
        "superuser preview must be refused"
    );
    write(
        config(&root, &name)
            .url
            .replace("user=origin_test", &format!("user={role}")),
    );
    let preview = runtime::open_preview(&path).await.unwrap();
    preview.close().await;
    let (unmarked, unmarked_name) = fresh(&root, "not_preview").await;
    unmarked.migrate_empty().await.unwrap();
    setup::grant_runtime(&unmarked, &role).await.unwrap();
    write(
        config(&root, &unmarked_name)
            .url
            .replace("user=origin_test", &format!("user={role}")),
    );
    assert!(
        matches!(
            runtime::open_preview(&path).await,
            Err(Error::Configuration(_))
        ),
        "a normally named database cannot be adopted as a preview"
    );
    assert!(crate::origin::server_gate().is_err());
    owner.close().await;
    unmarked.close().await;
}

#[tokio::test]
#[ignore = "requires explicitly isolated PostgreSQL cluster"]
async fn real_postgres_workspace_migration_and_read_only_startup() {
    let root = fixture_root();
    let (owner, name) = fresh(&root, "schema_upgrade").await;
    let mut tx = owner.pool.begin().await.unwrap();
    sqlx_core::raw_sql::raw_sql(SCHEMA)
        .execute(&mut *tx)
        .await
        .unwrap();
    let sha: String = Sha256::digest(SCHEMA.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    query("INSERT INTO mx_origin.migrations(version,sha256) VALUES(1,$1)")
        .bind(sha)
        .execute(&mut *tx)
        .await
        .unwrap();
    let uid = uuid::Uuid::new_v4();
    query("INSERT INTO mx_origin.storage_nodes(uid,endpoint,fragment,credential_ref) VALUES($1,'n1://127.0.0.1:49243','preserved','env:PRESERVED')").bind(uid).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let runtime = Database::connect(&config(&root, &name)).await.unwrap();
    assert_eq!(runtime.verify_schema().await.unwrap_err(), Error::Identity);
    let workspace_before: bool =
        query("SELECT EXISTS(SELECT FROM pg_namespace WHERE nspname='mx_workspace') AS present")
            .fetch_one(&owner.pool)
            .await
            .unwrap()
            .try_get("present")
            .unwrap();
    assert!(
        !workspace_before,
        "Runtime validation must not create missing schemas"
    );
    owner.migrate_empty().await.unwrap();
    runtime.verify_schema().await.unwrap();
    let retained: i64 = query("SELECT count(*) AS n FROM mx_origin.storage_nodes WHERE uid=$1")
        .bind(uid)
        .fetch_one(&runtime.pool)
        .await
        .unwrap()
        .try_get("n")
        .unwrap();
    assert_eq!(retained, 1);
    query("UPDATE mx_origin.migrations SET sha256=$1 WHERE version=2")
        .bind("0".repeat(64))
        .execute(&owner.pool)
        .await
        .unwrap();
    assert_eq!(runtime.verify_schema().await.unwrap_err(), Error::Identity);
    assert_eq!(owner.migrate_empty().await.unwrap_err(), Error::Identity);
    let retained: i64 = query("SELECT count(*) AS n FROM mx_origin.storage_nodes WHERE uid=$1")
        .bind(uid)
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .try_get("n")
        .unwrap();
    assert_eq!(retained, 1);
    owner.close().await;
    runtime.close().await;
    println!(
        "Origin workspace migration: v1 federation data preserved, missing workspace schema refused by read-only startup, ordered workspace migrations applied explicitly, tampered migration refused without resetting data. DB retained: {name}."
    );
}
pub(super) async fn api(
    db: Database,
) -> (String, oneshot::Sender<()>, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (close, closed) = oneshot::channel();
    let app = crate::api::route::api_route().layer(Extension(db));
    let task = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = closed.await;
            })
            .await
            .unwrap();
    });
    (base, close, task)
}
pub(super) async fn call(
    client: &Client,
    base: &str,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Value,
    status: StatusCode,
) -> Value {
    let mut request = client.request(method, &format!("{base}{path}"));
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
        "{path} status mismatch (body/credentials withheld)"
    );
    if status == StatusCode::NO_CONTENT {
        return Value::Null;
    }
    response.json().await.unwrap()
}
pub(super) async fn login(
    client: &Client,
    base: &str,
    email: &str,
    password: &str,
    extra: Value,
    status: StatusCode,
) -> Value {
    let mut body = json!({"email":email,"password":password});
    if let Some(extra) = extra.as_object() {
        for (key, value) in extra {
            body[key] = value.clone();
        }
    }
    call(
        client,
        base,
        Method::POST,
        "/mx/v1/auth/authenticate",
        None,
        body,
        status,
    )
    .await
}
fn otp(secret: &str) -> String {
    let key = base32::decode(base32::Alphabet::Rfc4648 { padding: false }, secret).unwrap();
    crate::middleware::totp::generate_totp_from_counter(&key, chrono::Utc::now().timestamp() / 30)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires explicit isolated PostgreSQL fixture and test JWT/bootstrap credentials"]
async fn real_postgres_workspace_identity_http_and_concurrency() {
    assert_eq!(
        std::env::var("MX_ORIGIN_WORKSPACE_TEST_CONFIRM").unwrap(),
        "isolated-http-identities"
    );
    let setup_key = std::env::var("AUTH_KEYS").unwrap();
    assert!(!setup_key.is_empty() && !setup_key.contains(','));
    assert!(std::env::var("JWT_SECRET").unwrap().len() >= 32);
    let root = fixture_root();
    let legacy = std::path::PathBuf::from(&crate::config::load_config::CONFIG.database.db_path);
    assert!(legacy.starts_with("/mnt/HDD1TB001/mx-origin-tests/"));
    assert!(
        !legacy.exists(),
        "Legacy SQLite sentinel must not already exist"
    );
    let (owner, name) = fresh(&root, "workspace").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_app_{}", uuid::Uuid::new_v4().simple());
    query(&format!(
        "CREATE ROLE {role} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS"
    ))
    .execute(&owner.pool)
    .await
    .unwrap();
    super::setup::grant_runtime(&owner, &role).await.unwrap();
    let runtime_config = || {
        let mut c = config(&root, &name);
        c.url = c.url.replace("user=origin_test", &format!("user={role}"));
        c
    };
    let db = Database::connect(&runtime_config()).await.unwrap();
    db.verify_schema().await.unwrap();
    owner.close().await;
    assert!(
        query("CREATE TABLE mx_workspace.forbidden(id integer)")
            .execute(&db.pool)
            .await
            .is_err()
    );
    let second = Database::connect(&runtime_config()).await.unwrap();
    second.verify_schema().await.unwrap();
    let (a, close_a, task_a) = api(db.clone()).await;
    let (b, close_b, task_b) = api(second.clone()).await;
    let client = Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .unwrap();
    let status = call(
        &client,
        &a,
        Method::GET,
        "/mx/v1/auth/bootstrap/status",
        None,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(status["setup_required"], true);
    let branding = call(
        &client,
        &a,
        Method::GET,
        "/mx/v1/deployment/config",
        None,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(branding["config"]["branding"]["display_name"], "MX Origin");
    call(
        &client,
        &a,
        Method::GET,
        "/mx/v1/drive/items",
        None,
        Value::Null,
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        None,
        json!({"email":"admin@test.local","password":PASSWORD,"name":"Administrator"}),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    let started = std::time::Instant::now();
    let mut tasks = Vec::new();
    for index in 0..12 {
        let client = client.clone();
        let base = if index % 2 == 0 { a.clone() } else { b.clone() };
        let key = setup_key.clone();
        tasks.push(tokio::spawn(async move {
            client.post(format!("{base}/mx/v1/auth/create")).bearer_auth(key).json(&json!({"email":"admin@test.local","password":PASSWORD,"name":"Administrator","access_level":3})).send().await.unwrap().status()
        }));
    }
    let mut created = 0;
    for task in tasks {
        let status = task.await.unwrap();
        if status == StatusCode::CREATED {
            created += 1;
        } else {
            assert_eq!(status, StatusCode::CONFLICT);
        }
    }
    assert_eq!(created, 1);
    assert_eq!(db.account_count().await.unwrap(), 1);
    let setup = call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/auth/bootstrap/status",
        None,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(setup["setup_required"], false);
    login(
        &client,
        &a,
        "admin@test.local",
        "wrong",
        Value::Null,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    let admin = login(
        &client,
        &a,
        "admin@test.local",
        PASSWORD,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(admin["access_level"], 0);
    let administrator = admin["access_token"].as_str().unwrap().to_owned();
    call(
        &client,
        &b,
        Method::POST,
        "/mx/v1/auth/refresh",
        None,
        json!({"refresh_token":administrator}),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/auth/session",
        admin["refresh_token"].as_str(),
        Value::Null,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    call(
        &client,
        &b,
        Method::POST,
        "/mx/v1/auth/refresh",
        None,
        json!({"refresh_token":admin["refresh_token"]}),
        StatusCode::OK,
    )
    .await;
    for (email, role) in [("editor@test.local", 2), ("viewer@test.local", 3)] {
        call(
            &client,
            &a,
            Method::POST,
            "/mx/v1/user/create",
            Some(&administrator),
            json!({"email":email,"password":PASSWORD,"name":email,"access_level":role}),
            StatusCode::CREATED,
        )
        .await;
    }
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/user/create",
        Some(&administrator),
        json!({"email":"editor@test.local","password":PASSWORD,"name":"Duplicate"}),
        StatusCode::CONFLICT,
    )
    .await;
    call(
        &client,
        &a,
        Method::PATCH,
        "/mx/v1/auth/modify",
        Some(&administrator),
        json!({"filter":"uid","value":admin["uid"],"access_level":3}),
        StatusCode::BAD_REQUEST,
    )
    .await;

    // 100 unique accounts, then 100 simultaneous real password logins across
    // two independent API routers/pools. No global writer or DB-held hashing.
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(101));
    let mut tasks = Vec::new();
    for index in 0..100 {
        let (client, base, token, barrier) = (
            client.clone(),
            if index % 2 == 0 { a.clone() } else { b.clone() },
            administrator.clone(),
            barrier.clone(),
        );
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            call(&client,&base,Method::POST,"/mx/v1/user/create",Some(&token),json!({"email":format!("concurrent-{index}@test.local"),"password":PASSWORD,"name":format!("Concurrent {index}"),"access_level":3}),StatusCode::CREATED).await;
        }));
    }
    barrier.wait().await;
    for task in tasks {
        task.await.unwrap();
    }
    assert_eq!(db.account_count().await.unwrap(), 103);
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(101));
    let mut tasks = Vec::new();
    for index in 0..100 {
        let (client, base, barrier) = (
            client.clone(),
            if index % 2 == 0 { a.clone() } else { b.clone() },
            barrier.clone(),
        );
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            let auth = login(
                &client,
                &base,
                &format!("concurrent-{index}@test.local"),
                PASSWORD,
                Value::Null,
                StatusCode::OK,
            )
            .await;
            let session = call(
                &client,
                &base,
                Method::GET,
                "/mx/v1/auth/session",
                auth["access_token"].as_str(),
                Value::Null,
                StatusCode::OK,
            )
            .await;
            assert_eq!(session["access_level"], 3);
            let preferences = json!({"theme":if index%2==0{"dark"}else{"light"},"font_size_px":18});
            call(
                &client,
                &base,
                Method::PUT,
                "/mx/v1/account/preferences",
                auth["access_token"].as_str(),
                json!({"revision":0,"preferences":preferences}),
                StatusCode::OK,
            )
            .await;
            let saved = call(
                &client,
                &base,
                Method::GET,
                "/mx/v1/account/preferences",
                auth["access_token"].as_str(),
                Value::Null,
                StatusCode::OK,
            )
            .await;
            assert_eq!(saved["preferences"]["font_size_px"], 18);
        }));
    }
    barrier.wait().await;
    for task in tasks {
        task.await.unwrap();
    }
    let users = call(
        &client,
        &b,
        Method::POST,
        "/mx/v1/auth/get",
        Some(&administrator),
        json!({"filter":"all","value":""}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(users["users"].as_array().unwrap().len(), 103);
    assert!(!users.to_string().contains("password_hash"));
    assert!(!users.to_string().contains("totp_secret"));

    let editor = login(
        &client,
        &a,
        "editor@test.local",
        PASSWORD,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let editor_token = editor["access_token"].as_str().unwrap();
    let blank = call(
        &client,
        &a,
        Method::GET,
        "/mx/v1/modules",
        Some(&administrator),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(
        blank["modules"].as_array().unwrap().is_empty(),
        "Fresh Origin must have no starter module"
    );
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/admin/modules",
        Some(editor_token),
        json!({"name":"Not allowed"}),
        StatusCode::FORBIDDEN,
    )
    .await;
    let created_module=call(&client,&a,Method::POST,"/mx/v1/admin/modules",Some(&administrator),json!({"name":"Requests","position":77,"config":{"record_visibility":"creator","layout":{"kind":"board"}}}),StatusCode::CREATED).await;
    let module = created_module["module"]["uid"].as_str().unwrap();
    assert_eq!(created_module["module"]["position"], 77);
    assert_eq!(
        created_module["module"]["config"]["layout"]["kind"],
        "board"
    );
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/admin/modules",
        Some(&administrator),
        json!({"name":"Invalid","config":{"record_visibility":"everyone"}}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let mut module_tasks = Vec::new();
    for index in 0..20 {
        let (client, base, token) = (
            client.clone(),
            if index % 2 == 0 { a.clone() } else { b.clone() },
            administrator.clone(),
        );
        module_tasks.push(tokio::spawn(async move {
            call(
                &client,
                &base,
                Method::POST,
                "/mx/v1/admin/modules",
                Some(&token),
                json!({"name":"Teams"}),
                StatusCode::CREATED,
            )
            .await
        }));
    }
    let mut slugs = std::collections::HashSet::new();
    let mut positions = std::collections::HashSet::new();
    for task in module_tasks {
        let value = task.await.unwrap();
        slugs.insert(value["module"]["slug"].as_str().unwrap().to_owned());
        positions.insert(value["module"]["position"].as_i64().unwrap());
    }
    assert_eq!(slugs.len(), 20);
    assert_eq!(positions.len(), 20);
    let denied = call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/modules",
        Some(editor_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(denied["modules"].as_array().unwrap().is_empty());
    let grants_path = format!(
        "/mx/v1/admin/accounts/{}/modules",
        editor["uid"].as_str().unwrap()
    );
    let initial_grants = call(
        &client,
        &a,
        Method::GET,
        &grants_path,
        Some(&administrator),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(initial_grants["revision"], 0);
    let grant = json!({"module_uid":module,"can_read":true,"can_create":true,"can_update":true,"can_delete":true,"can_configure":true,"can_report":true,"can_attachments":true});
    call(
        &client,
        &b,
        Method::PUT,
        &grants_path,
        Some(&administrator),
        json!({"revision":0,"grants":[grant]}),
        StatusCode::OK,
    )
    .await;
    let allowed = call(
        &client,
        &a,
        Method::GET,
        "/mx/v1/modules",
        Some(editor_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(allowed["modules"].as_array().unwrap().len(), 1);
    assert_eq!(
        allowed["modules"][0]["effective_permission"]["can_create"],
        true
    );
    assert_eq!(
        allowed["modules"][0]["effective_permission"]["can_delete"],
        false
    );
    assert_eq!(
        allowed["modules"][0]["effective_permission"]["can_configure"],
        false
    );
    let mut grant_tasks = Vec::new();
    for index in 0..10 {
        let (client, base, token, path, grant) = (
            client.clone(),
            if index % 2 == 0 { a.clone() } else { b.clone() },
            administrator.clone(),
            grants_path.clone(),
            grant.clone(),
        );
        grant_tasks.push(tokio::spawn(async move {
            client
                .put(format!("{base}{path}"))
                .bearer_auth(token)
                .json(&json!({"revision":1,"grants":[grant]}))
                .send()
                .await
                .unwrap()
                .status()
        }));
    }
    let mut saved = 0;
    for task in grant_tasks {
        let status = task.await.unwrap();
        if status == StatusCode::OK {
            saved += 1;
        } else {
            assert_eq!(status, StatusCode::CONFLICT);
        }
    }
    assert_eq!(saved, 1);
    call(
        &client,
        &a,
        Method::PUT,
        &grants_path,
        Some(&administrator),
        json!({"revision":2,"grants":[]}),
        StatusCode::OK,
    )
    .await;
    let denied = call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/modules",
        Some(editor_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(denied["modules"].as_array().unwrap().is_empty());
    call(
        &client,
        &a,
        Method::DELETE,
        &format!("/mx/v1/admin/modules/{module}"),
        Some(&administrator),
        json!({}),
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    let events: i64 =
        query("SELECT count(*) AS n FROM mx_workspace.events WHERE kind LIKE 'module.%'")
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .try_get("n")
            .unwrap();
    assert_eq!(
        events, 24,
        "Module creation/grant events must commit atomically and losing CAS claims must not emit events"
    );
    let initial = call(
        &client,
        &a,
        Method::GET,
        "/mx/v1/account/preferences",
        Some(editor_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(initial["revision"], 0);
    call(
        &client,
        &a,
        Method::PUT,
        "/mx/v1/account/preferences",
        Some(editor_token),
        json!({"revision":0,"preferences":{"font_size_px":99}}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let mut pref_tasks = Vec::new();
    for index in 0..10 {
        let (client, base, token) = (
            client.clone(),
            if index % 2 == 0 { a.clone() } else { b.clone() },
            editor_token.to_owned(),
        );
        pref_tasks.push(tokio::spawn(async move {client.put(format!("{base}/mx/v1/account/preferences")).bearer_auth(token).json(&json!({"revision":0,"preferences":{"theme":"dark","font_size_px":20,"module_reading":{"personal-test":{"bold_fields":["name"]}}}})).send().await.unwrap().status()}));
    }
    let mut saved = 0;
    for task in pref_tasks {
        let status = task.await.unwrap();
        if status == StatusCode::OK {
            saved += 1;
        } else {
            assert_eq!(status, StatusCode::CONFLICT);
        }
    }
    assert_eq!(saved, 1);
    let actual = call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/account/preferences",
        Some(editor_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(actual["revision"], 1);
    assert_eq!(actual["preferences"]["theme"], "dark");
    let admin_prefs = call(
        &client,
        &a,
        Method::GET,
        "/mx/v1/account/preferences",
        Some(&administrator),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        admin_prefs["revision"], 0,
        "Personal settings must not cross accounts"
    );
    call(
        &client,
        &b,
        Method::PUT,
        "/mx/v1/admin/deployment-config",
        Some(editor_token),
        json!({"config":{}}),
        StatusCode::FORBIDDEN,
    )
    .await;
    let appearance=call(&client,&b,Method::PUT,"/mx/v1/admin/deployment-config",Some(&administrator),json!({"config":{"branding":{"display_name":"Origin test organization"},"appearance":{"default_theme":"dark","primary_color":"#12FF34"}}}),StatusCode::OK).await;
    assert_eq!(
        appearance["config"]["appearance"]["primary_color"],
        "#12ff34"
    );
    let limits = call(
        &client,
        &a,
        Method::GET,
        "/mx/v1/uploads/limits",
        Some(editor_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let revision = limits["revision"].as_i64().unwrap();
    call(
        &client,
        &a,
        Method::PUT,
        "/mx/v1/admin/upload-limits",
        Some(editor_token),
        json!({"revision":revision,"settings":{"record_max_size_mb":0}}),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        "/mx/v1/admin/upload-limits",
        Some(&administrator),
        json!({"revision":revision,"settings":{"record_max_size_mb":1.5}}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let policy=call(&client,&a,Method::PUT,"/mx/v1/admin/upload-limits",Some(&administrator),json!({"revision":revision,"settings":{"record_max_size_mb":0,"collaboration_max_size_mb":80}}),StatusCode::OK).await;
    assert_eq!(policy["record_max_size_bytes"], 0);
    assert_eq!(policy["collaboration_max_size_bytes"], 80 * 1024 * 1024);
    call(
        &client,
        &a,
        Method::PUT,
        "/mx/v1/admin/upload-limits",
        Some(&administrator),
        json!({"revision":revision,"settings":{"record_max_size_mb":1}}),
        StatusCode::CONFLICT,
    )
    .await;
    call(&client,&b,Method::PUT,"/mx/v1/admin/deployment-config",Some(&administrator),json!({"config":{"branding":{"display_name":"Origin test organization"},"uploads":{"record_max_size_mb":1}}}),StatusCode::OK).await;
    let kept = call(
        &client,
        &a,
        Method::GET,
        "/mx/v1/uploads/limits",
        Some(editor_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        kept["record_max_size_bytes"], 0,
        "Stale branding must preserve the separate upload policy"
    );
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/user/create",
        Some(editor_token),
        json!({"email":"not-admin@test.local","password":PASSWORD,"name":"Denied"}),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(&client,&a,Method::PATCH,"/mx/v1/user/modify",Some(editor_token),json!({"email":"editor@test.local","password":PASSWORD,"new_name":"Still editor","access_level":0}),StatusCode::OK).await;
    let session = call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/auth/session",
        Some(editor_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(session["access_level"], 2);
    call(
        &client,
        &a,
        Method::PATCH,
        "/mx/v1/auth/modify",
        Some(&administrator),
        json!({"filter":"uid","value":editor["uid"],"access_level":3}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/auth/session",
        Some(editor_token),
        Value::Null,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/auth/refresh",
        None,
        json!({"refresh_token":editor["refresh_token"]}),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    let editor = login(
        &client,
        &b,
        "editor@test.local",
        PASSWORD,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(editor["access_level"], 3);
    let token = editor["access_token"].as_str().unwrap();
    let changed = call(
        &client,
        &a,
        Method::PATCH,
        "/mx/v1/account/profile",
        Some(token),
        json!({"current_password":PASSWORD,"name":"Updated name"}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(changed["session_invalidated"], false);
    call(
        &client,
        &a,
        Method::PATCH,
        "/mx/v1/account/profile",
        Some(token),
        json!({"current_password":"wrong","name":"Denied"}),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    let changed = call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/account/password",
        Some(token),
        json!({"current_password":PASSWORD,"new_password":"Changed password 2026"}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(changed["session_invalidated"], true);
    call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/auth/session",
        Some(token),
        Value::Null,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    login(
        &client,
        &a,
        "editor@test.local",
        PASSWORD,
        Value::Null,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    login(
        &client,
        &b,
        "editor@test.local",
        "Changed password 2026",
        Value::Null,
        StatusCode::OK,
    )
    .await;

    let viewer = login(
        &client,
        &a,
        "viewer@test.local",
        PASSWORD,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let token = viewer["access_token"].as_str().unwrap();
    let pending = call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/account/totp/enroll",
        Some(token),
        json!({"password":PASSWORD}),
        StatusCode::OK,
    )
    .await;
    assert!(
        pending["qr_code_data_url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    query("UPDATE mx_workspace.users SET totp_pending_created_at=totp_pending_created_at-601 WHERE uid=$1").bind(viewer["uid"].as_str().unwrap()).execute(&db.pool).await.unwrap();
    call(
        &client,
        &b,
        Method::POST,
        "/mx/v1/account/totp/confirm",
        Some(token),
        json!({"password":PASSWORD,"otp":otp(pending["secret"].as_str().unwrap())}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/account/totp/enroll",
        Some(token),
        json!({"password":PASSWORD}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &b,
        Method::DELETE,
        "/mx/v1/account/totp/enroll",
        Some(token),
        json!({"password":PASSWORD}),
        StatusCode::OK,
    )
    .await;
    let pending = call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/account/totp/enroll",
        Some(token),
        json!({"password":PASSWORD}),
        StatusCode::OK,
    )
    .await;
    let secret = pending["secret"].as_str().unwrap();
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/account/totp/confirm",
        Some(token),
        json!({"password":PASSWORD,"otp":"not-a-code"}),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    let confirmed = call(
        &client,
        &b,
        Method::POST,
        "/mx/v1/account/totp/confirm",
        Some(token),
        json!({"password":PASSWORD,"otp":otp(secret)}),
        StatusCode::OK,
    )
    .await;
    let codes = confirmed["recovery_codes"].as_array().unwrap();
    assert_eq!(codes.len(), 10);
    call(
        &client,
        &a,
        Method::GET,
        "/mx/v1/auth/session",
        Some(token),
        Value::Null,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    login(
        &client,
        &a,
        "viewer@test.local",
        PASSWORD,
        Value::Null,
        StatusCode::BAD_REQUEST,
    )
    .await;
    let authenticated = login(
        &client,
        &a,
        "viewer@test.local",
        PASSWORD,
        json!({"otp":otp(secret)}),
        StatusCode::OK,
    )
    .await;
    let token = authenticated["access_token"].as_str().unwrap();
    // Two pools race the same single-use recovery code: only one can succeed.
    let mut tasks = Vec::new();
    for index in 0..20 {
        let (client, base, code) = (
            client.clone(),
            if index % 2 == 0 { a.clone() } else { b.clone() },
            codes[0].clone(),
        );
        tasks.push(tokio::spawn(async move {
            client
                .post(format!("{base}/mx/v1/auth/authenticate"))
                .json(
                    &json!({"email":"viewer@test.local","password":PASSWORD,"recovery_code":code}),
                )
                .send()
                .await
                .unwrap()
                .status()
        }));
    }
    let mut successes = 0;
    for task in tasks {
        let status = task.await.unwrap();
        if status == StatusCode::OK {
            successes += 1;
        } else {
            assert_eq!(status, StatusCode::UNAUTHORIZED);
        }
    }
    assert_eq!(successes, 1);
    // Failed business mutation rolls back consumption of its recovery code.
    call(
        &client,
        &a,
        Method::PATCH,
        "/mx/v1/account/profile",
        Some(token),
        json!({"current_password":PASSWORD,"recovery_code":codes[1],"email":"editor@test.local"}),
        StatusCode::CONFLICT,
    )
    .await;
    login(
        &client,
        &b,
        "viewer@test.local",
        PASSWORD,
        json!({"recovery_code":codes[1]}),
        StatusCode::OK,
    )
    .await;
    let regenerated = call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/account/recovery-codes/regenerate",
        Some(token),
        json!({"password":PASSWORD,"recovery_code":codes[2]}),
        StatusCode::OK,
    )
    .await;
    login(
        &client,
        &a,
        "viewer@test.local",
        PASSWORD,
        json!({"recovery_code":codes[3]}),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    let authenticated = login(
        &client,
        &b,
        "viewer@test.local",
        PASSWORD,
        json!({"recovery_code":regenerated["recovery_codes"][0]}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &a,
        Method::DELETE,
        "/mx/v1/account/totp",
        authenticated["access_token"].as_str(),
        json!({"password":PASSWORD,"recovery_code":regenerated["recovery_codes"][1]}),
        StatusCode::OK,
    )
    .await;
    let viewer = login(
        &client,
        &b,
        "viewer@test.local",
        PASSWORD,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let reset_path = format!(
        "/mx/v1/admin/accounts/{}/password-reset",
        viewer["uid"].as_str().unwrap()
    );
    call(
        &client,
        &a,
        Method::POST,
        &reset_path,
        Some(&administrator),
        json!({"new_password":"Administrator reset 2026","admin_password":"wrong"}),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/auth/session",
        viewer["access_token"].as_str(),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        &reset_path,
        Some(&administrator),
        json!({"new_password":"Administrator reset 2026","admin_password":PASSWORD}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/auth/session",
        viewer["access_token"].as_str(),
        Value::Null,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    let viewer = login(
        &client,
        &b,
        "viewer@test.local",
        "Administrator reset 2026",
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        &format!(
            "/mx/v1/admin/accounts/{}/security-reset",
            viewer["uid"].as_str().unwrap()
        ),
        Some(&administrator),
        json!({"admin_password":PASSWORD}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/auth/session",
        viewer["access_token"].as_str(),
        Value::Null,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    let editor = login(
        &client,
        &b,
        "editor@test.local",
        "Changed password 2026",
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &a,
        Method::DELETE,
        "/mx/v1/user/delete",
        editor["access_token"].as_str(),
        json!({"email":"editor@test.local","password":"Changed password 2026"}),
        StatusCode::NO_CONTENT,
    )
    .await;
    call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/auth/session",
        editor["access_token"].as_str(),
        Value::Null,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    call(
        &client,
        &a,
        Method::DELETE,
        "/mx/v1/auth/delete",
        Some(&administrator),
        json!({"filter":"email","value":"viewer@test.local"}),
        StatusCode::OK,
    )
    .await;
    let audit = call(
        &client,
        &a,
        Method::GET,
        "/mx/v1/admin/audit?limit=200",
        Some(&administrator),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(audit["total"].as_i64().unwrap() > 100);
    assert!(!audit.to_string().contains(PASSWORD));
    assert!(
        query("UPDATE mx_workspace.audit_log SET action='changed'")
            .execute(&db.pool)
            .await
            .is_err()
    );
    assert!(
        query("DELETE FROM mx_workspace.audit_log")
            .execute(&db.pool)
            .await
            .is_err()
    );
    assert!(
        !legacy.exists(),
        "HTTP port touched the inherited SQLite filename"
    );
    let _ = close_a.send(());
    let _ = close_b.send(());
    task_a.await.unwrap();
    task_b.await.unwrap();
    db.close().await;
    second.close().await;
    let reopened = Database::connect(&runtime_config()).await.unwrap();
    reopened.verify_schema().await.unwrap();
    assert_eq!(reopened.account_count().await.unwrap(), 101);
    reopened.close().await;
    println!(
        "Origin real PostgreSQL HTTP port passed: first-admin race; 100 unique concurrent account creates/logins/sessions/preferences across two non-superuser pools; module creation/slug/position/grant CAS races and default denial; personal settings isolation, deployment appearance and upload policy; revocation, TOTP, recovery race/rollback, resets, deletion, append-only audit and no SQLite access ({:?}). Retained DB {name}. NOT complete workspace or release qualification.",
        started.elapsed()
    );
}
