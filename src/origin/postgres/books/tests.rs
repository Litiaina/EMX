//! Real native PostgreSQL and two independent DML-only HTTP instances.
use super::super::{
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
};
use super::*;
use reqwest::{Client, Method, StatusCode};
use std::collections::BTreeSet;

fn command(revision: i64, action: Value) -> Value {
    let mut body = action;
    body["operation_uid"] = json!(Uuid::new_v4().to_string());
    body["configuration_revision"] = json!(revision);
    body
}
fn journal(asset: &str, income: &str, amount: &str) -> Value {
    json!({"kind":"journal","date":"2026-11-15","description":"Original evidence","source":null,"lines":[{"account_uid":asset,"debit":amount,"credit":""},{"account_uid":income,"debit":"","credit":amount}]})
}
fn settings() -> Value {
    json!({"accounting":true,"inventory":true,"currency":"USD","money_decimals":2,"stock_decimals":3,"operator_levels":[0,1],"closed_through":"","required_stage":""})
}
async fn post(
    client: &Client,
    base: &str,
    path: &str,
    token: &str,
    body: Value,
    status: StatusCode,
) -> Value {
    call(
        client,
        base,
        Method::POST,
        &format!("{path}/commands"),
        Some(token),
        body,
        status,
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires explicitly isolated PostgreSQL and synthetic HTTP authentication"]
async fn real_postgres_books_balances_reservations_recovery_and_concurrency() {
    assert_eq!(
        std::env::var("MX_ORIGIN_WORKSPACE_TEST_CONFIRM").unwrap(),
        "isolated-http-identities"
    );
    let root = fixture_root();
    let (owner, name) = fresh(&root, "books").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_app_{}", Uuid::new_v4().simple());
    query(&format!(
        "CREATE ROLE {role} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS"
    ))
    .execute(&owner.pool)
    .await
    .unwrap();
    super::super::setup::grant_runtime(&owner, &role)
        .await
        .unwrap();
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
    let password = "Origin book fixture 2026";
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&std::env::var("AUTH_KEYS").unwrap()),
        json!({"email":"admin@book.test","name":"Admin","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let admin = login(
        &client,
        &a,
        "admin@book.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let token = admin["access_token"].as_str().unwrap();
    let mut accounts = Vec::new();
    for (label, level) in [("operator", 1), ("other", 1), ("viewer", 3)] {
        call(&client,&a,Method::POST,"/mx/v1/user/create",Some(token),json!({"email":format!("{label}@book.test"),"name":label,"password":password,"access_level":level}),StatusCode::CREATED).await;
        let account = login(
            &client,
            &b,
            &format!("{label}@book.test"),
            password,
            Value::Null,
            StatusCode::OK,
        )
        .await;
        let uid: String = query("SELECT uid FROM mx_workspace.users WHERE email=$1")
            .bind(format!("{label}@book.test"))
            .fetch_one(&owner.pool)
            .await
            .unwrap()
            .get("uid");
        accounts.push((uid, account["access_token"].as_str().unwrap().to_owned()));
    }
    let operator = &accounts[0].1;
    let other_user = &accounts[1].1;
    let viewer = &accounts[2].1;
    let module = call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/admin/modules",
        Some(token),
        json!({"name":"Operations"}),
        StatusCode::CREATED,
    )
    .await;
    let module = module["module"]["uid"].as_str().unwrap();
    let path = format!("/mx/v1/modules/{module}/books");
    query("UPDATE mx_workspace.module_permissions SET can_read=true,can_update=access_level=1,can_create=access_level=1,can_report=access_level=1 WHERE module_uid=$1 AND access_level<>0").bind(module).execute(&owner.pool).await.unwrap();
    for (uid, _) in &accounts {
        query("INSERT INTO mx_workspace.module_account_permissions(module_uid,user_uid,can_read,can_create,can_update,can_report,updated_at) VALUES($1,$2,true,true,true,true,1)").bind(module).bind(uid).execute(&owner.pool).await.unwrap();
    }
    let blank = call(
        &client,
        &a,
        Method::GET,
        &path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(blank["revision"], 0);
    assert_eq!(blank["settings"]["accounting"], false);
    let mut s = settings();
    call(
        &client,
        &a,
        Method::PUT,
        &path,
        Some(token),
        json!({"revision":0,"settings":s}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &b,
        Method::PUT,
        &path,
        Some(token),
        json!({"revision":0,"settings":s}),
        StatusCode::CONFLICT,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &path,
        Some(operator),
        json!({"revision":1,"settings":s}),
        StatusCode::FORBIDDEN,
    )
    .await;
    let mut ids = Vec::new();
    for (code, category) in [
        ("1000", "asset"),
        ("4000", "income"),
        ("MAX-A", "asset"),
        ("MAX-I", "income"),
    ] {
        let r = post(
            &client,
            &a,
            &path,
            token,
            command(
                1,
                json!({"kind":"account","code":code,"name":code,"category":category}),
            ),
            StatusCode::OK,
        )
        .await;
        ids.push(r["uid"].as_str().unwrap().to_owned());
    }
    post(
        &client,
        &b,
        &path,
        token,
        command(
            1,
            json!({"kind":"account","code":"1000","name":"Duplicate","category":"asset"}),
        ),
        StatusCode::CONFLICT,
    )
    .await;
    let item = post(
        &client,
        &a,
        &path,
        token,
        command(
            1,
            json!({"kind":"item","code":"BOX","name":"Boxes","unit":"piece"}),
        ),
        StatusCode::OK,
    )
    .await;
    let item = item["uid"].as_str().unwrap();
    let before: i64 = query("SELECT count(*) n FROM mx_workspace.book_audit")
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .get("n");
    let mut bad = journal(&ids[0], &ids[1], "10.10");
    bad["lines"][1]["credit"] = json!("10.09");
    post(
        &client,
        &a,
        &path,
        operator,
        command(1, bad),
        StatusCode::BAD_REQUEST,
    )
    .await;
    post(
        &client,
        &a,
        &path,
        operator,
        command(1, journal(&ids[0], &Uuid::new_v4().to_string(), "1.00")),
        StatusCode::BAD_REQUEST,
    )
    .await;
    for amount in ["10.001", "1e2", "1,000", "0", "-1", "92233720368547758.08"] {
        post(
            &client,
            &b,
            &path,
            operator,
            command(1, journal(&ids[0], &ids[1], amount)),
            StatusCode::BAD_REQUEST,
        )
        .await;
    }
    let after: i64 = query("SELECT count(*) n FROM mx_workspace.book_audit")
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .get("n");
    assert_eq!(after, before);
    let original = command(1, journal(&ids[0], &ids[1], "10.10"));
    let mut jobs = Vec::new();
    for n in 0..12 {
        let (client, base, path, token, body) = (
            client.clone(),
            if n % 2 == 0 { a.clone() } else { b.clone() },
            path.clone(),
            operator.clone(),
            original.clone(),
        );
        jobs.push(tokio::spawn(async move {
            post(&client, &base, &path, &token, body, StatusCode::OK).await
        }));
    }
    let mut receipts = BTreeSet::new();
    let mut inserted = 0;
    for j in jobs {
        let r = j.await.unwrap();
        receipts.insert(r["uid"].as_str().unwrap().to_owned());
        inserted += usize::from(r["replayed"] == false);
    }
    assert_eq!(receipts.len(), 1);
    assert_eq!(inserted, 1);
    let journal_uid = receipts.first().unwrap();
    let detail = call(
        &client,
        &a,
        Method::GET,
        &format!("{path}/journals/{journal_uid}"),
        Some(operator),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(detail["lines"][0]["debit"], "10.10");
    let mut jobs = Vec::new();
    for n in 0..12 {
        let (client, url, token, body) = (
            client.clone(),
            format!("{}{path}/commands", if n % 2 == 0 { &a } else { &b }),
            operator.clone(),
            command(
                1,
                json!({"kind":"reverse","journal_uid":journal_uid,"date":"2026-11-15","reason":"Compensating correction"}),
            ),
        );
        jobs.push(tokio::spawn(async move {
            let response = client
                .post(url)
                .bearer_auth(token)
                .json(&body)
                .send()
                .await
                .unwrap();
            let status = response.status();
            assert!(status == StatusCode::OK || status == StatusCode::CONFLICT);
            usize::from(status == StatusCode::OK)
        }));
    }
    let mut wins = 0;
    for j in jobs {
        wins += j.await.unwrap();
    }
    assert_eq!(wins, 1);
    post(
        &client,
        &a,
        &path,
        operator,
        command(1, journal(&ids[2], &ids[3], "92233720368547758.07")),
        StatusCode::OK,
    )
    .await;
    post(
        &client,
        &b,
        &path,
        operator,
        command(1, journal(&ids[2], &ids[3], "0.01")),
        StatusCode::BAD_REQUEST,
    )
    .await;
    // Hundred overlapping posts cannot lose increments on either account.
    let start = std::time::Instant::now();
    let mut jobs = Vec::new();
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(100));
    for n in 0..100 {
        let (client, base, path, token, body, barrier) = (
            client.clone(),
            if n % 2 == 0 { a.clone() } else { b.clone() },
            path.clone(),
            operator.clone(),
            command(1, journal(&ids[0], &ids[1], "0.01")),
            barrier.clone(),
        );
        jobs.push(tokio::spawn(async move {
            barrier.wait().await;
            post(&client, &base, &path, &token, body, StatusCode::OK).await
        }));
    }
    for j in jobs {
        j.await.unwrap();
    }
    println!(
        "Origin books 100 concurrent overlapping exact-integer journal posts: {:?}; not distinct-user/full-workspace qualification",
        start.elapsed()
    );
    let balance = call(
        &client,
        &a,
        Method::GET,
        &format!("{path}/list/accounts"),
        Some(operator),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let asset = balance["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["uid"] == ids[0])
        .unwrap();
    assert_eq!(asset["debit"], "11.10");
    assert_eq!(asset["credit"], "10.10");
    assert_eq!(asset["balance"], "1.00");
    let mut cursor = 0;
    let mut seen = BTreeSet::new();
    loop {
        let p = call(
            &client,
            &b,
            Method::GET,
            &format!("{path}/list/journals?after={cursor}"),
            Some(operator),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        for i in p["items"].as_array().unwrap() {
            assert!(seen.insert(i["uid"].as_str().unwrap().to_owned()));
        }
        if p["has_next"] == false {
            break;
        }
        cursor = p["next_cursor"].as_i64().unwrap();
    }
    assert_eq!(seen.len(), 103);
    // Force failure after journal/balance/audit/receipt writes, at final event.
    let fingerprints = "SELECT ARRAY[(SELECT count(*) FROM mx_workspace.book_journals),(SELECT count(*) FROM mx_workspace.book_lines),(SELECT count(*) FROM mx_workspace.book_audit),(SELECT count(*) FROM mx_workspace.client_operations),(SELECT sum(debit)::bigint FROM mx_workspace.book_accounts WHERE code='1000')] n";
    let before: Vec<i64> = query(fingerprints)
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .get("n");
    sqlx_core::raw_sql::raw_sql("CREATE FUNCTION mx_workspace.test_reject_book_publication() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.kind='module.books.updated' THEN RAISE EXCEPTION USING ERRCODE='23514',MESSAGE='injected book failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER test_reject_book_publication BEFORE INSERT ON mx_workspace.events FOR EACH ROW EXECUTE FUNCTION mx_workspace.test_reject_book_publication();").execute(&owner.pool).await.unwrap();
    let retry = command(1, journal(&ids[0], &ids[1], "0.01"));
    post(
        &client,
        &a,
        &path,
        operator,
        retry.clone(),
        StatusCode::INTERNAL_SERVER_ERROR,
    )
    .await;
    let after: Vec<i64> = query(fingerprints)
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .get("n");
    assert_eq!(after, before);
    sqlx_core::raw_sql::raw_sql("DROP TRIGGER test_reject_book_publication ON mx_workspace.events; DROP FUNCTION mx_workspace.test_reject_book_publication();").execute(&owner.pool).await.unwrap();
    post(&client, &b, &path, operator, retry, StatusCode::OK).await;
    let receive = command(
        1,
        json!({"kind":"stock","item_uid":item,"movement":"receive","quantity":"10.000","note":"Opening stock","source":null}),
    );
    post(&client, &a, &path, operator, receive, StatusCode::OK).await;
    let mut jobs = Vec::new();
    for n in 0..100 {
        let (client, url, token, body) = (
            client.clone(),
            format!("{}{path}/commands", if n % 2 == 0 { &a } else { &b }),
            operator.clone(),
            command(
                1,
                json!({"kind":"stock","item_uid":item,"movement":"reserve","quantity":"1.000","note":"Concurrent allocation","source":null}),
            ),
        );
        jobs.push(tokio::spawn(async move {
            let response = client
                .post(url)
                .bearer_auth(token)
                .json(&body)
                .send()
                .await
                .unwrap();
            let s = response.status();
            assert!(s == StatusCode::OK || s == StatusCode::CONFLICT);
            usize::from(s == StatusCode::OK)
        }));
    }
    let mut reserved = 0;
    for j in jobs {
        reserved += j.await.unwrap();
    }
    assert_eq!(reserved, 10);
    let holds = call(
        &client,
        &a,
        Method::GET,
        &format!("{path}/list/reservations"),
        Some(operator),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let holds = holds["items"].as_array().unwrap();
    assert_eq!(holds.len(), 10);
    let mut jobs = Vec::new();
    for n in 0..12 {
        let (client, url, token, body) = (
            client.clone(),
            format!("{}{path}/commands", if n % 2 == 0 { &a } else { &b }),
            operator.clone(),
            command(
                1,
                json!({"kind":"reservation","reservation_uid":holds[0]["uid"],"action":"release","note":"Release exactly once"}),
            ),
        );
        jobs.push(tokio::spawn(async move {
            let response = client
                .post(url)
                .bearer_auth(token)
                .json(&body)
                .send()
                .await
                .unwrap();
            let s = response.status();
            assert!(s == StatusCode::OK || s == StatusCode::CONFLICT);
            usize::from(s == StatusCode::OK)
        }));
    }
    let mut released = 0;
    for j in jobs {
        released += j.await.unwrap();
    }
    assert_eq!(released, 1);
    post(&client,&a,&path,operator,command(1,json!({"kind":"reservation","reservation_uid":holds[1]["uid"],"action":"consume","note":"Issue held stock"})),StatusCode::OK).await;
    let stock = call(
        &client,
        &b,
        Method::GET,
        &format!("{path}/list/items"),
        Some(operator),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(stock["items"][0]["on_hand"], "9.000");
    assert_eq!(stock["items"][0]["reserved"], "8.000");
    assert_eq!(stock["items"][0]["available"], "1.000");
    // Published evidence cannot be rewritten or appended after publication.
    for sql in [
        "UPDATE mx_workspace.book_journals SET description='tampered'",
        "DELETE FROM mx_workspace.book_lines",
        "UPDATE mx_workspace.book_stock_events SET note='tampered'",
        "DELETE FROM mx_workspace.book_audit",
        "UPDATE mx_workspace.book_reservations SET quantity=2",
    ] {
        let err = query(sql).execute(&db.pool).await.unwrap_err();
        assert_eq!(
            err.as_database_error().unwrap().code().as_deref(),
            Some("23514")
        );
    }
    let mut unbalanced = db.pool.begin().await.unwrap();
    query("INSERT INTO mx_workspace.book_journals(uid,module_uid,sequence,date,description,actor_uid,created_at) VALUES($1,$2,999999,'2026-11-15','Invalid empty journal',$3,0)").bind(Uuid::new_v4().to_string()).bind(module).bind(&accounts[0].0).execute(&mut *unbalanced).await.unwrap();
    let err = unbalanced.commit().await.unwrap_err();
    assert_eq!(
        err.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
    let err=query("INSERT INTO mx_workspace.book_lines(journal_uid,module_uid,position,account_uid,account_code,account_name,debit,credit) VALUES($1,$2,2,$3,'1000','Invalid later addition',1,0)").bind(journal_uid).bind(module).bind(&ids[0]).execute(&db.pool).await.unwrap_err();
    assert_eq!(
        err.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
    // A lower uncommitted sequence cannot be overtaken on another instance.
    // Rollback also releases that exact number for the next publication.
    let mut held = db.pool.begin().await.unwrap();
    let expected = sequence(&mut held, module, "publication-probe")
        .await
        .unwrap();
    let (started, start) = tokio::sync::oneshot::channel();
    let (finished, mut finish) = tokio::sync::oneshot::channel();
    let peer = other.clone();
    let probe_module = module.to_owned();
    let probe = tokio::spawn(async move {
        let mut tx = peer.pool.begin().await.unwrap();
        let _ = started.send(());
        let n = sequence(&mut tx, &probe_module, "publication-probe")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let _ = finished.send(n);
    });
    start.await.unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(20), &mut finish)
            .await
            .is_err()
    );
    held.rollback().await.unwrap();
    assert_eq!(finish.await.unwrap(), expected);
    probe.await.unwrap();
    let mut next = db.pool.begin().await.unwrap();
    assert_eq!(
        sequence(&mut next, module, "publication-probe")
            .await
            .unwrap(),
        expected + 1
    );
    next.rollback().await.unwrap();
    // Disabled inventory retains read access and permits releasing old holds.
    s["inventory"] = json!(false);
    call(
        &client,
        &a,
        Method::PUT,
        &path,
        Some(token),
        json!({"revision":1,"settings":s}),
        StatusCode::OK,
    )
    .await;
    post(&client,&a,&path,operator,command(2,json!({"kind":"reservation","reservation_uid":holds[2]["uid"],"action":"consume","note":"Cannot consume disabled stock"})),StatusCode::BAD_REQUEST).await;
    post(&client,&b,&path,operator,command(2,json!({"kind":"reservation","reservation_uid":holds[2]["uid"],"action":"release","note":"Release disabled inventory hold"})),StatusCode::OK).await;
    let mut bad = s.clone();
    bad["currency"] = json!("EUR");
    call(
        &client,
        &a,
        Method::PUT,
        &path,
        Some(token),
        json!({"revision":2,"settings":bad}),
        StatusCode::CONFLICT,
    )
    .await;
    bad = s.clone();
    bad["stock_decimals"] = json!(2);
    call(
        &client,
        &a,
        Method::PUT,
        &path,
        Some(token),
        json!({"revision":2,"settings":bad}),
        StatusCode::CONFLICT,
    )
    .await;
    s["closed_through"] = json!("2026-11-14");
    call(
        &client,
        &a,
        Method::PUT,
        &path,
        Some(token),
        json!({"revision":2,"settings":s}),
        StatusCode::OK,
    )
    .await;
    let mut closed = journal(&ids[0], &ids[1], "1.00");
    closed["date"] = json!("2026-11-14");
    post(
        &client,
        &b,
        &path,
        operator,
        command(3, closed),
        StatusCode::BAD_REQUEST,
    )
    .await;
    bad = s.clone();
    bad["closed_through"] = json!("");
    call(
        &client,
        &a,
        Method::PUT,
        &path,
        Some(token),
        json!({"revision":3,"settings":bad}),
        StatusCode::CONFLICT,
    )
    .await;
    // Source decisions and snapshots bind posting to reviewed record values.
    call(
        &client,
        &a,
        Method::POST,
        &format!("/mx/v1/admin/modules/{module}/fields"),
        Some(token),
        json!({"key":"title","label":"Title","field_type":"text"}),
        StatusCode::CREATED,
    )
    .await;
    let process = json!({"enabled":true,"name":"Approval","kind":"accounting","initial_state":"draft","title_field":"title","restart_on_edit":true,"states":[{"key":"draft","name":"Draft"},{"key":"approved","name":"Approved"}],"actions":[{"key":"approve","name":"Approve","from":"draft","to":"approved","access_levels":[0,1],"creator_policy":"not_creator","required_fields":[],"note_required":false}]});
    call(
        &client,
        &a,
        Method::PUT,
        &format!("/mx/v1/modules/{module}/workflow"),
        Some(token),
        json!({"revision":0,"definition":process,"confirm_existing_records":true}),
        StatusCode::OK,
    )
    .await;
    s["required_stage"] = json!("approved");
    call(
        &client,
        &a,
        Method::PUT,
        &path,
        Some(token),
        json!({"revision":3,"settings":s}),
        StatusCode::OK,
    )
    .await;
    let record = call(
        &client,
        &a,
        Method::POST,
        &format!("/mx/v1/modules/{module}/records"),
        Some(operator),
        json!({"values":{"title":"Authorized expense"}}),
        StatusCode::CREATED,
    )
    .await;
    let record = record["uid"].as_str().unwrap();
    let mut sourced = journal(&ids[0], &ids[1], "2.00");
    sourced["source"] = json!({"record_uid":record,"record_revision":1});
    post(
        &client,
        &b,
        &path,
        operator,
        command(4, sourced.clone()),
        StatusCode::CONFLICT,
    )
    .await;
    let workflow = format!("/mx/v1/modules/{module}/records/{record}/workflow");
    call(&client,&a,Method::POST,&format!("{workflow}/actions"),Some(token),json!({"operation_uid":Uuid::new_v4().to_string(),"action":"approve","configuration_revision":1,"workflow_revision":0,"record_revision":1,"note":"Approved original values"}),StatusCode::OK).await;
    let posted = post(
        &client,
        &a,
        &path,
        operator,
        command(4, sourced.clone()),
        StatusCode::OK,
    )
    .await;
    let detail_path = format!("{path}/journals/{}", posted["uid"].as_str().unwrap());
    let detail = call(
        &client,
        &b,
        Method::GET,
        &detail_path,
        Some(operator),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(detail["source_uid"], record);
    assert!(!detail["snapshot_uid"].is_null());
    call(
        &client,
        &a,
        Method::PATCH,
        &format!("/mx/v1/modules/{module}/records/{record}"),
        Some(operator),
        json!({"base_revision":1,"changes":{"title":"Changed since approval"}}),
        StatusCode::OK,
    )
    .await;
    post(
        &client,
        &b,
        &path,
        operator,
        command(4, sourced.clone()),
        StatusCode::CONFLICT,
    )
    .await;
    sourced["source"]["record_revision"] = json!(2);
    post(
        &client,
        &b,
        &path,
        operator,
        command(4, sourced),
        StatusCode::CONFLICT,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &format!("/mx/v1/admin/modules/{module}"),
        Some(token),
        json!({"config":{"record_visibility":"creator"}}),
        StatusCode::OK,
    )
    .await;
    let hidden = call(
        &client,
        &b,
        Method::GET,
        &detail_path,
        Some(other_user),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(hidden["source_uid"].is_null());
    assert!(hidden["snapshot_uid"].is_null());
    call(
        &client,
        &b,
        Method::GET,
        &format!("{path}/list/accounts"),
        Some(viewer),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    // Reconcile only an exact own receipt even after module access was revoked.
    query("UPDATE mx_workspace.module_account_permissions SET can_read=false WHERE module_uid=$1 AND user_uid=$2").bind(module).bind(&accounts[0].0).execute(&owner.pool).await.unwrap();
    call(
        &client,
        &b,
        Method::GET,
        &path,
        Some(operator),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    let replay = post(
        &client,
        &b,
        &path,
        operator,
        original.clone(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(replay["replayed"], true);
    let mut changed = original;
    changed["description"] = json!("Payload changed");
    post(&client, &b, &path, operator, changed, StatusCode::CONFLICT).await;
    post(
        &client,
        &b,
        &path,
        operator,
        command(4, journal(&ids[0], &ids[1], "1.00")),
        StatusCode::FORBIDDEN,
    )
    .await;
    assert!(!std::path::Path::new(&crate::config::load_config::CONFIG.database.db_path).exists());
    let _ = stop_a.send(());
    let _ = stop_b.send(());
    task_a.await.unwrap();
    task_b.await.unwrap();
    db.close().await;
    other.close().await;
    let reopened = Database::connect(&runtime()).await.unwrap();
    reopened.verify_schema().await.unwrap();
    let retained: i64 =
        query("SELECT count(*) n FROM mx_workspace.book_journals WHERE module_uid=$1")
            .bind(module)
            .fetch_one(&reopened.pool)
            .await
            .unwrap()
            .get("n");
    assert_eq!(retained, 105);
    reopened.close().await;
    owner.close().await;
    println!(
        "Origin native books: exact balances/overflow, one reversal, 100 concurrent posts, 100 competing reservations, atomic rollback/retry, immutable evidence, closed periods, source approval/snapshot privacy, scoped reconciliation and reopen passed. DB retained: {name}."
    );
}
