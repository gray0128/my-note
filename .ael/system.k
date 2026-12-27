import ael
import ael.ref
import ael.impl

# ==============================================================================
# 1. Components & Dependency Topology (14 Components, Zero Cycles)
# ==============================================================================

ael.Component("core") {
    runtime = "in_process_rust_sans_io"
    title = "Sans-I/O cryptographic, materialization, and sync domain core"
    statement = "Pure deterministic Rust kernel implementing AEAD wire envelopes (including MNSC E2EE share-target configuration sync), Editorial Paper share showcase HTML compilation, full-DAG Path-gamma block materialization, 2P-Set key tables, mobile state snapshots, independent clipboard codecs, SemVer comparison, and dual-host plugin contracts with zero I/O or system clocks."
    implements = [
        ref.interface("aead_wire_envelopes")
        ref.interface("core_wasm_plugin_abi")
    ]
    forbids = [
        ael.Forbid(ref.component("store")) { reason = "mynote-core must compile to wasm32-unknown-unknown without SQLite or OS credential dependencies." }
        ael.Forbid(ref.component("ipc_client")) { reason = "Pure Sans-I/O kernel has zero OS socket or pipe transport dependencies." }
        ael.Forbid(ref.component("cli_daemon")) { reason = "Domain kernel never imports CLI, HTTP, IPC, or subprocess hosts." }
        ael.Forbid(ref.component("desktop_gpui")) { reason = "Domain kernel never depends on native GUI crates." }
        ael.Forbid(ref.component("wasm_bridge")) { reason = "wasm-bindgen wrappers sit above the pure Rust domain kernel." }
        ael.Forbid(ref.component("web_shared")) { reason = "Rust domain kernel has no TypeScript dependencies." }
        ael.Forbid(ref.component("mobile_pwa")) { reason = "Rust domain kernel never depends on PWA code." }
        ael.Forbid(ref.component("cloud_relay")) { reason = "Rust domain kernel never imports Cloudflare Worker modules." }
        ael.Forbid(ref.component("cloud_admin")) { reason = "Rust domain kernel never imports operator invite scripts." }
        ael.Forbid(ref.component("ios_shortcuts")) { reason = "Rust domain kernel never imports iOS JavaScript codecs." }
        ael.Forbid(ref.component("wasm_plugins")) { reason = "Host domain contracts never link guest plugin crates." }
        ael.Forbid(ref.component("exec_plugins")) { reason = "Host domain contracts never import external Python plugins." }
    ]
    preserves = [
        ref.invariant("full_dag_leaves_before_keys")
        ref.invariant("immutable_author_aad_and_compile_time_write_guard")
        ref.invariant("epoch_union_and_pull_only_watermark")
        ref.invariant("clipboard_physical_isolation")
        ref.invariant("zero_import_wasm_and_tier2_exec_ban")
        ref.invariant("sync_core_loc_budget")
        ref.invariant("share_origin_isolation_and_blob_destruction")
        ref.invariant("ux_design_system_and_accessibility_parity")
    ]
}
impl.Bind(ref.component("core")) {
    owns = [impl.glob("crates/mynote-core/**")]
    code = [
        impl.symbol("materialize_block")
        impl.symbol("step")
        impl.symbol("KeyTableState")
        impl.symbol("MobileReadState")
        impl.symbol("PluginManifestV1")
        impl.symbol("VaultSession")
    ]
}

ael.Component("ipc_client") {
    runtime = "in_process_rust_ipc_client"
    title = "Minimal storage-free LocalIpc client (Ping & OpenTicket)"
    statement = "Minimal cross-platform LocalIpc client shared by mynote-cli and mynote-desktop providing deterministic 0600 UDS / Windows Named Pipe resolution, strict SEC-05 ticket URL validation, and Ping / OpenTicket calls without storage or server dependencies."
    uses = [
        ael.Use(ref.component("core")) { purpose = "Share core error and domain invariants without pulling storage or runtime servers." }
    ]
    forbids = [
        ael.Forbid(ref.component("store")) { reason = "Minimal IPC client must never link SQLite, LocalStore, or OS credential stores." }
        ael.Forbid(ref.component("cli_daemon")) { reason = "Client transport sits below the CLI and daemon server." }
        ael.Forbid(ref.component("desktop_gpui")) { reason = "Minimal IPC client carries zero GUI dependencies." }
        ael.Forbid(ref.component("wasm_bridge")) { reason = "Native IPC transport never links wasm-bindgen bindings." }
        ael.Forbid(ref.component("mobile_pwa")) { reason = "Native IPC client never depends on Mobile PWA code." }
        ael.Forbid(ref.component("cloud_relay")) { reason = "Local IPC client stays independent of Cloudflare Worker modules." }
    ]
    preserves = [
        ref.invariant("localhost_sec05_and_local_ipc_isolation")
    ]
}
impl.Bind(ref.component("ipc_client")) {
    owns = [impl.glob("crates/mynote-ipc-client/**")]
    code = [
        impl.symbol("socket_path_for")
        impl.symbol("pipe_name_for")
        impl.symbol("ValidatedTicketUrl")
        impl.symbol("ping")
        impl.symbol("open_ticket")
    ]
}

ael.Component("store") {
    runtime = "single_writer_sqlite_wal"
    title = "Desktop SQLite STRICT/WAL store and OS credential vault"
    statement = "Single-writer local SQLite persistence, FTS5 and read-only Markdown mirrors, VACUUM INTO pre-migration and pre-join backups, fail-closed local shred execution, and cross-platform OS credential store integration."
    uses = [
        ael.Use(ref.component("core")) { purpose = "Materialize blocks and buffers, validate envelopes, and apply deterministic sync mutations." }
    ]
    forbids = [
        ael.Forbid(ref.component("cli_daemon")) { reason = "Storage layer sits below CLI dispatch, localhost HTTP handlers, and IPC servers." }
        ael.Forbid(ref.component("desktop_gpui")) { reason = "Storage layer never links GUI crates and mynote-desktop must never open SQLite directly." }
        ael.Forbid(ref.component("wasm_bridge")) { reason = "Native desktop storage never links wasm-bindgen bindings." }
        ael.Forbid(ref.component("mobile_pwa")) { reason = "Desktop SQLite storage never depends on Mobile PWA code." }
        ael.Forbid(ref.component("cloud_relay")) { reason = "Local storage communicates with the relay strictly over HTTPS wire DTOs in cli_daemon." }
        ael.Forbid(ref.component("wasm_plugins")) { reason = "Storage layer never links guest WASM plugins." }
        ael.Forbid(ref.component("exec_plugins")) { reason = "Storage layer never imports Python plugin scripts." }
    ]
    preserves = [
        ref.invariant("daemon_zero_tier2_plaintext")
        ref.invariant("shred_liveness_and_forensic_scrub")
        ref.invariant("clipboard_physical_isolation")
        ref.invariant("non_destructive_revocation_and_upgrade_gate")
        ref.invariant("share_origin_isolation_and_blob_destruction")
    ]
}
impl.Bind(ref.component("store")) {
    owns = [impl.glob("crates/mynote-store/**")]
    code = [
        impl.symbol("LocalStore")
        impl.symbol("vacuum_into")
        impl.symbol("save_plugin_secret")
    ]
}

ael.Component("cli_daemon") {
    runtime = "native_single_binary"
    title = "Desktop CLI, localhost daemon, LocalIpc, stdio MCP, and Tier 1 plugin host"
    statement = "Single-binary desktop entrypoint serving single-object JSON CLI commands, optional stdio-only notebook MCP server ('mynote mcp'), the SEC-05 localhost HTTP/WS daemon, 0600 UDS and Owner-SDDL Named Pipe single-writer LocalIpc, anti-302 cloud sync client, native clipboard watchers, and Tier 1 wasmi/exec plugin hosts."
    implements = [
        ref.interface("cli_json_and_agent_contract")
        ref.interface("local_daemon_http_ws_ipc")
    ]
    consumes = [
        ref.interface("cloud_blind_relay_api")
        ref.interface("cloud_share_publish_api")
        ref.interface("core_wasm_plugin_abi")
    ]
    uses = [
        ael.Use(ref.component("core")) { purpose = "Run Sans-I/O sync steps, formatters, SemVer checks, and plugin manifest/result validators." }
        ael.Use(ref.component("ipc_client")) { purpose = "Reuse canonical UDS and Windows Named Pipe path resolution without duplication." }
        ael.Use(ref.component("store")) { purpose = "Execute serialized single-writer SQLite mutations, FTS queries, backups, and OS credential operations." }
    ]
    forbids = [
        ael.Forbid(ref.component("desktop_gpui")) { reason = "Headless CLI and resident Daemon stay permanently isolated in a separate process with zero GUI dependencies and zero VKEK exposure." }
        ael.Forbid(ref.component("wasm_bridge")) { reason = "Daemon never embeds WasmVaultSession or holds Tier 2 VKEK in native process memory." }
        ael.Forbid(ref.component("mobile_pwa")) { reason = "Desktop binary never depends on Mobile PWA sources." }
        ael.Forbid(ref.component("cloud_relay")) { reason = "Desktop client talks to Cloudflare Worker strictly over anti-302 HTTPS/WSS." }
        ael.Forbid(ref.component("cloud_share")) { reason = "Desktop client talks to cloud-share Worker strictly over anti-302 HTTPS." }
        ael.Forbid(ref.component("wasm_plugins")) { reason = "Host loads compiled zero-import .wasm bytes dynamically rather than linking plugin crates." }
        ael.Forbid(ref.component("exec_plugins")) { reason = "Host spawns isolated plugin subprocesses without importing Python plugin modules." }
    ]
    preserves = [
        ref.invariant("daemon_zero_tier2_plaintext")
        ref.invariant("localhost_sec05_and_local_ipc_isolation")
        ref.invariant("anti_302_and_non_destructive_cli_fuses")
        ref.invariant("zero_import_wasm_and_tier2_exec_ban")
        ref.invariant("non_destructive_revocation_and_upgrade_gate")
        ref.invariant("share_origin_isolation_and_blob_destruction")
    ]
}
impl.Bind(ref.component("cli_daemon")) {
    owns = [impl.glob("crates/mynote-cli/**")]
    code = [
        impl.symbol("DaemonState")
        impl.symbol("sec05_security_middleware")
        impl.symbol("RelayClient")
        impl.symbol("WasmPluginHost")
        impl.symbol("ExecPluginHost")
    ]
}

