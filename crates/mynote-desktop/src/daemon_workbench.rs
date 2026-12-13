use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState, InputEvent};
use gpui_kit::component::{VirtualListScrollHandle, v_virtual_list};
use gpui_kit::{
    App, Context, Entity, EntityInputHandler, InteractiveElement, IntoElement, ParentElement,
    Pixels, Render, ScrollStrategy, SharedString, Size, StatefulInteractiveElement, Styled,
    Subscription, Window, div, px, rgb, size,
};
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::plugin::PluginSlot;
use zeroize::Zeroizing;

use crate::corpus::{BlockId, BlockRecord, BlockViewMode};
use crate::editor_pool::{DEFAULT_EDITOR_LRU_CAPACITY, EditorPool};
use crate::markdown::{MarkdownSecurityAudit, build_safe_markdown_view};
use crate::mermaid::MermaidTextureCache;
use crate::platform_shell::{DesktopPlatformPolicy, LifecycleDecision, evaluate_window_close};
use crate::plugin_view::render_declarative_plugin_result;
use crate::protocol::{
    BlockDto, BootstrapResponse, ClipListResponse, CreateBlockRequest, HistoryEntryDto,
    LocalWsFrame, PatchBlockRequest, PutVaultHeaderRequest, ResolveBlockRequest, TrashItemDto,
    VaultHeaderDto,
};
use crate::sync_engine::{
    ConflictState, ConnectionGen, ExitGuard, SaveDispatch, SyncEffect, SyncEngine,
};
use crate::tier2_plugin_host::{Tier2PluginOutcome, Tier2PluginRequest, Tier2PluginWorker};
use crate::transport::{LocalDaemonClient, TransportError};
use crate::vault_runtime::{
    AtomicLockOutcome, VaultRuntime, extract_existing_key_material,
};
use crate::workbench_panels::{
    ActiveDrawer, ClipboardDrawerState, HistoryPanelState, SpaceDevicePanelState, TrashPanelState,
    render_active_drawer,
};

enum BgCommand {
    ConnectAndBootstrap {
        conn_gen: ConnectionGen,
    },
    LoadBuffer {
        conn_gen: ConnectionGen,
        buffer_id: String,
        req_seq: u64,
    },
    CreateBlock {
        buffer_id: String,
    },
    CreateTier2Block {
        request: CreateBlockRequest,
    },
    SaveBlock(SaveDispatch),
    SaveTier2Block {
        conn_gen: ConnectionGen,
        request_id: u64,
        block_id: String,
        request: PatchBlockRequest,
    },
    FlushSealedCommit {
        commit_id: u64,
        block_id: String,
        request: PatchBlockRequest,
    },
    PutVaultHeader {
        request: PutVaultHeaderRequest,
    },
    ResolveBlock {
        conn_gen: ConnectionGen,
        block_id: String,
        request: ResolveBlockRequest,
    },
    RefreshBlockForMismatch {
        conn_gen: ConnectionGen,
        request_id: u64,
        buffer_id: String,
        block_id: String,
    },
    RunTier2Plugin {
        vault_gen: u64,
        block_id: String,
        plugin_id: String,
        slot: PluginSlot,
        action: String,
        content: Zeroizing<String>,
        lang: String,
    },
    LoadClipboard {
        before_id: Option<String>,
        kind: Option<String>,
        query: Option<String>,
        append: bool,
    },
    LoadBlockHistory {
        block_id: String,
        is_locked: bool,
    },
    LoadTrash,
    Shutdown,
}

enum BgEvent {
    BootstrapOk {
        conn_gen: ConnectionGen,
        port: u16,
        resp: BootstrapResponse,
    },
    ConnectFailed {
        conn_gen: ConnectionGen,
        message: String,
    },
    BufferBlocksOk {
        conn_gen: ConnectionGen,
        buffer_id: String,
        req_seq: u64,
        blocks: Vec<BlockDto>,
    },
    SaveOk {
        conn_gen: ConnectionGen,
        request_id: u64,
        updated: BlockDto,
    },
    SaveHeadMismatch {
        conn_gen: ConnectionGen,
        request_id: u64,
        block_id: String,
    },
    SaveUnknownOutcome {
        conn_gen: ConnectionGen,
        request_id: u64,
        block_id: String,
        message: String,
    },
    SealedCommitOk {
        commit_id: u64,
        updated: BlockDto,
    },
    SealedCommitFailed {
        commit_id: u64,
        block_id: String,
        message: String,
    },
    VaultHeaderPutOk {
        header: VaultHeaderDto,
    },
    Tier2PluginDone {
        outcome: Tier2PluginOutcome,
    },
    Tier2PluginErr {
        vault_gen: u64,
        block_id: String,
        plugin_id: String,
        message: String,
    },
    ClipboardPageOk {
        page: ClipListResponse,
        append: bool,
    },
    BlockHistoryOk {
        block_id: String,
        is_locked: bool,
        entries: Vec<HistoryEntryDto>,
    },
    TrashListOk {
        items: Vec<TrashItemDto>,
    },
    MismatchLatestBlock {
        conn_gen: ConnectionGen,
        request_id: u64,
        latest: BlockDto,
    },
    ResolveOk {
        conn_gen: ConnectionGen,
        resolved: BlockDto,
    },
    WsFrame {
        conn_gen: ConnectionGen,
        frame: LocalWsFrame,
    },
    WsDisconnected {
        conn_gen: ConnectionGen,
        reason: String,
    },
    StatusNotice(String),
}

struct BgBridge {
    cmd_tx: tokio::sync::mpsc::UnboundedSender<BgCommand>,
    evt_rx: std::sync::mpsc::Receiver<BgEvent>,
    _thread: std::thread::JoinHandle<()>,
}

