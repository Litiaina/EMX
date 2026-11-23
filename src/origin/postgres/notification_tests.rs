use super::{
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
    *,
};
use crate::api::notifications::NewNotification;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use sqlx_core::types::Json;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated PostgreSQL and HTTP identities"]
async fn real_postgres_notifications_delivery_permissions_replay_and_recovery() {
    let root = fixture_root();
    let (owner, name) = fresh(&root, "notifications").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_inbox_{}", uuid::Uuid::new_v4().simple());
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
    let (base, stop, task) = api(db.clone()).await;
    let c = Client::new();
    let key = std::env::var("AUTH_KEYS").unwrap();
    let password = "Origin inbox fixture password 2026";
    call(
        &c,
        &base,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&key),
        json!({"email":"admin@inbox.test","name":"Administrator","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let a = login(
        &c,
        &base,
        "admin@inbox.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let at = a["access_token"].as_str().unwrap();
    for i in 0..3 {
        call(&c,&base,Method::POST,"/mx/v1/user/create",Some(at),json!({"email":format!("reader-{i}@inbox.test"),"name":format!("Reader {i}"),"password":password,"access_level":2}),StatusCode::CREATED).await;
    }
    let m = call(
        &c,
        &base,
        Method::POST,
        "/mx/v1/admin/modules",
        Some(at),
        json!({"name":"Inbox requests"}),
        StatusCode::CREATED,
    )
    .await;
    let module = m["module"]["uid"].as_str().unwrap();
    let users =
        query("SELECT uid,email FROM mx_workspace.users WHERE access_level=2 ORDER BY email")
            .fetch_all(&db.pool)
            .await
            .unwrap();
    for u in &users {
        query("INSERT INTO mx_workspace.module_account_permissions(module_uid,user_uid,can_read,can_update,updated_at) VALUES($1,$2,true,true,0)").bind(module).bind(u.try_get::<String,_>("uid").unwrap()).execute(&db.pool).await.unwrap();
    }
    let muted = users[1].try_get::<String, _>("uid").unwrap();
    query("INSERT INTO mx_workspace.user_preferences(user_uid,revision,preferences,updated_at) VALUES($1,1,$2,0)").bind(&muted).bind(Json(json!({"notifications":{"mentions":false}}))).execute(&db.pool).await.unwrap();
    for (key, label, kind, config) in [
        (
            "reference",
            "Request number",
            "auto_number",
            json!({"prefix":"REQ-","padding":4}),
        ),
        (
            "private_note",
            "Private note",
            "text",
            json!({"access_scope":"administrators"}),
        ),
    ] {
        call(
            &c,
            &base,
            Method::POST,
            &format!("/mx/v1/admin/modules/{module}/fields"),
            Some(at),
            json!({"label":label,"key":key,"field_type":kind,"searchable":true,"config":config}),
            StatusCode::CREATED,
        )
        .await;
    }
    let policy_path = format!("/mx/v1/modules/{module}/notification-policy");
    let policy = json!({
        "revision":0,
        "policy":{"direct_replies":true,"reply_creator":true,"reply_assignee":true,
                  "assignment":false,"decision_creator":true,"review_recipients":"assigned"}
    });
    let saved = call(
        &c,
        &base,
        Method::PUT,
        &policy_path,
        Some(at),
        policy.clone(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(saved["revision"], 1);
    call(
        &c,
        &base,
        Method::PUT,
        &policy_path,
        Some(at),
        policy,
        StatusCode::CONFLICT,
    )
    .await;
    let r = call(
        &c,
        &base,
        Method::POST,
        &format!("/mx/v1/modules/{module}/records"),
        Some(at),
        json!({"values":{"private_note":"SECRET-FOR-INBOX"}}),
        StatusCode::CREATED,
    )
    .await;
    let record = r["uid"].as_str().unwrap();
    let count: i64 = query("SELECT count(*) AS n FROM mx_workspace.notification_jobs")
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .try_get("n")
        .unwrap();
    assert_eq!(
        count, 0,
        "ordinary record updates must never populate the inbox"
    );
    let reader_uid = users[0].try_get::<String, _>("uid").unwrap();
    let discussion = format!("/mx/v1/modules/{module}/records/{record}/discussion");
    call(
        &c,
        &base,
        Method::PUT,
        &format!("{discussion}/assignment"),
        Some(at),
        json!({"revision":0,"assignee_uid":reader_uid}),
        StatusCode::OK,
    )
    .await;
    assert!(
        !db.deliver_notification_batch().await.unwrap(),
        "assignment alerts were turned off"
    );
    let reply_uid = uuid::Uuid::new_v4();
    let entry = json!({"operation_uid":reply_uid,"body":"First response","mention_uid":muted});
    let saved = call(
        &c,
        &base,
        Method::POST,
        &discussion,
        Some(at),
        entry.clone(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(saved["uid"], reply_uid.to_string());
    assert_eq!(
        call(
            &c,
            &base,
            Method::POST,
            &discussion,
            Some(at),
            entry,
            StatusCode::OK
        )
        .await["replayed"],
        true
    );

    // A last-event failure rolls back inbox writes, watermarks AND job progress.
    sqlx_core::raw_sql::raw_sql("CREATE FUNCTION mx_workspace.fail_inbox() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.kind='notification.created' THEN RAISE EXCEPTION 'fixture last step' USING ERRCODE='23514'; END IF; RETURN NEW; END $$; CREATE TRIGGER fail_inbox BEFORE INSERT ON mx_workspace.events FOR EACH ROW EXECUTE FUNCTION mx_workspace.fail_inbox();").execute(&owner.pool).await.unwrap();
    assert!(other.deliver_notification_batch().await.is_err());
    assert_eq!(
        query("SELECT count(*) AS n FROM mx_workspace.notifications")
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .try_get::<i64, _>("n")
            .unwrap(),
        0
    );
    sqlx_core::raw_sql::raw_sql(
        "DROP TRIGGER fail_inbox ON mx_workspace.events; DROP FUNCTION mx_workspace.fail_inbox();",
    )
    .execute(&owner.pool)
    .await
    .unwrap();
    query("UPDATE mx_workspace.notification_jobs SET next_attempt='-infinity'")
        .execute(&db.pool)
        .await
        .unwrap();
    let mut workers = Vec::new();
    for i in 0..12 {
        let d = if i % 2 == 0 {
            db.clone()
        } else {
            other.clone()
        };
        workers.push(tokio::spawn(async move {
            d.deliver_notification_batch().await.unwrap()
        }));
    }
    for w in workers {
        w.await.unwrap();
    }
    assert_eq!(
        query("SELECT count(*) AS n FROM mx_workspace.notifications")
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .try_get::<i64, _>("n")
            .unwrap(),
        1
    );
    let reader = login(
        &c,
        &base,
        "reader-0@inbox.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let rt = reader["access_token"].as_str().unwrap();
    let inbox = call(
        &c,
        &base,
        Method::GET,
        "/mx/v1/notifications",
        Some(rt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(inbox["unread"], 1);
    assert_eq!(inbox["notifications"].as_array().unwrap().len(), 1);
    assert_eq!(inbox["notifications"][0]["kind"], "record.reply");
    assert_eq!(inbox["notifications"][0]["record_label"], "REQ-0001");
    assert_eq!(
        inbox["notifications"][0]["data"]["reply_uid"],
        reply_uid.to_string()
    );
    for (term, count) in [
        ("req-0001", 1),
        ("Administrator", 1),
        ("SECRET-FOR-INBOX", 0),
    ] {
        let found = call(
            &c,
            &base,
            Method::GET,
            &format!("/mx/v1/notifications?q={term}&category=replies&module_uid={module}"),
            Some(rt),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert_eq!(found["notifications"].as_array().unwrap().len(), count);
    }
    let thread = call(
        &c,
        &base,
        Method::GET,
        &format!("{discussion}?focus={reply_uid}"),
        Some(rt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(thread["anchored"], true);
    assert_eq!(thread["replies"][0]["body"], "First response");
    call(
        &c,
        &base,
        Method::GET,
        &policy_path,
        Some(rt),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    let notice = inbox["notifications"][0]["uid"].as_str().unwrap();
    // Another account cannot acknowledge a private notice.
    call(
        &c,
        &base,
        Method::POST,
        &format!("/mx/v1/notifications/{notice}/read"),
        Some(at),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    query("UPDATE mx_workspace.module_account_permissions SET can_read=false WHERE user_uid=$1")
        .bind(&reader_uid)
        .execute(&db.pool)
        .await
        .unwrap();
    let inbox = call(
        &c,
        &base,
        Method::GET,
        "/mx/v1/notifications",
        Some(rt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(inbox["unread"], 0);
    assert_eq!(inbox["notifications"], json!([]));
    query("UPDATE mx_workspace.module_account_permissions SET can_read=true WHERE user_uid=$1")
        .bind(&reader_uid)
        .execute(&db.pool)
        .await
        .unwrap();
    call(
        &c,
        &base,
        Method::POST,
        "/mx/v1/notifications/read-all",
        Some(rt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    // A backwards clock and replay of a durable source cannot hide future work
    // or duplicate it. The state row is authoritative, not source timestamp/id.
    query("UPDATE mx_workspace.notification_state SET through_created_at=last_created_at+10000 WHERE recipient_uid=$1").bind(&reader_uid).execute(&db.pool).await.unwrap();
    let direct = NewNotification {
        recipient_uid: reader_uid.clone(),
        kind: "workflow.changed".into(),
        title: "Approved".into(),
        body: "A decision was recorded.".into(),
        actor_uid: None,
        target_type: Some("record".into()),
        target_uid: Some(record.into()),
        module_uid: Some(module.into()),
        data: json!({}),
        dedup_key: Some("decision-one".into()),
        mandatory: false,
    };
    for _ in 0..2 {
        query("INSERT INTO mx_workspace.events(event_uid,recipient_uid,kind,payload,created_at) VALUES($1,$2,'notification.queued',$3,1)").bind(uuid::Uuid::new_v4()).bind(&reader_uid).bind(Json(json!(&direct))).execute(&db.pool).await.unwrap();
    }
    while other.deliver_notification_batch().await.unwrap() {}
    let inbox = call(
        &c,
        &base,
        Method::GET,
        "/mx/v1/notifications?unread_only=true",
        Some(rt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(inbox["unread"], 1);
    assert_eq!(inbox["notifications"].as_array().unwrap().len(), 1);
    let future = inbox["notifications"][0]["created_at"].as_i64().unwrap();
    let catch_up = call(
        &c,
        &base,
        Method::GET,
        &format!("/mx/v1/notifications?after={}&after_uid=", future - 1),
        Some(rt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(catch_up["notifications"].as_array().unwrap().len(), 1);
    // Privacy is re-evaluated after delivery, including creator-only modules.
    query("UPDATE mx_workspace.modules SET config=jsonb_set(config,'{record_visibility}','\"creator\"') WHERE uid=$1").bind(module).execute(&db.pool).await.unwrap();
    assert_eq!(
        call(
            &c,
            &base,
            Method::GET,
            "/mx/v1/notifications",
            Some(rt),
            Value::Null,
            StatusCode::OK
        )
        .await["notifications"],
        json!([])
    );
    // Targeted work stays bounded and survives application replacement.
    query("UPDATE mx_workspace.modules SET config='{}' WHERE uid=$1")
        .bind(module)
        .execute(&db.pool)
        .await
        .unwrap();
    query("INSERT INTO mx_workspace.users(uid,email,password_hash,name,created_at,access_level) SELECT 'fanout-'||lpad(n::text,4,'0'),'fanout-'||n||'@inbox.test',u.password_hash,'Synthetic recipient',0,2 FROM generate_series(1,130) n CROSS JOIN LATERAL (SELECT password_hash FROM mx_workspace.users WHERE access_level=0 LIMIT 1) u").execute(&db.pool).await.unwrap();
    query("INSERT INTO mx_workspace.module_account_permissions(module_uid,user_uid,can_read,updated_at) SELECT $1,uid,true,0 FROM mx_workspace.users WHERE uid LIKE 'fanout-%'").bind(module).execute(&db.pool).await.unwrap();
    query("INSERT INTO mx_workspace.events(event_uid,recipient_uid,kind,payload,created_at)
           SELECT gen_random_uuid(),uid,'notification.queued',jsonb_set($1::jsonb,'{recipient_uid}',to_jsonb(uid)),1
           FROM mx_workspace.users WHERE uid LIKE 'fanout-%'")
        .bind(Json(json!(direct))).execute(&db.pool).await.unwrap();
    assert!(db.deliver_notification_batch().await.unwrap());
    assert_eq!(
        query("SELECT count(*) AS n FROM mx_workspace.notifications WHERE recipient_uid LIKE 'fanout-%'")
            .fetch_one(&db.pool).await.unwrap().try_get::<i64, _>("n").unwrap(),
        8
    );
    // Reopen the repository; no local hub or worker memory is required.
    let reopened = Database::connect(&runtime()).await.unwrap();
    reopened.verify_schema().await.unwrap();
    let mut work = Vec::new();
    for _ in 0..12 {
        let d = reopened.clone();
        work.push(tokio::spawn(async move {
            while d.deliver_notification_batch().await.unwrap() {}
        }));
    }
    for w in work {
        w.await.unwrap();
    }
    assert_eq!(query("SELECT count(*) AS n FROM mx_workspace.notifications WHERE recipient_uid LIKE 'fanout-%'").fetch_one(&db.pool).await.unwrap().try_get::<i64,_>("n").unwrap(),130);
    assert!(!reopened.deliver_notification_batch().await.unwrap());
    // A malformed job stays inspectable, with backoff; a healthy job behind it
    // still delivers. A single bad row must not stall the entire organization.
    let poison = uuid::Uuid::new_v4();
    query("INSERT INTO mx_workspace.events(event_uid,recipient_uid,kind,payload,created_at) VALUES($1,$2,'notification.queued','{}',0)").bind(poison).bind(&reader_uid).execute(&db.pool).await.unwrap();
    let mut healthy = direct.clone();
    healthy.dedup_key = Some("after-poison".into());
    query("INSERT INTO mx_workspace.events(event_uid,recipient_uid,kind,payload,created_at) VALUES($1,$2,'notification.queued',$3,2)").bind(uuid::Uuid::new_v4()).bind(&reader_uid).bind(Json(json!(healthy))).execute(&db.pool).await.unwrap();
    assert!(reopened.deliver_notification_batch().await.is_err());
    assert!(reopened.deliver_notification_batch().await.unwrap());
    assert_eq!(
        query("SELECT attempts FROM mx_workspace.notification_jobs WHERE event_uid=$1")
            .bind(poison)
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .try_get::<i64, _>("attempts")
            .unwrap(),
        1
    );
    let (base2, stop2, task2) = api(reopened.clone()).await;
    call(
        &c,
        &base2,
        Method::GET,
        "/mx/v1/notifications",
        Some(at),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    stop2.send(()).unwrap();
    task2.await.unwrap();
    call(
        &c,
        &base,
        Method::DELETE,
        "/mx/v1/user/delete",
        Some(rt),
        json!({"email":"reader-0@inbox.test","password":password}),
        StatusCode::NO_CONTENT,
    )
    .await;
    assert_eq!(
        query("SELECT count(*) AS n FROM mx_workspace.notifications WHERE recipient_uid=$1")
            .bind(&reader_uid)
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .try_get::<i64, _>("n")
            .unwrap(),
        0
    );
    stop.send(()).unwrap();
    task.await.unwrap();
    reopened.close().await;
    other.close().await;
    db.close().await;
    owner.close().await;
    println!(
        "Origin inbox: two pools, 12 competing workers, transaction rollback, durable restart, preferences, current privacy, read isolation, ordered catch-up and duplicate prevention verified. DB retained: {name}."
    );
}
