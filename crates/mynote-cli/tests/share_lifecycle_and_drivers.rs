use axum::{
    extract::{Path as AxumPath, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use mynote_core::share::crypto::{aes256_gcm_decrypt, derive_share_keys, DEFAULT_PBKDF2_ITERATIONS};
use mynote_core::share::{decode_fragment_key_b64u, strip_url_fragment};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

const TEST_PUBLISH_TOKEN: &str = "test-cf-share-token-xyz";

#[derive(Default)]
struct MockCloudShareState {
    ledger: HashMap<String, Value>,
    blobs_r2: HashMap<String, String>,
    blobs_s3: HashMap<String, String>,
    manage_tokens: HashMap<String, String>,
}

fn check_publish(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s == format!("Bearer {TEST_PUBLISH_TOKEN}"))
}

fn check_manage_or_publish(state: &MockCloudShareState, id: &str, headers: &HeaderMap) -> bool {
    if check_publish(headers) {
        return true;
    }
    headers
        .get("x-share-manage-token")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| state.manage_tokens.get(id).is_some_and(|exp| exp == t))
}

async fn mock_health(State(st): State<Arc<Mutex<MockCloudShareState>>>, headers: HeaderMap) -> Response {
    if !check_publish(&headers) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "ok": false }))).into_response();
    }
    let s = st.lock().unwrap();
    Json(json!({
        "ok": true,
        "default_backend": "cf_r2",
        "available_backends": ["cf_r2", "s3"],
        "active_shares": s.ledger.len(),
    }))
    .into_response()
}

async fn mock_create(
    State(st): State<Arc<Mutex<MockCloudShareState>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if !check_publish(&headers) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "ok": false }))).into_response();
    }
    let id = body["share_id"].as_str().unwrap_or("").to_string();
    let backend = body
        .get("storage_backend")
        .and_then(|v| v.as_str())
        .unwrap_or("cf_r2")
        .to_string();
    let key = format!("shares/blobs/{id}.bin");
    let manage_tok = format!("mgt_{id}");
    let blob = if body["mode"].as_str() == Some("public") {
        body["public_html"].as_str().unwrap_or("").to_string()
    } else {
        body["ct_b64"].as_str().unwrap_or("").to_string()
    };
    let mut s = st.lock().unwrap();
    if backend == "s3" {
        s.blobs_s3.insert(key.clone(), blob);
    } else {
        s.blobs_r2.insert(key.clone(), blob);
    }
    s.manage_tokens.insert(id.clone(), manage_tok.clone());
    let mut row = body.clone();
    row["storage_backend"] = json!(backend);
    row["object_key"] = json!(key);
    row["revision"] = json!(1);
    row["updated_at_ms"] = json!(1_760_000_001_000i64);
    s.ledger.insert(id.clone(), row);
    (
        StatusCode::CREATED,
        Json(json!({
            "ok": true,
            "share_id": id,
            "public_url": format!("http://localhost:0/s/{id}"),
            "manage_token": manage_tok,
            "storage_backend": backend,
            "object_key": key,
            "revision": 1,
            "updated_at_ms": 1_760_000_001_000i64,
        })),
    )
        .into_response()
}

async fn mock_sync(
    State(st): State<Arc<Mutex<MockCloudShareState>>>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let mut s = st.lock().unwrap();
    if !check_manage_or_publish(&s, &id, &headers) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "ok": false }))).into_response();
    }
    let Some(prev) = s.ledger.get(&id).cloned() else {
        return (StatusCode::GONE, Json(json!({ "ok": false }))).into_response();
    };
    let prev_rev = prev["revision"].as_u64().unwrap_or(1);
    let backend = body
        .get("storage_backend")
        .and_then(|v| v.as_str())
        .or_else(|| prev["storage_backend"].as_str())
        .unwrap_or("cf_r2")
        .to_string();
    let key = format!("shares/blobs/{id}.bin");
    let blob = if body["mode"].as_str() == Some("public") {
        body["public_html"].as_str().unwrap_or("").to_string()
    } else {
        body["ct_b64"].as_str().unwrap_or("").to_string()
    };
    if backend == "s3" {
        s.blobs_r2.remove(&key);
        s.blobs_s3.insert(key.clone(), blob);
    } else {
        s.blobs_s3.remove(&key);
        s.blobs_r2.insert(key.clone(), blob);
    }
    let next_rev = prev_rev + 1;
    let mut row = body.clone();
    row["storage_backend"] = json!(backend);
    row["object_key"] = json!(key);
    row["revision"] = json!(next_rev);
    row["updated_at_ms"] = json!(1_760_000_002_000i64);
    s.ledger.insert(id.clone(), row);
    Json(json!({
        "ok": true,
        "share_id": id,
        "public_url": format!("http://localhost:0/s/{id}"),
        "storage_backend": backend,
        "object_key": key,
        "revision": next_rev,
        "updated_at_ms": 1_760_000_002_000i64,
    }))
    .into_response()
}