ael.Component("desktop_gpui") {
    runtime = "native_gpui_desktop_process"
    title = "Native GPUI desktop workbench with process-isolated Vault and Tier 2 wasmi sandbox"
    statement = "Dedicated native GPUI desktop binary physically isolated from the headless CLI/Daemon process, connecting strictly over LocalIpc + SEC-05 localhost HTTP/WS, sharing mynote-core VaultSession and in-memory Layer 1 formatting, enforcing rem-independent integer desktop typography (typography.rs), equal-sided 1px blockquote framing, streamlined Focus Reader with Tier 2 metadata redaction, the 4-step synchronous hide/lock atomic sequence, and Tier 2 WASM plugins on a dedicated zero-import <=16 MiB wasmi thread."
    consumes = [
        ref.interface("local_daemon_http_ws_ipc")
        ref.interface("core_wasm_plugin_abi")
    ]
    uses = [
        ael.Use(ref.component("core")) { purpose = "Reuse Sans-I/O VaultSession, Layer 1 formatting, clipboard MIME whitelist, and PluginResult contracts." }
        ael.Use(ref.component("ipc_client")) { purpose = "Perform Ping and OpenTicket handshakes without linking daemon server or storage code." }
    ]
    forbids = [
        ael.Forbid(ref.component("store")) { reason = "mynote-desktop must never open SQLite directly or share address space with LocalStore." }
        ael.Forbid(ref.component("cli_daemon")) { reason = "mynote-desktop stays permanently isolated from Daemon HTTP server and exec plugin host." }
        ael.Forbid(ref.component("wasm_bridge")) { reason = "Native GPUI binary uses mynote-core directly rather than browser wasm-bindgen wrappers." }
        ael.Forbid(ref.component("mobile_pwa")) { reason = "Native desktop workbench stays independent of Mobile PWA bundles." }
        ael.Forbid(ref.component("cloud_relay")) { reason = "Desktop UI communicates exclusively with local Daemon and never starts a second cloud sync loop." }
        ael.Forbid(ref.component("wasm_plugins")) { reason = "Desktop client fetches verified .wasm bytes from Daemon and runs them inside bounded wasmi rather than linking guest crates." }
        ael.Forbid(ref.component("exec_plugins")) { reason = "Desktop client never executes external OS subprocess plugins." }
    ]
    preserves = [
        ref.invariant("daemon_zero_tier2_plaintext")
        ref.invariant("localhost_sec05_and_local_ipc_isolation")
        ref.invariant("zero_import_wasm_and_tier2_exec_ban")
        ref.invariant("gpui_two_process_isolation")
        ref.invariant("ux_design_system_and_accessibility_parity")
        ref.invariant("share_origin_isolation_and_blob_destruction")
    ]
}
impl.Bind(ref.component("desktop_gpui")) {
    owns = [impl.glob("crates/mynote-desktop/**")]
    code = [
        impl.symbol("DaemonWorkbenchView")
        impl.symbol("VaultRuntime")
        impl.symbol("Tier2PluginWorker")
        impl.symbol("SyncEngine")
        impl.symbol("DesktopPlatformPolicy")
        impl.symbol("EditorialPalette")
        impl.symbol("UiButton")
        impl.symbol("HeadingMetrics")
        impl.symbol("heading_metrics")
        impl.symbol("markdown_blockquote_style")
    ]
}

ael.Component("wasm_bridge") {
    runtime = "wasm32_bindgen_linear_memory"
    title = "Opaque Rust WASM cryptographic and sync boundary (Mobile Read-Only PWA)"
    statement = "Minimal PWA-only wasm-bindgen boundary encapsulating read-only WasmVaultSession, WasmSyncEngine, and WasmClipCodec so unlocked VKEK, SMK, and ClipKey bytes stay inside Zeroizing Rust linear memory (legacy desktop feature retired)."
    consumes = [ref.interface("aead_wire_envelopes")]
    uses = [
        ael.Use(ref.component("core")) { purpose = "Execute AEAD envelope codecs, Argon2id passphrase unsealing, clipboard codecs, and mobile snapshot projection." }
    ]
    forbids = [
        ael.Forbid(ref.component("store")) { reason = "Browser WASM cannot link native rusqlite or OS credential APIs." }
        ael.Forbid(ref.component("cli_daemon")) { reason = "Browser WASM cannot link native daemon or subprocess code." }
        ael.Forbid(ref.component("desktop_gpui")) { reason = "Browser WASM cannot link native GPUI desktop crates." }
        ael.Forbid(ref.component("cloud_relay")) { reason = "Browser WASM stays independent of Worker runtime code." }
        ael.Forbid(ref.component("wasm_plugins")) { reason = "Host crypto WASM never links guest plugin crates." }
    ]
    preserves = [
        ref.invariant("daemon_zero_tier2_plaintext")
        ref.invariant("immutable_author_aad_and_compile_time_write_guard")
    ]
}
impl.Bind(ref.component("wasm_bridge")) {
    owns = [impl.glob("crates/mynote-wasm/**")]
    code = [
        impl.symbol("WasmVaultSession")
        impl.symbol("WasmSyncEngine")
        impl.symbol("WasmClipCodec")
    ]
}

ael.Component("web_shared") {
    runtime = "browser_es_module"
    title = "Shared sanitized rendering, DTO, and theme foundation"
    statement = "Leaf frontend foundation providing shared DTOs, DOMPurify Markdown and zero-foreignObject Pele SVG renderers, bitmap clipboard helpers, SemVer upgrade commands, and theme/i18n primitives."
    forbids = [
        ael.Forbid(ref.component("mobile_pwa")) { reason = "Shared primitives must not depend on PWA IndexedDB or Service Worker state." }
        ael.Forbid(ref.component("cloud_relay")) { reason = "Browser modules never import Cloudflare Worker server code." }
    ]
    preserves = [
        ref.invariant("sanitized_declarative_rendering_and_csp")
        ref.invariant("clipboard_physical_isolation")
        ref.invariant("ux_design_system_and_accessibility_parity")
    ]
}
impl.Bind(ref.component("web_shared")) {
    owns = [
        impl.glob("web/src/types.ts")
        impl.glob("web/src/version.ts")
        impl.glob("web/src/clipUtils.ts")
        impl.glob("web/src/i18n.ts")
        impl.glob("web/src/icons.ts")
        impl.glob("web/src/theme.ts")
        impl.glob("web/src/cmStreamLangs.ts")
        impl.glob("web/src/render/**")
        impl.glob("web/src/components/bufferMatch.ts")
        impl.glob("web/src/components/themeMenu.ts")
    ]
    code = [
        impl.symbol("renderSafeMarkdown")
        impl.symbol("sanitizeRenderedSvg")
        impl.symbol("getPlatformUpgradeCommand")
    ]
}

ael.Component("mobile_pwa") {
    runtime = "browser_service_worker_pwa"
    title = "Mobile read-only PWA and isolated clipboard client"
    statement = "Ciphertext-only 7-store IndexedDB mobile client providing read-only note access, RAM-only Vault unlocking, automatic IndexedDB wipe on explicit DEVICE_REVOKED, and manual-redirect M4 clipboard transfer."
    consumes = [ref.interface("cloud_blind_relay_api")]
    uses = [
        ael.Use(ref.component("web_shared")) { purpose = "Reuse sanitized Markdown/Pele renderers, bitmap thumbnail helpers, and i18n/theme primitives." }
    ]
    forbids = [
        ael.Forbid(ref.component("cloud_relay")) { reason = "Mobile client talks to Worker strictly over HTTPS/WSS." }
    ]
    preserves = [
        ref.invariant("anti_302_and_non_destructive_cli_fuses")
        ref.invariant("non_destructive_revocation_and_upgrade_gate")
        ref.invariant("sanitized_declarative_rendering_and_csp")
        ref.invariant("ux_design_system_and_accessibility_parity")
    ]
}
impl.Bind(ref.component("mobile_pwa")) {
    owns = [
        impl.glob("web/src/pwa/**")
        impl.glob("web/src/wasm/pwa.ts")
        impl.glob("web/public-pwa/**")
    ]
    code = [
        impl.symbol("openPwaDb")
        impl.symbol("clearAllPwaStorage")
        impl.symbol("reqCloudJson")
    ]
}

ael.Component("cloud_relay") {
    runtime = "cloudflare_worker_sqlite_do"
    title = "Cloudflare Worker edge gate and blind SyncJournalDO relay"
    statement = "Zero-knowledge Cloudflare Worker enforcing zero-wakeup D13 client version gates and D11 SPACE_MASTER_SECRET self-routing MACs before dispatching to lazy per-space SQLite Durable Objects and category-first R2 prefixes."
    implements = [ref.interface("cloud_blind_relay_api")]
    forbids = [
        ael.Forbid(ref.component("cloud_admin")) { reason = "Production Worker bundle must never import operator-only CLI invite scripts or Node process helpers." }
        ael.Forbid(ref.component("mobile_pwa")) { reason = "Cloud relay never imports client IndexedDB or DOM modules." }
        ael.Forbid(ref.component("web_shared")) { reason = "Cloud relay stays self-contained within its <= 1,250 LOC TypeScript budget." }
    ]
    preserves = [
        ref.invariant("edge_zero_wakeup_and_multitenant_do_hygiene")
        ref.invariant("shred_liveness_and_forensic_scrub")
        ref.invariant("clipboard_physical_isolation")
        ref.invariant("cloud_cf_loc_budget")
        ref.invariant("share_origin_isolation_and_blob_destruction")
    ]
}
impl.Bind(ref.component("cloud_relay")) {
    owns = [
        impl.glob("cloud-cf/src/**")
    ]
    code = [
        impl.symbol("SyncJournalDO")
        impl.symbol("routeBearerToken")
        impl.symbol("computeKeysDigest")
    ]
}

ael.Component("cloud_admin") {
    runtime = "operator_node_cli"
    title = "Offline space invite issuer"
    statement = "Operator-only offline script deriving K_invite from SPACE_MASTER_SECRET to mint signed mynote-invite:v1 bundles without exposing admin endpoints in user binaries or Worker routes."
    uses = [
        ael.Use(ref.component("cloud_relay")) { purpose = "Reuse canonical HKDF invite signing and SpaceId minting primitives in space.ts." }
    ]
    forbids = [
        ael.Forbid(ref.component("mobile_pwa")) { reason = "Offline operator CLI has no PWA dependencies." }
    ]
}
impl.Bind(ref.component("cloud_admin")) {
    owns = [impl.glob("cloud-cf/scripts/**")]
    code = [impl.symbol("issueInviteBundle")]
}

ael.Component("cloud_share") {
    runtime = "cloudflare_worker_sqlite_do"
    title = "Standalone 3-plane Cloudflare Block Share Worker"
    statement = "Origin-isolated Cloudflare Worker separating Plane 1 Editorial Paper viewer shell and WebCrypto decryption, Plane 2 ShareLedgerDO SQLite metadata/TTL/rate-limiting (zero ciphertext blobs in SQLite), and Plane 3 pluggable private BlobStore (Cloudflare R2 native binding and standard S3 SigV4)."
    implements = [ref.interface("cloud_share_publish_api")]
    forbids = [
        ael.Forbid(ref.component("core")) { reason = "Standalone Cloudflare Share Worker has zero Rust crate dependencies." }
        ael.Forbid(ref.component("store")) { reason = "Standalone Cloudflare Share Worker has zero desktop SQLite dependencies." }
        ael.Forbid(ref.component("cli_daemon")) { reason = "Standalone Cloudflare Share Worker never imports desktop CLI/daemon code." }
        ael.Forbid(ref.component("desktop_gpui")) { reason = "Standalone Cloudflare Share Worker never imports native GUI code." }
        ael.Forbid(ref.component("web_shared")) { reason = "Standalone Cloudflare Share Worker serves self-contained zero-CDN HTML." }
        ael.Forbid(ref.component("mobile_pwa")) { reason = "Public share origin stays strictly isolated from Mobile Read-Only PWA IndexedDB origin." }
        ael.Forbid(ref.component("cloud_relay")) { reason = "Public share traffic stays physically isolated from SyncJournalDO blind relay." }
        ael.Forbid(ref.component("cloud_admin")) { reason = "Share Worker never imports space invite issuer scripts." }
    ]
    preserves = [
        ref.invariant("share_origin_isolation_and_blob_destruction")
        ref.invariant("ux_design_system_and_accessibility_parity")
    ]
}
impl.Bind(ref.component("cloud_share")) {
    owns = [impl.glob("cloud-share/src/**")]
    code = [
        impl.symbol("ShareLedgerDO")
        impl.symbol("R2BlobStore")
        impl.symbol("S3SigV4BlobStore")
        impl.symbol("renderViewerShellResponse")
    ]
}

