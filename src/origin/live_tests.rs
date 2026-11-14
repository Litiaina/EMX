//! Opt-in real N1 test. Requires an independently enrolled disposable fragment.
use super::{catalog, link};
use n1_native_client::Command;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc};

#[tokio::test]
#[ignore = "requires an explicitly isolated N1 LINK fixture; never production"]
async fn isolated_native_roundtrip_reconnect_references_and_purge() {
    assert_eq!(
        std::env::var("MX_ORIGIN_N1_TEST_CONFIRM").unwrap(),
        "isolated-disposable-fragment"
    );
    let root = PathBuf::from(std::env::var("MX_ORIGIN_N1_TEST_ROOT").unwrap())
        .canonicalize()
        .unwrap();
    assert!(
        root.starts_with("/mnt/HDD1TB001/mx-origin-tests/")
            || root.starts_with("/mnt/HDD1TB002/mx-origin-tests/")
    );
    let credentials: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("n1.credentials.json")).unwrap()).unwrap();
    let secret = credentials["secret"].as_str().unwrap().to_owned();
    let url = std::env::var("MX_ORIGIN_N1_TEST_URL").unwrap();
    let fragment = std::env::var("MX_ORIGIN_N1_TEST_FRAGMENT").unwrap();
    let ca = root.join("ca.pem");
    let client = Arc::new(
        link::Client::new(url.clone(), fragment.clone(), secret.clone(), Some(&ca), 8).unwrap(),
    );
    let inspection = client.inspect().await.unwrap();
    // The fixture CA is not a public root. Positive inspection above proves
    // reachability; rejection here must be a certificate error, not a timeout.
    let untrusted = n1_native_client::N1NativeClient::connect(&url)
        .await
        .err()
        .expect("the private fixture certificate must not be publicly trusted");
    assert!(
        untrusted.to_string().contains("UnknownIssuer"),
        "{untrusted}"
    );
    let wrong_name = url.replace("127.0.0.1", "localhost");
    assert_ne!(wrong_name, url, "fixture must use the IP-only certificate");
    let mismatched = n1_native_client::N1NativeClient::connect_with_tls(
        &wrong_name,
        Some(link::tls_with_ca(&ca).unwrap()),
    )
    .await
    .err()
    .expect("DNS localhost must not match the fixture's IP-only SAN");
    assert!(
        mismatched
            .to_string()
            .contains("certificate not valid for name"),
        "{mismatched}"
    );
    let pools: Vec<link::Pool> = serde_json::from_value(inspection["pools"].clone()).unwrap();
    let pool = pools.into_iter().rev().find(|p| !p.sealed).unwrap();
    let db_path = root.join(format!("origin-native-{}.db", uuid::Uuid::new_v4()));
    let db = Connection::open(&db_path).unwrap();
    db.execute_batch("PRAGMA foreign_keys=ON;PRAGMA journal_mode=WAL;PRAGMA synchronous=FULL;")
        .unwrap();
    catalog::initialize(&db).unwrap();
    let mut verified = 0;
    for size in [0usize, 7, 65_539, 2_097_159] {
        let bytes: Vec<u8> = (0..size)
            .map(|i| ((i.wrapping_mul(31) + 7) % 251) as u8)
            .collect();
        let id = uuid::Uuid::new_v4().to_string();
        let reservation = catalog::reserve(
            &db,
            &id,
            &format!("origin-test/{id}"),
            size as u64,
            "application/octet-stream",
        )
        .unwrap();
        let mut connection = client.connect().await.unwrap();
        let upload = connection.begin(&pool, size as u64, 65536).await.unwrap();
        let allocated = catalog::allocate(
            &db,
            &reservation.uid,
            reservation.revision,
            &upload.object_key,
            upload.part_bytes,
        )
        .unwrap();
        for index in 0..upload.parts {
            let start = (index * upload.part_bytes) as usize;
            let end = (start + upload.part_bytes as usize).min(size);
            let part = &bytes[start..end];
            connection
                .write(&upload, index, &mut std::io::Cursor::new(part))
                .await
                .unwrap();
            let digest = Sha256::digest(part)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            catalog::acknowledge(&db, &allocated.uid, index, &digest).unwrap();
            if index == 0 {
                drop(connection);
                connection = client.connect().await.unwrap();
                connection
                    .write(&upload, index, &mut std::io::Cursor::new(part))
                    .await
                    .unwrap();
                catalog::acknowledge(&db, &allocated.uid, index, &digest).unwrap();
                let mut changed = part.to_vec();
                changed[0] ^= 1;
                assert!(matches!(
                    connection
                        .write(&upload, index, &mut std::io::Cursor::new(changed))
                        .await,
                    Err(link::Error::Upstream(409))
                ));
            }
        }
        connection.finalize(&upload).await.unwrap();
        // Reconcile a hypothetically lost reply against exactly the same identity.
        drop(connection);
        connection = client.connect().await.unwrap();
        connection.finalize(&upload).await.unwrap();
        let ready = catalog::publish(
            &db,
            &allocated.uid,
            allocated.revision,
            &upload.object_key,
            size as u64,
        )
        .unwrap();
        catalog::reference(&db, &ready.uid, "drive-version", &id).unwrap();
        catalog::reference(&db, &ready.uid, "record-history", &id).unwrap();
        assert!(catalog::retire(&db, &ready.uid, ready.revision).is_err());
        let mut output = Vec::new();
        assert_eq!(
            connection
                .download(upload.object_key.clone(), 0, None, &mut output)
                .await
                .unwrap(),
            size as u64
        );
        assert_eq!(Sha256::digest(&output), Sha256::digest(&bytes));
        if size > 3 {
            let length = (size - 3).min(31);
            let mut range = Vec::new();
            connection
                .download(
                    upload.object_key.clone(),
                    3,
                    Some(length as u64),
                    &mut range,
                )
                .await
                .unwrap();
            assert_eq!(range, bytes[3..3 + length]);
        }
        db.execute(
            "DELETE FROM mx_origin_references WHERE object_uid=?1 AND owner_kind='drive-version'",
            [&ready.uid],
        )
        .unwrap();
        assert!(catalog::retire(&db, &ready.uid, ready.revision).is_err());
        db.execute(
            "DELETE FROM mx_origin_references WHERE object_uid=?1 AND owner_kind='record-history'",
            [&ready.uid],
        )
        .unwrap();
        catalog::retire(&db, &ready.uid, ready.revision).unwrap();
        connection.purge(upload.object_key.clone()).await.unwrap();
        // A lost purge reply keeps the durable job; repeat only the same key.
        connection.purge(upload.object_key.clone()).await.unwrap();
        catalog::acknowledge_purge(&db, &ready.uid, &upload.object_key).unwrap();
        assert!(matches!(
            connection
                .control(Command::ObjectStat {
                    object_key: upload.object_key.clone()
                })
                .await,
            Err(link::Error::Upstream(404))
        ));
        assert_eq!(catalog::get(&db, &ready.uid).unwrap().state, "purged");
        verified += 1;
    }
    let mut tasks = Vec::new();
    for _ in 0..100 {
        let client = client.clone();
        tasks.push(tokio::spawn(async move {
            client.inspect().await.unwrap();
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM mx_origin_purge_jobs", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    println!(
        "Origin native fixture: {verified} complete payload/range/retry/purge cases and 100 bounded concurrent read-only probes; not a 100-user workspace qualification"
    );
}
