//! D13 Edge Client Version Negotiation, `426 CLIENT_UPGRADE_REQUIRED` Desktop Circuit-Breaker,
//! `X-MyNote-Latest-Version` / `X-MyNote-Min-Version` Header Piggyback, Automatic Self-Healing,
//! and Zero-DB-Init `mynote version` End-to-End Integration Tests (`ADR-09`, D13).

use axum::extract::WebSocketUpgrade;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use mynote_cli::daemon::{start_daemon, DaemonConfig};
use mynote_cli::local_ipc::{try_send_ipc, LocalIpcRequest};
use mynote_cli::sync_client::{
    sha256_hex, RelayClient, CLIENT_VERSION_HEADER, LATEST_VERSION_HEADER, MIN_VERSION_HEADER,
};
use mynote_core::error::ErrorCode;
use mynote_core::ids::JournalEpoch;
use mynote_core::{is_valid_semver, semver_cmp};
use mynote_store::LocalStore;
use reqwest::header::{AUTHORIZATION, COOKIE, HOST, ORIGIN};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::TcpListener;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_mynote")
}

fn unique_temp_path(tag: &str) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let p = std::env::temp_dir().join(format!("mynote_d13_{tag}_{ts}"));
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn temp_dir(tag: &str) -> PathBuf {
    let p = unique_temp_path(tag);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn raw_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}

fn run_cli(data_dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(bin())
        .arg("--data-dir")
        .arg(data_dir)
        .args(args)
        .output()
        .expect("spawn mynote binary");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[derive(Clone, Debug)]
struct MockDev {
    device_id: String,
    device_name: String,
    scope: String,
    token_hash: String,
    created_at_ms: i64,
}

struct MockD13State {
    bootstrap_token: String,
    epoch: String,
    min_client_version: Option<String>,
    latest_client_version: Option<String>,
    devices: BTreeMap<String, MockDev>,
    keyring: Option<Value>,
    vault_header: Option<Value>,
    clip_key: Option<Value>,
    key_records: BTreeMap<String, Value>,
    ops: Vec<Value>,
    seen_client_versions: Vec<Option<String>>,
}

#[derive(Clone)]
struct SharedD13Relay {
    inner: Arc<Mutex<MockD13State>>,
    http_hits: Arc<AtomicUsize>,
    ws_hits: Arc<AtomicUsize>,
    edge_426_rejections: Arc<AtomicUsize>,
    do_dispatches: Arc<AtomicUsize>,
}

fn attach_version_headers(mut resp: Response, min_v: Option<&str>, latest_v: Option<&str>) -> Response {
    if resp.status() != StatusCode::SWITCHING_PROTOCOLS {
        let headers = resp.headers_mut();
        if let Some(m) = min_v.filter(|s| is_valid_semver(s)) {
            if let Ok(val) = HeaderValue::from_str(m.trim()) {
                headers.insert(MIN_VERSION_HEADER, val);
            }
        }
        if let Some(l) = latest_v.filter(|s| is_valid_semver(s)) {
            if let Ok(val) = HeaderValue::from_str(l.trim()) {
                headers.insert(LATEST_VERSION_HEADER, val);
            }
        }
    }
    resp
}

/// Edge client version check matching `d13-contract.md` §2 (runs BEFORE auth or DO dispatch).
#[allow(clippy::result_large_err)]
fn check_edge_version_gate(
    headers: &HeaderMap,
    relay: &SharedD13Relay,
) -> Result<(Option<String>, Option<String>), Response> {
    let raw_client = headers
        .get(CLIENT_VERSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let (min_opt, latest_opt) = {
        let mut g = relay.inner.lock().unwrap();
        g.seen_client_versions.push(raw_client.clone());
        (g.min_client_version.clone(), g.latest_client_version.clone())
    };

    let min_valid = min_opt.as_deref().filter(|s| is_valid_semver(s));
    let latest_valid = latest_opt.as_deref().filter(|s| is_valid_semver(s));

    let rejected = match (&raw_client, min_valid) {
        (Some(cv), Some(mv)) => semver_cmp(cv, mv).is_none_or(|ord| ord.is_lt()),
        (Some(cv), None) => !is_valid_semver(cv),
        (None, Some(mv)) => semver_cmp(mv, "0.6.0") == Some(std::cmp::Ordering::Greater),
        (None, None) => false,
    };

    if rejected {
        relay.edge_426_rejections.fetch_add(1, Ordering::SeqCst);
        let min_str = min_valid.unwrap_or("0.6.0");
        let mut details = serde_json::Map::new();
        details.insert(
            "client_version".into(),
            raw_client.map(Value::String).unwrap_or(Value::Null),
        );
        details.insert("min_version".into(), Value::String(min_str.to_string()));
        if let Some(lv) = latest_valid {
            details.insert("latest_version".into(), Value::String(lv.to_string()));
        }
        let body = json!({
            "ok": false,
            "error": {
                "code": "CLIENT_UPGRADE_REQUIRED",
                "message": format!("client upgrade required (minimum supported version: v{min_str})"),
                "hint": "Upgrade mynote via your package manager or deploy/install.sh",
                "retryable": false,
                "details": Value::Object(details),
            }
        });
        let resp = (StatusCode::UPGRADE_REQUIRED, Json(body)).into_response();
        return Err(attach_version_headers(resp, min_valid, latest_valid));
    }

    Ok((
        min_valid.map(ToString::to_string),
        latest_valid.map(ToString::to_string),
    ))
}

#[allow(clippy::result_large_err)]
fn auth_bearer(headers: &HeaderMap, state: &MockD13State) -> Result<MockDev, Response> {
    let Some(tok) = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
    else {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": { "code": "AUTH_REQUIRED", "message": "missing bearer", "retryable": false } })),
        )
            .into_response());
    };
    let hash = sha256_hex(tok.trim());
    state
        .devices
        .values()
        .find(|d| d.token_hash == hash)
        .cloned()
        .ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "ok": false, "error": { "code": "AUTH_REQUIRED", "message": "invalid token", "retryable": false } })),
            )
                .into_response()
        })
}