ael.Component("ios_shortcuts") {
    runtime = "ios_jsc_llint_sync_js"
    title = "iOS Shortcuts synchronous MNC1 pure-JS codec"
    statement = "Zero-dependency synchronous XChaCha20-Poly1305 and MNC1 codec tailored for no-JIT iOS Shortcuts/Scriptable extensions using clip-write tokens without SMK."
    implements = [ref.interface("aead_wire_envelopes")]
    consumes = [ref.interface("cloud_blind_relay_api")]
    forbids = [
        ael.Forbid(ref.component("web_shared")) { reason = "iOS Shortcuts script must remain a single standalone file with zero bundler imports." }
        ael.Forbid(ref.component("mobile_pwa")) { reason = "Standalone iOS script has zero PWA dependencies." }
        ael.Forbid(ref.component("cloud_relay")) { reason = "Standalone iOS script has zero Worker dependencies." }
    ]
    preserves = [ref.invariant("clipboard_physical_isolation")]
}
impl.Bind(ref.component("ios_shortcuts")) {
    owns = [impl.glob("deploy/ios-shortcuts/mynote-clip-push.js")]
    code = [impl.file("deploy/ios-shortcuts/mynote-clip-push.js")]
}

ael.Component("wasm_plugins") {
    runtime = "no_std_core_wasm32"
    title = "Official zero-import Core WASM plugins"
    statement = "Self-contained no_std Core WASM 3-Export ABI v1 guests under 50 KiB (calc, json-inspect, dev-toolkit) with zero host imports, runnable in both daemon Tier 1 wasmi and desktop_gpui dedicated-thread Tier 2 wasmi."
    implements = [ref.interface("core_wasm_plugin_abi")]
    forbids = [
        ael.Forbid(ref.component("core")) { reason = "Guest WASM plugins must stay under 50 KiB with zero host crate dependencies." }
        ael.Forbid(ref.component("store")) { reason = "Zero-import WASM guests have no filesystem or SQLite access." }
        ael.Forbid(ref.component("cli_daemon")) { reason = "Zero-import WASM guests never link host runtime crates." }
        ael.Forbid(ref.component("wasm_bridge")) { reason = "Core WASM ABI guests must not use wasm-bindgen JS glue imports." }
    ]
    preserves = [ref.invariant("zero_import_wasm_and_tier2_exec_ban")]
}
impl.Bind(ref.component("wasm_plugins")) {
    owns = [
        impl.glob("plugins/calc/**")
        impl.glob("plugins/json-inspect/**")
        impl.glob("plugins/dev-toolkit/**")
    ]
    code = [
        impl.symbol("mynote_abi_version", file="plugins/calc/src/lib.rs")
        impl.symbol("mynote_alloc", file="plugins/calc/src/lib.rs")
        impl.symbol("mynote_invoke", file="plugins/calc/src/lib.rs")
    ]
}

ael.Component("exec_plugins") {
    runtime = "python3_stdlib_subprocess"
    title = "Official Tier-1-only Python stdlib exec plugins"
    statement = "Cross-platform Python 3.10+ standard-library oneshot and worker plugins operating exclusively on unlocked Tier 1 blocks and mutating notes only via MYNOTE_BIN CLI."
    consumes = [ref.interface("cli_json_and_agent_contract")]
    forbids = [
        ael.Forbid(ref.component("core")) { reason = "Python plugins run out-of-process and interact solely via JSON stdin/stdout and MYNOTE_BIN." }
        ael.Forbid(ref.component("store")) { reason = "External plugins are strictly forbidden from opening mynote.db directly." }
        ael.Forbid(ref.component("cli_daemon")) { reason = "External plugins run as isolated child processes." }
    ]
    preserves = [ref.invariant("zero_import_wasm_and_tier2_exec_ban")]
}
impl.Bind(ref.component("exec_plugins")) {
    owns = [
        impl.glob("plugins/agent-board/**")
        impl.glob("plugins/bi-translate/**")
        impl.glob("plugins/clip-inbox/**")
        impl.glob("plugins/dead-drop/**")
        impl.glob("plugins/html-capsule/**")
        impl.glob("plugins/micro-handoff/**")
        impl.glob("plugins/oplog-timeline/**")
        impl.glob("plugins/piclist/**")
        impl.glob("plugins/query-runner/**")
        impl.glob("plugins/quick-excerpt/**")
    ]
    code = [impl.symbol("resolve_readonly_sqlite_uri", file="plugins/query-runner/main.py")]
}

# ==============================================================================
# 2. Cross-Boundary Interfaces (R4 Wire Formats, ABIs, and Contracts)
# ==============================================================================

ael.Interface("aead_wire_envelopes") {
    mechanism = "format"
    compatibility = "Immutable v1 binary layouts and byte-exact AADs across Rust, WASM, and iOS Shortcuts JS; old SMK generations retained forever so append-only op archives stay decryptable."
    title = "AEAD wire envelopes and canonical AADs"
    statement = "256-byte bijective-padded XChaCha20-Poly1305 envelopes (MNB1 entity content, MNS1 sync op binding original author device_id and 16 zero bytes when key_id is absent, MNR1/MNW1/MNVH/MNRS key hierarchy, MNP1 mobile snapshot, MNA1/MNKS R2 archives, MNSC v1 E2EE share target configuration sealed under SMK, and MNC1/MNCK isolated clipboard frames)."
    preserves = [
        ref.invariant("immutable_author_aad_and_compile_time_write_guard")
        ref.invariant("clipboard_physical_isolation")
    ]
}
impl.Bind(ref.interface("aead_wire_envelopes")) {
    code = [
        impl.symbol("aad_mnb1", file="crates/mynote-core/src/crypto.rs")
        impl.symbol("aad_mns1", file="crates/mynote-core/src/crypto.rs")
        impl.symbol("aad_mnc1", file="crates/mynote-core/src/clip.rs")
        impl.symbol("aad_mnp1_header", file="crates/mynote-core/src/snapshot.rs")
        impl.symbol("aad_mnsc", file="crates/mynote-core/src/share/config_sync.rs")
        impl.file("deploy/ios-shortcuts/mynote-clip-push.js")
    ]
    verified_by = [
        impl.symbol("v1_aad_binds_the_original_author_and_pads_absent_keys")
        impl.symbol("all_envelopes_roundtrip_and_reject_tampering_or_aad_swap")
        impl.symbol("s_clip_1_embedded_golden_vectors_match_byte_for_byte")
        impl.file("crates/mynote-core/tests/share_config_sync.rs")
        impl.file("web/test/ios_shortcuts.test.ts")
    ]
}

ael.Interface("core_wasm_plugin_abi") {
    mechanism = "plugin"
    compatibility = "Core WASM 3-Export ABI v1 (mynote_abi_version == 1, mynote_alloc, mynote_invoke, optional mynote_dealloc) with module.imports().is_empty() and <= 16 MiB linear memory."
    title = "Zero-import Core WASM 3-Export ABI v1 and 6-primitive PluginResult"
    statement = "Process-isolated dual-wasmi plugin binary and JSON envelope contract allowing identical .wasm guests to execute inside daemon wasmi (Tier 1) and desktop_gpui dedicated-thread wasmi (Tier 2) while emitting only 6 declarative PluginResult primitives."
    preserves = [
        ref.invariant("zero_import_wasm_and_tier2_exec_ban")
        ref.invariant("sanitized_declarative_rendering_and_csp")
    ]
}
impl.Bind(ref.interface("core_wasm_plugin_abi")) {
    code = [
        impl.symbol("PluginResult", file="crates/mynote-core/src/plugin.rs")
        impl.symbol("WasmPluginHost::compile_and_verify_zero_import", file="crates/mynote-cli/src/wasm_host.rs")
        impl.symbol("execute_tier2_wasm_sync", file="crates/mynote-desktop/src/tier2_plugin_host.rs")
    ]
    verified_by = [
        impl.symbol("all_six_plugin_results_and_declarative_views_roundtrip_and_enforce_slot_fuses")
        impl.file("crates/mynote-cli/tests/m5_p2_wasm_plugins.rs")
        impl.file("crates/mynote-desktop/tests/stage_c.rs")
    ]
}

ael.Interface("cli_json_and_agent_contract") {
    mechanism = "api"
    compatibility = "Frozen single-line JSON stdout envelope {ok, data, error, meta}, stable exit codes 0/2/3/4/5/6/7/8, and immutable G01-G11 golden snapshots."
    title = "Local CLI --json envelope and optimistic-lock contract"
    statement = "Programmatic local CLI interface enforcing repeatable --expected-head optimistic locking, zero-byte non-TTY stdin refusal, locked-block redaction (exit 5), and trash-only deletion (trash empty/expedite/confirm always exit 2)."
    preserves = [ref.invariant("anti_302_and_non_destructive_cli_fuses")]
}
impl.Bind(ref.interface("cli_json_and_agent_contract")) {
    code = [
        impl.symbol("ErrorCode::exit_code", file="crates/mynote-core/src/error.rs")
        impl.file("crates/mynote-cli/src/runner.rs")
    ]
    verified_by = [
        impl.file("crates/mynote-cli/tests/cli_contract.rs")
        impl.symbol("scenario_g04", file="evals/golden/run_golden.py")
        impl.symbol("scenario_g08", file="evals/golden/run_golden.py")
        impl.symbol("scenario_g10", file="evals/golden/run_golden.py")
    ]
}

ael.Interface("local_daemon_http_ws_ipc") {
    mechanism = "api"
    compatibility = "Loopback http://localhost:<port> REST/WS guarded by Host/Origin/HttpOnly-Cookie plus single-writer NDJSON LocalIpc over 0600 UDS or Windows Owner-SDDL Named Pipe."
    title = "Local Daemon SEC-05 REST/WS and single-writer LocalIpc"
    statement = "Serializes concurrent CLI and plugin writes through LocalIpc, serves Tier 2 ciphertext envelopes (never plaintext or VKEK) to the isolated GPUI mynote-desktop client, and requires session-bound confirm_nonce for irreversible trash and device actions."
    preserves = [
        ref.invariant("daemon_zero_tier2_plaintext")
        ref.invariant("localhost_sec05_and_local_ipc_isolation")
    ]
}
impl.Bind(ref.interface("local_daemon_http_ws_ipc")) {
    code = [
        impl.symbol("sec05_security_middleware", file="crates/mynote-cli/src/daemon.rs")
        impl.symbol("dispatch_ipc_request", file="crates/mynote-cli/src/daemon.rs")
        impl.symbol("BlockSavedPayload::from_block_detail", file="crates/mynote-cli/src/local_ipc.rs")
        impl.symbol("LocalDaemonClient", file="crates/mynote-desktop/src/transport.rs")
    ]
    verified_by = [
        impl.file("crates/mynote-cli/tests/daemon_and_sync.rs")
        impl.file("crates/mynote-cli/tests/sec_win_pipe.rs")
        impl.file("crates/mynote-cli/tests/m5_p1_watch.rs")
    ]
}

