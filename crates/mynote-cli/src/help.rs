//! L1–L3a progressive help templates and offline topic guides.

pub const TOP_LEVEL_HELP: &str = "\
mynote — Local-first block scratchpad with E2EE sync & formatting

CAPTURE & BLOCKS:
  add         Create a new block (supports stdin pipe & --format)
  block       Read, update, append, move, resolve, revert, or delete (to trash)
  buf         List, create, rename, move, or delete buffers
  trash       List or restore blocks in the recycle bin
  import      Import existing Heynote buffers (∞∞∞ delimiter migration)

QUERY:
  ls          List recent blocks (summary-first, token-budget safe)
  search      Full-text search across unlocked blocks (FTS5)
  watch       Stream live block & clipboard events as NDJSON (--jsonl)

TRANSFORM & OPS:
  format      Format a block or stdin (json/sql/yaml/xml/md + external CLIs)
  ext         List or run zero-import WASM / external plugins
  sync        Inspect sync status or explicitly push/pull
  vault       Lock/unlock sensitive blocks (TTY / client-side decryption)
  device      Bootstrap, pair/refresh (one-time claim code), list, or revoke
  space       Create invited space, recover via 24 words + locator, or view info
  keyring     Rotate SMK generation or unlock synced keyring with 24 words
  recovery    Show recovery bundle/drill (or 'restore --from-archive' offline)
  share       Create, list, inspect, revoke, and configure block shares
  daemon      Run local desktop daemon (or 'mcp' for local stdio MCP server)
  open        Open native desktop UI (or 'version' / 'upgrade' for updates)
  help        Deep topics: agent, formatting, conflict, locking, upgrade