fn compute_mock_keys_digest(records: &BTreeMap<String, Value>) -> String {
    format!("mock_digest_{}", records.len())
}

fn build_mock_d13_router(relay: SharedD13Relay) -> Router {
    Router::new()
        .route(
            "/v1/devices/bootstrap",
            post({
                let r = relay.clone();
                move |headers: HeaderMap, Json(body): Json<Value>| {
                    let r = r.clone();
                    async move {
                        r.http_hits.fetch_add(1, Ordering::SeqCst);
                        let (min_v, lat_v) = match check_edge_version_gate(&headers, &r) {
                            Ok(v) => v,
                            Err(resp) => return resp,
                        };
                        r.do_dispatches.fetch_add(1, Ordering::SeqCst);
                        let mut g = r.inner.lock().unwrap();
                        let tok = headers
                            .get(AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                            .and_then(|s| s.strip_prefix("Bearer "))
                            .unwrap_or("");
                        if tok != g.bootstrap_token {
                            let resp = (
                                StatusCode::UNAUTHORIZED,
                                Json(json!({ "ok": false, "error": { "code": "AUTH_REQUIRED", "message": "bad bootstrap", "retryable": false } })),
                            )
                                .into_response();
                            return attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref());
                        }
                        let dev_id = body["device_id"].as_str().unwrap().to_string();
                        let dev_name = body["device_name"].as_str().unwrap_or("desktop").to_string();
                        let hash = body["token_sha256_hex"].as_str().unwrap().to_string();
                        g.devices.insert(
                            dev_id.clone(),
                            MockDev {
                                device_id: dev_id.clone(),
                                device_name: dev_name,
                                scope: "read-write".into(),
                                token_hash: hash,
                                created_at_ms: 1_795_000_000_000,
                            },
                        );
                        let resp = Json(json!({
                            "ok": true,
                            "device_id": dev_id,
                            "scope": "read-write",
                            "epoch": g.epoch,
                        }))
                        .into_response();
                        attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref())
                    }
                }
            }),
        )
        .route(
            "/v1/sync/pull",
            get({
                let r = relay.clone();
                move |headers: HeaderMap, axum::extract::Query(q): axum::extract::Query<BTreeMap<String, String>>| {
                    let r = r.clone();
                    async move {
                        r.http_hits.fetch_add(1, Ordering::SeqCst);
                        let (min_v, lat_v) = match check_edge_version_gate(&headers, &r) {
                            Ok(v) => v,
                            Err(resp) => return resp,
                        };
                        r.do_dispatches.fetch_add(1, Ordering::SeqCst);
                        let g = r.inner.lock().unwrap();
                        if let Err(resp) = auth_bearer(&headers, &g) {
                            return attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref());
                        }
                        let since: i64 = q.get("since").and_then(|s| s.parse().ok()).unwrap_or(0);
                        let ops: Vec<Value> = g
                            .ops
                            .iter()
                            .filter(|o| o["seq"].as_i64().unwrap_or(0) > since)
                            .cloned()
                            .collect();
                        let head_seq = g.ops.len() as i64;
                        let digest = compute_mock_keys_digest(&g.key_records);
                        let resp = Json(json!({
                            "ok": true,
                            "epoch": g.epoch,
                            "ops": ops,
                            "keys_digest": digest,
                            "head_seq": head_seq,
                            "has_more": false,
                        }))
                        .into_response();
                        attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref())
                    }
                }
            }),
        )
        .route(
            "/v1/sync/push",
            post({
                let r = relay.clone();
                move |headers: HeaderMap, Json(body): Json<Value>| {
                    let r = r.clone();
                    async move {
                        r.http_hits.fetch_add(1, Ordering::SeqCst);
                        let (min_v, lat_v) = match check_edge_version_gate(&headers, &r) {
                            Ok(v) => v,
                            Err(resp) => return resp,
                        };
                        r.do_dispatches.fetch_add(1, Ordering::SeqCst);
                        let mut g = r.inner.lock().unwrap();
                        if let Err(resp) = auth_bearer(&headers, &g) {
                            return attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref());
                        }
                        if let Some(krs) = body["key_records"].as_array() {
                            for kr in krs {
                                let kid = kr["key_id"].as_str().unwrap().to_string();
                                g.key_records.entry(kid.clone()).or_insert_with(|| {
                                    json!({
                                        "key_id": kid,
                                        "wrap_gen": kr["wrap_gen"].as_u64().unwrap_or(1),
                                        "key_record_b64": kr["key_record_b64"],
                                        "created_at_ms": 1_795_000_000_000i64,
                                    })
                                });
                            }
                        }
                        let mut acked = Vec::new();
                        if let Some(ops) = body["ops"].as_array() {
                            for op in ops {
                                let op_id = op["op_id"].as_str().unwrap().to_string();
                                let existing_seq = g
                                    .ops
                                    .iter()
                                    .find(|x| x["op_id"].as_str() == Some(op_id.as_str()))
                                    .and_then(|x| x["seq"].as_i64());
                                let seq = if let Some(s) = existing_seq {
                                    s
                                } else {
                                    let s = (g.ops.len() + 1) as i64;
                                    g.ops.push(json!({
                                        "seq": s,
                                        "op_id": op_id,
                                        "key_id": op["key_id"],
                                        "device_id": op["device_id"],
                                        "created_at": 1_795_000_000_000i64,
                                        "envelope_b64": op["envelope_b64"],
                                    }));
                                    s
                                };
                                acked.push(json!({ "op_id": op_id, "seq": seq }));
                            }
                        }
                        let head_seq = g.ops.len() as i64;
                        let resp = Json(json!({
                            "ok": true,
                            "epoch": g.epoch,
                            "acked": acked,
                            "shred_results": [],
                            "head_seq": head_seq,
                        }))
                        .into_response();
                        attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref())
                    }
                }
            }),
        )
        .route(
            "/v1/keys",
            get({
                let r = relay.clone();
                move |headers: HeaderMap| {
                    let r = r.clone();
                    async move {
                        r.http_hits.fetch_add(1, Ordering::SeqCst);
                        let (min_v, lat_v) = match check_edge_version_gate(&headers, &r) {
                            Ok(v) => v,
                            Err(resp) => return resp,
                        };
                        r.do_dispatches.fetch_add(1, Ordering::SeqCst);
                        let g = r.inner.lock().unwrap();
                        if let Err(resp) = auth_bearer(&headers, &g) {
                            return attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref());
                        }
                        let records: Vec<Value> = g.key_records.values().cloned().collect();
                        let resp = Json(json!({
                            "ok": true,
                            "key_records": records,
                            "shred_marks": [],
                            "key_material": {
                                "keyring": g.keyring,
                                "vault_header": g.vault_header,
                                "clip_key": g.clip_key,
                            },
                        }))
                        .into_response();
                        attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref())
                    }
                }
            })
            .post({
                let r = relay.clone();
                move |headers: HeaderMap, Json(body): Json<Value>| {
                    let r = r.clone();
                    async move {
                        r.http_hits.fetch_add(1, Ordering::SeqCst);
                        let (min_v, lat_v) = match check_edge_version_gate(&headers, &r) {
                            Ok(v) => v,
                            Err(resp) => return resp,
                        };
                        r.do_dispatches.fetch_add(1, Ordering::SeqCst);
                        let mut g = r.inner.lock().unwrap();
                        if let Err(resp) = auth_bearer(&headers, &g) {
                            return attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref());
                        }
                        if let Some(krs) = body["key_records"].as_array() {
                            for kr in krs {
                                let kid = kr["key_id"].as_str().unwrap().to_string();
                                g.key_records.entry(kid.clone()).or_insert_with(|| {
                                    json!({
                                        "key_id": kid,
                                        "wrap_gen": kr["wrap_gen"].as_u64().unwrap_or(1),
                                        "key_record_b64": kr["key_record_b64"],
                                        "created_at_ms": 1_795_000_000_000i64,
                                    })
                                });
                            }
                        }
                        if let Some(km) = body["key_material"].as_object() {
                            if let Some(kr) = km.get("keyring") {
                                g.keyring = Some(kr.clone());
                            }
                            if let Some(vh) = km.get("vault_header") {
                                g.vault_header = Some(vh.clone());
                            }
                            if let Some(ck) = km.get("clip_key") {
                                g.clip_key = Some(ck.clone());
                            }
                        }
                        let ck_gen = g
                            .clip_key
                            .as_ref()
                            .and_then(|v| v["gen"].as_i64())
                            .unwrap_or(1);
                        let resp = Json(json!({
                            "ok": true,
                            "key_material_gens": { "clip_key": ck_gen },
                        }))
                        .into_response();
                        attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref())
                    }
                }
            }),
        )
        .route(
            "/v1/snapshots/state",
            put({
                let r = relay.clone();
                move |headers: HeaderMap| {
                    let r = r.clone();
                    async move {
                        r.http_hits.fetch_add(1, Ordering::SeqCst);
                        let (min_v, lat_v) = match check_edge_version_gate(&headers, &r) {
                            Ok(v) => v,
                            Err(resp) => return resp,
                        };
                        r.do_dispatches.fetch_add(1, Ordering::SeqCst);
                        let g = r.inner.lock().unwrap();
                        if let Err(resp) = auth_bearer(&headers, &g) {
                            return attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref());
                        }
                        let resp = Json(json!({ "ok": true })).into_response();
                        attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref())
                    }
                }
            }),
        )
        .route(
            "/v1/clip",
            get({
                let r = relay.clone();
                move |headers: HeaderMap| {
                    let r = r.clone();
                    async move {
                        r.http_hits.fetch_add(1, Ordering::SeqCst);
                        let (min_v, lat_v) = match check_edge_version_gate(&headers, &r) {
                            Ok(v) => v,
                            Err(resp) => return resp,
                        };
                        r.do_dispatches.fetch_add(1, Ordering::SeqCst);
                        let g = r.inner.lock().unwrap();
                        if let Err(resp) = auth_bearer(&headers, &g) {
                            return attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref());
                        }
                        let resp = Json(json!({
                            "ok": true,
                            "items": [],
                            "has_more": false,
                            "next_since_id": null,
                        }))
                        .into_response();
                        attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref())
                    }
                }
            }),
        )
        .route(
            "/v1/devices",
            get({
                let r = relay.clone();
                move |headers: HeaderMap| {
                    let r = r.clone();
                    async move {
                        r.http_hits.fetch_add(1, Ordering::SeqCst);
                        let (min_v, lat_v) = match check_edge_version_gate(&headers, &r) {
                            Ok(v) => v,
                            Err(resp) => return resp,
                        };
                        r.do_dispatches.fetch_add(1, Ordering::SeqCst);
                        let g = r.inner.lock().unwrap();
                        if let Err(resp) = auth_bearer(&headers, &g) {
                            return attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref());
                        }
                        let devs: Vec<Value> = g
                            .devices
                            .values()
                            .map(|d| {
                                json!({
                                    "device_id": d.device_id,
                                    "device_name": d.device_name,
                                    "scope": d.scope,
                                    "status": "active",
                                    "last_pulled_seq": 0,
                                    "last_seen_at_ms": d.created_at_ms,
                                    "created_at_ms": d.created_at_ms,
                                    "claimed_at_ms": d.created_at_ms,
                                    "revoked_at_ms": null,
                                    "online": true,
                                })
                            })
                            .collect();
                        let resp = Json(json!({ "ok": true, "devices": devs })).into_response();
                        attach_version_headers(resp, min_v.as_deref(), lat_v.as_deref())
                    }
                }
            }),
        )
        .route(
            "/v1/sync/ws",
            get({
                let r = relay.clone();
                move |headers: HeaderMap, ws: WebSocketUpgrade| {
                    let r = r.clone();
                    async move {
                        r.ws_hits.fetch_add(1, Ordering::SeqCst);
                        if let Err(resp) = check_edge_version_gate(&headers, &r) {
                            return resp;
                        }
                        r.do_dispatches.fetch_add(1, Ordering::SeqCst);
                        {
                            let g = r.inner.lock().unwrap();
                            if let Err(resp) = auth_bearer(&headers, &g) {
                                return resp;
                            }
                        }
                        ws.on_upgrade(|socket| async move {
                            let (mut sender, mut receiver) = socket.split();
                            while let Some(Ok(msg)) = receiver.next().await {
                                if let axum::extract::ws::Message::Text(txt) = msg {
                                    if txt.as_str() == "ping" {
                                        let _ = sender
                                            .send(axum::extract::ws::Message::Text("pong".into()))
                                            .await;
                                    }
                                }
                            }
                        })
                    }
                }
            }),
        )
}