async fn mock_delete_one(
    State(st): State<Arc<Mutex<MockCloudShareState>>>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    let mut s = st.lock().unwrap();
    if !check_manage_or_publish(&s, &id, &headers) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "ok": false }))).into_response();
    }
    if let Some(row) = s.ledger.remove(&id) {
        let key = row["object_key"].as_str().unwrap_or("").to_string();
        s.blobs_r2.remove(&key);
        s.blobs_s3.remove(&key);
    }
    s.manage_tokens.remove(&id);
    Json(json!({ "ok": true, "share_id": id, "destroyed": true })).into_response()
}

async fn mock_destroy_all(State(st): State<Arc<Mutex<MockCloudShareState>>>, headers: HeaderMap) -> Response {
    if !check_publish(&headers) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "ok": false }))).into_response();
    }
    let mut s = st.lock().unwrap();
    let cnt = s.ledger.len();
    s.ledger.clear();
    s.blobs_r2.clear();
    s.blobs_s3.clear();
    s.manage_tokens.clear();
    Json(json!({ "ok": true, "destroyed_count": cnt, "failed": [] })).into_response()
}

fn run_cli(data_dir: &Path, args: &[&str], stdin_data: Option<&str>) -> (i32, Value) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mynote"));
    cmd.env("MYNOTE_DATA_DIR", data_dir);
    cmd.arg("--json");
    cmd.args(args);
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    if stdin_data.is_some() {
        cmd.stdin(std::process::Stdio::piped());
    }
    let mut child = cmd.spawn().expect("spawn mynote");
    if let Some(data) = stdin_data {
        use std::io::Write;
        child.stdin.as_mut().unwrap().write_all(data.as_bytes()).unwrap();
    }
    let out = child.wait_with_output().expect("wait mynote");
    let code = out.status.code().unwrap_or(-1);
    let text = String::from_utf8_lossy(&out.stdout);
    let val: Value = serde_json::from_str(text.trim()).unwrap_or_else(|e| {
        panic!(
            "bad JSON (exit {code}): {e}\nstdout={text}\nstderr={}",
            String::from_utf8_lossy(&out.stderr)
        )
    });
    (code, val)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cloudflare_share_cli_full_lifecycle_sync_and_destroy_all() {
    let mock_state = Arc::new(Mutex::new(MockCloudShareState::default()));
    let app = Router::new()
        .route("/v1/shares/health", get(mock_health))
        .route("/v1/shares", post(mock_create).delete(mock_destroy_all))
        .route(
            "/v1/shares/{id}",
            axum::routing::put(mock_sync).delete(mock_delete_one),
        )
        .with_state(mock_state.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let endpoint = format!("http://127.0.0.1:{}", addr.port());

    let unique = format!(
        "mynote-share-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let data_dir_buf = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&data_dir_buf).unwrap();
    let data_dir = data_dir_buf.as_path();

    // 1. Fail loudly without a configured Cloudflare Share target (no local fallback).
    let (c_add, v_add) = run_cli(data_dir, &["add", "# Draft v1\n\nInitial text"], None);
    assert_eq!(c_add, 0, "{v_add}");
    let block_id = v_add["data"]["block_id"].as_str().unwrap().to_string();

    let (c_no_tgt, v_no_tgt) = run_cli(data_dir, &["share", "create", &block_id], None);
    assert_ne!(c_no_tgt, 0);
    assert!(
        v_no_tgt.to_string().contains("no Cloudflare Share target"),
        "{v_no_tgt}"
    );

    // 2. Configure Cloudflare Share target + token via stdin + health check.
    let (c_set, v_set) = run_cli(
        data_dir,
        &[
            "share",
            "target",
            "set",
            "cf-prod",
            "--endpoint",
            &endpoint,
            "--label",
            "My Cloudflare",
            "--storage",
            "cf_r2",
            "--default",
            "--token-stdin",
        ],
        Some(TEST_PUBLISH_TOKEN),
    );
    assert_eq!(c_set, 0, "{v_set}");

    let (c_test, v_test) = run_cli(data_dir, &["share", "target", "test", "cf-prod"], None);
    assert_eq!(c_test, 0, "{v_test}");
    assert_eq!(v_test["data"]["available_backends"], json!(["cf_r2", "s3"]));

    // 3. Create secret-link share on cf_r2 -> check #k= never stored in SQLite!
    let (c_cr1, v_cr1) = run_cli(
        data_dir,
        &[
            "share",
            "create",
            &block_id,
            "--mode",
            "secret-link",
            "--storage",
            "cf_r2",
            "--ttl",
            "7d",
        ],
        None,
    );
    assert_eq!(c_cr1, 0, "{v_cr1}");
    let share_id = v_cr1["data"]["share"]["share_id"].as_str().unwrap().to_string();
    let full_url = v_cr1["data"]["share_url"].as_str().unwrap().to_string();
    let public_url = v_cr1["data"]["share"]["public_url"].as_str().unwrap().to_string();
    assert!(!public_url.contains('#'));
    assert!(full_url.contains("#k="));
    let frag_key = full_url.split("#k=").nth(1).unwrap().to_string();
    let iv_v1 = mock_state.lock().unwrap().ledger[&share_id]["iv_b64"]
        .as_str()
        .unwrap()
        .to_string();

    // 4. Update block & re-sync onto the SAME URL (revision=2, fresh IV, original #k= decrypts!).
    let head = v_add["data"]["op_id"].as_str().unwrap().to_string();
    let (c_upd, v_upd) = run_cli(
        data_dir,
        &[
            "block",
            "update",
            &block_id,
            "--expected-head",
            &head,
            "# Draft v2\n\nSynced update payload",
        ],
        None,
    );
    assert_eq!(c_upd, 0, "{v_upd}");

    let (c_sync, v_sync) = run_cli(data_dir, &["share", "sync", &share_id], None);
    assert_eq!(c_sync, 0, "{v_sync}");
    assert_eq!(v_sync["data"]["revision"], 2);
    assert_eq!(v_sync["data"]["public_url"], public_url);

    let (iv_v2, salt_v2, aad_v2, ct_v2) = {
        let s = mock_state.lock().unwrap();
        let row = &s.ledger[&share_id];
        (
            row["iv_b64"].as_str().unwrap().to_string(),
            row["kdf_salt_b64"].as_str().unwrap().to_string(),
            row["aad_json"].as_str().unwrap().to_string(),
            row["ct_b64"].as_str().unwrap().to_string(),
        )
    };
    assert_ne!(iv_v1, iv_v2);
    let mk = decode_fragment_key_b64u(&frag_key).unwrap();
    let salt_bytes: [u8; 16] = B64.decode(&salt_v2).unwrap().try_into().unwrap();
    let iv_bytes: [u8; 12] = B64.decode(&iv_v2).unwrap().try_into().unwrap();
    let ct_bytes = B64.decode(&ct_v2).unwrap();
    let derived = derive_share_keys(&mk, None, &salt_bytes, DEFAULT_PBKDF2_ITERATIONS).unwrap();
    let plain = aes256_gcm_decrypt(&derived.dek, &iv_bytes, &ct_bytes, aad_v2.as_bytes()).unwrap();
    assert!(String::from_utf8(plain.to_vec())
        .unwrap()
        .contains("Synced update payload"));

    // 5. Create a 2nd share targeting private S3 backend (`storage = s3`).
    let (c_cr2, v_cr2) = run_cli(
        data_dir,
        &[
            "share",
            "create",
            &block_id,
            "--mode",
            "public",
            "--storage",
            "s3",
        ],
        None,
    );
    assert_eq!(c_cr2, 0, "{v_cr2}");
    let share_id_s3 = v_cr2["data"]["share"]["share_id"].as_str().unwrap().to_string();
    assert_eq!(v_cr2["data"]["share"]["storage_backend"], "s3");
    assert_eq!(mock_state.lock().unwrap().blobs_r2.len(), 1);
    assert_eq!(mock_state.lock().unwrap().blobs_s3.len(), 1);

    // 6. Revoke share 1 -> physically removes R2 blob!
    let (c_rev, v_rev) = run_cli(data_dir, &["share", "revoke", &share_id], None);
    assert_eq!(c_rev, 0, "{v_rev}");
    assert_eq!(mock_state.lock().unwrap().blobs_r2.len(), 0);
    assert_eq!(mock_state.lock().unwrap().blobs_s3.len(), 1);
    assert_eq!(strip_url_fragment(&full_url), public_url);

    // 7. Destroy-all requires --yes, then destroys remaining S3 share & marks local revoked!
    let (c_da_no, _) = run_cli(data_dir, &["share", "destroy-all"], None);
    assert_eq!(c_da_no, 2);

    let (c_da_ok, v_da_ok) = run_cli(data_dir, &["share", "destroy-all", "--yes"], None);
    assert_eq!(c_da_ok, 0, "{v_da_ok}");
    assert_eq!(v_da_ok["data"]["destroyed_count"], 1);
    assert_eq!(v_da_ok["data"]["local_revoked"], 1);
    assert!(mock_state.lock().unwrap().blobs_s3.is_empty());
    assert!(mock_state.lock().unwrap().ledger.is_empty());

    let (c_ls, v_ls) = run_cli(data_dir, &["share", "ls"], None);
    assert_eq!(c_ls, 0, "{v_ls}");
    for row in v_ls["data"].as_array().unwrap() {
        assert_eq!(row["status"], "revoked", "expected revoked: {row}");
    }
    assert!(v_ls["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["share_id"] == share_id_s3));

    // 8. Offline HTML preview still works without remote target.
    let preview_path = data_dir.join("preview.html");
    let (c_prev, v_prev) = run_cli(
        data_dir,
        &[
            "share",
            "preview",
            &block_id,
            "--out",
            preview_path.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(c_prev, 0, "{v_prev}");
    assert!(std::fs::read_to_string(&preview_path)
        .unwrap()
        .contains("Synced update payload"));

    server.abort();
    let _ = std::fs::remove_dir_all(&data_dir_buf);
}