GLOBAL FLAGS:
  --json / --jsonl    Structured JSON envelope {ok, data, error, meta} or NDJSON stream
  --quiet             Suppress non-data stderr notices
  --non-interactive   Never prompt; fail fast with exit code 2 or 5
  --data-dir <PATH>   Override data directory (or MYNOTE_DATA_DIR env)
  --actor <ACTOR>     Op metadata actor tag (default: MYNOTE_ACTOR or \"human\")

NEXT STEP:
  Run 'mynote <cmd> --help' for flags, IO contract, exit codes & examples.
  Run 'mynote help agent' for AI agent integration contract & exit codes.";

pub const ADD_AFTER_HELP: &str = "\
STDIN & STDOUT:
  Reads positional [TEXT], or reads UTF-8 bytes from stdin when omitted.
  With --json, stdout emits {ok, data: {block_id, op_id, head_op_ids, buffer_id}, error, meta}.

EXIT CODES:
  0  Written locally (offline writes succeed with meta.sync_state = \"pending_offline\")
  2  INVALID_ARGUMENT
  3  NOT_FOUND (target buffer does not exist when passed by ID)
  7  FORMAT_SYNTAX_ERROR (when --format fails; zero writes performed)

EXAMPLES:
  mynote add \"quick note\" --buf scratch --json
  pbpaste | mynote add --lang json --format --json
  mynote add --buf work --idempotency-key req-42 --json < payload.json";

pub const BLOCK_AFTER_HELP: &str = "\
STDIN & STDOUT:
  'block get <id> --raw' writes exact display content bytes to stdout (no trailing decorations).
  'block update' / 'block resolve' read positional [TEXT] or stdin; 0-byte non-TTY stdin on a
  non-empty block fails with EMPTY_STDIN_REFUSED (exit 2) unless --allow-empty is passed.

EXIT CODES:
  0  Success (offline writes return pending_offline)
  2  INVALID_ARGUMENT | EMPTY_STDIN_REFUSED | INTERACTION_REQUIRED
  3  NOT_FOUND | IN_TRASH
  4  HEAD_MISMATCH (retry with details.actual_heads) | CONFLICT_PRESENT
  5  BLOCK_LOCKED | KEY_SHREDDED

EXAMPLES:
  mynote block get <id> --json
  mynote block get <id> --raw | jq .
  mynote block update <id> --expected-head <op_id> --json < new.txt
  mynote block revert <id> --undo-actor agent:claude-code --dry-run --json
  mynote block delete <id> --expected-head <op_id> --json";

pub const TRASH_AFTER_HELP: &str = "\
DELETE BOUNDARY:
  'block delete' moves blocks to the recycle bin only (recoverable via 'trash restore').
  'trash empty', 'trash expedite', and 'trash confirm' ALWAYS exit 2 (UI_CONFIRMATION_REQUIRED)
  regardless of TTY; irreversible trash actions require confirmation in the desktop UI.

EXIT CODES:
  0  Success
  2  UI_CONFIRMATION_REQUIRED (for empty / expedite / confirm)
  3  NOT_FOUND
  5  KEY_SHREDDED (grace period expired; content permanently unrecoverable)

EXAMPLES:
  mynote trash ls --json
  mynote trash restore <id> --json";

pub const FORMAT_AFTER_HELP: &str = "\
STDIN & STDOUT:
  With <id>: formats the block in-place (requires --expected-head; rejects multi-leaf blocks).
  Without <id>: pure filter reading stdin and writing formatted output to stdout.
  Syntax errors or empty external formatter output exit 7 with zero database writes.

EXIT CODES:
  0  Formatted successfully
  4  HEAD_MISMATCH | CONFLICT_PRESENT
  5  BLOCK_LOCKED
  7  FORMAT_SYNTAX_ERROR (original block untouched)

EXAMPLES:
  echo '{\"b\":1,\"a\":2}' | mynote format --lang json
  mynote format --lang json --action unescape-json < raw.txt
  mynote format <id> --expected-head <op_id> --json";

pub const CLIP_AFTER_HELP: &str = "\
CHANNEL ISOLATION:
  'mynote clip' uses an independent encrypted channel (ClipKey / MNC1; cloud default
  1,000 items / 30 days / 5 GiB quota, unbounded desktop archive) physically isolated
  from note ops, FTS5 search, Markdown mirrors, and recovery keyrings.
  Bitmap images allow png/jpeg/webp/gif (<= 10 MiB); image/svg+xml is rejected as image.

EXIT CODES:
  0  Success
  2  INVALID_ARGUMENT (e.g., SVG image, >10 MiB, promote image) | INTERACTION_REQUIRED
  3  NOT_FOUND (clip_id not found or history empty)
  6  SYNC_OFFLINE | NO_ONLINE_DESKTOP (for --ephemeral when no desktop is online)

EXAMPLES:
  mynote clip push --text \"hello\" --json
  mynote clip push --file screenshot.png --json
  mynote clip push --text \"one-time-otp\" --ephemeral --json
  mynote clip pull --apply --json
  mynote clip history --limit 20 --kind text --json
  mynote clip promote --buf scratch --json
  mynote clip undo --json
  mynote clip watch --enable --auto-apply inbox-only --json
  mynote clip rotate-key";

pub const WATCH_AFTER_HELP: &str = "\
STDIN & STDOUT:
  Read-only LocalIpc subscriber (Unix 0600 UDS / Windows current-user SDDL Named Pipe).
  Requires --jsonl; emits one UTF-8 JSON object per line and flushes immediately:
    {\"event\": \"block.saved\"|\"clip.received\"|\"clip.ephemeral\", \"actor\": \"...\", \"payload\": {...}}
  Tier 2 locked blocks NEVER expose plaintext or ciphertext (emits metadata with content: null).

EXIT CODES:
  0  Clean disconnect (e.g., --max-events reached, broken stdout pipe, or daemon shutdown)
  2  INVALID_ARGUMENT (missing --jsonl or --max-events 0)
  3  NOT_FOUND (--buf name or ULID does not exist)
  6  SYNC_OFFLINE (mynote daemon is not running)

EXAMPLES:
  mynote watch --jsonl
  mynote watch --buf scratch --clip --jsonl
  mynote watch --buf scratch --max-events 5 --jsonl";

pub const MCP_AFTER_HELP: &str = "\
TRANSPORT & SCOPE:
  Runs a newline-delimited JSON-RPC 2.0 MCP server over stdin/stdout (stdio only).
  Exposes notebook read/write tools only (buffers, blocks, search, history, trash restore).
  Clipboard, Tier 2 Vault decryption, irreversible trash empty, and admin ops are excluded.
  Writes default to actor \"agent:mcp\" (override with --actor or MYNOTE_ACTOR).

GEMINI HOST CONFIG:
  {\"command\": \"mynote\", \"args\": [\"mcp\"]}
  (or pass [\"--actor\", \"agent:gemini\", \"mcp\"])";

pub const EXT_AFTER_HELP: &str = "\
SECURITY & ISOLATION:
  Runs zero-import WASM & exec plugins; locked Tier 2 blocks exit 5 (BLOCK_LOCKED) on CLI.

EXIT CODES:
  0  Success   2  INVALID_ARGUMENT | PLUGIN_INVALID_MANIFEST   3  NOT_FOUND | IN_TRASH
  4  HEAD_MISMATCH | CONFLICT_PRESENT   5  BLOCK_LOCKED   7  PLUGIN_EXECUTION_FAILED

EXAMPLES:
  mynote ext ls --json                        mynote ext info calc
  mynote ext install ./plugins/calc --force   mynote ext uninstall calc --purge-config
  mynote ext run calc eval-gutter --block <id> --json
  mynote ext config clip-inbox --set auto_promote=true --json";

pub const SPACE_AFTER_HELP: &str = "\
SECURITY & RECOVERY:
  'mynote space create' binds a fresh or offline-used local vault (using its persisted
  non-secret space_owner_pk, zero need to re-enter 24 words) to an invited cloud space and
  prints your non-secret 'mynote-space:v1:...' locator. Store it alongside your 24 words!
  'mynote space recover' proves Ed25519 ownership over a 60s single-use challenge and restores
  100% of notes & keyrings into an empty/fresh data directory.

EXIT CODES:
  0  Success
  2  INVALID_ARGUMENT | INTERACTION_REQUIRED | SPACE_ALREADY_INITIALIZED
  3  NOT_FOUND
  5  AUTH_REQUIRED | DEVICE_REVOKED
  6  SYNC_OFFLINE | RATE_LIMITED | SPACE_QUOTA_EXCEEDED

EXAMPLES:
  mynote space create mynote-invite:v1:... --name macbook
  mynote space recover --space mynote-space:v1:... --name new-mac --revoke-existing
  mynote space info --json";

pub fn render_topic(topic: &str) -> Option<&'static str> {
    match topic.to_ascii_lowercase().as_str() {
        "agent" => Some(TOPIC_AGENT),
        "formatting" | "format" => Some(TOPIC_FORMATTING),
        "conflict" | "conflicts" => Some(TOPIC_CONFLICT),
        "locking" | "lock" | "vault" => Some(TOPIC_LOCKING),
        "upgrade" | "downgrade" | "migration" => Some(TOPIC_UPGRADE),
        _ => None,
    }
}

const TOPIC_AGENT: &str = "\
# mynote help agent — AI Agent Integration Contract

## Output Discipline
- Pass `--json` on every programmatic call. `stdout` emits exactly ONE valid UTF-8 JSON object
  ending with `\\n`: `{ ok, data, error, meta }`. Diagnostics go to `stderr` only.
- Pass `--jsonl` on `ls` / `search` / `trash ls` for one JSON object per line.
- For MCP-only or sandboxed hosts (such as Gemini), run `mynote mcp` (stdio JSON-RPC 2.0,
  notebook read/write only; no clipboard or Tier 2 Vault decryption).
- Offline local writes (`add`, `block update/append/move/delete`, `trash restore`, `import`)
  ALWAYS succeed locally with exit code `0` and `meta.sync_state = \"pending_offline\"`.
- Explicit network commands (`sync push`, `sync pull`, `device *`, `keyring rotate`) exit `6`
  (`SYNC_OFFLINE`, `retryable: true`) when offline or unconfigured.

## Stable Exit Codes
  0  Success (including offline local writes)
  2  INVALID_ARGUMENT | EMPTY_STDIN_REFUSED | INTERACTION_REQUIRED | UI_CONFIRMATION_REQUIRED | PLUGIN_INVALID_MANIFEST | SPACE_ALREADY_INITIALIZED
  3  NOT_FOUND | IN_TRASH (check details.deleted_at_ms; undo via `mynote trash restore <id>`)
  4  HEAD_MISMATCH (retryable; read error.details.actual_heads) | CONFLICT_PRESENT | CAS_MISMATCH | LAST_ADMIN_DEVICE_REFUSED
  5  BLOCK_LOCKED | KEY_SHREDDED | AUTH_REQUIRED | DEVICE_REVOKED | TOKEN_SCOPE_FORBIDDEN
  6  SYNC_OFFLINE | NO_ONLINE_DESKTOP | RATE_LIMITED | CLIP_QUOTA_EXCEEDED | SPACE_QUOTA_EXCEEDED | CLIENT_UPGRADE_REQUIRED
  7  FORMAT_SYNTAX_ERROR | PLUGIN_RESOURCE_EXCEEDED | PLUGIN_EXECUTION_FAILED (zero writes; original block untouched)
  8  KEY_MISSING | INTEGRITY_ERROR (e.g., SCHEMA_TOO_NEW)

## Optimistic Locking & Safety Fuses
1. Updates MUST declare every current leaf via repeatable `--expected-head <op_id>`.
   Never use `--force` in non-interactive shells (exits 2 `INTERACTION_REQUIRED`).
2. Empty non-TTY stdin on a non-empty block exits 2 (`EMPTY_STDIN_REFUSED`) unless `--allow-empty`.
3. `block delete` moves blocks to trash only (`shred_state: \"pending_sync\"` when keys exist).
   `trash empty` / `trash expedite` / `trash confirm` ALWAYS exit 2 (`UI_CONFIRMATION_REQUIRED`).
4. Locked blocks (`is_locked: true`, `redacted: true`) never expose plaintext to CLI/FTS5/mirror.
5. Time travel & rollback: inspect `mynote block history <id> --json`, preview with
   `mynote block revert <id> --undo-actor <actor> --dry-run --json`, then execute without `--dry-run`.
";

const TOPIC_FORMATTING: &str = "\
# mynote help formatting — Offline Layer 1 & External Layer 2 Pipelines

## Layer 1 (Built-in Offline Rust Core, Zero Subprocess)
- Languages: `json`, `json5`, `yaml`, `toml`, `sql`, `xml`, `markdown` (GFM CJK/Emoji table aligner)
- Actions (`--action`):
  - `unescape-json`, `compact`, `json5`
  - `to-json`, `to-yaml`, `to-toml`
  - `base64-encode`, `base64-decode`, `base64url-encode`, `base64url-decode`
  - `query-to-json`, `json-to-query`
  - `jwt-decode` (header & payload inspection only; does not verify signatures)
  - `ts-to-iso`, `iso-to-ts`

## Layer 2 (Optional External CLI Pipeline: ~/.config/mynote/formatters.toml)
Example configuration (array `cmd` or string `cmd` + `args` are both supported):
  [formatters.typescript]
  cmd = [\"biome\", \"format\", \"--stdin-file-path=scratch.ts\"]
  timeout_ms = 2000

  [formatters.python]
  cmd = \"ruff\"
  args = [\"format\", \"-\"]
  timeout_ms = 2000

Safety Fuse:
- Non-zero exit code, timeout kill, non-UTF-8 stdout, or 0-byte stdout for non-empty input
  ALWAYS returns `FORMAT_SYNTAX_ERROR` (exit 7) and leaves the target block unmodified.
- Child process runs with cleared environment (`PATH` and `LC_ALL=C.UTF-8` only).
- Unlocked Tier 2 blocks are NEVER sent to external Layer 2 subprocesses.
";

const TOPIC_CONFLICT: &str = "\
# mynote help conflict — Multi-Leaf (Path γ) Conflict Resolution

## How Conflicts Work
- Each block maintains a causal DAG of full-payload ops. Concurrent offline edits create
  multiple maximal leaves (`head_op_ids.length > 1`, `has_conflict: true`).
- `display_op_id` is the deterministic highest `(hlc, op_id)` live leaf.
- Single-version commands (`block append`, `format <id>`, `block revert`) refuse multi-leaf
  blocks with exit 4 (`CONFLICT_PRESENT`).

## Inspect & Merge Recipe
1. Inspect all versions (display version is always `versions[0]`):
     mynote block get <id> --json
2. Merge by passing EVERY leaf in `head_op_ids`:
     mynote block update <id> --expected-head <h1> --expected-head <h2> --json < merged.txt
   Or pick one existing version verbatim:
     mynote block resolve <id> --keep <h1> --expected-head <h1> --expected-head <h2> --json
3. Once merged, `head_op_ids` collapses back to 1 leaf (`has_conflict: false`).
";

const TOPIC_LOCKING: &str = "\
# mynote help locking — Tier 2 Vault Locked Blocks

- If ANY live leaf of a block is Tier 2 encrypted, the entire block is rendered as locked:
  `is_locked: true`, `redacted: true`, `content: null`, `preview: null`, `byte_size: null`.
- Locked blocks are strictly excluded from SQLite FTS5 search and `mirror/*.md` exports.
- If another device concurrently edited an unlocked version, `has_unlocked_concurrent_version: true`
  is reported; merging must happen after unlocking in the desktop UI.
- `mynote block get <id> --raw` on a locked block writes 0 bytes to stdout and exits 5 (`BLOCK_LOCKED`).
- `mynote block get <id> --decrypt` requires a real interactive TTY (exits 5 non-TTY).
";

const TOPIC_UPGRADE: &str = "\
# mynote help upgrade — Explicit Upgrades, Edge Version Gate & Safe Rollback

## Explicit Verified Out-of-Process Upgrade (Zero Background Silent Self-Update)
- `mynote` never silently self-updates or polls GitHub in the background.
- Inspect install management, verification mode, and available version: `mynote upgrade --check [--json]`.
- Explicitly trigger a detached verified upgrade: `mynote upgrade [--yes]` (or confirm in Desktop UI).
- Inspect latest upgrade job status: `mynote upgrade --status [--json]`.
- Inspect local CLI, running daemon, and relay version hints: `mynote version [--json]`.
- macOS (verified explicit installer/upgrader, or Homebrew Tap when configured):
    curl -fsSL https://raw.githubusercontent.com/gray0128/my-note/main/deploy/install.sh | sh
    brew upgrade gray0128/tap/mynote
    brew upgrade --cask gray0128/tap/mynote-app
- Omarchy / Linux (verified explicit installer/upgrader, or Arch AUR `mynote-bin` `PKGBUILD`):
    curl -fsSL https://raw.githubusercontent.com/gray0128/my-note/main/deploy/install.sh | sh
    yay -Syu mynote-bin
- Windows (out-of-process SHA-256 verified PowerShell upgrader):
    powershell -NoProfile -ExecutionPolicy Bypass -File \"$env:LOCALAPPDATA\\mynote-task\\upgrade.ps1\"
- `deploy/install.sh` and `deploy/windows/upgrade.ps1` strictly verify `SHA256SUMS.txt` before
  replacing binaries, preserve `backups/mynote.prev*` when initialized, and restart the daemon.

## Edge `426 CLIENT_UPGRADE_REQUIRED` Gate & Self-Healing
- If the cloud relay raises `MIN_CLIENT_VERSION` above your binary, `/v1/*` returns HTTP `426`
  (`CLIENT_UPGRADE_REQUIRED`, exit 6). The desktop daemon pauses Cloud WS & background polling
  while preserving 100% of local notes and your `device_token`.
- Upgrading `mynote` and restarting the daemon automatically clears the gate (`upgrade_required`
  -> `synced`) and resumes sync immediately without re-pairing.

## Pre-Migration Auto-Backup & Downgrade (`SCHEMA_TOO_NEW`, Exit 8)
- Before any SQLite `PRAGMA user_version` migration, `mynote` snapshots `<data_dir>/mynote.db`
  to `<data_dir>/backups/mynote-pre-schema-v<old>.db` (`0600`) via `VACUUM INTO`.
- If an older binary opens a newer schema, it exits 8 (`INTEGRITY_ERROR`) with zero writes:
  1. Stop the daemon, 2. Restore `mynote.prev` or reinstall the older package, and
  3. Restore `<data_dir>/backups/mynote-pre-schema-v<old>.db` to `<data_dir>/mynote.db`.
";
