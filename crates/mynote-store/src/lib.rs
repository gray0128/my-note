mod backup_exclusion;
pub mod clip_store;
pub mod credentials;
pub mod heynote;
pub mod plugin_options;
pub mod schema;
pub mod store;

pub use clip_store::{
    ClipCache, ClipItemRow, ClipListPage, ClipListQuery, ClipPruneFilter, ClipPruneResult, GeneratedClipKey,
    LocalClipStats, StoredClipKeyMaterial, UnwrappedClipKey, CLIP_CACHE_MAX_BYTES, CLIP_CACHE_MAX_FILES,
    CLIP_LOCAL_DEFAULT_PAGE_LIMIT, CLIP_LOCAL_MAX_ITEMS, CLIP_LOCAL_MAX_PAGE_LIMIT,
};
pub use credentials::{
    delete_clip_write_secret, delete_plugin_secret, load_clip_write_secret, load_plugin_secret,
    save_clip_write_secret, save_plugin_secret, ClipWriteSecret, DeviceCredentials,
};
pub use plugin_options::{
    apply_plugin_options_update, configured_plugin_secrets, inspect_plugin_options,
    load_persisted_plugin_options, merge_tier1_invocation_args, parse_cli_option_set_arg,
    plugin_options_path, purge_plugin_options, validate_non_secret_option_value, zeroize_json_map,
    zeroize_json_value, PluginOptionsViewDto, ZeroizingArgsMap, PLUGIN_OPTIONS_FILE_NAME,
    PLUGIN_OPTIONS_SCHEMA_VERSION,
};
pub use store::{
    normalize_share_profile_id, share_driver_secret_key, share_manage_token_key, share_master_key_secret_key,
    BlockDetailDto, BlockHistoryContentDto, BlockShareRecord, HistoryEntryDto, LocalStore,
    NewBlockShareInput, ReadOnlyVersionHints, ResolvedRevertTarget, RestoreSummaryDto, RevertPreviewDto,
    ShareConfigSyncApplyOutcome, ShareDriverProfileRecord, ShareListFilter, ShareStateSyncApplyOutcome,
    SpaceRecoveryInitInput,
    Tier2OpInput, TrashActionKeys, UpdateBlockShareSyncInput, VaultHeaderDto, WriteReceipt,
    SHARE_SECRET_PLUGIN_ID,
};
