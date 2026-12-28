use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{COOKIE, HOST, HeaderMap, HeaderValue, ORIGIN, SET_COOKIE};
use reqwest::{Method, StatusCode, redirect};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use crate::local_ipc_client::{self, IpcError};
use crate::protocol::{
    ApiEnvelope, ApiErrorBody, ApplyClipResponse, BlockDto, BlockHistoryContentDto, BlockSearchHitDto,
    BlockedTier2OpDto, BootstrapResponse, BufferDto, ClipClearResponse, ClipListResponse, ClipPruneRequest,
    ClipPruneResponse, ClipWatchConfigDto, CreateBlockRequest, CreateBufferRequest, DeleteBlockRequest,
    DeleteBufferResponse, DeviceActionCommitRequest, DeviceActionPrepareRequest, DeviceActionPrepareResponse,
    DevicesListResponse, HistoryEntryDto, InvokeTier1PluginRequest, LocalWsFrame, LockBlockRequest,
    PatchBlockRequest, PatchBufferRequest, PatchClipWatchRequest, PiclistConfigViewDto, PiclistUploadRequest,
    PiclistUploadResponse, PluginDiscoveryReportDto, PluginOptionsResponse, PluginUninstallResponse,
    PostClipRequest, PromoteClipRequest, PromoteClipResponse, PurgeHistoryRequest, PurgeHistoryResponse,
    PutPluginOptionsRequest, PutVaultHeaderRequest, RekeyBlockedOpRequest, ResolveBlockRequest,
    RevertBlockRequest, SessionCookie, SpaceClaimRequest, SpaceCreateRequest, SpaceRecoverRequest,
    SyncNowResponse, Tier2RekeyPayload, TrashActionCommitRequest, TrashActionPrepareRequest,
    TrashActionPrepareResponse, TrashItemDto, TrashTier2BlobDto, UndoClipResponse, UnlockBlockRequest,
    VaultHeaderDto, VaultHeaderResponse, extract_session_cookie,
};

#[derive(Debug, Clone)]
pub enum TransportError {
    DaemonUnavailable(String),
    RedirectRefused { status: u16 },
    Unauthorized,
    Forbidden { code: String, message: String },
    UpgradeRequired(ApiErrorBody),
    HeadMismatch(ApiErrorBody),
    Api { status: u16, body: ApiErrorBody },
    Network(String),
    Protocol(String),
}

impl TransportError {
    pub fn is_upgrade_required(&self) -> bool {
        matches!(self, Self::UpgradeRequired(_))
    }

    pub fn api_error(&self) -> Option<&ApiErrorBody> {
        match self {
            Self::UpgradeRequired(body) | Self::HeadMismatch(body) | Self::Api { body, .. } => Some(body),
            _ => None,
        }
    }
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DaemonUnavailable(msg) => write!(f, "{msg}"),
            Self::RedirectRefused { status } => {
                write!(f, "Refused unexpected HTTP {status} redirect")
            }
            Self::Unauthorized => write!(f, "Local session expired (HTTP 401); re-authenticating via IPC"),
            Self::Forbidden { code, message } => write!(f, "SEC-05 access denied [{code}]: {message}"),
            Self::UpgradeRequired(body) => {
                write!(
                    f,
                    "Client upgrade required (HTTP 426 [{}]): {}",
                    body.code, body.message
                )
            }
            Self::HeadMismatch(body) => write!(f, "Version conflict [{}]: {}", body.code, body.message),
            Self::Api { status, body } => {
                write!(
                    f,
                    "Local service API error HTTP {status} [{}]: {}",
                    body.code, body.message
                )
            }
            Self::Network(msg) => write!(f, "Local transport failed: {msg}"),
            Self::Protocol(msg) => write!(f, "Protocol parse error: {msg}"),
        }
    }
}

impl std::error::Error for TransportError {}

impl From<IpcError> for TransportError {
    fn from(value: IpcError) -> Self {
        match value {
            IpcError::DaemonUnavailable { .. } => Self::DaemonUnavailable(value.to_string()),
            other => Self::Protocol(other.to_string()),
        }
    }
}

#[derive(Clone)]
struct SessionState {
    port: u16,
    cookie: SessionCookie,
}

/// Optional wire audit hook capturing `(method, path, serialized_body)` for canary verification.
pub type WireAuditObserver = Arc<dyn Fn(&str, &str, &str) + Send + Sync>;

/// SEC-05 compliant local HTTP + WebSocket client for `mynote` Daemon.
///
/// Hard security invariants:
/// - Global `redirect::Policy::none()`.
/// - Ticket exchange ONLY accepts `HTTP 303 See Other` and reads `mynote_local_session`
///   from `Set-Cookie` without following `Location: /`.
/// - All other `/v1/local/*` endpoints reject ANY `3xx` as `RedirectRefused`.
/// - Every request sends explicit `Host: localhost:<port>`; every non-GET request and
///   `/v1/local/ws` handshake sends explicit `Origin: http://localhost:<port>`.
#[derive(Clone)]
pub struct LocalDaemonClient {
    data_dir: PathBuf,
    http: reqwest::Client,
    session: Arc<Mutex<Option<SessionState>>>,
    wire_observer: Option<WireAuditObserver>,
}

