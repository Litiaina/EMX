use super::{
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
    *,
};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires isolated PostgreSQL and HTTP identities"]
async fn real_postgres_dashboard_configuration_measures_and_scoped_csv() {
    let root = fixture_root();
    let (owner, name) = fresh(&root, "dashboard").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_report_{}", Uuid::new_v4().simple());
    query(&format!(
        "CREATE ROLE {role} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS"
    ))
    .execute(&owner.pool)
    .await
    .unwrap();
    setup::grant_runtime(&owner, &role).await.unwrap();
    let mut cfg = config(&root, &name);
    cfg.url = cfg.url.replace("user=origin_test", &format!("user={role}"));
    let db = Database::connect(&cfg).await.unwrap();
    db.verify_schema().await.unwrap();
    let (base, stop, task) = api(db.clone()).await;
    let client = Client::new();
    let password = "Origin dashboard test fixture only 2026";
    let bootstrap = std::env::var("AUTH_KEYS").unwrap();
    call(
        &client,
        &base,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&bootstrap),
        json!({"email":"admin@dashboard.test","name":"Report admin","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let admin = login(
        &client,
        &base,
        "admin@dashboard.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let token = admin["access_token"].as_str().unwrap();
    call(&client,&base,Method::POST,"/mx/v1/user/create",Some(token),
         json!({"email":"reader@dashboard.test","name":"Report reader","password":password,"access_level":2}),StatusCode::CREATED).await;
    let reader = login(
        &client,
        &base,
        "reader@dashboard.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let reader_token = reader["access_token"].as_str().unwrap();
    let reader_uid = reader["uid"].as_str().unwrap();
    let config_path = "/mx/v1/dashboard/config";
    let initial = call(
        &client,
        &base,
        Method::GET,
        config_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(initial["config"]["widgets"], json!([]));
    let module = call(
        &client,
        &base,
        Method::POST,
        "/mx/v1/admin/modules",
        Some(token),
        json!({"name":"Dashboard fixture","config":{"record_visibility":"creator"}}),
        StatusCode::CREATED,
    )
    .await;
    let module = module["module"]["uid"].as_str().unwrap();
    let schema = format!("/mx/v1/admin/modules/{module}/fields");
    let status = call(
        &client,
        &base,
        Method::POST,
        &schema,
        Some(token),
        json!({"key":"status","label":"Status","field_type":"text"}),
        StatusCode::CREATED,
    )
    .await;
    let date = call(
        &client,
        &base,
        Method::POST,
        &schema,
        Some(token),
        json!({"key":"date","label":"Date","field_type":"date"}),
        StatusCode::CREATED,
    )
    .await;
    let restricted = call(&client,&base,Method::POST,&schema,Some(token),
        json!({"key":"private","label":"Private group","field_type":"text","config":{"access_scope":"administrators"}}),StatusCode::CREATED).await;
    let docs = call(
        &client,
        &base,
        Method::POST,
        &schema,
        Some(token),
        json!({"key":"docs","label":"Documents","field_type":"attachments"}),
        StatusCode::CREATED,
    )
    .await;
    let records = format!("/mx/v1/modules/{module}/records");
    let record = call(
        &client,
        &base,
        Method::POST,
        &records,
        Some(token),
        json!({"values":{"status":"Done","date":"2024-01-01","private":"private fixture"}}),
        StatusCode::CREATED,
    )
    .await;
    call(
        &client,
        &base,
        Method::POST,
        &records,
        Some(token),
        json!({"values":{"status":"Pending","date":"2024-01-08","private":"admin-only record"}}),
        StatusCode::CREATED,
    )
    .await;
    let admin_config = "/mx/v1/admin/dashboard-config";
    let widget = json!({"uid":"date-widget","title":"Completed","display_mode":"table","kind":"action_rate","module_uid":module,
        "action_field_uid":status["uid"],"action_mode":"equals","action_value":"done","date_field_uid":date["uid"],"time_bucket":"week"});
    let config = json!({"config":{"widgets":[widget],"show_user_performance":true}});
    let saved = call(
        &client,
        &base,
        Method::PUT,
        admin_config,
        Some(token),
        config.clone(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(saved["revision"], 1);
    call(
        &client,
        &base,
        Method::PUT,
        admin_config,
        Some(reader_token),
        config,
        StatusCode::FORBIDDEN,
    )
    .await;
    let hidden = call(
        &client,
        &base,
        Method::GET,
        config_path,
        Some(reader_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(hidden["config"]["widgets"], json!([]));
    query("UPDATE mx_workspace.module_permissions SET can_read=true,can_report=true,can_attachments=true WHERE module_uid=$1 AND access_level=2")
        .bind(module).execute(&owner.pool).await.unwrap();
    query("INSERT INTO mx_workspace.module_account_permissions(module_uid,user_uid,can_read,can_report,can_attachments,updated_at) VALUES($1,$2,true,true,true,0)")
        .bind(module).bind(reader_uid).execute(&owner.pool).await.unwrap();
    query("UPDATE mx_workspace.records SET creator_uid=$1 WHERE uid=$2")
        .bind(reader_uid)
        .bind(record["uid"].as_str().unwrap())
        .execute(&owner.pool)
        .await
        .unwrap();
    let shown = call(
        &client,
        &base,
        Method::GET,
        config_path,
        Some(reader_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(shown["config"]["widgets"][0]["uid"], "date-widget");
    assert_eq!(shown["config"]["show_user_performance"], false);
    let measure = format!(
        "/mx/v1/reports/action-rate?module_uid={module}&action_mode=equals&action_field_uid={}&action_value=done&date_field_uid={}&time_bucket=week&date_from=2024-01-01&date_to=2024-01-31",
        status["uid"].as_str().unwrap(),
        date["uid"].as_str().unwrap()
    );
    let measured = call(
        &client,
        &base,
        Method::GET,
        &measure,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        measured["rows"],
        json!([{"group":"2024-W01","total":1,"actioned":1,"pending":0,"rate":100.0},{"group":"2024-W02","total":1,"actioned":0,"pending":1,"rate":0.0}])
    );
    let seen = call(
        &client,
        &base,
        Method::GET,
        &measure,
        Some(reader_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(seen["rows"], json!([measured["rows"][0]]));
    let hidden_measure = format!(
        "/mx/v1/reports/action-rate?module_uid={module}&action_mode=all&group_field_uid={}",
        restricted["uid"].as_str().unwrap()
    );
    let hidden = call(
        &client,
        &base,
        Method::GET,
        &hidden_measure,
        Some(reader_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(hidden["rows"], json!([]));
    let presence = format!(
        "/mx/v1/reports/action-rate?module_uid={module}&attachment_field_uid={}",
        docs["uid"].as_str().unwrap()
    );
    let files = call(
        &client,
        &base,
        Method::GET,
        &presence,
        Some(reader_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(files["rows"][0]["pending"], 1);
    let filter = serde_json::to_string(
        &json!([{"field_uid":status["uid"],"operator":"contains","value":"on"}]),
    )
    .unwrap();
    let filtered = client
        .get(format!("{base}/mx/v1/reports/action-rate"))
        .bearer_auth(token)
        .query(&[
            ("module_uid", module),
            ("action_mode", "all"),
            ("filters", &filter),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(filtered.status(), StatusCode::OK);
    assert_eq!(
        filtered.json::<Value>().await.unwrap()["rows"][0]["total"],
        1
    );
    let activity = call(
        &client,
        &base,
        Method::GET,
        "/mx/v1/reports/user-performance",
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(activity["rows"].as_array().unwrap().len(), 2);
    assert_eq!(activity["rows"][0]["records_created"], 2);
    call(
        &client,
        &base,
        Method::GET,
        "/mx/v1/reports/user-performance",
        Some(reader_token),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    for (kind, header) in [
        ("records", "record_uid,Status,Date,Documents [Files]"),
        ("attachments", "record_uid,attachment_field_uid"),
    ] {
        let response = client
            .get(format!(
                "{base}/mx/v1/reports/export.csv?module_uid={module}&kind={kind}"
            ))
            .bearer_auth(reader_token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            response.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with("text/csv")
        );
        let csv = response.text().await.unwrap();
        assert!(csv.starts_with(header), "{csv}");
        assert!(
            !csv.contains("Pending")
                && !csv.contains("private fixture")
                && !csv.contains("Private group")
        );
        if kind == "records" {
            assert!(csv.contains("Done"));
        }
    }
    let _ = stop.send(());
    task.await.unwrap();
    db.close().await;
    owner.close().await;
}
