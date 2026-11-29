//! M6-1 Desktop Device Lifecycle, `INV-MT-NO-SELF-LOCKOUT`, `confirm_nonce` (`428`),
//! CSP-safe local `<svg>` QR, and `F-MT-04` revoked desktop circuit-breaker integration tests.

use axum::extract::{Path as AxumPath, Query, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use mynote_cli::daemon::{start_daemon, DaemonConfig};
use mynote_cli::local_ipc::{try_send_ipc, LocalIpcRequest};
use mynote_cli::sync_client::{decode_pairing_code, sha256_hex, RelayClient};
use mynote_core::error::ErrorCode;
use mynote_core::ids::JournalEpoch;
use mynote_store::{ClipItemRow, LocalStore};
use reqwest::header::{AUTHORIZATION, COOKIE, HOST, ORIGIN};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::TcpListener;
use tokio::sync::broadcast;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_mynote")
}

fn temp_dir(tag: &str) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let p = std::env::temp_dir().join(format!("mynote_m6_1_{tag}_{ts}"));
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

#[derive(Clone, Debug)]
struct MockDev {
    device_id: String,
    device_name: String,
    scope: String,
    token_hash: String,
    created_at_ms: i64,
    claimed_at_ms: Option<i64>,
    revoked_at_ms: Option<i64>,
}

#[derive(Clone, Debug)]
struct MockTicket {
    device_id: String,
    kind: String,
    scope: String,
    ciphertext_b64: String,
    expires_at_ms: i64,
}

struct MockM6Relay {
    bootstrap_token: String,
    epoch: String,
    devices: BTreeMap<String, MockDev>,
    tickets: BTreeMap<String, MockTicket>,
    online_ids: BTreeMap<String, usize>,
    keyring: Option<Value>,
    clip_key: Option<Value>,
    key_records: Vec<Value>,
    ops: Vec<Value>,
    ws_kick_tx: broadcast::Sender<String>,
}

#[derive(Clone)]
struct SharedMock {
    inner: Arc<Mutex<MockM6Relay>>,
    http_hits: Arc<AtomicUsize>,
    ws_hits: Arc<AtomicUsize>,
}

fn auth_dev(headers: &HeaderMap, state: &MockM6Relay) -> Result<MockDev, (StatusCode, Value)> {
    let Some(raw) = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
    else {
        return Err((
            StatusCode::UNAUTHORIZED,
            json!({ "ok": false, "error": { "code": "AUTH_REQUIRED", "message": "missing token", "retryable": false } }),
        ));
    };
    let hash = sha256_hex(raw.trim());
    let Some(dev) = state.devices.values().find(|d| d.token_hash == hash).cloned() else {
        return Err((
            StatusCode::UNAUTHORIZED,
            json!({ "ok": false, "error": { "code": "AUTH_REQUIRED", "message": "unknown token", "retryable": false } }),
        ));
    };
    if dev.revoked_at_ms.is_some() {
        return Err((
            StatusCode::UNAUTHORIZED,
            json!({ "ok": false, "error": { "code": "DEVICE_REVOKED", "message": "device revoked", "retryable": false } }),
        ));
    }
    if dev.claimed_at_ms.is_none() {
        return Err((
            StatusCode::UNAUTHORIZED,
            json!({ "ok": false, "error": { "code": "AUTH_REQUIRED", "message": "unclaimed token", "retryable": false } }),
        ));
    }
    Ok(dev)
}

#[derive(Deserialize)]
struct DeleteQuery {
    confirm_self: Option<String>,
}

