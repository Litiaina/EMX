use super::{
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
    *,
};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires explicitly isolated PostgreSQL and synthetic HTTP authentication"]
async fn real_postgres_configuration_mutations_dependencies_and_reopen() {
    assert_eq!(
        std::env::var("MX_ORIGIN_WORKSPACE_TEST_CONFIRM").unwrap(),
        "isolated-http-identities"
    );
    let root = fixture_root();
    let (owner, name) = fresh(&root, "configuration").await;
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
    let client = Client::new();
    let key = std::env::var("AUTH_KEYS").unwrap();
    let password = "Origin configuration fixture 2026";
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&key),
        json!({"email":"admin@configuration.test","name":"Administrator","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let admin = login(
        &client,
        &a,
        "admin@configuration.test",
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
    let module = module["module"]["uid"].as_str().unwrap();
    let fields = format!("/mx/v1/admin/modules/{module}/fields");
    let records = format!("/mx/v1/modules/{module}/records");
    let mut ids = std::collections::BTreeMap::new();
    for (key, kind, cfg) in [
        ("title", "text", json!({})),
        ("amount", "integer", json!({})),
        ("code", "text", json!({})),
        ("free", "text", json!({})),
        ("triple", "formula", json!({"expression":"amount*2"})),
    ] {
        let v = call(
            &client,
            &a,
            Method::POST,
            &fields,
            Some(token),
            json!({"key":key,"label":key,"field_type":kind,"config":cfg}),
            StatusCode::CREATED,
        )
        .await;
        ids.insert(key, v["uid"].as_str().unwrap().to_owned());
    }
    let r1 = call(
        &client,
        &a,
        Method::POST,
        &records,
        Some(token),
        json!({"values":{"title":"First","code":"Same","amount":2,"free":"Saved text"}}),
        StatusCode::CREATED,
    )
    .await;
    let r2 = call(
        &client,
        &b,
        Method::POST,
        &records,
        Some(token),
        json!({"values":{"title":"Second","code":" same ","amount":3}}),
        StatusCode::CREATED,
    )
    .await;
    let record = format!("{records}/{}", r1["uid"].as_str().unwrap());
    let record2 = format!("{records}/{}", r2["uid"].as_str().unwrap());
    let field_path = |key: &str| format!("/mx/v1/admin/schema/fields/{}", ids[key]);
    let updated = call(
        &client,
        &a,
        Method::PUT,
        &field_path("free"),
        Some(token),
        json!({"field_type":"long_text","base_field_type":"text"}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(updated["field_type"], "long_text");
    assert_eq!(updated["sortable"], false);
    let preserved = call(
        &client,
        &b,
        Method::GET,
        &record,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(preserved["values"]["free"], "Saved text");
    call(
        &client,
        &a,
        Method::PUT,
        &field_path("free"),
        Some(token),
        json!({"field_type":"integer"}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &field_path("free"),
        Some(token),
        json!({"label":"Stale","base_field_type":"text"}),
        StatusCode::CONFLICT,
    )
    .await;
    let schema = format!("/mx/v1/modules/{module}/schema");
    let before = call(
        &client,
        &a,
        Method::GET,
        &schema,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &field_path("code"),
        Some(token),
        json!({"unique_value":true}),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(
        before,
        call(
            &client,
            &b,
            Method::GET,
            &schema,
            Some(token),
            Value::Null,
            StatusCode::OK
        )
        .await
    );
    call(
        &client,
        &b,
        Method::PATCH,
        &record2,
        Some(token),
        json!({"base_revision":1,"changes":{"code":"Different"}}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &field_path("code"),
        Some(token),
        json!({"unique_value":true}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &b,
        Method::POST,
        &records,
        Some(token),
        json!({"values":{"title":"Duplicate","code":" SAME ","amount":4}}),
        StatusCode::CONFLICT,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &field_path("code"),
        Some(token),
        json!({"unique_value":false}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &field_path("triple"),
        Some(token),
        json!({"config":{"expression":"amount*3"}}),
        StatusCode::OK,
    )
    .await;
    let calculated = call(
        &client,
        &b,
        Method::GET,
        &record,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(calculated["values"]["triple"], 6.0);
    let before = call(
        &client,
        &a,
        Method::GET,
        &schema,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &field_path("triple"),
        Some(token),
        json!({"config":{"expression":"amount/0"}}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    assert_eq!(
        before,
        call(
            &client,
            &b,
            Method::GET,
            &schema,
            Some(token),
            Value::Null,
            StatusCode::OK
        )
        .await
    );
    let archive = call(
        &client,
        &a,
        Method::GET,
        &format!("{}/archive-check", field_path("amount")),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(archive["can_archive"], false);
    assert_eq!(archive["blockers"][0]["kind"], "formula_source");
    call(
        &client,
        &a,
        Method::PUT,
        &field_path("amount"),
        Some(token),
        json!({"active":false}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &field_path("free"),
        Some(token),
        json!({"active":false}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        &fields,
        Some(token),
        json!({"key":"free","label":"Replacement","field_type":"integer"}),
        StatusCode::CONFLICT,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &field_path("free"),
        Some(token),
        json!({"active":true}),
        StatusCode::OK,
    )
    .await;
    let restored = call(
        &client,
        &b,
        Method::GET,
        &record,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(restored["values"]["free"], "Saved text");
    let layout_path = format!("/mx/v1/modules/{module}/workspace");
    let workflow_path = format!("/mx/v1/modules/{module}/workflow");
    let blank = call(
        &client,
        &a,
        Method::GET,
        &layout_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(blank["revision"], 0);
    assert_eq!(blank["layout"]["views"], json!([]));
    let layout = json!({"default_view":"pipeline","views":[{"id":"pipeline","name":"Pipeline","kind":"board","title_field":"title","fields":["amount"]}],"sections":[{"name":"Details","fields":["title","amount"]}]});
    call(
        &client,
        &a,
        Method::PUT,
        &layout_path,
        Some(token),
        json!({"revision":0,"layout":layout}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let definition = json!({"enabled":true,"name":"Requests","kind":"crm","initial_state":"new","title_field":"title","restart_on_edit":true,"states":[{"key":"new","name":"New"},{"key":"done","name":"Done"}],"actions":[{"key":"approve","name":"Approve","from":"new","to":"done","access_levels":[0,1],"creator_policy":"not_creator","required_fields":["amount"],"note_required":false}]});
    call(
        &client,
        &a,
        Method::PUT,
        &workflow_path,
        Some(token),
        json!({"revision":0,"definition":definition,"confirm_existing_records":false}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &workflow_path,
        Some(token),
        json!({"revision":0,"definition":definition,"confirm_existing_records":true}),
        StatusCode::OK,
    )
    .await;
    let process = call(
        &client,
        &b,
        Method::GET,
        &workflow_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(process["existing_records"], 2);
    call(
        &client,
        &a,
        Method::PUT,
        &field_path("title"),
        Some(token),
        json!({"config":{"access_scope":"administrators"}}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let mut invalid = definition.clone();
    invalid["initial_state"] = json!("done");
    call(
        &client,
        &a,
        Method::PUT,
        &workflow_path,
        Some(token),
        json!({"revision":1,"definition":invalid,"confirm_existing_records":true}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let mut tasks = Vec::new();
    for i in 0..12 {
        let (c, t, p, base, l) = (
            client.clone(),
            token.to_owned(),
            layout_path.clone(),
            if i % 2 == 0 { a.clone() } else { b.clone() },
            layout.clone(),
        );
        tasks.push(tokio::spawn(async move {
            let r = c
                .put(format!("{base}{p}"))
                .bearer_auth(t)
                .json(&json!({"revision":0,"layout":l}))
                .send()
                .await
                .unwrap();
            (r.status(), r.json::<Value>().await.unwrap())
        }));
    }
    let mut won = 0;
    for t in tasks {
        let (s, v) = t.await.unwrap();
        if s == StatusCode::OK {
            won += 1;
            assert_eq!(v["revision"], 1);
        } else {
            assert_eq!(s, StatusCode::CONFLICT, "{v}");
        }
    }
    assert_eq!(won, 1);
    let check = call(
        &client,
        &a,
        Method::GET,
        &format!("{}/archive-check", field_path("title")),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(
        check["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["kind"] == "workspace")
    );
    assert!(
        check["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["kind"] == "workflow")
    );
    call(
        &client,
        &a,
        Method::PUT,
        &field_path("title"),
        Some(token),
        json!({"active":false}),
        StatusCode::CONFLICT,
    )
    .await;
    let err = query("DELETE FROM mx_workspace.workspace_history WHERE module_uid=$1")
        .bind(module)
        .execute(&db.pool)
        .await
        .unwrap_err();
    assert_eq!(
        err.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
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
    let employees = employees["module"]["uid"].as_str().unwrap();
    let employee_field = call(
        &client,
        &a,
        Method::POST,
        &format!("/mx/v1/admin/modules/{employees}/fields"),
        Some(token),
        json!({"key":"name","label":"Employee name","field_type":"text"}),
        StatusCode::CREATED,
    )
    .await;
    let relationship=call(&client,&a,Method::POST,&fields,Some(token),json!({"key":"employee","label":"Employee","field_type":"relationship","config":{"target_module_uid":employees,"label_field":"name"}}),StatusCode::CREATED).await;
    let employee_check = call(
        &client,
        &a,
        Method::GET,
        &format!(
            "/mx/v1/admin/schema/fields/{}/archive-check",
            employee_field["uid"].as_str().unwrap()
        ),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        employee_check["blockers"][0]["kind"],
        "relationship_display"
    );
    assert_eq!(employee_check["blockers"][0]["module_name"], "Requests");
    call(
        &client,
        &a,
        Method::PUT,
        &format!("/mx/v1/admin/modules/{employees}"),
        Some(token),
        json!({"active":false}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let e = call(
        &client,
        &a,
        Method::POST,
        &format!("/mx/v1/modules/{employees}/records"),
        Some(token),
        json!({"values":{"name":"Employee A"}}),
        StatusCode::CREATED,
    )
    .await;
    let revision = call(
        &client,
        &a,
        Method::GET,
        &record,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await["revision"]
        .as_i64()
        .unwrap();
    call(
        &client,
        &a,
        Method::PATCH,
        &record,
        Some(token),
        json!({"base_revision":revision,"changes":{"employee":e["uid"]}}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &format!(
            "/mx/v1/admin/schema/fields/{}",
            relationship["uid"].as_str().unwrap()
        ),
        Some(token),
        json!({"config":{"target_module_uid":employees,"label_field":"name","multiple":true}}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let check = call(
        &client,
        &a,
        Method::GET,
        &format!(
            "/mx/v1/admin/schema/fields/{}/archive-check",
            relationship["uid"].as_str().unwrap()
        ),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(check["blockers"][0]["kind"], "stored_links");
    let changed=call(&client,&a,Method::PUT,&format!("/mx/v1/admin/modules/{module}"),Some(token),json!({"name":"Request workspace","position":25,"color":"#abcdef","config":{"record_visibility":"creator"},"permissions":[{"access_level":0,"can_read":false,"can_create":false,"can_update":false,"can_delete":false,"can_configure":false,"can_report":false,"can_attachments":false}]}),StatusCode::OK).await;
    assert_eq!(changed["module"]["name"], "Request workspace");
    assert_eq!(changed["module"]["position"], 25);
    assert_eq!(changed["module"]["permissions"][0]["can_read"], true);
    call(
        &client,
        &a,
        Method::DELETE,
        &format!("/mx/v1/admin/modules/{module}"),
        Some(token),
        json!({}),
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    // Configuration counts are not exposed to ordinary readers, and a readable
    // module does not grant structural authority through the new endpoints.
    call(&client,&a,Method::POST,"/mx/v1/user/create",Some(token),json!({"email":"reader@configuration.test","name":"Reader","password":password,"access_level":3}),StatusCode::CREATED).await;
    let user = login(
        &client,
        &b,
        "reader@configuration.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let user_token = user["access_token"].as_str().unwrap();
    call(
        &client,
        &b,
        Method::GET,
        &layout_path,
        Some(user_token),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    call(&client,&a,Method::PUT,&format!("/mx/v1/admin/accounts/{}/modules",user["uid"].as_str().unwrap()),Some(token),json!({"revision":0,"grants":[{"module_uid":module,"can_read":true,"can_create":false,"can_update":false,"can_delete":false,"can_configure":false,"can_report":false,"can_attachments":false}]}),StatusCode::OK).await;
    let cfg = call(
        &client,
        &b,
        Method::GET,
        &workflow_path,
        Some(user_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(cfg["existing_records"].is_null());
    call(
        &client,
        &b,
        Method::GET,
        &layout_path,
        Some(user_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &b,
        Method::PUT,
        &layout_path,
        Some(user_token),
        json!({"revision":1,"layout":layout}),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &b,
        Method::PUT,
        &workflow_path,
        Some(user_token),
        json!({"revision":1,"definition":definition,"confirm_existing_records":true}),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &b,
        Method::PUT,
        &field_path("title"),
        Some(user_token),
        json!({"label":"Forbidden"}),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &b,
        Method::GET,
        &format!("{}/archive-check", field_path("title")),
        Some(user_token),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &b,
        Method::PUT,
        &format!("/mx/v1/admin/modules/{module}"),
        Some(user_token),
        json!({"name":"Forbidden"}),
        StatusCode::FORBIDDEN,
    )
    .await;
    // Same-revision process configuration contenders produce exactly one history entry.
    let mut tasks = Vec::new();
    for i in 0..12 {
        let (c, t, p, base, d) = (
            client.clone(),
            token.to_owned(),
            workflow_path.clone(),
            if i % 2 == 0 { a.clone() } else { b.clone() },
            definition.clone(),
        );
        tasks.push(tokio::spawn(async move {
            c.put(format!("{base}{p}"))
                .bearer_auth(t)
                .json(&json!({"revision":1,"definition":d,"confirm_existing_records":true}))
                .send()
                .await
                .unwrap()
                .status()
        }));
    }
    let mut won = 0;
    for t in tasks {
        match t.await.unwrap() {
            StatusCode::OK => won += 1,
            s => assert_eq!(s, StatusCode::CONFLICT),
        }
    }
    assert_eq!(won, 1);
    let n: i64 =
        query("SELECT count(*) n FROM mx_workspace.workflow_config_history WHERE module_uid=$1")
            .bind(module)
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .get("n");
    assert_eq!(n, 2);
    assert!(!std::path::Path::new(&crate::config::load_config::CONFIG.database.db_path).exists());
    let _ = stop_a.send(());
    let _ = stop_b.send(());
    task_a.await.unwrap();
    task_b.await.unwrap();
    db.close().await;
    other.close().await;
    let reopened = Database::connect(&runtime()).await.unwrap();
    reopened.verify_schema().await.unwrap();
    let (c, stop_c, task_c) = api(reopened.clone()).await;
    let stored = call(
        &client,
        &c,
        Method::GET,
        &workflow_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(stored["revision"], 2);
    let stored = call(
        &client,
        &c,
        Method::GET,
        &layout_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(stored["revision"], 1);
    let _ = stop_c.send(());
    task_c.await.unwrap();
    reopened.close().await;
    owner.close().await;
    println!(
        "Native PostgreSQL module/field/configuration HTTP passed: safe datatype changes, unique-index rollback/rebuild, formula backfill rollback, archive/reactivation and named cross-module/process/layout dependencies; revision races across two DML pools and immutable history; module privacy/permissions and reopen. Retained {name}. File consumers and workflow decisions remain separately gated."
    );
}