impl LocalDaemonClient {
    pub fn new(data_dir: impl AsRef<Path>) -> Result<Self, TransportError> {
        let http = reqwest::Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(10))
            .no_proxy()
            .build()
            .map_err(|e| TransportError::Network(format!("Failed initializing HTTP client: {e}")))?;

        Ok(Self {
            data_dir: data_dir.as_ref().to_path_buf(),
            http,
            session: Arc::new(Mutex::new(None)),
            wire_observer: None,
        })
    }

    pub fn with_wire_observer(mut self, observer: WireAuditObserver) -> Self {
        self.wire_observer = Some(observer);
        self
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn current_port(&self) -> Option<u16> {
        self.session.lock().unwrap().as_ref().map(|s| s.port)
    }

    /// Drop in-memory session cookie (used by tests to simulate 401 re-authentication).
    pub fn invalidate_session_for_test(&self, bad_cookie: Option<SessionCookie>) {
        let mut guard = self.session.lock().unwrap();
        if let (Some(state), Some(cookie)) = (guard.as_mut(), bad_cookie) {
            state.cookie = cookie;
        } else {
            *guard = None;
        }
    }

    /// Perform IPC `Ping` + `OpenTicket` + SEC-05 `HTTP 303` cookie exchange.
    pub async fn authenticate(&self) -> Result<u16, TransportError> {
        let dir = self.data_dir.clone();
        let ticket = tokio::task::spawn_blocking(move || {
            let _ping = local_ipc_client::ping(&dir)?;
            local_ipc_client::open_ticket(&dir)
        })
        .await
        .map_err(|e| TransportError::Network(format!("IPC worker panicked: {e}")))??;

        let port = ticket.port();
        let host_hv = HeaderValue::from_str(&ticket.host_header())
            .map_err(|e| TransportError::Protocol(format!("Invalid Host header: {e}")))?;

        let resp = self
            .http
            .get(ticket.exchange_url())
            .header(HOST, host_hv)
            .send()
            .await
            .map_err(|_| {
                TransportError::Network("Failed connecting to ticket exchange endpoint".to_string())
            })?;

        if resp.status() != StatusCode::SEE_OTHER {
            return Err(TransportError::Protocol(format!(
                "Expected HTTP 303 from ticket exchange, received HTTP {}",
                resp.status().as_u16()
            )));
        }

        let cookie = extract_session_cookie(
            resp.headers()
                .get_all(SET_COOKIE)
                .iter()
                .filter_map(|v| v.to_str().ok()),
        )
        .ok_or_else(|| {
            TransportError::Protocol(
                "Ticket exchange 303 response missing mynote_local_session Cookie".to_string(),
            )
        })?;

        *self.session.lock().unwrap() = Some(SessionState { port, cookie });
        Ok(port)
    }

    fn require_session(&self) -> Result<SessionState, TransportError> {
        self.session
            .lock()
            .unwrap()
            .clone()
            .ok_or(TransportError::Unauthorized)
    }

    async fn request_json_once<B, T>(
        &self,
        method: Method,
        path_and_query: &str,
        body: Option<&B>,
    ) -> Result<T, TransportError>
    where
        B: Serialize + ?Sized,
        T: DeserializeOwned,
    {
        let sess = self.require_session()?;
        let url = format!("http://localhost:{}{}", sess.port, path_and_query);
        let mut headers = HeaderMap::new();
        headers.insert(
            HOST,
            HeaderValue::from_str(&format!("localhost:{}", sess.port))
                .map_err(|e| TransportError::Protocol(e.to_string()))?,
        );
        headers.insert(
            COOKIE,
            HeaderValue::from_str(&sess.cookie.header_value())
                .map_err(|e| TransportError::Protocol(e.to_string()))?,
        );
        if method != Method::GET {
            headers.insert(
                ORIGIN,
                HeaderValue::from_str(&format!("http://localhost:{}", sess.port))
                    .map_err(|e| TransportError::Protocol(e.to_string()))?,
            );
        }

        let method_name = method.as_str().to_string();
        let mut req = self.http.request(method, &url).headers(headers);
        let body_json = if let Some(payload) = body {
            let serialized = serde_json::to_string(payload)
                .map_err(|e| TransportError::Protocol(format!("Failed serializing request body: {e}")))?;
            req = req
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(serialized.clone());
            serialized
        } else {
            String::new()
        };
        if let Some(obs) = &self.wire_observer {
            obs(&method_name, path_and_query, &body_json);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| TransportError::Network(format!("Local HTTP request failed: {e}")))?;
        let status = resp.status();

        // Any 3xx on non-exchange `/v1/local/*` endpoints MUST be refused.
        if status.is_redirection() {
            return Err(TransportError::RedirectRefused {
                status: status.as_u16(),
            });
        }

        let text = resp
            .text()
            .await
            .map_err(|e| TransportError::Network(format!("Failed reading response body: {e}")))?;

        if status == StatusCode::UNAUTHORIZED {
            return Err(TransportError::Unauthorized);
        }

        let parsed_env: Result<ApiEnvelope<T>, _> = serde_json::from_str(&text);
        if !status.is_success() {
            let err_body = parsed_env
                .ok()
                .and_then(|env| env.error)
                .unwrap_or_else(|| fallback_api_error(status));
            return Err(map_http_error(status, err_body));
        }

        let env = parsed_env.map_err(|e| {
            TransportError::Protocol(format!("Failed parsing local service JSON envelope: {e}"))
        })?;
        if !env.ok {
            let err_body = env.error.unwrap_or_else(|| ApiErrorBody {
                code: "INVALID_RESPONSE".to_string(),
                message: "Local service returned ok=false".to_string(),
                hint: None,
                retryable: None,
                details: None,
            });
            return Err(TransportError::Api {
                status: status.as_u16(),
                body: err_body,
            });
        }
        env.data.ok_or_else(|| {
            TransportError::Protocol("Local service returned ok=true without data".to_string())
        })
    }

    /// Execute an idempotent GET with automatic one-shot IPC re-auth on HTTP 401.
    async fn get_json<T: DeserializeOwned>(&self, path_and_query: &str) -> Result<T, TransportError> {
        match self
            .request_json_once::<(), T>(Method::GET, path_and_query, None)
            .await
        {
            Err(TransportError::Unauthorized) => {
                self.authenticate().await?;
                self.request_json_once::<(), T>(Method::GET, path_and_query, None)
                    .await
            }
            other => other,
        }
    }

    pub async fn bootstrap(&self) -> Result<BootstrapResponse, TransportError> {
        self.get_json("/v1/local/bootstrap").await
    }

    pub async fn list_blocks(&self, buffer_id: &str) -> Result<Vec<BlockDto>, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(buffer_id.as_bytes()).collect::<String>();
        self.get_json(&format!("/v1/local/blocks?buffer_id={encoded}"))
            .await
    }

    /// Search strictly Tier-1 (`is_locked == false`) blocks via Daemon FTS5 index.
    pub async fn search_blocks(
        &self,
        query: &str,
        buffer_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<BlockSearchHitDto>, TransportError> {
        let path = {
            let mut qs = url::form_urlencoded::Serializer::new(String::new());
            qs.append_pair("q", query);
            qs.append_pair("limit", &limit.clamp(1, 100).to_string());
            if let Some(bid) = buffer_id.filter(|s| !s.trim().is_empty()) {
                qs.append_pair("buffer_id", bid);
            }
            format!("/v1/local/search?{}", qs.finish())
        };
        let hits: Vec<BlockSearchHitDto> = self.get_json(&path).await?;
        Ok(hits.into_iter().filter(|h| !h.is_locked).collect())
    }

    pub async fn create_block(&self, req: &CreateBlockRequest) -> Result<BlockDto, TransportError> {
        // Never blindly replay a non-idempotent POST on 401; re-auth must be handled explicitly.
        self.request_json_once(Method::POST, "/v1/local/blocks", Some(req))
            .await
    }

    pub async fn patch_block(
        &self,
        block_id: &str,
        req: &PatchBlockRequest,
    ) -> Result<BlockDto, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(block_id.as_bytes()).collect::<String>();
        match self
            .request_json_once(Method::PATCH, &format!("/v1/local/blocks/{encoded}"), Some(req))
            .await
        {
            // PATCH carries `expected_heads` (CAS), so re-authenticating once on 401 is safe.
            Err(TransportError::Unauthorized) => {
                self.authenticate().await?;
                self.request_json_once(Method::PATCH, &format!("/v1/local/blocks/{encoded}"), Some(req))
                    .await
            }
            other => other,
        }
    }

    pub async fn resolve_block(
        &self,
        block_id: &str,
        req: &ResolveBlockRequest,
    ) -> Result<BlockDto, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(block_id.as_bytes()).collect::<String>();
        self.request_json_once(
            Method::POST,
            &format!("/v1/local/blocks/{encoded}/resolve"),
            Some(req),
        )
        .await
    }

    pub async fn patch_block_lang(&self, block_id: &str, lang: &str) -> Result<BlockDto, TransportError> {
        #[derive(serde::Serialize)]
        struct LangBody<'a> {
            lang: &'a str,
            actor: &'static str,
        }
        let encoded = url::form_urlencoded::byte_serialize(block_id.as_bytes()).collect::<String>();
        let body = LangBody { lang, actor: "human" };
        self.request_json_once(Method::PATCH, &format!("/v1/local/blocks/{encoded}"), Some(&body))
            .await
    }

    pub async fn move_block(
        &self,
        block_id: &str,
        buffer_id: Option<&str>,
        after_id: Option<&str>,
        before_id: Option<&str>,
    ) -> Result<BlockDto, TransportError> {
        #[derive(serde::Serialize)]
        struct MoveBody<'a> {
            #[serde(skip_serializing_if = "Option::is_none")]
            buffer_id: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            after_id: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            before_id: Option<&'a str>,
            actor: &'static str,
        }
        let encoded = url::form_urlencoded::byte_serialize(block_id.as_bytes()).collect::<String>();
        let body = MoveBody {
            buffer_id,
            after_id,
            before_id,
            actor: "human",
        };
        self.request_json_once(Method::PATCH, &format!("/v1/local/blocks/{encoded}"), Some(&body))
            .await
    }

    pub async fn delete_block(
        &self,
        block_id: &str,
        expected_heads: Vec<String>,
    ) -> Result<serde_json::Value, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(block_id.as_bytes()).collect::<String>();
        let body = DeleteBlockRequest { expected_heads };
        self.request_json_once(
            Method::DELETE,
            &format!("/v1/local/blocks/{encoded}"),
            Some(&body),
        )
        .await
    }

    pub async fn create_buffer(&self, name: &str) -> Result<BufferDto, TransportError> {
        let body = CreateBufferRequest {
            name: name.to_string(),
        };
        self.request_json_once(Method::POST, "/v1/local/buffers", Some(&body))
            .await
    }

    pub async fn patch_buffer(
        &self,
        buffer_id: &str,
        req: &PatchBufferRequest,
    ) -> Result<BufferDto, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(buffer_id.as_bytes()).collect::<String>();
        self.request_json_once(Method::PATCH, &format!("/v1/local/buffers/{encoded}"), Some(req))
            .await
    }

    pub async fn delete_buffer(&self, buffer_id: &str) -> Result<DeleteBufferResponse, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(buffer_id.as_bytes()).collect::<String>();
        self.request_json_once::<(), DeleteBufferResponse>(
            Method::DELETE,
            &format!("/v1/local/buffers/{encoded}"),
            None,
        )
        .await
    }

    pub async fn get_block(&self, block_id: &str) -> Result<BlockDto, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(block_id.as_bytes()).collect::<String>();
        self.get_json(&format!("/v1/local/blocks/{encoded}")).await
    }

    pub async fn get_vault_header(&self) -> Result<VaultHeaderResponse, TransportError> {
        self.get_json("/v1/local/vault/header").await
    }

    pub async fn put_vault_header(
        &self,
        req: &PutVaultHeaderRequest,
    ) -> Result<VaultHeaderDto, TransportError> {
        self.request_json_once(Method::PUT, "/v1/local/vault/header", Some(req))
            .await
    }

    pub async fn lock_block(
        &self,
        block_id: &str,
        req: &LockBlockRequest,
    ) -> Result<BlockDto, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(block_id.as_bytes()).collect::<String>();
        self.request_json_once(
            Method::POST,
            &format!("/v1/local/blocks/{encoded}/lock"),
            Some(req),
        )
        .await
    }

    pub async fn unlock_block(
        &self,
        block_id: &str,
        req: &UnlockBlockRequest,
    ) -> Result<BlockDto, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(block_id.as_bytes()).collect::<String>();
        self.request_json_once(
            Method::POST,
            &format!("/v1/local/blocks/{encoded}/unlock"),
            Some(req),
        )
        .await
    }

    pub async fn get_trash_tier2_blob(&self, block_id: &str) -> Result<TrashTier2BlobDto, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(block_id.as_bytes()).collect::<String>();
        self.get_json(&format!("/v1/local/trash/{encoded}/tier2-blob"))
            .await
    }

    pub async fn restore_trash_tier2(
        &self,
        block_id: &str,
        req: &Tier2RekeyPayload,
    ) -> Result<BlockDto, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(block_id.as_bytes()).collect::<String>();
        self.request_json_once(
            Method::POST,
            &format!("/v1/local/trash/{encoded}/restore"),
            Some(req),
        )
        .await
    }

    pub async fn prepare_trash_action(
        &self,
        req: &TrashActionPrepareRequest,
    ) -> Result<TrashActionPrepareResponse, TransportError> {
        self.request_json_once(Method::POST, "/v1/local/trash/actions/prepare", Some(req))
            .await
    }

    pub async fn commit_trash_action(
        &self,
        req: &TrashActionCommitRequest,
    ) -> Result<serde_json::Value, TransportError> {
        self.request_json_once(Method::POST, "/v1/local/trash/actions/commit", Some(req))
            .await
    }

    pub async fn list_blocked_ops(&self) -> Result<Vec<BlockedTier2OpDto>, TransportError> {
        self.get_json("/v1/local/blocked-ops").await
    }

    pub async fn rekey_blocked_op(
        &self,
        op_id: &str,
        req: &RekeyBlockedOpRequest,
    ) -> Result<BlockDto, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(op_id.as_bytes()).collect::<String>();
        self.request_json_once(
            Method::POST,
            &format!("/v1/local/blocked-ops/{encoded}/rekey"),
            Some(req),
        )
        .await
    }

    pub async fn list_plugins(&self) -> Result<PluginDiscoveryReportDto, TransportError> {
        self.get_json("/v1/local/plugins").await
    }

    pub async fn get_plugin_options(&self, plugin_id: &str) -> Result<serde_json::Value, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(plugin_id.as_bytes()).collect::<String>();
        self.get_json(&format!("/v1/local/plugins/{encoded}/options"))
            .await
    }

    pub async fn get_plugin_options_typed(
        &self,
        plugin_id: &str,
    ) -> Result<PluginOptionsResponse, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(plugin_id.as_bytes()).collect::<String>();
        self.get_json(&format!("/v1/local/plugins/{encoded}/options"))
            .await
    }

    pub async fn put_plugin_options(
        &self,
        plugin_id: &str,
        req: &PutPluginOptionsRequest,
    ) -> Result<serde_json::Value, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(plugin_id.as_bytes()).collect::<String>();
        self.request_json_once(
            Method::PUT,
            &format!("/v1/local/plugins/{encoded}/options"),
            Some(req),
        )
        .await
    }

    pub async fn put_plugin_options_typed(
        &self,
        plugin_id: &str,
        req: &PutPluginOptionsRequest,
    ) -> Result<PluginOptionsResponse, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(plugin_id.as_bytes()).collect::<String>();
        self.request_json_once(
            Method::PUT,
            &format!("/v1/local/plugins/{encoded}/options"),
            Some(req),
        )
        .await
    }

    pub async fn uninstall_plugin(&self, id: &str) -> Result<PluginUninstallResponse, TransportError> {
        self.uninstall_plugin_with_purge(id, false).await
    }

    pub async fn uninstall_plugin_with_purge(
        &self,
        id: &str,
        purge_config: bool,
    ) -> Result<PluginUninstallResponse, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(id.as_bytes()).collect::<String>();
        let path = if purge_config {
            format!("/v1/local/plugins/{encoded}?purge_config=true")
        } else {
            format!("/v1/local/plugins/{encoded}")
        };
        self.request_json_once::<(), PluginUninstallResponse>(Method::DELETE, &path, None)
            .await
    }

    pub async fn invoke_tier1_plugin(
        &self,
        plugin_id: &str,
        req: &InvokeTier1PluginRequest,
    ) -> Result<serde_json::Value, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(plugin_id.as_bytes()).collect::<String>();
        self.request_json_once(
            Method::POST,
            &format!("/v1/local/plugins/{encoded}/invoke"),
            Some(req),
        )
        .await
    }

    // ---------- Stage D: Clipboard, Block History, Trash, Devices & Space ----------

    pub async fn list_clips(
        &self,
        limit: Option<usize>,
        before_id: Option<&str>,
        kind: Option<&str>,
        query: Option<&str>,
    ) -> Result<ClipListResponse, TransportError> {
        let encoded = {
            let mut qs = url::form_urlencoded::Serializer::new(String::new());
            if let Some(lim) = limit {
                qs.append_pair("limit", &lim.to_string());
            }
            if let Some(b) = before_id.filter(|s| !s.is_empty()) {
                qs.append_pair("before_id", b);
            }
            if let Some(k) = kind.filter(|s| !s.is_empty()) {
                qs.append_pair("kind", k);
            }
            if let Some(q) = query.filter(|s| !s.is_empty()) {
                qs.append_pair("q", q);
            }
            qs.finish()
        };
        let path = if encoded.is_empty() {
            "/v1/local/clip".to_string()
        } else {
            format!("/v1/local/clip?{encoded}")
        };
        self.get_json(&path).await
    }

    pub async fn post_clip(&self, req: &PostClipRequest) -> Result<serde_json::Value, TransportError> {
        if req.kind == "image" {
            let mime = req.mime.as_deref().unwrap_or("");
            mynote_core::clip::validate_clip_image_mime(mime).map_err(|e| TransportError::Api {
                status: 400,
                body: ApiErrorBody {
                    code: e.code().as_str().to_string(),
                    message: e.message().to_string(),
                    hint: Some(e.hint().to_string()),
                    retryable: Some(false),
                    details: None,
                },
            })?;
        }
        self.request_json_once(Method::POST, "/v1/local/clip", Some(req))
            .await
    }

    pub async fn get_clip_blob(&self, clip_id: &str) -> Result<(String, Vec<u8>), TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(clip_id.as_bytes()).collect::<String>();
        let path = format!("/v1/local/clip/{encoded}/blob");
        match self.get_bytes_with_content_type_once(&path).await {
            Err(TransportError::Unauthorized) => {
                self.authenticate().await?;
                self.get_bytes_with_content_type_once(&path).await
            }
            other => other,
        }
    }

    pub async fn delete_clip(&self, clip_id: &str) -> Result<serde_json::Value, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(clip_id.as_bytes()).collect::<String>();
        self.request_json_once::<(), serde_json::Value>(
            Method::DELETE,
            &format!("/v1/local/clip/{encoded}"),
            None,
        )
        .await
    }

    pub async fn clear_clips(&self, scope: &str) -> Result<ClipClearResponse, TransportError> {
        let path = {
            let mut qs = url::form_urlencoded::Serializer::new(String::new());
            if !scope.trim().is_empty() {
                qs.append_pair("scope", scope.trim());
            }
            let encoded = qs.finish();
            if encoded.is_empty() {
                "/v1/local/clip".to_string()
            } else {
                format!("/v1/local/clip?{encoded}")
            }
        };
        self.request_json_once::<(), ClipClearResponse>(Method::DELETE, &path, None)
            .await
    }

    pub async fn prune_clips(&self, req: &ClipPruneRequest) -> Result<ClipPruneResponse, TransportError> {
        self.request_json_once(Method::POST, "/v1/local/clip/prune", Some(req))
            .await
    }

    pub async fn apply_clip(&self, clip_id: &str) -> Result<ApplyClipResponse, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(clip_id.as_bytes()).collect::<String>();
        self.request_json_once::<(), ApplyClipResponse>(
            Method::POST,
            &format!("/v1/local/clip/{encoded}/apply"),
            None,
        )
        .await
    }

    pub async fn undo_clip(&self) -> Result<UndoClipResponse, TransportError> {
        self.request_json_once::<(), UndoClipResponse>(Method::POST, "/v1/local/clip/undo", None)
            .await
    }

    pub async fn promote_clip(
        &self,
        clip_id: &str,
        req: &PromoteClipRequest,
    ) -> Result<PromoteClipResponse, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(clip_id.as_bytes()).collect::<String>();
        self.request_json_once(
            Method::POST,
            &format!("/v1/local/clip/{encoded}/promote"),
            Some(req),
        )
        .await
    }

    pub async fn patch_clip_watch(
        &self,
        req: &PatchClipWatchRequest,
    ) -> Result<ClipWatchConfigDto, TransportError> {
        self.request_json_once(Method::PATCH, "/v1/local/clip/watch", Some(req))
            .await
    }

    pub async fn block_history(
        &self,
        block_id: &str,
        limit: Option<usize>,
    ) -> Result<Vec<HistoryEntryDto>, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(block_id.as_bytes()).collect::<String>();
        let path = match limit {
            Some(l) => format!("/v1/local/blocks/{encoded}/history?limit={l}"),
            None => format!("/v1/local/blocks/{encoded}/history"),
        };
        self.get_json(&path).await
    }

    pub async fn block_history_op(
        &self,
        block_id: &str,
        op_id: &str,
    ) -> Result<BlockHistoryContentDto, TransportError> {
        let b = url::form_urlencoded::byte_serialize(block_id.as_bytes()).collect::<String>();
        let o = url::form_urlencoded::byte_serialize(op_id.as_bytes()).collect::<String>();
        self.get_json(&format!("/v1/local/blocks/{b}/history/{o}")).await
    }

    pub async fn revert_block(
        &self,
        block_id: &str,
        req: &RevertBlockRequest,
    ) -> Result<BlockDto, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(block_id.as_bytes()).collect::<String>();
        self.request_json_once(
            Method::POST,
            &format!("/v1/local/blocks/{encoded}/revert"),
            Some(req),
        )
        .await
    }

    pub async fn purge_block_history(
        &self,
        block_id: &str,
        req: &PurgeHistoryRequest,
    ) -> Result<PurgeHistoryResponse, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(block_id.as_bytes()).collect::<String>();
        self.request_json_once(
            Method::POST,
            &format!("/v1/local/blocks/{encoded}/purge-history"),
            Some(req),
        )
        .await
    }

    pub async fn list_trash(&self) -> Result<Vec<TrashItemDto>, TransportError> {
        self.get_json("/v1/local/trash").await
    }

    pub async fn restore_trash_tier1(&self, block_id: &str) -> Result<BlockDto, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(block_id.as_bytes()).collect::<String>();
        self.request_json_once::<(), BlockDto>(
            Method::POST,
            &format!("/v1/local/trash/{encoded}/restore"),
            None,
        )
        .await
    }

    pub async fn list_devices(&self) -> Result<serde_json::Value, TransportError> {
        self.get_json("/v1/local/devices").await
    }

    pub async fn list_devices_typed(&self) -> Result<DevicesListResponse, TransportError> {
        self.get_json("/v1/local/devices").await
    }

    pub async fn sync_now(&self) -> Result<SyncNowResponse, TransportError> {
        self.request_json_once::<(), SyncNowResponse>(Method::POST, "/v1/local/sync/now", None)
            .await
    }

    pub async fn get_upgrade_status(&self) -> Result<crate::protocol::UpgradeStatusResponse, TransportError> {
        self.get_json("/v1/local/upgrade/status").await
    }

    pub async fn prepare_upgrade(
        &self,
        req: &crate::protocol::UpgradePrepareRequest,
    ) -> Result<crate::protocol::UpgradePrepareResponse, TransportError> {
        self.request_json_once(Method::POST, "/v1/local/upgrade/prepare", Some(req))
            .await
    }

    pub async fn commit_upgrade(
        &self,
        req: &crate::protocol::UpgradeCommitRequest,
    ) -> Result<crate::protocol::UpgradeJobStatusDto, TransportError> {
        self.request_json_once(Method::POST, "/v1/local/upgrade/commit", Some(req))
            .await
    }

    pub async fn prepare_device_action(
        &self,
        req: &DeviceActionPrepareRequest,
    ) -> Result<DeviceActionPrepareResponse, TransportError> {
        self.request_json_once(Method::POST, "/v1/local/devices/actions/prepare", Some(req))
            .await
    }

    pub async fn commit_device_action(
        &self,
        req: &DeviceActionCommitRequest,
    ) -> Result<serde_json::Value, TransportError> {
        self.request_json_once(Method::POST, "/v1/local/devices/actions/commit", Some(req))
            .await
    }

    pub async fn space_create(&self, req: &SpaceCreateRequest) -> Result<serde_json::Value, TransportError> {
        self.request_json_once(Method::POST, "/v1/local/space/create", Some(req))
            .await
    }

    pub async fn space_claim(&self, req: &SpaceClaimRequest) -> Result<serde_json::Value, TransportError> {
        self.request_json_once(Method::POST, "/v1/local/space/claim", Some(req))
            .await
    }

    pub async fn space_recover(
        &self,
        req: &SpaceRecoverRequest,
    ) -> Result<serde_json::Value, TransportError> {
        self.request_json_once(Method::POST, "/v1/local/space/recover", Some(req))
            .await
    }

    pub async fn get_piclist_config(&self) -> Result<PiclistConfigViewDto, TransportError> {
        self.get_json("/v1/local/piclist/config").await
    }

    pub async fn upload_piclist_image(
        &self,
        req: &PiclistUploadRequest,
    ) -> Result<PiclistUploadResponse, TransportError> {
        self.request_json_once(Method::POST, "/v1/local/piclist/upload", Some(req))
            .await
    }

    pub async fn get_piclist_proxied_image(
        &self,
        external_url: &str,
    ) -> Result<(String, Vec<u8>), TransportError> {
        let qs = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("url", external_url)
            .finish();
        let path = format!("/v1/local/piclist/image?{qs}");
        match self.get_bytes_with_content_type_once(&path).await {
            Err(TransportError::Unauthorized) => {
                self.authenticate().await?;
                self.get_bytes_with_content_type_once(&path).await
            }
            other => other,
        }
    }

    /// Fetch verified Tier 2 `.wasm` bytes from `GET /v1/local/plugins/{id}/module.wasm`.
    /// Enforces SEC-05 `Host`, `Cookie`, and zero-redirect policy.
    pub async fn fetch_plugin_wasm(&self, plugin_id: &str) -> Result<Vec<u8>, TransportError> {
        let encoded = url::form_urlencoded::byte_serialize(plugin_id.as_bytes()).collect::<String>();
        let path = format!("/v1/local/plugins/{encoded}/module.wasm");
        let (_content_type, bytes) = match self.get_bytes_with_content_type_once(&path).await {
            Err(TransportError::Unauthorized) => {
                self.authenticate().await?;
                self.get_bytes_with_content_type_once(&path).await?
            }
            other => other?,
        };
        Ok(bytes)
    }

    async fn get_bytes_with_content_type_once(
        &self,
        path: &str,
    ) -> Result<(String, Vec<u8>), TransportError> {
        let sess = self.require_session()?;
        let url = format!("http://localhost:{}{}", sess.port, path);
        let mut headers = HeaderMap::new();
        headers.insert(
            HOST,
            HeaderValue::from_str(&format!("localhost:{}", sess.port))
                .map_err(|e| TransportError::Protocol(e.to_string()))?,
        );
        headers.insert(
            COOKIE,
            HeaderValue::from_str(&sess.cookie.header_value())
                .map_err(|e| TransportError::Protocol(e.to_string()))?,
        );
        if let Some(obs) = &self.wire_observer {
            obs("GET", path, "");
        }

        let resp = self
            .http
            .get(&url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| TransportError::Network(format!("Failed fetching local binary asset: {e}")))?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(TransportError::RedirectRefused {
                status: status.as_u16(),
            });
        }
        if status == StatusCode::UNAUTHORIZED {
            return Err(TransportError::Unauthorized);
        }
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            let err_body = serde_json::from_str::<ApiEnvelope<serde_json::Value>>(&text)
                .ok()
                .and_then(|e| e.error)
                .unwrap_or_else(|| fallback_api_error(status));
            return Err(map_http_error(status, err_body));
        }
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_string();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| TransportError::Network(format!("Failed reading local binary response: {e}")))?;
        Ok((content_type, bytes.to_vec()))
    }

    /// Raw probe used only by negative security tests (verifies Daemon rejects Tier 2 format/invoke).
    pub async fn post_raw_json(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, TransportError> {
        self.request_json_once(Method::POST, path, Some(body)).await
    }

    /// Connect to `/v1/local/ws` with strict SEC-05 `Host`, `Origin`, and `Cookie` headers.
    pub async fn connect_ws(
        &self,
    ) -> Result<
        tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
        TransportError,
    > {
        let sess = self.require_session()?;
        let ws_url = format!("ws://localhost:{}/v1/local/ws", sess.port);
        let mut req = ws_url
            .into_client_request()
            .map_err(|e| TransportError::Protocol(format!("Failed building WS request: {e}")))?;
        let headers = req.headers_mut();
        headers.insert(
            HOST,
            HeaderValue::from_str(&format!("localhost:{}", sess.port))
                .map_err(|e| TransportError::Protocol(e.to_string()))?,
        );
        headers.insert(
            ORIGIN,
            HeaderValue::from_str(&format!("http://localhost:{}", sess.port))
                .map_err(|e| TransportError::Protocol(e.to_string()))?,
        );
        headers.insert(
            COOKIE,
            HeaderValue::from_str(&sess.cookie.header_value())
                .map_err(|e| TransportError::Protocol(e.to_string()))?,
        );

        let (stream, _resp) = tokio_tungstenite::connect_async(req)
            .await
            .map_err(|e| TransportError::Network(format!("WS handshake failed: {e}")))?;
        Ok(stream)
    }

    /// Read the next decoded `LocalWsFrame` from an open WS stream (`None` means closed).
    pub async fn next_ws_frame(
        stream: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    ) -> Option<Result<LocalWsFrame, TransportError>> {
        while let Some(msg_res) = stream.next().await {
            match msg_res {
                Ok(Message::Text(txt)) => {
                    return Some(
                        serde_json::from_str::<LocalWsFrame>(txt.as_ref())
                            .map_err(|e| TransportError::Protocol(format!("Failed parsing WS frame: {e}"))),
                    );
                }
                Ok(Message::Close(_)) => return None,
                Ok(Message::Ping(_)) | Ok(Message::Pong(_)) | Ok(Message::Binary(_)) => continue,
                Ok(Message::Frame(_)) => continue,
                Err(e) => {
                    return Some(Err(TransportError::Network(format!("WS read interrupted: {e}"))));
                }
            }
        }
        None
    }
}

