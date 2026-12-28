use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use futures_util::StreamExt;
use mynote_cli::daemon::{start_daemon, DaemonConfig};
use mynote_cli::local_ipc::{try_send_ipc, ApplyMeta, ApplyRequest, LocalIpcRequest};
use mynote_cli::sync_client::RelayClient;
use mynote_core::crypto::encrypt_mnb1;
use mynote_core::error::ErrorCode;
use mynote_core::ids::{BlockId, DeviceId, JournalEpoch, KeyId, MonotonicUlidGen, OpId, Ulid, VkekKid};
use mynote_core::model::KeyRecordRow;
use mynote_core::sim::SimRelay;
use mynote_core::sync::{PushOpDto, PushRequestDto};
use mynote_core::vault::{create_vault_header, unlock_vault_with_passphrase};
use mynote_store::{LocalStore, Tier2OpInput};
use reqwest::header::{COOKIE, HOST, ORIGIN};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use zeroize::Zeroizing;

fn temp_dir(tag: &str) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let p = std::env::temp_dir().join(format!("mynote_daemon_blk_move_{tag}_{ts}"));
    let _ = std::fs::remove_dir_all(&p);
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

async fn read_ws_until(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    pred: impl Fn(&Value) -> bool,
) -> Value {
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(msg) = ws.next().await {
            if let Ok(Message::Text(txt)) = msg {
                if let Ok(val) = serde_json::from_str::<Value>(&txt) {
                    if pred(&val) {
                        return val;
                    }
                }
            }
        }
        panic!("ws closed before matching frame");
    })
    .await
    .expect("timed out waiting for matching ws frame")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn patch_and_ipc_move_block_broadcast_order_and_buffer_counts_and_keep_tier2_locked() {
    let dir = temp_dir("ws_move");

    // Seed a locked Tier 2 block directly in LocalStore before starting daemon.
    let (target_buf_id, t2_blk_id) = {
        let mut store = LocalStore::open(&dir).unwrap();
        let target = store.create_buffer("target", None, "human").unwrap();
        let rpk = store.recovery_pk().unwrap();
        let vkid = VkekKid::from_ulid(Ulid::from_parts(1_720_000_000_000, [0x31; 10]));
        let vh = create_vault_header(
            b"daemon-move-pass",
            &rpk,
            vkid,
            &[0x66; 32],
            [0x32; 16],
            [0x33; 24],
            [0x34; 32],
            [0x35; 24],
            1_720_000_000_000,
        )
        .unwrap();
        let unlocked = unlock_vault_with_passphrase(b"daemon-move-pass", &vh).unwrap();
        store
            .put_vault_header(vh.updated_at_ms, &rmp_serde::to_vec_named(&vh).unwrap())
            .unwrap();
        let mut ugen = MonotonicUlidGen::new();
        let t2_blk = BlockId::from_ulid(ugen.next(1_795_600_200_000, [0x41; 10]));
        let t2_op = OpId::from_ulid(ugen.next(1_795_600_200_001, [0x42; 10]));
        let t2_kid = KeyId::from_ulid(ugen.next(1_795_600_200_002, [0x43; 10]));
        let t2_bdek = Zeroizing::new([0x99; 32]);
        let t2_mnb1 = encrypt_mnb1(
            t2_blk.as_bytes(),
            t2_op,
            t2_kid,
            &t2_bdek,
            "DAEMON_TIER2_SECRET_ZERO_LEAK",
            [0x44; 24],
        )
        .unwrap();
        let t2_mnw1 = unlocked.wrap_bdek(t2_kid, t2_blk, &t2_bdek, [0x45; 24]).unwrap();
        store
            .add_tier2_block(
                &t2_blk.to_string(),
                Tier2OpInput {
                    op_id: &t2_op.to_string(),
                    key_id: &t2_kid.to_string(),
                    mnb1: &t2_mnb1,
                    mnw1: Some(&t2_mnw1),
                },
                "scratch",
                "markdown",
                None,
                Some("Secret hint"),
                "human",
            )
            .unwrap();
        (target.id, t2_blk.to_string())
    };

    let daemon = start_daemon(DaemonConfig {
        data_dir: dir.clone(),
        port: 0,
        enable_cloud_sync: false,
    })
    .await
    .expect("start daemon");
    let port = daemon.port;
    let base_ip = format!("http://127.0.0.1:{port}");
    let host_hdr = format!("localhost:{port}");
    let origin_hdr = format!("http://localhost:{port}");
    let client = raw_http_client();

    // Authenticate via UDS OpenTicket -> session cookie
    let dir_uds = dir.clone();
    let ticket_resp = tokio::task::spawn_blocking(move || {
        try_send_ipc(&dir_uds, &LocalIpcRequest::OpenTicket, Duration::from_secs(3))
    })
    .await
    .unwrap()
    .unwrap()
    .unwrap();
    let ticket_url = ticket_resp.url.unwrap();
    let ticket_ip = ticket_url.replace(&origin_hdr, &base_ip);
    let exch = client
        .get(&ticket_ip)
        .header(HOST, &host_hdr)
        .send()
        .await
        .unwrap();
    let cookie = exch
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    // Open live WS
    let mut ws_req = format!("ws://127.0.0.1:{port}/v1/local/ws")
        .into_client_request()
        .unwrap();
    ws_req.headers_mut().insert(HOST, host_hdr.parse().unwrap());
    ws_req.headers_mut().insert(ORIGIN, origin_hdr.parse().unwrap());
    ws_req.headers_mut().insert(COOKIE, cookie.parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req).await.unwrap();

    // Create two Tier 1 blocks in scratch
    let create_b1: Value = client
        .post(format!("{base_ip}/v1/local/blocks"))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie)
        .json(&json!({ "buffer_id": "scratch", "lang": "markdown", "content": "one" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let b1 = create_b1["data"]["id"].as_str().unwrap().to_string();

    let create_b2: Value = client
        .post(format!("{base_ip}/v1/local/blocks"))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie)
        .json(&json!({ "buffer_id": "scratch", "lang": "markdown", "content": "two" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let b2 = create_b2["data"]["id"].as_str().unwrap().to_string();

    // 1. Reorder b2 before b1 over HTTP PATCH
    let patch_reorder: Value = client
        .patch(format!("{base_ip}/v1/local/blocks/{b2}"))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie)
        .json(&json!({ "before_id": b1, "actor": "human" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(patch_reorder["ok"], true);
    let reorder_frame = read_ws_until(&mut ws, |v| {
        v["type"] == "blocks_changed"
            && v["upserted"]
                .as_array()
                .is_some_and(|arr| arr.iter().any(|item| item["id"] == b2))
    })
    .await;
    assert_eq!(reorder_frame["upserted"][0]["id"], b2);

    // 2. Move b1 to target buffer -> must broadcast BOTH buffers_changed (updated block_count) and blocks_changed
    let patch_move: Value = client
        .patch(format!("{base_ip}/v1/local/blocks/{b1}"))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie)
        .json(&json!({ "buffer_id": target_buf_id, "actor": "human" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(patch_move["ok"], true);
    assert_eq!(patch_move["data"]["buffer_id"], target_buf_id);

    let bufs_frame = read_ws_until(&mut ws, |v| {
        v["type"] == "buffers_changed"
            && v["upserted"].as_array().is_some_and(|arr| {
                arr.iter()
                    .any(|b| b["id"] == target_buf_id && b["block_count"] == 1)
                    && arr
                        .iter()
                        .any(|b| b["name"] == "scratch" && b["block_count"] == 2)
            })
    })
    .await;
    assert_eq!(bufs_frame["type"], "buffers_changed");

    let blk_move_frame = read_ws_until(&mut ws, |v| {
        v["type"] == "blocks_changed"
            && v["upserted"].as_array().is_some_and(|arr| {
                arr.iter()
                    .any(|item| item["id"] == b1 && item["buffer_id"] == target_buf_id)
            })
    })
    .await;
    assert_eq!(blk_move_frame["upserted"][0]["buffer_id"], target_buf_id);

    // 3. Move locked Tier 2 block across buffers over HTTP PATCH (zero plaintext exposure)
    let move_t2: Value = client
        .patch(format!("{base_ip}/v1/local/blocks/{t2_blk_id}"))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie)
        .json(&json!({ "buffer_id": target_buf_id, "before_id": b1, "actor": "human" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(move_t2["ok"], true);
    assert_eq!(move_t2["data"]["buffer_id"], target_buf_id);
    assert_eq!(move_t2["data"]["is_locked"], true);
    assert!(move_t2["data"]["content"].is_null());
    assert!(!move_t2.to_string().contains("DAEMON_TIER2_SECRET_ZERO_LEAK"));

    let bufs_frame_2 = read_ws_until(&mut ws, |v| {
        v["type"] == "buffers_changed"
            && v["upserted"].as_array().is_some_and(|arr| {
                arr.iter()
                    .any(|b| b["id"] == target_buf_id && b["block_count"] == 2)
                    && arr
                        .iter()
                        .any(|b| b["name"] == "scratch" && b["block_count"] == 1)
            })
    })
    .await;
    assert_eq!(bufs_frame_2["type"], "buffers_changed");

    // 4. Move b2 across buffers via LocalIpc ApplyRequest::MoveBlock -> also broadcasts buffers_changed
    let dir_ipc = dir.clone();
    let b2_ipc = b2.clone();
    let t_ipc = target_buf_id.clone();
    let ipc_resp = tokio::task::spawn_blocking(move || {
        try_send_ipc(
            &dir_ipc,
            &LocalIpcRequest::Apply {
                meta: ApplyMeta {
                    actor: "human".to_string(),
                    idempotency_key: None,
                    allow_empty: false,
                    force: false,
                },
                request: ApplyRequest::MoveBlock {
                    id: b2_ipc,
                    to_buf: Some(t_ipc),
                    after_id: None,
                    before_id: None,
                    lang: None,
                },
            },
            Duration::from_secs(3),
        )
    })
    .await
    .unwrap()
    .unwrap()
    .unwrap();
    assert!(ipc_resp.ok);

    let bufs_frame_3 = read_ws_until(&mut ws, |v| {
        v["type"] == "buffers_changed"
            && v["upserted"].as_array().is_some_and(|arr| {
                arr.iter()
                    .any(|b| b["id"] == target_buf_id && b["block_count"] == 3)
                    && arr
                        .iter()
                        .any(|b| b["name"] == "scratch" && b["block_count"] == 0)
            })
    })
    .await;
    assert_eq!(bufs_frame_3["type"], "buffers_changed");

    drop(daemon);
    let _ = std::fs::remove_dir_all(&dir);
}

fn sha256_hex(input: &str) -> String {
    let mut h = Sha256::new();
    h.update(input.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

struct MiniDev {
    device_id: String,
    token_hash: String,
}

struct MiniPair {
    kind: String,
    scope: String,
    ciphertext_b64: String,
}

struct MiniRelay {
    bootstrap_token: String,
    relay: SimRelay,
    devices: BTreeMap<String, MiniDev>,
    pairings: BTreeMap<String, MiniPair>,
}

impl MiniRelay {
    fn auth(&self, headers: &HeaderMap) -> Option<&MiniDev> {
        let tok = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))?;
        let hash = sha256_hex(tok);
        self.devices.values().find(|d| d.token_hash == hash)
    }
}

async fn mini_bootstrap(
    State(st): State<Arc<Mutex<MiniRelay>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let mut g = st.lock().unwrap();
    let bearer = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("");
    if bearer != g.bootstrap_token {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let dev_id = body["device_id"].as_str().unwrap().to_string();
    g.devices.insert(
        dev_id.clone(),
        MiniDev {
            device_id: dev_id.clone(),
            token_hash: body["token_sha256_hex"].as_str().unwrap().to_string(),
        },
    );
    Json(
        json!({ "ok": true, "device_id": dev_id, "scope": "read-write", "epoch": g.relay.epoch.to_string() }),
    )
    .into_response()
}

async fn mini_devices_post(
    State(st): State<Arc<Mutex<MiniRelay>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let mut g = st.lock().unwrap();
    if g.auth(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let device_id = body["device_id"].as_str().unwrap().to_string();
    let pair_id = body["pair_id"].as_str().unwrap().to_string();
    let scope = body["scope"].as_str().unwrap_or("read-write").to_string();
    g.devices.insert(
        device_id.clone(),
        MiniDev {
            device_id: device_id.clone(),
            token_hash: body["token_sha256_hex"].as_str().unwrap().to_string(),
        },
    );
    g.pairings.insert(
        pair_id.clone(),
        MiniPair {
            kind: "add".into(),
            scope: scope.clone(),
            ciphertext_b64: body["ciphertext_b64"].as_str().unwrap().to_string(),
        },
    );
    Json(json!({ "ok": true, "device_id": device_id, "pair_id": pair_id, "scope": scope, "expires_at_ms": 9_999_999_999_999i64 }))
        .into_response()
}

async fn mini_pair_claim(State(st): State<Arc<Mutex<MiniRelay>>>, Json(body): Json<Value>) -> Response {
    let mut g = st.lock().unwrap();
    let pair_id = body["pair_id"].as_str().unwrap_or("");
    let Some(row) = g.pairings.remove(pair_id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    Json(json!({ "ok": true, "kind": row.kind, "scope": row.scope, "ciphertext_b64": row.ciphertext_b64 }))
        .into_response()
}

async fn mini_pull(
    State(st): State<Arc<Mutex<MiniRelay>>>,
    headers: HeaderMap,
    Query(q): Query<BTreeMap<String, String>>,
) -> Response {
    let g = st.lock().unwrap();
    if g.auth(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let since: i64 = q.get("since").and_then(|s| s.parse().ok()).unwrap_or(0);
    let limit: usize = q.get("limit").and_then(|s| s.parse().ok()).unwrap_or(500);
    let (epoch, ops, keys_digest, head_seq, has_more) = g.relay.handle_pull(since, limit);
    let b64 = base64::engine::general_purpose::STANDARD;
    let ops_json: Vec<Value> = ops
        .into_iter()
        .map(|o| {
            json!({
                "seq": o.seq,
                "op_id": o.op_id.to_string(),
                "key_id": o.key_id.map(|k| k.to_string()),
                "device_id": o.device_id.as_str(),
                "created_at": o.created_at,
                "envelope_b64": b64.encode(o.envelope),
            })
        })
        .collect();
    Json(json!({
        "ok": true,
        "epoch": epoch.to_string(),
        "ops": ops_json,
        "keys_digest": keys_digest,
        "head_seq": head_seq,
        "has_more": has_more,
    }))
    .into_response()
}

async fn mini_push(
    State(st): State<Arc<Mutex<MiniRelay>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let mut g = st.lock().unwrap();
    let Some(dev_id) = g.auth(&headers).map(|d| DeviceId::parse(&d.device_id).unwrap()) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let b64 = base64::engine::general_purpose::STANDARD;
    let req = PushRequestDto {
        expected_epoch: JournalEpoch::parse(body["expected_epoch"].as_str().unwrap()).unwrap(),
        seen_seq: body["seen_seq"].as_i64().unwrap_or(0),
        key_records: body["key_records"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| KeyRecordRow {
                key_id: KeyId::parse(k["key_id"].as_str().unwrap()).unwrap(),
                wrap_gen: k["wrap_gen"].as_u64().unwrap() as u32,
                key_record: Some(b64.decode(k["key_record_b64"].as_str().unwrap()).unwrap()),
                created_at_ms: 1_795_521_600_000,
            })
            .collect(),
        cancel_key_ids: vec![],
        ops: body["ops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| PushOpDto {
                op_id: OpId::parse(o["op_id"].as_str().unwrap()).unwrap(),
                device_id: DeviceId::parse(o["device_id"].as_str().unwrap()).unwrap(),
                key_id: o["key_id"].as_str().map(|s| KeyId::parse(s).unwrap()),
                envelope: b64.decode(o["envelope_b64"].as_str().unwrap()).unwrap(),
            })
            .collect(),
        shred_marks: vec![],
    };
    match g.relay.handle_push(&dev_id, &req, 1_795_521_600_000) {
        Ok(ok) => Json(json!({
            "ok": true,
            "epoch": ok.epoch.to_string(),
            "acked": ok.acked.into_iter().map(|a| json!({ "op_id": a.op_id.to_string(), "seq": a.seq })).collect::<Vec<_>>(),
            "shred_results": [],
            "head_seq": ok.head_seq,
        }))
        .into_response(),
        Err(err) if err.code == ErrorCode::CasMismatch => StatusCode::CONFLICT.into_response(),
        Err(_) => StatusCode::BAD_REQUEST.into_response(),
    }
}

async fn mini_keys_get(State(st): State<Arc<Mutex<MiniRelay>>>, headers: HeaderMap) -> Response {
    let g = st.lock().unwrap();
    if g.auth(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let b64 = base64::engine::general_purpose::STANDARD;
    let recs: Vec<Value> = g
        .relay
        .keys
        .records
        .values()
        .map(|r| {
            json!({
                "key_id": r.key_id.to_string(),
                "wrap_gen": r.wrap_gen,
                "key_record_b64": r.key_record.as_ref().map(|b| b64.encode(b)),
                "created_at_ms": r.created_at_ms,
            })
        })
        .collect();
    Json(json!({
        "ok": true,
        "keys_digest": g.relay.keys.digest(),
        "key_records": recs,
        "shred_marks": [],
        "key_material": {},
    }))
    .into_response()
}

async fn mini_keys_post(
    State(st): State<Arc<Mutex<MiniRelay>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let mut g = st.lock().unwrap();
    if g.auth(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let b64 = base64::engine::general_purpose::STANDARD;
    let records: Vec<KeyRecordRow> = body["key_records"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|k| KeyRecordRow {
            key_id: KeyId::parse(k["key_id"].as_str().unwrap()).unwrap(),
            wrap_gen: k["wrap_gen"].as_u64().unwrap() as u32,
            key_record: Some(b64.decode(k["key_record_b64"].as_str().unwrap()).unwrap()),
            created_at_ms: 1_795_521_600_000,
        })
        .collect();
    match g.relay.handle_keys_post(&records, None, None) {
        Ok(()) => Json(json!({ "ok": true, "keys_digest": g.relay.keys.digest() })).into_response(),
        Err(_) => StatusCode::CONFLICT.into_response(),
    }
}

async fn drain_ws_frames(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    wait_ms: u64,
) -> Vec<Value> {
    let mut out = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(wait_ms);
    while let Ok(Some(Ok(Message::Text(txt)))) = tokio::time::timeout_at(deadline, ws.next()).await {
        if let Ok(val) = serde_json::from_str::<Value>(&txt) {
            out.push(val);
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_pull_broadcasts_buffers_changed_before_blocks_changed_on_cross_buffer_move_only() {
    let dir_a = temp_dir("remote_a");
    let dir_b = temp_dir("remote_b");

    let relay_state = Arc::new(Mutex::new(MiniRelay {
        bootstrap_token: "tok-mini-relay".into(),
        relay: SimRelay::new(JournalEpoch::from_random_bytes([0x71; 16])),
        devices: BTreeMap::new(),
        pairings: BTreeMap::new(),
    }));
    let app = Router::new()
        .route("/v1/devices/bootstrap", post(mini_bootstrap))
        .route("/v1/devices", post(mini_devices_post))
        .route("/v1/devices/pair-claim", post(mini_pair_claim))
        .route("/v1/sync/pull", get(mini_pull))
        .route("/v1/sync/push", post(mini_push))
        .route("/v1/keys", get(mini_keys_get).post(mini_keys_post))
        .with_state(relay_state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // Peer A seeds two buffers + two blocks and pushes to mock relay.
    let mut store_a = LocalStore::open(&dir_a).unwrap();
    RelayClient::bootstrap_device(&relay_url, "tok-mini-relay", &store_a, "peer-a", false)
        .await
        .unwrap();
    let creds_a = store_a.load_credentials().unwrap().unwrap();
    let client_a = RelayClient::from_credentials(&creds_a).unwrap();
    let target = store_a.create_buffer("target", None, "human").unwrap();
    let b1 = store_a
        .add_block("scratch", "one", Some("markdown"), None, "human", None)
        .unwrap();
    let b2 = store_a
        .add_block("scratch", "two", Some("markdown"), None, "human", None)
        .unwrap();
    client_a.run_sync_round(&mut store_a, false).await.unwrap();

    // Pair Daemon B and perform initial sync.
    let pair = client_a
        .create_pairing_ticket("daemon-b", "read-write", store_a.current_smks_for_pairing(), None)
        .await
        .unwrap();
    RelayClient::claim_pairing_code(&pair.pairing_code, &dir_b)
        .await
        .unwrap();
    let daemon_b = start_daemon(DaemonConfig {
        data_dir: dir_b.clone(),
        port: 0,
        enable_cloud_sync: false,
    })
    .await
    .unwrap();
    daemon_b.state.run_cloud_sync_now().await.unwrap();

    // Connect live WS client to Daemon B.
    let port = daemon_b.port;
    let base_ip = format!("http://127.0.0.1:{port}");
    let host_hdr = format!("localhost:{port}");
    let origin_hdr = format!("http://localhost:{port}");
    let dir_uds = dir_b.clone();
    let ticket_url = tokio::task::spawn_blocking(move || {
        try_send_ipc(&dir_uds, &LocalIpcRequest::OpenTicket, Duration::from_secs(3))
    })
    .await
    .unwrap()
    .unwrap()
    .unwrap()
    .url
    .unwrap();
    let exch = raw_http_client()
        .get(ticket_url.replace(&origin_hdr, &base_ip))
        .header(HOST, &host_hdr)
        .send()
        .await
        .unwrap();
    let cookie = exch
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let mut ws_req = format!("ws://127.0.0.1:{port}/v1/local/ws")
        .into_client_request()
        .unwrap();
    ws_req.headers_mut().insert(HOST, host_hdr.parse().unwrap());
    ws_req.headers_mut().insert(ORIGIN, origin_hdr.parse().unwrap());
    ws_req.headers_mut().insert(COOKIE, cookie.parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req).await.unwrap();
    let _ = drain_ws_frames(&mut ws, 100).await;

    // 1. Remote cross-buffer SET_META move -> buffers_changed (updated counts) strictly BEFORE blocks_changed.
    store_a
        .move_block(&b1.block_id, Some(&target.id), None, None, None, "human")
        .unwrap();
    client_a.run_sync_round(&mut store_a, false).await.unwrap();
    daemon_b.state.run_cloud_sync_now().await.unwrap();

    let move_frames = drain_ws_frames(&mut ws, 250).await;
    let buf_idx = move_frames
        .iter()
        .position(|v| {
            v["type"] == "buffers_changed"
                && v["upserted"].as_array().is_some_and(|arr| {
                    arr.iter().any(|b| b["id"] == target.id && b["block_count"] == 1)
                        && arr
                            .iter()
                            .any(|b| b["name"] == "scratch" && b["block_count"] == 1)
                })
        })
        .expect("expected buffers_changed with updated counts on remote cross-buffer move");
    let blk_idx = move_frames
        .iter()
        .position(|v| {
            v["type"] == "blocks_changed"
                && v["upserted"].as_array().is_some_and(|arr| {
                    arr.iter()
                        .any(|item| item["id"] == b1.block_id && item["buffer_id"] == target.id)
                })
        })
        .expect("expected blocks_changed for remotely moved block");
    assert!(
        buf_idx < blk_idx,
        "buffers_changed ({buf_idx}) must precede blocks_changed ({blk_idx})"
    );

    // 2. Remote same-buffer reorder SET_META -> blocks_changed with updated position and NO buffers_changed.
    let b3 = store_a
        .add_block("scratch", "three", Some("markdown"), None, "human", None)
        .unwrap();
    client_a.run_sync_round(&mut store_a, false).await.unwrap();
    daemon_b.state.run_cloud_sync_now().await.unwrap();
    let _ = drain_ws_frames(&mut ws, 150).await;

    store_a
        .move_block(&b3.block_id, None, None, Some(&b2.block_id), None, "human")
        .unwrap();
    let expected_pos = store_a.get_block(&b3.block_id).unwrap().position;
    client_a.run_sync_round(&mut store_a, false).await.unwrap();
    daemon_b.state.run_cloud_sync_now().await.unwrap();

    let reorder_frames = drain_ws_frames(&mut ws, 250).await;
    assert!(
        !reorder_frames.iter().any(|v| v["type"] == "buffers_changed"),
        "same-buffer reorder must not emit spurious buffers_changed: {reorder_frames:?}"
    );
    assert!(reorder_frames.iter().any(|v| {
        v["type"] == "blocks_changed"
            && v["upserted"].as_array().is_some_and(|arr| {
                arr.iter()
                    .any(|item| item["id"] == b3.block_id && item["position"] == expected_pos)
            })
    }));

    drop(daemon_b);
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}
