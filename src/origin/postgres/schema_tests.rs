use super::{
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
    *,
};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use sqlx_core::types::Json;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires explicitly isolated PostgreSQL and synthetic HTTP authentication"]
async fn real_postgres_field_schema_http_validation_races_and_backfill() {
    assert_eq!(
        std::env::var("MX_ORIGIN_WORKSPACE_TEST_CONFIRM").unwrap(),
        "isolated-http-identities"
    );
    let root = fixture_root();
    let (owner, name) = fresh(&root, "fields").await;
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
    let password = "Origin field fixture 2026";
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&key),
        json!({"email":"admin@fields.test","name":"Field administrator","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let admin = login(
        &client,
        &a,
        "admin@fields.test",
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
    let path = format!("/mx/v1/admin/modules/{module}/fields");
    let schema = format!("/mx/v1/modules/{module}/schema");
    let blank = call(
        &client,
        &a,
        Method::GET,
        &schema,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(blank["revision"], 1);
    assert_eq!(blank["fields"], json!([]));
    assert_eq!(blank["system_fields"], json!([]));
    let amount = call(
        &client,
        &a,
        Method::POST,
        &path,
        Some(token),
        json!({"key":"amount","label":"Amount","field_type":"integer","required":true}),
        StatusCode::CREATED,
    )
    .await;
    let mut tasks = Vec::new();
    for i in 0..20 {
        let (c, t, p, base) = (
            client.clone(),
            token.to_owned(),
            path.clone(),
            if i % 2 == 0 { a.clone() } else { b.clone() },
        );
        tasks.push(tokio::spawn(async move{call(&c,&base,Method::POST,&p,Some(&t),json!({"key":format!("field_{i}"),"label":format!("Field {i}"),"field_type":"text"}),StatusCode::CREATED).await}));
    }
    let mut positions = std::collections::BTreeSet::new();
    for t in tasks {
        positions.insert(t.await.unwrap()["position"].as_i64().unwrap());
    }
    assert_eq!(positions.len(), 20);
    let mut tasks = Vec::new();
    for i in 0..12 {
        let (c, t, p, base) = (
            client.clone(),
            token.to_owned(),
            path.clone(),
            if i % 2 == 0 { a.clone() } else { b.clone() },
        );
        tasks.push(tokio::spawn(async move {
            let r = c
                .post(format!("{base}{p}"))
                .bearer_auth(t)
                .json(&json!({"key":"same","label":"Same","field_type":"text"}))
                .send()
                .await
                .unwrap();
            (r.status(), r.json::<Value>().await.unwrap())
        }));
    }
    let mut created = 0;
    for t in tasks {
        let (status, v) = t.await.unwrap();
        if status == StatusCode::CREATED {
            created += 1;
        } else {
            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(v["error"], "field_key_conflict");
            assert_eq!(v["field_key_conflict"]["suggested_key"], "same_2");
        }
    }
    assert_eq!(created, 1);
    query("UPDATE mx_workspace.fields SET active=false WHERE module_uid=$1 AND key='same'")
        .bind(&module)
        .execute(&owner.pool)
        .await
        .unwrap();
    let duplicate = call(
        &client,
        &b,
        Method::POST,
        &path,
        Some(token),
        json!({"key":"same","label":"Replacement","field_type":"integer"}),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(duplicate["field_key_conflict"]["field"]["active"], false);
    for invalid in [
        json!({"key":"bad_type","label":"Bad","field_type":"script"}),
        json!({"key":"bad_formula","label":"Bad","field_type":"formula","config":{"expression":"missing+1"}}),
        json!({"key":"bad_self","label":"Bad","field_type":"formula","config":{"expression":"bad_self+1"}}),
        json!({"key":"bad_link","label":"Bad","field_type":"relationship","config":{"target_module_uid":"missing","label_field":"name"}}),
    ] {
        call(
            &client,
            &a,
            Method::POST,
            &path,
            Some(token),
            invalid,
            StatusCode::BAD_REQUEST,
        )
        .await;
    }
    // Existing record data exercises backfill; no synthetic SQLite validator.
    let uid = uuid::Uuid::new_v4().to_string();
    query("INSERT INTO mx_workspace.records(uid,module_uid,creator_uid,created_at,updated_at) VALUES($1,$2,$3,1,1)").bind(&uid).bind(&module).bind(admin["uid"].as_str().unwrap()).execute(&owner.pool).await.unwrap();
    query("INSERT INTO mx_workspace.record_values(record_uid,field_uid,module_uid,value,revision,updated_by) VALUES($1,$2,$3,$4,1,$5)").bind(&uid).bind(amount["uid"].as_str().unwrap()).bind(&module).bind(Json(json!(7))).bind(admin["uid"].as_str().unwrap()).execute(&owner.pool).await.unwrap();
    let formula=call(&client,&b,Method::POST,&path,Some(token),json!({"key":"doubled","label":"Doubled","field_type":"formula","required":true,"unique_value":true,"config":{"expression":"amount*2","decimals":0}}),StatusCode::CREATED).await;
    assert_eq!(formula["required"], false);
    assert_eq!(formula["unique_value"], false);
    let saved=query("SELECT r.revision,v.value FROM mx_workspace.records r JOIN mx_workspace.record_values v ON v.record_uid=r.uid WHERE r.uid=$1 AND v.field_uid=$2").bind(&uid).bind(formula["uid"].as_str().unwrap()).fetch_one(&owner.pool).await.unwrap();
    assert_eq!(saved.get::<i64, _>("revision"), 2);
    assert_eq!(saved.get::<Json<Value>, _>("value").0, json!(14.0));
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
    call(&client,&b,Method::POST,&path,Some(token),json!({"key":"zero_division","label":"Invalid existing calculation","field_type":"formula","config":{"expression":"amount/0"}}),StatusCode::BAD_REQUEST).await;
    let after = call(
        &client,
        &a,
        Method::GET,
        &schema,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(before, after);
    let employees = call(
        &client,
        &b,
        Method::POST,
        "/mx/v1/admin/modules",
        Some(token),
        json!({"name":"Employees"}),
        StatusCode::CREATED,
    )
    .await;
    let employees = employees["module"]["uid"].as_str().unwrap();
    let epath = format!("/mx/v1/admin/modules/{employees}/fields");
    for (key, kind, cfg) in [
        ("name", "text", json!({})),
        ("quota", "integer", json!({})),
        (
            "total",
            "rollup",
            json!({"direction":"incoming","source_module_uid":module,"relationship_field":"employee","target_field":"amount","function":"sum"}),
        ),
    ] {
        if key == "total" {
            continue;
        }
        call(
            &client,
            &a,
            Method::POST,
            &epath,
            Some(token),
            json!({"key":key,"label":key,"field_type":kind,"config":cfg}),
            StatusCode::CREATED,
        )
        .await;
    }
    call(&client,&a,Method::POST,&path,Some(token),json!({"key":"employee","label":"Employee","field_type":"relationship","config":{"target_module_uid":employees,"label_field":"name","auto_fill":[{"source_field":"quota","target_field":"amount"}]}}),StatusCode::CREATED).await;
    let total=call(&client,&b,Method::POST,&epath,Some(token),json!({"key":"total","label":"Total","field_type":"rollup","config":{"direction":"incoming","source_module_uid":module,"relationship_field":"employee","target_field":"amount","function":"sum"}}),StatusCode::CREATED).await;
    assert_eq!(total["sortable"], false);
    assert_eq!(total["searchable"], false);
    let last = call(
        &client,
        &a,
        Method::GET,
        &schema,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let items: Vec<_> = last["fields"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["active"] == true)
        .rev()
        .map(|f| json!({"kind":"field","id":f["uid"]}))
        .collect();
    let order = format!("/mx/v1/admin/modules/{module}/schema/order");
    call(
        &client,
        &a,
        Method::PUT,
        &order,
        Some(token),
        json!({"items":[]}),
        StatusCode::CONFLICT,
    )
    .await;
    call(
        &client,
        &a,
        Method::PUT,
        &order,
        Some(token),
        json!({"items":items}),
        StatusCode::OK,
    )
    .await;
    let sorted = call(
        &client,
        &b,
        Method::GET,
        &schema,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let active: Vec<_> = sorted["fields"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["active"] == true)
        .collect();
    for (i, f) in active.iter().enumerate() {
        assert_eq!(f["uid"], items[i]["id"]);
        assert_eq!(f["position"], (i * 10) as i64);
    }
    assert!(!std::path::Path::new(&crate::config::load_config::CONFIG.database.db_path).exists());
    let _ = stop_a.send(());
    let _ = stop_b.send(());
    task_a.await.unwrap();
    task_b.await.unwrap();
    db.close().await;
    other.close().await;
    owner.close().await;
    println!(
        "Native PostgreSQL schema HTTP passed: runtime DML credentials, blank schema, parallel field creation/order, key collisions including archived keys, relationship/lookup/incoming-total and formula validation, transactional existing-record backfill and rollback. Retained {name}. Not full workspace qualification."
    );
}
