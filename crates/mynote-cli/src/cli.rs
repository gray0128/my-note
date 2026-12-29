//! Clap CLI command tree.

use crate::help::{
    ADD_AFTER_HELP, BLOCK_AFTER_HELP, CLIP_AFTER_HELP, EXT_AFTER_HELP, FORMAT_AFTER_HELP, MCP_AFTER_HELP,
    SPACE_AFTER_HELP, TOP_LEVEL_HELP, TRASH_AFTER_HELP, WATCH_AFTER_HELP,
};
use clap::{Args, CommandFactory, Parser, Subcommand};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "mynote",
    version,
    about = "Local-first block scratchpad with E2EE sync & formatting",
    override_help = TOP_LEVEL_HELP,
    disable_help_subcommand = true,
    propagate_version = true
)]
pub struct Cli {
    /// Structured JSON output envelope {ok, data, error, meta}
    #[arg(long, global = true)]
    pub json: bool,

    /// Line-delimited JSON stream for list/search/trash/history
    #[arg(long, global = true)]
    pub jsonl: bool,

    /// Suppress non-data stderr notices
    #[arg(short, long, global = true)]
    pub quiet: bool,

    /// Never prompt; fail fast with exit code 2 or 5
    #[arg(long, global = true)]
    pub non_interactive: bool,

    /// Override local data directory (defaults to MYNOTE_DATA_DIR or ~/.local/share/mynote)
    #[arg(long, global = true, value_name = "PATH")]
    pub data_dir: Option<PathBuf>,

    /// Actor tag recorded in op metadata (defaults to MYNOTE_ACTOR or "human")
    #[arg(long, global = true, value_name = "ACTOR")]
    pub actor: Option<String>,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Create a new block (supports stdin pipe & --format)
    #[command(after_help = ADD_AFTER_HELP)]
    Add(AddArgs),

    /// List recent active blocks (summary-first, token-budget safe)
    Ls(LsArgs),

    /// Full-text search across unlocked active blocks (FTS5)
    Search(SearchArgs),

    /// Stream live note block & clipboard events over LocalIpc as NDJSON (--jsonl)
    #[command(after_help = WATCH_AFTER_HELP)]
    Watch(WatchArgs),

    /// Read, update, append, move, resolve, history, revert, or delete (to trash) a block
    #[command(after_help = BLOCK_AFTER_HELP)]
    Block {
        #[command(subcommand)]
        action: BlockCommand,
    },

    /// List, create, rename, move, or delete buffers
    Buf {
        #[command(subcommand)]
        action: BufCommand,
    },

    /// List or restore blocks in the recycle bin
    #[command(after_help = TRASH_AFTER_HELP)]
    Trash {
        #[command(subcommand)]
        action: TrashCommand,
    },

    /// Format a block in-place or act as a pure stdin->stdout filter
    #[command(after_help = FORMAT_AFTER_HELP)]
    Format(FormatArgs),

    /// List or execute local zero-import WASM / external plugins (M5-P2)
    #[command(after_help = EXT_AFTER_HELP)]
    Ext {
        #[command(subcommand)]
        action: ExtCommand,
    },

    /// Import notes from external tools (Heynote ∞∞∞ migration)
    Import {
        #[command(subcommand)]
        source: ImportCommand,
    },

    /// Inspect sync status or explicitly trigger push/pull
    Sync {
        #[command(subcommand)]
        action: SyncCommand,
    },

    /// Lock/unlock sensitive Tier 2 blocks (TTY required)
    Vault {
        #[command(subcommand)]
        action: VaultCommand,
    },

    /// Manage device pairing, refresh codes, listing, and revocation
    Device {
        #[command(subcommand)]
        action: DeviceCommand,
    },

    /// Create an invited cloud space, recover a space via 24 words + locator, or inspect space info
    #[command(after_help = SPACE_AFTER_HELP)]
    Space {
        #[command(subcommand)]
        action: SpaceCommand,
    },