ael.Interface("cloud_blind_relay_api") {
    mechanism = "wire"
    compatibility = "Edge X-MyNote-Client-Version negotiation (426 gate, non-101 response headers; headerless allowed only while MIN_CLIENT_VERSION <= 0.6.0) and self-routing mnt_<space_id>_<64hex> / legacy primary bearer tokens."
    delivery = "Idempotent append-only op push preserving op.device_id, pull-driven watermark progression, 2P-Set key/shred sync, read-write-only MNSC key_material.share_config monotonic-gen CAS excluded from keys_digest, streaming R2 clip blobs, and WebSocket Hibernation wake/ephemeral frames."
    title = "Cloud blind sync, clipboard, space, and device HTTPS/WSS API"
    statement = "Zero-plaintext `/v1/*` wire contract between desktop/mobile/iOS clients and Cloudflare Worker + SyncJournalDO."
    preserves = [
        ref.invariant("edge_zero_wakeup_and_multitenant_do_hygiene")
        ref.invariant("epoch_union_and_pull_only_watermark")
        ref.invariant("non_destructive_revocation_and_upgrade_gate")
    ]
}
impl.Bind(ref.interface("cloud_blind_relay_api")) {
    code = [
        impl.symbol("SyncJournalDO::route", file="cloud-cf/src/index.ts")
        impl.symbol("routeBearerToken", file="cloud-cf/src/space.ts")
        impl.symbol("RelayClient::run_sync_round", file="crates/mynote-cli/src/sync_client.rs")
        impl.symbol("reqCloudJson", file="web/src/pwa/cloudApi.ts")
    ]
    verified_by = [
        impl.file("cloud-cf/test/contract.test.ts")
        impl.file("cloud-cf/test/multitenant.test.ts")
        impl.file("cloud-cf/test/version.test.ts")
        impl.file("cloud-cf/test/share_config_sync.test.ts")
        impl.file("crates/mynote-cli/tests/d13_version_negotiation.rs")
    ]
}

ael.Interface("cloud_share_publish_api") {
    mechanism = "wire"
    compatibility = "Standalone Cloudflare Worker REST contract (POST /v1/shares, PUT /v1/shares/:id same-URL re-sync with fresh IV, DELETE /v1/shares/:id physical blob destruction, DELETE /v1/shares destroy-all, GET /s/:id pinned TRUSTED_PUBLIC_SCRIPT_HASHES SHA-256 CSP viewer shell with about:srcdoc# fragment isolation, local-timezone timestamps, and <html lang=\"en\"> outer encrypted shell zero-leak, POST /v1/shares/:id/consume raw fetch_auth_b64 gate)."
    title = "Cloudflare Block Share 3-plane HTTP API"
    statement = "Origin-isolated HTTPS publishing and viewer contract decoupling Cloudflare Worker presentation, ShareLedgerDO metadata/TTL lifecycle, and private R2/S3 blob storage."
    preserves = [ref.invariant("share_origin_isolation_and_blob_destruction")]
}
impl.Bind(ref.interface("cloud_share_publish_api")) {
    code = [
        impl.file("cloud-share/src/index.ts")
        impl.file("crates/mynote-cli/src/share_drivers.rs")
    ]
    verified_by = [
        impl.file("cloud-share/test/share.lifecycle.test.ts")
        impl.file("cloud-share/test/share.security.test.ts")
        impl.file("cloud-share/test/share.s3_storage.test.ts")
        impl.file("cloud-share/test/share.viewer.test.ts")
        impl.file("cloud-share/test/share.timezone.test.ts")
        impl.file("cloud-share/test/share.typography.test.ts")
        impl.file("crates/mynote-cli/tests/share_lifecycle_and_drivers.rs")
    ]
}

# ==============================================================================
# 3. High-Risk States & Operations (R3 / R4 Lifecycles)
# ==============================================================================

ael.State(ref.component("core"), "shred_lifecycle") {
    form = "model"
    persistence = "replicated"
    access = "shared_read"
    concurrency = "immutable"
    consistency = "2P-Set monotonic lattice; scheduled not_before_ms converges by min, and only server-confirmed Executed destroys local key_record."
    phases = ["pending_confirm", "scheduled", "cancelled", "executed"]
    transitions = [
        ael.Transition { from = "pending_confirm", to = "scheduled", via = [ref.component("core").operation("merge_key_table")], condition = "desktop UI confirms batch over 24h threshold N=20" }
        ael.Transition { from = "pending_confirm", to = "cancelled", via = [ref.component("core").operation("merge_key_table")], condition = "trash restore or concurrent Update-Wins revival" }
        ael.Transition { from = "scheduled", to = "cancelled", via = [ref.component("core").operation("merge_key_table")], condition = "restored or revived before server grace deadline" }
        ael.Transition { from = "scheduled", to = "executed", via = [ref.component("core").operation("step_sync")], condition = "server DO alarm reports mark Executed or key_record cleared after >= 24h grace" }
    ]
    title = "Controlled cryptographic shred mark lattice"
    statement = "Tracks per-BDEK shred marks across replicas without ever deleting or nulling append-only op ciphertexts."
    preserves = [ref.invariant("shred_liveness_and_forensic_scrub")]
}
impl.Bind(ref.component("core").state("shred_lifecycle")) {
    code = [
        impl.symbol("ShredMarkState", file="crates/mynote-core/src/model.rs")
        impl.symbol("merge_mark", file="crates/mynote-core/src/keys.rs")
    ]
}

ael.State(ref.component("store"), "client_sync_gate") {
    form = "store"
    persistence = "disk"
    access = "owner_only"
    concurrency = "single_owner"
    consistency = "Persisted in SQLite local_meta and OS credential store under single-writer WAL transactions."
    phases = ["unclaimed_fresh", "active_sync", "upgrade_required", "device_revoked"]
    transitions = [
        ael.Transition { from = "unclaimed_fresh", to = "active_sync", via = [ref.component("store").operation("onboard_or_swap_space")], condition = "bootstrap, invite create, or VACUUM INTO pre-join claim/recover" }
        ael.Transition { from = "active_sync", to = "upgrade_required", via = [ref.component("store").operation("apply_sync_gate")], condition = "edge returns HTTP 426 CLIENT_UPGRADE_REQUIRED; device_token preserved" }
        ael.Transition { from = "upgrade_required", to = "active_sync", via = [ref.component("store").operation("apply_sync_gate")], condition = "upgraded binary boots with CARGO_PKG_VERSION >= upgrade_required_min_version" }
        ael.Transition { from = "active_sync", to = "device_revoked", via = [ref.component("store").operation("apply_sync_gate")], condition = "HTTP 401 DEVICE_REVOKED or WS 4401; erases device_token only, retains SQLite and mirror" }
        ael.Transition { from = "device_revoked", to = "active_sync", via = [ref.component("store").operation("onboard_or_swap_space")], condition = "in-place re-pair claim onto preserved local database" }
    ]
    title = "Desktop space onboarding, 426 pause, and revocation state"
    statement = "Separates non-destructive version pauses (preserving device_token) from device revocation (erasing device_token while preserving 100% of local notes) and UnclaimedFresh onboarding."
    preserves = [ref.invariant("non_destructive_revocation_and_upgrade_gate")]
}
impl.Bind(ref.component("store").state("client_sync_gate")) {
    code = [
        impl.symbol("LocalStore::is_unclaimed_fresh", file="crates/mynote-store/src/store/version_and_state.rs")
        impl.symbol("LocalStore::mark_upgrade_required", file="crates/mynote-store/src/store/version_and_state.rs")
        impl.symbol("LocalStore::mark_device_revoked", file="crates/mynote-store/src/store/version_and_state.rs")
    ]
}

ael.State(ref.component("cloud_relay"), "space_journal_do") {
    form = "store"
    persistence = "replicated"
    access = "owner_only"
    concurrency = "single_owner"
    consistency = "Per-space SQLite Durable Object with single-row transactionSync loops (<= 100 SQL bind params), in-memory recovery challenge Map (0 SQLite writes), and multiplexed alarm."
    phases = ["uninitialized_zero_storage", "active_scheduled", "idle_quiescent"]
    transitions = [
        ael.Transition { from = "uninitialized_zero_storage", to = "active_scheduled", via = [ref.component("cloud_relay").operation("dispatch_do_request")], condition = "valid primary bootstrap or verified K_invite space initialization" }
        ael.Transition { from = "active_scheduled", to = "idle_quiescent", via = [ref.component("cloud_relay").operation("run_do_alarm")], condition = "INV-MT-IDLE-ALARM all 4 conditions satisfied after archiving latest keys_digest" }
        ael.Transition { from = "idle_quiescent", to = "active_scheduled", via = [ref.component("cloud_relay").operation("dispatch_do_request")], condition = "any authenticated mutating sync, key, device, or clip write" }
    ]
    title = "Lazy per-space SyncJournalDO storage and alarm lifecycle"
    statement = "Keeps uninitialized spaces at zero tables, zero rows, and zero alarms, and stops rescheduling alarms only when an invited space is completely archived and idle."
    preserves = [ref.invariant("edge_zero_wakeup_and_multitenant_do_hygiene")]
}
impl.Bind(ref.component("cloud_relay").state("space_journal_do")) {
    code = [
        impl.symbol("SyncJournalDO::bootProbe", file="cloud-cf/src/index.ts")
        impl.symbol("SyncJournalDO::rescheduleAlarm", file="cloud-cf/src/index.ts")
    ]
}

ael.State(ref.component("cloud_share"), "share_ledger_do") {
    form = "store"
    persistence = "replicated"
    access = "owner_only"
    concurrency = "single_owner"
    consistency = "Metadata-only SQLite Durable Object storing routing pointers, crypto metadata, TTL, views, and failed_auth_count with zero plaintext or ciphertext blobs."
    phases = ["empty_idle", "active_scheduled", "destroyed_gone"]
    transitions = [
        ael.Transition { from = "empty_idle", to = "active_scheduled", via = [ref.component("cloud_share").operation("manage_share_lifecycle")], condition = "POST /v1/shares commits metadata after Plane 3 BlobStore write succeeds" }
        ael.Transition { from = "active_scheduled", to = "destroyed_gone", via = [ref.component("cloud_share").operation("manage_share_lifecycle")], condition = "DELETE, max_views exhaustion, or TTL alarm physically deletes Plane 3 blob prior to removing ledger row" }
    ]
    title = "Metadata-only ShareLedgerDO lifecycle"
    statement = "Tracks share routing pointers and TTL alarms across cf_r2 and s3 backends without persisting note content or ciphertext in DO SQLite."
    preserves = [ref.invariant("share_origin_isolation_and_blob_destruction")]
}
impl.Bind(ref.component("cloud_share").state("share_ledger_do")) {
    code = [
        impl.symbol("ShareLedgerDO::createShare", file="cloud-share/src/ledger.ts")
        impl.symbol("ShareLedgerDO::runExpirySweep", file="cloud-share/src/ledger.ts")
    ]
}

ael.Operation(ref.component("core"), "materialize_causal_dag") {
    title = "Materialize full-DAG Path-gamma block and mobile views"
    statement = "Computes maximal leaves L(b) over all decoded MNS1 DAG ops before resolving BDEKs, then derives Active/Trashed/Shredded state and locked display precedence identically across desktop and mobile snapshots."
    effects = { forbids = ["io", "blocking"] }
    post = [
        "Intermediate shredded BDEKs never resurrect older plaintext ancestors."
        "If any live leaf is Tier 2, is_locked is true and display_op_id selects the highest-(hlc, op_id) Tier 2 leaf while flagging concurrent Tier 1 leaves."
    ]
    preserves = [ref.invariant("full_dag_leaves_before_keys")]
}
impl.Bind(ref.component("core").operation("materialize_causal_dag")) {
    code = [
        impl.symbol("materialize_block", file="crates/mynote-core/src/materialize.rs")
        impl.symbol("MobileReadState::materialize_block", file="crates/mynote-core/src/snapshot.rs")
    ]
    verified_by = [
        impl.symbol("intermediate_shredded_key_never_resurrects_older_plaintext_ancestor")
        impl.symbol("locked_concurrent_leaf_forces_locked_rendering_and_flags_unlocked_version")
        impl.symbol("mnp1_roundtrip_tamper_rejection_and_inv_sync_7_with_trash_revival_and_out_of_order_tail")
    ]
}

