//! Dedicated background Tokio transport + Tier 2 WASM / biometric worker bridge for `DaemonWorkbenchView`.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use gpui_kit::component::input::InputState;
use gpui_kit::{Entity, Subscription};
use mynote_core::plugin::{DeclarativeView, PluginResult, PluginSlot, ToastLevel};
use zeroize::Zeroizing;

use crate::i18n::{format_placeholders, t};
use crate::platform_shell::{
    DaemonAutostartOutcome, HudTone, ensure_existing_daemon_running, resolve_mynote_cli_binary,
};
use crate::prefs::Locale;
use crate::protocol::{
    BlockDto, BlockHistoryContentDto, BlockSearchHitDto, BlockedTier2OpDto,
    BootstrapResponse, BufferDto,
    ClipDeleteScope, ClipListResponse, ClipPruneRequest, ClipPruneResponse, ClipWatchConfigDto,
    CloudClipQuotaDto, CreateBlockRequest, DeviceActionCommitRequest, DeviceActionPrepareRequest,
    DeviceActionPrepareResponse, DevicesListResponse, HistoryEntryDto,
    InvokeTier1PluginRequest, LocalWsFrame, LockBlockRequest, PatchBlockRequest,
    PatchBufferRequest, PatchClipWatchRequest, PiclistConfigViewDto, PiclistUploadRequest,
    PiclistUploadResponse, PluginDiscoveryReportDto, PutPluginOptionsRequest,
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
    AppendTier1ToNamedBuffer {
        buffer_name: String,
        lang: String,
        content: String,
        switch_and_focus: bool,
        notice: Option<String>,
    },
    RunQuickExcerpt {
        raw_text: String,
        source_lang: Option<String>,
        source_buffer_name: Option<String>,
        fallback_default_buffer: String,
        from_background: bool,
    },
    SearchBlocks {
        req_seq: u64,
        query: String,
        limit: usize,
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
        block_id: Option<String>,
        slot: PluginSlot,
        action: String,
        content: Option<String>,
        lang: Option<String>,
        expected_heads: Vec<String>,
    },
    InvokeTier1PluginWithArgs {
        plugin_id: String,
        block_id: Option<String>,
        slot: PluginSlot,
        action: String,
        content: Option<String>,
        lang: Option<String>,
        expected_heads: Vec<String>,
        args: std::collections::BTreeMap<String, serde_json::Value>,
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
    LoadPiclistConfig,
    UploadClipboardImageToPiclist {
        block_id: String,
        lang: String,
        placeholder: String,
    },
    UploadImageBytesToPiclist {
        block_id: String,
        lang: String,
        placeholder: String,
        filename: Option<String>,
        mime: String,
        bytes: Vec<u8>,
    },
    UploadImageFileToPiclist {
        block_id: String,
        lang: String,
        placeholder: String,
        path: PathBuf,
    },
    FetchPiclistImage {
        url: String,
    },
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
    BufferCreatedQuiet {
        buffer: BufferDto,
    },
    BlockCreatedInBuffer {
        dto: BlockDto,
        switch_and_focus: bool,
    },
    SearchBlocksOk {
        req_seq: u64,
        hits: Vec<BlockSearchHitDto>,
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
        block_id: Option<String>,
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
    PiclistConfigOk {
        config: PiclistConfigViewDto,
    },
    PiclistUploadFinished {
        block_id: String,
        placeholder: String,
        result: Result<PiclistUploadResponse, String>,
    },
    PiclistImageLoaded {
        url: String,
        image: Arc<gpui_kit::RenderImage>,
        width: u32,
        height: u32,
    },
    PiclistImageFailed {
        url: String,
        message: String,
    },
    QuickExcerptFinished {
        tone: HudTone,
        message: String,
        from_background: bool,
    },
    StatusNotice(String),
}

pub(crate) struct BgBridge {
    pub(crate) cmd_tx: tokio::sync::mpsc::UnboundedSender<BgCommand>,
    pub(crate) evt_rx: std::sync::mpsc::Receiver<BgEvent>,
    _thread: std::thread::JoinHandle<()>,
    locale: Arc<AtomicU8>,
    pub(crate) vault_panel: VaultPanelState,
    pub(crate) vault_passphrase_input: Entity<InputState>,
    _vault_passphrase_sub: Subscription,
    pub(crate) piclist: crate::piclist::PiclistDesktopState,
}

fn current_locale(flag: &AtomicU8) -> crate::prefs::Locale {
    if flag.load(Ordering::Relaxed) == 1 {
        crate::prefs::Locale::ZhCn
    } else {
        crate::prefs::Locale::En
    }
}

fn pick<'a>(is_zh: bool, zh: &'a str, en: &'a str) -> &'a str {
    if is_zh { zh } else { en }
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

fn send_transport_err(
    tx: &std::sync::mpsc::Sender<BgEvent>,
    is_zh: bool,
    zh: &str,
    en: &str,
    err: TransportError,
) {
    if err.is_upgrade_required() {
        let _ = tx.send(BgEvent::UpgradeRequired {
            min_version: extract_upgrade_min(&err),
        });
    }
    let prefix = pick(is_zh, zh, en);
    let detail = match &err {
        TransportError::Api { body, .. } => body.message.clone(),
        _ => err.to_string(),
    };
    let sep = if is_zh { "：" } else { ": " };
    let _ = tx.send(BgEvent::StatusNotice(format!("{prefix}{sep}{detail}")));
}

impl BgBridge {
    pub(crate) fn spawn_with_biometric(
        data_dir: PathBuf,
        biometric_backend: Arc<dyn BiometricBackend>,
        vault_passphrase_input: Entity<InputState>,
        vault_passphrase_sub: Subscription,
    ) -> Self {
        let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel::<BgCommand>();
        let bg_self_tx = cmd_tx.clone();
        let (evt_tx, evt_rx) = std::sync::mpsc::channel::<BgEvent>();
        let locale = Arc::new(AtomicU8::new(0));
        let bg_locale = locale.clone();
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
                        let is_zh = bg_locale.load(Ordering::Relaxed) == 1;
                        let loc = current_locale(&bg_locale);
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
                                        return Err(pick(
                                            is_zh,
                                            "未找到 mynote 可执行文件",
                                            "`mynote` executable not found",
                                        )
                                        .to_string());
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
                                        return Err(if is_zh {
                                            format!(
                                                "初始化本地笔记库失败（退出码 {:?}）",
                                                status.code()
                                            )
                                        } else {
                                            format!(
                                                "Failed initializing local workspace (exit code {:?})",
                                                status.code()
                                            )
                                        });
                                    }
                                    match ensure_existing_daemon_running(&dir) {
                                        DaemonAutostartOutcome::AlreadyRunning
                                        | DaemonAutostartOutcome::SpawnedAndReady => Ok(()),
                                        DaemonAutostartOutcome::SpawnFailed(e) => Err(e),
                                        DaemonAutostartOutcome::DaemonBinaryNotFound => {
                                            Err(pick(
                                                is_zh,
                                                "未找到 mynote 可执行文件",
                                                "`mynote` executable not found",
                                            )
                                            .to_string())
                                        }
                                        DaemonAutostartOutcome::FreshUninitialized => {
                                            Err(pick(
                                                is_zh,
                                                "初始化后未检测到数据库文件",
                                                "Workspace database file not found after initialization",
                                            )
                                            .to_string())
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
                                            loc,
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
                                    loc,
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "拉取笔记失败",
                                            "Failed loading blocks",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "创建笔记本失败",
                                            "Failed creating notebook",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "更新笔记本失败",
                                            "Failed updating notebook",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "删除笔记本失败",
                                            "Failed deleting notebook",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "新建块失败",
                                            "Failed creating block",
                                            e,
                                        ),
                                    }
                                });
                            }
                            BgCommand::AppendTier1ToNamedBuffer {
                                buffer_name,
                                lang,
                                content,
                                switch_and_focus,
                                notice,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let safe_buf = crate::prefs::DesktopPrefs::sanitize_default_buffer_name(
                                        &buffer_name,
                                    );
                                    let req = CreateBlockRequest::tier1(
                                        safe_buf.clone(),
                                        lang.clone(),
                                        content.clone(),
                                    );
                                    let create_res = match c.create_block(&req).await {
                                        Ok(dto) => Ok(dto),
                                        Err(TransportError::Api { status: 404, .. }) => {
                                            match c.create_buffer(&safe_buf).await {
                                                Ok(new_buf) => {
                                                    let retry_req = CreateBlockRequest::tier1(
                                                        new_buf.id.clone(),
                                                        lang,
                                                        content,
                                                    );
                                                    let _ = tx.send(BgEvent::BufferCreatedQuiet {
                                                        buffer: new_buf,
                                                    });
                                                    c.create_block(&retry_req).await
                                                }
                                                Err(e) => Err(e),
                                            }
                                        }
                                        Err(other) => Err(other),
                                    };
                                    match create_res {
                                        Ok(dto) => {
                                            let _ = tx.send(BgEvent::BlockCreatedInBuffer {
                                                dto,
                                                switch_and_focus,
                                            });
                                            if let Some(msg) = notice {
                                                let _ = tx.send(BgEvent::StatusNotice(msg));
                                            }
                                        }
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "速记写入默认笔记本失败",
                                            "Failed appending to default notebook",
                                            e,
                                        ),
                                    }
                                });
                            }
                            BgCommand::RunQuickExcerpt {
                                raw_text,
                                source_lang,
                                source_buffer_name,
                                fallback_default_buffer,
                                from_background,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    execute_quick_excerpt(
                                        &c,
                                        &tx,
                                        loc,
                                        raw_text,
                                        source_lang,
                                        source_buffer_name,
                                        fallback_default_buffer,
                                        from_background,
                                    )
                                    .await;
                                });
                            }
                            BgCommand::SearchBlocks {
                                req_seq,
                                query,
                                limit,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    if let Ok(hits) = c.search_blocks(&query, None, limit).await {
                                        let _ = tx.send(BgEvent::SearchBlocksOk { req_seq, hits });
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "新建受保护块失败",
                                            "Failed creating protected block",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "切换块语言失败",
                                            "Failed changing block language",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "调整块顺序失败",
                                            "Failed reordering block",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "移入回收站失败",
                                            "Failed moving block to Trash",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "加密锁定失败",
                                            "Failed locking block in Vault",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "降级为标准块失败",
                                            "Failed moving block out of Vault",
                                            e,
                                        ),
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
                                        Err(err) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "更新保险库密钥头失败",
                                            "Failed updating Vault header",
                                            err,
                                        ),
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
                                        Err(err) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "冲突解决失败",
                                            "Failed resolving conflict",
                                            err,
                                        ),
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
                                                        message: pick(
                                                            is_zh,
                                                            "保险库插件工作线程异常中止",
                                                            "Vault plugin worker thread exited unexpectedly",
                                                        )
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
                                let _ = bg_self_tx.send(BgCommand::InvokeTier1PluginWithArgs {
                                    plugin_id,
                                    block_id,
                                    slot,
                                    action,
                                    content,
                                    lang,
                                    expected_heads,
                                    args: Default::default(),
                                });
                            }
                            BgCommand::InvokeTier1PluginWithArgs {
                                plugin_id,
                                block_id,
                                slot,
                                action,
                                content,
                                lang,
                                expected_heads,
                                args,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let req = InvokeTier1PluginRequest {
                                        slot: Some(slot),
                                        action: Some(action),
                                        block_id: block_id.clone(),
                                        expected_heads,
                                        args,
                                        content,
                                        lang,
                                    };
                                    match c.invoke_tier1_plugin(&plugin_id, &req).await {
                                        Ok(raw) => {
                                            if plugin_id == "piclist" {
                                                if let Ok(cfg) = c.get_piclist_config().await {
                                                    let _ = tx.send(BgEvent::PiclistConfigOk {
                                                        config: cfg,
                                                    });
                                                }
                                            }
                                            let applied_server_block = raw
                                                .get("block")
                                                .filter(|v| !v.is_null())
                                                .and_then(|v| serde_json::from_value::<BlockDto>(v.clone()).ok());
                                            let has_server_block = applied_server_block.is_some();
                                            if let Some(dto) = applied_server_block {
                                                let _ = tx.send(BgEvent::BlockUpdated { dto });
                                            }
                                            let result_val = raw
                                                .get("result")
                                                .cloned()
                                                .unwrap_or(raw);
                                            match serde_json::from_value::<PluginResult>(result_val) {
                                                Ok(result) => match (&result, has_server_block) {
                                                    (PluginResult::ReplaceContent { .. }, true) => {
                                                        let _ = tx.send(BgEvent::StatusNotice(
                                                            if is_zh {
                                                                format!("已应用插件 {plugin_id} 更新")
                                                            } else {
                                                                format!("Applied update from plugin {plugin_id}")
                                                            },
                                                        ));
                                                    }
                                                    (PluginResult::InsertBlock { .. }, true) => {
                                                        let _ = tx.send(BgEvent::StatusNotice(
                                                            if is_zh {
                                                                format!("插件 {plugin_id} 已插入新块")
                                                            } else {
                                                                format!("Inserted new block from plugin {plugin_id}")
                                                            },
                                                        ));
                                                    }
                                                    (PluginResult::Toast { message, .. }, _)
                                                        if block_id.is_none() =>
                                                    {
                                                        let _ = tx.send(BgEvent::StatusNotice(
                                                            message.clone(),
                                                        ));
                                                    }
                                                    (PluginResult::View { title, view }, _)
                                                        if block_id.is_none()
                                                            && plugin_id != "html-capsule" =>
                                                    {
                                                        let summary = match view {
                                                            DeclarativeView::Kv { items } => items
                                                                .first()
                                                                .map(|kv| format!("{title}: {} = {}", kv.key, kv.value))
                                                                .unwrap_or_else(|| title.clone()),
                                                            _ => title.clone(),
                                                        };
                                                        let _ = tx.send(BgEvent::StatusNotice(
                                                            summary,
                                                        ));
                                                    }
                                                    _ => {
                                                        let _ = tx.send(BgEvent::Tier1PluginDone {
                                                            block_id,
                                                            plugin_id,
                                                            result,
                                                        });
                                                    }
                                                },
                                                Err(parse_err) => {
                                                    let _ = tx.send(BgEvent::StatusNotice(
                                                        if is_zh {
                                                            format!("解析插件结果失败：{parse_err}")
                                                        } else {
                                                            format!("Failed parsing plugin result: {parse_err}")
                                                        },
                                                    ));
                                                }
                                            }
                                        }
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "执行插件失败",
                                            "Failed running plugin",
                                            e,
                                        ),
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
                                        Err(err) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "拉取剪贴板失败",
                                            "Failed loading clipboard",
                                            err,
                                        ),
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
                                                    message: pick(
                                                        is_zh,
                                                        "原图解码失败或格式不受支持",
                                                        "Original image decode failed or unsupported format",
                                                    )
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
                                                notice: crate::i18n::t(loc)
                                                    .bridge_clip_promoted
                                                    .to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "保存剪贴板失败",
                                            "Failed promoting clipboard item",
                                            e,
                                        ),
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
                                                notice: crate::i18n::t(loc)
                                                    .bridge_clip_applied
                                                    .to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "应用剪贴板失败",
                                            "Failed applying clipboard item",
                                            e,
                                        ),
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
                                                notice: crate::i18n::t(loc)
                                                    .bridge_clip_deleted
                                                    .to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "删除剪贴板失败",
                                            "Failed deleting clipboard item",
                                            e,
                                        ),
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
                                                notice: crate::i18n::t(loc)
                                                    .bridge_clip_undone
                                                    .to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "撤销失败",
                                            "Failed undoing clipboard",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "切换监听开关失败",
                                            "Failed updating auto-watch",
                                            e,
                                        ),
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
                                                message: if is_zh {
                                                    format!("剪贴板清理失败：{e}")
                                                } else {
                                                    format!("Clipboard cleanup failed: {e}")
                                                },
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
                                                message: if is_zh {
                                                    format!("清空剪贴板失败：{e}")
                                                } else {
                                                    format!("Failed clearing clipboard: {e}")
                                                },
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
                                        Err(err) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "拉取块历史失败",
                                            "Failed loading block history",
                                            err,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "加载历史版本失败",
                                            "Failed loading historical version",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "回退版本失败",
                                            "Failed reverting block",
                                            e,
                                        ),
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
                                        Err(err) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "拉取回收站失败",
                                            "Failed loading Trash",
                                            err,
                                        ),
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
                                                notice: crate::i18n::t(loc)
                                                    .bridge_trash_restored
                                                    .to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "恢复失败",
                                            "Failed restoring block",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "准备清理确认失败",
                                            "Failed preparing erasure",
                                            e,
                                        ),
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
                                                notice: crate::i18n::t(loc)
                                                    .bridge_trash_confirmed
                                                    .to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "确认清理失败",
                                            "Failed confirming erasure",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "拉取设备列表失败",
                                            "Failed loading devices",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "立即同步失败",
                                            "Sync failed",
                                            e,
                                        ),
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
                                                notice: crate::i18n::t(loc)
                                                    .bridge_space_created
                                                    .to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "创建空间失败",
                                            "Failed creating space",
                                            e,
                                        ),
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
                                                notice: crate::i18n::t(loc)
                                                    .bridge_space_joined
                                                    .to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "配对空间失败",
                                            "Failed pairing device",
                                            e,
                                        ),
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
                                                notice: crate::i18n::t(loc)
                                                    .bridge_space_recovered
                                                    .to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "恢复空间失败",
                                            "Failed recovering space",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "准备设备操作失败",
                                            "Failed preparing device action",
                                            e,
                                        ),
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
                                                notice: crate::i18n::t(loc)
                                                    .bridge_device_mutated
                                                    .to_string(),
                                            });
                                        }
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "提交设备操作失败",
                                            "Failed committing device action",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "加载插件目录失败",
                                            "Failed loading plugin catalog",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "加载插件设置失败",
                                            "Failed loading plugin settings",
                                            e,
                                        ),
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
                                                notice: crate::i18n::t(loc)
                                                    .bridge_plugins_saved
                                                    .to_string(),
                                                reload_catalog: true,
                                            });
                                        }
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "保存插件设置失败",
                                            "Failed saving plugin settings",
                                            e,
                                        ),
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
                                        Err(e) => send_transport_err(
                                            &tx,
                                            is_zh,
                                            "重新加密迁移失败",
                                            "Failed re-encrypting blocked update",
                                            e,
                                        ),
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
                                            "Biometric unlock worker aborted: {e}"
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
                                            "Keychain enroll task aborted: {e}"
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
                                            "Keychain remove task aborted: {e}"
                                        )))
                                    });
                                    let _ = tx.send(BgEvent::BiometricUnenrollResult { result });
                                });
                            }
                            BgCommand::LoadPiclistConfig => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    if let Ok(config) = c.get_piclist_config().await {
                                        let _ = tx.send(BgEvent::PiclistConfigOk { config });
                                    }
                                });
                            }
                            BgCommand::UploadClipboardImageToPiclist {
                                block_id,
                                lang,
                                placeholder,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let req = PiclistUploadRequest {
                                        block_id: Some(block_id.clone()),
                                        lang: Some(lang),
                                        from_system_clipboard: true,
                                        ..Default::default()
                                    };
                                    let result = c
                                        .upload_piclist_image(&req)
                                        .await
                                        .map_err(|e| e.to_string());
                                    let _ = tx.send(BgEvent::PiclistUploadFinished {
                                        block_id,
                                        placeholder,
                                        result,
                                    });
                                });
                            }
                            BgCommand::UploadImageBytesToPiclist {
                                block_id,
                                lang,
                                placeholder,
                                filename,
                                mime,
                                bytes,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let prepared = prepare_piclist_bytes_upload(
                                        &block_id,
                                        &lang,
                                        filename,
                                        Some(&mime),
                                        bytes,
                                    );
                                    let result = match prepared {
                                        Ok(req) => c
                                            .upload_piclist_image(&req)
                                            .await
                                            .map_err(|e| e.to_string()),
                                        Err(msg) => Err(msg),
                                    };
                                    let _ = tx.send(BgEvent::PiclistUploadFinished {
                                        block_id,
                                        placeholder,
                                        result,
                                    });
                                });
                            }
                            BgCommand::UploadImageFileToPiclist {
                                block_id,
                                lang,
                                placeholder,
                                path,
                            } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    let blk = block_id.clone();
                                    let lng = lang.clone();
                                    let prepared = tokio::task::spawn_blocking(move || {
                                        prepare_piclist_file_upload(&blk, &lng, &path)
                                    })
                                    .await
                                    .unwrap_or_else(|e| {
                                        Err(format!("Failed reading dropped/pasted image file: {e}"))
                                    });
                                    let result = match prepared {
                                        Ok(req) => c
                                            .upload_piclist_image(&req)
                                            .await
                                            .map_err(|e| e.to_string()),
                                        Err(msg) => Err(msg),
                                    };
                                    let _ = tx.send(BgEvent::PiclistUploadFinished {
                                        block_id,
                                        placeholder,
                                        result,
                                    });
                                });
                            }
                            BgCommand::FetchPiclistImage { url } => {
                                let c = client.clone();
                                let tx = evt_tx.clone();
                                tokio::spawn(async move {
                                    match c.get_piclist_proxied_image(&url).await {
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
                                                let _ = tx.send(BgEvent::PiclistImageLoaded {
                                                    url,
                                                    image,
                                                    width,
                                                    height,
                                                });
                                            } else {
                                                let _ = tx.send(BgEvent::PiclistImageFailed {
                                                    url,
                                                    message: if is_zh {
                                                        "位图解码校验未通过".to_string()
                                                    } else {
                                                        "Bitmap decode check failed".to_string()
                                                    },
                                                });
                                            }
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgEvent::PiclistImageFailed {
                                                url,
                                                message: err.to_string(),
                                            });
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
            locale,
            vault_panel: VaultPanelState::default(),
            vault_passphrase_input,
            _vault_passphrase_sub: vault_passphrase_sub,
            piclist: crate::piclist::PiclistDesktopState::default(),
        }
    }

    pub(crate) fn set_locale(&self, locale: crate::prefs::Locale) {
        self.locale.store(
            match locale {
                crate::prefs::Locale::En => 0,
                crate::prefs::Locale::ZhCn => 1,
            },
            Ordering::Relaxed,
        );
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
    locale: crate::prefs::Locale,
) {
    if let Some(h) = ws_abort.take() {
        h.abort();
    }
    let is_zh = locale == crate::prefs::Locale::ZhCn;
    if try_autostart {
        match ensure_existing_daemon_running(data_dir) {
            DaemonAutostartOutcome::FreshUninitialized => {
                let _ = evt_tx.send(BgEvent::FreshOnboarding { conn_gen });
                return;
            }
            DaemonAutostartOutcome::DaemonBinaryNotFound => {
                let _ = evt_tx.send(BgEvent::ConnectFailed {
                    conn_gen,
                    message: if is_zh {
                        format!(
                            "检测到已有笔记库，但未找到 `mynote` 命令行程序以自动拉起服务。请手动运行 `MYNOTE_DATA_DIR={} mynote daemon`。",
                            data_dir.display()
                        )
                    } else {
                        format!(
                            "Found an existing workspace, but could not find the `mynote` CLI binary to start the local service. Run `MYNOTE_DATA_DIR={} mynote daemon` manually.",
                            data_dir.display()
                        )
                    },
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
                            reason: crate::i18n::t(locale).bridge_local_conn_closed.to_string(),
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

const PICLIST_MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;

fn prepare_piclist_bytes_upload(
    block_id: &str,
    lang: &str,
    filename: Option<String>,
    declared_mime: Option<&str>,
    bytes: Vec<u8>,
) -> Result<PiclistUploadRequest, String> {
    use base64::Engine as _;

    if let Some(mime) = declared_mime {
        if mime.to_ascii_lowercase().contains("svg") {
            return Err("SVG images cannot be uploaded to PicList".to_string());
        }
    }
    if bytes.is_empty() || bytes.len() > PICLIST_MAX_IMAGE_BYTES {
        return Err("Image size exceeds 20 MiB upload limit or is empty".to_string());
    }
    let sniffed_mime = crate::piclist::sniff_piclist_raster_mime(&bytes, filename.as_deref())?;
    let data_b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(PiclistUploadRequest {
        block_id: Some(block_id.to_string()),
        lang: Some(lang.to_string()),
        filename,
        mime: Some(sniffed_mime.to_string()),
        data_b64: Some(data_b64),
        from_system_clipboard: false,
    })
}

fn prepare_piclist_file_upload(
    block_id: &str,
    lang: &str,
    path: &std::path::Path,
) -> Result<PiclistUploadRequest, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("Failed reading image metadata ({}): {e}", path.display()))?;
    if !meta.is_file() {
        return Err("Dropped path is not a regular file".to_string());
    }
    if meta.len() == 0 || meta.len() > PICLIST_MAX_IMAGE_BYTES as u64 {
        return Err("Image size exceeds 20 MiB upload limit or is empty".to_string());
    }
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(ToString::to_string);
    let bytes = std::fs::read(path)
        .map_err(|e| format!("Failed reading image file ({}): {e}", path.display()))?;
    prepare_piclist_bytes_upload(block_id, lang, filename, None, bytes)
}

fn format_saved_excerpt_msg(loc: Locale, buffer: &str, lang: Option<&str>) -> String {
    let s = t(loc);
    match lang.map(str::trim).filter(|l| !l.is_empty()) {
        Some(lang_label) => format_placeholders(
            s.excerpt_saved_with_lang_toast,
            &[("buffer", buffer), ("lang", lang_label)],
        ),
        None => format_placeholders(s.excerpt_saved_toast, &[("buffer", buffer)]),
    }
}

fn format_excerpt_transport_err(loc: Locale, err: &TransportError) -> String {
    let s = t(loc);
    let reason = match err {
        TransportError::DaemonUnavailable(_) | TransportError::Network(_) => {
            s.excerpt_service_offline_reason.to_string()
        }
        TransportError::Api { body, .. }
        | TransportError::UpgradeRequired(body)
        | TransportError::HeadMismatch(body) => body.message.clone(),
        TransportError::Forbidden { message, .. } => message.clone(),
        _ => err.to_string(),
    };
    format_placeholders(s.excerpt_failed_toast, &[("reason", &reason)])
}

fn is_plugin_missing_err(err: &TransportError) -> bool {
    matches!(err, TransportError::Api { status: 404, body } if body.code == "PLUGIN_NOT_FOUND" || body.code.is_empty() || body.code == "NOT_FOUND")
        || matches!(err, TransportError::Api { status: 404, .. })
}

fn resolve_excerpt_fallback(raw_text: &str, source_lang: Option<&str>) -> (String, String) {
    let trimmed = raw_text.trim();
    match source_lang {
        Some(l)
            if !matches!(
                l.trim().to_ascii_lowercase().as_str(),
                "" | "text" | "plain" | "markdown" | "md"
            ) =>
        {
            (l.to_string(), trimmed.to_string())
        }
        _ => match crate::reader_capture::parse_quick_capture_input(trimmed) {
            Some(p) => (p.lang, p.body),
            None => ("markdown".to_string(), trimmed.to_string()),
        },
    }
}

fn map_quick_excerpt_plugin_ok(
    raw: serde_json::Value,
    loc: Locale,
    fallback_default_buffer: &str,
    from_background: bool,
) -> (Option<BlockDto>, HudTone, String) {
    let s = t(loc);
    let applied_dto = raw
        .get("block")
        .filter(|v| !v.is_null())
        .and_then(|v| serde_json::from_value::<BlockDto>(v.clone()).ok());
    let result_val = raw.get("result").cloned().unwrap_or(raw);
    match serde_json::from_value::<PluginResult>(result_val) {
        Ok(PluginResult::InsertBlock { buffer, lang, .. }) => {
            let buf_label = applied_dto
                .as_ref()
                .and_then(|d| d.buffer_name.clone())
                .or(buffer)
                .filter(|b| !b.trim().is_empty())
                .unwrap_or_else(|| fallback_default_buffer.to_string());
            let lang_label = applied_dto
                .as_ref()
                .map(|d| d.lang.clone())
                .unwrap_or(lang);
            let msg = format_saved_excerpt_msg(loc, &buf_label, Some(&lang_label));
            (applied_dto, HudTone::Success, msg)
        }
        Ok(PluginResult::Toast { level, message }) => {
            let tone = match level {
                ToastLevel::Success => HudTone::Success,
                ToastLevel::Error => HudTone::Error,
                ToastLevel::Info | ToastLevel::Warning => HudTone::Warning,
            };
            let localized_msg = if message.trim() == "No non-empty text selected to add." {
                if from_background {
                    s.excerpt_no_selection_hud.to_string()
                } else {
                    s.excerpt_empty_toast.to_string()
                }
            } else {
                message
            };
            (applied_dto, tone, localized_msg)
        }
        Ok(_) => (
            applied_dto,
            HudTone::Success,
            format_saved_excerpt_msg(loc, fallback_default_buffer, None),
        ),
        Err(parse_err) => (
            applied_dto,
            HudTone::Error,
            format_placeholders(s.excerpt_failed_toast, &[("reason", &parse_err.to_string())]),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn execute_quick_excerpt(
    client: &LocalDaemonClient,
    tx: &std::sync::mpsc::Sender<BgEvent>,
    loc: Locale,
    raw_text: String,
    source_lang: Option<String>,
    source_buffer_name: Option<String>,
    fallback_default_buffer: String,
    from_background: bool,
) {
    let mut args = std::collections::BTreeMap::new();
    args.insert(
        "_fallback_default_buffer".to_string(),
        serde_json::Value::String(fallback_default_buffer.clone()),
    );
    args.insert(
        "_selection".to_string(),
        serde_json::Value::String(raw_text.clone()),
    );
    if let Some(src_buf) = source_buffer_name {
        args.insert(
            "_source_buffer".to_string(),
            serde_json::Value::String(src_buf),
        );
    }

    let req = InvokeTier1PluginRequest {
        slot: Some(PluginSlot::Command),
        action: Some("add-to-default-buffer".to_string()),
        block_id: None,
        expected_heads: Vec::new(),
        args,
        content: Some(raw_text.clone()),
        lang: Some(source_lang.clone().unwrap_or_else(|| "markdown".to_string())),
    };

    match client.invoke_tier1_plugin("quick-excerpt", &req).await {
        Ok(raw) => {
            let (applied_dto, tone, message) =
                map_quick_excerpt_plugin_ok(raw, loc, &fallback_default_buffer, from_background);
            if let Some(dto) = applied_dto {
                let _ = tx.send(BgEvent::BlockCreatedInBuffer {
                    dto,
                    switch_and_focus: false,
                });
            }
            let _ = tx.send(BgEvent::QuickExcerptFinished {
                tone,
                message,
                from_background,
            });
        }
        Err(ref err) if is_plugin_missing_err(err) => {
            let (resolved_lang, resolved_body) =
                resolve_excerpt_fallback(&raw_text, source_lang.as_deref());
            let safe_buf =
                crate::prefs::DesktopPrefs::sanitize_default_buffer_name(&fallback_default_buffer);
            let create_req = CreateBlockRequest::tier1(
                safe_buf.clone(),
                resolved_lang.clone(),
                resolved_body.clone(),
            );
            let create_res = match client.create_block(&create_req).await {
                Ok(dto) => Ok(dto),
                Err(TransportError::Api { status: 404, .. }) => {
                    match client.create_buffer(&safe_buf).await {
                        Ok(new_buf) => {
                            let retry_req = CreateBlockRequest::tier1(
                                new_buf.id.clone(),
                                resolved_lang.clone(),
                                resolved_body,
                            );
                            let _ = tx.send(BgEvent::BufferCreatedQuiet { buffer: new_buf });
                            client.create_block(&retry_req).await
                        }
                        Err(e) => Err(e),
                    }
                }
                Err(other) => Err(other),
            };
            match create_res {
                Ok(dto) => {
                    let buf_label = dto
                        .buffer_name
                        .clone()
                        .filter(|b| !b.trim().is_empty())
                        .unwrap_or(safe_buf);
                    let _ = tx.send(BgEvent::BlockCreatedInBuffer {
                        dto,
                        switch_and_focus: false,
                    });
                    let _ = tx.send(BgEvent::QuickExcerptFinished {
                        tone: HudTone::Success,
                        message: format_saved_excerpt_msg(loc, &buf_label, Some(&resolved_lang)),
                        from_background,
                    });
                }
                Err(fallback_err) => {
                    if fallback_err.is_upgrade_required() {
                        let _ = tx.send(BgEvent::UpgradeRequired {
                            min_version: extract_upgrade_min(&fallback_err),
                        });
                    }
                    let _ = tx.send(BgEvent::QuickExcerptFinished {
                        tone: HudTone::Error,
                        message: format_excerpt_transport_err(loc, &fallback_err),
                        from_background,
                    });
                }
            }
        }
        Err(err) => {
            if err.is_upgrade_required() {
                let _ = tx.send(BgEvent::UpgradeRequired {
                    min_version: extract_upgrade_min(&err),
                });
            }
            let _ = tx.send(BgEvent::QuickExcerptFinished {
                tone: HudTone::Error,
                message: format_excerpt_transport_err(loc, &err),
                from_background,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ApiErrorBody;

    #[test]
    fn quick_excerpt_maps_insert_toast_parse_and_transport_errors() {
        let insert_raw = serde_json::json!({
            "result": {
                "kind": "insert_block",
                "buffer": "inbox",
                "lang": "rust",
                "content": "fn ok() {}"
            },
            "block": {
                "id": "blk-1",
                "buffer_id": "buf-inbox",
                "buffer_name": "notes",
                "position": "a0",
                "lang": "rust",
                "is_locked": false,
                "head_op_ids": ["op-1"],
                "updated_at_ms": 1
            }
        });
        let (dto, tone, msg) = map_quick_excerpt_plugin_ok(insert_raw, Locale::ZhCn, "inbox", true);
        assert!(dto.is_some());
        assert_eq!(tone, HudTone::Success);
        assert!(msg.contains("notes") && msg.contains("rust"), "got: {msg}");

        let empty_toast = serde_json::json!({
            "result": {
                "kind": "toast",
                "level": "info",
                "message": "No non-empty text selected to add."
            }
        });
        let (_, tone_bg, msg_bg) =
            map_quick_excerpt_plugin_ok(empty_toast.clone(), Locale::ZhCn, "inbox", true);
        assert_eq!(tone_bg, HudTone::Warning);
        assert_eq!(msg_bg, t(Locale::ZhCn).excerpt_no_selection_hud);
        let (_, tone_fg, msg_fg) =
            map_quick_excerpt_plugin_ok(empty_toast, Locale::ZhCn, "inbox", false);
        assert_eq!(tone_fg, HudTone::Warning);
        assert_eq!(msg_fg, t(Locale::ZhCn).excerpt_empty_toast);

        let bad_payload = serde_json::json!({ "result": { "kind": "unknown_variant" } });
        let (_, tone_bad, msg_bad) =
            map_quick_excerpt_plugin_ok(bad_payload, Locale::ZhCn, "inbox", true);
        assert_eq!(tone_bad, HudTone::Error);
        assert!(msg_bad.contains("一键摘录失败"), "got: {msg_bad}");

        let missing_err = TransportError::Api {
            status: 404,
            body: ApiErrorBody {
                code: "PLUGIN_NOT_FOUND".to_string(),
                message: "plugin not found".to_string(),
                hint: None,
                retryable: Some(false),
                details: None,
            },
        };
        assert!(is_plugin_missing_err(&missing_err));

        let err_500 = TransportError::Api {
            status: 500,
            body: ApiErrorBody {
                code: "PLUGIN_EXECUTION_FAILED".to_string(),
                message: "python crashed".to_string(),
                hint: None,
                retryable: Some(false),
                details: None,
            },
        };
        assert!(!is_plugin_missing_err(&err_500));
        let formatted_500 = format_excerpt_transport_err(Locale::ZhCn, &err_500);
        assert!(formatted_500.contains("python crashed"), "got: {formatted_500}");

        let offline = TransportError::DaemonUnavailable("socket missing".to_string());
        let formatted_offline = format_excerpt_transport_err(Locale::ZhCn, &offline);
        assert!(
            formatted_offline.contains(t(Locale::ZhCn).excerpt_service_offline_reason),
            "got: {formatted_offline}"
        );
    }

    #[tokio::test]
    async fn quick_excerpt_unconnected_client_emits_error_event() {
        let dir = std::env::temp_dir().join(format!(
            "mynote-qe-unconnected-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let client = LocalDaemonClient::new(&dir).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        execute_quick_excerpt(
            &client,
            &tx,
            Locale::ZhCn,
            "snippet".to_string(),
            None,
            None,
            "inbox".to_string(),
            true,
        )
        .await;
        let evt = rx.try_recv().expect("must emit QuickExcerptFinished");
        match evt {
            BgEvent::QuickExcerptFinished {
                tone,
                message,
                from_background,
            } => {
                assert_eq!(tone, HudTone::Error);
                assert!(from_background);
                assert!(
                    message.contains("一键摘录失败"),
                    "expected localized failure message, got: {message}"
                );
            }
            _ => panic!("unexpected BgEvent variant"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
