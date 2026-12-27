use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use mynote_cli::share_config_sync::sync_share_config_with_relay;
use mynote_cli::sync_client::RelayClient;
use mynote_core::ids::DeviceId;
use mynote_core::share::{
    encode_share_config_material, seal_share_config_material, ShareConfigPlaintextV1, ShareDriverKind,
    ShareLifecycleStatus, ShareProtectionMode, ShareStorageBackend, SyncedShareTargetV1,
};
use mynote_store::{
    share_manage_token_key, share_master_key_secret_key, LocalStore, NewBlockShareInput,
    ShareDriverProfileRecord, ShareListFilter, UpdateBlockShareSyncInput,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

struct TempDir(std::path::PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let mut rnd = [0u8; 6];
        getrandom::fill(&mut rnd).unwrap();
        let hex: String = rnd.iter().map(|b| format!("{b:02x}")).collect();
        let p = std::env::temp_dir().join(format!("mynote-sl-test-{tag}-{hex}"));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct MockKeysState {
    share_config_gen: Option<i64>,
    share_config_blob: Option<Vec<u8>>,
    inject_integrity_conflict_blob: Option<(i64, Vec<u8>)>,
    integrity_conflict_triggered: bool,
}

async fn mock_get_keys(State(st): State<Arc<Mutex<MockKeysState>>>) -> Json<serde_json::Value> {
    let g = st.lock().unwrap();
    let sc = match (g.share_config_gen, g.share_config_blob.as_ref()) {
        (Some(gen), Some(blob)) => serde_json::json!({ "gen": gen, "blob_b64": B64.encode(blob) }),
        _ => serde_json::Value::Null,
    };
    Json(serde_json::json!({
        "ok": true,
        "key_material": {
            "keyring": null,
            "vault_header": null,
            "clip_key": null,
            "share_config": sc,
        },
        "key_records": [],
        "shred_marks": [],
        "digest": "0".repeat(64),
    }))
}

async fn mock_post_keys(
    State(st): State<Arc<Mutex<MockKeysState>>>,
    Json(body): Json<serde_json::Value>,
) -> (axum::http::StatusCode, Json<serde_json::Value>) {
    let mut g = st.lock().unwrap();
    if let Some(sc) = body["key_material"]["share_config"].as_object() {
        let gen = sc["gen"].as_i64().unwrap();
        let blob = B64.decode(sc["blob_b64"].as_str().unwrap()).unwrap();
        if let Some((adv_gen, adv_blob)) = g.inject_integrity_conflict_blob.take() {
            g.share_config_gen = Some(adv_gen);
            g.share_config_blob = Some(adv_blob);
            g.integrity_conflict_triggered = true;
            return (
                axum::http::StatusCode::CONFLICT,
                Json(serde_json::json!({
                    "ok": false,
                    "error": {
                        "code": "INTEGRITY_ERROR",
                        "message": format!("conflicting share_config at gen={gen}"),
                        "retryable": false
                    }
                })),
            );
        }
        if let Some(cur) = g.share_config_gen {
            if gen < cur {
                return (
                    axum::http::StatusCode::CONFLICT,
                    Json(serde_json::json!({
                        "ok": false,
                        "error": { "code": "CAS_MISMATCH", "message": "stale gen", "retryable": true }
                    })),
                );
            }
            if gen == cur && g.share_config_blob.as_deref() != Some(blob.as_slice()) {
                return (
                    axum::http::StatusCode::CONFLICT,
                    Json(serde_json::json!({
                        "ok": false,
                        "error": { "code": "INTEGRITY_ERROR", "message": format!("conflicting share_config at gen={gen}"), "retryable": false }
                    })),
                );
            }
        }
        g.share_config_gen = Some(gen);
        g.share_config_blob = Some(blob);
        return (
            axum::http::StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "acked_key_ids": [],
                "key_material_gens": { "share_config": gen },
            })),
        );
    }
    (
        axum::http::StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "acked_key_ids": [], "key_material_gens": {} })),
    )
}

