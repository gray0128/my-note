use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use mynote_cli::share_config_sync::sync_share_config_with_relay;
use mynote_cli::share_drivers::load_target_token;
use mynote_cli::sync_client::RelayClient;
use mynote_core::error::ErrorCode;
use mynote_core::ids::DeviceId;
use mynote_core::share::{ShareDriverKind, ShareStorageBackend};
use mynote_store::{LocalStore, ShareDriverProfileRecord};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

struct TempDir(std::path::PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let mut rnd = [0u8; 6];
        getrandom::fill(&mut rnd).unwrap();
        let hex: String = rnd.iter().map(|b| format!("{b:02x}")).collect();
        let p = std::env::temp_dir().join(format!("mynote-sc-test-{tag}-{hex}"));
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
                        "error": { "code": "INTEGRITY_ERROR", "message": "conflict", "retryable": false }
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn e2ee_share_config_syncs_across_devices_and_propagates_tombstones() {
    let state = Arc::new(Mutex::new(MockKeysState::default()));
    let app = Router::new()
        .route("/v1/keys", get(mock_get_keys).post(mock_post_keys))
        .with_state(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let relay_url = format!("http://{addr}");

    let tmp_a = TempDir::new("a");
    let tmp_b = TempDir::new("b");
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

    // Device A saves a share target + secret token.
    let rec = ShareDriverProfileRecord {
        profile_id: "cf-default".to_string(),
        driver_kind: ShareDriverKind::CloudflareShare,
        label: "个人分享".to_string(),
        config_json: serde_json::json!({
            "endpoint": "https://share.example.com",
            "storage_backend": ShareStorageBackend::CfR2,
        })
        .to_string(),
        is_default: true,
        updated_at_ms: 1_700_000_000_000,
    };
    store_a.upsert_share_driver_profile(&rec).unwrap();
    store_a
        .save_share_secret(
            &mynote_store::share_driver_secret_key("cf-default", "api_token"),
            "secret-publish-tok-abc",
        )
        .unwrap();
    store_a.mark_share_config_locally_mutated(None).unwrap();

    let client_a = RelayClient::new(&relay_url, Some("tok_a".to_string())).unwrap();
    let client_b = RelayClient::new(&relay_url, Some("tok_b".to_string())).unwrap();

    let rep_a = sync_share_config_with_relay(&client_a, &mut store_a, false)
        .await
        .unwrap();
    assert!(rep_a.pushed);

    // Relay blob MUST be opaque MNSC ciphertext (zero plaintext endpoint or token!).
    {
        let g = state.lock().unwrap();
        let blob = g.share_config_blob.as_ref().unwrap();
        assert!(!blob
            .windows(b"share.example.com".len())
            .any(|w| w == b"share.example.com"));
        assert!(!blob
            .windows(b"secret-publish-tok".len())
            .any(|w| w == b"secret-publish-tok"));
    }

    // Device B pulls automatically and restores metadata in SQLite + token ONLY in OS Keyring/fallback.
    let rep_b = sync_share_config_with_relay(&client_b, &mut store_b, false)
        .await
        .unwrap();
    assert!(rep_b.applied_changes);
    assert!(!rep_b.pushed);
    let b_targets = store_b.list_share_driver_profiles().unwrap();
    assert_eq!(b_targets.len(), 1);
    assert_eq!(b_targets[0].label, "个人分享");
    assert!(!b_targets[0].config_json.contains("secret-publish-tok"));
    assert_eq!(
        load_target_token(&store_b, "cf-default")
            .unwrap()
            .as_deref()
            .map(String::as_str),
        Some("secret-publish-tok-abc")
    );

    // Device A deletes target -> tombstone propagates to Device B and scrubs its secret.
    assert!(store_a.delete_share_driver_profile("cf-default").unwrap());
    store_a
        .mark_share_config_locally_mutated(Some(("cf-default", 1_700_000_005_000)))
        .unwrap();
    let rep_a2 = sync_share_config_with_relay(&client_a, &mut store_a, false)
        .await
        .unwrap();
    assert!(rep_a2.pushed);

    let rep_b2 = sync_share_config_with_relay(&client_b, &mut store_b, false)
        .await
        .unwrap();
    assert!(rep_b2.applied_changes);
    assert!(store_b.list_share_driver_profiles().unwrap().is_empty());
    assert!(load_target_token(&store_b, "cf-default").unwrap().is_none());

    // Read-only scope never syncs share_config.
    let rep_ro = sync_share_config_with_relay(&client_b, &mut store_b, true)
        .await
        .unwrap();
    assert!(!rep_ro.applied_changes && !rep_ro.pushed);

    server.abort();
}

#[test]
fn cli_share_target_set_rejects_new_target_without_token() {
    let tmp = TempDir::new("cli");
    let bin = env!("CARGO_BIN_EXE_mynote");
    let out = std::process::Command::new(bin)
        .env("MYNOTE_DATA_DIR", tmp.path())
        .args([
            "share",
            "target",
            "set",
            "cf-default",
            "--endpoint",
            "https://share.example.com",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "creating new target without token must fail"
    );
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(parsed["error"]["code"], ErrorCode::InvalidArgument.as_str());
}
