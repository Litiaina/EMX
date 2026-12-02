//! Real PostgreSQL + two real native owners; no named-object fallback.
use super::{
    tests::{config, fixture_root, fresh},
    workspace_tests::{api, call, login},
    *,
};
use crate::{
    middleware::auth::Claims,
    origin::{
        postgres::assets::{AssetUpload, Kind},
        storage,
    },
};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use sha2::Digest;
use sqlx_core::row::Row;
use uuid::Uuid;

async fn object_for_operation(db: &Database, operation: Uuid) -> Object {
    let uid: Uuid = query("SELECT uid FROM mx_origin.objects WHERE operation_uid=$1")
        .bind(operation)
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap();
    db.get_object(uid).await.unwrap()
}

async fn upload(
    c: &Client,
    base: &str,
    path: &str,
    token: &str,
    op: Uuid,
    name: &str,
    mime: &str,
    bytes: &[u8],
    expected: StatusCode,
) -> Value {
    let mut body=format!("--asset-boundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: {mime}\r\n\r\n").into_bytes();
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n--asset-boundary--\r\n");
    let r = c
        .post(format!("{base}{path}"))
        .bearer_auth(token)
        .header("idempotency-key", op.to_string())
        .header(
            "content-type",
            "multipart/form-data; boundary=asset-boundary",
        )
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(
        r.status(),
        expected,
        "asset upload status (payload withheld)"
    );
    r.json().await.unwrap()
}
async fn bytes(
    c: &Client,
    base: &str,
    path: &str,
    token: Option<&str>,
    expected: StatusCode,
) -> Vec<u8> {
    let mut r = c.get(format!("{base}{path}"));
    if let Some(t) = token {
        r = r.bearer_auth(t);
    }
    let r = r.send().await.unwrap();
    assert_eq!(r.status(), expected);
    r.bytes().await.unwrap().to_vec()
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated PostgreSQL, two native owners and HTTP identities"]
async fn real_postgres_native_assets_revisions_privacy_recovery_and_retention() {
    assert_eq!(
        std::env::var("MX_ORIGIN_PG_N1_TEST_CONFIRM").unwrap(),
        "two-disposable-native-owners"
    );
    let root = fixture_root();
    let (owner, name) = fresh(&root, "assets").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_assets_{}", Uuid::new_v4().simple());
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
    super::file_tests::nodes(&db).await;
    let (a, stop_a, task_a) = api(db.clone()).await;
    let (b, stop_b, task_b) = api(other.clone()).await;
    let c = Client::new();
    let password = "Origin native asset test password 2026";
    call(
        &c,
        &a,
        Method::POST,
        "/mx/v1/auth/create",
        Some(&std::env::var("AUTH_KEYS").unwrap()),
        json!({"email":"admin@assets.test","name":"Admin","password":password}),
        StatusCode::CREATED,
    )
    .await;
    let auth = login(
        &c,
        &a,
        "admin@assets.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let token = auth["access_token"].as_str().unwrap();
    let account = db
        .account("email", "admin@assets.test")
        .await
        .unwrap()
        .unwrap();
    let claims = Claims {
        uid: account.uid.clone(),
        email: account.email.clone(),
        access_level: account.access_level,
        auth_version: account.auth_version,
        token_kind: "access".into(),
        exp: (chrono::Utc::now().timestamp() + 3600) as usize,
    };
    let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([24, 120, 70, 255]));
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
    let png = encoded.into_inner();
    bytes(
        &c,
        &a,
        "/mx/v1/deployment/logo",
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    let photo = "/mx/v1/account/profile-photo";
    let photo_path = format!("{photo}/{}", claims.uid);
    let op = Uuid::new_v4();
    let uploaded = upload(
        &c,
        &a,
        photo,
        token,
        op,
        "avatar.png",
        "image/png",
        &png,
        StatusCode::OK,
    )
    .await;
    assert_eq!(uploaded["exists"], true);
    assert_eq!(
        bytes(&c, &b, &photo_path, Some(token), StatusCode::OK).await,
        png
    );
    bytes(&c, &b, &photo_path, None, StatusCode::UNAUTHORIZED).await;
    let repeated = upload(
        &c,
        &b,
        photo,
        token,
        op,
        "avatar.png",
        "image/png",
        &png,
        StatusCode::OK,
    )
    .await;
    assert_eq!(uploaded, repeated);
    let counts=query("SELECT (SELECT count(*) FROM mx_origin.objects WHERE operation_uid=$1) objects,(SELECT count(*) FROM mx_workspace.events WHERE kind='profile.updated') events").bind(op).fetch_one(&db.pool).await.unwrap();
    assert_eq!(counts.try_get::<i64, _>("objects").unwrap(), 1);
    assert_eq!(counts.try_get::<i64, _>("events").unwrap(), 1);
    let session = call(
        &c,
        &b,
        Method::GET,
        "/mx/v1/auth/session",
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert!(
        session.to_string().contains(
            uploaded["updated_at"]
                .as_i64()
                .unwrap()
                .to_string()
                .as_str()
        )
    );
    upload(
        &c,
        &b,
        photo,
        token,
        op,
        "other.png",
        "image/png",
        &png,
        StatusCode::CONFLICT,
    )
    .await;
    let invalid = Uuid::new_v4();
    upload(
        &c,
        &a,
        photo,
        token,
        invalid,
        "fake.png",
        "image/png",
        b"not an image",
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
    )
    .await;
    assert!(
        query("SELECT uid FROM mx_origin.objects WHERE operation_uid=$1")
            .bind(invalid)
            .fetch_optional(&db.pool)
            .await
            .unwrap()
            .is_none()
    );
    let too_large = vec![0; 5 * 1024 * 1024 + 1];
    upload(
        &c,
        &a,
        photo,
        token,
        Uuid::new_v4(),
        "large.png",
        "image/png",
        &too_large,
        StatusCode::PAYLOAD_TOO_LARGE,
    )
    .await;
    let logo = upload(
        &c,
        &a,
        "/mx/v1/admin/deployment-logo",
        token,
        Uuid::new_v4(),
        "logo.png",
        "image/png",
        &png,
        StatusCode::OK,
    )
    .await;
    assert!(
        logo["logo_url"]
            .as_str()
            .unwrap()
            .starts_with("/mx/v1/deployment/logo?v=")
    );
    assert_eq!(
        bytes(&c, &b, "/mx/v1/deployment/logo", None, StatusCode::OK).await,
        png
    );
    let worker = Uuid::new_v4().to_string();
    query("INSERT INTO mx_workspace.users(uid,email,password_hash,name,access_level,created_at) SELECT $1,'staff@assets.test',password_hash,'Staff',2,0 FROM mx_workspace.users WHERE uid=$2").bind(&worker).bind(&claims.uid).execute(&db.pool).await.unwrap();
    let staff = login(
        &c,
        &a,
        "staff@assets.test",
        password,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let staff_token = staff["access_token"].as_str().unwrap();
    upload(
        &c,
        &a,
        "/mx/v1/admin/deployment-logo",
        staff_token,
        Uuid::new_v4(),
        "logo.png",
        "image/png",
        &png,
        StatusCode::FORBIDDEN,
    )
    .await;
    // Profile images are authenticated public account identity, unlike a
    // personalized notification sound, which is always scoped to its owner.
    assert_eq!(
        bytes(&c, &b, &photo_path, Some(staff_token), StatusCode::OK).await,
        png
    );
    let sound = "/mx/v1/account/notification-sound";
    let audio=b"RIFF\x24\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\0\0\0\0";
    upload(
        &c,
        &a,
        sound,
        token,
        Uuid::new_v4(),
        "notify.wav",
        "audio/wav",
        audio,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        bytes(&c, &b, sound, Some(token), StatusCode::OK).await,
        audio
    );
    bytes(&c, &b, sound, Some(staff_token), StatusCode::NOT_FOUND).await;
    let info = call(
        &c,
        &b,
        Method::GET,
        &format!("{sound}/info"),
        Some(staff_token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(info, json!({"exists":false}));
    // Inject a business commit failure after native finalization. The original
    // native object and staging owner survive for an exact retry on instance B.
    query("CREATE FUNCTION mx_workspace.test_asset_failure() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.kind='preferences.updated' THEN RAISE EXCEPTION 'injected asset event failure'; END IF; RETURN NEW; END $$").execute(&owner.pool).await.unwrap();
    query("CREATE TRIGGER test_asset_failure BEFORE INSERT ON mx_workspace.events FOR EACH ROW EXECUTE FUNCTION mx_workspace.test_asset_failure()").execute(&owner.pool).await.unwrap();
    let retry = Uuid::new_v4();
    upload(
        &c,
        &a,
        sound,
        token,
        retry,
        "retry.wav",
        "audio/wav",
        audio,
        StatusCode::INTERNAL_SERVER_ERROR,
    )
    .await;
    let staged = object_for_operation(&db, retry).await;
    assert_eq!(staged.state, "ready");
    query("DROP TRIGGER test_asset_failure ON mx_workspace.events")
        .execute(&owner.pool)
        .await
        .unwrap();
    upload(
        &c,
        &b,
        sound,
        token,
        retry,
        "retry.wav",
        "audio/wav",
        audio,
        StatusCode::OK,
    )
    .await;
    assert_eq!(object_for_operation(&db, retry).await.uid, staged.uid);
    // Admit a transfer, then delete the current selection. Even if a new image
    // is published later, the older in-flight intent cannot pass the old epoch.
    let stale = AssetUpload {
        operation: Uuid::new_v4(),
        kind: Kind::Photo,
        name: "late.png".into(),
        mime: "image/png".into(),
        size: png.len() as i64,
        sha256: storage::hex(&sha2::Sha256::digest(&png)),
    };
    db.begin_asset(&claims, &stale).await.unwrap();
    let (meta, current, pin, _) = db
        .pin_asset(Some(&claims), Kind::Photo, &claims.uid)
        .await
        .unwrap();
    assert_eq!(meta["exists"], true);
    call(
        &c,
        &a,
        Method::DELETE,
        photo,
        Some(token),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    bytes(&c, &b, &photo_path, Some(token), StatusCode::NOT_FOUND).await;
    let current_obj = db.get_object(current).await.unwrap();
    assert!(
        db.retire(current, current_obj.revision).await.is_err(),
        "reader pin must block retirement after removal"
    );
    db.unpin(pin).await.unwrap();
    upload(
        &c,
        &b,
        photo,
        token,
        Uuid::new_v4(),
        "new.png",
        "image/png",
        &png,
        StatusCode::OK,
    )
    .await;
    let forged_object = object_for_operation(&db, op).await;
    assert!(matches!(
        db.publish_asset(&claims, &stale, forged_object.uid).await,
        Err(Error::Conflict(_))
    ));
    assert!(
        matches!(
            db.publish_asset(
                &claims,
                &AssetUpload {
                    operation: op,
                    kind: Kind::Photo,
                    name: "avatar.png".into(),
                    mime: "image/png".into(),
                    size: png.len() as i64,
                    sha256: storage::hex(&sha2::Sha256::digest(&png))
                },
                forged_object.uid
            )
            .await,
            Err(Error::Conflict(_))
        ),
        "old exact retry cannot resurrect a replaced image"
    );
    let retired: i64 =
        query("SELECT count(*) FROM mx_origin.retirement_candidates WHERE object_uid=$1")
            .bind(current)
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .try_get(0)
            .unwrap();
    assert_eq!(retired, 1);
    assert_eq!(
        bytes(&c, &b, &photo_path, Some(token), StatusCode::OK).await,
        png
    );
    // Deletion of an account releases only its current asset references, not
    // another account's files. The candidates remain durable for fenced GC.
    upload(
        &c,
        &b,
        photo,
        staff_token,
        Uuid::new_v4(),
        "staff.png",
        "image/png",
        &png,
        StatusCode::OK,
    )
    .await;
    let staff_object:Uuid=query("SELECT object_uid FROM mx_workspace.asset_slots WHERE kind='profile_photo' AND owner_uid=$1").bind(&worker).fetch_one(&db.pool).await.unwrap().try_get(0).unwrap();
    db.admin_change_account(&claims, &worker, "uid", &worker, None)
        .await
        .unwrap();
    let refs: i64 = query("SELECT count(*) FROM mx_origin.object_references WHERE object_uid=$1")
        .bind(staff_object)
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap();
    assert_eq!(refs, 0);
    let candidates: i64 =
        query("SELECT count(*) FROM mx_origin.retirement_candidates WHERE object_uid=$1")
            .bind(staff_object)
            .fetch_one(&db.pool)
            .await
            .unwrap()
            .try_get(0)
            .unwrap();
    assert_eq!(candidates, 1);
    let object = db.get_object(staff_object).await.unwrap();
    let node_row = query("SELECT revision FROM mx_origin.storage_nodes WHERE uid=$1")
        .bind(object.node_uid)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let node_revision: i64 = node_row.try_get("revision").unwrap();
    let budget_before:i64=query("SELECT committed_bytes FROM mx_origin.storage_pools WHERE node_uid=$1 AND pool_id=$2 AND generation=$3").bind(object.node_uid).bind(&object.pool_id).bind(object.generation).fetch_one(&db.pool).await.unwrap().try_get(0).unwrap();
    db.set_node_state(object.node_uid, node_revision, "offline")
        .await
        .unwrap();
    let before_purge: String = query("SELECT clock_timestamp()::text")
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap();
    crate::origin::reclamation::batch(&db).await.unwrap();
    assert_eq!(db.get_object(staff_object).await.unwrap().state, "retiring");
    let budget_after:i64=query("SELECT committed_bytes FROM mx_origin.storage_pools WHERE node_uid=$1 AND pool_id=$2 AND generation=$3").bind(object.node_uid).bind(&object.pool_id).bind(object.generation).fetch_one(&db.pool).await.unwrap().try_get(0).unwrap();
    assert_eq!(
        budget_before, budget_after,
        "an unavailable owner is not a delete acknowledgement"
    );
    // Check the scheduled backoff, even if filesystem work consumes the delay.
    let delayed: bool = query(
        "SELECT attempts > 0 AND lease_owner IS NULL
            AND next_attempt_at >= $2::text::timestamptz + interval '5 seconds'
         FROM mx_origin.purge_jobs WHERE object_uid=$1",
    )
    .bind(staff_object)
    .bind(before_purge)
    .fetch_one(&db.pool)
    .await
    .unwrap()
    .try_get(0)
    .unwrap();
    assert!(delayed);
    db.set_node_state(object.node_uid, node_revision + 1, "active")
        .await
        .unwrap();
    query("UPDATE mx_origin.purge_jobs SET next_attempt_at=clock_timestamp() WHERE object_uid=$1")
        .bind(staff_object)
        .execute(&owner.pool)
        .await
        .unwrap();
    for _ in 0..4 {
        crate::origin::reclamation::batch(&db).await.unwrap();
    }
    assert_eq!(db.get_object(staff_object).await.unwrap().state, "purged");
    let route = db.route(staff_object).await.unwrap();
    let native = storage::client(&route).await.unwrap();
    let mut native = native.connect().await.unwrap();
    // Delete acknowledgement is idempotent for this exact original identity;
    // generic HTTP/native NotFound is never counted as successful cleanup.
    native.purge(object.link_key.unwrap()).await.unwrap();
    assert!(
        query("SELECT object_uid FROM mx_origin.purge_jobs WHERE object_uid=$1")
            .bind(staff_object)
            .fetch_optional(&db.pool)
            .await
            .unwrap()
            .is_none()
    );
    bytes(
        &c,
        &b,
        &photo_path,
        Some(staff_token),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    assert_eq!(
        bytes(&c, &b, &photo_path, Some(token), StatusCode::OK).await,
        png
    );
    let pins: i64 = query("SELECT count(*) FROM mx_origin.retention_pins")
        .fetch_one(&db.pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap();
    assert_eq!(pins, 0);
    stop_a.send(()).unwrap();
    stop_b.send(()).unwrap();
    task_a.await.unwrap();
    task_b.await.unwrap();
    db.close().await;
    other.close().await;
    owner.close().await;
    println!(
        "Origin native assets: two HTTP routers/DML pools, real native owners, public logo/authenticated photo/private sound, bounded decode, exact replay, failed publication recovery, revision tombstones, current refs/reader pins and account-deletion release verified. DB retained: {name}."
    );
}