impl BgBridge {
    fn spawn(data_dir: PathBuf) -> Self {
        let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel::<BgCommand>();
        let (evt_tx, evt_rx) = std::sync::mpsc::channel::<BgEvent>();
        let thread = std::thread::Builder::new()
            .name("gpui-daemon-transport".to_string())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .expect("build daemon transport tokio runtime");

                rt.block_on(async move {
                    let client = match LocalDaemonClient::new(&data_dir) {
                        Ok(c) => c,
                        Err(e) => {
                            let _ = evt_tx.send(BgEvent::ConnectFailed {
                                conn_gen: ConnectionGen(1),
                                message: e.to_string(),
                            });
                            return;
                        }
                    };
                    let tier2_worker = Arc::new(Tier2PluginWorker::spawn());
                    let mut ws_abort: Option<tokio::task::AbortHandle> = None;

                    while let Some(cmd) = cmd_rx.recv().await {
                        match cmd {
                            BgCommand::Shutdown => {
                                if let Some(h) = ws_abort.take() {
                                    h.abort();
                                }
                                break;
                            }
                            BgCommand::ConnectAndBootstrap { conn_gen } => {
                                if let Some(h) = ws_abort.take() {
                                    h.abort();
                                }
                                match client.authenticate().await {
                                    Ok(port) => {
                                        let ws_res = client.connect_ws().await;
                                        match (ws_res, client.bootstrap().await) {
                                            (Ok(mut ws_stream), Ok(resp)) => {
                                                let _ = evt_tx.send(BgEvent::BootstrapOk {
                                                    conn_gen,
                                                    port,
                                                    resp,
                                                });
                                                let tx_ws = evt_tx.clone();
                                                let handle = tokio::spawn(async move {
                                                    while let Some(item) =
                                                        LocalDaemonClient::next_ws_frame(&mut ws_stream)
                                                            .await
                                                    {
                                                        match item {
                                                            Ok(frame) => {
                                                                if tx_ws
                                                                    .send(BgEvent::WsFrame {
                                                                        conn_gen,
                                                                        frame,
                                                                    })
                                                                    .is_err()
                                                                {
                                                                    break;
                                                                }
                                                            }
                                                            Err(err) => {
                                                                let _ = tx_ws.send(
                                                                    BgEvent::WsDisconnected {
                                                                        conn_gen,
                                                                        reason: err.to_string(),
                                                                    },
                                                                );
                                                                break;
                                                            }
                                                        }
                                                    }
                                                    let _ = tx_ws.send(BgEvent::WsDisconnected {
                                                        conn_gen,
                                                        reason: "本地 Daemon WebSocket 已关闭"
                                                            .to_string(),
                                                    });
                                                });
                                                ws_abort = Some(handle.abort_handle());
                                            }
                                            (Err(e), _) | (_, Err(e)) => {
                                                let _ = evt_tx.send(BgEvent::ConnectFailed {
                                                    conn_gen,
                                                    message: e.to_string(),
                                                });
                                            }
                                        }
                                    }
                                    Err(err) => {
                                        let _ = evt_tx.send(BgEvent::ConnectFailed {
                                            conn_gen,
                                            message: err.to_string(),
                                        });
                                    }
                                }
                            }
                            BgCommand::LoadBuffer {
                                conn_gen,
                                buffer_id,
                                req_seq,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.list_blocks(&buffer_id).await {
                                        Ok(blocks) => {
                                            let _ = tx.send(BgEvent::BufferBlocksOk {
                                                conn_gen,
                                                buffer_id,
                                                req_seq,
                                                blocks,
                                            });
                                        }
                                        Err(e) => {
                                            let _ = tx.send(BgEvent::StatusNotice(format!(
                                                "拉取笔记失败：{e}"
                                            )));
                                        }
                                    }
                                });
                            }
                            BgCommand::CreateBlock { buffer_id } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c
                                        .create_block(&CreateBlockRequest::tier1(
                                            buffer_id,
                                            "markdown".to_string(),
                                            String::new(),
                                        ))
                                        .await
                                    {
                                        Ok(dto) => {
                                            let _ = tx.send(BgEvent::StatusNotice(format!(
                                                "已新建块 {}",
                                                dto.id
                                            )));
                                        }
                                        Err(e) => {
                                            let _ = tx.send(BgEvent::StatusNotice(format!(
                                                "新建块失败：{e}"
                                            )));
                                        }
                                    }
                                });
                            }
                            BgCommand::CreateTier2Block { request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.create_block(&request).await {
                                        Ok(dto) => {
                                            let _ = tx.send(BgEvent::StatusNotice(format!(
                                                "已新建受保护块 {}",
                                                dto.id
                                            )));
                                        }
                                        Err(e) => {
                                            let _ = tx.send(BgEvent::StatusNotice(format!(
                                                "新建受保护块失败：{e}"
                                            )));
                                        }
                                    }
                                });
                            }
                            BgCommand::SaveBlock(dispatch) => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let res = c
                                        .patch_block(
                                            &dispatch.block_id,
                                            &PatchBlockRequest {
                                                expected_heads: dispatch.expected_heads,
                                                content: Some(dispatch.content),
                                                op_id: None,
                                                key_id: None,
                                                mnb1_b64: None,
                                                mnw1_b64: None,
                                                public_hint: None,
                                                lang: None,
                                                actor: Some("human".to_string()),
                                            },
                                        )
                                        .await;
                                    match res {
                                        Ok(updated) => {
                                            let _ = tx.send(BgEvent::SaveOk {
                                                conn_gen: dispatch.generation,
                                                request_id: dispatch.request_id,
                                                updated,
                                            });
                                        }
                                        Err(TransportError::HeadMismatch(_)) => {
                                            let _ = tx.send(BgEvent::SaveHeadMismatch {
                                                conn_gen: dispatch.generation,
                                                request_id: dispatch.request_id,
                                                block_id: dispatch.block_id,
                                            });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgEvent::SaveUnknownOutcome {
                                                conn_gen: dispatch.generation,
                                                request_id: dispatch.request_id,
                                                block_id: dispatch.block_id,
                                                message: err.to_string(),
                                            });
                                        }
                                    }
                                });
                            }
                            BgCommand::SaveTier2Block {
                                conn_gen,
                                request_id,
                                block_id,
                                request,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.patch_block(&block_id, &request).await {
                                        Ok(updated) => {
                                            let _ = tx.send(BgEvent::SaveOk {
                                                conn_gen,
                                                request_id,
                                                updated,
                                            });
                                        }
                                        Err(TransportError::HeadMismatch(_)) => {
                                            let _ = tx.send(BgEvent::SaveHeadMismatch {
                                                conn_gen,
                                                request_id,
                                                block_id,
                                            });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgEvent::SaveUnknownOutcome {
                                                conn_gen,
                                                request_id,
                                                block_id,
                                                message: err.to_string(),
                                            });
                                        }
                                    }
                                });
                            }
                            BgCommand::FlushSealedCommit {
                                commit_id,
                                block_id,
                                request,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.patch_block(&block_id, &request).await {
                                        Ok(updated) => {
                                            let _ = tx.send(BgEvent::SealedCommitOk {
                                                commit_id,
                                                updated,
                                            });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgEvent::SealedCommitFailed {
                                                commit_id,
                                                block_id,
                                                message: err.to_string(),
                                            });
                                        }
                                    }
                                });
                            }
                            BgCommand::PutVaultHeader { request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.put_vault_header(&request).await {
                                        Ok(header) => {
                                            let _ = tx.send(BgEvent::VaultHeaderPutOk { header });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgEvent::StatusNotice(format!(
                                                "更新 VaultHeader 失败：{err}"
                                            )));
                                        }
                                    }
                                });
                            }
                            BgCommand::RefreshBlockForMismatch {
                                conn_gen,
                                request_id,
                                buffer_id,
                                block_id,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    if let Ok(list) = c.list_blocks(&buffer_id).await {
                                        if let Some(latest) =
                                            list.into_iter().find(|b| b.id == block_id)
                                        {
                                            let _ = tx.send(BgEvent::MismatchLatestBlock {
                                                conn_gen,
                                                request_id,
                                                latest,
                                            });
                                        }
                                    }
                                });
                            }
                            BgCommand::ResolveBlock {
                                conn_gen,
                                block_id,
                                request,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.resolve_block(&block_id, &request).await {
                                        Ok(resolved) => {
                                            let _ = tx.send(BgEvent::ResolveOk {
                                                conn_gen,
                                                resolved,
                                            });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgEvent::StatusNotice(format!(
                                                "冲突解决失败：{err}"
                                            )));
                                        }
                                    }
                                });
                            }
                            BgCommand::RunTier2Plugin {
                                vault_gen,
                                block_id,
                                plugin_id,
                                slot,
                                action,
                                content,
                                lang,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                let worker = tier2_worker.clone();
                                tokio::spawn(async move {
                                    match c.fetch_plugin_wasm(&plugin_id).await {
                                        Ok(wasm_bytes) => {
                                            let mut req = Tier2PluginRequest::new(
                                                vault_gen,
                                                plugin_id.clone(),
                                                slot,
                                                action,
                                                content.as_str().to_string(),
                                                lang,
                                            );
                                            req.block_id = Some(block_id.clone());
                                            let rx = worker.submit(wasm_bytes, req);
                                            let joined = tokio::task::spawn_blocking(move || rx.recv()).await;
                                            match joined {
                                                Ok(Ok(Ok(outcome))) => {
                                                    let _ = tx.send(BgEvent::Tier2PluginDone { outcome });
                                                }
                                                Ok(Ok(Err((err_gen, err)))) => {
                                                    let _ = tx.send(BgEvent::Tier2PluginErr {
                                                        vault_gen: err_gen,
                                                        block_id,
                                                        plugin_id,
                                                        message: err.message().to_string(),
                                                    });
                                                }
                                                _ => {
                                                    let _ = tx.send(BgEvent::Tier2PluginErr {
                                                        vault_gen,
                                                        block_id,
                                                        plugin_id,
                                                        message: "Tier 2 WASM 工作线程异常中止".to_string(),
                                                    });
                                                }
                                            }
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgEvent::Tier2PluginErr {
                                                vault_gen,
                                                block_id,
                                                plugin_id,
                                                message: err.to_string(),
                                            });
                                        }
                                    }
                                });
                            }
                            BgCommand::LoadClipboard {
                                before_id,
                                kind,
                                query,
                                append,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c
                                        .list_clips(
                                            Some(50),
                                            before_id.as_deref(),
                                            kind.as_deref(),
                                            query.as_deref(),
                                        )
                                        .await
                                    {
                                        Ok(page) => {
                                            let _ = tx.send(BgEvent::ClipboardPageOk { page, append });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgEvent::StatusNotice(format!(
                                                "拉取剪贴板失败：{err}"
                                            )));
                                        }
                                    }
                                });
                            }
                            BgCommand::LoadBlockHistory {
                                block_id,
                                is_locked,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.block_history(&block_id, Some(50)).await {
                                        Ok(entries) => {
                                            let _ = tx.send(BgEvent::BlockHistoryOk {
                                                block_id,
                                                is_locked,
                                                entries,
                                            });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgEvent::StatusNotice(format!(
                                                "拉取块历史失败：{err}"
                                            )));
                                        }
                                    }
                                });
                            }
                            BgCommand::LoadTrash => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.list_trash().await {
                                        Ok(items) => {
                                            let _ = tx.send(BgEvent::TrashListOk { items });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgEvent::StatusNotice(format!(
                                                "拉取回收站失败：{err}"
                                            )));
                                        }
                                    }
                                });
                            }
                        }
                    }
                });
            })
            .expect("spawn daemon transport thread");

        Self {
            cmd_tx,
            evt_rx,
            _thread: thread,
        }
    }

    fn send(&self, cmd: BgCommand) {
        let _ = self.cmd_tx.send(cmd);
    }
}

