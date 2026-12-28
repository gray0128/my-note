//! Command and event enums exchanged between `DaemonWorkbenchView` and `BgBridge`.

use std::path::PathBuf;
use std::sync::Arc;

use mynote_core::plugin::{PluginResult, PluginSlot};
use zeroize::Zeroizing;

use crate::platform_shell::HudTone;
use crate::protocol::{
    BlockDto, BlockHistoryContentDto, BlockSearchHitDto, BlockedTier2OpDto, BootstrapResponse, BufferDto,
    ClipDeleteScope, ClipListResponse, ClipPruneRequest, ClipPruneResponse, ClipWatchConfigDto,
    CloudClipQuotaDto, CreateBlockRequest, DeviceActionCommitRequest, DeviceActionPrepareRequest,
    DeviceActionPrepareResponse, DevicesListResponse, HistoryEntryDto, LocalWsFrame, LockBlockRequest,
    PatchBlockRequest, PatchBufferRequest, PatchClipWatchRequest, PiclistConfigViewDto,
    PiclistUploadResponse, PluginDiscoveryReportDto, PutPluginOptionsRequest, PutVaultHeaderRequest,
    RekeyBlockedOpRequest, ResolveBlockRequest, RevertBlockRequest, SpaceClaimRequest, SpaceCreateRequest,
    SpaceRecoverRequest, SyncNowResponse, TrashActionCommitRequest, TrashActionPrepareRequest,
    TrashActionPrepareResponse, TrashItemDto, UnlockBlockRequest, UpgradeJobStatusDto,
    UpgradePrepareResponse, UpgradeStatusResponse, VaultHeaderDto,
};
use crate::sync_engine::{ConnectionGen, SaveDispatch};
use crate::tier2_plugin_host::Tier2PluginOutcome;
use crate::vault_biometric::{BiometricAuthError, BiometricAvailability, BiometricPassKeyRecord};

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
    CreateBlockWithContent {
        buffer_id: String,
        lang: String,
        content: String,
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
        target_buffer_id: Option<String>,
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
        req_seq: u64,
        vault_gen: u64,
        block_id: String,
        plugin_id: String,
        slot: PluginSlot,
        action: String,
        content: Zeroizing<String>,
        lang: String,
    },
    InvokeTier1Plugin {
        req_seq: u64,
        plugin_id: String,
        block_id: Option<String>,
        slot: PluginSlot,
        action: String,
        content: Option<String>,
        lang: Option<String>,
        expected_heads: Vec<String>,
    },
    InvokeTier1PluginWithArgs {
        req_seq: u64,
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
    ClipSaveAs {
        clip_id: String,
        dest: std::path::PathBuf,
        is_image: bool,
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
    LoadUpgradeStatus,
    UpgradePrepare {
        target_version: Option<String>,
    },
    UpgradeCommit {
        confirm_nonce: String,
    },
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
    LoadShares,
    RefreshShares,
    CreateShareSealed {
        request: Box<crate::protocol::CreateShareClientRequest>,
        fragment_key_b64u: Option<Zeroizing<String>>,
        is_tier2: bool,
    },
    FetchShareSyncContext {
        share_id: String,
        password: Option<Zeroizing<String>>,
    },
    SyncShareSealed {
        share_id: String,
        request: Box<crate::protocol::SyncShareClientRequest>,
    },
    SyncShareDaemon {
        share_id: String,
        password: Option<Zeroizing<String>>,
    },
    CopyActiveShareUrl {
        share_id: String,
    },
    RevokeShare {
        share_id: String,
    },
    DestroyAllShares,
    DeleteShareRecord {
        share_id: String,
        force_abandon: bool,
    },
    SweepShares,
    SaveShareTarget {
        profile_id: String,
        request: crate::protocol::UpsertShareTargetRequest,
    },
    DeleteShareTarget {
        profile_id: String,
    },
    TestShareTarget {
        profile_id: String,
    },
    ExportShareTargetCode {
        profile_id: String,
    },
    ImportShareTargetCode {
        setup_code: Zeroizing<String>,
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
    BlockMoved {
        dto: BlockDto,
        target_buffer_id: Option<String>,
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
        req_seq: u64,
        outcome: Tier2PluginOutcome,
    },
    Tier2PluginErr {
        req_seq: u64,
        vault_gen: u64,
        block_id: String,
        plugin_id: String,
        slot: PluginSlot,
        action: String,
        message: String,
        needs_config: bool,
    },
    Tier1PluginDone {
        req_seq: u64,
        block_id: Option<String>,
        plugin_id: String,
        result: PluginResult,
        server_applied: bool,
    },
    Tier1PluginErr {
        req_seq: u64,
        block_id: Option<String>,
        plugin_id: String,
        slot: PluginSlot,
        action: String,
        message: String,
        needs_config: bool,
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
    ClipSaved {
        path: String,
    },
    ClipSaveErr {
        message: String,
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
    UpgradeStatusOk {
        status: UpgradeStatusResponse,
    },
    UpgradePrepared {
        resp: UpgradePrepareResponse,
    },
    UpgradeCommitted {
        job: UpgradeJobStatusDto,
    },
    UpgradeFailed {
        message: String,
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
    PluginOptionsSaveErr {
        plugin_id: String,
        message: String,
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
    SharesLoaded {
        snapshot: crate::protocol::SharesSnapshotDto,
        sync_enabled: bool,
    },
    ShareCreated {
        receipt: crate::protocol::ShareCreateReceiptDto,
        fragment_key_b64u: Option<Zeroizing<String>>,
        is_tier2: bool,
    },
    ShareSyncContextLoaded {
        context: crate::protocol::ShareSyncContextDto,
        password: Option<Zeroizing<String>>,
    },
    ShareActiveUrlReady {
        full_url: Zeroizing<String>,
    },
    ShareSetupCodeReady {
        code: Zeroizing<String>,
    },
    ShareStatusMsg {
        message: String,
    },
    ShareActionErr {
        message: String,
    },
    StatusNotice(String),
}
