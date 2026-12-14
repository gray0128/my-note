//! Dedicated background Tokio transport + Tier 2 WASM / biometric worker bridge for `DaemonWorkbenchView`.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::{Entity, Subscription};
use mynote_core::plugin::{PluginResult, PluginSlot};
use zeroize::Zeroizing;

use crate::platform_shell::{
    DaemonAutostartOutcome, ensure_existing_daemon_running, resolve_mynote_cli_binary,
};
use crate::protocol::{
    BlockDto, BlockHistoryContentDto, BlockedTier2OpDto, BootstrapResponse, BufferDto,
    ClipDeleteScope, ClipListResponse, ClipPruneRequest, ClipPruneResponse, ClipWatchConfigDto,
    CloudClipQuotaDto, CreateBlockRequest, DeviceActionCommitRequest, DeviceActionPrepareRequest,
    DeviceActionPrepareResponse, DevicesListResponse, HistoryEntryDto,
    InvokeTier1PluginRequest, LocalWsFrame, LockBlockRequest, PatchBlockRequest,
    PatchBufferRequest, PatchClipWatchRequest, PluginDiscoveryReportDto, PutPluginOptionsRequest,
    PutVaultHeaderRequest, RekeyBlockedOpRequest, ResolveBlockRequest, RevertBlockRequest,
    SpaceClaimRequest, SpaceCreateRequest, SpaceRecoverRequest, SyncNowResponse,
    TrashActionCommitRequest, TrashActionPrepareRequest, TrashActionPrepareResponse, TrashItemDto,
    UnlockBlockRequest, VaultHeaderDto,
};
use crate::sync_engine::{ConnectionGen, SaveDispatch};
use crate::tier2_plugin_host::{Tier2PluginOutcome, Tier2PluginRequest, Tier2PluginWorker};
use crate::transport::{LocalDaemonClient, TransportError};
use crate::vault_biometric::{
    BiometricAuthError, BiometricAvailability, BiometricBackend, BiometricPassKeyRecord,
};
use crate::workbench_panels::VaultPanelState;