    /// Rotate SMK generation or unlock synced keyring with 24 recovery words
    Keyring {
        #[command(subcommand)]
        action: KeyringCommand,
    },

    /// Show recovery bundle (first init) or run offline recovery drill
    Recovery {
        #[command(subcommand)]
        action: RecoveryCommand,
    },

    /// Pure offline disaster recovery from local R2 archive directory (--from-archive)
    Restore(RestoreArgs),

    /// Independent encrypted text & bitmap clipboard channel (cloud 1,000 items / 30d / 5 GiB; unbounded desktop archive)
    #[command(after_help = CLIP_AFTER_HELP)]
    Clip {
        #[command(subcommand)]
        action: ClipCommand,
    },

    /// Create, list, inspect, revoke, and configure block shares
    Share {
        #[command(subcommand)]
        action: ShareCommand,
    },

    /// Run the local desktop HTTP/WS/UDS daemon and background sync
    Daemon(DaemonArgs),

    /// Run a local stdio JSON-RPC 2.0 MCP server for notebook read/write tools
    #[command(after_help = MCP_AFTER_HELP)]
    Mcp,

    /// Open the native GPUI desktop UI
    Open(OpenArgs),

    /// Inspect CLI, running daemon, and cloud relay version status
    Version,

    /// Check or run an explicit SHA-256/Ed25519 verified out-of-process upgrade
    #[command(disable_version_flag = true)]
    Upgrade(UpgradeArgs),

    /// Deep offline help topics: agent, formatting, conflict, locking, upgrade
    Help {
        /// Topic name (agent, formatting, conflict, locking, upgrade) or subcommand name
        topic: Option<String>,
    },
}

#[derive(Debug, Default, Args)]
pub struct OpenArgs {}

#[derive(Debug, Default, Args)]
pub struct UpgradeArgs {
    /// Inspect install management, verification mode, and available version without mutating
    #[arg(long)]
    pub check: bool,

    /// Print the latest upgrade job status recorded in upgrade-status.json
    #[arg(long)]
    pub status: bool,

    /// Target release tag (e.g. v0.7.17); resolves latest when omitted
    #[arg(long, value_name = "TAG")]
    pub version: Option<String>,

    /// Override release base URL (https:// or loopback http:// only)
    #[arg(long, value_name = "URL")]
    pub base_url: Option<String>,

    /// Override target binary directory
    #[arg(long, value_name = "PATH")]
    pub bin_dir: Option<PathBuf>,

    /// Install or update /Applications/MyNote.app on macOS Apple Silicon
    #[arg(long)]
    pub with_macos_app: bool,

    /// Skip restarting loaded daemon service after binary replacement
    #[arg(long)]
    pub no_service_restart: bool,

    /// Resolve and print upgrade plan without downloading or modifying local files
    #[arg(long)]
    pub dry_run: bool,

    /// Allow reinstalling the same version or downgrading to an older release
    #[arg(long)]
    pub force: bool,

    /// Skip interactive confirmation prompt
    #[arg(short = 'y', long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct DaemonArgs {
    /// Loopback port for http://localhost:<port> (default: 19876)
    #[arg(long, default_value_t = 19876)]
    pub port: u16,

    /// Disable background cloud sync loop (local-only mode)
    #[arg(long)]
    pub no_cloud_sync: bool,
}

#[derive(Debug, Args)]
pub struct AddArgs {
    /// Text content (reads stdin when omitted)
    pub text: Option<String>,

    /// Target buffer name or ULID (default: "scratch")
    #[arg(long, default_value = "scratch")]
    pub buf: String,

    /// Language tag (auto-detected for JSON/SQL/Markdown or "text" when omitted)
    #[arg(long)]
    pub lang: Option<String>,

    /// Format input before writing (fails with exit 7 and zero writes on syntax error)
    #[arg(long)]
    pub format: bool,