fn seed_target_and_share(store: &LocalStore, share_id: &str, title: &str) {
    store
        .upsert_share_driver_profile(&ShareDriverProfileRecord {
            profile_id: "cf-default".to_string(),
            driver_kind: ShareDriverKind::CloudflareShare,
            label: "Personal Share".to_string(),
            config_json: serde_json::json!({
                "endpoint": "https://share.example.com",
                "storage_backend": ShareStorageBackend::CfR2,
            })
            .to_string(),
            is_default: true,
            updated_at_ms: 1_700_000_000_000,
        })
        .unwrap();
    store
        .save_share_secret(
            &mynote_store::share_driver_secret_key("cf-default", "api_token"),
            "publish-tok-secret",
        )
        .unwrap();
    store
        .insert_block_share(&NewBlockShareInput {
            share_id,
            block_id: "01BLK1",
            buffer_id: "01BUF1",
            lang: "markdown",
            title_preview: title,
            protection_mode: ShareProtectionMode::SecretLink,
            driver_kind: ShareDriverKind::CloudflareShare,
            profile_id: "cf-default",
            public_url: &format!("https://share.example.com/s/{share_id}"),
            storage_backend: "cf_r2",
            object_key: &format!("shares/blobs/{share_id}.bin"),
            revision: 1,
            theme: "auto",
            server_enforced_ttl: true,
            max_views: None,
            created_at_ms: 1_700_000_000_000,
            expires_at_ms: Some(1_700_604_800_000),
            revocation_json: &format!(
                r#"{{"profile_id":"cf-default","endpoint":"https://share.example.com","share_id":"{share_id}","storage_backend":"cf_r2","object_key":"shares/blobs/{share_id}.bin","manage_token_secret_key":"tok_{share_id}"}}"#
            ),
            content_sha256: "abc123",
        })
        .unwrap();
    store
        .save_share_secret(&share_manage_token_key(share_id), "mtok-live-secret")
        .unwrap();
    store
        .save_share_secret(&share_master_key_secret_key(share_id), "mkey-live-secret")
        .unwrap();
}

