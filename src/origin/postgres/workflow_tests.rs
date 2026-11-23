//! Real DML-only PostgreSQL and two HTTP instances. Not a production load gate.
use super::{
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
    *,
};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn decision(status: &Value, action: &str) -> Value {
    json!({"operation_uid":uuid::Uuid::new_v4().to_string(),"action":action,"configuration_revision":status["configuration_revision"],"workflow_revision":status["workflow_revision"],"record_revision":status["record_revision"],"note":"Reviewed original evidence"})
}
fn definition(kind: &str) -> Value {
    json!({"enabled":true,"name":format!("{kind} process"),"kind":kind,"initial_state":"draft","title_field":"title","restart_on_edit":kind!="crm",
        "states":[{"key":"draft","name":"Draft"},{"key":"review","name":"In review"},{"key":"approved","name":"Approved"}],
        "actions":[
            {"key":"submit","name":"Submit","from":"draft","to":"review","access_levels":[0,1,2],"creator_policy":"creator","required_fields":["amount","checked"],"note_required":false},
            {"key":"approve","name":"Approve","from":"review","to":"approved","access_levels":[0,1,2],"creator_policy":"not_creator","required_fields":[],"note_required":true},
            {"key":"reopen","name":"Reopen","from":"approved","to":"draft","access_levels":[0,1,2],"creator_policy":"any","required_fields":[],"note_required":false}]})
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires explicitly isolated PostgreSQL and synthetic HTTP authentication"]
async fn real_postgres_workflow_decisions_queues_replay_and_races() {
    assert_eq!(
        std::env::var("MX_ORIGIN_WORKSPACE_TEST_CONFIRM").unwrap(),
        "isolated-http-identities"
    );
    let root = fixture_root();
    let (owner, name) = fresh(&root, "workflows").await;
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
    let password = "Origin workflow fixture 2026";
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&std::env::var("AUTH_KEYS").unwrap()),
        json!({"email":"admin@workflow.test","name":"Administrator","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let admin = login(
        &client,
        &a,
        "admin@workflow.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let token = admin["access_token"].as_str().unwrap();
    let mut accounts = Vec::new();
    for (label, level) in [("author", 2), ("reviewer", 1), ("viewer", 3)] {
        call(&client,&a,Method::POST,"/mx/v1/user/create",Some(token),json!({"email":format!("{label}@workflow.test"),"name":label,"password":password,"access_level":level}),StatusCode::CREATED).await;
        let account = login(
            &client,
            &b,
            &format!("{label}@workflow.test"),
            password,
            Value::Null,
            StatusCode::OK,
        )
        .await;
        let uid: String = query("SELECT uid FROM mx_workspace.users WHERE email=$1")
            .bind(format!("{label}@workflow.test"))
            .fetch_one(&owner.pool)
            .await
            .unwrap()
            .get("uid");
        accounts.push((uid, account["access_token"].as_str().unwrap().to_owned()));
    }
    let author = &accounts[0].1;
    let reviewer = &accounts[1].1;
    let viewer = &accounts[2].1;
    let mut scenarios = Vec::new();
    for kind in ["crm", "erp", "accounting"] {
        let module = call(
            &client,
            &a,
            Method::POST,
            "/mx/v1/admin/modules",
            Some(token),
            json!({"name":format!("{kind} requests")}),
            StatusCode::CREATED,
        )
        .await;
        let module = module["module"]["uid"].as_str().unwrap().to_owned();
        query("UPDATE mx_workspace.module_permissions SET can_read=true,can_create=access_level<3,can_update=access_level<3 WHERE module_uid=$1").bind(&module).execute(&owner.pool).await.unwrap();
        for (uid, _) in &accounts {
            query("INSERT INTO mx_workspace.module_account_permissions(module_uid,user_uid,can_read,can_create,can_update,updated_at) VALUES($1,$2,true,true,true,1)").bind(&module).bind(uid).execute(&owner.pool).await.unwrap();
        }
        for (key, kind) in [
            ("title", "text"),
            ("amount", "integer"),
            ("checked", "boolean"),
        ] {
            call(
                &client,
                &a,
                Method::POST,
                &format!("/mx/v1/admin/modules/{module}/fields"),
                Some(token),
                json!({"key":key,"label":key,"field_type":kind}),
                StatusCode::CREATED,
            )
            .await;
        }
        call(
            &client,
            &a,
            Method::PUT,
            &format!("/mx/v1/modules/{module}/notification-policy"),
            Some(token),
            json!({"revision":0,"policy":{
                "direct_replies":true,"reply_creator":true,"reply_assignee":true,"assignment":true,
                "decision_creator":true,"review_recipients":"eligible"
            }}),
            StatusCode::OK,
        )
        .await;
        let path = format!("/mx/v1/modules/{module}");
        let record = call(
            &client,
            &a,
            Method::POST,
            &format!("{path}/records"),
            Some(author),
            json!({"values":{"title":"First request","amount":0,"checked":false}}),
            StatusCode::CREATED,
        )
        .await;
        let uid = record["uid"].as_str().unwrap().to_owned();
        let record_path = format!("{path}/records/{uid}");
        let workflow = format!("{record_path}/workflow");
        let disabled = call(
            &client,
            &a,
            Method::GET,
            &workflow,
            Some(author),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert_eq!(disabled["enabled"], false);
        call(
            &client,
            &a,
            Method::PUT,
            &format!("{path}/workflow"),
            Some(token),
            json!({"revision":0,"definition":definition(kind),"confirm_existing_records":true}),
            StatusCode::OK,
        )
        .await;
        let status = call(
            &client,
            &b,
            Method::GET,
            &workflow,
            Some(author),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert_eq!(
            status["actions"][0]["missing_fields"],
            json!([]),
            "Zero and false are complete"
        );
        let submit = decision(&status, "submit");
        let mut jobs = Vec::new();
        for n in 0..12 {
            let (client, base, route, token, body) = (
                client.clone(),
                if n % 2 == 0 { a.clone() } else { b.clone() },
                format!("{workflow}/actions"),
                author.clone(),
                submit.clone(),
            );
            jobs.push(tokio::spawn(async move {
                call(
                    &client,
                    &base,
                    Method::POST,
                    &route,
                    Some(&token),
                    body,
                    StatusCode::OK,
                )
                .await
            }));
        }
        let mut events = BTreeSet::new();
        let mut original = 0;
        for job in jobs {
            let r = job.await.unwrap();
            events.insert(r["event_uid"].as_str().unwrap().to_owned());
            original += usize::from(r["replayed"] == false);
        }
        assert_eq!(events.len(), 1);
        assert_eq!(original, 1);
        let mut changed = submit.clone();
        changed["note"] = json!("Different content");
        call(
            &client,
            &a,
            Method::POST,
            &format!("{workflow}/actions"),
            Some(author),
            changed,
            StatusCode::CONFLICT,
        )
        .await;
        let review = call(
            &client,
            &b,
            Method::GET,
            &workflow,
            Some(author),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert!(!review["actions"][0]["blocked_reason"].is_null());
        call(
            &client,
            &a,
            Method::POST,
            &format!("{workflow}/actions"),
            Some(author),
            decision(&review, "approve"),
            StatusCode::FORBIDDEN,
        )
        .await;
        let review = call(
            &client,
            &a,
            Method::GET,
            &workflow,
            Some(reviewer),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        let mut no_note = decision(&review, "approve");
        no_note["note"] = json!("  ");
        call(
            &client,
            &a,
            Method::POST,
            &format!("{workflow}/actions"),
            Some(reviewer),
            no_note,
            StatusCode::BAD_REQUEST,
        )
        .await;
        call(
            &client,
            &b,
            Method::POST,
            &format!("{workflow}/actions"),
            Some(viewer),
            decision(&review, "approve"),
            StatusCode::FORBIDDEN,
        )
        .await;
        let approval = call(
            &client,
            &b,
            Method::POST,
            &format!("{workflow}/actions"),
            Some(reviewer),
            decision(&review, "approve"),
            StatusCode::OK,
        )
        .await;
        assert_eq!(approval["status"]["state"], "approved");
        let history = call(
            &client,
            &a,
            Method::GET,
            &format!("{workflow}/history"),
            Some(author),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert_eq!(history["items"].as_array().unwrap().len(), 2);
        assert_eq!(history["items"][0]["sequence"], 2);
        assert_eq!(history["items"][0]["action_name"], "Approve");
        let snapshot = history["items"][0]["snapshot_uid"].as_str().unwrap();
        let snap = call(
            &client,
            &a,
            Method::GET,
            &format!("{record_path}/versions/{snapshot}"),
            Some(token),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert!(snap.to_string().contains("First request"));
        let err =
            query("UPDATE mx_workspace.workflow_events SET note='tampered' WHERE record_uid=$1")
                .bind(&uid)
                .execute(&db.pool)
                .await
                .unwrap_err();
        assert_eq!(
            err.as_database_error().unwrap().code().as_deref(),
            Some("23514")
        );
        let notifications:i64=query("SELECT count(*) n FROM mx_workspace.events WHERE kind='notification.queued' AND payload->'data'->>'record_uid'=$1").bind(&uid).fetch_one(&db.pool).await.unwrap().get("n");
        assert_eq!(
            notifications, 4,
            "Submit queues admin/reviewer; approval queues creator/admin for reopen; replays do not duplicate"
        );
        // An intervening value edit invalidates an already-open decision.
        let stale = decision(&approval["status"], "reopen");
        call(
            &client,
            &a,
            Method::PATCH,
            &record_path,
            Some(author),
            json!({"base_revision":1,"changes":{"title":"Updated evidence"}}),
            StatusCode::OK,
        )
        .await;
        call(
            &client,
            &b,
            Method::POST,
            &format!("{workflow}/actions"),
            Some(reviewer),
            stale,
            StatusCode::CONFLICT,
        )
        .await;
        let changed = call(
            &client,
            &b,
            Method::GET,
            &workflow,
            Some(author),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert_eq!(changed["changed_since_action"], true);
        assert_eq!(changed["restarted"], kind != "crm");
        assert_eq!(
            changed["state"],
            if kind == "crm" { "approved" } else { "draft" }
        );
        scenarios.push((kind.to_owned(), module, uid));
    }
    let module = &scenarios[1].1;
    let uid = &scenarios[1].2;
    let path = format!("/mx/v1/modules/{module}");
    let records = format!("{path}/records");
    let workflow = format!("{records}/{uid}/workflow");
    // Long audit history is bounded and its cursor has no gaps/repeats.
    let crm_module = &scenarios[0].1;
    let crm_uid = &scenarios[0].2;
    let crm_records = format!("/mx/v1/modules/{crm_module}/records");
    let crm_workflow = format!("{crm_records}/{crm_uid}/workflow");
    let mut state = call(
        &client,
        &a,
        Method::GET,
        &crm_workflow,
        Some(author),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    for _ in 0..15 {
        for (action, who) in [
            ("reopen", author),
            ("submit", author),
            ("approve", reviewer),
        ] {
            state = call(
                &client,
                &b,
                Method::POST,
                &format!("{crm_workflow}/actions"),
                Some(who),
                decision(&state, action),
                StatusCode::OK,
            )
            .await["status"]
                .clone();
        }
    }
    let history = call(
        &client,
        &a,
        Method::GET,
        &format!("{crm_workflow}/history"),
        Some(author),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(history["items"].as_array().unwrap().len(), 40);
    assert_eq!(history["items"][0]["sequence"], 47);
    assert_eq!(history["next_cursor"], 8);
    let remainder = call(
        &client,
        &b,
        Method::GET,
        &format!("{crm_workflow}/history?before=8"),
        Some(author),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(remainder["items"].as_array().unwrap().len(), 7);
    assert_eq!(remainder["items"][0]["sequence"], 7);
    assert_eq!(remainder["has_next"], false);
    // Inject an error at the LAST pending-event insertion, after instance,
    // immutable history/snapshot, notification intents and receipt are written.
    // Nothing may survive the failed transaction; the same operation can retry.
    let counts = "SELECT ARRAY[(SELECT count(*) FROM mx_workspace.workflow_events),(SELECT count(*) FROM mx_workspace.record_versions),(SELECT count(*) FROM mx_workspace.client_operations),(SELECT count(*) FROM mx_workspace.events)] AS n";
    let before: Vec<i64> = query(counts).fetch_one(&db.pool).await.unwrap().get("n");
    let before_revision: i64 =
        query("SELECT revision FROM mx_workspace.workflow_instances WHERE record_uid=$1")
            .bind(crm_uid)
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .get("revision");
    sqlx_core::raw_sql::raw_sql("CREATE FUNCTION mx_workspace.test_reject_workflow_publication() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.kind='record.workflow.updated' THEN RAISE EXCEPTION USING ERRCODE='23514', MESSAGE='injected publication failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER test_reject_workflow_publication BEFORE INSERT ON mx_workspace.events FOR EACH ROW EXECUTE FUNCTION mx_workspace.test_reject_workflow_publication();").execute(&owner.pool).await.unwrap();
    let retry = decision(&state, "reopen");
    let failure = call(
        &client,
        &a,
        Method::POST,
        &format!("{crm_workflow}/actions"),
        Some(author),
        retry.clone(),
        StatusCode::INTERNAL_SERVER_ERROR,
    )
    .await;
    assert!(
        !failure.to_string().contains("injected publication"),
        "SQL details are not exposed"
    );
    let after: Vec<i64> = query(counts).fetch_one(&db.pool).await.unwrap().get("n");
    assert_eq!(after, before);
    let after_revision: i64 =
        query("SELECT revision FROM mx_workspace.workflow_instances WHERE record_uid=$1")
            .bind(crm_uid)
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .get("revision");
    assert_eq!(after_revision, before_revision);
    sqlx_core::raw_sql::raw_sql("DROP TRIGGER test_reject_workflow_publication ON mx_workspace.events; DROP FUNCTION mx_workspace.test_reject_workflow_publication();").execute(&owner.pool).await.unwrap();
    let retried = call(
        &client,
        &b,
        Method::POST,
        &format!("{crm_workflow}/actions"),
        Some(author),
        retry,
        StatusCode::OK,
    )
    .await;
    assert_eq!(retried["replayed"], false);
    assert_eq!(retried["status"]["workflow_revision"], 48);
    let mut race_decisions = 0;
    for n in 0..10 {
        let r = call(
            &client,
            &a,
            Method::POST,
            &crm_records,
            Some(author),
            json!({"values":{"title":format!("Race {n}"),"amount":0,"checked":false}}),
            StatusCode::CREATED,
        )
        .await;
        let rid = r["uid"].as_str().unwrap();
        let route = format!("{crm_records}/{rid}");
        let s = call(
            &client,
            &a,
            Method::GET,
            &format!("{route}/workflow"),
            Some(author),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        let edit = call(
            &client,
            &a,
            Method::PATCH,
            &route,
            Some(author),
            json!({"base_revision":1,"changes":{"title":"Changed concurrently"}}),
            StatusCode::OK,
        );
        let action = client
            .post(format!("{b}{route}/workflow/actions"))
            .bearer_auth(author)
            .json(&decision(&s, "submit"))
            .send();
        let (_, response) = tokio::join!(edit, action);
        let code = response.unwrap().status();
        assert!(code == StatusCode::OK || code == StatusCode::CONFLICT);
        let history = call(
            &client,
            &b,
            Method::GET,
            &format!("{route}/workflow/history"),
            Some(author),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert_eq!(
            history["items"].as_array().unwrap().len(),
            usize::from(code == StatusCode::OK)
        );
        if code == StatusCode::OK {
            race_decisions += 1;
            assert_eq!(history["items"][0]["record_revision"], 1);
        }
    }
    let crm_events: i64 =
        query("SELECT count(*) n FROM mx_workspace.workflow_events WHERE module_uid=$1")
            .bind(crm_module)
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .get("n");
    assert_eq!(crm_events, 48 + race_decisions);
    // Different operation IDs race against the same expected revision: only
    // one may commit. Rejected attempts cannot leave history/receipts behind.
    let status = call(
        &client,
        &a,
        Method::GET,
        &workflow,
        Some(author),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let mut jobs = Vec::new();
    for n in 0..20 {
        let (client, url, token, body) = (
            client.clone(),
            format!("{}{workflow}/actions", if n % 2 == 0 { &a } else { &b }),
            author.clone(),
            decision(&status, "submit"),
        );
        jobs.push(tokio::spawn(async move {
            let response = client
                .post(url)
                .bearer_auth(token)
                .json(&body)
                .send()
                .await
                .unwrap();
            let code = response.status();
            assert!(code == StatusCode::OK || code == StatusCode::CONFLICT);
            code == StatusCode::OK
        }));
    }
    let mut wins = 0;
    for j in jobs {
        wins += usize::from(j.await.unwrap());
    }
    assert_eq!(wins, 1);
    let count: i64 =
        query("SELECT count(*) n FROM mx_workspace.workflow_events WHERE record_uid=$1")
            .bind(uid)
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .get("n");
    assert_eq!(count, 3);
    // One hundred independent records, concurrent HTTP decisions across two
    // bounded pools. This is not 100 distinct people or full-workspace load.
    let mut ids = Vec::new();
    for n in 0..100 {
        let r = call(
            &client,
            &a,
            Method::POST,
            &records,
            Some(author),
            json!({"values":{"title":format!("Batch {n:03}"),"amount":0,"checked":false}}),
            StatusCode::CREATED,
        )
        .await;
        ids.push(r["uid"].as_str().unwrap().to_owned());
    }
    let start = std::time::Instant::now();
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(100));
    let mut jobs = Vec::new();
    for (n, record) in ids.iter().enumerate() {
        let (client, base, route, token, barrier) = (
            client.clone(),
            if n % 2 == 0 { a.clone() } else { b.clone() },
            format!("{records}/{record}/workflow"),
            author.clone(),
            barrier.clone(),
        );
        jobs.push(tokio::spawn(async move {
            let status = call(
                &client,
                &base,
                Method::GET,
                &route,
                Some(&token),
                Value::Null,
                StatusCode::OK,
            )
            .await;
            barrier.wait().await;
            call(
                &client,
                &base,
                Method::POST,
                &format!("{route}/actions"),
                Some(&token),
                decision(&status, "submit"),
                StatusCode::OK,
            )
            .await
        }));
    }
    let mut events = BTreeSet::new();
    for job in jobs {
        events.insert(job.await.unwrap()["event_uid"].as_str().unwrap().to_owned());
    }
    assert_eq!(events.len(), 100);
    println!(
        "Origin workflow 100 independent concurrent decision requests across two DML-only pools: {:?}; not a full-workspace/distinct-user qualification",
        start.elapsed()
    );
    let queue = format!("{path}/work-queue?state=review&include_total=true");
    let first = call(
        &client,
        &a,
        Method::GET,
        &queue,
        Some(reviewer),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(first["total"], 101);
    assert_eq!(first["items"].as_array().unwrap().len(), 40);
    let mut seen = BTreeSet::new();
    let mut page = first;
    loop {
        for r in page["items"].as_array().unwrap() {
            assert!(seen.insert(r["uid"].as_str().unwrap().to_owned()));
        }
        if page["has_next"] == false {
            break;
        }
        page = call(
            &client,
            &b,
            Method::GET,
            &format!("{queue}&after={}", page["next_cursor"].as_str().unwrap()),
            Some(reviewer),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert_eq!(page["total"], 101, "Cursor does not change totals");
    }
    assert_eq!(seen.len(), 101);
    let visible_page = call(
        &client,
        &a,
        Method::GET,
        &queue,
        Some(reviewer),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let mut sample = visible_page["items"][0].clone();
    let sample_uid = sample.as_object_mut().unwrap().remove("uid").unwrap();
    sample.as_object_mut().unwrap().remove("title");
    let direct = call(
        &client,
        &b,
        Method::GET,
        &format!("{records}/{}/workflow", sample_uid.as_str().unwrap()),
        Some(reviewer),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        sample, direct,
        "Batched cards match standalone authorized status"
    );
    let mut pages = Vec::new();
    let page_started = std::time::Instant::now();
    for n in 0..20 {
        let (client, base, path, token) = (
            client.clone(),
            if n % 2 == 0 { a.clone() } else { b.clone() },
            queue.clone(),
            reviewer.clone(),
        );
        pages.push(tokio::spawn(async move {
            let p = call(
                &client,
                &base,
                Method::GET,
                &path,
                Some(&token),
                Value::Null,
                StatusCode::OK,
            )
            .await;
            assert_eq!(p["items"].as_array().unwrap().len(), 40);
            assert_eq!(p["total"], 101);
        }));
    }
    for p in pages {
        p.await.unwrap();
    }
    println!(
        "Origin workflow 20 concurrent forty-card queue windows with counts: {:?}; shared configuration/permissions and one required-fields query per page",
        page_started.elapsed()
    );
    let totals = call(
        &client,
        &b,
        Method::GET,
        &format!("{path}/work-queue?counts_only=true&actionable=true"),
        Some(author),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(totals["total"], 0, "Creator may not review their own work");
    let totals = call(
        &client,
        &a,
        Method::GET,
        &format!("{path}/work-queue?counts_only=true&actionable=true"),
        Some(reviewer),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(totals["total"], 101);
    let search = call(
        &client,
        &b,
        Method::GET,
        &format!("{path}/work-queue?q=Batch%20009"),
        Some(reviewer),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(search["items"].as_array().unwrap().len(), 1);
    call(
        &client,
        &a,
        Method::GET,
        &format!("{path}/work-queue?state=missing"),
        Some(author),
        Value::Null,
        StatusCode::BAD_REQUEST,
    )
    .await;
    // A missing requirement never commits a workflow instance or snapshot.
    let missing = call(
        &client,
        &a,
        Method::POST,
        &records,
        Some(author),
        json!({"values":{"title":"Missing fields"}}),
        StatusCode::CREATED,
    )
    .await;
    let missing_path = format!("{records}/{}/workflow", missing["uid"].as_str().unwrap());
    let status = call(
        &client,
        &a,
        Method::GET,
        &missing_path,
        Some(author),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        status["actions"][0]["missing_fields"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    call(
        &client,
        &b,
        Method::POST,
        &format!("{missing_path}/actions"),
        Some(author),
        decision(&status, "submit"),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let history = call(
        &client,
        &a,
        Method::GET,
        &format!("{missing_path}/history"),
        Some(author),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(history["items"], json!([]));
    // Disabled processes preserve their audit history without offering actions.
    let mut disabled = definition("erp");
    disabled["enabled"] = json!(false);
    call(
        &client,
        &a,
        Method::PUT,
        &format!("{path}/workflow"),
        Some(token),
        json!({"revision":1,"definition":disabled,"confirm_existing_records":true}),
        StatusCode::OK,
    )
    .await;
    let status = call(
        &client,
        &b,
        Method::GET,
        &workflow,
        Some(author),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(status["enabled"], false);
    assert_eq!(status["has_history"], true);
    assert_eq!(status["actions"], json!([]));
    call(
        &client,
        &a,
        Method::PUT,
        &format!("{path}/workflow"),
        Some(token),
        json!({"revision":2,"definition":definition("erp"),"confirm_existing_records":true}),
        StatusCode::OK,
    )
    .await;
    // Creator isolation and grant revocation apply before queue pagination and
    // to an old still-authenticated token, including operation replay.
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
    let private = call(
        &client,
        &b,
        Method::GET,
        &format!("{path}/work-queue?counts_only=true"),
        Some(reviewer),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(private["total"], 0);
    call(
        &client,
        &b,
        Method::GET,
        &format!("{workflow}/history"),
        Some(reviewer),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    query("UPDATE mx_workspace.module_account_permissions SET can_read=false WHERE module_uid=$1 AND user_uid=$2").bind(module).bind(&accounts[0].0).execute(&owner.pool).await.unwrap();
    call(
        &client,
        &b,
        Method::GET,
        &workflow,
        Some(author),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &b,
        Method::POST,
        &format!("{workflow}/actions"),
        Some(author),
        decision(&status, "submit"),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &a,
        Method::GET,
        &format!("{path}/work-queue"),
        Some(author),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    assert!(
        !std::path::Path::new(&crate::config::load_config::CONFIG.database.db_path).exists(),
        "No SQLite fallback"
    );
    let _ = stop_a.send(());
    let _ = stop_b.send(());
    task_a.await.unwrap();
    task_b.await.unwrap();
    db.close().await;
    other.close().await;
    let reopened = Database::connect(&runtime()).await.unwrap();
    reopened.verify_schema().await.unwrap();
    let retained: i64 =
        query("SELECT count(*) n FROM mx_workspace.workflow_events WHERE module_uid=$1")
            .bind(module)
            .fetch_one(&reopened.pool)
            .await
            .unwrap()
            .get("n");
    assert_eq!(retained, 103);
    reopened.close().await;
    owner.close().await;
    println!(
        "Origin native CRM/ERP/accounting decisions, reviewer separation, exact operation replay, revision races, immutable snapshots/history, bounded queues, privacy/revocation, pending notification atomicity and reopen verified. DB retained: {name}."
    );
}
