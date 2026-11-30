/** DTOs mirroring `docs/interface-contracts.md` §3.2 & §3.3. */

export type SyncStateLabel =
  | "synced"
  | "syncing"
  | "pending_offline"
  | "unconfigured"
  | "conflict_present"
  | "device_revoked"
  | "upgrade_required";

export interface BufferDto {
  id: string;
  name: string;
  position: string;
  updated_at_ms: number;
  block_count?: number;
}

export interface BlockVersionDto {
  op_id: string;
  hlc: string;
  device_id: string;
  actor: string;
  is_display: boolean;
  is_locked: boolean;
  key_id: string | null;
  content: string | null;
  mnb1_b64?: string | null;
  mnw1_b64?: string | null;
}

export interface BlockHistoryEntryDto {
  op_id: string;
  op_type: string;
  hlc: string;
  device_id: string;
  actor: string;
  content_available: boolean;
  has_content: boolean;
  is_locked: boolean;
  shredded: boolean;
  key_id: string | null;
  created_at_ms: number;
}

export interface BlockHistoryContentDto {
  block_id: string;
  op_id: string;
  op_type: string;
  hlc: string;
  device_id: string;
  actor: string;
  created_at_ms: number;
  is_locked: boolean;
  key_id: string;
  lang: string | null;
  content: string | null;
  mnb1_b64: string | null;
  mnw1_b64: string | null;
}

export interface BlockDto {
  id: string;
  buffer_id: string;
  buffer_name?: string;
  position: string;
  lang: string;
  is_locked: boolean;
  has_unlocked_concurrent_version: boolean;
  public_hint: string | null;
  head_op_ids: string[];
  display_op_id: string | null;
  has_conflict: boolean;
  content: string | null;
  versions: BlockVersionDto[];
  updated_at_ms: number;
}

export interface TrashItemDto {
  id: string;
  buffer_id: string;
  buffer_name: string;
  is_locked: boolean;
  preview: string | null;
  deleted_at_ms: number;
  deleted_by_device: string;
  actor: string;
  shred_not_before_ms: number | null;
  shred_state: string;
}

export interface SyncStatusDto {
  sync_state: SyncStateLabel;
  epoch: string | null;
  last_seq: number;
  pending_ops: number;
  blocked_ops: number;
  clock_skew_ms: number;
  key_self_check: {
    ok: boolean;
    last_run_ms: number;
    blocks_missing_key: number;
  };
  trash: {
    count: number;
    pending_confirm_count: number;
    next_shred_ms: number | null;
  };
  recovery_drill_due: boolean;
  last_recovery_drill_ms: number | null;
  last_local_backup_ms: number | null;
  latest_client_version?: string | null;
  min_client_version?: string | null;
  update_available?: boolean;
  upgrade_required?: boolean;
  platform?: string;
}

export interface VaultHeaderDto {
  gen: number;
  blob_b64: string;
  updated_at_ms: number;
}

export interface BlockedTier2OpDto {
  op_id: string;
  block_id: string;
  buffer_id: string;
  lang: string;
  public_hint: string | null;
  old_key_id: string;
  reason: string;
  mnb1_b64: string;
  mnw1_b64: string | null;
  head_op_ids: string[];
}

export interface TrashActionPrepareResponse {
  confirm_nonce: string;
  expires_in_ms: number;
  summary: {
    action: "expedite" | "confirm_pending" | "purge_history";
    block_count: number;
    key_count: number;
    grace_ms: number;
    earliest_not_before_ms: number | null;
  };
}

export interface BootstrapResponse {
  buffers: BufferDto[];
  initial_buffer_id: string | null;
  blocks: BlockDto[];
  sync_status: SyncStatusDto;
  vault_header: VaultHeaderDto | null;
  recovery_pk_b64?: string | null;
  blocked_tier2_ops?: BlockedTier2OpDto[];
  trash_count: number;
  clip_count?: number;
  daemon_version?: string;
  device_id: string;
  last_hlc: string | null;
  space_id?: string;
  space_locator?: string | null;
  unclaimed_fresh?: boolean;
  sync_url?: string | null;
  device_revoked_at_ms?: number | null;
  latest_client_version?: string | null;
  min_client_version?: string | null;
  update_available?: boolean;
  upgrade_required?: boolean;
  platform?: string;
}

export interface ApiErrorBody {
  code: string;
  message: string;
  hint?: string;
  retryable?: boolean;
  details?: Record<string, unknown>;
}

export type ClipKind = "text" | "image";
export type ClipScope = "local" | "cloud" | "all";
export type ClipSourceMode = "explicit" | "auto";
export type ClipAutoApplyMirrorMode = "inbox-only" | "auto-apply";
export type AllowedClipImageMime = "image/png" | "image/jpeg" | "image/webp" | "image/gif";