ael.Operation(ref.component("core"), "merge_key_table") {
    title = "Merge 2P-Set key records and shred marks"
    statement = "Converges KeyTableState commutatively and checks active block key liveness before permitting shred issuance."
    effects = { forbids = ["io", "blocking"] }
    writes = [ref.component("core").state("shred_lifecycle")]
    preserves = [ref.invariant("shred_liveness_and_forensic_scrub")]
}
impl.Bind(ref.component("core").operation("merge_key_table")) {
    code = [
        impl.symbol("KeyTableState::merge_from", file="crates/mynote-core/src/keys.rs")
        impl.symbol("self_check_key_liveness", file="crates/mynote-core/src/keys.rs")
    ]
    verified_by = [impl.symbol("shred_mark_merge_converges_not_before_by_min_and_monotonic_state")]
}

ael.Operation(ref.component("core"), "step_sync") {
    title = "Advance Sans-I/O sync state machine"
    statement = "Enforces the Bootstrap Gate, reconciles epoch rollbacks via op_id set union, advances last_seq strictly on contiguous PullResponse pages, and triggers local shred execution solely on server confirmation."
    effects = { forbids = ["io", "blocking"] }
    writes = [ref.component("core").state("shred_lifecycle")]
    preserves = [
        ref.invariant("epoch_union_and_pull_only_watermark")
        ref.invariant("shred_liveness_and_forensic_scrub")
    ]
}
impl.Bind(ref.component("core").operation("step_sync")) {
    code = [
        impl.symbol("EngineSnapshot::check_bootstrap_gate", file="crates/mynote-core/src/sync.rs")
        impl.symbol("step", file="crates/mynote-core/src/sync.rs")
    ]
    verified_by = [
        impl.symbol("c6_c7_c11_h10_sync_push_deferral_live_key_guard_race_order_and_idempotent_replay")
        impl.symbol("replay_all_active_regression_seeds_from_evals")
    ]
}

ael.Operation(ref.component("store"), "onboard_or_swap_space") {
    title = "Bind, claim, or recover space with VACUUM INTO safety net"
    statement = "Persists non-secret space_owner_pk on store creation without writing owner_sk, enforces UnclaimedFresh before UI claim/recover, snapshots pre-join-<ts>.db via VACUUM INTO, and swaps LocalStore atomically."
    effects = ["io"]
    writes = [ref.component("store").state("client_sync_gate")]
    preserves = [ref.invariant("non_destructive_revocation_and_upgrade_gate")]
}
impl.Bind(ref.component("store").operation("onboard_or_swap_space")) {
    code = [
        impl.symbol("LocalStore::bind_invited_space", file="crates/mynote-store/src/store/onboarding_space.rs")
        impl.symbol("LocalStore::replace_unclaimed_for_claim", file="crates/mynote-store/src/store/onboarding_space.rs")
        impl.symbol("LocalStore::replace_unclaimed_for_space_recovery", file="crates/mynote-store/src/store/onboarding_space.rs")
    ]
    verified_by = [
        impl.symbol("f_mt_01_unclaimed_fresh_backup_and_in_process_claim_refuses_dirty_store")
        impl.symbol("f_mt_02_space_owner_pk_persisted_on_create_and_backfilled_on_unlock_and_drill")
    ]
}

ael.Operation(ref.component("store"), "apply_sync_gate") {
    title = "Apply non-destructive 426 upgrade pause or 401 revocation"
    statement = "Records upgrade_required_min_version on HTTP 426 while keeping device_token intact (auto-clearing once binary version catches up), or erases only device_token on 401 DEVICE_REVOKED while retaining all local SQLite notes and mirrors."
    effects = ["io"]
    writes = [ref.component("store").state("client_sync_gate")]
    preserves = [ref.invariant("non_destructive_revocation_and_upgrade_gate")]
}
impl.Bind(ref.component("store").operation("apply_sync_gate")) {
    code = [
        impl.symbol("LocalStore::clear_satisfied_upgrade_gate", file="crates/mynote-store/src/store/version_and_state.rs")
        impl.symbol("LocalStore::mark_upgrade_required", file="crates/mynote-store/src/store/version_and_state.rs")
        impl.symbol("LocalStore::mark_device_revoked", file="crates/mynote-store/src/store/version_and_state.rs")
    ]
    verified_by = [
        impl.symbol("d13_upgrade_gate_preserves_device_token_self_heals_and_keeps_offline_sync_status_identical")
        impl.file("crates/mynote-cli/tests/d13_version_negotiation.rs")
    ]
}

ael.Operation(ref.component("cli_daemon"), "invoke_plugin_dual_host") {
    title = "Execute Tier 1 wasmi or hardened exec plugin with locked-block guard"
    statement = "Verifies zero WASM imports and fuel/memory limits in wasmi, refuses exec plugins on locked Tier 2 blocks with HTTP 423 / exit 5 and zero child spawns, strips environment variables, rejects .bat/.cmd targets, and stamps actor = plugin:<id> with reactor loop rate-limiting."
    interface = ref.interface("local_daemon_http_ws_ipc")
    effects = ["io"]
    errors = {
        "BLOCK_LOCKED" = "Returned (HTTP 423 / exit 5) with 0 child spawns when invoking an exec plugin or CLI WASM run against a locked Tier 2 block."
        "PLUGIN_INVALID_MANIFEST" = "Returned when a WASM module declares any import or an exec entry targets .bat/.cmd/path-traversal."
        "PLUGIN_RESOURCE_EXCEEDED" = "Returned when fuel, 16 MiB memory, or subprocess Job Object timeout is exceeded."
    }
    preserves = [
        ref.invariant("daemon_zero_tier2_plaintext")
        ref.invariant("zero_import_wasm_and_tier2_exec_ban")
    ]
}
impl.Bind(ref.component("cli_daemon").operation("invoke_plugin_dual_host")) {
    code = [
        impl.symbol("WasmPluginHost::invoke_installed_plugin", file="crates/mynote-cli/src/wasm_host.rs")
        impl.symbol("ExecPluginHost::invoke_exec_plugin", file="crates/mynote-cli/src/exec_host.rs")
        impl.symbol("resolve_cross_os_entry", file="crates/mynote-cli/src/exec_host.rs")
    ]
    verified_by = [
        impl.file("crates/mynote-cli/tests/m5_p2_wasm_plugins.rs")
        impl.file("crates/mynote-cli/tests/m5_p4_exec_and_reactor.rs")
    ]
}

ael.Operation(ref.component("cloud_relay"), "dispatch_do_request") {
    title = "Enforce edge version and HMAC gates before SyncJournalDO execution"
    statement = "Validates X-MyNote-Client-Version and SPACE_MASTER_SECRET routing MACs at the Worker edge with 0 DO wakeups on failure, attaches version headers only to non-101 HTTP responses, enforces 4-state token scopes, pair_id prefix isolation, and INV-MT-NO-SELF-LOCKOUT inside single-row transactionSync loops."
    interface = ref.interface("cloud_blind_relay_api")
    effects = ["io"]
    writes = [ref.component("cloud_relay").state("space_journal_do")]
    errors = {
        "CLIENT_UPGRADE_REQUIRED" = "HTTP 426 returned at Worker edge with 0 DO wakeups when client version is malformed, below MIN_CLIENT_VERSION, or missing once MIN_CLIENT_VERSION > 0.6.0."
        "AUTH_REQUIRED" = "HTTP 401 returned at Worker edge with 0 DO wakeups on invalid space routing MAC."
        "LAST_ADMIN_DEVICE_REFUSED" = "HTTP 409 refusing deletion of the last active read-write desktop."
    }
    preserves = [
        ref.invariant("edge_zero_wakeup_and_multitenant_do_hygiene")
        ref.invariant("clipboard_physical_isolation")
    ]
}
impl.Bind(ref.component("cloud_relay").operation("dispatch_do_request")) {
    code = [
        impl.symbol("SyncJournalDO::fetch", file="cloud-cf/src/index.ts")
        impl.symbol("SyncJournalDO::route", file="cloud-cf/src/index.ts")
        impl.symbol("routeBearerToken", file="cloud-cf/src/space.ts")
    ]
    verified_by = [
        impl.file("cloud-cf/test/version.test.ts")
        impl.file("cloud-cf/test/multitenant.test.ts")
        impl.file("cloud-cf/test/clip.test.ts")
    ]
}

ael.Operation(ref.component("cloud_relay"), "run_do_alarm") {
    title = "Execute DO shred grace deadlines, R2 category-first archives, and idle alarm check"
    statement = "Nulls expired BDEK key_records after >= 24h server grace, writes append-only MNA1 op archives and latest MNKS key snapshots under category-first R2 keys, deletes expired R2 clip blobs in <= 1,000-key batches, and skips rescheduling only when INV-MT-IDLE-ALARM holds."
    effects = ["io"]
    writes = [ref.component("cloud_relay").state("space_journal_do")]
    preserves = [
        ref.invariant("edge_zero_wakeup_and_multitenant_do_hygiene")
        ref.invariant("shred_liveness_and_forensic_scrub")
    ]
}
impl.Bind(ref.component("cloud_relay").operation("run_do_alarm")) {
    code = [
        impl.symbol("SyncJournalDO::alarm", file="cloud-cf/src/index.ts")
        impl.symbol("SyncJournalDO::isArchiveClean", file="cloud-cf/src/index.ts")
    ]
    verified_by = [
        impl.file("cloud-cf/test/contract.test.ts")
        impl.file("cloud-cf/test/multitenant.test.ts")
    ]
}

ael.Operation(ref.component("cloud_share"), "manage_share_lifecycle") {
    title = "Publish, re-sync, consume, expire, and physically destroy shares"
    statement = "Writes Plane 3 blobs before committing ShareLedgerDO rows, re-syncs in place with fresh IV and incremented revision, gates /consume on raw fetch_auth_b64 with rate-limiting and max_views burn, and deletes remote blobs before deleting ledger rows."
    interface = ref.interface("cloud_share_publish_api")
    effects = ["io"]
    writes = [ref.component("cloud_share").state("share_ledger_do")]
    preserves = [ref.invariant("share_origin_isolation_and_blob_destruction")]
}
impl.Bind(ref.component("cloud_share").operation("manage_share_lifecycle")) {
    code = [
        impl.symbol("ShareLedgerDO::authorizeConsume", file="cloud-share/src/ledger.ts")
        impl.symbol("ShareLedgerDO::updateShare", file="cloud-share/src/ledger.ts")
        impl.symbol("ShareLedgerDO::alarm", file="cloud-share/src/ledger.ts")
    ]
    verified_by = [
        impl.file("cloud-share/test/share.lifecycle.test.ts")
        impl.file("cloud-share/test/share.security.test.ts")
    ]
}

# ==============================================================================
# 4. Quantitative Measures & Invariants (Hard Engineering Red Lines)
# ==============================================================================

ael.Measure("cloud_cf_lines") {
    title = "Cloudflare Worker TypeScript source LOC"
    statement = "Total non-blank/total line count across cloud-cf/src/**/*.{ts,mts,js,mjs} enforced by ARCH-04 and CI."
    scope = [ref.component("cloud_relay")]
    unit = "lines"
}
impl.Bind(ref.measure("cloud_cf_lines")) {
    verified_by = [impl.file("scripts/check-architecture.py")]
}

ael.Measure("sync_core_lines") {
    title = "mynote-core non-test sync kernel LOC"
    statement = "Production line count before #[cfg(test)] across sync.rs, materialize.rs, keys.rs, hlc.rs, and fractional_index.rs enforced by ARCH-04."
    scope = [ref.component("core")]
    unit = "lines"
}
impl.Bind(ref.measure("sync_core_lines")) {
    verified_by = [impl.file("scripts/check-architecture.py")]
}