async fn exchange_local_cookie(dir: &Path, port: u16) -> String {
    let dir_uds = dir.to_path_buf();
    let ticket_url = tokio::task::spawn_blocking(move || {
        try_send_ipc(&dir_uds, &LocalIpcRequest::OpenTicket, Duration::from_secs(3))
    })
    .await
    .unwrap()
    .unwrap()
    .expect("daemon IPC")
    .url
    .unwrap();
    let base_localhost = format!("http://localhost:{port}");
    let ticket_path = ticket_url.strip_prefix(&base_localhost).unwrap();
    let ex_res = raw_http_client()
        .get(format!("http://127.0.0.1:{port}{ticket_path}"))
        .header(HOST, format!("localhost:{port}"))
        .send()
        .await
        .unwrap();
    assert_eq!(ex_res.status(), StatusCode::SEE_OTHER);
    ex_res
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

#[test]
fn d13_fresh_uninitialized_dir_version_json_creates_zero_db_and_help_upgrade_documents_flows() {
    let parent = temp_dir("fresh_version_parent");
    let uninit_data_dir = parent.join("never_initialized_vault");
    assert!(!uninit_data_dir.exists());

    let (code, stdout, stderr) = run_cli(&uninit_data_dir, &["version", "--json"]);
    assert_eq!(code, 0, "mynote version --json failed: stderr={stderr}");
    assert!(
        !uninit_data_dir.exists() && !uninit_data_dir.join("mynote.db").exists(),
        "mynote version --json MUST NOT create data_dir or mynote.db on an uninitialized machine"
    );

    let env: Value = serde_json::from_str(stdout.trim()).expect("valid JSON envelope");
    assert_eq!(env["ok"], Value::Bool(true));
    assert_eq!(env["meta"]["sync_state"], "unconfigured");
    assert_eq!(env["data"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(env["data"]["platform"], std::env::consts::OS);
    assert_eq!(env["data"]["arch"], std::env::consts::ARCH);
    assert!(env["data"]["daemon_version"].is_null());
    assert_eq!(env["data"]["daemon_version_mismatch"], Value::Bool(false));
    assert!(env["data"]["latest_client_version"].is_null());
    assert!(env["data"]["min_client_version"].is_null());
    assert_eq!(env["data"]["update_available"], Value::Bool(false));
    assert_eq!(env["data"]["upgrade_required"], Value::Bool(false));
    assert!(!env["data"]["upgrade_command"].as_str().unwrap_or("").is_empty());

    // Human mode also creates zero files/dirs
    let (h_code, h_stdout, _) = run_cli(&uninit_data_dir, &["version"]);
    assert_eq!(h_code, 0);
    assert!(h_stdout.contains(env!("CARGO_PKG_VERSION")));
    assert!(!uninit_data_dir.exists());

    // Verify `mynote help upgrade` documents package managers, scripts, 426 pause/resume, and VACUUM INTO
    let (u_code, u_stdout, _) = run_cli(&uninit_data_dir, &["help", "upgrade"]);
    assert_eq!(u_code, 0);
    assert!(u_stdout.contains("brew upgrade gray0128/tap/mynote"));
    assert!(u_stdout.contains("deploy/install.sh"));
    assert!(u_stdout.contains("upgrade.ps1"));
    assert!(u_stdout.contains("CLIENT_UPGRADE_REQUIRED"));
    assert!(u_stdout.contains("VACUUM INTO"));
    assert!(!uninit_data_dir.exists());

    let _ = std::fs::remove_dir_all(&parent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn d13_edge_426_gate_header_piggyback_circuit_breaker_token_preservation_and_self_healing() {
    let relay = SharedD13Relay {
        inner: Arc::new(Mutex::new(MockD13State {
            bootstrap_token: "boot-d13-secret".into(),
            epoch: JournalEpoch::from_random_bytes([0x71; 16]).to_string(),
            min_client_version: Some("0.1.0".into()),
            latest_client_version: Some("99.0.0".into()),
            devices: BTreeMap::new(),
            keyring: None,
            vault_header: None,
            clip_key: None,
            key_records: BTreeMap::new(),
            ops: Vec::new(),
            seen_client_versions: Vec::new(),
        })),
        http_hits: Arc::new(AtomicUsize::new(0)),
        ws_hits: Arc::new(AtomicUsize::new(0)),
        edge_426_rejections: Arc::new(AtomicUsize::new(0)),
        do_dispatches: Arc::new(AtomicUsize::new(0)),
    };

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_port = listener.local_addr().unwrap().port();
    let relay_url = format!("http://127.0.0.1:{relay_port}");
    let app = build_mock_d13_router(relay.clone());
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = temp_dir("desktop_d13");

    // 1. Seed initial local note block & bootstrap credentials against relay.
    let (initial_block_id, original_token) = {
        let mut store = LocalStore::open(&dir).unwrap();
        let rec = store
            .add_block(
                "scratch",
                "precious note before D13 version negotiation",
                Some("markdown"),
                None,
                "human",
                None,
            )
            .unwrap();
        RelayClient::bootstrap_device(&relay_url, "boot-d13-secret", &store, "macbook-d13", false)
            .await
            .expect("bootstrap_device must succeed");
        let tok = store.load_credentials().unwrap().unwrap().device_token.clone();
        (rec.block_id, tok)
    };

    // 2. Start desktop daemon with cloud sync enabled; verify normal 200 piggybacks `99.0.0`!
    let daemon = start_daemon(DaemonConfig {
        data_dir: dir.clone(),
        port: 0,
        enable_cloud_sync: true,
    })
    .await
    .expect("start_daemon");
    let port = daemon.port;
    let host_hdr = format!("localhost:{port}");
    let origin_hdr = format!("http://localhost:{port}");
    let cookie = exchange_local_cookie(&dir, port).await;
    let http = raw_http_client();

    // Ensure initial sync round completed cleanly
    daemon.state.run_cloud_sync_now().await.expect("initial sync 200");
    // Wait briefly so Cloud WS handshake also hits the mock relay
    let ws_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < ws_deadline && relay.ws_hits.load(Ordering::SeqCst) == 0 {
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    assert!(
        relay.ws_hits.load(Ordering::SeqCst) >= 1,
        "Cloud WS must connect and send x-mynote-client-version"
    );

    // Every HTTP and WS request recorded at the mock edge MUST carry x-mynote-client-version == CARGO_PKG_VERSION
    {
        let g = relay.inner.lock().unwrap();
        assert!(!g.seen_client_versions.is_empty());
        for seen in &g.seen_client_versions {
            assert_eq!(
                seen.as_deref(),
                Some(env!("CARGO_PKG_VERSION")),
                "every HTTP and Cloud WS request must carry x-mynote-client-version"
            );
        }
    }

    // Check `/v1/local/bootstrap`, `/v1/local/sync/status`, `GET /v1/local/devices`, `sync status --json`, `version --json`
    let boot_json: Value = http
        .get(format!("http://127.0.0.1:{port}/v1/local/bootstrap"))
        .header(HOST, &host_hdr)
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(boot_json["ok"], true);
    assert_eq!(boot_json["data"]["platform"], std::env::consts::OS);
    assert_eq!(boot_json["data"]["latest_client_version"], "99.0.0");
    assert_eq!(boot_json["data"]["min_client_version"], "0.1.0");
    assert_eq!(boot_json["data"]["update_available"], true);
    assert_eq!(boot_json["data"]["upgrade_required"], false);
    assert_eq!(boot_json["data"]["sync_status"]["sync_state"], "synced");
    assert_eq!(
        boot_json["data"]["sync_status"]["latest_client_version"],
        "99.0.0"
    );
    assert_eq!(boot_json["data"]["sync_status"]["update_available"], true);

    let devs_json: Value = http
        .get(format!("http://127.0.0.1:{port}/v1/local/devices"))
        .header(HOST, &host_hdr)
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(devs_json["ok"], true);
    assert_eq!(devs_json["data"]["platform"], std::env::consts::OS);
    assert_eq!(devs_json["data"]["latest_client_version"], "99.0.0");
    assert_eq!(devs_json["data"]["update_available"], true);
    assert_eq!(devs_json["data"]["upgrade_required"], false);

    let dir_for_cli = dir.clone();
    let (st_code, st_out, _) =
        tokio::task::spawn_blocking(move || run_cli(&dir_for_cli, &["sync", "status", "--json"]))
            .await
            .unwrap();
    assert_eq!(st_code, 0);
    let st_val: Value = serde_json::from_str(st_out.trim()).unwrap();
    assert_eq!(st_val["data"]["latest_client_version"], "99.0.0");
    assert_eq!(st_val["data"]["min_client_version"], "0.1.0");
    assert_eq!(st_val["data"]["update_available"], true);
    assert!(
        st_val["data"].get("upgrade_required").is_none(),
        "upgrade_required=false must be omitted via skip_serializing_if"
    );

    let dir_for_ver = dir.clone();
    let (ver_code, ver_out, _) =
        tokio::task::spawn_blocking(move || run_cli(&dir_for_ver, &["version", "--json"]))
            .await
            .unwrap();
    assert_eq!(ver_code, 0);
    let ver_val: Value = serde_json::from_str(ver_out.trim()).unwrap();
    assert_eq!(ver_val["data"]["daemon_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(ver_val["data"]["daemon_version_mismatch"], false);
    assert_eq!(ver_val["data"]["latest_client_version"], "99.0.0");
    assert_eq!(ver_val["data"]["update_available"], true);
    assert_eq!(ver_val["data"]["upgrade_required"], false);

    // 3. Operator raises MIN_CLIENT_VERSION = "0.7.0", LATEST_CLIENT_VERSION = "0.7.2" -> Edge returns 426 (0 DO wakeups!)
    let mut local_ws_rx = daemon.state.ws_tx.subscribe();
    {
        let mut g = relay.inner.lock().unwrap();
        g.min_client_version = Some("0.7.0".into());
        g.latest_client_version = Some("0.7.2".into());
    }
    let dispatches_before_426 = relay.do_dispatches.load(Ordering::SeqCst);

    let sync_426_resp = http
        .post(format!("http://127.0.0.1:{port}/v1/local/sync/now"))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(sync_426_resp.status(), StatusCode::UPGRADE_REQUIRED);
    let sync_426_json: Value = sync_426_resp.json().await.unwrap();
    assert_eq!(sync_426_json["ok"], false);
    assert_eq!(sync_426_json["error"]["code"], "CLIENT_UPGRADE_REQUIRED");
    assert_eq!(sync_426_json["error"]["retryable"], false);
    assert_eq!(sync_426_json["error"]["details"]["min_version"], "0.7.0");
    assert_eq!(sync_426_json["error"]["details"]["latest_version"], "0.7.2");
    assert_eq!(
        relay.do_dispatches.load(Ordering::SeqCst),
        dispatches_before_426,
        "426 edge gate MUST reject with zero DO dispatches"
    );
    assert!(relay.edge_426_rejections.load(Ordering::SeqCst) >= 1);

    // Verify local WS received `sync_status` (state = "upgrade_required") and `alert` (code = "CLIENT_UPGRADE_REQUIRED")
    let mut saw_upgrade_status = false;
    let mut saw_upgrade_alert = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline && (!saw_upgrade_status || !saw_upgrade_alert) {
        if let Ok(Ok(raw)) = tokio::time::timeout(Duration::from_millis(100), local_ws_rx.recv()).await {
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                if v["type"] == "sync_status" && v["state"] == "upgrade_required" {
                    assert_eq!(v["min_client_version"], "0.7.0");
                    assert_eq!(v["latest_client_version"], "0.7.2");
                    assert_eq!(v["upgrade_required"], true);
                    assert_eq!(v["update_available"], true);
                    saw_upgrade_status = true;
                }
                if v["type"] == "alert" && v["code"] == "CLIENT_UPGRADE_REQUIRED" {
                    assert_eq!(v["details"]["min_version"], "0.7.0");
                    assert_eq!(v["details"]["latest_version"], "0.7.2");
                    saw_upgrade_alert = true;
                }
            }
        }
    }
    assert!(
        saw_upgrade_status,
        "expected WS sync_status state=upgrade_required"
    );
    assert!(
        saw_upgrade_alert,
        "expected WS alert code=CLIENT_UPGRADE_REQUIRED"
    );

    // 4. Write a new local block while gated -> 100% of blocks stay intact, `device_token` is NEVER erased,
    //    `sync_state` stays `"upgrade_required"`, and background loops + Cloud WS make ZERO requests!
    let offline_block_id = {
        let mut store = daemon.state.store.lock().unwrap();
        assert_eq!(
            store.load_credentials().unwrap().unwrap().device_token,
            original_token,
            "426 CLIENT_UPGRADE_REQUIRED must NEVER erase device_token"
        );
        let b0 = store.get_block(&initial_block_id).unwrap();
        assert_eq!(
            b0.content.as_deref(),
            Some("precious note before D13 version negotiation")
        );
        let rec2 = store
            .add_block(
                "scratch",
                "offline note written during 426 upgrade pause",
                Some("markdown"),
                None,
                "human",
                None,
            )
            .unwrap();
        assert_eq!(store.sync_state_label(), "upgrade_required");
        rec2.block_id
    };

    tokio::time::sleep(Duration::from_millis(120)).await;
    let http_hits_paused = relay.http_hits.load(Ordering::SeqCst);
    let ws_hits_paused = relay.ws_hits.load(Ordering::SeqCst);

    assert!(!daemon.state.has_active_cloud_credentials());
    daemon.state.sync_notify.notify_one();
    let _ = daemon.state.pull_cloud_clips(false).await.unwrap();
    daemon.state.prefetch_uncached_clip_blobs().await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    assert_eq!(
        relay.http_hits.load(Ordering::SeqCst),
        http_hits_paused,
        "upgrade_required circuit-breaker must halt background sync_notify and clip polling"
    );
    assert_eq!(
        relay.ws_hits.load(Ordering::SeqCst),
        ws_hits_paused,
        "upgrade_required circuit-breaker must halt Cloud WS reconnects"
    );

    // 5a. Simulate binary upgrade (`clear_satisfied_upgrade_gate("0.7.0")`): clears gate immediately while keeping `device_token`.
    {
        let store = daemon.state.store.lock().unwrap();
        assert!(store.clear_satisfied_upgrade_gate("0.7.0").unwrap());
        assert!(store.is_upgrade_required().is_none());
        assert_eq!(
            store.load_credentials().unwrap().unwrap().device_token,
            original_token
        );
        // Re-arm gate once more so we also prove live relay rollback healing end-to-end!
        store.mark_upgrade_required(Some("0.7.0")).unwrap();
        assert_eq!(store.sync_state_label(), "upgrade_required");
    }

    // 5b. Relay lowers `MIN_CLIENT_VERSION` back to `"0.5.0"` -> explicit sync (`mynote sync push --json`)
    //     heals `"upgrade_required"` -> `"synced"` using the preserved `device_token` with ZERO re-pairing,
    //     pushes both blocks to relay, and re-connects Cloud WS!
    {
        let mut g = relay.inner.lock().unwrap();
        g.min_client_version = Some("0.5.0".into());
        g.latest_client_version = Some("0.6.0".into());
    }
    let dir_for_push = dir.clone();
    let (push_code, push_out, push_err) =
        tokio::task::spawn_blocking(move || run_cli(&dir_for_push, &["sync", "push", "--json"]))
            .await
            .unwrap();
    assert_eq!(
        push_code, 0,
        "sync push after gate cleared must succeed without re-pairing: stderr={push_err} stdout={push_out}"
    );
    let push_val: Value = serde_json::from_str(push_out.trim()).unwrap();
    assert_eq!(push_val["ok"], true);
    assert_eq!(push_val["data"]["sync_state"], "synced");
    assert_eq!(push_val["data"]["pending_ops"], 0);

    {
        let store = daemon.state.store.lock().unwrap();
        assert!(store.is_upgrade_required().is_none());
        assert!(!store.is_update_available());
        assert_eq!(store.sync_state_label(), "synced");
        assert_eq!(
            store.load_credentials().unwrap().unwrap().device_token,
            original_token
        );
        assert_eq!(
            store.get_block(&offline_block_id).unwrap().content.as_deref(),
            Some("offline note written during 426 upgrade pause")
        );
    }
    // Verify relay received all ops (scratch buffer + 2 blocks = 3 ops)
    assert_eq!(relay.inner.lock().unwrap().ops.len(), 3);

    daemon.shutdown();
    tokio::time::sleep(Duration::from_millis(80)).await;
    let _ = std::fs::remove_file(mynote_cli::local_ipc::socket_path_for(&dir));

    // 6. Also verify standalone offline CLI `mynote sync pull --json` (when daemon is NOT running)
    //    persists `mark_upgrade_required` on 426 without erasing `device_token`, and reopening after
    //    `clear_satisfied_upgrade_gate("0.7.0")` heals automatically!
    {
        let mut g = relay.inner.lock().unwrap();
        g.min_client_version = Some("0.7.0".into());
        g.latest_client_version = Some("0.7.0".into());
    }
    let dir_cli_426 = dir.clone();
    let (cli_426_code, cli_426_out, _) =
        tokio::task::spawn_blocking(move || run_cli(&dir_cli_426, &["sync", "pull", "--json"]))
            .await
            .unwrap();
    assert_eq!(
        cli_426_code,
        ErrorCode::ClientUpgradeRequired.exit_code(),
        "expected exit code 6 on 426, got {cli_426_code}: {cli_426_out}"
    );
    let cli_426_val: Value = serde_json::from_str(cli_426_out.trim()).unwrap();
    assert_eq!(cli_426_val["error"]["code"], "CLIENT_UPGRADE_REQUIRED");
    assert_eq!(cli_426_val["meta"]["sync_state"], "upgrade_required");

    {
        let reopened = LocalStore::open(&dir).unwrap();
        assert_eq!(reopened.is_upgrade_required().as_deref(), Some("0.7.0"));
        assert_eq!(
            reopened.load_credentials().unwrap().unwrap().device_token,
            original_token,
            "CLI 426 must NEVER erase device_token"
        );
        assert!(reopened.clear_satisfied_upgrade_gate("0.7.0").unwrap());
        assert_eq!(reopened.sync_state_label(), "synced");
    }

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}