export interface CloudClipQuotaDto {
  used_bytes: number;
  limit_bytes: number;
  item_count: number;
  item_limit: number;
}

export interface ClipItemDto {
  clip_id: string;
  clip_kid: string;
  device_id: string;
  kind: ClipKind;
  mime: string;
  source_mode: ClipSourceMode;
  created_at_ms: number;
  expires_at_ms: number;
  text_preview: string | null;
  has_blob: boolean;
  blob_bytes: number | null;
  blob_sha256: string | null;
  width: number | null;
  height: number | null;
  thumb_mime: string | null;
  thumb_data_url: string | null;
  cached_locally: boolean;
}

export interface ClipListResponse {
  items: ClipItemDto[];
  has_more?: boolean;
  total_count?: number;
  local_blob_bytes?: number;
  local_blob_files?: number;
  uncached_blob_items?: number;
  cloud_quota?: CloudClipQuotaDto | null;
  has_undo: boolean;
  watch_enabled: boolean;
  watch_paused: boolean;
  auto_apply_mirror: ClipAutoApplyMirrorMode;
}

export interface ClipPruneInput {
  scope: ClipScope;
  before_days?: number;
  before_ms?: number;
  keep_latest?: number;
  kind?: ClipKind;
  dry_run?: boolean;
}

export interface ClipPruneResponse {
  dry_run: boolean;
  scope: ClipScope;
  matched_count: number;
  deleted_count: number;
  freed_bytes: number;
  cloud_quota?: CloudClipQuotaDto | null;
}

export interface ClipPushTextInput {
  kind: "text";
  text: string;
  ephemeral?: boolean;
}

export interface ClipPushImageInput {
  kind: "image";
  mime: AllowedClipImageMime;
  data_b64: string;
  width?: number;
  height?: number;
  thumb_mime?: AllowedClipImageMime;
  thumb_b64?: string;
}

export interface ClipPushResponse {
  clip_id: string;
  ephemeral: boolean;
  delivered_to?: number;
  item: ClipItemDto | null;
}

export interface ClipDeleteResponse {
  deleted_count: number;
  scope?: ClipScope;
  local_deleted?: number;
  cloud_deleted?: number;
  freed_bytes?: number;
  cloud_quota?: CloudClipQuotaDto | null;
}

export interface ClipApplyResponse {
  applied: boolean;
  clip_id: string;
  has_undo: boolean;
}

export interface ClipPromoteResponse {
  block: BlockDto;
}

export interface ClipUndoResponse {
  restored: boolean;
}

export interface ClipWatchResponse {
  watch_enabled: boolean;
  watch_paused: boolean;
  auto_apply_mirror: ClipAutoApplyMirrorMode;
}

export interface AlertFrame {
  type: "alert";
  code:
    | "KEY_MISSING"
    | "SHRED_PENDING_CONFIRM"
    | "NEEDS_VAULT_REKEY"
    | "CLOCK_SKEW"
    | "RECOVERY_DRILL_DUE"
    | "AUTH_REQUIRED"
    | "DEVICE_REVOKED"
    | "CLIENT_UPGRADE_REQUIRED"
    | "CLIP_SECRET_BLOCKED"
    | "DAEMON_UPDATED";
  details: Record<string, unknown>;
}

export type LocalWsFrame =
  | { type: "blocks_changed"; upserted: BlockDto[]; deleted_ids: string[] }
  | { type: "buffers_changed"; upserted: BufferDto[]; deleted_ids: string[] }
  | { type: "trash_changed"; count: number; pending_confirm_count: number; next_shred_ms: number | null }
  | {
      type: "sync_status";
      state: SyncStateLabel;
      last_seq: number;
      pending_ops?: number;
      latest_client_version?: string | null;
      min_client_version?: string | null;
      update_available?: boolean;
      upgrade_required?: boolean;
    }
  | { type: "vault_header_changed"; vault_header: VaultHeaderDto }
  | {
      type: "clip_changed";
      upserted: ClipItemDto[];
      deleted_ids: string[];
      cleared: boolean;
      watch_enabled?: boolean;
      watch_paused: boolean;
      auto_apply_mirror?: ClipAutoApplyMirrorMode;
      cloud_quota?: CloudClipQuotaDto | null;
    }
  | AlertFrame;

// ---------- M5 Plugin Domain Contracts (`docs/data-structures.md` §2.3 & `interface-contracts.md` §3.2) ----------

export type PluginSlot = "transform" | "command" | "inspector" | "reactor";
export type PluginRuntimeKind = "wasm" | "exec";
export type ToastLevel = "info" | "success" | "warning" | "error";
export type PluginOptionKind = "string" | "number" | "boolean" | "secret";