async fn start_mock_relay(state: Arc<Mutex<MockKeysState>>) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route("/v1/keys", get(mock_get_keys).post(mock_post_keys))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), server)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn e2ee_share_ledger_syncs_lifecycle_and_scrubs_secrets_across_devices() {
    let state = Arc::new(Mutex::new(MockKeysState::default()));
    let (relay_url, server) = start_mock_relay(state.clone()).await;

    let tmp_a = TempDir::new("a");
    let tmp_b = TempDir::new("b");
    let tmp_ro = TempDir::new("ro");
    let mut store_a =
        LocalStore::open_with_device_id(tmp_a.path(), Some(DeviceId::parse("dev_test_a_0001").unwrap()))
            .unwrap();
    let smks_a = store_a.current_smks_for_pairing();
    let mut store_b = LocalStore::open_for_claim(
        tmp_b.path(),
        DeviceId::parse("dev_test_b_0001").unwrap(),
        &smks_a,
        &relay_url,
        "tok_b",
        "read-write",
    )
    .unwrap();
    let mut store_ro = LocalStore::open_for_claim(
        tmp_ro.path(),
        DeviceId::parse("dev_test_ro_001").unwrap(),
        &smks_a,
        &relay_url,
        "tok_ro",
        "read",
    )
    .unwrap();

    let sid = "01TESTSHARE000000000000001";
    seed_target_and_share(&store_a, sid, "MBP Secret Note");
    store_a.mark_share_ledger_locally_mutated(None).unwrap();

    let client_a = RelayClient::new(&relay_url, Some("tok_a".to_string())).unwrap();
    let client_b = RelayClient::new(&relay_url, Some("tok_b".to_string())).unwrap();
    let client_ro = RelayClient::new(&relay_url, Some("tok_ro".to_string())).unwrap();

    assert!(
        sync_share_config_with_relay(&client_a, &mut store_a, false)
            .await
            .unwrap()
            .pushed
    );

    // Relay blob leaks zero plaintext share metadata or secrets.
    {
        let g = state.lock().unwrap();
        let blob = g.share_config_blob.as_ref().unwrap();
        for needle in [
            b"MBP Secret Note".as_slice(),
            b"share.example.com".as_slice(),
            b"mtok-live-secret".as_slice(),
            b"mkey-live-secret".as_slice(),
            b"publish-tok-secret".as_slice(),
        ] {
            assert!(!blob.windows(needle.len()).any(|w| w == needle));
        }
    }

    // Read-only device skips sync completely.
    let rep_ro = sync_share_config_with_relay(&client_ro, &mut store_ro, true)
        .await
        .unwrap();
    assert!(!rep_ro.applied_changes && !rep_ro.pushed);
    assert!(store_ro.list_all_block_shares().unwrap().is_empty());

    // Device B pulls active share + OS keyring secrets (and zero `#` fragment in SQLite).
    let rep_b = sync_share_config_with_relay(&client_b, &mut store_b, false)
        .await
        .unwrap();
    assert!(rep_b.applied_changes);
    let b_shares = store_b.list_block_shares(&ShareListFilter::default()).unwrap();
    assert_eq!(b_shares.len(), 1);
    assert_eq!(b_shares[0].share_id, sid);
    assert_eq!(b_shares[0].title_preview, "MBP Secret Note");
    assert!(!b_shares[0].public_url.contains('#'));
    assert_eq!(
        store_b
            .load_share_secret(&share_manage_token_key(sid))
            .unwrap()
            .as_deref()
            .map(String::as_str),
        Some("mtok-live-secret")
    );
    assert_eq!(
        store_b
            .load_share_secret(&share_master_key_secret_key(sid))
            .unwrap()
            .as_deref()
            .map(String::as_str),
        Some("mkey-live-secret")
    );

    // Device B updates to v2, then pushes -> Device A receives v2.
    store_b
        .update_block_share_synced(&UpdateBlockShareSyncInput {
            share_id: sid,
            title_preview: "MacMini Updated v2",
            storage_backend: "cf_r2",
            object_key: &format!("shares/blobs/{sid}.bin"),
            revision: 2,
            updated_at_ms: 1_700_000_010_000,
            expires_at_ms: Some(1_700_604_800_000),
            revocation_json: &b_shares[0].revocation_json,
            content_sha256: "def456",
        })
        .unwrap();
    store_b.mark_share_ledger_locally_mutated(None).unwrap();
    assert!(
        sync_share_config_with_relay(&client_b, &mut store_b, false)
            .await
            .unwrap()
            .pushed
    );
    assert!(
        sync_share_config_with_relay(&client_a, &mut store_a, false)
            .await
            .unwrap()
            .applied_changes
    );
    let a_v2 = store_a.get_block_share(sid).unwrap().unwrap();
    assert_eq!(a_v2.revision, 2);
    assert_eq!(a_v2.title_preview, "MacMini Updated v2");

    // Device B revokes -> Device A sees Revoked and scrubs OS keyring secrets.
    store_b.mark_share_revoked(sid, 1_700_000_020_000).unwrap();
    store_b.mark_share_ledger_locally_mutated(None).unwrap();
    assert!(
        sync_share_config_with_relay(&client_b, &mut store_b, false)
            .await
            .unwrap()
            .pushed
    );
    assert!(
        sync_share_config_with_relay(&client_a, &mut store_a, false)
            .await
            .unwrap()
            .applied_changes
    );
    let a_rev = store_a.get_block_share(sid).unwrap().unwrap();
    assert_eq!(a_rev.status, ShareLifecycleStatus::Revoked);
    assert!(store_a
        .load_share_secret(&share_manage_token_key(sid))
        .unwrap()
        .is_none());
    assert!(store_a
        .load_share_secret(&share_master_key_secret_key(sid))
        .unwrap()
        .is_none());

    // Device A purges inactive record -> tombstone deletes it on Device B.
    store_a.purge_inactive_share_record(sid, false).unwrap();
    store_a
        .mark_share_ledger_locally_mutated(Some((sid, 1_700_000_030_000)))
        .unwrap();
    assert!(
        sync_share_config_with_relay(&client_a, &mut store_a, false)
            .await
            .unwrap()
            .pushed
    );
    assert!(
        sync_share_config_with_relay(&client_b, &mut store_b, false)
            .await
            .unwrap()
            .applied_changes
    );
    assert!(store_b.get_block_share(sid).unwrap().is_none());

    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upgrade_auto_seeds_legacy_shares_and_retries_409_integrity_conflict() {
    let state = Arc::new(Mutex::new(MockKeysState::default()));
    let (relay_url, server) = start_mock_relay(state.clone()).await;

    let tmp_a = TempDir::new("seed-a");
    let tmp_b = TempDir::new("seed-b");
    let mut store_a =
        LocalStore::open_with_device_id(tmp_a.path(), Some(DeviceId::parse("dev_seed_a_0001").unwrap()))
            .unwrap();
    let smks_a = store_a.current_smks_for_pairing();
    let mut store_b = LocalStore::open_for_claim(
        tmp_b.path(),
        DeviceId::parse("dev_seed_b_0001").unwrap(),
        &smks_a,
        &relay_url,
        "tok_b",
        "read-write",
    )
    .unwrap();

    // Simulate pre-upgrade state: gen=1 target-only MNSC blob, share_config_dirty=0,
    // share_ledger_sync_v1 unset, and a pre-existing local block_share.
    let sid = "01LEGACYSHARE0000000000001";
    seed_target_and_share(&store_a, sid, "Pre-Upgrade Share");
    let legacy_pt = ShareConfigPlaintextV1 {
        v: 1,
        targets: vec![SyncedShareTargetV1 {
            profile_id: "cf-default".to_string(),
            driver_kind: ShareDriverKind::CloudflareShare,
            label: "Personal Share".to_string(),
            endpoint: "https://share.example.com".to_string(),
            storage_backend: ShareStorageBackend::CfR2,
            api_token: Some("publish-tok-secret".to_string()),
            is_default: true,
            updated_at_ms: 1_700_000_000_000,
        }],
        deleted: BTreeMap::new(),
    };
    let smk_entry = &smks_a[0];
    let legacy_mat =
        seal_share_config_material(smk_entry.smk_kid, &smk_entry.key, 1, &legacy_pt, [0x33u8; 24]).unwrap();
    let legacy_blob = encode_share_config_material(&legacy_mat).unwrap();
    store_a
        .upsert_share_config_material(1, &legacy_blob, 1_700_000_000_000)
        .unwrap();
    store_a.set_share_config_dirty(false).unwrap();

    // Inject a concurrent writer advancing relay to gen=1 with a different share before A pushes gen=2.
    let sid_concurrent = "01CONCURRENT00000000000002";
    seed_target_and_share(&store_b, sid_concurrent, "Concurrent Device Share");
    let b_state = store_b.export_local_share_state_plaintext().unwrap();
    let b_blob_gen2 = store_b.seal_share_state_material_local(&b_state, 2).unwrap();
    {
        let mut g = state.lock().unwrap();
        g.share_config_gen = Some(1);
        g.share_config_blob = Some(legacy_blob);
        g.inject_integrity_conflict_blob = Some((2, b_blob_gen2));
    }

    let client_a = RelayClient::new(&relay_url, Some("tok_a".to_string())).unwrap();
    let client_b = RelayClient::new(&relay_url, Some("tok_b".to_string())).unwrap();

    let rep_a = sync_share_config_with_relay(&client_a, &mut store_a, false)
        .await
        .unwrap();
    assert!(state.lock().unwrap().integrity_conflict_triggered);
    assert!(rep_a.pushed);
    assert!(store_a.share_ledger_sync_seeded());
    assert_eq!(store_a.list_all_block_shares().unwrap().len(), 2);

    let rep_b = sync_share_config_with_relay(&client_b, &mut store_b, false)
        .await
        .unwrap();
    assert!(rep_b.applied_changes);
    assert_eq!(store_b.list_all_block_shares().unwrap().len(), 2);

    server.abort();
}