impl Drop for BgBridge {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(BgCommand::Shutdown);
    }
}

/// Live Stage B/C GPUI workbench connected to an isolated/local `mynote` Daemon over IPC + SEC-05 HTTP/WS,
/// hosting the shared `mynote-core` VaultSession and dedicated-thread zero-import `wasmi` Tier 2 plugins.
pub struct DaemonWorkbenchView {
    data_dir: PathBuf,
    bridge: BgBridge,
    sync: SyncEngine,
    vault: VaultRuntime,
    connected_port: Option<u16>,
    offline_guidance: Option<SharedString>,
    alert_banner: Option<SharedString>,
    status_note: SharedString,
    search_hits: Vec<String>,
    active_drawer: ActiveDrawer,
    clipboard_drawer: ClipboardDrawerState,
    history_panel: HistoryPanelState,
    trash_panel: TrashPanelState,
    devices_panel: SpaceDevicePanelState,
    platform_policy: DesktopPlatformPolicy,
    id_map: HashMap<String, BlockId>,
    reverse_id_map: HashMap<BlockId, String>,
    next_local_id: u64,
    view_modes: HashMap<String, BlockViewMode>,
    focused_block_id: Option<String>,
    editor_pool: EditorPool,
    scroll_handle: VirtualListScrollHandle,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
    last_viewport_width: f32,
    _poll_task: gpui_kit::Task<()>,
}