ael.Invariant("cloud_cf_loc_budget") {
    category = "budget"
    title = "Cloud relay <= 1,250 LOC complexity budget (C1)"
    statement = "cloud-cf/src/ stays within 1,250 lines of TypeScript (0 LOC delta during desktop-only/plugin milestones)."
    scope = [ref.component("cloud_relay")]
    bounds = [ael.Bound { measure = ref.measure("cloud_cf_lines"), op = "<=", limit = 1250 }]
}
impl.Bind(ref.invariant("cloud_cf_loc_budget")) {
    verified_by = [impl.file("scripts/check-architecture.py")]
}

ael.Invariant("sync_core_loc_budget") {
    category = "budget"
    title = "Sync core < 3,000 non-test LOC budget (C1)"
    statement = "Core sync, materialization, key-table, HLC, and FractionalIndex modules stay strictly under 3,000 production lines."
    scope = [ref.component("core")]
    bounds = [ael.Bound { measure = ref.measure("sync_core_lines"), op = "<", limit = 3000 }]
}
impl.Bind(ref.invariant("sync_core_loc_budget")) {
    verified_by = [impl.file("scripts/check-architecture.py")]
}

ael.Invariant("full_dag_leaves_before_keys") {
    category = "safety"
    title = "Compute maximal DAG leaves before checking BDEK availability"
    statement = "Maximal leaves L(b) are computed over the complete decoded MNS1 causal graph G(b) prior to resolving BDEKs so intermediate shredded keys never resurrect older plaintext ancestors, and remote HLC skew never rejects ops."
    scope = [ref.component("core")]
}
impl.Bind(ref.invariant("full_dag_leaves_before_keys")) {
    verified_by = [
        impl.symbol("intermediate_shredded_key_never_resurrects_older_plaintext_ancestor")
        impl.symbol("receive_never_rejects_large_clock_skew_and_warns")
    ]
}

ael.Invariant("immutable_author_aad_and_compile_time_write_guard") {
    category = "safety"
    title = "Original author AAD binding, pre-generated op_id, and WritablePlaintext type guard"
    statement = "op_id is minted by the encrypting mynote-core VaultSession instance and preserved verbatim with original author op.device_id across PITR rescues; PWA WasmVaultSession is read-only; non-plaintext states (Locked, KeyUnavailable, DecryptFailed) cannot construct WritablePlaintext."
    scope = [ref.component("core"), ref.component("wasm_bridge")]
}
impl.Bind(ref.invariant("immutable_author_aad_and_compile_time_write_guard")) {
    verified_by = [
        impl.symbol("v1_aad_binds_the_original_author_and_pads_absent_keys")
        impl.symbol("non_plaintext_states_cannot_produce_writable_plaintext")
        impl.symbol("unified_24_word_recovery_unseals_all_smk_generations_across_rotations_and_archives")
    ]
}

ael.Invariant("epoch_union_and_pull_only_watermark") {
    category = "consistency"
    title = "Bootstrap Gate, cross-epoch set-union reconciliation, and pull-only last_seq"
    statement = "Pre-bootstrap nodes refuse non-CREATE mutations on remote entities; epoch changes reconcile by op_id set union without wiping blocks or sync_ops; last_seq advances solely on contiguous PullResponse pages, never on PushAcked."
    scope = [ref.component("core"), ref.interface("cloud_blind_relay_api")]
}
impl.Bind(ref.invariant("epoch_union_and_pull_only_watermark")) {
    verified_by = [
        impl.symbol("dst_random_seeds_pass_all_m1_invariants_including_pitr_rotation_and_offline_recovery")
        impl.symbol("pitr_rollback_reconciles_scheduled_and_cancelled_shred_marks_without_digest_drift")
        impl.file("evals/seeds/regression_seeds.txt")
    ]
}

ael.Invariant("daemon_zero_tier2_plaintext") {
    category = "security"
    title = "Zero VKEK or Tier 2 plaintext in daemon, SQLite, FTS5, mirror, or external processes (SEC-03)"
    statement = "Resident daemon and SQLite store never hold VKEK or unlocked Tier 2 plaintext; unlocked Vault blocks format strictly in-memory inside the client process (mynote-desktop) and run Tier 2 WASM plugins exclusively inside the dedicated client-side zero-import wasmi thread."
    scope = [
        ref.component("store")
        ref.component("cli_daemon")
        ref.component("desktop_gpui")
        ref.component("wasm_bridge")
    ]
}
impl.Bind(ref.invariant("daemon_zero_tier2_plaintext")) {
    verified_by = [
        impl.symbol("locked_block_has_zero_plaintext_in_fts_and_mirror_and_multi_leaf_merge_works")
        impl.symbol("wasm_vault_session_pwa_readonly_unlock_decrypt_and_zeroize")
        impl.file("crates/mynote-desktop/tests/stage_c.rs")
    ]
}

ael.Invariant("shred_liveness_and_forensic_scrub") {
    category = "security"
    title = "Server-enforced >= 24h shred grace, fail-closed key liveness, and forensic WAL/FTS scrub"
    statement = "Op ciphertexts remain append-only forever; server enforces T_grace_min = 24h and 20-item rolling batch confirmation; clients check INV-KEY-LIVENESS before scrubbing key_record, FTS5 segments, mirrors, and WAL via secure_delete + wal_checkpoint(TRUNCATE)."
    scope = [ref.component("core"), ref.component("store"), ref.component("cloud_relay")]
}
impl.Bind(ref.invariant("shred_liveness_and_forensic_scrub")) {
    verified_by = [
        impl.symbol("sec_01_and_inv_shred_bound_zero_plaintext_in_db_wal_fts_mirror_and_backup")
        impl.symbol("dst_m2_vault_shred_update_wins_and_mobile_snapshot_invariants")
        impl.file("cloud-cf/test/contract.test.ts")
    ]
}

ael.Invariant("localhost_sec05_and_local_ipc_isolation") {
    category = "security"
    title = "SEC-05 sole localhost:<port> origin guard and owner-only LocalIpc (SEC-WIN-PIPE)"
    statement = "Daemon HTTP/WS accepts only Host localhost:<port> (rejecting 127.0.0.1 and [::1]), strict Origin, and single-use UDS/pipe ticket session cookies; LocalIpc enforces 0600 UDS or Windows first_pipe_instance + Owner-only SDDL + reject_remote_clients."
    scope = [ref.component("cli_daemon"), ref.component("ipc_client"), ref.component("desktop_gpui")]
}
impl.Bind(ref.invariant("localhost_sec05_and_local_ipc_isolation")) {
    verified_by = [
        impl.file("scripts/check-architecture.py")
        impl.file("crates/mynote-cli/tests/daemon_and_sync.rs")
        impl.file("crates/mynote-cli/tests/sec_win_pipe.rs")
        impl.file("crates/mynote-desktop/tests/stage_b.rs")
    ]
}

ael.Invariant("anti_302_and_non_destructive_cli_fuses") {
    category = "safety"
    title = "Anti-302 manual redirect guard, empty-stdin fuse, and UI-only destructive trash gate"
    statement = "All sync clients disable automatic redirects and require HTTP 200 application/json with ok === true; non-TTY empty stdin updates fail with EMPTY_STDIN_REFUSED (exit 2); CLI trash empty/expedite/confirm always fail with UI_CONFIRMATION_REQUIRED (exit 2)."
    scope = [ref.component("cli_daemon"), ref.component("mobile_pwa")]
}
impl.Bind(ref.invariant("anti_302_and_non_destructive_cli_fuses")) {
    verified_by = [
        impl.file("scripts/check-architecture.py")
        impl.file("crates/mynote-cli/tests/cli_contract.rs")
        impl.file("crates/mynote-cli/tests/daemon_and_sync.rs")
    ]
}

ael.Invariant("clipboard_physical_isolation") {
    category = "security"
    title = "Physical clipboard isolation, 4-state token least privilege, SVG ban, and OS privacy filters (SEC-09)"
    statement = "Clipboard items (MNC1 / rotatable ClipKey) never touch note ops, block_keys, MNP1 snapshots, FTS5, or mirrors; read+clip cannot write notes and clip-write cannot GET or hold SMK; image/svg+xml is rejected as image; OS password-manager clipboard hints are hard-filtered."
    scope = [
        ref.component("core")
        ref.component("store")
        ref.component("web_shared")
        ref.component("cloud_relay")
        ref.component("ios_shortcuts")
    ]
}
impl.Bind(ref.invariant("clipboard_physical_isolation")) {
    verified_by = [
        impl.symbol("strict_bitmap_whitelist_rejects_svg_on_both_encrypt_and_decrypt")
        impl.file("crates/mynote-cli/tests/clip_m4a3.rs")
        impl.file("crates/mynote-cli/tests/clip_m4b_watch.rs")
        impl.file("crates/mynote-cli/tests/sec_win_clip.rs")
        impl.file("cloud-cf/test/clip.test.ts")
        impl.file("tests/e2e/test_m4_pwa_clip_sec08_sec09.py")
    ]
}

ael.Invariant("zero_import_wasm_and_tier2_exec_ban") {
    category = "security"
    title = "Zero-import WASM dual-wasmi verification, locked-block exec refusal, and no cloud plugin sync (SEC-10)"
    statement = "Both wasmi hosts (daemon Tier 1 and desktop_gpui dedicated Tier 2 thread) reject WASM modules with any import and cap memory at 16 MiB; PluginRuntime::Exec cannot represent tier2_capable=true and returns 423/exit 5 with 0 spawns on locked blocks; .bat/.cmd launchers and cloud-synced executable plugins are forbidden."
    scope = [
        ref.component("core")
        ref.component("cli_daemon")
        ref.component("desktop_gpui")
        ref.component("wasm_plugins")
        ref.component("exec_plugins")
    ]
}
impl.Bind(ref.invariant("zero_import_wasm_and_tier2_exec_ban")) {
    verified_by = [
        impl.file("scripts/check-architecture.py")
        impl.symbol("exec_with_tier2_capable_true_is_rejected_in_toml_and_json")
        impl.symbol("path_traversal_absolute_paths_and_batch_scripts_are_rejected")
        impl.file("crates/mynote-cli/tests/m5_p2_wasm_plugins.rs")
        impl.file("crates/mynote-cli/tests/m5_p4_exec_and_reactor.rs")
        impl.file("crates/mynote-desktop/tests/stage_c.rs")
    ]
}

ael.Invariant("sanitized_declarative_rendering_and_csp") {
    category = "security"
    title = "DOMPurify HTML/SVG whitelist, zero-foreignObject Pele diagrams, and strict CSP (SEC-06)"
    statement = "Markdown and plugin views forbid raw DOM/script injection and external image auto-fetch, Pele diagrams strip foreignObject before SVG DOMPurify scrubbing, and HTML entrypoints forbid inline scripts."
    scope = [ref.component("web_shared"), ref.component("mobile_pwa")]
}
impl.Bind(ref.invariant("sanitized_declarative_rendering_and_csp")) {
    verified_by = [
        impl.file("scripts/check-architecture.py")
        impl.file("web/test/m3_render.test.ts")
        impl.file("tests/e2e/test_m3_pwa_sec06_pele_webkit.py")
    ]
}

ael.Invariant("edge_zero_wakeup_and_multitenant_do_hygiene") {
    category = "security"
    title = "Zero-wakeup edge 401/426 gates, lazy DO, category-first R2, and INV-MT-IDLE-ALARM (SEC-MT-01..03)"
    statement = "Invalid client versions (426) or space MACs (401) fail at the Worker edge with 0 DO wakeups; uninitialized DOs create 0 tables/rows/alarms; non-101 responses attach version headers without wrapping 101 WS upgrades; DO SQL loops stay <= 100 bind params; R2 keys put category before space_id (31d clip orphan rule preserved); alarms stop only when all 4 INV-MT-IDLE-ALARM conditions hold."
    scope = [ref.component("cloud_relay")]
}
impl.Bind(ref.invariant("edge_zero_wakeup_and_multitenant_do_hygiene")) {
    verified_by = [
        impl.file("scripts/check-architecture.py")
        impl.file("cloud-cf/test/version.test.ts")
        impl.file("cloud-cf/test/multitenant.test.ts")
    ]
}

