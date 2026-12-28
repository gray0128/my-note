use futures_util::StreamExt;
use mynote_cli::daemon::{start_daemon, DaemonConfig};
use mynote_cli::local_ipc::{try_send_ipc, ApplyMeta, ApplyRequest, LocalIpcRequest};
use mynote_core::crypto::encrypt_mnb1;
use mynote_core::ids::{BlockId, KeyId, MonotonicUlidGen, OpId, Ulid, VkekKid};
use mynote_core::vault::{create_vault_header, unlock_vault_with_passphrase};
use mynote_store::{LocalStore, Tier2OpInput};
use reqwest::header::{COOKIE, HOST, ORIGIN};
use serde_json::{json, Value};
use std::path::PathBuf;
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