impl DaemonWorkbenchView {
    pub fn new(data_dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let bridge = BgBridge::spawn(data_dir.clone());
        let sync = SyncEngine::new();
        bridge.send(BgCommand::ConnectAndBootstrap {
            conn_gen: sync.generation(),
        });

        let poll_task = cx.spawn_in(window, async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let keep_going = cx.update(|window, app| {
                    weak.update(app, |this, cx| {
                        this.drain_bg_events(window, cx);
                    })
                    .is_ok()
                });
                if !keep_going.unwrap_or(false) {
                    break;
                }
            }
        });

        Self {
            data_dir,
            bridge,
            sync,
            vault: VaultRuntime::new(),
            connected_port: None,
            offline_guidance: None,
            alert_banner: None,
            status_note: SharedString::from("正在经 IPC 连接本机 Daemon..."),
            search_hits: Vec::new(),
            active_drawer: ActiveDrawer::None,
            clipboard_drawer: ClipboardDrawerState::default(),
            history_panel: HistoryPanelState::default(),
            trash_panel: TrashPanelState::default(),
            devices_panel: SpaceDevicePanelState::default(),
            platform_policy: DesktopPlatformPolicy::detect_current(),
            id_map: HashMap::new(),
            reverse_id_map: HashMap::new(),
            next_local_id: 1,
            view_modes: HashMap::new(),
            focused_block_id: None,
            editor_pool: EditorPool::new(DEFAULT_EDITOR_LRU_CAPACITY),
            scroll_handle: VirtualListScrollHandle::new(),
            mermaid_cache: MermaidTextureCache::new(),
            security_audit: MarkdownSecurityAudit::new(),
            last_viewport_width: 1080.0,
            _poll_task: poll_task,
        }
    }

    pub fn sync_engine(&self) -> &SyncEngine {
        &self.sync
    }

    pub fn vault_runtime(&self) -> &VaultRuntime {
        &self.vault
    }

    pub fn platform_policy(&self) -> &DesktopPlatformPolicy {
        &self.platform_policy
    }

    pub fn active_drawer(&self) -> ActiveDrawer {
        self.active_drawer
    }

    pub fn clipboard_drawer(&self) -> &ClipboardDrawerState {
        &self.clipboard_drawer
    }

    pub fn clipboard_drawer_mut(&mut self) -> &mut ClipboardDrawerState {
        &mut self.clipboard_drawer
    }

    pub fn history_panel(&self) -> &HistoryPanelState {
        &self.history_panel
    }

    pub fn history_panel_mut(&mut self) -> &mut HistoryPanelState {
        &mut self.history_panel
    }

    pub fn trash_panel(&self) -> &TrashPanelState {
        &self.trash_panel
    }

    pub fn trash_panel_mut(&mut self) -> &mut TrashPanelState {
        &mut self.trash_panel
    }

    pub fn devices_panel(&self) -> &SpaceDevicePanelState {
        &self.devices_panel
    }

    pub fn devices_panel_mut(&mut self) -> &mut SpaceDevicePanelState {
        &mut self.devices_panel
    }

    pub fn open_drawer(&mut self, drawer: ActiveDrawer, cx: &mut Context<Self>) {
        self.active_drawer = if self.active_drawer == drawer {
            ActiveDrawer::None
        } else {
            drawer
        };
        match self.active_drawer {
            ActiveDrawer::Clipboard => {
                self.bridge.send(BgCommand::LoadClipboard {
                    before_id: None,
                    kind: self.clipboard_drawer.filter_kind.clone(),
                    query: (!self.clipboard_drawer.search_query.is_empty())
                        .then(|| self.clipboard_drawer.search_query.clone()),
                    append: false,
                });
            }
            ActiveDrawer::History => {
                if let Some(bid) = self.focused_block_id.clone() {
                    let is_locked = self.sync.block(&bid).map(|b| b.is_locked()).unwrap_or(false);
                    self.bridge.send(BgCommand::LoadBlockHistory {
                        block_id: bid,
                        is_locked,
                    });
                }
            }
            ActiveDrawer::Trash => {
                self.bridge.send(BgCommand::LoadTrash);
            }
            ActiveDrawer::DevicesAndSpace | ActiveDrawer::None => {}
        }
        cx.notify();
    }

    /// Evaluate window hide vs. process quit lifecycle transition (`docs/gpui-desktop.md`).
    pub fn handle_window_close_request(
        &mut self,
        quit_requested: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LifecycleDecision {
        if !quit_requested {
            self.flush_dirty_blocks();
            if !self.vault.is_locked() {
                let _ = self.hide_or_lock_atomic(window, cx);
            }
            return LifecycleDecision::HideWindowAndKeepResident;
        }
        evaluate_window_close(true, self.exit_guard())
    }

    pub fn exit_guard(&self) -> ExitGuard {
        self.sync
            .exit_guard_with_sealed(self.vault.pending_sealed_commits().len())
    }

    pub fn mermaid_cache(&self) -> &MermaidTextureCache {
        &self.mermaid_cache
    }

    pub fn editor_pool(&self) -> &EditorPool {
        &self.editor_pool
    }

    pub fn connected_port(&self) -> Option<u16> {
        self.connected_port
    }

    pub fn offline_guidance(&self) -> Option<&str> {
        self.offline_guidance.as_deref()
    }

    /// Initialize VaultHeaderV1 locally and submit to Daemon (`PUT /v1/local/vault/header`).
    pub fn initialize_vault_header(
        &mut self,
        passphrase: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), CoreError> {
        let recovery_pk = *self.vault.recovery_pk().ok_or_else(|| {
            CoreError::new(
                ErrorCode::NotFound,
                "缺少设备 recovery_pk，无法初始化保险库",
                "等待 /v1/local/bootstrap 完成",
            )
        })?;
        let request = self
            .vault
            .build_init_vault_header(passphrase, &recovery_pk)?;
        self.bridge.send(BgCommand::PutVaultHeader { request });
        cx.notify();
        Ok(())
    }

    /// Change Vault passphrase without changing VKEK and submit updated `VaultHeaderV1`.
    pub fn change_vault_passphrase(
        &mut self,
        new_passphrase: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), CoreError> {
        let request = self.vault.build_change_passphrase_header(new_passphrase)?;
        self.bridge.send(BgCommand::PutVaultHeader { request });
        cx.notify();
        Ok(())
    }

    /// Seal and submit a brand-new Tier 2 block inside the currently active buffer.
    pub fn create_tier2_block(
        &mut self,
        content: &str,
        lang: &str,
        public_hint: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<String, CoreError> {
        let buffer_id = self
            .sync
            .active_buffer_id()
            .map(ToOwned::to_owned)
            .ok_or_else(|| {
                CoreError::new(ErrorCode::NotFound, "当前无活动笔记", "先等待 bootstrap 完成")
            })?;
        let (request, sealed) = self.vault.seal_new_tier2_block(
            &buffer_id,
            content,
            lang,
            public_hint,
            None,
            Some("human".to_string()),
        )?;
        let block_id = sealed.block_id.to_string();
        self.bridge.send(BgCommand::CreateTier2Block { request });
        cx.notify();
        Ok(block_id)
    }

    /// Unlock the Tier 2 Vault using passphrase and decrypt all currently loaded locked blocks.
    pub fn unlock_vault_with_passphrase(
        &mut self,
        passphrase: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, CoreError> {
        let vault_gen = self.vault.unlock_with_passphrase(passphrase)?;
        self.sync.set_vault_unlocked(true);
        self.decrypt_all_loaded_locked_blocks(window, cx);
        self.status_note = SharedString::from(format!("保险库已解锁（代次 #{vault_gen}）"));
        cx.notify();
        Ok(vault_gen)
    }

    /// Unlock the Tier 2 Vault offline using the 24-word unified recovery bundle.
    pub fn unlock_vault_with_recovery(
        &mut self,
        recovery_words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, CoreError> {
        let vault_gen = self.vault.unlock_with_recovery_words(recovery_words)?;
        self.sync.set_vault_unlocked(true);
        self.decrypt_all_loaded_locked_blocks(window, cx);
        self.status_note =
            SharedString::from(format!("保险库已通过 24 词恢复解锁（代次 #{vault_gen}）"));
        cx.notify();
        Ok(vault_gen)
    }

    fn decrypt_all_loaded_locked_blocks(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vault.is_locked() {
            return;
        }
        let locked_dtos: Vec<BlockDto> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .filter(|e| e.is_locked())
            .map(|e| e.confirmed.clone())
            .collect();
        for dto in locked_dtos {
            if let Ok(pt) = self.vault.decrypt_block_dto(&dto) {
                let text = pt.as_str().to_string();
                if self.sync.set_unlocked_tier2_plaintext(&dto.id, text.clone()) {
                    if let Some(&lid) = self.id_map.get(&dto.id) {
                        if let Some(editor) = self.editor_pool.get(lid).cloned() {
                            editor.update(cx, |state, cx| {
                                state.set_value(text, window, cx);
                            });
                        }
                    }
                }
            }
        }
    }

    /// Execute the four-step synchronous hide-window / lock-vault atomic sequence (`docs/gpui-desktop.md`):
    /// ① Finalize/cancel any active IME composition on the UI thread & capture latest editor text;
    /// ② While VKEK is still live, synchronously seal every dirty Tier 2 block into `MNB1`/`MNW1`
    ///    and enqueue into `sealed_outbox`;
    /// ③ Immediately zeroize VKEK, bump `vault_gen`, destroy all protected `EditorState` instances
    ///    (undo stack + selection), scrub `SyncEngine` locked drafts, clear search hits, plugin views,
    ///    and Mermaid diagram textures;
    /// ④ Asynchronously flush sealed ciphertexts to local Daemon (retaining them in `sealed_outbox`
    ///    if Daemon is temporarily unreachable).
    pub fn hide_or_lock_atomic(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AtomicLockOutcome {
        // Step ①: Finalize/cancel any pending IME composition on the UI thread and capture
        // latest text from every pooled protected editor BEFORE sealing.
        let locked_ids: Vec<String> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .filter(|e| e.is_locked())
            .map(|e| e.confirmed.id.clone())
            .collect();
        for bid in &locked_ids {
            if let Some(&lid) = self.id_map.get(bid) {
                if let Some(editor) = self.editor_pool.get(lid).cloned() {
                    let latest = editor.update(cx, |state, cx| {
                        if state.is_composing() {
                            // Explicitly cancel/unmark pending IME preedit so intermediate
                            // composition state is finalized synchronously before step ②.
                            state.unmark_text(window, cx);
                        }
                        let text = state.value().to_string();
                        cx.notify();
                        text
                    });
                    let _ = self.sync.on_local_edit(bid, latest);
                }
            }
        }

        // Step ② + Step ③ (VKEK zeroize + generation bump + decrypted/plugin cache wipe).
        let dirty_snapshots = self.sync.collect_dirty_tier2_snapshots();
        let outcome = self.vault.atomic_seal_and_lock(dirty_snapshots);

        // Step ③ (UI & model scrub): destroy all protected EditorState, undo stacks, drafts,
        // search hits, and Mermaid textures in the same UI tick.
        let scrubbed_ids = self.sync.scrub_all_locked_blocks_plaintext();
        for bid in scrubbed_ids {
            if let Some(&lid) = self.id_map.get(&bid) {
                self.editor_pool.remove_and_scrub(lid, window, cx);
            }
            if self.focused_block_id.as_deref() == Some(bid.as_str()) {
                self.focused_block_id = None;
            }
            self.view_modes.remove(&bid);
        }
        self.search_hits.clear();
        self.history_panel.scrub_if_locked_block();
        self.devices_panel.clear_sensitive();
        let _ = self.mermaid_cache.evict_all(Some(window), cx);

        // Step ④: Async commit of already-sealed ciphertexts to Daemon.
        if self.sync.daemon_connected() {
            for commit in &outcome.sealed_commits {
                self.bridge.send(BgCommand::FlushSealedCommit {
                    commit_id: commit.commit_id,
                    block_id: commit.block_id.clone(),
                    request: commit.request.clone(),
                });
            }
        }

        self.status_note = SharedString::from(format!(
            "保险库已锁定并清零密钥（代次 #{}，待发密文 {}）",
            outcome.new_generation,
            self.vault.pending_sealed_commits().len()
        ));
        cx.notify();
        outcome
    }

    /// Flush any pending sealed Tier 2 commits retained across a temporary Daemon outage.
    pub fn flush_pending_sealed_commits(&self) {
        if !self.sync.daemon_connected() {
            return;
        }
        for commit in self.vault.pending_sealed_commits() {
            self.bridge.send(BgCommand::FlushSealedCommit {
                commit_id: commit.commit_id,
                block_id: commit.block_id.clone(),
                request: commit.request.clone(),
            });
        }
    }

    /// Format an unlocked Tier 2 block strictly in-memory via `mynote_core::format::format_snippet`
    /// (NEVER calls Daemon `/v1/local/format`).
    pub fn format_tier2_block_in_memory(
        &mut self,
        block_id: &str,
        action: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, CoreError> {
        let (lang, content) = {
            let entry = self.sync.block(block_id).ok_or_else(|| {
                CoreError::new(ErrorCode::NotFound, "块不存在", "刷新块列表")
            })?;
            if !entry.is_locked() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "目标块不是 Tier 2 受保护块",
                    "仅对已解锁受保护块使用本地内存格式化",
                ));
            }
            (entry.confirmed.lang.clone(), entry.draft_text.clone())
        };
        let formatted = self.vault.format_unlocked_tier2(&content, &lang, action)?;
        if self.sync.on_local_edit(block_id, formatted.clone()) {
            if let Some(&lid) = self.id_map.get(block_id) {
                if let Some(editor) = self.editor_pool.get(lid).cloned() {
                    editor.update(cx, |state, cx| {
                        state.set_value(formatted.clone(), window, cx);
                    });
                }
            }
            self.dispatch_save_for_block(block_id);
        }
        cx.notify();
        Ok(formatted)
    }

    /// Dispatch a Tier 2 WASM plugin on an unlocked protected block using the dedicated worker thread.
    pub fn run_tier2_plugin_on_block(
        &mut self,
        block_id: &str,
        plugin_id: &str,
        slot: PluginSlot,
        action: &str,
        cx: &mut Context<Self>,
    ) -> Result<u64, CoreError> {
        if self.vault.is_locked() {
            return Err(CoreError::new(
                ErrorCode::BlockLocked,
                "保险库已锁定，禁止触发 Tier 2 插件",
                "先解锁保险库",
            ));
        }
        let entry = self.sync.block(block_id).ok_or_else(|| {
            CoreError::new(ErrorCode::NotFound, "块不存在", "刷新块列表")
        })?;
        let vault_gen = self.vault.generation();
        self.bridge.send(BgCommand::RunTier2Plugin {
            vault_gen,
            block_id: block_id.to_string(),
            plugin_id: plugin_id.to_string(),
            slot,
            action: action.to_string(),
            content: Zeroizing::new(entry.draft_text.clone()),
            lang: entry.confirmed.lang.clone(),
        });
        cx.notify();
        Ok(vault_gen)
    }

    /// Deliver an async decryption result; drops immediately if `vault_gen != current generation`.
    pub fn deliver_async_decrypt_result(
        &mut self,
        vault_gen: u64,
        block_id: &str,
        plaintext: Zeroizing<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let text_copy = plaintext.as_str().to_string();
        if !self.vault.accept_async_decrypt(vault_gen, block_id, plaintext) {
            return false;
        }
        if self.sync.set_unlocked_tier2_plaintext(block_id, text_copy.clone()) {
            if let Some(&lid) = self.id_map.get(block_id) {
                if let Some(editor) = self.editor_pool.get(lid).cloned() {
                    editor.update(cx, |state, cx| {
                        state.set_value(text_copy, window, cx);
                    });
                }
            }
        }
        cx.notify();
        true
    }

    /// Deliver an async Tier 2 plugin outcome; drops immediately if `vault_gen != current generation`.
    pub fn deliver_async_plugin_outcome(
        &mut self,
        outcome: Tier2PluginOutcome,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(block_id) = outcome.block_id.clone() else {
            return false;
        };
        let accepted = self.vault.accept_async_plugin_result(
            outcome.vault_gen,
            &block_id,
            outcome.plugin_id,
            outcome.result,
            outcome.fuel_consumed,
            outcome.final_memory_bytes,
        );
        if accepted {
            cx.notify();
        }
        accepted
    }

    /// Record search hit snippets (wiped synchronously on Vault lock).
    pub fn set_search_hits(&mut self, hits: Vec<String>) {
        self.search_hits = hits;
    }

    /// Full UI + model canary audit helper (proves zero plaintext retention after lock).
    pub fn contains_canary_in_reachable_state(&self, canary: &str, cx: &App) -> bool {
        self.vault.contains_canary_in_reachable_state(canary)
            || self.sync.contains_canary_in_reachable_state(canary)
            || self.editor_pool.contains_canary(canary, cx)
            || self.history_panel.contains_canary(canary)
            || self.search_hits.iter().any(|h| h.contains(canary))
            || self.status_note.as_str().contains(canary)
            || self
                .alert_banner
                .as_deref()
                .is_some_and(|b| b.contains(canary))
    }

    fn dispatch_save_for_block(&mut self, block_id: &str) {
        let Some(entry) = self.sync.block(block_id) else {
            return;
        };
        if !entry.is_locked() {
            if let Some(dispatch) = self.sync.take_next_save(block_id) {
                self.bridge.send(BgCommand::SaveBlock(dispatch));
            }
            return;
        }
        if self.vault.is_locked() {
            return;
        }
        let existing_key = extract_existing_key_material(&entry.confirmed);
        let lang = entry.confirmed.lang.clone();
        let hint = entry.confirmed.public_hint.clone();
        let Some(dispatch) = self.sync.take_next_save(block_id) else {
            return;
        };
        let sealed_req = match existing_key {
            Some((kid, mnw1)) => self.vault.seal_same_key_update(
                block_id,
                dispatch.expected_heads.clone(),
                &kid,
                &mnw1,
                &dispatch.content,
                Some(lang),
                hint,
                Some("human".to_string()),
            ),
            None => self
                .vault
                .seal_fresh_rekey_payload(block_id, &dispatch.content)
                .map(|rekey| PatchBlockRequest {
                    expected_heads: dispatch.expected_heads.clone(),
                    content: None,
                    op_id: Some(rekey.op_id),
                    key_id: Some(rekey.key_id),
                    mnb1_b64: Some(rekey.mnb1_b64),
                    mnw1_b64: rekey.mnw1_b64,
                    public_hint: hint,
                    lang: Some(lang),
                    actor: Some("human".to_string()),
                }),
        };
        match sealed_req {
            Ok(request) => {
                self.bridge.send(BgCommand::SaveTier2Block {
                    conn_gen: dispatch.generation,
                    request_id: dispatch.request_id,
                    block_id: dispatch.block_id,
                    request,
                });
            }
            Err(err) => {
                // Encryption failed: refuse mutation and keep previous confirmed valid state.
                let _ = self.sync.on_save_timeout_or_unknown(
                    dispatch.generation,
                    dispatch.request_id,
                    &dispatch.block_id,
                );
                self.status_note =
                    SharedString::from(format!("受保护块加密失败，已拒绝变更：{}", err.message()));
            }
        }
    }

    /// Manually drain queued background transport events (useful in headless UI tests).
    pub fn drain_bg_events(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let mut count = 0usize;
        while let Ok(evt) = self.bridge.evt_rx.try_recv() {
            count += 1;
            self.handle_bg_event(evt, window, cx);
        }
        if count > 0 {
            cx.notify();
        }
        count
    }

    fn local_id_for(&mut self, block_id: &str) -> BlockId {
        if let Some(id) = self.id_map.get(block_id) {
            return *id;
        }
        let id = BlockId(self.next_local_id);
        self.next_local_id += 1;
        self.id_map.insert(block_id.to_string(), id);
        self.reverse_id_map.insert(id, block_id.to_string());
        id
    }

    fn handle_bg_event(&mut self, evt: BgEvent, window: &mut Window, cx: &mut Context<Self>) {
        match evt {
            BgEvent::BootstrapOk {
                conn_gen,
                port,
                resp,
            } => {
                let vh = resp.vault_header.clone();
                let rpk = resp.recovery_pk_b64.clone();
                if let Ok(effects) = self.sync.apply_bootstrap(conn_gen, resp) {
                    self.vault.update_bootstrap_vault_meta(vh, rpk.as_deref());
                    self.connected_port = Some(port);
                    self.offline_guidance = None;
                    self.status_note = SharedString::from(format!(
                        "已连接 localhost:{port}（代次 #{}）",
                        conn_gen.0
                    ));
                    if !self.vault.is_locked() {
                        self.decrypt_all_loaded_locked_blocks(window, cx);
                    }
                    self.flush_pending_sealed_commits();
                    self.apply_sync_effects(effects, window, cx);
                }
            }
            BgEvent::ConnectFailed { conn_gen, message } => {
                if conn_gen == self.sync.generation() {
                    self.sync.on_daemon_disconnected();
                    self.connected_port = None;
                    self.offline_guidance = Some(SharedString::from(message));
                    self.status_note = SharedString::from("本机 Daemon 离线（尚未保存到本机）");
                }
            }
            BgEvent::BufferBlocksOk {
                conn_gen,
                buffer_id,
                req_seq,
                blocks,
            } => {
                if let Ok(effects) = self
                    .sync
                    .apply_buffer_blocks(conn_gen, &buffer_id, req_seq, blocks)
                {
                    self.apply_sync_effects(effects, window, cx);
                }
            }
            BgEvent::SaveOk {
                conn_gen,
                request_id,
                updated,
            } => {
                let id = updated.id.clone();
                let fx = self.sync.on_save_ok(conn_gen, request_id, updated);
                self.status_note = SharedString::from(format!("块 {id} 已保存到本机 Daemon"));
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::SaveHeadMismatch {
                conn_gen,
                request_id,
                block_id,
            } => {
                if let Some(buf_id) = self.sync.active_buffer_id().map(ToOwned::to_owned) {
                    self.bridge.send(BgCommand::RefreshBlockForMismatch {
                        conn_gen,
                        request_id,
                        buffer_id: buf_id,
                        block_id,
                    });
                }
            }
            BgEvent::MismatchLatestBlock {
                conn_gen,
                request_id,
                latest,
            } => {
                let fx = self
                    .sync
                    .on_save_head_mismatch(conn_gen, request_id, latest);
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::SaveUnknownOutcome {
                conn_gen,
                request_id,
                block_id,
                message,
            } => {
                let fx = self
                    .sync
                    .on_save_timeout_or_unknown(conn_gen, request_id, &block_id);
                self.status_note =
                    SharedString::from(format!("保存结果未知（{message}），正在重读核对"));
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::SealedCommitOk { commit_id, updated } => {
                self.vault.ack_sealed_commit(commit_id);
                let _ = self.sync.on_ws_frame(
                    self.sync.generation(),
                    LocalWsFrame::BlocksChanged {
                        upserted: vec![updated],
                        deleted_ids: vec![],
                    },
                );
                self.status_note = SharedString::from(format!(
                    "密文草稿 #{commit_id} 已提交本机 Daemon（剩余待发 {}）",
                    self.vault.pending_sealed_commits().len()
                ));
            }
            BgEvent::SealedCommitFailed {
                commit_id,
                block_id,
                message,
            } => {
                self.status_note = SharedString::from(format!(
                    "密文草稿 #{commit_id} ({block_id}) 暂未送达（已安全保留密文等待重试）：{message}"
                ));
            }
            BgEvent::VaultHeaderPutOk { header } => {
                self.vault.update_vault_header(header);
                self.status_note = SharedString::from("VaultHeaderV1 已同步到本机 Daemon");
            }
            BgEvent::Tier2PluginDone { outcome } => {
                let accepted = self.deliver_async_plugin_outcome(outcome, cx);
                if !accepted {
                    self.status_note = SharedString::from("已丢弃旧保险库代次的迟到插件结果");
                }
            }
            BgEvent::Tier2PluginErr {
                vault_gen,
                block_id,
                plugin_id,
                message,
            } => {
                if !self.vault.is_locked() && vault_gen == self.vault.generation() {
                    self.status_note = SharedString::from(format!(
                        "Tier 2 插件 {plugin_id} ({block_id}) 执行失败：{message}"
                    ));
                }
            }
            BgEvent::ClipboardPageOk { page, append } => {
                self.clipboard_drawer.apply_page(page, append);
            }
            BgEvent::BlockHistoryOk {
                block_id,
                is_locked,
                entries,
            } => {
                self.history_panel.block_id = Some(block_id);
                self.history_panel.is_locked_block = is_locked;
                self.history_panel.entries = entries;
            }
            BgEvent::TrashListOk { items } => {
                self.trash_panel.items = items;
            }
            BgEvent::ResolveOk { conn_gen, resolved } => {
                let id = resolved.id.clone();
                let fx = self.sync.on_resolve_ok(conn_gen, resolved);
                self.status_note = SharedString::from(format!("块 {id} 冲突已解决"));
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::WsFrame { conn_gen, frame } => {
                let fx = self.sync.on_ws_frame(conn_gen, frame);
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::WsDisconnected { conn_gen, reason } => {
                if conn_gen == self.sync.generation() {
                    self.sync.on_daemon_disconnected();
                    self.connected_port = None;
                    self.offline_guidance = Some(SharedString::from(format!(
                        "{reason}。草稿已保留在内存，请启动 `mynote daemon` 后重试。"
                    )));
                    self.status_note = SharedString::from("Daemon 断线（草稿尚未保存到本机）");
                }
            }
            BgEvent::StatusNotice(msg) => {
                self.status_note = SharedString::from(msg);
            }
        }
    }

    fn apply_sync_effects(
        &mut self,
        effects: Vec<SyncEffect>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for effect in effects {
            match effect {
                SyncEffect::UpdateCleanEditor { block_id, content } => {
                    if let Some(&lid) = self.id_map.get(&block_id) {
                        if let Some(editor) = self.editor_pool.get(lid).cloned() {
                            editor.update(cx, |state, cx| {
                                // Clean block updated by remote peer: update text and reset old undo stack.
                                state.set_value(content, window, cx);
                            });
                        }
                    }
                }
                SyncEffect::LockedBlockUpdated { block_id } => {
                    if !self.vault.is_locked() {
                        if let Some(dto) = self.sync.block(&block_id).map(|e| e.confirmed.clone()) {
                            if let Ok(pt) = self.vault.decrypt_block_dto(&dto) {
                                let text = pt.as_str().to_string();
                                if self.sync.set_unlocked_tier2_plaintext(&block_id, text.clone()) {
                                    if let Some(&lid) = self.id_map.get(&block_id) {
                                        if let Some(editor) = self.editor_pool.get(lid).cloned() {
                                            editor.update(cx, |state, cx| {
                                                state.set_value(text, window, cx);
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                SyncEffect::VaultHeaderUpdated { header } => {
                    self.vault.update_vault_header(header);
                }
                SyncEffect::ConflictDetected { block_id } => {
                    self.status_note =
                        SharedString::from(format!("检测到并发冲突：{block_id}（已暂停自动提交）"));
                }
                SyncEffect::FetchBlockSnapshot { block_id: _ } => {
                    if let Some(buf_id) = self.sync.active_buffer_id().map(ToOwned::to_owned) {
                        let (conn_gen, req_seq) = self.sync.begin_buffer_load(buf_id.clone());
                        self.bridge.send(BgCommand::LoadBuffer {
                            conn_gen,
                            buffer_id: buf_id,
                            req_seq,
                        });
                    }
                }
                SyncEffect::RefreshActiveBuffer { buffer_id } => {
                    let (conn_gen, req_seq) = self.sync.begin_buffer_load(buffer_id.clone());
                    self.bridge.send(BgCommand::LoadBuffer {
                        conn_gen,
                        buffer_id,
                        req_seq,
                    });
                }
                SyncEffect::ReadyToSave { block_id } => {
                    self.dispatch_save_for_block(&block_id);
                }
                SyncEffect::AlertBanner { code, message } => {
                    self.alert_banner = Some(SharedString::from(format!("[{code}] {message}")));
                }
            }
        }
    }

    pub fn retry_connect(&mut self, cx: &mut Context<Self>) {
        let (new_gen, _fx) = self.sync.on_daemon_reconnected();
        self.offline_guidance = None;
        self.status_note = SharedString::from(format!("正在重连 Daemon（代次 #{}）...", new_gen.0));
        self.bridge
            .send(BgCommand::ConnectAndBootstrap { conn_gen: new_gen });
        cx.notify();
    }

    pub fn switch_buffer(&mut self, buffer_id: String, cx: &mut Context<Self>) {
        self.flush_dirty_blocks();
        let (conn_gen, req_seq) = self.sync.begin_buffer_load(buffer_id.clone());
        self.editor_pool.clear();
        self.focused_block_id = None;
        self.bridge.send(BgCommand::LoadBuffer {
            conn_gen,
            buffer_id,
            req_seq,
        });
        cx.notify();
    }

    pub fn create_new_block(&mut self, cx: &mut Context<Self>) {
        if let Some(buf_id) = self.sync.active_buffer_id().map(ToOwned::to_owned) {
            self.bridge.send(BgCommand::CreateBlock { buffer_id: buf_id });
            cx.notify();
        }
    }

    pub fn flush_dirty_blocks(&mut self) {
        let vault_unlocked = !self.vault.is_locked();
        let ids: Vec<String> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .filter(|e| e.can_auto_save_with_vault(vault_unlocked))
            .map(|e| e.confirmed.id.clone())
            .collect();
        for id in ids {
            self.dispatch_save_for_block(&id);
        }
    }

    pub fn focus_block(
        &mut self,
        block_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<EditorState>> {
        let (lang, draft_text) = {
            let entry = self.sync.block(block_id)?;
            // Locked Tier 2 blocks remain strictly read-only until Vault is unlocked.
            if entry.is_locked() && self.vault.is_locked() {
                return None;
            }
            (leak_or_static_lang(&entry.confirmed.lang), entry.draft_text.clone())
        };
        let lid = self.local_id_for(block_id);
        let record = BlockRecord::new(lid, lang, draft_text, BlockViewMode::Source);
        let view_entity = cx.entity().clone();
        let blk_id_owned = block_id.to_string();

        let editor = self.editor_pool.ensure_editor(
            &record,
            window,
            cx,
            |editor_entity: &Entity<EditorState>, app: &mut App| -> Subscription {
                let target_id = blk_id_owned.clone();
                let weak_view = view_entity.downgrade();
                app.subscribe(editor_entity, move |editor, event: &InputEvent, app| {
                    if matches!(event, InputEvent::Change) {
                        if editor.read(app).is_composing() {
                            return;
                        }
                        let new_text = editor.read(app).value().to_string();
                        let _ = weak_view.update(app, |view, cx| {
                            if view.sync.on_local_edit(&target_id, new_text) {
                                view.dispatch_save_for_block(&target_id);
                            }
                            cx.notify();
                        });
                    }
                })
            },
        );

        self.focused_block_id = Some(block_id.to_string());
        editor.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
        Some(editor)
    }

    fn resolve_conflict_merge(&mut self, block_id: &str, merged: String, cx: &mut Context<Self>) {
        if let Some(entry) = self.sync.block(block_id).cloned() {
            let request = if entry.is_locked() {
                match self
                    .vault
                    .seal_resolve_tier2_fork(block_id, entry.confirmed.head_op_ids.clone(), &merged)
                {
                    Ok(req) => req,
                    Err(err) => {
                        self.status_note =
                            SharedString::from(format!("受保护块冲突封包失败：{}", err.message()));
                        cx.notify();
                        return;
                    }
                }
            } else {
                ResolveBlockRequest {
                    expected_heads: entry.confirmed.head_op_ids.clone(),
                    content: Some(merged),
                    keep_op_id: None,
                    op_id: None,
                    key_id: None,
                    mnb1_b64: None,
                    mnw1_b64: None,
                }
            };
            self.bridge.send(BgCommand::ResolveBlock {
                conn_gen: self.sync.generation(),
                block_id: block_id.to_string(),
                request,
            });
            cx.notify();
        }
    }

    fn render_cards(
        &mut self,
        range: std::ops::Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui_kit::AnyElement> {
        let ordered_ids: Vec<String> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .map(|e| e.confirmed.id.clone())
            .collect();
        let mut out = Vec::with_capacity(range.len());

        for ix in range {
            let Some(block_id) = ordered_ids.get(ix).cloned() else {
                continue;
            };
            let lid = self.local_id_for(&block_id);
            let Some(entry) = self.sync.block(&block_id).cloned() else {
                continue;
            };
            let is_focused = self.focused_block_id.as_deref() == Some(block_id.as_str());
            let view_mode = *self
                .view_modes
                .get(&block_id)
                .unwrap_or(&BlockViewMode::Source);

            let is_sealed_locked = entry.is_locked() && self.vault.is_locked();
            let height_px = estimate_daemon_block_height(
                &entry,
                view_mode,
                self.last_viewport_width,
                is_sealed_locked,
            );

            let status_tag = if is_sealed_locked {
                "保险库已锁定"
            } else if entry.is_locked() {
                if entry.in_flight.is_some() {
                    "受保护块 · 加密保存中..."
                } else if entry.is_dirty() {
                    "受保护块 · 待加密保存"
                } else {
                    "受保护块 · 已解锁"
                }
            } else if entry.conflict.is_some() {
                "并发冲突 · 需手动确认"
            } else if entry.in_flight.is_some() {
                "保存中..."
            } else if entry.is_dirty() {
                if self.sync.daemon_connected() {
                    "待保存"
                } else {
                    "尚未保存到本机"
                }
            } else {
                "已同步"
            };

            let header = div()
                .flex()
                .items_center()
                .justify_between()
                .px_3()
                .py_1()
                .bg(if entry.is_locked() {
                    rgb(0xfef3c7)
                } else {
                    rgb(0xf1f5f9)
                })
                .border_b_1()
                .border_color(rgb(0xe2e8f0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(rgb(0x334155))
                        .child(block_id.clone())
                        .child(format!("· {}", entry.confirmed.lang))
                        .child(format!("· {status_tag}")),
                )
                .child(
                    if is_sealed_locked {
                        div().into_any_element()
                    } else {
                        let toggle_id = block_id.clone();
                        Button::new(("d-mode", lid.0))
                            .ghost()
                            .label(view_mode.label())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let cur = *this
                                    .view_modes
                                    .get(&toggle_id)
                                    .unwrap_or(&BlockViewMode::Source);
                                this.view_modes.insert(toggle_id.clone(), cur.next());
                                cx.notify();
                            }))
                            .into_any_element()
                    },
                );

            let conflict_bar = match &entry.conflict {
                Some(ConflictState::SingleLeafStale { remote_content, .. }) => {
                    let b_over = block_id.clone();
                    let b_merge = block_id.clone();
                    let merged_payload = format!("{}\n---\n{}", entry.draft_text, remote_content);
                    Some(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_3()
                            .py_1()
                            .bg(rgb(0xfef3c7))
                            .border_b_1()
                            .border_color(rgb(0xf59e0b))
                            .text_xs()
                            .text_color(rgb(0x92400e))
                            .child(format!("远端已有新版本：{}", excerpt(remote_content, 48)))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        Button::new(("overwrite", lid.0))
                                            .ghost()
                                            .label("覆盖远端")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Ok(dispatch) =
                                                    this.sync.confirm_single_leaf_overwrite(&b_over)
                                                {
                                                    this.bridge.send(BgCommand::SaveBlock(dispatch));
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                    .child(
                                        Button::new(("merge-resolve", lid.0))
                                            .primary()
                                            .label("合并解决 (/resolve)")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.resolve_conflict_merge(
                                                    &b_merge,
                                                    merged_payload.clone(),
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                }
                Some(ConflictState::MultiLeafFork { versions, .. }) => {
                    let b_merge = block_id.clone();
                    let combined = versions
                        .iter()
                        .filter_map(|v| v.content.as_deref())
                        .collect::<Vec<_>>()
                        .join("\n---\n");
                    let merged_payload = format!("{}\n---\n{}", entry.draft_text, combined);
                    Some(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_3()
                            .py_1()
                            .bg(rgb(0xfee2e2))
                            .border_b_1()
                            .border_color(rgb(0xef4444))
                            .text_xs()
                            .text_color(rgb(0x991b1b))
                            .child(format!(
                                "多叶并发分叉（{} 个叶版本，禁止自动选叶）",
                                versions.len()
                            ))
                            .child(
                                Button::new(("fork-resolve", lid.0))
                                    .primary()
                                    .label("显式合并 (/resolve)")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.resolve_conflict_merge(
                                            &b_merge,
                                            merged_payload.clone(),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                }
                Some(ConflictState::RemoteDeleted) => Some(
                    div()
                        .px_3()
                        .py_1()
                        .bg(rgb(0xfee2e2))
                        .text_xs()
                        .text_color(rgb(0x991b1b))
                        .child("该块已被远端删除；本地草稿已保留，可复制内容另存为新块。"),
                ),
                None => None,
            };

            let body_h = (height_px - if conflict_bar.is_some() { 82.0 } else { 48.0 }).max(56.0);
            let body = if is_sealed_locked {
                div()
                    .w_full()
                    .h(px(body_h))
                    .p_3()
                    .text_sm()
                    .text_color(rgb(0x64748b))
                    .child(format!(
                        "受保护块已锁定（提示：{}）。解锁保险库前禁止编辑、预览或触发插件。",
                        entry.confirmed.public_hint.as_deref().unwrap_or("无公开提示")
                    ))
                    .into_any_element()
            } else if view_mode == BlockViewMode::Preview {
                div()
                    .w_full()
                    .h(px(body_h))
                    .p_3()
                    .overflow_hidden()
                    .child(
                        build_safe_markdown_view(
                            ("d-preview", lid.0),
                            entry.draft_text.clone(),
                            self.mermaid_cache.clone(),
                            self.security_audit.clone(),
                        )
                        .scrollable(true),
                    )
                    .into_any_element()
            } else if let Some(editor_state) = self.editor_pool.get(lid).cloned() {
                let focus_id = block_id.clone();
                div()
                    .id(("d-ed-host", lid.0))
                    .w_full()
                    .h(px(body_h))
                    .p_1()
                    .on_mouse_down(
                        gpui_kit::MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            if this.focused_block_id.as_deref() != Some(focus_id.as_str()) {
                                this.focus_block(&focus_id, window, cx);
                            }
                        }),
                    )
                    .child(
                        Editor::new(&editor_state)
                            .bordered(false)
                            .h(px((body_h - 8.0).max(44.0))),
                    )
                    .into_any_element()
            } else {
                let click_id = block_id.clone();
                div()
                    .id(("d-light", lid.0))
                    .w_full()
                    .h(px(body_h))
                    .p_3()
                    .cursor_text()
                    .text_sm()
                    .text_color(rgb(0x1e293b))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focus_block(&click_id, window, cx);
                    }))
                    .child(if entry.draft_text.is_empty() {
                        SharedString::from("点击此处编辑...")
                    } else {
                        SharedString::from(excerpt(&entry.draft_text, 640))
                    })
                    .into_any_element()
            };

            let mut card_inner = div()
                .w_full()
                .h_full()
                .flex()
                .flex_col()
                .rounded(px(8.0))
                .bg(if is_focused {
                    rgb(0xffffff)
                } else {
                    rgb(0xf8fafc)
                })
                .border_1()
                .border_color(if is_focused {
                    rgb(0x2563eb)
                } else {
                    rgb(0xe2e8f0)
                })
                .overflow_hidden()
                .child(header);
            if let Some(bar) = conflict_bar {
                card_inner = card_inner.child(bar);
            }
            card_inner = card_inner.child(body);
            if !is_sealed_locked {
                if let Some(plugin_out) = self.vault.plugin_output(&block_id) {
                    card_inner = card_inner.child(render_declarative_plugin_result(
                        lid.0,
                        &plugin_out.plugin_id,
                        &plugin_out.result,
                        self.mermaid_cache.clone(),
                        self.security_audit.clone(),
                    ));
                }
            }

            out.push(
                div()
                    .id(("d-card", lid.0))
                    .w_full()
                    .h(px(height_px))
                    .pb_2()
                    .child(card_inner)
                    .into_any_element(),
            );
        }
        out
    }
}

impl Render for DaemonWorkbenchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport_w = f32::from(window.viewport_size().width).max(640.0);
        self.last_viewport_width = viewport_w;

        let active_buf = self.sync.active_buffer_id().map(ToOwned::to_owned);
        let buffers = self.sync.buffers().to_vec();
        let ordered = self.sync.ordered_blocks();
        let item_sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            ordered
                .iter()
                .map(|entry| {
                    let vm = *self
                        .view_modes
                        .get(&entry.confirmed.id)
                        .unwrap_or(&BlockViewMode::Source);
                    let is_sealed_locked = entry.is_locked() && self.vault.is_locked();
                    size(
                        px(viewport_w - 32.0),
                        px(estimate_daemon_block_height(
                            entry,
                            vm,
                            viewport_w,
                            is_sealed_locked,
                        )),
                    )
                })
                .collect(),
        );

        let exit_label = match self.exit_guard() {
            ExitGuard::Clean => "退出安全",
            ExitGuard::PendingInFlight { .. } => "有在途保存（禁止静默退出）",
            ExitGuard::PendingSealedCommits { .. } => "有待提交密文草稿（禁止静默退出）",
            ExitGuard::UnsavedDrafts { .. } => "存在未落盘草稿",
        };

        let toolbar = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .px_4()
            .py_2()
            .bg(rgb(0xf8fafc))
            .border_b_1()
            .border_color(rgb(0xe2e8f0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(rgb(0x0f172a))
                            .child("my-note GPUI 全工作台"),
                    )
                    .children(buffers.into_iter().enumerate().map(|(ix, buf)| {
                        let is_active = active_buf.as_deref() == Some(buf.id.as_str());
                        let bid = buf.id.clone();
                        let btn = Button::new(("buf-tab", ix)).label(buf.name);
                        let btn = if is_active { btn.primary() } else { btn.ghost() };
                        btn.on_click(cx.listener(move |this, _, _, cx| {
                            this.switch_buffer(bid.clone(), cx);
                        }))
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("new-block")
                            .primary()
                            .label("新建块")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.create_new_block(cx);
                            })),
                    )
                    .child(
                        Button::new("drawer-clip")
                            .ghost()
                            .label("剪贴板")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_drawer(ActiveDrawer::Clipboard, cx);
                            })),
                    )
                    .child(
                        Button::new("drawer-history")
                            .ghost()
                            .label("历史")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_drawer(ActiveDrawer::History, cx);
                            })),
                    )
                    .child(
                        Button::new("drawer-trash")
                            .ghost()
                            .label("回收站")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_drawer(ActiveDrawer::Trash, cx);
                            })),
                    )
                    .child(
                        Button::new("drawer-devices")
                            .ghost()
                            .label("设备/空间")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_drawer(ActiveDrawer::DevicesAndSpace, cx);
                            })),
                    )
                    .child(
                        Button::new("vault-lock")
                            .ghost()
                            .label(if self.vault.is_locked() {
                                "保险库已锁定"
                            } else {
                                "锁定并清零"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                if !this.vault.is_locked() {
                                    let _ = this.hide_or_lock_atomic(window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("retry-daemon")
                            .ghost()
                            .label("重连")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.retry_connect(cx);
                            })),
                    ),
            );

        let mut root = div()
            .id("stage-b-daemon-root")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0xffffff))
            .child(toolbar);

        if let Some(alert) = &self.alert_banner {
            root = root.child(
                div()
                    .w_full()
                    .px_4()
                    .py_2()
                    .bg(rgb(0xfee2e2))
                    .border_b_1()
                    .border_color(rgb(0xef4444))
                    .text_xs()
                    .text_color(rgb(0x991b1b))
                    .child(alert.clone()),
            );
        }

        if let Some(guidance) = &self.offline_guidance {
            root = root.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .py_2()
                    .bg(rgb(0xfef3c7))
                    .border_b_1()
                    .border_color(rgb(0xf59e0b))
                    .text_xs()
                    .text_color(rgb(0x92400e))
                    .child(format!(
                        "数据目录 {} · {}",
                        self.data_dir.display(),
                        guidance
                    ))
                    .child(
                        Button::new("offline-retry")
                            .primary()
                            .label("重试连接")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.retry_connect(cx);
                            })),
                    ),
            );
        }

        let list = v_virtual_list(
            cx.entity().clone(),
            "stage-b-block-list",
            item_sizes,
            |this, range, window, cx| this.render_cards(range, window, cx),
        )
        .track_scroll(&self.scroll_handle)
        .flex_1()
        .w_full()
        .px_4()
        .py_3();

        let status_bar = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .px_4()
            .py_1()
            .bg(rgb(0xf1f5f9))
            .border_t_1()
            .border_color(rgb(0xe2e8f0))
            .text_xs()
            .text_color(rgb(0x475569))
            .child(self.status_note.clone())
            .child(format!(
                "块 {} | WS 增量归并 {} | 全量拉取 {} | 回收站 {} | 状态 {} | {}",
                ordered.len(),
                self.sync.ws_delta_merges(),
                self.sync.full_refetch_count(),
                self.sync.trash_count(),
                if self.sync.sync_status().sync_state.is_empty() {
                    "offline"
                } else {
                    self.sync.sync_status().sync_state.as_str()
                },
                exit_label
            ));

        let mut workspace = div().flex_1().w_full().flex().min_h_0().child(list);
        if let Some(drawer) = render_active_drawer(
            self.active_drawer,
            &self.clipboard_drawer,
            &self.history_panel,
            &self.trash_panel,
            &self.devices_panel,
        ) {
            workspace = workspace.child(drawer);
        }

        // Keep ScrollStrategy imported for future jump-to-block focus calls.
        let _ = ScrollStrategy::Nearest;

        root.child(workspace).child(status_bar)
    }
}

fn estimate_daemon_block_height(
    entry: &crate::sync_engine::BlockSyncEntry,
    mode: BlockViewMode,
    viewport_w: f32,
    is_sealed_locked: bool,
) -> f32 {
    if is_sealed_locked {
        return 116.0;
    }
    let lines = entry.draft_text.split('\n').count().clamp(2, 20) as f32;
    let extra = if entry.conflict.is_some() { 38.0 } else { 0.0 };
    let mode_extra = if mode == BlockViewMode::Preview {
        36.0
    } else {
        0.0
    };
    let _ = viewport_w;
    (60.0 + lines * 22.0 + extra + mode_extra).clamp(118.0, 520.0)
}

fn leak_or_static_lang(lang: &str) -> &'static str {
    match lang {
        "rust" => "rust",
        "javascript" | "js" => "javascript",
        "typescript" | "ts" => "typescript",
        "python" | "py" => "python",
        "sql" => "sql",
        "bash" | "sh" => "bash",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        _ => "markdown",
    }
}

fn excerpt(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in text.chars().enumerate() {
        if i >= max_chars {
            out.push_str(" ...");
            break;
        }
        out.push(ch);
    }
    out
}