ael.Invariant("gpui_two_process_isolation") {
    category = "security"
    title = "Physical two-process GPUI desktop isolation and in-memory Tier 2 formatting (D14)"
    statement = "mynote-desktop stays excluded from the headless workspace with its own Cargo.lock and toolchain, headless crates link zero GUI dependencies, mynote-desktop links zero rusqlite/mynote-store/mynote-cli dependencies, and unlocked blocks format strictly in-memory via mynote-core without calling /v1/local/format."
    scope = [ref.component("core"), ref.component("cli_daemon"), ref.component("desktop_gpui")]
}
impl.Bind(ref.invariant("gpui_two_process_isolation")) {
    verified_by = [
        impl.file("scripts/check-architecture.py")
        impl.file("crates/mynote-desktop/tests/stage_b.rs")
    ]
}

ael.Invariant("non_destructive_revocation_and_upgrade_gate") {
    category = "safety"
    title = "Differential revocation convergence, token-preserving 426 pause, and no self-lockout (SEC-MT-04)"
    statement = "Revoking the last active read-write desktop returns 409 LAST_ADMIN_DEVICE_REFUSED; desktop 401 DEVICE_REVOKED erases only device_token and halts polling while keeping 100% of local SQLite/mirrors, whereas online Mobile PWA wipes all 7 IndexedDB stores; desktop 426 preserves device_token and auto-heals after binary upgrade; mynote version never initializes mynote.db."
    scope = [ref.component("store"), ref.component("cli_daemon"), ref.component("mobile_pwa"), ref.interface("cloud_blind_relay_api")]
}
impl.Bind(ref.invariant("non_destructive_revocation_and_upgrade_gate")) {
    verified_by = [
        impl.file("crates/mynote-cli/tests/d13_version_negotiation.rs")
        impl.file("crates/mynote-cli/tests/m6_device_lifecycle.rs")
        impl.file("web/test/m6_devices.test.ts")
        impl.file("tests/e2e/test_m6_pwa_devices_revocation.py")
        impl.file("tests/e2e/test_m6_pwa_multitenant_sec_mt04.py")
    ]
}

ael.Invariant("ux_design_system_and_accessibility_parity") {
    category = "consistency"
    title = "Unified editorial paper, optical chrome, three-surface typography, and closed tactile controls (D15)"
    statement = "GPUI Desktop, Web/PWA, and Share Showcase share byte-exact 64-token parity across all 4 (EditorialWarm|QuartzCool) x (Light|Dark) palettes with WCAG AAA (>= 7.0:1) body text and WCAG AA (>= 4.5:1) UI/CTA/soft-pill/inline-code ink; GPUI shadowed surfaces stay 100% opaque with halved-sigma shadows, native .inset() curved specular rims, airy light scrim (<= 0.25), and ascending dark luminance ladder; desktop controls route exclusively through UiButton/ui_close_button/ui_segmented_*/ui_keycap (zero Button::new, zero rogue *Palette, zero raw Tailwind shadow_*, zero UI emojis across GPUI/Web/Share, zero external font CDNs) with integer rem-independent type scale (11/12/13/14/15/22px), asymmetric heading proximity (>=3x top/bottom, H4-H6>=1.0x body), proximity-grouped panels replacing 1px dividers, tnum tables, streamlined Focus Reader (TOC + metadata only, Tier 2 header redaction), offline CJK/mono stacks with text-autospace and 40ic prose measure, equal-sided 1px blockquote framing (zero border-left/border-inline-start accent bars), responsive 390px mobile share layout, pointer/not-allowed cursors, distinct Rest/Hover/Active states, titlebar prevent_default(), CJK IME yield, in-place theme/locale switch, and two-phase destructive confirmation."
    scope = [
        ref.component("core")
        ref.component("desktop_gpui")
        ref.component("web_shared")
        ref.component("mobile_pwa")
        ref.component("cloud_share")
    ]
}
impl.Bind(ref.invariant("ux_design_system_and_accessibility_parity")) {
    verified_by = [
        impl.file("scripts/check-architecture.py")
        impl.file("crates/mynote-desktop/tests/ux_contract.rs")
        impl.file("crates/mynote-desktop/tests/typography_contract.rs")
        impl.file("crates/mynote-desktop/tests/focus_mode_ux.rs")
        impl.file("evals/ux/run_ux_eval.py")
        impl.file("web/test/theme_i18n.test.ts")
        impl.file("web/test/typography_contract.test.ts")
        impl.file("crates/mynote-core/tests/share_typography.rs")
        impl.file("cloud-share/test/share.typography.test.ts")
        impl.file("tests/e2e/test_ui_pwa_webkit_geometry.py")
    ]
}

ael.Invariant("share_origin_isolation_and_blob_destruction") {
    category = "security"
    title = "Share origin isolation, MNSC E2EE config sync, CSP isolation, zero #k= in SQLite, and blob-first destruction"
    statement = "Public block share pages run on standalone cloud-share isolated from the Mobile PWA origin; ShareLedgerDO stores metadata only with zero plaintext/ciphertext blobs; #k= master keys never enter SQLite and Tier 2 blocks are sealed/re-sealed strictly in client RAM; MNSC v1 E2EE share target configs (including publish tokens) sync via SMK-sealed key_material.share_config strictly on read-write desktop tokens (excluded from keys_digest) and portable mynote-share-cfg:v1: setup codes; public HTML enforces pinned SHA-256 CSP with about:srcdoc# iframe fragment isolation and encrypted outer shells stay <html lang=\"en\">; password shares enforce PBKDF2 600k..=2M while secret_link shares accept pure HKDF kdf_iterations=0; revocation, max_views exhaustion, destroy-all, and TTL alarms physically delete Plane 3 blobs before deleting ledger rows."
    scope = [
        ref.component("core")
        ref.component("store")
        ref.component("cli_daemon")
        ref.component("desktop_gpui")
        ref.component("cloud_relay")
        ref.component("cloud_share")
    ]
}
impl.Bind(ref.invariant("share_origin_isolation_and_blob_destruction")) {
    verified_by = [
        impl.file("cloud-cf/test/share_config_sync.test.ts")
        impl.file("cloud-share/test/share.lifecycle.test.ts")
        impl.file("cloud-share/test/share.security.test.ts")
        impl.file("cloud-share/test/share.s3_storage.test.ts")
        impl.file("cloud-share/test/share.viewer.test.ts")
        impl.file("cloud-share/test/share.timezone.test.ts")
        impl.file("crates/mynote-core/tests/share_capsule_and_crypto.rs")
        impl.file("crates/mynote-core/tests/share_config_sync.rs")
        impl.file("crates/mynote-core/tests/share_markdown_and_toc.rs")
        impl.file("crates/mynote-core/tests/share_local_timezone.rs")
        impl.file("crates/mynote-cli/tests/share_lifecycle_and_drivers.rs")
        impl.file("crates/mynote-cli/tests/share_config_e2ee_sync.rs")
        impl.file("crates/mynote-desktop/tests/share_ui_contract.rs")
        impl.file("crates/mynote-desktop/tests/share_entry_and_setup_ux.rs")
    ]
}

# ==============================================================================
# 5. Architectural Decisions & Negative Knowledge (D1-D15 Rejected Alternatives)
# ==============================================================================

ael.Decision("d1_d8_readonly_mobile_and_isolated_clipboard") {
    title = "Read-only mobile notes plus physically isolated M4 clipboard channel (D1', D7, D8/D8')"
    statement = "Mobile clients remain strictly read-only for notes (bootstrapped via MNP1 snapshot + tail ops, RAM-only Argon2id (32768, 2, 1) Vault unlock) while sharing text and bitmaps through an isolated ClipKey/MNC1 channel (cloud 1,000 items / 30d / 5 GiB R2 streaming guard, unbounded desktop archive)."
    rationale = "Prevents mobile storage eviction or compromised phone tokens from ever corrupting or deleting note history, while avoiding DO 30-day PITR exposure for large images via direct R2 streaming and rotatable ClipKey."
    rejected_alternatives = {
        "mobile_note_writes_and_cm6" = "Adds mobile outbox, multi-leaf merge UI, and storage-eviction data-loss hazards on phones."
        "do_sqlite_ephemeral_clips" = "Writing supposedly ephemeral clips to DO SQLite silently retains them for 30 days under Cloudflare DO PITR (F-06)."
        "read_write_token_for_phone_clip" = "Violates least privilege by granting mobile tokens note-push and key-shred powers instead of scoped read+clip / clip-write."
    }
    governs = [ref.component("core"), ref.component("mobile_pwa"), ref.component("cloud_relay"), ref.component("ios_shortcuts")]
}

ael.Decision("d2_per_entity_bdek_and_unified_24_word_recovery") {
    title = "Day-1 per-entity BDEK, 2P-Set key table, and single 24-word recovery bundle (D2', D4)"
    statement = "Every block and buffer encrypts under its own random BDEK stored in an independent 2P-Set key table; deletion acts strictly on keys after server-enforced grace (~37d upper bound) while op ciphertexts stay append-only forever on Workers Paid + R2; a single 24-word mnemonic unseals all retained SMK generations, VKEK, and Ed25519 space ownership."
    rationale = "Decouples durability (append-only ciphertexts) from bounded erasability (key shred) without multi-recovery-code user lockouts or DO sliding-window GC data loss."
    rejected_alternatives = {
        "purge_op_ids_or_do_sliding_gc" = "Mutating or garbage-collecting op logs risks irreversible silent data wipe on sync bugs."
        "mutable_vault_keys_or_second_recovery_phrase" = "Mutable key rows cause key_seq races, and a separate Vault recovery phrase doubles key-loss probability (F-04, F-05)."
        "cloud_v1_archive_http_routes" = "Exposing R2 archive download/delete routes to device tokens widens blast radius; extreme dual-loss recovery downloads R2 archives offline."
    }
    governs = [ref.component("core"), ref.component("store"), ref.component("cloud_relay"), ref.interface("aead_wire_envelopes")]
}

ael.Decision("d3_path_gamma_full_payload_dag") {
    title = "Path-gamma full-payload multi-leaf DAG without CRDTs or Lock-Wins (D3)"
    statement = "Each op carries full compressed ciphertext payload over an explicit parent_op_ids DAG; concurrent edits surface side-by-side maximal leaves ordered by HLC without rejecting skewed clocks, and any live Tier 2 leaf forces locked rendering without discarding concurrent Tier 1 leaves."
    rationale = "Scratchpad blocks are small; full-payload ops eliminate delta-chain corruption and character-CRDT interleaving complexity under the < 3,000 LOC sync core budget."
    rejected_alternatives = {
        "span_patch_or_loro_yjs_crdt" = "Delta chains break under intermediate key shred, and rich CRDT engines blow past WASM size and single-maintainer complexity budgets (F-02)."
        "hlc_skew_rejection_or_lock_wins_drop" = "Rejecting skewed clocks strands offline edits, and Lock-Wins silently drops concurrent plaintext work (F-03)."
        "fractional_index_rebalancing" = "Global position rebalancing triggers O(N) write amplification and spurious conflicts across offline peers (F-18)."
    }
    governs = [ref.component("core")]
}

