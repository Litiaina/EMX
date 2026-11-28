use super::{
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
    *,
};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires an explicitly isolated PostgreSQL fixture on the test HDD"]
async fn real_postgres_import_recovery_concurrent_progress_and_row_errors() {
    assert_eq!(
        std::env::var("MX_ORIGIN_WORKSPACE_TEST_CONFIRM").unwrap(),
        "isolated-http-identities"
    );
    let root = fixture_root();
    let (owner, name) = fresh(&root, "imports").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_import_app_{}", Uuid::new_v4().simple());
    query(&format!(
        "CREATE ROLE {role} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOBYPASSRLS"
    ))
    .execute(&owner.pool)
    .await
    .unwrap();
    setup::grant_runtime(&owner, &role).await.unwrap();
    let mut runtime = config(&root, &name);
    runtime.url = runtime
        .url
        .replace("user=origin_test", &format!("user={role}"));
    let db = Database::connect(&runtime).await.unwrap();
    db.verify_schema().await.unwrap();
    let other = Database::connect(&runtime).await.unwrap();
    other.verify_schema().await.unwrap();
    let (a, stop_a, task_a) = api(db.clone()).await;
    let (b, stop_b, task_b) = api(other.clone()).await;
    let client = Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .unwrap();
    let email = "admin@import.example";
    let password = "Synthetic import password 2026";
    let key = std::env::var("AUTH_KEYS").unwrap();
    call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&key),
        json!({"email":email,"password":password,"name":"Import Administrator"}),
        StatusCode::CREATED,
    )
    .await;
    let session = login(&client, &a, email, password, Value::Null, StatusCode::OK).await;
    let token = session["access_token"].as_str().unwrap();
    let module = call(
        &client,
        &a,
        Method::POST,
        "/mx/v1/admin/modules",
        Some(token),
        json!({"name":"Records import"}),
        StatusCode::CREATED,
    )
    .await;
    let module = module["module"]["uid"].as_str().unwrap();
    let fields = format!("/mx/v1/admin/modules/{module}/fields");
    for request in [
        json!({"key":"title","label":"Title","field_type":"text","required":true,"unique_value":true}),
        json!({"key":"received","label":"Received","field_type":"date","required":true}),
        json!({"key":"form","label":"Supporting form","field_type":"attachments","required":true}),
    ] {
        call(
            &client,
            &a,
            Method::POST,
            &fields,
            Some(token),
            request,
            StatusCode::CREATED,
        )
        .await;
    }
    let path = format!("/mx/v1/modules/{module}/imports");
    let uid = Uuid::new_v4();
    let job_path = format!("{path}/{uid}");
    let process_path = format!("{job_path}/process");
    let retry_path = format!("{job_path}/retry");
    let csv =
        "Title,Received\nFirst,2026-11-01\nSecond,2026-11-02\nFirst,2026-11-03\nBad date,broken\n";
    let boundary = "emx-import-test-fixed-boundary";
    let form = |source: &str, job: Uuid| {
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"job_uid\"\r\n\r\n{job}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"sample.csv\"\r\nContent-Type: text/csv\r\n\r\n{source}\r\n--{boundary}--\r\n"
        )
    };
    let content_type = format!("multipart/form-data; boundary={boundary}");
    for router in [&a, &b] {
        let response = client
            .post(format!("{router}{path}"))
            .bearer_auth(token)
            .header("content-type", &content_type)
            .body(form(csv, uid))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let job: Value = response.json().await.unwrap();
        assert_eq!(job["uid"], uid.to_string());
        assert_eq!(job["state"], "draft");
    }
    let response = client
        .post(format!("{a}{path}"))
        .bearer_auth(token)
        .header("content-type", &content_type)
        .body(form("Other,File\n", uid))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let mapping = json!({"sheets":[{"index":0,"header_row":1,"first_data_row":2,
        "columns":[{"column":1,"key":"title"},{"column":2,"key":"received","date_format":"iso"}]}]});
    let job = call(
        &client,
        &a,
        Method::PUT,
        &format!("{job_path}/configure"),
        Some(token),
        mapping.clone(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(job["total"], 4);
    assert_eq!(job["validation"]["ready"], 3);
    assert_eq!(job["validation"]["invalid"], 1);

    // Cause the second insert to fail after the first record was tentatively
    // written. The runtime can write records, but only the fixture owner can
    // install this trigger.
    sqlx_core::raw_sql::raw_sql(
        "
        CREATE FUNCTION mx_workspace.test_fail_import() RETURNS TRIGGER LANGUAGE plpgsql AS $$
        BEGIN
            IF EXISTS (SELECT 1 FROM mx_workspace.records WHERE module_uid=NEW.module_uid) THEN
                RAISE EXCEPTION 'fixture failure' USING ERRCODE='55000';
            END IF;
            RETURN NEW;
        END $$;
        CREATE TRIGGER test_fail_import BEFORE INSERT ON mx_workspace.records
        FOR EACH ROW EXECUTE FUNCTION mx_workspace.test_fail_import();",
    )
    .execute(&owner.pool)
    .await
    .unwrap();
    call(
        &client,
        &a,
        Method::POST,
        &process_path,
        Some(token),
        json!({}),
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    let row = query(
        "SELECT (SELECT count(*) FROM mx_workspace.records) AS records,
        (SELECT count(*) FROM mx_workspace.record_versions) AS versions,
        (SELECT count(*) FROM mx_workspace.audit_log WHERE action='record.create') AS audits",
    )
    .fetch_one(&owner.pool)
    .await
    .unwrap();
    assert_eq!(row.get::<i64, _>("records"), 0);
    assert_eq!(row.get::<i64, _>("versions"), 0);
    assert_eq!(row.get::<i64, _>("audits"), 0);
    let unchanged = call(
        &client,
        &b,
        Method::GET,
        &job_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(unchanged["pending"], 4);
    query("DROP TRIGGER test_fail_import ON mx_workspace.records")
        .execute(&owner.pool)
        .await
        .unwrap();

    let both = tokio::join!(
        call(
            &client,
            &a,
            Method::POST,
            &process_path,
            Some(token),
            json!({}),
            StatusCode::OK
        ),
        call(
            &client,
            &b,
            Method::POST,
            &process_path,
            Some(token),
            json!({}),
            StatusCode::OK
        ),
    );
    for job in [both.0, both.1] {
        assert_eq!(job["imported"], 2);
        assert_eq!(job["failed"], 2);
        assert_eq!(job["pending"], 0);
    }
    let failure_rows = call(
        &client,
        &b,
        Method::GET,
        &format!("{job_path}/rows?state=failed"),
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(
        failure_rows["rows"][0]["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("must be unique")
    );
    assert!(
        failure_rows["rows"][1]["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("Invalid date")
    );
    let correction = json!({"sheet":0,"row":4,"values":{"title":"Third","received":"2026-11-03"}});
    let first = call(
        &client,
        &b,
        Method::POST,
        &retry_path,
        Some(token),
        correction.clone(),
        StatusCode::OK,
    )
    .await;
    let replay = call(
        &client,
        &a,
        Method::POST,
        &retry_path,
        Some(token),
        correction,
        StatusCode::OK,
    )
    .await;
    assert_eq!(first, replay);
    let corrected = call(
        &client,
        &a,
        Method::GET,
        &job_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(corrected["imported"], 3);
    assert_eq!(corrected["failed"], 1);
    call(
        &client,
        &b,
        Method::DELETE,
        &job_path,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let count: i64 = query("SELECT count(*) FROM mx_workspace.records WHERE module_uid=$1")
        .bind(module)
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .get(0);
    assert_eq!(count, 3);
    let audits: i64 = query("SELECT count(*) FROM mx_workspace.audit_log WHERE action='record.create' AND user_agent='EMX spreadsheet import'")
        .fetch_one(&owner.pool).await.unwrap().get(0);
    assert_eq!(audits, 3);

    if std::env::var("EMX_IMPORT_TEST_SCALE").as_deref() == Ok("10500") {
        let scale = Uuid::new_v4();
        let scale_path = format!("{path}/{scale}");
        let content = (0..10_500).fold(String::from("Title,Received\n"), |mut text, index| {
            use std::fmt::Write as _;
            writeln!(text, "Imported {index},2026-11-01").unwrap();
            text
        });
        let started = Instant::now();
        let response = client
            .post(format!("{a}{path}"))
            .bearer_auth(token)
            .header("content-type", &content_type)
            .body(form(&content, scale))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let configured = call(
            &client,
            &a,
            Method::PUT,
            &format!("{scale_path}/configure"),
            Some(token),
            mapping,
            StatusCode::OK,
        )
        .await;
        assert_eq!(configured["validation"]["ready"], 10_500);
        let records_path = format!("/mx/v1/modules/{module}/records");
        let work = format!("{scale_path}/process");
        let mut peak_save = Duration::ZERO;
        let mut batches = 0;
        loop {
            let batch = call(
                &client,
                &a,
                Method::POST,
                &work,
                Some(token),
                json!({}),
                StatusCode::OK,
            );
            let job = if batches % 25 == 0 {
                let save_started = Instant::now();
                let interactive = async {
                    call(&client,&b,Method::POST,&records_path,Some(token),
                        json!({"values":{"title":format!("Interactive {batches}"),"received":"2026-11-12"}}),
                        StatusCode::CREATED).await;
                    save_started.elapsed()
                };
                let (job, save) = tokio::join!(batch, interactive);
                peak_save = peak_save.max(save);
                job
            } else {
                batch.await
            };
            batches += 1;
            if job["pending"] == 0 {
                assert_eq!(job["imported"], 10_500);
                assert_eq!(job["failed"], 0);
                break;
            }
            assert!(
                batches <= 10_500,
                "each successful request must advance progress"
            );
        }
        println!(
            "Imported 10,500 rows in {batches} committed batches over {:?}. Highest sampled overlapping record-save latency {peak_save:?}.",
            started.elapsed()
        );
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
        "PostgreSQL import rollback, retry, duplicate protection and row failures verified using independent connection pools. Fixture database {name}."
    );
}
