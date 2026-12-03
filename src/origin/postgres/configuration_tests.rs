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
    let lightweight_process = call(
        &client,
        &b,
        Method::GET,
        &format!("{workflow_path}?include_existing_records=false"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(lightweight_process["existing_records"].is_null());
    assert_eq!(lightweight_process["revision"], process["revision"]);
    assert_eq!(lightweight_process["definition"], process["definition"]);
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
    let quota = call(
        &client,
        &a,
        Method::POST,
        &format!("/mx/v1/admin/modules/{employees}/fields"),
        Some(token),
        json!({"key":"quota","label":"Quota","field_type":"integer"}),
        StatusCode::CREATED,
    )
    .await;
    let relationship=call(&client,&a,Method::POST,&fields,Some(token),json!({"key":"employee","label":"Employee","field_type":"relationship","config":{"target_module_uid":employees,"label_field":"name","auto_fill":[{"source_field":"quota","target_field":"amount"}]}}),StatusCode::CREATED).await;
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
    call(&client,&a,Method::POST,&fields,Some(token),json!({"key":"employee_name","label":"Current employee name","field_type":"lookup","config":{"relationship_field":"employee","target_field":"name"}}),StatusCode::CREATED).await;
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
        json!({"values":{"name":"Employee A","quota":7}}),
        StatusCode::CREATED,
    )
    .await;
    let picker = format!(
        "/mx/v1/relationships/{}/options",
        relationship["uid"].as_str().unwrap()
    );
    let preview_path = format!(
        "/mx/v1/relationships/{}/preview",
        relationship["uid"].as_str().unwrap()
    );
    let choices = call(
        &client,
        &b,
        Method::GET,
        &picker,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(choices["items"].as_array().unwrap().len(), 1);
    assert_eq!(choices["items"][0]["uid"], e["uid"]);
    assert_eq!(choices["items"][0]["label"], "Employee A");
    let preview_counts=query("SELECT (SELECT count(*) FROM mx_workspace.record_versions) AS versions,(SELECT count(*) FROM mx_workspace.events) AS events").fetch_one(&owner.pool).await.unwrap();
    let preview = call(
        &client,
        &b,
        Method::POST,
        &preview_path,
        Some(token),
        json!({"value":e["uid"]}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(preview["values"]["amount"], 7);
    assert_eq!(preview["computed"]["employee_name"], json!(["Employee A"]));
    let preview = call(
        &client,
        &b,
        Method::POST,
        &preview_path,
        Some(token),
        json!({"value":null}),
        StatusCode::OK,
    )
    .await;
    assert!(preview["values"]["amount"].is_null());
    assert_eq!(preview["computed"]["employee_name"], json!([]));
    call(
        &client,
        &a,
        Method::POST,
        &preview_path,
        Some(token),
        json!({"value":"unavailable"}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let after_preview=query("SELECT (SELECT count(*) FROM mx_workspace.record_versions) AS versions,(SELECT count(*) FROM mx_workspace.events) AS events").fetch_one(&owner.pool).await.unwrap();
    assert_eq!(
        preview_counts.get::<i64, _>("versions"),
        after_preview.get::<i64, _>("versions")
    );
    assert_eq!(
        preview_counts.get::<i64, _>("events"),
        after_preview.get::<i64, _>("events")
    );
    call(
        &client,
        &a,
        Method::DELETE,
        &picker,
        Some(token),
        Value::Null,
        StatusCode::SERVICE_UNAVAILABLE,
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
    let related_path = format!(
        "/mx/v1/relationships/{employees}/{}/related",
        e["uid"].as_str().unwrap()
    );
    let reverse = call(
        &client,
        &a,
        Method::GET,
        &related_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(reverse["items"].as_array().unwrap().len(), 1);
    assert_eq!(reverse["items"][0]["uid"], r1["uid"]);
    assert_eq!(reverse["items"][0]["label"], "First");
    let epath = format!("/mx/v1/modules/{employees}/records");
    let literal_record = call(
        &client,
        &a,
        Method::POST,
        &epath,
        Some(token),
        json!({"values":{"name":"Literal%_!name","quota":1}}),
        StatusCode::CREATED,
    )
    .await;
    let team=call(&client,&a,Method::POST,&fields,Some(token),json!({"key":"team","label":"Team","field_type":"relationship","config":{"target_module_uid":employees,"label_field":"name","multiple":true}}),StatusCode::CREATED).await;
    call(&client,&a,Method::POST,&fields,Some(token),json!({"key":"team_quota","label":"Team quota","field_type":"rollup","config":{"relationship_field":"team","target_field":"quota","function":"sum"}}),StatusCode::CREATED).await;
    let preview = call(
        &client,
        &a,
        Method::POST,
        &format!(
            "/mx/v1/relationships/{}/preview",
            team["uid"].as_str().unwrap()
        ),
        Some(token),
        json!({"value":[e["uid"],literal_record["uid"]]}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(preview["computed"]["team_quota"].as_f64(), Some(8.0));
    let literal = call(
        &client,
        &a,
        Method::GET,
        &format!("{picker}?q=%25_!"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(literal["items"].as_array().unwrap().len(), 1);
    assert_eq!(literal["items"][0]["label"], "Literal%_!name");
    let mut pages = Vec::new();
    for i in 0..53 {
        let (c, t, p, base) = (
            client.clone(),
            token.to_owned(),
            epath.clone(),
            if i % 2 == 0 { a.clone() } else { b.clone() },
        );
        pages.push(tokio::spawn(async move {
            call(
                &c,
                &base,
                Method::POST,
                &p,
                Some(&t),
                json!({"values":{"name":format!("Page-{i:02}"),"quota":i}}),
                StatusCode::CREATED,
            )
            .await
        }));
    }
    for t in pages {
        t.await.unwrap();
    }
    let first = call(
        &client,
        &a,
        Method::GET,
        &format!("{picker}?q=Page-"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let second = call(
        &client,
        &b,
        Method::GET,
        &format!("{picker}?q=Page-&page=2"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(first["items"].as_array().unwrap().len(), 50);
    assert_eq!(first["has_next"], true);
    assert_eq!(second["items"].as_array().unwrap().len(), 3);
    assert_eq!(second["has_next"], false);
    assert_eq!(first["items"][0]["label"], "Page-00");
    assert_eq!(second["items"][0]["label"], "Page-50");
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
    assert!(
        check["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["kind"] == "stored_links")
    );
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
        &picker,
        Some(user_token),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &b,
        Method::POST,
        &preview_path,
        Some(user_token),
        json!({"value":e["uid"]}),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(&client,&a,Method::PUT,&format!("/mx/v1/admin/accounts/{}/modules",user["uid"].as_str().unwrap()),Some(token),json!({"revision":1,"grants":[{"module_uid":module,"can_read":true,"can_create":false,"can_update":false,"can_delete":false,"can_configure":false,"can_report":false,"can_attachments":false},{"module_uid":employees,"can_read":true,"can_create":false,"can_update":false,"can_delete":false,"can_configure":false,"can_report":false,"can_attachments":false}]}),StatusCode::OK).await;
    let reverse = call(
        &client,
        &b,
        Method::GET,
        &related_path,
        Some(user_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(reverse["items"], json!([]));
    call(
        &client,
        &a,
        Method::PUT,
        &format!(
            "/mx/v1/admin/schema/fields/{}",
            employee_field["uid"].as_str().unwrap()
        ),
        Some(token),
        json!({"config":{"access_scope":"creator"}}),
        StatusCode::OK,
    )
    .await;
    let choices = call(
        &client,
        &b,
        Method::GET,
        &picker,
        Some(user_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(choices["items"], json!([]));
    let preview = call(
        &client,
        &b,
        Method::POST,
        &preview_path,
        Some(user_token),
        json!({"value":e["uid"]}),
        StatusCode::OK,
    )
    .await;
    assert!(preview["computed"]["employee_name"].is_null());
    assert_eq!(preview["values"]["amount"], 7);
    call(
        &client,
        &a,
        Method::PUT,
        &format!(
            "/mx/v1/admin/schema/fields/{}",
            quota["uid"].as_str().unwrap()
        ),
        Some(token),
        json!({"config":{"access_scope":"administrators"}}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &b,
        Method::POST,
        &preview_path,
        Some(user_token),
        json!({"value":e["uid"]}),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &format!("/mx/v1/admin/modules/{employees}"),
        Some(token),
        json!({"config":{"record_visibility":"creator"}}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &b,
        Method::GET,
        &related_path,
        Some(user_token),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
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
    let choices = call(
        &client,
        &c,
        Method::GET,
        &format!("{picker}?q=Page-&page=2"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(choices["items"].as_array().unwrap().len(), 3);
    let _ = stop_c.send(());
    task_c.await.unwrap();
    reopened.close().await;
    owner.close().await;
    println!(
        "Native PostgreSQL module/field/configuration/relationship HTTP passed: safe datatype changes, unique-index rollback/rebuild, formula backfill rollback, archive/reactivation and named cross-module/process/layout dependencies; revision races across two DML pools and immutable history; literal relationship search and paging, no-write auto-fill/lookup previews, scoped reverse links, current grants/field/creator privacy and reopen. Retained {name}. File consumers and workflow decisions remain separately gated."
    );
}