ael.Decision("d5_d9_single_binary_localhost_and_windows_parity") {
    title = "Unified CLI + localhost daemon across macOS, Linux, and Windows without Tauri (D5'/D5'', D9)"
    statement = "All three desktop platforms share one native headless mynote CLI/daemon binary serving SEC-05 http://localhost:<port> REST/WS over 0600 UDS or Windows Owner-SDDL Named Pipe to the isolated native GPUI mynote-desktop client."
    rationale = "Eliminates Tauri custom-protocol auth branches and multi-megabyte WebView wrapper toolchains while preserving 5-8 ms macOS hotkey toggle and hardened Windows Job Object / DACL isolation."
    rejected_alternatives = {
        "tauri_shell_or_127_0_0_1_host" = "Tauri custom origins bifurcate SEC-05 cookie/CSP auth, and allowing 127.0.0.1 splits cookies while weakening DNS-rebinding defenses."
        "windows_cmd_bat_wrappers" = "Launching .bat/.cmd via cmd.exe enables CVE-2024-24576 argument injection and orphans grandchild processes."
    }
    governs = [ref.component("cli_daemon"), ref.component("store")]
}

ael.Decision("d6_d13_deterministic_gates_and_out_of_process_upgrades") {
    title = "Deterministic Plane-A gates, stdio-only notebook MCP, and verified out-of-process upgrades (D6, ADR-08, D13)"
    statement = "Agents integrate via local CLI --json + compact SKILL.md or optional stdio-only notebook MCP ('mynote mcp', excluding clipboard, Tier 2 Vault decrypt, and HTTP/SSE listeners); CI relies exclusively on deterministic proptest/DST/workerd/golden/Playwright gates with immutable evals/; versions piggyback on existing /v1/* headers and upgrade explicitly out-of-process via package managers, 'mynote upgrade', or Desktop UI session-bound confirm_nonce-gated detached launchers executing SHA256SUMS-verified (and compile-time-pinned Ed25519-verified when configured) release scripts, refusing package-manager-owned paths."
    rationale = "Background silent self-updaters and in-process binary self-rewriting break root-owned package installs and turn relay compromise into silent remote code execution, whereas user-confirmed detached out-of-process upgrades preserve security boundaries and multi-binary consistency."
    rejected_alternatives = {
        "in_app_silent_self_update_or_github_polling" = "Background binary self-rewriting breaks root-owned package installs and creates a remote code execution vector (F-14)."
        "http_sse_or_cloud_mcp_server" = "Exposing HTTP/SSE or cloud MCP widens localhost SEC-05 / blind-relay attack surface; only local stdio notebook MCP ('mynote mcp') is allowed."
        "llm_judge_or_statistical_ci_gates" = "Non-deterministic model opinions cannot guard wire or durability invariants; archived under evals/archive/."
    }
    governs = [ref.component("cli_daemon"), ref.component("cloud_relay"), ref.interface("cli_json_and_agent_contract")]
}

ael.Decision("d10_d12_dual_host_zero_import_plugins") {
    title = "Zero-import Core WASM + Tier-1-only exec plugins with declarative views (D10, D12)"
    statement = "Pure compute plugins compile to zero-import Core WASM running in daemon wasmi (Tier 1) and desktop_gpui dedicated-thread wasmi (Tier 2), external tooling plugins run as Tier-1-only OS subprocesses via MYNOTE_BIN, UI renders only 6 sanitized PluginResult primitives, and plugin secrets live exclusively in OS credential stores."
    rationale = "Preserves zero Tier 2 plaintext in the daemon, 0 LOC cloud relay churn, 0 B Mobile PWA WASM growth, and strict process isolation without bundling Node/Python or allowing arbitrary DOM/JS execution."
    rejected_alternatives = {
        "obsidian_dom_js_injection_or_cloud_plugin_sync" = "Arbitrary script injection defeats SEC-03 isolation, and syncing executable plugins turns single-device or relay compromise into cross-desktop RCE."
        "wasi_preview2_wit_or_exec_on_locked_blocks" = "WASI Preview 2 pulls ambient host capability tables into zero-import compute sandboxes, and passing unlocked Vault blocks to exec subprocesses leaks Tier 2 plaintext outside client RAM."
    }
    governs = [
        ref.component("core")
        ref.component("cli_daemon")
        ref.component("desktop_gpui")
        ref.component("wasm_plugins")
        ref.component("exec_plugins")
    ]
}

ael.Decision("d11_controlled_accountless_multitenancy") {
    title = "Accountless per-space lazy DO routing and offline invite codes (D11)"
    statement = "A single SPACE_MASTER_SECRET derives edge routing MACs (K_route) and offline invite signatures (K_invite) via HKDF with zero KV/D1 directory, regex-parsed self-routing tokens, category-first R2 prefixes, in-memory Ed25519 recovery challenges, and operator-only invite issuance."
    rationale = "Supports 5-50 physically isolated invited spaces within the <= 1,250 LOC Worker budget and 0 B PWA WASM delta while preventing zombie DO billing amplification."
    rejected_alternatives = {
        "central_kv_d1_directory_or_public_signup" = "Introduces account/password liability, extra Cloudflare bindings, and per-request routing lookups."
        "underscore_split_token_parsing_or_sqlite_challenges" = "Bare split('_') corrupts sp_ tokens, and persisting unauthenticated recovery challenges to DO SQLite enables row-write billing attacks (F-MT-03, F-MT-07)."
        "space_first_r2_prefix_or_8d_clip_rule" = "Placing space_id before R2 category breaks shared static lifecycle prefixes, and shortening clip orphan cleanup to 8d silently deletes primary-space 30d blobs (F-MT-05)."
    }
    governs = [ref.component("core"), ref.component("store"), ref.component("cloud_relay"), ref.component("cloud_admin")]
}

ael.Decision("d14_gpui_desktop_two_process_isolation_and_parallel_rollout") {
    title = "Two-process GPUI desktop workbench with shared core VaultSession after desktop_web retirement (D14)"
    statement = "mynote-desktop runs as an independent native GPUI binary physically isolated from the headless mynote CLI/Daemon process, sharing mynote-core::vault::VaultSession and mynote-ipc-client, executing the 4-step synchronous hide/lock atomic sequence and dedicated-thread zero-import wasmi Tier 2 plugins; legacy desktop_web, EmbeddedWebAssets, and mynote open --web have been retired after the parallel observation release cycle."
    rationale = "Eliminates WebContent browser memory overhead and unifies macOS/Windows/Linux desktop UX without merging GUI dependencies into the headless CLI, without exposing VKEK to Daemon/exec hosts, and without impacting Mobile Read-Only PWA."
    rejected_alternatives = {
        "merge_gui_into_cli_single_binary" = "Merging GPUI into mynote-cli would pull graphics toolchains into headless CLI installs and place unlocked VKEK in the same address space as SQLite and exec plugin parents."
        "retain_legacy_embedded_desktop_web_indefinitely" = "Keeping EmbeddedWebAssets, rust-embed, and desktop_web after the v0.7.13 parallel rollout duplicates UI maintenance and bloats headless mynote binaries."
    }
    governs = [ref.component("core"), ref.component("ipc_client"), ref.component("cli_daemon"), ref.component("desktop_gpui")]
}

ael.Decision("d15_editorial_paper_and_optical_chrome_ux") {
    title = "Paper for content, optical chrome for controls, closed semantic actions, and calm security-legible UX (D15)"
    statement = "Content blocks stay calm, high-contrast, 100% opaque paper/obsidian cards while floating chrome (topbar, popovers, command palette, modals, segmented lens) conveys depth via concentric radii, native .inset() curved specular rims, and halved-sigma elevation shadows; all desktop actions converge on one closed UiButton/ActionTone/ControlSize contract with byte-exact 4-palette GPUI/Web parity, WCAG 2.1 AA/AAA legibility, keyboard-first CJK-IME-safe editing, and deliberate friction for irreversible actions."
    rationale = "Prevents ad-hoc button/palette proliferation, GPUI shadow grey-haze and bleed-through, cursor/press drift, emoji visual noise, and silent data loss across long-session editing without coupling CI to non-deterministic visual model scoring."
    rejected_alternatives = {
        "full_card_frosted_glass_or_translucent_shadowed_surfaces" = "Translucent content cards degrade reading contrast and let GPUI drop shadows bleed through element interiors."
        "adhoc_buttons_and_divergent_local_palettes" = "Mixing gpui-component Button::new, bare text links, and local PanelPalette/PluginPalette structs breaks contrast hierarchy, pointer cursors, and dark-mode elevation."
        "raw_tailwind_gpui_shadows_and_emoji_ui_chrome" = "Unhalved Tailwind blur creates 2x grey wash because GPUI blur_radius is Gaussian sigma (CSS/2), and platform emojis clash with editorial typography."
        "ime_hijacking_or_remount_on_theme_switch" = "Intercepting keys during CJK IME composition corrupts input, and remounting editors on theme/locale toggle drops drafts and RAM Vault state."
        "single_click_permanent_delete_or_non_deterministic_ci_visual_judge" = "Single-click destructive actions risk irreversible note loss, and stochastic visual model gates violate D6 deterministic CI (fresh-context screenshot rubric stays on-demand in evals/ux/ux_principles.json)."
        "left_accent_bars_and_optimize_legibility" = "Thick border-left/border-inline-start emphasis bars break equal-sided paper framing, and text-rendering: optimizeLegibility hurts body-prose rendering performance across platforms."
        "fractional_rem_sizes_and_artificial_dividers" = "Fractional Tailwind rem text steps blur crisp desktop glyphs and 1px section dividers add clutter compared to integer px scales and asymmetric proximity spacing."
    }
    governs = [
        ref.component("core")
        ref.component("desktop_gpui")
        ref.component("web_shared")
        ref.component("mobile_pwa")
        ref.component("cloud_share")
    ]
}

ael.Decision("d16_three_plane_cloudflare_block_sharing") {
    title = "3-plane Cloudflare-first block sharing isolated from cloud-cf sync relay (D16)"
    statement = "Splits block sharing into Plane 1 Presentation (cloud-share Worker pinned SHA-256 CSP Editorial Paper shell + about:srcdoc# fragment isolation + local-timezone timestamps + <html lang=\"en\"> outer encrypted shell + WebCrypto decryption), Plane 2 Link/Lifecycle Persistence (metadata-only ShareLedgerDO SQLite Durable Object with TTL alarms and destroy-all), and Plane 3 File Persistence (pluggable private BlobStore supporting Cloudflare R2 binding and standard S3 SigV4), with explicit same-URL revision re-sync, MNSC v1 read-write-only E2EE share target config sync on /v1/keys, and blob-first physical destruction."
    rationale = "Preserves cloud-cf <= 1,250 LOC budget and prevents public share HTML from sharing an origin with Mobile Read-Only PWA IndexedDB while allowing private R2 or any S3-compatible bucket without public ACLs or CORS and synchronizing share publish tokens strictly to read-write desktops."
    rejected_alternatives = {
        "merging_into_cloud_cf_pwa_origin" = "Breaches cloud-cf LOC budget and exposes Mobile PWA IndexedDB to same-origin share HTML risk."
        "client_side_multi_cloud_static_dump" = "Pushes WebDAV/PicList/local-dir fallback complexity onto clients without server-enforced TTL, rate-limiting, or physical destroy-all."
        "storing_ciphertext_in_do_sqlite" = "Inflates DO SQLite storage and couples large share blobs to DO PITR retention instead of immediate R2/S3 physical deletion."
        "unencrypted_or_mobile_exposed_share_publish_tokens" = "Exposing publish tokens to plaintext relays or read/read+clip mobile tokens violates least privilege; MNSC v1 seals configs under SMK exclusively for read-write desktop tokens and excludes them from keys_digest."
    }
    governs = [
        ref.component("core")
        ref.component("store")
        ref.component("cli_daemon")
        ref.component("desktop_gpui")
        ref.component("cloud_relay")
        ref.component("cloud_share")
    ]
}
