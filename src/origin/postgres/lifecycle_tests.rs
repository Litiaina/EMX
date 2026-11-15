use super::{
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
    *,
};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires explicitly isolated PostgreSQL and synthetic HTTP authentication"]
async fn real_postgres_record_lifecycle_restore_conflicts_and_races() {
    assert_eq!(
        std::env::var("MX_ORIGIN_WORKSPACE_TEST_CONFIRM").unwrap(),
        "isolated-http-identities"
    );
    let root = fixture_root();
    let (owner, name) = fresh(&root, "lifecycle").await;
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
    let password = "Origin lifecycle fixture 2026";
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&key),
        json!({"email":"admin@lifecycle.test","name":"Administrator","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let admin = login(
        &client,
        &a,
        "admin@lifecycle.test",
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
    for (key, kind, extra) in [
        ("title", "text", json!({})),
        ("amount", "integer", json!({})),
        ("empty", "text", json!({})),
        ("code", "text", json!({"unique_value":true})),
        (
            "parent",
            "relationship",
            json!({"config":{"target_module_uid":module,"label_field":"title"}}),
        ),
    ] {
        let mut data = json!({"key":key,"label":key,"field_type":kind});
        data.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        call(
            &client,
            &a,
            Method::POST,
            &fields,
            Some(token),
            data,
            StatusCode::CREATED,
        )
        .await;
    }
    let target = call(
        &client,
        &a,
        Method::POST,
        &records,
        Some(token),
        json!({"values":{"title":"Original","code":"ONE","amount":1}}),
        StatusCode::CREATED,
    )
    .await;
    let target_uid = target["uid"].as_str().unwrap();
    let target_path = format!("{records}/{target_uid}");
    let child = call(
        &client,
        &b,
        Method::POST,
        &records,
        Some(token),
        json!({"values":{"title":"Child","code":"TWO","parent":target_uid}}),
        StatusCode::CREATED,
    )
    .await;
    let child_uid = child["uid"].as_str().unwrap();
    let child_path = format!("{records}/{child_uid}");
    let history = call(
        &client,
        &a,
        Method::GET,
        &format!("{target_path}/versions"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let original = history["versions"][0]["uid"].as_str().unwrap();
    call(
        &client,
        &a,
        Method::DELETE,
        &target_path,
        Some(token),
        Value::Null,
        StatusCode::CONFLICT,
    )
    .await;
    let err = query("UPDATE mx_workspace.records SET deleted_at=1 WHERE uid=$1")
        .bind(target_uid)
        .execute(&db.pool)
        .await
        .unwrap_err();
    assert_eq!(
        err.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
    call(
        &client,
        &a,
        Method::DELETE,
        &child_path,
        Some(token),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    call(
        &client,
        &b,
        Method::GET,
        &child_path,
        Some(token),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    let trash = call(
        &client,
        &a,
        Method::GET,
        "/mx/v1/admin/trash",
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(trash["records"].as_array().unwrap().len(), 1);
    assert_eq!(trash["records"][0]["summary_fields"][0]["value"], "Child");
    let detail = call(
        &client,
        &b,
        Method::GET,
        &format!("/mx/v1/admin/trash/{child_uid}"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(detail["record"]["version_count"], 2);
    assert!(
        detail["record"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["key"] == "parent" && f["value"] == target_uid)
    );
    call(
        &client,
        &a,
        Method::DELETE,
        &target_path,
        Some(token),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        &records,
        Some(token),
        json!({"values":{"title":"Unique still retained in trash","code":"ONE"}}),
        StatusCode::CONFLICT,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        &format!("/mx/v1/admin/trash/{child_uid}/restore"),
        Some(token),
        Value::Null,
        StatusCode::CONFLICT,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        &format!("/mx/v1/admin/trash/{target_uid}/restore"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &b,
        Method::POST,
        &format!("/mx/v1/admin/trash/{child_uid}/restore"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let active = call(
        &client,
        &a,
        Method::GET,
        &child_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(active["revision"], 3);
    assert_eq!(active["values"]["parent"], target_uid);
    call(
        &client,
        &a,
        Method::PATCH,
        &child_path,
        Some(token),
        json!({"base_revision":1,"changes":{"empty":"Stale empty cell"}}),
        StatusCode::CONFLICT,
    )
    .await;
    call(
        &client,
        &a,
        Method::PATCH,
        &target_path,
        Some(token),
        json!({"base_revision":3,"changes":{"title":"Edited","code":"THREE","amount":3}}),
        StatusCode::OK,
    )
    .await;
    let competing = call(
        &client,
        &a,
        Method::POST,
        &records,
        Some(token),
        json!({"values":{"title":"Competing","code":"ONE"}}),
        StatusCode::CREATED,
    )
    .await;
    let before = call(
        &client,
        &a,
        Method::GET,
        &target_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        &format!("{target_path}/versions/{original}"),
        Some(token),
        Value::Null,
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(
        before,
        call(
            &client,
            &b,
            Method::GET,
            &target_path,
            Some(token),
            Value::Null,
            StatusCode::OK
        )
        .await
    );
    call(
        &client,
        &a,
        Method::PATCH,
        &format!("{records}/{}", competing["uid"].as_str().unwrap()),
        Some(token),
        json!({"base_revision":1,"changes":{"code":"FOUR"}}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &b,
        Method::POST,
        &format!("{target_path}/versions/{original}"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let restored = call(
        &client,
        &a,
        Method::GET,
        &target_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(restored["values"]["title"], "Original");
    assert_eq!(restored["values"]["code"], "ONE");
    assert_eq!(restored["revision"], 5);
    call(
        &client,
        &a,
        Method::PATCH,
        &target_path,
        Some(token),
        json!({"base_revision":4,"changes":{"empty":"Stale across version restore"}}),
        StatusCode::CONFLICT,
    )
    .await;
    // Self-links remain recoverable; they are not dangling after self-restoration.
    let own = call(
        &client,
        &a,
        Method::POST,
        &records,
        Some(token),
        json!({"values":{"title":"Self"}}),
        StatusCode::CREATED,
    )
    .await;
    let own = own["uid"].as_str().unwrap();
    let own_path = format!("{records}/{own}");
    call(
        &client,
        &a,
        Method::PATCH,
        &own_path,
        Some(token),
        json!({"base_revision":1,"changes":{"parent":own}}),
        StatusCode::OK,
    )
    .await;
    call(
        &client,
        &a,
        Method::DELETE,
        &own_path,
        Some(token),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    call(
        &client,
        &a,
        Method::POST,
        &format!("/mx/v1/admin/trash/{own}/restore"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let own_record = call(
        &client,
        &b,
        Method::GET,
        &own_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(own_record["values"]["parent"], own);
    // Concurrent link publication and target Trash cannot acknowledge a dangling
    // live reference. No injected sleeps or transaction-timeout relaxation.
    for i in 0..10 {
        let t = call(
            &client,
            &a,
            Method::POST,
            &records,
            Some(token),
            json!({"values":{"title":format!("Race target {i}")}}),
            StatusCode::CREATED,
        )
        .await;
        let uid = t["uid"].as_str().unwrap();
        let deletion = client
            .delete(format!("{a}{records}/{uid}"))
            .bearer_auth(token)
            .send();
        let creation = client
            .post(format!("{b}{records}"))
            .bearer_auth(token)
            .json(&json!({"values":{"title":format!("Race source {i}"),"parent":uid}}))
            .send();
        let (deletion, creation) = tokio::join!(deletion, creation);
        let d = deletion.unwrap().status();
        let c = creation.unwrap().status();
        assert!(
            matches!(
                (d, c),
                (StatusCode::NO_CONTENT, StatusCode::BAD_REQUEST)
                    | (StatusCode::CONFLICT, StatusCode::CREATED)
            ),
            "inconsistent lifecycle admission: {d} / {c}"
        );
    }
    // History restoration must satisfy current configured form rules.
    call(&client,&a,Method::POST,&fields,Some(token),json!({"key":"reason","label":"Reason","field_type":"text","config":{"form_rules":{"required_when":{"match":"all","conditions":[{"field":"amount","operator":"gt","value":0}]}}}}),StatusCode::CREATED).await;
    call(
        &client,
        &a,
        Method::PATCH,
        &target_path,
        Some(token),
        json!({"base_revision":5,"changes":{"reason":"Current explanation"}}),
        StatusCode::OK,
    )
    .await;
    let conflict = call(
        &client,
        &b,
        Method::POST,
        &format!("{target_path}/versions/{original}"),
        Some(token),
        Value::Null,
        StatusCode::CONFLICT,
    )
    .await;
    assert!(
        conflict["response"]
            .as_str()
            .unwrap()
            .starts_with("Version does not satisfy current form rules:")
    );
    call(&client,&a,Method::POST,"/mx/v1/user/create",Some(token),json!({"email":"reader@lifecycle.test","name":"Reader","password":password,"access_level":3}),StatusCode::CREATED).await;
    let reader = login(
        &client,
        &b,
        "reader@lifecycle.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let reader_token = reader["access_token"].as_str().unwrap();
    call(
        &client,
        &b,
        Method::GET,
        "/mx/v1/admin/trash",
        Some(reader_token),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &b,
        Method::POST,
        &format!("/mx/v1/admin/trash/{own}/restore"),
        Some(reader_token),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &b,
        Method::POST,
        &format!("{target_path}/versions/{original}"),
        Some(reader_token),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &client,
        &b,
        Method::DELETE,
        &target_path,
        Some(reader_token),
        Value::Null,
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
    let (c, stop_c, task_c) = api(reopened.clone()).await;
    let restored = call(
        &client,
        &c,
        Method::GET,
        &target_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(restored["values"]["reason"], "Current explanation");
    let _ = stop_c.send(());
    task_c.await.unwrap();
    reopened.close().await;
    owner.close().await;
    println!(
        "Native PostgreSQL record lifecycle HTTP passed: recoverable Trash/history restore, named active-link and restore-order guards, uniqueness rollback, empty-cell revision boundaries, current form/permission checks, self-links, ten cross-instance link-vs-trash races and reopen. Retained {name}. No native-file or whole-workspace qualification."
    );
}
