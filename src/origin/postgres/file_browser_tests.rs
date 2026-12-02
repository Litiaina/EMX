//! Current source privacy + actual native downloads/ZIP, through two DML-only
//! HTTP routers. This is feature correctness, not a capacity qualification.
use super::{
    file_tests::{nodes, upload},
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
    *,
};
use crate::middleware::auth::Claims;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use sqlx_core::row::Row;
use std::io::Read;
use uuid::Uuid;
async fn all(c: &Client, base: &str, token: &str, history: bool) -> Vec<Value> {
    let mut files = Vec::new();
    let mut cursor = String::new();
    for _ in 0..100 {
        let url = format!("/mx/v1/files?q=fixture&limit=2&history={history}&cursor={cursor}");
        let result = call(
            c,
            base,
            Method::GET,
            &url,
            Some(token),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        files.extend(
            result["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v["file"].clone()),
        );
        if let Some(next) = result["next_cursor"].as_str() {
            cursor = next.into();
        } else {
            return files;
        }
    }
    panic!("file pagination did not terminate");
}
async fn settings(c: &Client, base: &str, admin: &str) -> Value {
    call(
        c,
        base,
        Method::GET,
        "/mx/v1/files/policy",
        Some(admin),
        Value::Null,
        StatusCode::OK,
    )
    .await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated PostgreSQL, native N1 fixtures and HTTP identities"]
async fn real_postgres_file_browser_isolation_export_tickets_and_source_revocation() {
    let root = fixture_root();
    let (owner, name) = fresh(&root, "browser").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_browser_{}", Uuid::new_v4().simple());
    query(&format!(
        "CREATE ROLE {role} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS"
    ))
    .execute(&owner.pool)
    .await
    .unwrap();
    setup::grant_runtime(&owner, &role).await.unwrap();
    let cfg = || {
        let mut c = config(&root, &name);
        c.url = c.url.replace("user=origin_test", &format!("user={role}"));
        c
    };
    let db = Database::connect(&cfg()).await.unwrap();
    db.verify_schema().await.unwrap();
    let other = Database::connect(&cfg()).await.unwrap();
    other.verify_schema().await.unwrap();
    nodes(&db).await;
    let (a, sa, ta) = api(db.clone()).await;
    let (b, sb, tb) = api(other.clone()).await;
    let c = Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .unwrap();
    let password = "Origin browser fixture password 2026";
    call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&std::env::var("AUTH_KEYS").unwrap()),
        json!({"email":"root@browser.test","name":"Root","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let auth = login(
        &c,
        &a,
        "root@browser.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let admin = auth["access_token"].as_str().unwrap();
    let root_uid = auth["uid"].as_str().unwrap();
    let mut people = Vec::new();
    for label in ["alice", "bob", "carol"] {
        let uid = Uuid::new_v4().to_string();
        let email = format!("{label}@browser.test");
        query("INSERT INTO mx_workspace.users(uid,email,name,password_hash,access_level,created_at) SELECT $1,$2,$3,password_hash,2,0 FROM mx_workspace.users WHERE uid=$4").bind(&uid).bind(&email).bind(label).bind(root_uid).execute(&owner.pool).await.unwrap();
        let claims = Claims {
            uid,
            email,
            access_level: 2,
            auth_version: 1,
            token_kind: "access".into(),
            exp: (chrono::Utc::now().timestamp() + 3600) as usize,
        };
        let token = jsonwebtoken::encode(
            &jsonwebtoken::Header::default(),
            &claims,
            &jsonwebtoken::EncodingKey::from_secret(
                std::env::var("JWT_SECRET").unwrap().as_bytes(),
            ),
        )
        .unwrap();
        people.push((claims, token));
    }
    let (alice, at) = &people[0];
    let (bob, bt) = &people[1];
    let (_, ct) = &people[2];
    call(
        &c,
        &a,
        Method::GET,
        "/mx/v1/files",
        Some(at),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &c,
        &a,
        Method::GET,
        "/mx/v1/files/policy",
        Some(at),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    let mut policy = settings(&c, &a, admin).await["policy"].clone();
    policy["enabled"] = json!(true);
    policy["browse_levels"] = json!([2]);
    policy["export_levels"] = json!([2]);
    call(
        &c,
        &a,
        Method::PUT,
        "/mx/v1/files/policy",
        Some(admin),
        policy.clone(),
        StatusCode::OK,
    )
    .await;
    call(
        &c,
        &b,
        Method::PUT,
        "/mx/v1/files/policy",
        Some(admin),
        policy.clone(),
        StatusCode::CONFLICT,
    )
    .await;
    let admin_revision = settings(&c, &a, admin).await["policy"]["revision"]
        .as_i64()
        .unwrap();
    call(&c,&a,Method::PUT,&format!("/mx/v1/files/grants/{root_uid}"),Some(admin),json!({"revision":admin_revision,"grant":{"can_browse":false,"can_export":false,"scope":"own"}}),StatusCode::BAD_REQUEST).await;
    assert_eq!(
        settings(&c, &a, admin).await["policy"]["revision"],
        admin_revision,
        "rejected override rolls back the policy revision"
    );
    let module = call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/admin/modules",
        Some(admin),
        json!({"name":"File browser fixture"}),
        StatusCode::CREATED,
    )
    .await["module"]["uid"]
        .as_str()
        .unwrap()
        .to_owned();
    let field=call(&c,&a,Method::POST,&format!("/mx/v1/admin/modules/{module}/fields"),Some(admin),json!({"key":"documents","label":"Public documents ÑANDÚ","field_type":"attachments","config":{"multiple":true}}),StatusCode::CREATED).await["uid"].as_str().unwrap().to_owned();
    let restricted=call(&c,&a,Method::POST,&format!("/mx/v1/admin/modules/{module}/fields"),Some(admin),json!({"key":"private_docs","label":"Hidden fixture folder","field_type":"attachments","config":{"multiple":true,"access_scope":"creator"}}),StatusCode::CREATED).await["uid"].as_str().unwrap().to_owned();
    for (claims, _) in &people {
        query("INSERT INTO mx_workspace.module_account_permissions(module_uid,user_uid,can_read,can_create,can_update,can_attachments,updated_at) VALUES($1,$2,true,true,true,true,0)").bind(&module).bind(&claims.uid).execute(&owner.pool).await.unwrap();
    }
    let record = call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/modules/{module}/records"),
        Some(admin),
        json!({"values":{}}),
        StatusCode::CREATED,
    )
    .await["uid"]
        .as_str()
        .unwrap()
        .to_owned();
    query("UPDATE mx_workspace.records SET creator_uid=$2 WHERE uid=$1")
        .bind(&record)
        .bind(&alice.uid)
        .execute(&owner.pool)
        .await
        .unwrap();
    let bytes: Vec<u8> = (0..70001).map(|n| (n % 251) as u8).collect();
    let saved = upload(
        &c,
        &a,
        &format!("/mx/v1/records/{record}/attachments/fields/{field}"),
        admin,
        1,
        Uuid::new_v4(),
        "fixture-CAÑÓN-E\u{301}-100%_ok.bin",
        &bytes,
        StatusCode::CREATED,
    )
    .await;
    let attachment = saved["attachments"][0]["uid"].as_str().unwrap();
    let id = format!("record:{attachment}");
    let private = upload(
        &c,
        &a,
        &format!("/mx/v1/records/{record}/attachments/fields/{restricted}"),
        admin,
        2,
        Uuid::new_v4(),
        "fixture-private.bin",
        &bytes,
        StatusCode::CREATED,
    )
    .await;
    let private_id = format!(
        "record:{}",
        private["attachments"][0]["uid"].as_str().unwrap()
    );
    let object: Uuid = query("SELECT object_uid FROM mx_workspace.record_files WHERE uid=$1")
        .bind(attachment)
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap();
    // Drive versions and workspace assets deliberately share immutable bytes. No
    // duplicate native allocation, raw key listing or owner inference is needed.
    let drive = Uuid::new_v4().to_string();
    let v1 = Uuid::new_v4().to_string();
    let v2 = Uuid::new_v4().to_string();
    let folder = Uuid::new_v4().to_string();
    let mut tx = owner.pool.begin().await.unwrap();
    query("INSERT INTO mx_workspace.drive_items(uid,owner_uid,parent_uid,name,kind,created_at,updated_at) VALUES($1,$2,NULL,'Shared fixture','folder',0,0),($3,$2,$1,'fixture-drive.bin','file',1,1)").bind(&folder).bind(&bob.uid).bind(&drive).execute(&mut *tx).await.unwrap();
    for v in [&v1, &v2] {
        query("INSERT INTO mx_workspace.drive_versions VALUES($1,$2,$3,'fixture-drive.bin','application/octet-stream',$4,'',$5,1)").bind(v).bind(&drive).bind(object).bind(bytes.len() as i64).bind(&bob.uid).execute(&mut *tx).await.unwrap();
    }
    query("UPDATE mx_workspace.drive_items SET current_version_uid=$2 WHERE uid=$1")
        .bind(&drive)
        .bind(&v2)
        .execute(&mut *tx)
        .await
        .unwrap();
    query("INSERT INTO mx_workspace.drive_grants VALUES($1,$2,'viewer')")
        .bind(&folder)
        .bind(&alice.uid)
        .execute(&mut *tx)
        .await
        .unwrap();
    for person in [alice, bob] {
        query("INSERT INTO mx_workspace.asset_slots(kind,owner_uid,account_uid,object_uid,file_name,mime_type,total_bytes,updated_at) VALUES('notification_sound',$1,$1,$2,'fixture-sound.wav','audio/wav',$3,0)").bind(&person.uid).bind(object).bind(bytes.len() as i64).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    let channel = call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/collaboration/channels",
        Some(at),
        json!({"name":"Fixture conversation","kind":"group","member_uids":[bob.uid]}),
        StatusCode::CREATED,
    )
    .await["uid"]
        .as_str()
        .unwrap()
        .to_owned();
    let message = call(
        &c,
        &a,
        Method::POST,
        &format!("/mx/v1/collaboration/channels/{channel}/messages"),
        Some(bt),
        json!({"body":"file fixture"}),
        StatusCode::CREATED,
    )
    .await["uid"]
        .as_str()
        .unwrap()
        .to_owned();
    let chatfile = Uuid::new_v4().to_string();
    query("INSERT INTO mx_workspace.message_files(uid,message_uid,file_name,mime_type,total_bytes,object_uid,created_at,activity_sequence) VALUES($1,$2,'fixture-chat.bin','application/octet-stream',$3,$4,0,1)").bind(&chatfile).bind(&message).bind(bytes.len() as i64).bind(object).execute(&owner.pool).await.unwrap();
    // Opening a specific authorized file does not require discovery permissions.
    // Resolving the link reveals only metadata and preserves the selected version.
    for (reference, expected_source, file_uid) in [
        (id.clone(), "records", attachment),
        (format!("drive:{v1}"), "drive", &v1),
        (format!("message:{chatfile}"), "collaboration", &chatfile),
    ] {
        let path = format!("/mx/v1/files/link/{reference}");
        let linked = call(
            &c,
            &b,
            Method::GET,
            &path,
            Some(at),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert_eq!(linked["uid"], reference);
        assert_eq!(linked["source"], expected_source);
        assert_eq!(linked["file_uid"], file_uid);
        assert_eq!(linked["size"], bytes.len());
        for field in ["object_uid", "object_key", "folder", "url", "token"] {
            assert!(linked.get(field).is_none());
        }
        call(
            &c,
            &b,
            Method::GET,
            &path,
            None,
            Value::Null,
            StatusCode::UNAUTHORIZED,
        )
        .await;
        if expected_source != "records" {
            call(
                &c,
                &b,
                Method::GET,
                &path,
                Some(ct),
                Value::Null,
                StatusCode::NOT_FOUND,
            )
            .await;
        }
    }
    call(
        &c,
        &b,
        Method::GET,
        &format!("/mx/v1/files/link/{private_id}"),
        Some(bt),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    let own = all(&c, &b, at, false).await;
    assert_eq!(
        own.len(),
        3,
        "own scope includes both creator attachments and personal sound"
    );
    assert!(
        own.iter()
            .all(|f| f["source"] == "records" || f["source"] == "assets")
    );
    let asset_id = own.iter().find(|file| file["source"] == "assets").unwrap()["id"]
        .as_str()
        .unwrap();
    let asset_link = format!("/mx/v1/files/link/{asset_id}");
    call(
        &c,
        &b,
        Method::GET,
        &asset_link,
        Some(at),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &c,
        &b,
        Method::GET,
        &asset_link,
        Some(bt),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    let others = all(&c, &b, ct, false).await;
    assert!(others.is_empty());
    // Per-account access can broaden discovery only to already-authorized files.
    let revision = settings(&c, &a, admin).await["policy"]["revision"]
        .as_i64()
        .unwrap();
    call(&c,&b,Method::PUT,&format!("/mx/v1/files/grants/{}",alice.uid),Some(admin),json!({"revision":revision,"grant":{"can_browse":true,"can_export":true,"scope":"accessible"}}),StatusCode::OK).await;
    let shared = all(&c, &a, at, false).await;
    assert_eq!(shared.len(), 5);
    assert_eq!(all(&c, &a, at, true).await.len(), 6);
    let bob_files = all(&c, &b, bt, true).await;
    assert!(
        !bob_files
            .iter()
            .any(|f| f["id"] == id || f["id"] == private_id)
    );
    // Bob's accessible scope must still hide Alice's creator-only field/folder.
    let revision = settings(&c, &a, admin).await["policy"]["revision"]
        .as_i64()
        .unwrap();
    call(&c,&a,Method::PUT,&format!("/mx/v1/files/grants/{}",bob.uid),Some(admin),json!({"revision":revision,"grant":{"can_browse":true,"can_export":true,"scope":"accessible"}}),StatusCode::OK).await;
    let visible = all(&c, &b, bt, false).await;
    assert!(visible.iter().any(|f| f["id"] == id));
    assert!(!visible.iter().any(|f| f["id"] == private_id));
    let folders = call(
        &c,
        &a,
        Method::GET,
        "/mx/v1/files?source=records",
        Some(bt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(!folders.to_string().contains("Hidden fixture folder"));
    let paths = call(
        &c,
        &a,
        Method::GET,
        &format!(
            "/mx/v1/files?prefix=Records%2FFile%20browser%20fixture%2F{record}%2F&source=records"
        ),
        Some(bt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(!paths.to_string().contains("Hidden fixture folder"));
    assert_eq!(paths["entries"].as_array().unwrap().len(), 1);
    for (token, prefix, term, expected) in [
        (bt, "", "  caÑón-é-100%_OK  ", Some(id.as_str())),
        (bt, "Records/", "ñandú", Some(id.as_str())),
        (bt, "Records/", "100%_", Some(id.as_str())),
        (bt, "Drive/", "cañón", None),
        (bt, "Records/", "HIDDEN FIXTURE FOLDER", None),
        (ct, "", "CAÑÓN", None),
    ] {
        let result = c
            .get(format!("{b}/mx/v1/files"))
            .bearer_auth(token)
            .query(&[("prefix", prefix), ("q", term)])
            .send()
            .await
            .unwrap();
        assert_eq!(result.status(), StatusCode::OK);
        let result: Value = result.json().await.unwrap();
        let entries = result["entries"].as_array().unwrap();
        match expected {
            Some(expected) => {
                assert_eq!(entries.len(), 1, "search: {term}");
                assert_eq!(entries[0]["file"]["id"], expected);
            }
            None => assert!(
                entries.is_empty(),
                "search: {term} returned an out-of-scope result"
            ),
        }
    }
    // Office preview should use the same source authorization and native bytes
    // even though the browse projection has no legacy attachment UID.
    let office = upload(
        &c,
        &a,
        &format!("/mx/v1/records/{record}/attachments/fields/{field}"),
        admin,
        3,
        Uuid::new_v4(),
        "damaged.docx",
        b"Not an Office archive",
        StatusCode::CREATED,
    )
    .await;
    let office_id = format!(
        "record:{}",
        office["attachments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["file_name"] == "damaged.docx")
            .unwrap()["uid"]
            .as_str()
            .unwrap()
    );
    let r = c
        .get(format!("{b}/mx/v1/files/content"))
        .query(&[("id", office_id.as_str()), ("preview", "true")])
        .bearer_auth(bt)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        r.json::<Value>().await.unwrap()["response"]
            .as_str()
            .unwrap()
            .contains("Office archive is damaged")
    );

    let pdf_prefix = b"%PDF-1.4\n";
    let saved = upload(
        &c,
        &a,
        &format!("/mx/v1/records/{record}/attachments/fields/{field}"),
        admin,
        4,
        Uuid::new_v4(),
        "Report.pdf",
        pdf_prefix,
        StatusCode::CREATED,
    )
    .await;
    let pdf = saved["attachments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["file_name"] == "Report.pdf")
        .unwrap();
    let list = call(
        &c,
        &b,
        Method::GET,
        "/mx/v1/files?flat=true&kind=pdf&limit=1",
        Some(bt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let entries = list["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["file"]["file_name"], "Report.pdf");
    assert!(list["next_cursor"].is_null());
    let recent = call(
        &c,
        &b,
        Method::GET,
        "/mx/v1/files?recent=true",
        Some(bt),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let entries = recent["entries"].as_array().unwrap();
    assert!(entries.len() <= 3);
    assert!(
        entries
            .iter()
            .any(|entry| entry["file"]["file_name"] == "Report.pdf")
    );
    assert!(
        entries
            .iter()
            .all(|entry| entry["file"]["id"] != private_id)
    );
    let inaccessible = call(
        &c,
        &b,
        Method::GET,
        "/mx/v1/files?flat=true&kind=pdf",
        Some(ct),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(inaccessible["entries"], json!([]));
    let pdf_ticket = call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/files/tickets",
        Some(at),
        json!({"ids":[format!("record:{}",pdf["uid"].as_str().unwrap())]}),
        StatusCode::CREATED,
    )
    .await;
    let pdf_url = pdf_ticket["url"].as_str().unwrap();
    let inline = c
        .get(format!("{b}{pdf_url}?preview=true"))
        .header("range", "bytes=0-4")
        .send()
        .await
        .unwrap();
    assert_eq!(inline.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(inline.headers()["content-type"], "application/pdf");
    assert_eq!(inline.headers()["x-content-type-options"], "nosniff");
    assert_eq!(
        inline.headers()["content-security-policy"],
        "default-src 'none'; frame-ancestors 'self'; base-uri 'none'; form-action 'none'"
    );
    assert_eq!(inline.bytes().await.unwrap().as_ref(), b"%PDF-");
    let original = c.get(format!("{b}{pdf_url}")).send().await.unwrap();
    assert_eq!(original.status(), StatusCode::OK);
    assert_eq!(
        original.headers()["content-security-policy"],
        "sandbox; default-src 'none'"
    );
    assert_eq!(original.bytes().await.unwrap().as_ref(), pdf_prefix);

    let first = call(
        &c,
        &a,
        Method::GET,
        "/mx/v1/files?q=fixture&limit=1",
        Some(at),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let cursor = first["next_cursor"].as_str().unwrap();
    call(
        &c,
        &b,
        Method::GET,
        &format!("/mx/v1/files?q=other&limit=1&cursor={cursor}"),
        Some(at),
        Value::Null,
        StatusCode::CONFLICT,
    )
    .await;
    let link = call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/files/tickets",
        Some(at),
        json!({"ids":[id]}),
        StatusCode::CREATED,
    )
    .await;
    let media = link["url"].as_str().unwrap();
    let r = c
        .get(format!("{b}{media}"))
        .header("range", "bytes=5-17")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(r.bytes().await.unwrap().as_ref(), &bytes[5..18]);
    let zip_ticket = call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/files/tickets",
        Some(at),
        json!({"ids":[id,format!("drive:{v1}"),format!("message:{chatfile}")],"archive":true}),
        StatusCode::CREATED,
    )
    .await;
    let zip_url = zip_ticket["url"].as_str().unwrap();
    let r = c.get(format!("{b}{zip_url}")).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert!(!r.bytes().await.unwrap().is_empty());
    let archive = c.get(format!("{a}{zip_url}")).send().await.unwrap();
    assert_eq!(
        archive.status(),
        StatusCode::NOT_FOUND,
        "archive ticket is one-use"
    );
    // Prepare another archive and inspect every byte/name in the result.
    let r = c
        .post(format!("{a}/mx/v1/files/export"))
        .bearer_auth(at)
        .json(&json!({"ids":[id,format!("drive:{v1}"),format!("message:{chatfile}")]}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let zip = r.bytes().await.unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
    assert_eq!(zip.len(), 4);
    for n in 0..zip.len() {
        let mut entry = zip.by_index(n).unwrap();
        assert!(entry.enclosed_name().is_some());
        let mut payload = Vec::new();
        entry.read_to_end(&mut payload).unwrap();
        if entry.name() == "manifest.json" {
            let v: Value = serde_json::from_slice(&payload).unwrap();
            assert_eq!(v["files"].as_array().unwrap().len(), 3);
            assert!(!String::from_utf8(payload).unwrap().contains("object_key"));
        } else {
            assert_eq!(payload, bytes);
        }
    }
    // All-or-nothing authorization: not even a valid first file is exported when
    // another selected file is private. Failed plans roll back all read pins.
    let denied = c
        .post(format!("{b}/mx/v1/files/export"))
        .bearer_auth(bt)
        .json(&json!({"ids":[id,private_id]}))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::NOT_FOUND);
    let p: i64 = query("SELECT count(*) FROM mx_origin.retention_pins")
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap();
    assert_eq!(p, 0);
    // A native owner outage must return an error, not an empty/partial ZIP,
    // and it must release every selected read pin on that failure path.
    let node: Uuid = query("SELECT node_uid FROM mx_origin.objects WHERE uid=$1")
        .bind(object)
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap();
    query("UPDATE mx_origin.storage_nodes SET state='offline' WHERE uid=$1")
        .bind(node)
        .execute(&owner.pool)
        .await
        .unwrap();
    let outage = c
        .post(format!("{b}/mx/v1/files/export"))
        .bearer_auth(at)
        .json(&json!({"ids":[id]}))
        .send()
        .await
        .unwrap();
    assert_eq!(outage.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        outage.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("application/json")
    );
    assert!(
        !outage.text().await.unwrap().contains("upload identity"),
        "read failures must not claim that an upload was retained"
    );
    assert_eq!(
        query("SELECT count(*) FROM mx_origin.retention_pins")
            .fetch_one(&owner.pool)
            .await
            .unwrap()
            .try_get::<i64, _>(0)
            .unwrap(),
        0
    );
    query("UPDATE mx_origin.storage_nodes SET state='active' WHERE uid=$1")
        .bind(node)
        .execute(&owner.pool)
        .await
        .unwrap();
    // Ticket expiry and range stability are source-independent. Replacing a
    // mutable asset slot cannot silently switch bytes under its old ticket.
    let expired = call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/files/tickets",
        Some(at),
        json!({"ids":[id]}),
        StatusCode::CREATED,
    )
    .await;
    let ticket_uid =
        Uuid::parse_str(expired["url"].as_str().unwrap().rsplit('/').next().unwrap()).unwrap();
    query("UPDATE mx_workspace.file_browser_tickets SET expires_at=clock_timestamp()-interval '1 second' WHERE uid=$1").bind(ticket_uid).execute(&owner.pool).await.unwrap();
    assert_eq!(
        c.get(format!("{b}{}", expired["url"].as_str().unwrap()))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let sound = all(&c, &a, at, false)
        .await
        .into_iter()
        .find(|f| f["source"] == "assets")
        .unwrap();
    let sound_ticket = call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/files/tickets",
        Some(at),
        json!({"ids":[sound["id"]]}),
        StatusCode::CREATED,
    )
    .await;
    query("UPDATE mx_workspace.asset_slots SET revision=revision+1,updated_at=updated_at+1 WHERE kind='notification_sound' AND owner_uid=$1").bind(&alice.uid).execute(&owner.pool).await.unwrap();
    assert_eq!(
        c.get(format!("{b}{}", sound_ticket["url"].as_str().unwrap()))
            .header("range", "bytes=0-7")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    // A previously issued ticket cannot bypass a revoked inherited Drive grant.
    let t = call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/files/tickets",
        Some(at),
        json!({"ids":[format!("drive:{v2}")]}),
        StatusCode::CREATED,
    )
    .await;
    query("DELETE FROM mx_workspace.drive_grants WHERE item_uid=$1 AND user_uid=$2")
        .bind(&folder)
        .bind(&alice.uid)
        .execute(&owner.pool)
        .await
        .unwrap();
    call(
        &c,
        &b,
        Method::GET,
        &format!("/mx/v1/files/link/drive:{v1}"),
        Some(at),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    assert_eq!(
        c.get(format!("{b}{}", t["url"].as_str().unwrap()))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    // Record creator visibility also applies before searching and ticket use.
    query("UPDATE mx_workspace.modules SET config=jsonb_set(config,'{record_visibility}','\"creator\"') WHERE uid=$1").bind(&module).execute(&owner.pool).await.unwrap();
    assert!(
        !all(&c, &b, bt, false)
            .await
            .iter()
            .any(|f| f["source"] == "records")
    );
    // Per-account deny overrides a permitted role. Admin cannot use a private
    // conversation membership or another account's private sound as a shortcut.
    let admin_files = all(&c, &b, admin, false).await;
    assert!(
        !admin_files
            .iter()
            .any(|f| matches!(f["source"].as_str(), Some("collaboration" | "assets")))
    );
    let rev = settings(&c, &a, admin).await["policy"]["revision"]
        .as_i64()
        .unwrap();
    call(
        &c,
        &a,
        Method::PUT,
        &format!("/mx/v1/files/grants/{}", alice.uid),
        Some(admin),
        json!({"revision":rev,"grant":{"can_browse":false,"can_export":false,"scope":"own"}}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        c.get(format!("{b}{media}")).send().await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    call(
        &c,
        &b,
        Method::GET,
        &asset_link,
        Some(at),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &c,
        &b,
        Method::GET,
        &format!("/mx/v1/files/link/{id}"),
        Some(at),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    call(
        &c,
        &a,
        Method::GET,
        "/mx/v1/files",
        Some(at),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    query("UPDATE mx_workspace.users SET auth_version=auth_version+1 WHERE uid=$1")
        .bind(&alice.uid)
        .execute(&owner.pool)
        .await
        .unwrap();
    assert_eq!(
        c.get(format!("{b}{media}")).send().await.unwrap().status(),
        StatusCode::NOT_FOUND,
        "a revoked auth version cannot use a valid ticket"
    );
    let count: i64 = query("SELECT count(*) FROM mx_origin.objects")
        .fetch_one(&owner.pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap();
    assert_eq!(
        count, 4,
        "only the four explicit uploads create storage objects"
    );
    eprintln!(
        "Origin Files correctness passed: ordered checksummed migrations, two DML-only pools/routers, native range download and complete ZIP bytes, own/access-granted isolation, restricted-field folder secrecy, history, cursor binding, source/account revocation, expiry, asset revision binding, private conversations/sounds, one-use archive tickets, owner-outage error and pin rollback/release. Retained {name}. Not complete Origin migration, SFTP/WebDAV or load qualification."
    );
    sa.send(()).unwrap();
    sb.send(()).unwrap();
    ta.await.unwrap();
    tb.await.unwrap();
    db.close().await;
    other.close().await;
    owner.close().await;
}