export interface GutterAnnotation {
  readonly line: number;
  readonly text: string;
  readonly copy?: string;
}

export interface KvEntry {
  readonly key: string;
  readonly value: string;
}

export type DeclarativeView =
  | { readonly kind: "markdown"; readonly markdown: string }
  | { readonly kind: "mermaid"; readonly source: string }
  | {
      readonly kind: "diff";
      readonly before: string;
      readonly after: string;
      readonly before_label?: string;
      readonly after_label?: string;
    }
  | {
      readonly kind: "table";
      readonly columns: readonly string[];
      readonly rows: readonly (readonly string[])[];
    }
  | { readonly kind: "kv"; readonly items: readonly KvEntry[] }
  | { readonly kind: "code"; readonly lang: string; readonly code: string };

export type PluginResult =
  | { readonly kind: "noop" }
  | { readonly kind: "toast"; readonly level: ToastLevel; readonly message: string }
  | { readonly kind: "replace_content"; readonly content: string; readonly lang?: string }
  | {
      readonly kind: "insert_block";
      readonly buffer?: string;
      readonly after_block_id?: string;
      readonly lang: string;
      readonly content: string;
    }
  | { readonly kind: "gutter"; readonly annotations: readonly GutterAnnotation[] }
  | { readonly kind: "view"; readonly title: string; readonly view: DeclarativeView };

export interface PluginOptionDef {
  readonly key: string;
  readonly kind: PluginOptionKind;
  readonly label?: string;
  readonly description?: string;
  readonly default?: unknown;
  readonly required?: boolean;
}

export interface TransformContribution {
  readonly id: string;
  readonly title: string;
  readonly languages?: readonly string[];
}

export interface CommandContribution {
  readonly id: string;
  readonly title: string;
  readonly languages?: readonly string[];
}

export interface InspectorContribution {
  readonly id: string;
  readonly title: string;
  readonly languages?: readonly string[];
  readonly mode?: "gutter" | "view";
}

export interface ReactorContribution {
  readonly id: string;
  readonly events: readonly string[];
  readonly debounce_ms?: number;
}

export interface PluginContributes {
  readonly transforms?: readonly TransformContribution[];
  readonly commands?: readonly CommandContribution[];
  readonly inspectors?: readonly InspectorContribution[];
  readonly reactors?: readonly ReactorContribution[];
}

export interface PluginDiagnostic {
  readonly plugin_id?: string;
  readonly manifest_path: string;
  readonly code: string;
  readonly message: string;
}

export interface PluginSummaryDto {
  readonly id: string;
  readonly name: string;
  readonly version: string;
  readonly description?: string;
  readonly runtime: PluginRuntimeKind;
  readonly tier2_capable: boolean;
  readonly slots: readonly PluginSlot[];
  readonly contributes: PluginContributes;
  readonly options: readonly PluginOptionDef[];
  readonly configured_secrets?: readonly string[];
  readonly scopes?: readonly string[];
  readonly plugin_dir?: string;
  readonly wasm_size_bytes?: number;
  readonly memory_limit_bytes?: number;
  readonly status: string;
}

export interface ReactorPluginStatsDto {
  readonly invocations: number;
  readonly rate_limited: number;
  readonly last_error_code?: string | null;
  readonly last_error_message?: string | null;
}

export interface PluginDiscoveryReport {
  readonly plugins_dir: string | null;
  readonly plugins: readonly PluginSummaryDto[];
  readonly errors: readonly PluginDiagnostic[];
  readonly reactor_stats?: Readonly<Record<string, ReactorPluginStatsDto>>;
}

export interface PluginOptionsViewDto {
  readonly plugin_id: string;
  readonly schema: readonly PluginOptionDef[];
  readonly values: Readonly<Record<string, unknown>>;
  readonly effective_values: Readonly<Record<string, unknown>>;
  readonly configured_secrets: readonly string[];
}

export interface PluginOptionsUpdateInput {
  readonly values?: Readonly<Record<string, string | number | boolean>>;
  readonly secrets?: Readonly<Record<string, string>>;
  readonly unset?: readonly string[];
}

export interface PluginUninstallReport {
  readonly plugin_id: string;
  readonly removed_dir: string;
  readonly purged_config: boolean;
}

export interface PluginInvokeInput {
  readonly slot?: PluginSlot;
  readonly action_or_command_id?: string;
  readonly block_id?: string;
  readonly expected_heads?: readonly string[];
  readonly args?: Readonly<Record<string, unknown>>;
  readonly content?: string;
  readonly lang?: string;
}