fn build_mock_m6_router(shared: SharedMock) -> Router {
    Router::new()
        .route(
            "/v1/devices/bootstrap",
            post({
                let s = shared.clone();
                move |headers: HeaderMap, Json(body): Json<Value>| {
                    let s = s.clone();
                    async move {
                        s.http_hits.fetch_add(1, Ordering::SeqCst);
                        let mut g = s.inner.lock().unwrap();
                        let tok = headers
                            .get(AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                            .and_then(|x| x.strip_prefix("Bearer "))
                            .unwrap_or("");
                        if tok != g.bootstrap_token {
                            return (
                                StatusCode::UNAUTHORIZED,
                                Json(json!({ "ok": false, "error": { "code": "AUTH_REQUIRED", "message": "bad bootstrap", "retryable": false } })),
                            )
                                .into_response();
                        }
                        let dev_id = body["device_id"].as_str().unwrap().to_string();
                        let dev_name = body["device_name"].as_str().unwrap_or("desktop").to_string();
                        let hash = body["token_sha256_hex"].as_str().unwrap().to_string();
                        let now = 1_795_000_000_000i64;
                        g.devices.insert(
                            dev_id.clone(),
                            MockDev {
                                device_id: dev_id.clone(),
                                device_name: dev_name,
                                scope: "read-write".into(),
                                token_hash: hash,
                                created_at_ms: now,
                                claimed_at_ms: Some(now),
                                revoked_at_ms: None,
                            },
                        );
                        Json(json!({
                            "ok": true,
                            "device_id": dev_id,
                            "scope": "read-write",
                            "epoch": g.epoch,
                        }))
                        .into_response()
                    }
                }
            }),
        )
        .route(
            "/v1/devices",
            get({
                let s = shared.clone();
                move |headers: HeaderMap| {
                    let s = s.clone();
                    async move {
                        s.http_hits.fetch_add(1, Ordering::SeqCst);
                        let g = s.inner.lock().unwrap();
                        let auth = match auth_dev(&headers, &g) {
                            Ok(d) => d,
                            Err((st, b)) => return (st, Json(b)).into_response(),
                        };
                        let mut list = Vec::new();
                        let mut active_count = 0usize;
                        for d in g.devices.values() {
                            let status = if d.revoked_at_ms.is_some() {
                                "revoked"
                            } else if d.claimed_at_ms.is_none() {
                                "pending_claim"
                            } else {
                                "active"
                            };
                            if d.revoked_at_ms.is_none() {
                                active_count += 1;
                            }
                            let pending_exp = g
                                .tickets
                                .values()
                                .filter(|t| t.device_id == d.device_id)
                                .map(|t| t.expires_at_ms)
                                .max();
                            let online = g.online_ids.get(&d.device_id).copied().unwrap_or(0) > 0;
                            list.push(json!({
                                "device_id": d.device_id,
                                "device_name": d.device_name,
                                "scope": d.scope,
                                "status": status,
                                "online": online,
                                "is_current": d.device_id == auth.device_id,
                                "pending_ticket_expires_at_ms": pending_exp,
                                "last_pulled_seq": 0,
                                "last_seen_at_ms": d.created_at_ms,
                                "created_at_ms": d.created_at_ms,
                                "claimed_at_ms": d.claimed_at_ms,
                                "revoked_at_ms": d.revoked_at_ms,
                            }));
                        }
                        Json(json!({
                            "ok": true,
                            "devices": list,
                            "space_quota": {
                                "active_devices": active_count,
                                "max_devices": null,
                                "ops_bytes_used": 4096,
                                "ops_bytes_limit": null,
                                "clip_bytes_used": 1024,
                                "clip_bytes_limit": 5_368_709_120u64,
                            }
                        }))
                        .into_response()
                    }
                }
            })
            .post({
                let s = shared.clone();
                move |headers: HeaderMap, Json(body): Json<Value>| {
                    let s = s.clone();
                    async move {
                        s.http_hits.fetch_add(1, Ordering::SeqCst);
                        let mut g = s.inner.lock().unwrap();
                        if let Err((st, b)) = auth_dev(&headers, &g) {
                            return (st, Json(b)).into_response();
                        }
                        let dev_id = body["device_id"].as_str().unwrap().to_string();
                        let pair_id = body["pair_id"].as_str().unwrap().to_string();
                        let dev_name = body["device_name"].as_str().unwrap().to_string();
                        let scope = body["scope"].as_str().unwrap().to_string();
                        let hash = body["token_sha256_hex"].as_str().unwrap().to_string();
                        let ct = body["ciphertext_b64"].as_str().unwrap().to_string();
                        let now = 1_795_000_000_000i64;
                        let exp = now + 600_000;
                        g.devices.insert(
                            dev_id.clone(),
                            MockDev {
                                device_id: dev_id.clone(),
                                device_name: dev_name,
                                scope: scope.clone(),
                                token_hash: hash,
                                created_at_ms: now,
                                claimed_at_ms: None,
                                revoked_at_ms: None,
                            },
                        );
                        g.tickets.insert(
                            pair_id.clone(),
                            MockTicket {
                                device_id: dev_id.clone(),
                                kind: "add".into(),
                                scope,
                                ciphertext_b64: ct,
                                expires_at_ms: exp,
                            },
                        );
                        Json(json!({
                            "ok": true,
                            "device_id": dev_id,
                            "pair_id": pair_id,
                            "expires_at_ms": exp,
                        }))
                        .into_response()
                    }
                }
            }),
        )
        .route(
            "/v1/devices/pair-claim",
            post({
                let s = shared.clone();
                move |Json(body): Json<Value>| {
                    let s = s.clone();
                    async move {
                        s.http_hits.fetch_add(1, Ordering::SeqCst);
                        let mut g = s.inner.lock().unwrap();
                        let pair_id = body["pair_id"].as_str().unwrap_or("");
                        let Some(ticket) = g.tickets.remove(pair_id) else {
                            return (
                                StatusCode::NOT_FOUND,
                                Json(json!({ "ok": false, "error": { "code": "NOT_FOUND", "message": "not found", "retryable": false } })),
                            )
                                .into_response();
                        };
                        if ticket.kind == "add" {
                            if let Some(d) = g.devices.get_mut(&ticket.device_id) {
                                d.claimed_at_ms = Some(1_795_000_001_000);
                            }
                        }
                        Json(json!({
                            "ok": true,
                            "kind": ticket.kind,
                            "device_id": ticket.device_id,
                            "scope": ticket.scope,
                            "ciphertext_b64": ticket.ciphertext_b64,
                        }))
                        .into_response()
                    }
                }
            }),
        )
        .route(
            "/v1/devices/{id}/refresh",
            post({
                let s = shared.clone();
                move |headers: HeaderMap, AxumPath(id): AxumPath<String>, Json(body): Json<Value>| {
                    let s = s.clone();
                    async move {
                        s.http_hits.fetch_add(1, Ordering::SeqCst);
                        let mut g = s.inner.lock().unwrap();
                        if let Err((st, b)) = auth_dev(&headers, &g) {
                            return (st, Json(b)).into_response();
                        }
                        let Some(target) = g.devices.get(&id).cloned() else {
                            return (
                                StatusCode::NOT_FOUND,
                                Json(json!({ "ok": false, "error": { "code": "NOT_FOUND", "message": "not found", "retryable": false } })),
                            )
                                .into_response();
                        };
                        let pair_id = body["pair_id"].as_str().unwrap().to_string();
                        let ct = body["ciphertext_b64"].as_str().unwrap().to_string();
                        let exp = 1_795_000_600_000i64;
                        g.tickets.insert(
                            pair_id.clone(),
                            MockTicket {
                                device_id: id.clone(),
                                kind: "refresh".into(),
                                scope: target.scope,
                                ciphertext_b64: ct,
                                expires_at_ms: exp,
                            },
                        );
                        Json(json!({
                            "ok": true,
                            "device_id": id,
                            "pair_id": pair_id,
                            "expires_at_ms": exp,
                        }))
                        .into_response()
                    }
                }
            }),
        )
        .route(
            "/v1/devices/{id}",
            patch({
                let s = shared.clone();
                move |headers: HeaderMap, AxumPath(id): AxumPath<String>, Json(body): Json<Value>| {
                    let s = s.clone();
                    async move {
                        s.http_hits.fetch_add(1, Ordering::SeqCst);
                        let mut g = s.inner.lock().unwrap();
                        if let Err((st, b)) = auth_dev(&headers, &g) {
                            return (st, Json(b)).into_response();
                        }
                        let name = body["device_name"].as_str().unwrap_or("").trim().to_string();
                        if name.is_empty() || name.chars().count() > 64 {
                            return (
                                StatusCode::BAD_REQUEST,
                                Json(json!({ "ok": false, "error": { "code": "INVALID_ARGUMENT", "message": "bad name", "retryable": false } })),
                            )
                                .into_response();
                        }
                        let Some(d) = g.devices.get_mut(&id) else {
                            return (
                                StatusCode::NOT_FOUND,
                                Json(json!({ "ok": false, "error": { "code": "NOT_FOUND", "message": "not found", "retryable": false } })),
                            )
                                .into_response();
                        };
                        d.device_name = name.clone();
                        Json(json!({ "ok": true, "device_id": id, "device_name": name })).into_response()
                    }
                }
            })
            .delete({
                let s = shared.clone();
                move |headers: HeaderMap, AxumPath(id): AxumPath<String>, Query(q): Query<DeleteQuery>| {
                    let s = s.clone();
                    async move {
                        s.http_hits.fetch_add(1, Ordering::SeqCst);
                        let mut g = s.inner.lock().unwrap();
                        let auth = match auth_dev(&headers, &g) {
                            Ok(d) => d,
                            Err((st, b)) => return (st, Json(b)).into_response(),
                        };
                        let Some(target) = g.devices.get(&id).cloned() else {
                            return (
                                StatusCode::NOT_FOUND,
                                Json(json!({ "ok": false, "error": { "code": "NOT_FOUND", "message": "not found", "retryable": false } })),
                            )
                                .into_response();
                        };
                        if target.claimed_at_ms.is_none() {
                            g.tickets.retain(|_, t| t.device_id != id);
                            g.devices.remove(&id);
                            return Json(json!({
                                "ok": true,
                                "device_id": id,
                                "cancelled_pending_claim": true,
                                "revoked_at_ms": null,
                            }))
                            .into_response();
                        }
                        let remaining_rw = g
                            .devices
                            .values()
                            .filter(|d| {
                                d.device_id != id
                                    && d.scope == "read-write"
                                    && d.claimed_at_ms.is_some()
                                    && d.revoked_at_ms.is_none()
                            })
                            .count();
                        if remaining_rw == 0 {
                            return (
                                StatusCode::CONFLICT,
                                Json(json!({
                                    "ok": false,
                                    "error": {
                                        "code": "LAST_ADMIN_DEVICE_REFUSED",
                                        "message": "cannot revoke last admin desktop",
                                        "retryable": false
                                    }
                                })),
                            )
                                .into_response();
                        }
                        if id == auth.device_id && q.confirm_self.as_deref() != Some("true") {
                            return (
                                StatusCode::BAD_REQUEST,
                                Json(json!({
                                    "ok": false,
                                    "error": {
                                        "code": "INVALID_ARGUMENT",
                                        "message": "confirm_self=true required",
                                        "retryable": false
                                    }
                                })),
                            )
                                .into_response();
                        }
                        let rev_ms = 1_795_000_999_000i64;
                        if let Some(d) = g.devices.get_mut(&id) {
                            d.revoked_at_ms = Some(rev_ms);
                        }
                        g.tickets.retain(|_, t| t.device_id != id);
                        let _ = g.ws_kick_tx.send(id.clone());
                        Json(json!({
                            "ok": true,
                            "device_id": id,
                            "cancelled_pending_claim": false,
                            "revoked_at_ms": rev_ms,
                        }))
                        .into_response()
                    }
                }
            }),
        )
        .route(
            "/v1/sync/pull",
            get({
                let s = shared.clone();
                move |headers: HeaderMap, Query(q): Query<BTreeMap<String, String>>| {
                    let s = s.clone();
                    async move {
                        s.http_hits.fetch_add(1, Ordering::SeqCst);
                        let g = s.inner.lock().unwrap();
                        if let Err((st, b)) = auth_dev(&headers, &g) {
                            return (st, Json(b)).into_response();
                        }
                        let since: i64 = q
                            .get("since")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0);
                        let ops: Vec<Value> = g
                            .ops
                            .iter()
                            .filter(|o| o["seq"].as_i64().unwrap_or(0) > since)
                            .cloned()
                            .collect();
                        let head_seq = g.ops.len() as i64;
                        let digest = format!("mock_digest_{}", g.key_records.len());
                        Json(json!({
                            "ok": true,
                            "epoch": g.epoch,
                            "ops": ops,
                            "keys_digest": digest,
                            "head_seq": head_seq,
                            "has_more": false,
                        }))
                        .into_response()
                    }
                }
            }),
        )
        .route(
            "/v1/sync/push",
            post({
                let s = shared.clone();
                move |headers: HeaderMap, Json(body): Json<Value>| {
                    let s = s.clone();
                    async move {
                        s.http_hits.fetch_add(1, Ordering::SeqCst);
                        let mut g = s.inner.lock().unwrap();
                        if let Err((st, b)) = auth_dev(&headers, &g) {
                            return (st, Json(b)).into_response();
                        }
                        let mut acked = Vec::new();
                        if let Some(ops) = body["ops"].as_array() {
                            for op in ops {
                                let seq = (g.ops.len() + 1) as i64;
                                g.ops.push(json!({
                                    "seq": seq,
                                    "op_id": op["op_id"],
                                    "key_id": op["key_id"],
                                    "device_id": op["device_id"],
                                    "created_at": op["created_at"].as_i64().unwrap_or(1_795_000_000_000),
                                    "envelope_b64": op["envelope_b64"],
                                }));
                                acked.push(json!({
                                    "op_id": op["op_id"],
                                    "seq": seq,
                                }));
                            }
                        }
                        let head_seq = g.ops.len() as i64;
                        Json(json!({
                            "ok": true,
                            "epoch": g.epoch,
                            "acked": acked,
                            "shred_results": [],
                            "cancelled_keys": [],
                            "head_seq": head_seq,
                        }))
                        .into_response()
                    }
                }
            }),
        )
        .route(
            "/v1/keys",
            get({
                let s = shared.clone();
                move |headers: HeaderMap| {
                    let s = s.clone();
                    async move {
                        s.http_hits.fetch_add(1, Ordering::SeqCst);
                        let g = s.inner.lock().unwrap();
                        if let Err((st, b)) = auth_dev(&headers, &g) {
                            return (st, Json(b)).into_response();
                        }
                        let digest = format!("mock_digest_{}", g.key_records.len());
                        Json(json!({
                            "ok": true,
                            "key_material": {
                                "keyring": g.keyring,
                                "vault_header": null,
                                "clip_key": g.clip_key,
                            },
                            "key_records": g.key_records,
                            "shred_marks": [],
                            "digest": digest,
                        }))
                        .into_response()
                    }
                }
            })
            .post({
                let s = shared.clone();
                move |headers: HeaderMap, Json(body): Json<Value>| {
                    let s = s.clone();
                    async move {
                        s.http_hits.fetch_add(1, Ordering::SeqCst);
                        let mut g = s.inner.lock().unwrap();
                        if let Err((st, b)) = auth_dev(&headers, &g) {
                            return (st, Json(b)).into_response();
                        }
                        let mut acked_ids = Vec::new();
                        if let Some(recs) = body["key_records"].as_array() {
                            for r in recs {
                                acked_ids.push(r["key_id"].clone());
                                g.key_records.push(json!({
                                    "key_id": r["key_id"],
                                    "wrap_gen": r["wrap_gen"],
                                    "key_record_b64": r["key_record_b64"],
                                    "created_at_ms": r["created_at_ms"].as_i64().unwrap_or(1_795_000_000_000),
                                }));
                            }
                        }
                        if !body["key_material"]["keyring"].is_null() && body["key_material"]["keyring"].is_object() {
                            g.keyring = Some(body["key_material"]["keyring"].clone());
                        }
                        if !body["key_material"]["clip_key"].is_null() && body["key_material"]["clip_key"].is_object() {
                            g.clip_key = Some(body["key_material"]["clip_key"].clone());
                        }
                        Json(json!({
                            "ok": true,
                            "acked_key_ids": acked_ids,
                            "key_material_gens": { "keyring": 1, "clip_key": 1 }
                        }))
                        .into_response()
                    }
                }
            }),
        )
        .route(
            "/v1/clip",
            get({
                let s = shared.clone();
                move |headers: HeaderMap| {
                    let s = s.clone();
                    async move {
                        s.http_hits.fetch_add(1, Ordering::SeqCst);
                        let g = s.inner.lock().unwrap();
                        if let Err((st, b)) = auth_dev(&headers, &g) {
                            return (st, Json(b)).into_response();
                        }
                        Json(json!({
                            "ok": true,
                            "items": [],
                            "has_more": false,
                            "next_since_id": null,
                            "quota": {
                                "used_bytes": 0,
                                "limit_bytes": 5_368_709_120u64,
                                "item_count": 0,
                                "item_limit": 1000,
                            }
                        }))
                        .into_response()
                    }
                }
            }),
        )
        .route(
            "/v1/sync/ws",
            get({
                let s = shared.clone();
                move |headers: HeaderMap, ws: WebSocketUpgrade| {
                    let s = s.clone();
                    async move {
                        s.ws_hits.fetch_add(1, Ordering::SeqCst);
                        let (dev, mut kick_rx) = {
                            let g = s.inner.lock().unwrap();
                            match auth_dev(&headers, &g) {
                                Ok(d) => (d, g.ws_kick_tx.subscribe()),
                                Err((st, b)) => return (st, Json(b)).into_response(),
                            }
                        };
                        let dev_id = dev.device_id.clone();
                        let s_ws = s.clone();
                        ws.on_upgrade(move |socket| async move {
                            {
                                let mut g = s_ws.inner.lock().unwrap();
                                *g.online_ids.entry(dev_id.clone()).or_insert(0) += 1;
                            }
                            let (mut sender, mut receiver) = socket.split();
                            loop {
                                tokio::select! {
                                    kicked = kick_rx.recv() => {
                                        if let Ok(target) = kicked {
                                            if target == dev_id {
                                                let _ = sender.send(axum::extract::ws::Message::Text(r#"{"type":"device_revoked"}"#.into())).await;
                                                let _ = sender.send(axum::extract::ws::Message::Close(Some(axum::extract::ws::CloseFrame {
                                                    code: 4401,
                                                    reason: "device_revoked".into(),
                                                }))).await;
                                                break;
                                            }
                                        }
                                    }
                                    msg = receiver.next() => {
                                        match msg {
                                            Some(Ok(axum::extract::ws::Message::Text(txt))) if txt.as_str() == "ping" => {
                                                if sender.send(axum::extract::ws::Message::Text("pong".into())).await.is_err() {
                                                    break;
                                                }
                                            }
                                            Some(Ok(_)) => {}
                                            _ => break,
                                        }
                                    }
                                }
                            }
                            let mut g = s_ws.inner.lock().unwrap();
                            if let Some(cnt) = g.online_ids.get_mut(&dev_id) {
                                *cnt = cnt.saturating_sub(1);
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m6_1_local_daemon_devices_nonce_qr_and_cli_no_self_lockout() {
    let (ws_kick_tx, _) = broadcast::channel(32);
    let shared = SharedMock {
        inner: Arc::new(Mutex::new(MockM6Relay {
            bootstrap_token: "boot-m6-1".into(),
            epoch: JournalEpoch::from_random_bytes([0x61; 16]).to_string(),
            devices: BTreeMap::new(),
            tickets: BTreeMap::new(),
            online_ids: BTreeMap::new(),
            keyring: None,
            clip_key: None,
            key_records: Vec::new(),
            ops: Vec::new(),
            ws_kick_tx,
        })),
        http_hits: Arc::new(AtomicUsize::new(0)),
        ws_hits: Arc::new(AtomicUsize::new(0)),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_port = listener.local_addr().unwrap().port();
    let relay_url = format!("http://127.0.0.1:{relay_port}");
    let app = build_mock_m6_router(shared.clone());
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir_a = temp_dir("dev_a");
    let dir_b = temp_dir("dev_b");

    // 1. Initialize desktop A with a note block & cached clip blob, then bootstrap to relay.
    let dev_a_id = {
        let mut store_a = LocalStore::open(&dir_a).unwrap();
        assert!(
            store_a.is_unclaimed_fresh(),
            "fresh store must satisfy UnclaimedFresh"
        );
        store_a
            .add_block(
                "scratch",
                "precious local note on A",
                Some("markdown"),
                None,
                "human",
                None,
            )
            .unwrap();
        assert!(
            !store_a.is_unclaimed_fresh(),
            "store with user block must NOT satisfy UnclaimedFresh"
        );
        RelayClient::bootstrap_device(&relay_url, "boot-m6-1", &store_a, "MacBook-A", false)
            .await
            .unwrap();
        let creds_a = store_a.load_credentials().unwrap().unwrap();
        let client_a = RelayClient::from_credentials(&creds_a).unwrap();
        client_a.run_sync_round(&mut store_a, false).await.unwrap();
        store_a.device_id().to_string()
    };

    // 2. CLI `mynote device revoke <dev_a_id> --confirm-self --json` MUST fail with exit 4 LAST_ADMIN_DEVICE_REFUSED!
    let dir_a_cli = dir_a.clone();
    let dev_a_cli = dev_a_id.clone();
    let out_refused = tokio::task::spawn_blocking(move || {
        Command::new(bin())
            .arg("--data-dir")
            .arg(&dir_a_cli)
            .args(["device", "revoke", &dev_a_cli, "--confirm-self", "--json"])
            .stdin(Stdio::null())
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    assert_eq!(
        out_refused.status.code(),
        Some(4),
        "expected exit code 4 for LAST_ADMIN_DEVICE_REFUSED, stdout={}",
        String::from_utf8_lossy(&out_refused.stdout)
    );
    let refused_json: Value = serde_json::from_slice(&out_refused.stdout).unwrap();
    assert_eq!(refused_json["ok"], false);
    assert_eq!(refused_json["error"]["code"], "LAST_ADMIN_DEVICE_REFUSED");

    // 3. Start local Daemon on desktop A and open two independent HttpOnly browser sessions.
    let daemon_a = start_daemon(DaemonConfig {
        data_dir: dir_a.clone(),
        port: 0,
        enable_cloud_sync: true,
    })
    .await
    .unwrap();
    let port_a = daemon_a.port;
    let cookie_1 = exchange_local_cookie(&dir_a, port_a).await;
    let cookie_2 = exchange_local_cookie(&dir_a, port_a).await;
    let http = raw_http_client();
    let host_hdr = format!("localhost:{port_a}");
    let origin_hdr = format!("http://localhost:{port_a}");

    // Wait briefly for daemon_a WS to connect so `online: true` is reflected
    for _ in 0..30 {
        if shared.ws_hits.load(Ordering::SeqCst) >= 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    // 4. `GET /v1/local/devices` surfaces online, status, is_current, space_quota, and ZERO device_token!
    let list_res = http
        .get(format!("http://127.0.0.1:{port_a}/v1/local/devices"))
        .header(HOST, &host_hdr)
        .header(COOKIE, &cookie_1)
        .send()
        .await
        .unwrap();
    assert_eq!(list_res.status(), StatusCode::OK);
    let list_text = list_res.text().await.unwrap();
    assert!(
        !list_text.contains("mnt_"),
        "GET /v1/local/devices MUST NEVER leak plaintext device_token: {list_text}"
    );
    let list_val: Value = serde_json::from_str(&list_text).unwrap();
    assert_eq!(list_val["data"]["current_device_id"], dev_a_id);
    assert_eq!(list_val["data"]["devices"][0]["status"], "active");
    assert_eq!(list_val["data"]["devices"][0]["is_current"], true);
    assert_eq!(list_val["data"]["space_quota"]["active_devices"], 1);

    // 5. `POST /v1/local/devices/actions/commit` without valid session `confirm_nonce` -> 428 UI_CONFIRMATION_REQUIRED!
    let missing_nonce_res = http
        .post(format!(
            "http://127.0.0.1:{port_a}/v1/local/devices/actions/commit"
        ))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie_1)
        .json(&json!({ "confirm_nonce": "forged_nonce_0000" }))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_nonce_res.status(), StatusCode::PRECONDITION_REQUIRED);
    let missing_val: Value = missing_nonce_res.json().await.unwrap();
    assert_eq!(missing_val["error"]["code"], "UI_CONFIRMATION_REQUIRED");

    // 6. Prepare `add` on session 1; verify session 2 CANNOT consume session 1's nonce (428), then commit on session 1!
    let prep_add = http
        .post(format!(
            "http://127.0.0.1:{port_a}/v1/local/devices/actions/prepare"
        ))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie_1)
        .json(&json!({ "action": "add", "device_name": "Desktop-B", "scope": "read-write" }))
        .send()
        .await
        .unwrap();
    assert_eq!(prep_add.status(), StatusCode::OK);
    let prep_add_val: Value = prep_add.json().await.unwrap();
    let nonce_add = prep_add_val["data"]["confirm_nonce"]
        .as_str()
        .unwrap()
        .to_string();

    let wrong_sess = http
        .post(format!(
            "http://127.0.0.1:{port_a}/v1/local/devices/actions/commit"
        ))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie_2)
        .json(&json!({ "confirm_nonce": nonce_add }))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_sess.status(), StatusCode::PRECONDITION_REQUIRED);

    let commit_add = http
        .post(format!(
            "http://127.0.0.1:{port_a}/v1/local/devices/actions/commit"
        ))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie_1)
        .json(&json!({ "confirm_nonce": nonce_add }))
        .send()
        .await
        .unwrap();
    assert_eq!(commit_add.status(), StatusCode::OK);
    let commit_add_val: Value = commit_add.json().await.unwrap();
    let pairing_code = commit_add_val["data"]["pairing_code"]
        .as_str()
        .unwrap()
        .to_string();
    let qr_svg = commit_add_val["data"]["qr_svg"].as_str().unwrap().to_string();
    let dev_b_id = commit_add_val["data"]["device_id"].as_str().unwrap().to_string();
    assert!(pairing_code.starts_with("mynote-pair:v1:"));
    assert!(qr_svg.starts_with("<svg ") && qr_svg.ends_with("</svg>"));
    assert!(
        !qr_svg.contains("style="),
        "SVG QR must NEVER contain inline style="
    );
    assert!(
        !qr_svg.contains("<script"),
        "SVG QR must NEVER contain script tags"
    );
    assert!(decode_pairing_code(&pairing_code).is_ok());

    // Replay of consumed nonce -> 428
    let replay_add = http
        .post(format!(
            "http://127.0.0.1:{port_a}/v1/local/devices/actions/commit"
        ))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie_1)
        .json(&json!({ "confirm_nonce": nonce_add }))
        .send()
        .await
        .unwrap();
    assert_eq!(replay_add.status(), StatusCode::PRECONDITION_REQUIRED);

    // 7. Claim Desktop-B so 2 active read-write desktops exist; also create + cancel an unclaimed iPhone ticket.
    let claim_b = RelayClient::claim_pairing_code(&pairing_code, &dir_b)
        .await
        .unwrap();
    assert_eq!(claim_b.device_id, dev_b_id);
    {
        let mut sb = LocalStore::open(&dir_b).unwrap();
        let creds_b = sb.load_credentials().unwrap().unwrap();
        let client_b = RelayClient::from_credentials(&creds_b).unwrap();
        client_b.run_sync_round(&mut sb, false).await.unwrap();
    }

    let prep_iphone = http
        .post(format!(
            "http://127.0.0.1:{port_a}/v1/local/devices/actions/prepare"
        ))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie_1)
        .json(&json!({ "action": "add", "device_name": "Pending-iPhone", "scope": "read+clip" }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let commit_iphone = http
        .post(format!(
            "http://127.0.0.1:{port_a}/v1/local/devices/actions/commit"
        ))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie_1)
        .json(&json!({ "confirm_nonce": prep_iphone["data"]["confirm_nonce"] }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let pending_id = commit_iphone["data"]["device_id"].as_str().unwrap().to_string();

    // CLI `mynote device ls --json` shows active + pending_claim + space_quota
    let dir_a_ls = dir_a.clone();
    let ls_out = tokio::task::spawn_blocking(move || {
        Command::new(bin())
            .arg("--data-dir")
            .arg(&dir_a_ls)
            .args(["device", "ls", "--json"])
            .stdin(Stdio::null())
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    assert_eq!(ls_out.status.code(), Some(0));
    let ls_json: Value = serde_json::from_slice(&ls_out.stdout).unwrap();
    assert_eq!(ls_json["data"]["space_quota"]["active_devices"], 3);
    assert!(ls_json["data"]["devices"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["device_id"] == pending_id && d["status"] == "pending_claim"));

    // Cancel pending_claim ticket via two-step prepare -> commit
    let prep_cancel = http
        .post(format!(
            "http://127.0.0.1:{port_a}/v1/local/devices/actions/prepare"
        ))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie_1)
        .json(&json!({ "action": "cancel_ticket", "device_id": pending_id }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let commit_cancel = http
        .post(format!(
            "http://127.0.0.1:{port_a}/v1/local/devices/actions/commit"
        ))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie_1)
        .json(&json!({ "confirm_nonce": prep_cancel["data"]["confirm_nonce"] }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(commit_cancel["data"]["cancelled_pending_claim"], true);
    assert_eq!(commit_cancel["data"]["recommended_followup"], "none");

    // Rename Desktop-B via prepare -> commit
    let prep_rename = http
        .post(format!(
            "http://127.0.0.1:{port_a}/v1/local/devices/actions/prepare"
        ))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie_1)
        .json(&json!({ "action": "rename", "device_id": dev_b_id, "device_name": "Omarchy-Workstation" }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let commit_rename = http
        .post(format!(
            "http://127.0.0.1:{port_a}/v1/local/devices/actions/commit"
        ))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie_1)
        .json(&json!({ "confirm_nonce": prep_rename["data"]["confirm_nonce"] }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(commit_rename["data"]["device_name"], "Omarchy-Workstation");

    // 8. F-MT-04: Start Daemon on Desktop-B (with local block + clip_cache + mirror), then revoke Desktop-B
    // from Desktop-A (`reason: "lost_or_stolen"` -> `recommended_followup: "both"`).
    // Desktop-B receives WS `device_revoked` + Close 4401 and MUST:
    // - Preserve SQLite blocks, `mirror/`, and `clip_cache/`;
    // - Erase `device_credentials.local.json` while keeping `sync_url` / `last_sync_url`;
    // - Persist `sync_state == "device_revoked"` even after adding a new offline block;
    // - Perform ZERO cloud HTTP or WS requests afterward!
    let local_block_on_b = {
        let mut sb = LocalStore::open(&dir_b).unwrap();
        if sb.list_buffers().unwrap().is_empty() {
            sb.create_buffer("scratch", None, "human").unwrap();
        }
        let wr = sb
            .add_block(
                "scratch",
                "never wipe local desktop notes",
                Some("markdown"),
                None,
                "human",
                None,
            )
            .unwrap();
        let rel = sb.clip_cache().write("cached.txt", b"cached clip bytes").unwrap();
        assert!(rel.exists());
        sb.upsert_clip_item(&ClipItemRow {
            clip_id: "01JDF900000000000000000001".into(),
            clip_kid: "01JDF900000000000000000002".into(),
            device_id: dev_b_id.clone(),
            kind: "text".into(),
            mime: "text/plain".into(),
            source_mode: "explicit".into(),
            created_at_ms: 1_795_000_000_000,
            expires_at_ms: 1_797_000_000_000,
            text_preview: Some("cached clip bytes".into()),
            has_blob: true,
            blob_bytes: Some(17),
            blob_sha256: None,
            width: None,
            height: None,
            thumb_mime: None,
            thumb_blob: None,
            local_blob_path: Some("cached.txt".into()),
        })
        .unwrap();
        wr.block_id
    };
    assert!(dir_b.join("device_credentials.local.json").exists());
    assert!(dir_b.join("mirror").join("scratch.md").exists());

    let daemon_b = start_daemon(DaemonConfig {
        data_dir: dir_b.clone(),
        port: 0,
        enable_cloud_sync: true,
    })
    .await
    .unwrap();
    let mut b_ws_rx = daemon_b.state.ws_tx.subscribe();

    // Wait for daemon_b WS connection to register on mock relay
    for _ in 0..40 {
        let b_online = shared
            .inner
            .lock()
            .unwrap()
            .online_ids
            .get(&dev_b_id)
            .copied()
            .unwrap_or(0);
        if b_online > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    let prep_rev_b = http
        .post(format!(
            "http://127.0.0.1:{port_a}/v1/local/devices/actions/prepare"
        ))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie_1)
        .json(&json!({
            "action": "revoke",
            "device_id": dev_b_id,
            "scope": "read-write",
            "reason": "lost_or_stolen"
        }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let commit_rev_b = http
        .post(format!(
            "http://127.0.0.1:{port_a}/v1/local/devices/actions/commit"
        ))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie_1)
        .json(&json!({ "confirm_nonce": prep_rev_b["data"]["confirm_nonce"] }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(commit_rev_b["data"]["recommended_followup"], "both");

    // Wait for daemon_b to process WS device_revoked
    let mut saw_revoked_state = false;
    let mut saw_revoked_alert = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline && (!saw_revoked_state || !saw_revoked_alert) {
        if let Ok(Ok(raw)) = tokio::time::timeout(Duration::from_millis(100), b_ws_rx.recv()).await {
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                if v["type"] == "sync_status" && v["state"] == "device_revoked" {
                    saw_revoked_state = true;
                }
                if v["type"] == "alert" && v["code"] == "DEVICE_REVOKED" {
                    saw_revoked_alert = true;
                }
            }
        }
    }
    assert!(
        saw_revoked_state,
        "daemon_b must broadcast sync_status state=device_revoked"
    );
    assert!(
        saw_revoked_alert,
        "daemon_b must broadcast alert code=DEVICE_REVOKED"
    );

    // Credentials file MUST be erased, while SQLite block, mirror, clip_cache, and sync_url remain intact!
    assert!(
        !dir_b.join("device_credentials.local.json").exists(),
        "secret device_token file must be erased on DEVICE_REVOKED"
    );
    assert!(
        dir_b.join("mirror").join("scratch.md").exists(),
        "Markdown mirror must NOT be wiped on DEVICE_REVOKED"
    );
    assert!(
        dir_b.join("clip_cache").join("cached.txt").exists(),
        "clip_cache must NOT be wiped on DEVICE_REVOKED"
    );
    {
        let mut sb = daemon_b.state.store.lock().unwrap();
        let blk = sb.get_block(&local_block_on_b).unwrap();
        assert_eq!(blk.content.as_deref(), Some("never wipe local desktop notes"));
        assert_eq!(
            sb.get_local_meta("last_sync_url").as_deref(),
            Some(relay_url.as_str())
        );
        assert!(sb.is_device_revoked());
        // Add another offline block and confirm sync_state_label STILL persistently returns "device_revoked"
        sb.add_block(
            "scratch",
            "offline edit after revoke",
            Some("text"),
            None,
            "human",
            None,
        )
        .unwrap();
        assert_eq!(sb.sync_state_label(), "device_revoked");
    }

    // Circuit-breaker check: record relay hit counters, trigger sync_notify + run_cloud_sync_now + pull_cloud_clips + prefetch -> ZERO relay requests!
    tokio::time::sleep(Duration::from_millis(100)).await;
    let hits_before = shared.http_hits.load(Ordering::SeqCst);
    let ws_before = shared.ws_hits.load(Ordering::SeqCst);

    daemon_b.state.sync_notify.notify_one();
    let sync_err = daemon_b.state.run_cloud_sync_now().await.unwrap_err();
    assert_eq!(sync_err.code(), ErrorCode::DeviceRevoked);
    let _ = daemon_b.state.pull_cloud_clips(false).await.unwrap();
    daemon_b.state.prefetch_uncached_clip_blobs().await;
    tokio::time::sleep(Duration::from_millis(250)).await;

    assert_eq!(
        shared.http_hits.load(Ordering::SeqCst),
        hits_before,
        "revoked desktop must make ZERO cloud HTTP requests"
    );
    assert_eq!(
        shared.ws_hits.load(Ordering::SeqCst),
        ws_before,
        "revoked desktop must make ZERO cloud WS reconnect attempts"
    );

    daemon_b.shutdown();

    // Re-bootstrapping Desktop-B clears `device_revoked_at_ms` automatically!
    {
        let sb = LocalStore::open(&dir_b).unwrap();
        RelayClient::bootstrap_device(&relay_url, "boot-m6-1", &sb, "Rejoined-B", false)
            .await
            .unwrap();
        assert!(!sb.is_device_revoked());
        assert_ne!(sb.sync_state_label(), "device_revoked");
    }

    daemon_a.shutdown();
    server.abort();
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}
