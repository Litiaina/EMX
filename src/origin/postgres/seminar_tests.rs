use super::{
    tests::{config, fixture_root, fresh},
    workspace_tests::api,
    *,
};
use crate::middleware::auth::Claims;
use serde_json::json;
use uuid::Uuid;

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore = "requires disposable PostgreSQL, a private LiveKit fixture and the Node RTC test SDK"]
async fn real_postgres_seminar_admission_media_and_revocation() {
    assert_eq!(
        std::env::var("MX_ORIGIN_SEMINAR_TEST_CONFIRM").as_deref(),
        Ok("isolated-loopback-media")
    );
    let root = fixture_root();
    let (owner, name) = fresh(&root, "seminar").await;
    owner.migrate_empty().await.unwrap();
    let role = format!("origin_seminar_{}", Uuid::new_v4().simple());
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
    let other = Database::connect(&cfg).await.unwrap();
    db.verify_schema().await.unwrap();
    other.verify_schema().await.unwrap();
    let (a, shutdown_a, server_a) = api(db.clone()).await;
    let (b, shutdown_b, server_b) = api(other.clone()).await;
    let workers = [db.clone(), other.clone()]
        .map(|db| tokio::spawn(crate::origin::workspace::live::publication_worker(db)));

    let signing =
        jsonwebtoken::EncodingKey::from_secret(std::env::var("JWT_SECRET").unwrap().as_bytes());
    let password_hash =
        crate::util::password::hash_password("Disposable seminar test password").unwrap();
    let mut identities = Vec::new();
    let mut tx = db.pool.begin().await.unwrap();
    for n in 0..=crate::origin::seminar::PARTICIPANT_LIMIT {
        let uid = Uuid::new_v4().to_string();
        let email = format!("seminar-{n}@example.test");
        query("INSERT INTO mx_workspace.users(uid,email,password_hash,name,created_at,access_level) VALUES($1,$2,$3,$2,0,2)")
            .bind(&uid).bind(&email).bind(&password_hash).execute(&mut *tx).await.unwrap();
        let claims = Claims {
            uid: uid.clone(),
            email,
            access_level: 2,
            auth_version: 1,
            token_kind: "access".into(),
            exp: (chrono::Utc::now().timestamp() + 3600) as usize,
        };
        let token =
            jsonwebtoken::encode(&jsonwebtoken::Header::default(), &claims, &signing).unwrap();
        identities.push(json!({"uid":uid,"token":token}));
    }
    tx.commit().await.unwrap();

    let output = tokio::time::timeout(
        std::time::Duration::from_secs(210),
        tokio::process::Command::new(std::env::var("MX_ORIGIN_NODE").unwrap())
            .arg(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("deploy/test_origin_seminar.mjs"),
            )
            .env(
                "MX_ORIGIN_SEMINAR_FIXTURE",
                json!({"a":a,"b":b,"users":identities}).to_string(),
            )
            .kill_on_drop(true)
            .output(),
    )
    .await;
    for worker in workers {
        worker.abort();
        let _ = worker.await;
    }
    let _ = shutdown_a.send(());
    let _ = shutdown_b.send(());
    let _ = tokio::join!(server_a, server_b);
    let output = output.expect("seminar test exceeded its deadline").unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    eprintln!(
        "{}\nRetained disposable database {name}",
        String::from_utf8_lossy(&output.stdout)
    );
}