pub(crate) enum BgCommand {
    ConnectAndBootstrap {
        conn_gen: ConnectionGen,
        try_autostart: bool,
    },
    StartLocalWorkspace {
        conn_gen: ConnectionGen,
    },
    LoadBuffer {
        conn_gen: ConnectionGen,
        buffer_id: String,
        req_seq: u64,
    },
    CreateBuffer {
        name: String,
    },
    PatchBuffer {
        buffer_id: String,
        request: PatchBufferRequest,
    },
    DeleteBuffer {
        buffer_id: String,
    },
    CreateBlock {
        buffer_id: String,
        lang: String,
        after_id: Option<String>,
        focus_after: bool,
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
    PatchBlockLang {
        block_id: String,
        lang: String,
    },
    MoveBlock {
        block_id: String,
        after_id: Option<String>,
        before_id: Option<String>,
    },
    DeleteBlock {
        block_id: String,
        expected_heads: Vec<String>,
    },
    LockBlock {
        block_id: String,
        request: LockBlockRequest,
    },
    UnlockBlock {
        block_id: String,
        request: UnlockBlockRequest,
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
    InvokeTier1Plugin {
        plugin_id: String,
        block_id: String,
        slot: PluginSlot,
        action: String,
        content: String,
        lang: String,
        expected_heads: Vec<String>,
    },
    LoadClipboard {
        before_id: Option<String>,
        kind: Option<String>,
        query: Option<String>,
        append: bool,
    },
    LoadClipBlob {
        clip_id: String,
    },
    ClipPromote {
        clip_id: String,
        buffer_id: Option<String>,
    },
    ClipApply {
        clip_id: String,
    },
    ClipDelete {
        clip_id: String,
    },
    ClipUndo,
    ClipPatchWatch {
        request: PatchClipWatchRequest,
    },
    ClipPrune {
        request: ClipPruneRequest,
    },
    ClipClear {
        scope: ClipDeleteScope,
    },
    LoadBlockHistory {
        block_id: String,
        is_locked: bool,
    },
    LoadBlockHistoryOp {
        block_id: String,
        op_id: String,
        is_locked: bool,
    },
    RevertBlock {
        block_id: String,
        request: RevertBlockRequest,
    },
    LoadTrash,
    TrashRestoreTier1 {
        block_id: String,
    },
    TrashPrepare {
        request: TrashActionPrepareRequest,
        target_block_ids: Vec<String>,
    },
    TrashCommit {
        request: TrashActionCommitRequest,
    },
    LoadDevices,
    SyncNow,
    SpaceCreate {
        request: SpaceCreateRequest,
    },
    SpaceClaim {
        request: SpaceClaimRequest,
    },
    SpaceRecover {
        request: SpaceRecoverRequest,
    },
    DevicePrepare {
        request: DeviceActionPrepareRequest,
    },
    DeviceCommit {
        request: DeviceActionCommitRequest,
    },
    LoadPluginCatalog,
    LoadPluginOptions {
        plugin_id: String,
    },
    SavePluginOptions {
        plugin_id: String,
        request: PutPluginOptionsRequest,
    },
    LoadBlockedOps,
    RekeyBlockedOp {
        op_id: String,
        request: RekeyBlockedOpRequest,
    },
    BiometricProbe,
    BiometricUnlock {
        auth_req_id: u64,
        reason: String,
    },
    BiometricEnroll {
        record: BiometricPassKeyRecord,
    },
    BiometricUnenroll,
    Shutdown,
}

pub(crate) enum BgEvent {
    BootstrapOk {
        conn_gen: ConnectionGen,
        port: u16,
        resp: BootstrapResponse,
    },
    ConnectFailed {
        conn_gen: ConnectionGen,
        message: String,
    },
    FreshOnboarding {
        conn_gen: ConnectionGen,
    },
    UpgradeRequired {
        min_version: Option<String>,
    },
    BufferBlocksOk {
        conn_gen: ConnectionGen,
        buffer_id: String,
        req_seq: u64,
        blocks: Vec<BlockDto>,
    },
    BufferCreated {
        buffer: BufferDto,
    },
    BufferUpdated {
        buffer: BufferDto,
    },
    BufferDeleted {
        buffer_id: String,
    },
    BlockCreated {
        dto: BlockDto,
        focus_after: bool,
    },
    BlockUpdated {
        dto: BlockDto,
    },
    BlockDeleted {
        block_id: String,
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
    Tier1PluginDone {
        block_id: String,
        plugin_id: String,
        result: PluginResult,
    },
    ClipboardPageOk {
        page: ClipListResponse,
        append: bool,
    },
    ClipBlobOk {
        clip_id: String,
        image: Arc<gpui_kit::RenderImage>,
        width: u32,
        height: u32,
    },
    ClipBlobErr {
        clip_id: String,
        message: String,
    },
    ClipboardMutated {
        notice: String,
    },
    ClipboardWatchUpdated {
        watch: ClipWatchConfigDto,
    },
    ClipPrunePreviewOk {
        resp: ClipPruneResponse,
    },
    ClipCleanupDone {
        deleted_count: usize,
        freed_bytes: u64,
        cloud_quota: Option<CloudClipQuotaDto>,
        cleared_local: bool,
    },
    ClipCleanupErr {
        message: String,
    },
    BlockHistoryOk {
        block_id: String,
        is_locked: bool,
        entries: Vec<HistoryEntryDto>,
    },
    BlockHistoryOpOk {
        content: BlockHistoryContentDto,
        is_locked: bool,
    },
    BlockReverted {
        dto: BlockDto,
    },
    TrashListOk {
        items: Vec<TrashItemDto>,
    },
    TrashPrepared {
        resp: TrashActionPrepareResponse,
        target_block_ids: Vec<String>,
    },
    TrashMutated {
        notice: String,
    },
    DevicesListOk {
        resp: DevicesListResponse,
        raw: serde_json::Value,
    },
    DevicePrepared {
        action: String,
        resp: DeviceActionPrepareResponse,
    },
    DeviceMutated {
        notice: String,
    },
    SyncNowOk {
        resp: SyncNowResponse,
    },
    PluginCatalogOk {
        report: PluginDiscoveryReportDto,
    },
    PluginOptionsOk {
        plugin_id: String,
        raw: serde_json::Value,
    },
    PluginMutated {
        notice: String,
        reload_catalog: bool,
    },
    BlockedOpsOk {
        ops: Vec<BlockedTier2OpDto>,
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
    BiometricStatus {
        availability: BiometricAvailability,
        enrolled: bool,
    },
    BiometricUnlockResult {
        auth_req_id: u64,
        result: Result<BiometricPassKeyRecord, BiometricAuthError>,
    },
    BiometricEnrollResult {
        result: Result<(), BiometricAuthError>,
    },
    BiometricUnenrollResult {
        result: Result<(), BiometricAuthError>,
    },
    StatusNotice(String),
}

pub(crate) struct BgBridge {
    pub(crate) cmd_tx: tokio::sync::mpsc::UnboundedSender<BgCommand>,
    pub(crate) evt_rx: std::sync::mpsc::Receiver<BgEvent>,
    _thread: std::thread::JoinHandle<()>,
    pub(crate) vault_panel: VaultPanelState,
    pub(crate) vault_passphrase_input: Entity<InputState>,
    _vault_passphrase_sub: Subscription,
}

fn extract_upgrade_min(err: &TransportError) -> Option<String> {
    err.api_error().and_then(|b| {
        b.details
            .as_ref()
            .and_then(|d| d.get("min_client_version"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned)
    })
}

fn send_transport_err(tx: &std::sync::mpsc::Sender<BgEvent>, label: &str, err: TransportError) {
    if err.is_upgrade_required() {
        let _ = tx.send(BgEvent::UpgradeRequired {
            min_version: extract_upgrade_min(&err),
        });
    }
    let _ = tx.send(BgEvent::StatusNotice(format!("{label}：{err}")));
}

impl BgBridge {
    pub(crate) fn spawn_with_biometric(
        data_dir: PathBuf,
        biometric_backend: Arc<dyn BiometricBackend>,
        vault_passphrase_input: Entity<InputState>,
        vault_passphrase_sub: Subscription,
    ) -> Self {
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
                    let bio_dir = data_dir.clone();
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
                            BgCommand::StartLocalWorkspace { conn_gen } => {
                                let dir = data_dir.clone();
                                let init_res = tokio::task::spawn_blocking(move || {
                                    let _ = std::fs::create_dir_all(&dir);
                                    let Some(cli_bin) = resolve_mynote_cli_binary() else {
                                        return Err("未找到 mynote 可执行文件".to_string());
                                    };
                                    let status = std::process::Command::new(&cli_bin)
                                        .arg("--data-dir")
                                        .arg(&dir)
                                        .args(["buf", "ls"])
                                        .stdin(std::process::Stdio::null())
                                        .stdout(std::process::Stdio::null())
                                        .stderr(std::process::Stdio::null())
                                        .status()
                                        .map_err(|e| e.to_string())?;
                                    if !status.success() {
                                        return Err(format!("初始化本地笔记库失败（退出码 {:?}）", status.code()));
                                    }
                                    match ensure_existing_daemon_running(&dir) {
                                        DaemonAutostartOutcome::AlreadyRunning
                                        | DaemonAutostartOutcome::SpawnedAndReady => Ok(()),
                                        DaemonAutostartOutcome::SpawnFailed(e) => Err(e),
                                        DaemonAutostartOutcome::DaemonBinaryNotFound => {
                                            Err("未找到 mynote 可执行文件".to_string())
                                        }
                                        DaemonAutostartOutcome::FreshUninitialized => {
                                            Err("初始化后未检测到数据库文件".to_string())
                                        }
                                    }
                                })
                                .await
                                .unwrap_or_else(|e| Err(e.to_string()));
                                match init_res {
                                    Ok(()) => {
                                        connect_and_bootstrap(
                                            conn_gen,
                                            false,
                                            &data_dir,
                                            &client,
                                            &evt_tx,
                                            &mut ws_abort,
                                        )
                                        .await;
                                    }
                                    Err(message) => {
                                        let _ = evt_tx.send(BgEvent::ConnectFailed {
                                            conn_gen,
                                            message,
                                        });
                                    }
                                }
                            }
                            BgCommand::ConnectAndBootstrap {
                                conn_gen,
                                try_autostart,
                            } => {
                                connect_and_bootstrap(
                                    conn_gen,
                                    try_autostart,
                                    &data_dir,
                                    &client,
                                    &evt_tx,
                                    &mut ws_abort,
                                )
                                .await;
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
                                        Err(e) => send_transport_err(&tx, "拉取笔记失败", e),
                                    }
                                });
                            }
                            BgCommand::CreateBuffer { name } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.create_buffer(&name).await {
                                        Ok(buffer) => {
                                            let _ = tx.send(BgEvent::BufferCreated { buffer });
                                        }
                                        Err(e) => send_transport_err(&tx, "创建笔记本失败", e),
                                    }
                                });
                            }
                            BgCommand::PatchBuffer { buffer_id, request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.patch_buffer(&buffer_id, &request).await {
                                        Ok(buffer) => {
                                            let _ = tx.send(BgEvent::BufferUpdated { buffer });
                                        }
                                        Err(e) => send_transport_err(&tx, "更新笔记本失败", e),
                                    }
                                });
                            }
                            BgCommand::DeleteBuffer { buffer_id } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.delete_buffer(&buffer_id).await {
                                        Ok(_) => {
                                            let _ = tx.send(BgEvent::BufferDeleted { buffer_id });
                                        }
                                        Err(e) => send_transport_err(&tx, "删除笔记本失败", e),
                                    }
                                });
                            }
                            BgCommand::CreateBlock {
                                buffer_id,
                                lang,
                                after_id,
                                focus_after,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let mut req =
                                        CreateBlockRequest::tier1(buffer_id, lang, String::new());
                                    req.after_id = after_id;
                                    match c.create_block(&req).await {
                                        Ok(dto) => {
                                            let _ = tx.send(BgEvent::BlockCreated {
                                                dto,
                                                focus_after,
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "新建块失败", e),
                                    }
                                });
                            }
                            BgCommand::CreateTier2Block { request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.create_block(&request).await {
                                        Ok(dto) => {
                                            let _ = tx.send(BgEvent::BlockCreated {
                                                dto,
                                                focus_after: true,
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "新建受保护块失败", e),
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
                                            if err.is_upgrade_required() {
                                                let _ = tx.send(BgEvent::UpgradeRequired {
                                                    min_version: extract_upgrade_min(&err),
                                                });
                                            }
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
                                            if err.is_upgrade_required() {
                                                let _ = tx.send(BgEvent::UpgradeRequired {
                                                    min_version: extract_upgrade_min(&err),
                                                });
                                            }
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
                            BgCommand::PatchBlockLang { block_id, lang } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.patch_block_lang(&block_id, &lang).await {
                                        Ok(dto) => {
                                            let _ = tx.send(BgEvent::BlockUpdated { dto });
                                        }
                                        Err(e) => send_transport_err(&tx, "切换块语言失败", e),
                                    }
                                });
                            }
                            BgCommand::MoveBlock {
                                block_id,
                                after_id,
                                before_id,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c
                                        .move_block(
                                            &block_id,
                                            after_id.as_deref(),
                                            before_id.as_deref(),
                                        )
                                        .await
                                    {
                                        Ok(dto) => {
                                            let _ = tx.send(BgEvent::BlockUpdated { dto });
                                        }
                                        Err(e) => send_transport_err(&tx, "调整块顺序失败", e),
                                    }
                                });
                            }
                            BgCommand::DeleteBlock {
                                block_id,
                                expected_heads,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.delete_block(&block_id, expected_heads).await {
                                        Ok(_) => {
                                            let _ = tx.send(BgEvent::BlockDeleted { block_id });
                                        }
                                        Err(e) => send_transport_err(&tx, "移入回收站失败", e),
                                    }
                                });
                            }
                            BgCommand::LockBlock { block_id, request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.lock_block(&block_id, &request).await {
                                        Ok(dto) => {
                                            let _ = tx.send(BgEvent::BlockUpdated { dto });
                                        }
                                        Err(e) => send_transport_err(&tx, "加密锁定失败", e),
                                    }
                                });
                            }
                            BgCommand::UnlockBlock { block_id, request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.unlock_block(&block_id, &request).await {
                                        Ok(dto) => {
                                            let _ = tx.send(BgEvent::BlockUpdated { dto });
                                        }
                                        Err(e) => send_transport_err(&tx, "降级为标准块失败", e),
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
                                            send_transport_err(&tx, "更新保险库密钥头失败", err)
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
                                        Err(err) => send_transport_err(&tx, "冲突解决失败", err),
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
                                            let joined =
                                                tokio::task::spawn_blocking(move || rx.recv()).await;
                                            match joined {
                                                Ok(Ok(Ok(outcome))) => {
                                                    let _ = tx.send(BgEvent::Tier2PluginDone {
                                                        outcome,
                                                    });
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
                                                        message: "保险库插件工作线程异常中止"
                                                            .to_string(),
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
                            BgCommand::InvokeTier1Plugin {
                                plugin_id,
                                block_id,
                                slot,
                                action,
                                content,
                                lang,
                                expected_heads,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let req = InvokeTier1PluginRequest {
                                        slot: Some(slot),
                                        action: Some(action),
                                        block_id: Some(block_id.clone()),
                                        expected_heads,
                                        args: Default::default(),
                                        content: Some(content),
                                        lang: Some(lang),
                                    };
                                    match c.invoke_tier1_plugin(&plugin_id, &req).await {
                                        Ok(raw) => {
                                            match serde_json::from_value::<PluginResult>(raw) {
                                                Ok(result) => {
                                                    let _ = tx.send(BgEvent::Tier1PluginDone {
                                                        block_id,
                                                        plugin_id,
                                                        result,
                                                    });
                                                }
                                                Err(parse_err) => {
                                                    let _ = tx.send(BgEvent::StatusNotice(format!(
                                                        "解析插件结果失败：{parse_err}"
                                                    )));
                                                }
                                            }
                                        }
                                        Err(e) => send_transport_err(&tx, "执行插件失败", e),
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
                                            let _ = tx.send(BgEvent::ClipboardPageOk {
                                                page,
                                                append,
                                            });
                                        }
                                        Err(err) => send_transport_err(&tx, "拉取剪贴板失败", err),
                                    }
                                });
                            }
                            BgCommand::LoadClipBlob { clip_id } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.get_clip_blob(&clip_id).await {
                                        Ok((mime, bytes)) => {
                                            let decoded = tokio::task::spawn_blocking(move || {
                                                crate::workbench_panels::decode_safe_clip_image_bytes(
                                                    &mime, &bytes,
                                                )
                                            })
                                            .await
                                            .ok()
                                            .flatten();
                                            if let Some((image, width, height)) = decoded {
                                                let _ = tx.send(BgEvent::ClipBlobOk {
                                                    clip_id,
                                                    image,
                                                    width,
                                                    height,
                                                });
                                            } else {
                                                let _ = tx.send(BgEvent::ClipBlobErr {
                                                    clip_id,
                                                    message: "原图解码失败或格式不受支持"
                                                        .to_string(),
                                                });
                                            }
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgEvent::ClipBlobErr {
                                                clip_id,
                                                message: format!("{err}"),
                                            });
                                        }
                                    }
                                });
                            }
                            BgCommand::ClipPromote { clip_id, buffer_id } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let req = crate::protocol::PromoteClipRequest {
                                        buffer_id,
                                        lang: None,
                                    };
                                    match c.promote_clip(&clip_id, &req).await {
                                        Ok(res) => {
                                            let _ = tx.send(BgEvent::BlockCreated {
                                                dto: res.block,
                                                focus_after: true,
                                            });
                                            let _ = tx.send(BgEvent::ClipboardMutated {
                                                notice: "已保存到笔记流".to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "保存剪贴板失败", e),
                                    }
                                });
                            }
                            BgCommand::ClipApply { clip_id } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.apply_clip(&clip_id).await {
                                        Ok(_) => {
                                            let _ = tx.send(BgEvent::ClipboardMutated {
                                                notice: "已复制到系统剪贴板".to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "应用剪贴板失败", e),
                                    }
                                });
                            }
                            BgCommand::ClipDelete { clip_id } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.delete_clip(&clip_id).await {
                                        Ok(_) => {
                                            let _ = tx.send(BgEvent::ClipboardMutated {
                                                notice: "已删除剪贴板条目".to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "删除剪贴板失败", e),
                                    }
                                });
                            }
                            BgCommand::ClipUndo => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.undo_clip().await {
                                        Ok(_) => {
                                            let _ = tx.send(BgEvent::ClipboardMutated {
                                                notice: "已撤销刚才的剪贴板清理".to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "撤销失败", e),
                                    }
                                });
                            }
                            BgCommand::ClipPatchWatch { request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.patch_clip_watch(&request).await {
                                        Ok(watch) => {
                                            let _ = tx.send(BgEvent::ClipboardWatchUpdated { watch });
                                        }
                                        Err(e) => send_transport_err(&tx, "切换监听开关失败", e),
                                    }
                                });
                            }
                            BgCommand::ClipPrune { request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.prune_clips(&request).await {
                                        Ok(resp) => {
                                            if resp.dry_run {
                                                let _ = tx.send(BgEvent::ClipPrunePreviewOk { resp });
                                            } else {
                                                let _ = tx.send(BgEvent::ClipCleanupDone {
                                                    deleted_count: resp.deleted_count,
                                                    freed_bytes: resp.freed_bytes,
                                                    cloud_quota: resp.cloud_quota,
                                                    cleared_local: false,
                                                });
                                            }
                                        }
                                        Err(e) => {
                                            if e.is_upgrade_required() {
                                                let _ = tx.send(BgEvent::UpgradeRequired {
                                                    min_version: extract_upgrade_min(&e),
                                                });
                                            }
                                            let _ = tx.send(BgEvent::ClipCleanupErr {
                                                message: format!("剪贴板清理失败：{e}"),
                                            });
                                        }
                                    }
                                });
                            }
                            BgCommand::ClipClear { scope } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.clear_clips(scope.as_str()).await {
                                        Ok(res) => {
                                            let _ = tx.send(BgEvent::ClipCleanupDone {
                                                deleted_count: res.deleted_count,
                                                freed_bytes: res.freed_bytes,
                                                cloud_quota: res.cloud_quota,
                                                cleared_local: scope != ClipDeleteScope::Cloud,
                                            });
                                        }
                                        Err(e) => {
                                            if e.is_upgrade_required() {
                                                let _ = tx.send(BgEvent::UpgradeRequired {
                                                    min_version: extract_upgrade_min(&e),
                                                });
                                            }
                                            let _ = tx.send(BgEvent::ClipCleanupErr {
                                                message: format!("清空剪贴板失败：{e}"),
                                            });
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
                                        Err(err) => send_transport_err(&tx, "拉取块历史失败", err),
                                    }
                                });
                            }
                            BgCommand::LoadBlockHistoryOp {
                                block_id,
                                op_id,
                                is_locked,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.block_history_op(&block_id, &op_id).await {
                                        Ok(content) => {
                                            let _ = tx.send(BgEvent::BlockHistoryOpOk {
                                                content,
                                                is_locked,
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "加载历史版本失败", e),
                                    }
                                });
                            }
                            BgCommand::RevertBlock { block_id, request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.revert_block(&block_id, &request).await {
                                        Ok(dto) => {
                                            let _ = tx.send(BgEvent::BlockReverted { dto });
                                        }
                                        Err(e) => send_transport_err(&tx, "回退版本失败", e),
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
                                        Err(err) => send_transport_err(&tx, "拉取回收站失败", err),
                                    }
                                });
                            }
                            BgCommand::TrashRestoreTier1 { block_id } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.restore_trash_tier1(&block_id).await {
                                        Ok(dto) => {
                                            let _ = tx.send(BgEvent::BlockCreated {
                                                dto,
                                                focus_after: true,
                                            });
                                            let _ = tx.send(BgEvent::TrashMutated {
                                                notice: "已从回收站恢复笔记块".to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "恢复失败", e),
                                    }
                                });
                            }
                            BgCommand::TrashPrepare {
                                request,
                                target_block_ids,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.prepare_trash_action(&request).await {
                                        Ok(resp) => {
                                            let _ = tx.send(BgEvent::TrashPrepared {
                                                resp,
                                                target_block_ids,
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "准备清理确认失败", e),
                                    }
                                });
                            }
                            BgCommand::TrashCommit { request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.commit_trash_action(&request).await {
                                        Ok(_) => {
                                            let _ = tx.send(BgEvent::TrashMutated {
                                                notice: "已完成不可恢复清理".to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "确认清理失败", e),
                                    }
                                });
                            }
                            BgCommand::LoadDevices => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.list_devices().await {
                                        Ok(raw) => {
                                            let resp = serde_json::from_value::<DevicesListResponse>(
                                                raw.clone(),
                                            )
                                            .unwrap_or_default();
                                            let _ = tx.send(BgEvent::DevicesListOk { resp, raw });
                                        }
                                        Err(e) => send_transport_err(&tx, "拉取设备列表失败", e),
                                    }
                                });
                            }
                            BgCommand::SyncNow => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.sync_now().await {
                                        Ok(resp) => {
                                            let _ = tx.send(BgEvent::SyncNowOk { resp });
                                        }
                                        Err(e) => send_transport_err(&tx, "立即同步失败", e),
                                    }
                                });
                            }
                            BgCommand::SpaceCreate { request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.space_create(&request).await {
                                        Ok(_) => {
                                            let _ = tx.send(BgEvent::DeviceMutated {
                                                notice: "已创建云端空间".to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "创建空间失败", e),
                                    }
                                });
                            }
                            BgCommand::SpaceClaim { request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.space_claim(&request).await {
                                        Ok(_) => {
                                            let _ = tx.send(BgEvent::DeviceMutated {
                                                notice: "设备配对成功".to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "配对空间失败", e),
                                    }
                                });
                            }
                            BgCommand::SpaceRecover { request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.space_recover(&request).await {
                                        Ok(_) => {
                                            let _ = tx.send(BgEvent::DeviceMutated {
                                                notice: "空间恢复成功".to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "恢复空间失败", e),
                                    }
                                });
                            }
                            BgCommand::DevicePrepare { request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let action = request.action.clone();
                                    match c.prepare_device_action(&request).await {
                                        Ok(resp) => {
                                            let _ = tx.send(BgEvent::DevicePrepared { action, resp });
                                        }
                                        Err(e) => send_transport_err(&tx, "准备设备操作失败", e),
                                    }
                                });
                            }
                            BgCommand::DeviceCommit { request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.commit_device_action(&request).await {
                                        Ok(_) => {
                                            let _ = tx.send(BgEvent::DeviceMutated {
                                                notice: "设备操作已提交".to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "提交设备操作失败", e),
                                    }
                                });
                            }
                            BgCommand::LoadPluginCatalog => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.list_plugins().await {
                                        Ok(report) => {
                                            let _ = tx.send(BgEvent::PluginCatalogOk { report });
                                        }
                                        Err(e) => send_transport_err(&tx, "加载插件目录失败", e),
                                    }
                                });
                            }
                            BgCommand::LoadPluginOptions { plugin_id } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.get_plugin_options(&plugin_id).await {
                                        Ok(raw) => {
                                            let _ = tx.send(BgEvent::PluginOptionsOk {
                                                plugin_id,
                                                raw,
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "加载插件设置失败", e),
                                    }
                                });
                            }
                            BgCommand::SavePluginOptions { plugin_id, request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.put_plugin_options(&plugin_id, &request).await {
                                        Ok(_) => {
                                            let _ = tx.send(BgEvent::PluginMutated {
                                                notice: "插件设置已保存".to_string(),
                                                reload_catalog: true,
                                            });
                                        }
                                        Err(e) => send_transport_err(&tx, "保存插件设置失败", e),
                                    }
                                });
                            }
                            BgCommand::LoadBlockedOps => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    if let Ok(ops) = c.list_blocked_ops().await {
                                        let _ = tx.send(BgEvent::BlockedOpsOk { ops });
                                    }
                                });
                            }
                            BgCommand::RekeyBlockedOp { op_id, request } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.rekey_blocked_op(&op_id, &request).await {
                                        Ok(dto) => {
                                            let _ = tx.send(BgEvent::BlockUpdated { dto });
                                        }
                                        Err(e) => send_transport_err(&tx, "重新加密迁移失败", e),
                                    }
                                });
                            }
                            BgCommand::BiometricProbe => {
                                let backend = biometric_backend.clone();
                                let dir = bio_dir.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let res = tokio::task::spawn_blocking(move || {
                                        let availability = backend.availability();
                                        let enrolled = availability.available
                                            && backend.is_enrolled(&dir);
                                        (availability, enrolled)
                                    })
                                    .await;
                                    if let Ok((availability, enrolled)) = res {
                                        let _ = tx.send(BgEvent::BiometricStatus {
                                            availability,
                                            enrolled,
                                        });
                                    }
                                });
                            }
                            BgCommand::BiometricUnlock {
                                auth_req_id,
                                reason,
                            } => {
                                let backend = biometric_backend.clone();
                                let dir = bio_dir.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let result = tokio::task::spawn_blocking(move || {
                                        backend.authenticate_and_load(&dir, &reason)
                                    })
                                    .await
                                    .unwrap_or_else(|e| {
                                        Err(BiometricAuthError::AuthFailed(format!(
                                            "生物识别任务异常中止：{e}"
                                        )))
                                    });
                                    let _ = tx.send(BgEvent::BiometricUnlockResult {
                                        auth_req_id,
                                        result,
                                    });
                                });
                            }
                            BgCommand::BiometricEnroll { record } => {
                                let backend = biometric_backend.clone();
                                let dir = bio_dir.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let result = tokio::task::spawn_blocking(move || {
                                        backend.enroll(&dir, &record)
                                    })
                                    .await
                                    .unwrap_or_else(|e| {
                                        Err(BiometricAuthError::KeychainAccessDenied(format!(
                                            "钥匙串写入任务异常中止：{e}"
                                        )))
                                    });
                                    let _ = tx.send(BgEvent::BiometricEnrollResult { result });
                                });
                            }
                            BgCommand::BiometricUnenroll => {
                                let backend = biometric_backend.clone();
                                let dir = bio_dir.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let result = tokio::task::spawn_blocking(move || {
                                        backend.unenroll(&dir)
                                    })
                                    .await
                                    .unwrap_or_else(|e| {
                                        Err(BiometricAuthError::KeychainAccessDenied(format!(
                                            "钥匙串清理任务异常中止：{e}"
                                        )))
                                    });
                                    let _ = tx.send(BgEvent::BiometricUnenrollResult { result });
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
            vault_panel: VaultPanelState::default(),
            vault_passphrase_input,
            _vault_passphrase_sub: vault_passphrase_sub,
        }
    }

    pub(crate) fn send(&self, cmd: BgCommand) {
        let _ = self.cmd_tx.send(cmd);
    }
}