    /// Insert immediately after the given block ID
    #[arg(long, value_name = "BLOCK_ID")]
    pub after: Option<String>,

    /// Client idempotency key (replay returns original block_id/op_id with idempotent_replay: true)
    #[arg(long, value_name = "KEY")]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Args)]
pub struct LsArgs {
    /// Filter by buffer name or ULID
    #[arg(long)]
    pub buf: Option<String>,

    /// Maximum number of blocks to return
    #[arg(long, default_value_t = 20)]
    pub limit: usize,
}

#[derive(Debug, Args)]
pub struct SearchArgs {
    /// SQLite FTS5 query string
    pub query: String,

    /// Filter by buffer name or ULID
    #[arg(long)]
    pub buf: Option<String>,

    /// Maximum number of results to return
    #[arg(long, default_value_t = 20)]
    pub limit: usize,
}

#[derive(Debug, Args)]
pub struct WatchArgs {
    /// Filter block.saved events by buffer name or 26-char ULID
    #[arg(long, value_name = "BUF")]
    pub buf: Option<String>,

    /// Also stream clip.received and clip.ephemeral clipboard events
    #[arg(long)]
    pub clip: bool,

    /// Exit cleanly with code 0 after emitting N matching events
    #[arg(long, value_name = "N")]
    pub max_events: Option<usize>,
}

#[derive(Debug, Subcommand)]
pub enum BlockCommand {
    /// Read full details or raw bytes of a single block
    Get {
        /// Target block ULID
        id: String,

        /// Emit exact display content bytes to stdout with no trailing decorations
        #[arg(long)]
        raw: bool,

        /// Truncate displayed content to at most N Unicode scalar values
        #[arg(long, value_name = "N")]
        max_chars: Option<usize>,

        /// Interactively decrypt a locked Tier 2 block (requires real /dev/tty)
        #[arg(long)]
        decrypt: bool,
    },

    /// Replace block content (also used to merge multi-leaf conflicts)
    Update {
        /// Target block ULID
        id: String,

        /// New block text (reads stdin when omitted)
        text: Option<String>,

        /// Expected current head op_id (repeatable; must equal full leaf set)
        #[arg(long = "expected-head", value_name = "OP_ID")]
        expected_heads: Vec<String>,

        /// Bypass expected-head check in interactive TTY only (refused non-TTY)
        #[arg(long)]
        force: bool,

        /// Explicitly allow writing 0-byte content over a non-empty block
        #[arg(long)]
        allow_empty: bool,
    },

    /// Append text to a single-leaf block
    Append {
        /// Target block ULID
        id: String,

        /// Text to append (reads stdin when omitted)
        text: Option<String>,

        /// Optional expected head op_id for optimistic concurrency
        #[arg(long = "expected-head", value_name = "OP_ID")]
        expected_heads: Vec<String>,
    },

    /// Move block across buffers, reorder position, or update language metadata (LWW)
    Move {
        /// Target block ULID
        id: String,

        /// Destination buffer name or ULID
        #[arg(long, value_name = "BUF")]
        to_buf: Option<String>,

        /// Place after this block ID
        #[arg(long, value_name = "BLOCK_ID")]
        after: Option<String>,

        /// Place before this block ID
        #[arg(long, value_name = "BLOCK_ID")]
        before: Option<String>,

        /// Update language tag
        #[arg(long)]
        lang: Option<String>,
    },

    /// Alias of 'block update' for merging multi-leaf conflicts (supports --keep <op_id>)
    Resolve {
        /// Target block ULID
        id: String,

        /// Merged text (reads stdin when omitted unless --keep is given)
        text: Option<String>,

        /// Expected current head op_ids (repeatable; must equal full leaf set)
        #[arg(long = "expected-head", value_name = "OP_ID")]
        expected_heads: Vec<String>,

        /// Keep the exact content of an existing unlocked leaf op_id
        #[arg(long, value_name = "OP_ID")]
        keep: Option<String>,

        /// Bypass expected-head check in interactive TTY only
        #[arg(long)]
        force: bool,

        /// Explicitly allow empty merged content
        #[arg(long)]
        allow_empty: bool,
    },