export interface PluginInvokeResponse {
  readonly plugin_id: string;
  readonly slot: PluginSlot;
  readonly action: string;
  readonly actor: string;
  readonly result: PluginResult;
  readonly receipt: Record<string, unknown> | null;
  readonly block?: BlockDto;
}

// ---------- M6 Device Lifecycle & Space Quota Contracts (`docs/interface-contracts.md` §3.2 & §4.2) ----------

export type DeviceScopeValue = "read-write" | "read+clip" | "read" | "clip-write";
export type DeviceStatusValue = "pending_claim" | "active" | "revoked";
export type DeviceRevokeReason = "retire" | "lost_or_stolen";
export type RecommendedFollowup = "keyring_rotate" | "clip_rotate" | "both" | "none";

export interface DeviceInfoDto {
  readonly device_id: string;
  readonly device_name: string;
  readonly scope: DeviceScopeValue | string;
  readonly status: DeviceStatusValue;
  readonly online: boolean;
  readonly is_current: boolean;
  readonly pending_ticket_expires_at_ms: number | null;
  readonly last_pulled_seq: number;
  readonly last_seen_at_ms: number | null;
  readonly created_at_ms: number;
  readonly claimed_at_ms: number | null;
  readonly revoked_at_ms: number | null;
}

export interface SpaceQuotaDto {
  readonly active_devices: number;
  readonly max_devices: number | null;
  readonly ops_bytes_used: number;
  readonly ops_bytes_limit: number | null;
  readonly clip_bytes_used: number;
  readonly clip_bytes_limit: number | null;
}

export interface LocalDevicesListResponse {
  readonly current_device_id: string;
  readonly space_id: string;
  readonly space_locator: string | null;
  readonly has_owner_pk?: boolean;
  readonly sync_url: string | null;
  readonly sync_state: SyncStateLabel | string;
  readonly unclaimed_fresh: boolean;
  readonly devices: readonly DeviceInfoDto[];
  readonly space_quota: SpaceQuotaDto | null;
  readonly platform?: string;
  readonly latest_client_version?: string | null;
  readonly min_client_version?: string | null;
  readonly update_available?: boolean;
  readonly upgrade_required?: boolean;
}

export type DeviceActionPrepareInput =
  | { readonly action: "add"; readonly device_name: string; readonly scope: DeviceScopeValue }
  | { readonly action: "refresh"; readonly device_id: string; readonly scope?: DeviceScopeValue | string }
  | {
      readonly action: "revoke";
      readonly device_id: string;
      readonly scope?: DeviceScopeValue | string;
      readonly reason: DeviceRevokeReason;
      readonly confirm_self?: boolean;
    }
  | { readonly action: "cancel_ticket"; readonly device_id: string }
  | { readonly action: "rename"; readonly device_id: string; readonly device_name: string }
  | { readonly action: "space_create"; readonly device_name?: string }
  | { readonly action: "space_claim" }
  | { readonly action: "space_recover"; readonly device_name?: string; readonly confirm_self?: boolean };

export interface LocalSpaceCreateResponse {
  readonly space_id: string;
  readonly space_locator: string;
  readonly device_id: string;
  readonly scope: string;
  readonly epoch: string;
  readonly sync_url: string;
  readonly space_quota: SpaceQuotaDto | null;
  readonly recovery_words?: string | null;
}

export interface LocalSpaceClaimResponse {
  readonly device_id: string;
  readonly scope: string;
  readonly space_id: string;
  readonly space_locator: string | null;
  readonly sync_url: string;
  readonly smk_generations: number;
  readonly backup_file: string | null;
}

export interface LocalSpaceRecoverResponse {
  readonly space_id: string;
  readonly space_locator: string;
  readonly device_id: string;
  readonly scope: string;
  readonly epoch: string;
  readonly sync_url: string;
  readonly unsealed_generations: number;
  readonly backup_file: string | null;
}

export interface DeviceActionPrepareResponse {
  readonly confirm_nonce: string;
  readonly expires_in_ms: number;
  readonly expires_at_ms: number;
  readonly summary: Record<string, unknown>;
}

export type DeviceActionCommitResponse =
  | {
      readonly action: "add" | "refresh";
      readonly device_id: string;
      readonly scope: string;
      readonly expires_at_ms: number;
      readonly pairing_code: string;
      readonly qr_svg: string;
    }
  | {
      readonly action: "revoke" | "cancel_ticket";
      readonly device_id: string;
      readonly cancelled_pending_claim: boolean;
      readonly revoked_at_ms: number | null;
      readonly recommended_followup: RecommendedFollowup;
    }
  | {
      readonly action: "rename";
      readonly device_id: string;
      readonly device_name: string;
    };



