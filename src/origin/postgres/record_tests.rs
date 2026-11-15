use super::{
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
    *,
};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires explicitly isolated PostgreSQL and synthetic HTTP authentication"]
async fn real_postgres_record_http_concurrency_conflicts_links_and_privacy() {
    assert_eq!(
        std::env::var("MX_ORIGIN_WORKSPACE_TEST_CONFIRM").unwrap(),
        "isolated-http-identities"
    );
    let root = fixture_root();
    let (owner, name) = fresh(&root, "records").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_app_{}", uuid::Uuid::new_v4().simple());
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
    let (a, stop_a, task_a) = api(db.clone()).await;
    let (b, stop_b, task_b) = api(other.clone()).await;
    let client = Client::builder()
        .timeout(std::time::Duration::from_secs(90))
        .build()
        .unwrap();
    let password = "Origin records fixture 2026";
    let key = std::env::var("AUTH_KEYS").unwrap();
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&key),
        json!({"email":"admin@records.test","password":password,"name":"Administrator"}),
        StatusCode::CREATED,
    )
    .await;
    let admin = login(
        &client,
        &a,
        "admin@records.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let token = admin["access_token"].as_str().unwrap();
    let module = call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/admin/modules",
        Some(token),
        json!({"name":"Requests"}),
        StatusCode::CREATED,
    )
    .await;
    let module = module["module"]["uid"].as_str().unwrap().to_owned();
    let employees = call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/admin/modules",
        Some(token),
        json!({"name":"Employees"}),
        StatusCode::CREATED,
    )
    .await;
    let employees = employees["module"]["uid"].as_str().unwrap().to_owned();
    let path = format!("/mx/v1/modules/{module}/records");
    let fields = format!("/mx/v1/admin/modules/{module}/fields");
    let epath = format!("/mx/v1/modules/{employees}/records");
    let efields = format!("/mx/v1/admin/modules/{employees}/fields");
    for (key, kind, extra) in [
        ("name", "text", json!({"required":true})),
        (
            "amount",
            "integer",
            json!({"config":{"table_summary":"sum"}}),
        ),
        ("other", "text", json!({})),
        ("serial", "auto_number", json!({})),
        ("unique_code", "text", json!({"unique_value":true})),
        (
            "hidden",
            "text",
            json!({"config":{"access_scope":"administrators"}}),
        ),
        (
            "doubled",
            "formula",
            json!({"config":{"expression":"amount*2","decimals":0}}),
        ),
    ] {
        let mut v = json!({"key":key,"label":key,"field_type":kind});
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        call(
            &client,
            &a,
            Method::POST,
            &fields,
            Some(token),
            v,
            StatusCode::CREATED,
        )
        .await;
    }
    for (key, kind) in [("name", "text"), ("quota", "integer")] {
        call(
            &client,
            &a,
            Method::POST,
            &efields,
            Some(token),
            json!({"key":key,"label":key,"field_type":kind}),
            StatusCode::CREATED,
        )
        .await;
    }
    let employee = call(
        &client,
        &a,
        Method::POST,
        &epath,
        Some(token),
        json!({"values":{"name":"Employee One","quota":5}}),
        StatusCode::CREATED,
    )
    .await;
    let employee = employee["uid"].as_str().unwrap();
    call(&client,&a,Method::POST,&fields,Some(token),json!({"key":"employee","label":"Employee","field_type":"relationship","config":{"target_module_uid":employees,"label_field":"name","auto_fill":[{"source_field":"quota","target_field":"amount"}]}}),StatusCode::CREATED).await;
    call(&client,&a,Method::POST,&fields,Some(token),json!({"key":"employee_name","label":"Employee name","field_type":"lookup","config":{"relationship_field":"employee","target_field":"name"}}),StatusCode::CREATED).await;
    call(&client,&a,Method::POST,&efields,Some(token),json!({"key":"used","label":"Used","field_type":"rollup","config":{"direction":"incoming","source_module_uid":module,"relationship_field":"employee","target_field":"amount","function":"sum"}}),StatusCode::CREATED).await;
    let operation = uuid::Uuid::new_v4().to_string();
    let payload = json!({"values":{"name":"Initial","amount":2,"employee":employee,"hidden":"PRIVATE","unique_code":"One"},"operation_uid":operation});
    let initial = call(
        &client,
        &a,
        Method::POST,
        &path,
        Some(token),
        payload.clone(),
        StatusCode::CREATED,
    )
    .await;
    let uid = initial["uid"].as_str().unwrap().to_owned();
    let record = format!("{path}/{uid}");
    assert_eq!(initial["values"]["amount"], 2);
    assert_eq!(initial["values"]["doubled"], 4.0);
    assert_eq!(initial["values"]["employee_name"], json!(["Employee One"]));
    assert_eq!(
        initial["relationships"]["employee"]["items"][0]["label"],
        "Employee One"
    );
    assert_eq!(
        call(
            &client,
            &b,
            Method::POST,
            &path,
            Some(token),
            payload,
            StatusCode::OK
        )
        .await["uid"],
        uid
    );
    call(
        &client,
        &a,
        Method::POST,
        &path,
        Some(token),
        json!({"values":{"name":"Changed"},"operation_uid":operation}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let mut tasks = Vec::new();
    let replay = uuid::Uuid::new_v4().to_string();
    for i in 0..12 {
        let (c, t, p, base, op) = (
            client.clone(),
            token.to_owned(),
            path.clone(),
            if i % 2 == 0 { a.clone() } else { b.clone() },
            replay.clone(),
        );
        tasks.push(tokio::spawn(async move {
            let r = c
                .post(format!("{base}{p}"))
                .bearer_auth(t)
                .json(&json!({"values":{"name":"Replay","amount":1},"operation_uid":op}))
                .send()
                .await
                .unwrap();
            let s = r.status();
            assert!(matches!(s, StatusCode::OK | StatusCode::CREATED));
            (s, r.json::<Value>().await.unwrap())
        }));
    }
    let mut ids = BTreeSet::new();
    let mut created = 0;
    for t in tasks {
        let (s, r) = t.await.unwrap();
        if s == StatusCode::CREATED {
            created += 1;
        }
        ids.insert(r["uid"].as_str().unwrap().to_owned());
    }
    assert_eq!(ids.len(), 1);
    assert_eq!(created, 1);
    // Unique failure rolls back record, sequence, history, event and dedup state.
    let failed_op = uuid::Uuid::new_v4().to_string();
    call(
        &client,
        &a,
        Method::POST,
        &path,
        Some(token),
        json!({"values":{"name":"Duplicate","unique_code":"oNe"},"operation_uid":failed_op}),
        StatusCode::CONFLICT,
    )
    .await;
    let absent: i64 =
        query("SELECT count(*) n FROM mx_workspace.client_operations WHERE operation_uid=$1")
            .bind(uuid::Uuid::parse_str(&failed_op).unwrap())
            .fetch_one(&owner.pool)
            .await
            .unwrap()
            .get("n");
    assert_eq!(absent, 0);
    let failed = query("SELECT count(*) n FROM mx_workspace.records WHERE module_uid=$1")
        .bind(&module)
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .get::<i64, _>("n");
    assert_eq!(failed, 2);
    // Disjoint stale edits merge; same-cell and cleared-cell stale edits conflict.
    call(
        &client,
        &a,
        Method::PATCH,
        &record,
        Some(token),
        json!({"base_revision":1,"changes":{"name":"Edited"}}),
        StatusCode::OK,
    )
    .await;
    let changed = call(
        &client,
        &b,
        Method::PATCH,
        &record,
        Some(token),
        json!({"base_revision":1,"changes":{"other":"Parallel"}}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(changed["revision"], 3);
    let conflict = call(
        &client,
        &a,
        Method::PATCH,
        &record,
        Some(token),
        json!({"base_revision":1,"changes":{"name":"Stale"}}),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(conflict["error"], "field_conflict");
    call(
        &client,
        &a,
        Method::PATCH,
        &record,
        Some(token),
        json!({"base_revision":3,"changes":{"other":null}}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &b,
        Method::PATCH,
        &record,
        Some(token),
        json!({"base_revision":3,"changes":{"other":"Reappeared"}}),
        StatusCode::CONFLICT,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &record,
        Some(token),
        json!({"values":{"name":"No base"}}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &record,
        Some(token),
        json!({"base_revision":1,"values":{"name":"Stale replacement"}}),
        StatusCode::CONFLICT,
    )
    .await;
    let patched = call(
        &client,
        &a,
        Method::PATCH,
        &record,
        Some(token),
        json!({"base_revision":4,"changes":{"amount":3}}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(patched["values"]["doubled"], 6.0);
    let used = call(
        &client,
        &b,
        Method::GET,
        &format!("{epath}/{employee}"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(used["values"]["used"], 3.0);
    call(&client,&a,Method::POST,&efields,Some(token),json!({"key":"filtered_used","label":"Filtered used","field_type":"rollup","config":{"direction":"incoming","source_module_uid":module,"relationship_field":"employee","target_field":"amount","function":"sum","filter":{"match":"all","conditions":[{"field":"amount","operator":"gte","value":2},{"field":"other","operator":"eq","value":null}]}}}),StatusCode::CREATED).await;
    let filtered_total = call(
        &client,
        &b,
        Method::GET,
        &format!("{epath}/{employee}"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(filtered_total["values"]["filtered_used"], 3.0);
    // Separate authenticated actors, shared fixture password hash. Password
    // admission is independently exercised by the 100-account identity suite.
    let mut tokens = Vec::new();
    for i in 0..100 {
        let user = uuid::Uuid::new_v4().to_string();
        let email = format!("writer-{i}@records.test");
        query("INSERT INTO mx_workspace.users(uid,email,password_hash,name,created_at,access_level) SELECT $1,$2,password_hash,$2,1,2 FROM mx_workspace.users WHERE uid=$3").bind(&user).bind(&email).bind(admin["uid"].as_str().unwrap()).execute(&owner.pool).await.unwrap();
        for m in [&module, &employees] {
            query("INSERT INTO mx_workspace.module_account_permissions(module_uid,user_uid,can_read,can_create,can_update,can_report,can_attachments,updated_at) VALUES($1,$2,true,true,true,true,true,1)").bind(m).bind(&user).execute(&owner.pool).await.unwrap();
        }
        let axum::Json(body) = crate::middleware::auth::issue_auth_body(user, email, 2, 1).unwrap();
        tokens.push(body.access_token);
    }
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(101));
    let mut tasks = Vec::new();
    let started = std::time::Instant::now();
    for (i, t) in tokens.iter().cloned().enumerate() {
        let (c, p, base, barrier) = (
            client.clone(),
            path.clone(),
            if i % 2 == 0 { a.clone() } else { b.clone() },
            barrier.clone(),
        );
        tasks.push(tokio::spawn(async move{barrier.wait().await;call(&c,&base,Method::POST,&p,Some(&t),json!({"values":{"name":format!("Writer {i}"),"amount":i,"unique_code":format!("U{i}")},"operation_uid":uuid::Uuid::new_v4().to_string()}),StatusCode::CREATED).await}));
    }
    barrier.wait().await;
    let mut serials = BTreeSet::new();
    let mut records = Vec::new();
    for t in tasks {
        let r = t.await.unwrap();
        serials.insert(r["values"]["serial"].as_i64().unwrap());
        records.push(r);
    }
    assert_eq!(serials.len(), 100);
    let concurrent_creates = started.elapsed();
    let listed = call(
        &client,
        &a,
        Method::GET,
        &format!("{path}?limit=256"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(listed["total"], 102);
    assert_eq!(listed["summaries"]["amount"]["value"], 4954.0);
    let first = call(
        &client,
        &a,
        Method::GET,
        &format!("{path}?window=start&limit=7&sort_by=name&sort_dir=asc"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let c = first["window"]["cursors"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .as_str()
        .unwrap();
    let second = call(
        &client,
        &b,
        Method::GET,
        &format!("{path}?window=after&limit=7&sort_by=name&sort_dir=asc&cursor={c}"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let ids: BTreeSet<_> = first["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["uid"].clone().to_string())
        .collect();
    assert!(
        second["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| !ids.contains(&v["uid"].to_string()))
    );
    call(
        &client,
        &b,
        Method::GET,
        &format!("{path}?window=after&limit=7&sort_by=amount&sort_dir=asc&cursor={c}"),
        Some(token),
        Value::Null,
        StatusCode::BAD_REQUEST,
    )
    .await;
    let view = call(
        &client,
        &b,
        Method::GET,
        &record,
        Some(&tokens[0]),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(view["values"].get("hidden").is_none());
    assert_eq!(view["restricted_fields"], json!(["hidden"]));
    call(
        &client,
        &a,
        Method::PATCH,
        &record,
        Some(&tokens[0]),
        json!({"base_revision":5,"changes":{"hidden":"LEAK"}}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let filtered = call(
        &client,
        &a,
        Method::GET,
        &format!("{path}?q=PRIVATE"),
        Some(&tokens[0]),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(filtered["total"], 0);
    let history = call(
        &client,
        &a,
        Method::GET,
        &format!("{record}/versions"),
        Some(&tokens[0]),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(history["versions"].as_array().unwrap().len(), 5);
    let original_version = history["versions"].as_array().unwrap().last().unwrap()["uid"]
        .as_str()
        .unwrap();
    let original = call(
        &client,
        &b,
        Method::GET,
        &format!("{record}/versions/{original_version}"),
        Some(&tokens[0]),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(original["values"]["name"], "Initial");
    assert_eq!(original["values"]["amount"], 2);
    assert!(original["values"].get("hidden").is_none());
    call(
        &client,
        &a,
        Method::POST,
        &format!("{record}/versions/{original_version}"),
        Some(token),
        Value::Null,
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    // A module capability is not enough without read access.
    let actor_uid = query("SELECT uid FROM mx_workspace.users WHERE email='writer-0@records.test'")
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .get::<String, _>("uid");
    query("UPDATE mx_workspace.module_account_permissions SET can_read=false WHERE user_uid=$1 AND module_uid=$2").bind(&actor_uid).bind(&module).execute(&owner.pool).await.unwrap();
    call(
        &client,
        &a,
        Method::POST,
        &path,
        Some(&tokens[0]),
        json!({"values":{"name":"Must be denied"}}),
        StatusCode::FORBIDDEN,
    )
    .await;
    query("UPDATE mx_workspace.module_account_permissions SET can_read=true WHERE user_uid=$1 AND module_uid=$2").bind(&actor_uid).bind(&module).execute(&owner.pool).await.unwrap();
    // Same-cell admission across instances: exactly one successful edit.
    let mut races = Vec::new();
    for i in 0..20 {
        let (c, t, p, base) = (
            client.clone(),
            token.to_owned(),
            record.clone(),
            if i % 2 == 0 { a.clone() } else { b.clone() },
        );
        races.push(tokio::spawn(async move {
            c.patch(format!("{base}{p}"))
                .bearer_auth(t)
                .json(&json!({"base_revision":5,"changes":{"name":format!("Winner {i}")}}))
                .send()
                .await
                .unwrap()
                .status()
        }));
    }
    let mut won = 0;
    for t in races {
        let status = t.await.unwrap();
        if status == StatusCode::OK {
            won += 1;
        } else {
            assert_eq!(status, StatusCode::CONFLICT);
        }
    }
    assert_eq!(won, 1);
    // Unique admission also races, not merely a preflight query.
    let mut races = Vec::new();
    for i in 0..20 {
        let (c, t, p, base) = (
            client.clone(),
            token.to_owned(),
            path.clone(),
            if i % 2 == 0 { a.clone() } else { b.clone() },
        );
        races.push(tokio::spawn(async move{c.post(format!("{base}{p}")).bearer_auth(t).json(&json!({"values":{"name":format!("Unique contender {i}"),"unique_code":"Only once"}})).send().await.unwrap().status()}));
    }
    let mut won = 0;
    for t in races {
        let status = t.await.unwrap();
        if status == StatusCode::CREATED {
            won += 1;
        } else {
            assert_eq!(status, StatusCode::CONFLICT);
        }
    }
    assert_eq!(won, 1);
    // Reload the exact replay via its durable operation receipt.
    let replay_uid =
        query("SELECT resource_uid FROM mx_workspace.client_operations WHERE operation_uid=$1")
            .bind(uuid::Uuid::parse_str(&replay).unwrap())
            .fetch_one(&owner.pool)
            .await
            .unwrap()
            .get::<String, _>("resource_uid");
    let replacement = call(
        &client,
        &a,
        Method::PUT,
        &format!("{path}/{replay_uid}"),
        Some(token),
        json!({"base_revision":1,"values":{"name":"Replaced","amount":1}}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(replacement["revision"], 2);
    assert_eq!(replacement["values"]["serial"], 2);
    // Form branches must report a stale controller as a conflict before they
    // validate a now-hidden dependent input. Automatic clears are versioned.
    let branch = call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/admin/modules",
        Some(token),
        json!({"name":"Branches"}),
        StatusCode::CREATED,
    )
    .await;
    let branch = branch["module"]["uid"].as_str().unwrap();
    let branch_fields = format!("/mx/v1/admin/modules/{branch}/fields");
    call(&client,&a,Method::POST,&branch_fields,Some(token),json!({"key":"kind","label":"Kind","field_type":"select","config":{"options":["OFF","LEAVE"]}}),StatusCode::CREATED).await;
    call(&client,&a,Method::POST,&branch_fields,Some(token),json!({"key":"reason","label":"Reason","field_type":"text","config":{"form_rules":{"visible_when":{"match":"all","conditions":[{"field":"kind","operator":"eq","value":"OFF"}]}}}}),StatusCode::CREATED).await;
    let branch_path = format!("/mx/v1/modules/{branch}/records");
    let entry = call(
        &client,
        &a,
        Method::POST,
        &branch_path,
        Some(token),
        json!({"values":{"kind":"OFF","reason":"Needs off"}}),
        StatusCode::CREATED,
    )
    .await;
    let entry_path = format!("{branch_path}/{}", entry["uid"].as_str().unwrap());
    let reset = call(
        &client,
        &b,
        Method::PATCH,
        &entry_path,
        Some(token),
        json!({"base_revision":1,"changes":{"kind":"LEAVE"}}),
        StatusCode::OK,
    )
    .await;
    assert!(reset["values"].get("reason").is_none());
    call(
        &client,
        &a,
        Method::PATCH,
        &entry_path,
        Some(token),
        json!({"base_revision":1,"changes":{"reason":"Stale branch"}}),
        StatusCode::CONFLICT,
    )
    .await;
    // Inactive modules remain inspectable in administration, not writable.
    query("UPDATE mx_workspace.modules SET active=false WHERE uid=$1")
        .bind(branch)
        .execute(&owner.pool)
        .await
        .unwrap();
    call(
        &client,
        &a,
        Method::POST,
        &branch_path,
        Some(token),
        json!({"values":{"kind":"OFF"}}),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &a,
        Method::GET,
        &format!("/mx/v1/modules/{branch}/schema"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    // Current module ownership rules are rechecked, not embedded in a cursor.
    query("UPDATE mx_workspace.modules SET config=jsonb_set(config,'{record_visibility}','\"creator\"') WHERE uid=$1").bind(&module).execute(&owner.pool).await.unwrap();
    let own = call(
        &client,
        &b,
        Method::GET,
        &path,
        Some(&tokens[0]),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(own["total"], 1);
    call(
        &client,
        &b,
        Method::GET,
        &record,
        Some(&tokens[0]),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    call(
        &client,
        &a,
        Method::DELETE,
        &record,
        Some(token),
        Value::Null,
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    let n: i64 = query("SELECT count(*) n FROM mx_workspace.record_versions")
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .get("n");
    assert!(n >= 107);
    assert!(!std::path::Path::new(&crate::config::load_config::CONFIG.database.db_path).exists());
    let _ = stop_a.send(());
    let _ = stop_b.send(());
    task_a.await.unwrap();
    task_b.await.unwrap();
    db.close().await;
    other.close().await;
    owner.close().await;
    println!(
        "Native PostgreSQL record HTTP subset passed: 100 authenticated concurrent record creates across two non-superuser pools ({concurrent_creates:?}); unique rollback, exact replay, revisions, disjoint edits and cleared-cell conflicts, formulas, linked labels/lookup/totals, search/summaries/keyset scope, restricted fields and creator-only records. Record checks after actor provisioning: {:?}. Database retained: {name}. No file/notification/full-workspace qualification.",
        started.elapsed()
    );
}