    /// List historical full-payload op metadata for a block
    History {
        /// Target block ULID
        id: String,

        /// Maximum history entries to show
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },

    /// Write a new UPDATE reverting a single-leaf block to a previous version
    Revert {
        /// Target block ULID
        id: String,

        /// Revert to the exact content of this op_id
        #[arg(long, value_name = "OP_ID")]
        to_op: Option<String>,

        /// Revert to the latest version not authored by this actor
        #[arg(long, value_name = "ACTOR")]
        undo_actor: Option<String>,

        /// Validate and preview the revert target without modifying the database
        #[arg(long)]
        dry_run: bool,
    },

    /// Move a block into the recycle bin (soft delete only; recoverable via 'trash restore')
    Delete {
        /// Target block ULID
        id: String,

        /// Optional expected head op_ids (repeatable)
        #[arg(long = "expected-head", value_name = "OP_ID")]
        expected_heads: Vec<String>,

        /// Validate and preview deletion without modifying the database
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum BufCommand {
    /// List active buffers in fractional-index order
    Ls,

    /// Create a new buffer
    Create {
        /// Buffer display name
        name: String,

        /// Insert after this buffer name or ULID
        #[arg(long, value_name = "BUF")]
        after: Option<String>,
    },

    /// Rename an existing buffer
    Rename {
        /// Buffer name or ULID
        buf: String,

        /// New display name
        new_name: String,
    },

    /// Reorder a buffer relative to another buffer
    Move {
        /// Buffer name or ULID
        buf: String,

        /// Place after this buffer name or ULID
        #[arg(long, value_name = "BUF")]
        after: Option<String>,

        /// Place before this buffer name or ULID
        #[arg(long, value_name = "BUF")]
        before: Option<String>,
    },

    /// Soft-delete a buffer and its active blocks into trash
    Delete {
        /// Buffer name or ULID
        buf: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum TrashCommand {
    /// List all trashed (unshredded) blocks across devices
    Ls,

    /// Restore a block from the recycle bin back to its buffer
    Restore {
        /// Trashed block ULID
        id: String,

        /// Preview restoration without modifying the database
        #[arg(long)]
        dry_run: bool,
    },

    /// Desktop UI only — always returns UI_CONFIRMATION_REQUIRED (exit 2)
    Empty,

    /// Desktop UI only — always returns UI_CONFIRMATION_REQUIRED (exit 2)
    Expedite {
        /// Optional block ID
        id: Option<String>,
    },

    /// Desktop UI only — always returns UI_CONFIRMATION_REQUIRED (exit 2)
    Confirm {
        /// Optional block ID
        id: Option<String>,
    },
}

#[derive(Debug, Args)]
pub struct FormatArgs {
    /// Optional block ULID to format in-place (omit to filter stdin -> stdout)
    pub id: Option<String>,

    /// Language tag (required for stdin mode unless implied by --action)
    #[arg(long)]
    pub lang: Option<String>,

    /// Transform action (unescape-json, compact, to-yaml, to-toml, to-json, jwt-decode, ...)
    #[arg(long)]
    pub action: Option<String>,

    /// Expected head op_id when formatting a block in-place
    #[arg(long = "expected-head", value_name = "OP_ID")]
    pub expected_heads: Vec<String>,
}

#[derive(Debug, Subcommand)]
pub enum ExtCommand {
    /// List installed plugins and validation diagnostics
    Ls,

    /// Inspect plugin docs, actions, languages, and options
    Info {
        /// Installed plugin ID (matches ^[a-z0-9][a-z0-9_-]{1,39}$)
        plugin_id: String,
    },

    /// Validate and install a local plugin directory
    Install {
        /// Local directory containing plugin.toml and runtime files
        path: PathBuf,

        /// Overwrite an existing installed plugin with the same ID
        #[arg(long)]
        force: bool,
    },

    /// Uninstall a plugin directory (optional --purge-config)
    #[command(alias = "rm")]
    Uninstall {
        /// Installed plugin ID (matches ^[a-z0-9][a-z0-9_-]{1,39}$)
        plugin_id: String,

        /// Also delete persisted options in plugin_options.json and OS credential store secrets
        #[arg(long)]
        purge_config: bool,
    },

    /// Execute a plugin action on a block, stdin, or standalone
    Run {
        /// Installed plugin ID (matches ^[a-z0-9][a-z0-9_-]{1,39}$)
        plugin_id: String,

        /// Optional contribution action/command/transform/inspector ID
        action_id: Option<String>,

        /// Explicit command/action ID alias (same as positional [ACTION_ID])
        #[arg(long = "command", alias = "action", value_name = "ID")]
        command: Option<String>,

        /// Optional explicit capability slot: transform, command, or inspector
        #[arg(long, value_name = "SLOT")]
        slot: Option<String>,

        /// Target Tier 1 block ULID (locked Tier 2 blocks exit 5 BLOCK_LOCKED)
        #[arg(long, value_name = "BLOCK_ID", conflicts_with = "stdin")]
        block: Option<String>,

        /// Read UTF-8 input content from stdin
        #[arg(long)]
        stdin: bool,

        /// Override input language tag (defaults to block lang or "text")
        #[arg(long, value_name = "LANG")]
        lang: Option<String>,

        /// Expected current head op_id(s) when mutating --block (auto-populated on single-leaf blocks when omitted)
        #[arg(long = "expected-head", value_name = "OP_ID")]
        expected_heads: Vec<String>,

        /// Pass key=value option/argument to the plugin (repeatable)
        #[arg(long = "arg", value_name = "KEY=VAL")]
        args: Vec<String>,
    },

    /// Inspect or update persistent plugin options and OS credential store secrets
    Config {
        /// Installed plugin ID (matches ^[a-z0-9][a-z0-9_-]{1,39}$)
        plugin_id: String,

        /// Set a non-secret option (KEY=VAL, repeatable; rejected for secret options)
        #[arg(long = "set", value_name = "KEY=VAL")]
        set: Vec<String>,

        /// Store a secret option in the OS credential store (reads /dev/tty or piped stdin)
        #[arg(long = "set-secret", value_name = "KEY")]
        set_secret: Option<String>,

        /// Reset a non-secret option to manifest default or delete a stored secret (repeatable)
        #[arg(long = "unset", value_name = "KEY")]
        unset: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum ImportCommand {
    /// Import a Heynote .txt buffer file or directory of .txt buffers
    Heynote {
        /// Path to Heynote .txt file or directory
        path: PathBuf,

        /// Override destination buffer name (single-file mode)
        #[arg(long)]
        buf: Option<String>,

        /// Parse and report block counts without writing to the database
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum SyncCommand {
    /// Inspect local sync state, key liveness self-check, and trash summary
    Status,

    /// Explicitly push pending ops to configured Cloudflare relay (exits 6 if offline)
    Push,

    /// Explicitly pull ops and key table from configured Cloudflare relay (exits 6 if offline)
    Pull,
}

#[derive(Debug, Subcommand)]
pub enum VaultCommand {
    /// Initialize Tier 2 Vault VKEK with Argon2id passphrase and 24-word recovery backup (TTY required)
    Init,
    /// Lock an active block into Tier 2 Vault (TTY required)
    Lock {
        id: String,
        #[arg(long)]
        hint: Option<String>,
        #[arg(long = "expected-head", value_name = "OP_ID")]
        expected_heads: Vec<String>,
    },
    /// Unlock a Tier 2 Vault block back to Tier 1 (TTY required)
    Unlock {
        id: String,
        #[arg(long)]
        shred_old_key: bool,
        #[arg(long = "expected-head", value_name = "OP_ID")]
        expected_heads: Vec<String>,
    },
    /// Change Vault passphrase (use --recover to reset via 24-word recovery bundle; TTY required)
    Passwd {
        #[arg(long)]
        recover: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum DeviceCommand {
    /// Bootstrap first desktop device with BOOTSTRAP_TOKEN (TTY required)
    Bootstrap {
        #[arg(long)]
        url: String,
        #[arg(long)]
        revoke_existing: bool,
    },
    /// Generate a 10-minute one-time pairing ticket for a new device (TTY required)
    Add {
        #[arg(long)]
        name: String,
        /// Token scope: read, read+clip, clip-write, or read-write
        #[arg(long, default_value = "read-write")]
        scope: String,
    },
    /// Generate a 10-minute one-time SMK refresh code for an existing device (TTY required)
    Refresh { device_id: String },
    /// Claim a pairing or refresh code on this device (TTY required)
    Claim,
    /// List registered devices
    Ls,
    /// Revoke a registered device or cancel an unclaimed pairing ticket
    Revoke {
        device_id: String,
        /// Explicitly confirm revoking this current device when another active read-write desktop exists
        #[arg(long)]
        confirm_self: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum KeyringCommand {
    /// Append a new SMK generation and re-wrap active key records (TTY required)
    Rotate,
    /// Unseal missing SMK generations from synced keyring using 24 recovery words (TTY required)
    Unlock,
}

#[derive(Debug, Subcommand)]
pub enum RecoveryCommand {
    /// Display 24-word recovery bundle during initial bootstrap session (TTY required)
    Show,
    /// Offline read-only verification that 24 words unseal all SMK generations (TTY required)
    Drill,
}

#[derive(Debug, Subcommand)]
pub enum ClipCommand {
    /// Push text or bitmap image (from system clipboard, --stdin, --text, or --file)
    Push {
        /// Read UTF-8 text from stdin
        #[arg(long)]
        stdin: bool,

        /// Explicit UTF-8 text to push
        #[arg(long, value_name = "STR")]
        text: Option<String>,

        /// Bitmap image file (png/jpeg/webp/gif <= 10 MiB; SVG rejected)
        #[arg(long, value_name = "PATH")]
        file: Option<PathBuf>,

        /// Zero-DB pure-memory WS direct push to online desktop (<= 256 KiB text; exits 6 NO_ONLINE_DESKTOP if none online)
        #[arg(long)]
        ephemeral: bool,

        /// Explicitly wait for cloud relay acknowledgment (exits 6 if offline)
        #[arg(long)]
        wait_sync: bool,
    },

    /// Pull the latest or specified clip item from the encrypted clipboard channel
    Pull {
        /// Target clip ULID (defaults to latest item)
        clip_id: Option<String>,

        /// Apply pulled payload to the local system clipboard (captures undo slot & sets echo-guard marker)
        #[arg(long)]
        apply: bool,

        /// Emit exact raw payload bytes to stdout with no trailing decorations
        #[arg(long)]
        raw: bool,

        /// Write pulled payload bytes to a local file path
        #[arg(long, value_name = "PATH")]
        out: Option<PathBuf>,
    },

    /// List clipboard history summaries (paginated & searchable over unbounded desktop archive)
    History {
        /// Maximum items to return per page (1..=1000)
        #[arg(long, default_value_t = 50)]
        limit: usize,

        /// Cursor clip ULID for fetching older items
        #[arg(long, value_name = "CLIP_ID")]
        before_id: Option<String>,

        /// Filter by kind: text or image
        #[arg(long, value_name = "KIND")]
        kind: Option<String>,

        /// Case-insensitive substring search across text preview, MIME, and clip_id
        #[arg(long, value_name = "QUERY")]
        query: Option<String>,
    },

    /// Manually prune clipboard history by age, retain count, and/or kind
    Prune {
        /// Delete items older than this duration (e.g. 30d, 7d, 24h)
        #[arg(long, value_name = "DURATION")]
        before: Option<String>,

        /// Keep at least the newest N matching items
        #[arg(long, value_name = "N")]
        keep: Option<usize>,

        /// Restrict pruning to kind: text or image
        #[arg(long, value_name = "KIND")]
        kind: Option<String>,

        /// Target scope: local (default), cloud, or all
        #[arg(long, default_value = "local", value_name = "SCOPE")]
        scope: String,

        /// Preview matched item count and bytes without deleting
        #[arg(long)]
        dry_run: bool,
    },

    /// Clear all clipboard history in the chosen scope
    Clear {
        /// Target scope: local (default), cloud, or all
        #[arg(long, default_value = "local", value_name = "SCOPE")]
        scope: String,
    },

    /// Show local clipboard archive usage and cloud 5 GiB quota status
    Stats,

    /// Promote a text clip item into a standard note block
    Promote {
        /// Target clip ULID (defaults to latest item)
        clip_id: Option<String>,

        /// Target buffer name or ULID (default: "scratch")
        #[arg(long, default_value = "scratch")]
        buf: String,

        /// Language tag (auto-detected when omitted)
        #[arg(long)]
        lang: Option<String>,
    },

    /// Restore the desktop clipboard to its state prior to the last overwrite
    Undo,

    /// Rotate ClipKey and wipe cloud clip buffer (preserves desktop local archive unless --wipe-local; TTY required)
    RotateKey {
        /// Also wipe desktop local clip history & cache (and broadcast full wipe to peer desktops)
        #[arg(long)]
        wipe_local: bool,
    },

    /// Configure or inspect background desktop clipboard auto-watch (default OFF, opt-in)
    Watch {
        /// Enable background desktop clipboard auto-watch (persisted in local_meta)
        #[arg(long, conflicts_with = "disable")]
        enable: bool,

        /// Disable background desktop clipboard auto-watch (persisted in local_meta)
        #[arg(long, conflicts_with = "enable")]
        disable: bool,

        /// Temporarily pause background auto-watch in the running daemon
        #[arg(long, conflicts_with = "resume")]
        pause: bool,

        /// Resume paused background auto-watch in the running daemon
        #[arg(long, conflicts_with = "pause")]
        resume: bool,

        /// Receive mode for auto-mirrored desktop clips: inbox-only (default) or auto-apply
        #[arg(long = "auto-apply", value_name = "MODE")]
        auto_apply: Option<String>,
    },

    /// Internal detached Wayland clipboard owner helper
    #[cfg(target_os = "linux")]
    #[command(name = "__serve-wayland", hide = true)]
    ServeWayland,

    /// Internal Wayland clipboard watcher helper
    #[cfg(target_os = "linux")]
    #[command(name = "__watch-wayland", hide = true)]
    WatchWayland,

    /// Internal Wayland clipboard one-shot helper (read, clear, mynote-blake3)
    #[cfg(target_os = "linux")]
    #[command(name = "__wayland-op", hide = true)]
    WaylandOp { op: String },
}

#[derive(Debug, Subcommand)]
pub enum SpaceCommand {
    /// Redeem an offline invite code (mynote-invite:v1:...) and bind this desktop to a new cloud space (TTY required)
    Create {
        /// Signed invite code (prompts interactively on TTY when omitted)
        invite_code: Option<String>,

        /// Human-readable device name (defaults to HOSTNAME/COMPUTERNAME/USER)
        #[arg(long)]
        name: Option<String>,
    },

    /// Recover an invited cloud space on a fresh data directory using 24 words + mynote-space:v1:... (TTY required)
    Recover {
        /// Space locator string (mynote-space:v1:<base64url>)
        #[arg(long, value_name = "SPACE_LOCATOR")]
        space: String,

        /// Human-readable device name (defaults to HOSTNAME/COMPUTERNAME/USER)
        #[arg(long)]
        name: Option<String>,

        /// Atomically revoke all previously registered devices in this space
        #[arg(long)]
        revoke_existing: bool,
    },

    /// Inspect current space binding, locator, sync state, owner public key presence, and quotas
    Info,
}

#[derive(Debug, Args)]
pub struct RestoreArgs {
    /// Local directory containing exported R2 archives/ops/*.mna1 and archives/keys/latest.mnks
    #[arg(long, value_name = "LOCAL_DIR")]
    pub from_archive: PathBuf,

    /// Empty or non-existent target data directory (never overwrites non-empty directories)
    #[arg(long, value_name = "EMPTY_DATA_DIR")]
    pub to: PathBuf,

    /// Target space_id ("primary" or "sp_<rand16>-<mac16>"); auto-detected when single space exists
    #[arg(long, value_name = "SPACE_ID")]
    pub space_id: Option<String>,

    /// Key snapshot path or "latest"
    #[arg(long, default_value = "latest")]
    pub key_snapshot: String,

    /// Verify archives & recovery words without writing target directory
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, Subcommand)]
pub enum ShareCommand {
    /// Publish a snapshot share link to Cloudflare (refuses locked Tier 2 blocks)
    Create {
        block_id: String,
        #[arg(long = "mode", default_value = "secret-link")]
        protection: String,
        #[arg(long)]
        password_stdin: bool,
        #[arg(long, default_value = "7d")]
        ttl: String,
        #[arg(long)]
        max_views: Option<u32>,
        #[arg(long)]
        target: Option<String>,
        #[arg(long, default_value = "auto")]
        storage: String,
        #[arg(long, default_value = "auto")]
        theme: String,
    },
    /// Sync latest block content onto an existing Cloudflare share URL (increments revision)
    Sync {
        share_id: String,
        #[arg(long)]
        password_stdin: bool,
        #[arg(long)]
        storage: Option<String>,
        #[arg(long)]
        ttl: Option<String>,
    },
    /// List recorded block shares
    Ls {
        #[arg(long)]
        block: Option<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Inspect share metadata and live Cloudflare stats
    Info { share_id: String },
    /// Revoke a share and physically destroy its remote file on Cloudflare/S3
    Revoke { share_id: String },
    /// Destroy ALL published shares and their remote files across configured Cloudflare targets
    DestroyAll {
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Remove an inactive share record from the local ledger
    Rm {
        share_id: String,
        #[arg(long)]
        force_abandon: bool,
    },
    /// Sweep expired or pending-revocation shares
    Sweep,
    /// Render a standalone offline HTML preview file (does not publish)
    Preview {
        block_id: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long = "mode", default_value = "public")]
        protection: String,
        #[arg(long)]
        password_stdin: bool,
        #[arg(long, default_value = "auto")]
        theme: String,
    },
    /// Manage Cloudflare Block Share targets (`cloud-share` Worker endpoints)
    Target {
        #[command(subcommand)]
        action: ShareTargetCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum ShareTargetCommand {
    Ls,
    Set {
        profile_id: String,
        #[arg(long)]
        endpoint: String,
        #[arg(long)]
        label: Option<String>,
        #[arg(long, default_value = "auto")]
        storage: String,
        #[arg(long)]
        default: bool,
        #[arg(long)]
        token_stdin: bool,
    },
    Test {
        profile_id: String,
    },
    Rm {
        profile_id: String,
    },
    /// Export a portable setup code (`mynote-share-cfg:v1:...`) containing the publish token
    ExportCode {
        profile_id: String,
    },
    /// Import a portable setup code (`mynote-share-cfg:v1:...`) into SQLite + OS Keyring
    ImportCode {
        #[arg(long)]
        code_stdin: bool,
        code: Option<String>,
    },
}

pub fn build_cli() -> clap::Command {
    Cli::command()
}