fn fallback_api_error(status: StatusCode) -> ApiErrorBody {
    ApiErrorBody {
        code: format!("HTTP_{}", status.as_u16()),
        message: format!("HTTP {}", status.as_u16()),
        hint: None,
        retryable: None,
        details: None,
    }
}

fn map_http_error(status: StatusCode, err_body: ApiErrorBody) -> TransportError {
    if status == StatusCode::FORBIDDEN {
        return TransportError::Forbidden {
            code: err_body.code,
            message: err_body.message,
        };
    }
    if status == StatusCode::UPGRADE_REQUIRED || err_body.code == "CLIENT_UPGRADE_REQUIRED" {
        return TransportError::UpgradeRequired(err_body);
    }
    if err_body.code == "HEAD_MISMATCH" || status == StatusCode::CONFLICT {
        return TransportError::HeadMismatch(err_body);
    }
    TransportError::Api {
        status: status.as_u16(),
        body: err_body,
    }
}

#[path = "transport_share.rs"]
mod transport_share;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_426_surfaces_upgrade_required_cleanly() {
        let body = ApiErrorBody {
            code: "CLIENT_UPGRADE_REQUIRED".to_string(),
            message: "please upgrade to >= 0.8.0".to_string(),
            hint: Some("run brew upgrade mynote".to_string()),
            retryable: Some(false),
            details: None,
        };
        let err = map_http_error(StatusCode::UPGRADE_REQUIRED, body);
        assert!(err.is_upgrade_required());
        assert_eq!(
            err.api_error().map(|b| b.code.as_str()),
            Some("CLIENT_UPGRADE_REQUIRED")
        );
        let msg = err.to_string();
        assert!(msg.contains("426"));
        assert!(msg.contains("CLIENT_UPGRADE_REQUIRED"));
    }

    #[test]
    fn head_mismatch_and_forbidden_mapping_preserved() {
        let conflict = map_http_error(
            StatusCode::CONFLICT,
            ApiErrorBody {
                code: "HEAD_MISMATCH".to_string(),
                message: "stale".to_string(),
                hint: None,
                retryable: None,
                details: None,
            },
        );
        assert!(matches!(conflict, TransportError::HeadMismatch(_)));

        let forbidden = map_http_error(
            StatusCode::FORBIDDEN,
            ApiErrorBody {
                code: "AUTH_REQUIRED".to_string(),
                message: "bad origin".to_string(),
                hint: None,
                retryable: None,
                details: None,
            },
        );
        assert!(matches!(forbidden, TransportError::Forbidden { .. }));
    }
}