impl Drop for BgBridge {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(BgCommand::Shutdown);
    }
}

async fn connect_and_bootstrap(
    conn_gen: ConnectionGen,
    try_autostart: bool,
    data_dir: &PathBuf,
    client: &LocalDaemonClient,
    evt_tx: &std::sync::mpsc::Sender<BgEvent>,
    ws_abort: &mut Option<tokio::task::AbortHandle>,
) {
    if let Some(h) = ws_abort.take() {
        h.abort();
    }
    if try_autostart {
        match ensure_existing_daemon_running(data_dir) {
            DaemonAutostartOutcome::FreshUninitialized => {
                let _ = evt_tx.send(BgEvent::FreshOnboarding { conn_gen });
                return;
            }
            DaemonAutostartOutcome::DaemonBinaryNotFound => {
                let _ = evt_tx.send(BgEvent::ConnectFailed {
                    conn_gen,
                    message: format!(
                        "检测到已有笔记库，但未找到 `mynote` 命令行程序以自动拉起服务。请手动运行 `MYNOTE_DATA_DIR={} mynote daemon`。",
                        data_dir.display()
                    ),
                });
                return;
            }
            DaemonAutostartOutcome::SpawnFailed(msg) => {
                let _ = evt_tx.send(BgEvent::ConnectFailed {
                    conn_gen,
                    message: msg,
                });
                return;
            }
            DaemonAutostartOutcome::AlreadyRunning | DaemonAutostartOutcome::SpawnedAndReady => {}
        }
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
                        while let Some(item) = LocalDaemonClient::next_ws_frame(&mut ws_stream).await
                        {
                            match item {
                                Ok(frame) => {
                                    if tx_ws
                                        .send(BgEvent::WsFrame { conn_gen, frame })
                                        .is_err()
                                    {
                                        break;
                                    }
                                }
                                Err(err) => {
                                    let _ = tx_ws.send(BgEvent::WsDisconnected {
                                        conn_gen,
                                        reason: err.to_string(),
                                    });
                                    break;
                                }
                            }
                        }
                        let _ = tx_ws.send(BgEvent::WsDisconnected {
                            conn_gen,
                            reason: "本地连接已关闭".to_string(),
                        });
                    });
                    *ws_abort = Some(handle.abort_handle());
                }
                (Err(e), _) | (_, Err(e)) => {
                    if e.is_upgrade_required() {
                        let _ = evt_tx.send(BgEvent::UpgradeRequired {
                            min_version: extract_upgrade_min(&e),
                        });
                    }
                    let _ = evt_tx.send(BgEvent::ConnectFailed {
                        conn_gen,
                        message: e.to_string(),
                    });
                }
            }
        }
        Err(err) => {
            if err.is_upgrade_required() {
                let _ = evt_tx.send(BgEvent::UpgradeRequired {
                    min_version: extract_upgrade_min(&err),
                });
            }
            let _ = evt_tx.send(BgEvent::ConnectFailed {
                conn_gen,
                message: err.to_string(),
            });
        }
    }
}
