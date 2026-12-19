//! Integration tests for `GET /v1/local/search` (Feature 3: Quick Capture / Search bar).
//!
//! Verifies:
//! 1. SEC-05 session cookie enforcement (`401` without cookie).
//! 2. Unlocked Tier-1 FTS5 prefix hits (including CJK and special operators like `:`, `AND`, `"`, `c++`).
//! 3. Strict exclusion of locked Tier-2 blocks (`is_locked = 1`) and trashed blocks.

use mynote_cli::daemon::{start_daemon, DaemonConfig};
use mynote_cli::local_ipc::{try_send_ipc, LocalIpcRequest};
use mynote_core::crypto::encrypt_mnb1;
use mynote_core::ids::{BlockId, KeyId, MonotonicUlidGen, OpId};
use mynote_store::{LocalStore, Tier2OpInput};
use reqwest::header::{COOKIE, HOST};
use reqwest::StatusCode;
use serde_json::Value;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn temp_dir(tag: &str) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let p = std::env::temp_dir().join(format!("mynote_tier1_search_{tag}_{ts}"));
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

fn lock_block_with_canary(store: &mut LocalStore, block_id: &str, expected_head: &str, canary: &str) {
    let mut ulid = MonotonicUlidGen::new();
    let base_ts = 1_764_446_300_000u64;
    let op_id = OpId::from_ulid(ulid.next(base_ts, [0x11; 10]));
    let key_id = KeyId::from_ulid(ulid.next(base_ts + 1, [0x22; 10]));
    let bdek = [0x33u8; 32];
    let blk_ulid = BlockId::parse(block_id).unwrap();
    let mnb1 = encrypt_mnb1(blk_ulid.as_bytes(), op_id, key_id, &bdek, canary, [0x44; 24]).unwrap();

    let mut fake_mnw1 = Vec::with_capacity(93);
    fake_mnw1.extend_from_slice(b"MNW1\x01");
    fake_mnw1.extend_from_slice(&[0x55; 16]);
    fake_mnw1.extend_from_slice(&[0x66; 24]);
    fake_mnw1.extend_from_slice(&[0x77; 48]);

    store
        .lock_block_tier2(
            block_id,
            Tier2OpInput {
                op_id: &op_id.to_string(),
                key_id: &key_id.to_string(),
                mnb1: &mnb1,
                mnw1: Some(&fake_mnw1),
            },
            &[expected_head.to_string()],
            None,
            Some("vault-canary"),
            604_800_000,
            "human",
        )
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_search_enforces_sec05_tier1_only_and_sanitizes_fts5() {
    let dir = temp_dir("sec05_fts");
    let mut store = LocalStore::open(&dir).expect("open store");
    let _buf = store.create_buffer("inbox", None, "human").ok();

    let r_open = store
        .add_block(
            "inbox",
            "AlphaNotebook 中文搜索关键字 foo:bar c++ \"quote\" AND extra",
            Some("markdown"),
            None,
            "human",
            None,
        )
        .expect("add tier1 block");
    let r_trash = store
        .add_block(
            "inbox",
            "TrashedNeedleShouldNotAppear",
            Some("markdown"),
            None,
            "human",
            None,
        )
        .expect("add trash block");
    store
        .delete_block(&r_trash.block_id, None, "human")
        .expect("trash block");

    let r_locked = store
        .add_block(
            "inbox",
            "PlaceholderBeforeLock",
            Some("markdown"),
            None,
            "human",
            None,
        )
        .expect("add block to lock");
    lock_block_with_canary(
        &mut store,
        &r_locked.block_id,
        &r_locked.op_id,
        "Tier2SecretCanary999",
    );
    drop(store);

    let daemon = start_daemon(DaemonConfig {
        data_dir: dir.clone(),
        port: 0,
        enable_cloud_sync: false,
    })
    .await
    .expect("start daemon");
    let port = daemon.port;
    let base_ip = format!("http://127.0.0.1:{port}");
    let base_localhost = format!("http://localhost:{port}");
    let client = raw_http_client();

    // 1. Unauthenticated request rejected (SEC-05).
    let unauth = client
        .get(format!("{base_ip}/v1/local/search?q=Alpha"))
        .header(HOST, format!("localhost:{port}"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // 2. Authenticate via UDS one-time ticket.
    let dir_uds = dir.clone();
    let ticket_resp = tokio::task::spawn_blocking(move || {
        try_send_ipc(&dir_uds, &LocalIpcRequest::OpenTicket, Duration::from_secs(3))
    })
    .await
    .unwrap()
    .unwrap()
    .expect("daemon UDS reachable");
    let ticket_url = ticket_resp.url.expect("ticket url");
    let ticket_path = ticket_url.strip_prefix(&base_localhost).unwrap();
    let ex_res = client
        .get(format!("{base_ip}{ticket_path}"))
        .header(HOST, format!("localhost:{port}"))
        .send()
        .await
        .unwrap();
    assert_eq!(ex_res.status(), StatusCode::SEE_OTHER);
    let cookie_pair = ex_res
        .headers()
        .get("set-cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let search = |q: &str| {
        let client = client.clone();
        let base_ip = base_ip.clone();
        let cookie_pair = cookie_pair.clone();
        let q = q.to_string();
        async move {
            let res = client
                .get(format!("{base_ip}/v1/local/search"))
                .query(&[("q", q)])
                .header(HOST, format!("localhost:{port}"))
                .header(COOKIE, &cookie_pair)
                .send()
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK);
            let body: Value = res.json().await.unwrap();
            assert_eq!(body["ok"], true, "unexpected envelope: {body}");
            body["data"].as_array().cloned().expect("data array")
        }
    };

    // 3. Prefix hit on unlocked Tier-1 block (ASCII & CJK & FTS5 operators).
    for query in ["Alpha", "中文搜索", "foo:bar AND c++ \"quote\""] {
        let hits = search(query).await;
        assert!(
            hits.iter()
                .any(|h| h["id"].as_str() == Some(r_open.block_id.as_str())),
            "expected hit for {query:?}, got {hits:?}"
        );
        assert!(
            hits.iter().all(|h| h["is_locked"].as_bool() == Some(false)),
            "locked block leaked for {query:?}: {hits:?}"
        );
    }

    // 4. Empty / punctuation-only queries return empty list cleanly without 500.
    for empty_q in ["", "   ", "\"\"\" () : * ---"] {
        assert!(search(empty_q).await.is_empty(), "expected empty for {empty_q:?}");
    }

    // 5. Trashed & locked Tier-2 blocks never appear in search hits.
    assert!(search("TrashedNeedleShouldNotAppear").await.is_empty());
    assert!(search("Tier2SecretCanary999").await.is_empty());
    assert!(search("PlaceholderBeforeLock").await.is_empty());
}
