# Official plugins

This directory holds the 10 official `my-note` plugins specified in `docs/official-plugins-spec.md`. Release archives include clean runtime copies (`plugin.toml` plus `.wasm` or `.py` entry files) and never enable plugins automatically.

## Zero-import WASM plugins

Each WASM plugin compiles to `wasm32-unknown-unknown` under `50 KiB`, exports the Core WASM 3-Export ABI v1 (`docs/data-structures.md` §2.3) with `module.imports().is_empty()`, runs in `wasmi` on Tier 1 blocks, and runs inside an isolated `'self'` Web Worker on unlocked Tier 2 Vault blocks:

- `calc` (`39,906 B` `[measured]`): Evaluates scratchpad math expressions (`eval-gutter`, `eval-table`, `eval-replace`).
- `json-inspect` (`30,755 B` `[measured]`): Sorts RFC 8259 JSON keys canonically, formats JSONL, flattens KV paths, and renders object arrays as tables (`canonical-json`, `inspect-kv`, `inspect-table`).
- `dev-toolkit` (`47,725 B` `[measured]`): Computes recursive JSON and text semantic diffs, inspects JWTs, Unix epochs, URLs, IPv4 CIDRs, and 5-field cron expressions, emits inline gutter hints, and encodes or decodes Base64 and URL strings (`semantic-diff`, `inspect-tokens`, `inline-hints`, `base64-encode`, `base64-decode`, `url-encode`, `url-decode`).

## Cross-platform Python exec plugins

Each `exec` plugin uses the Python 3.10+ standard library only (`entry = { launcher = "python", script = "main.py" }`). Daemon and CLI refuse `exec` plugins on locked Tier 2 Vault blocks (`423 BLOCK_LOCKED`, exit code `5`, `0` child spawns). Install only `exec` plugins that you wrote, reviewed, or trust (`docs/threat-model.md` §10.2):

- `agent-board` (`worker`): Coordinates cross-device E2EE agent task handoffs (`mynote-agent-board/v1`) with optimistic-lock `claim-task` and `handoff-task`, Mermaid and KV inspection, and `"handoff"`-isolated `on-board-saved` alerts (`init-board`, `claim-task`, `handoff-task`, `inspect-board`, `inspect-board-kv`, `on-board-saved`).
- `dead-drop` (`worker`): Sends and archives E2EE blind dead-drop alerts (`mynote-drop/v1`) over `clip-write` tokens with a 60-second sliding send cap, a zero-secret client template, and persistent `clip_id` deduplication into `"drops"` (`send-drop`, `render-drop-client`, `inspect-drop`, `on-drop-received`).
- `oplog-timeline` (`oneshot`): Folds read-only `MYNOTE_BIN` OpLog history into 5-minute editing sessions, filters cross-device handoffs, redacts shredded and locked blocks, and exports `"postmortem"` drafts (`context-handoff`, `preview-timeline`, `export-postmortem`).
- `clip-inbox` (`worker`): Promotes `@inbox` text clips into `"inbox"` note blocks via manual `triage-latest` or opt-in `auto_promote = true`, with language detection and persistent `clip_id` deduplication (`triage-latest`, `on-clip-received`). Cloud clipboard retention is bounded (`30d / 1,000` items on primary spaces, `14d / 500` items on invited spaces).
- `micro-handoff` (`worker`): Relays zero-database `--ephemeral` WebSocket handoffs (`mynote-handoff/v1`) to online desktops with strict `http://` and `https://` validation, control and bidi character stripping, optional passive OS notifications, and zero auto-open or shell execution (`send-handoff`, `on-ephemeral-handoff`).
- `html-capsule` (`oneshot`): Exports zero-CDN escaped GFM HTML briefs and `PBKDF2-HMAC-SHA256` (`600,000` iterations) + `AES-256-GCM` self-decrypting WebCrypto HTML capsules rendered inside `<iframe sandbox="">` (`export-html`, `export-capsule`, `preview-html`).
- `query-runner` (`worker`): Runs Tier 1 HTTP blocks and read-only SQLite queries (`:memory:` by default) with private and loopback SSRF blocking, `3xx` redirect suppression, Bearer token redaction, and `MYNOTE_DATA_DIR` / `SQLITE_ATTACH` isolation (`run-http`, `run-sql`, `inspect-sql`).

## Install locally

Copy the plugin directories you want into `${XDG_CONFIG_HOME:-~/.config}/mynote/plugins/` on macOS or Linux, or `%LOCALAPPDATA%\mynote\plugins\` on Windows:

```bash
mkdir -p ~/.config/mynote/plugins
cp -R plugins/calc plugins/json-inspect plugins/dev-toolkit ~/.config/mynote/plugins/
mynote ext ls
```

On Windows PowerShell:

```powershell
New-Item -ItemType Directory -Path "$env:LOCALAPPDATA\mynote\plugins" -Force | Out-Null
Copy-Item -Recurse -Force .\plugins\calc, .\plugins\json-inspect, .\plugins\dev-toolkit "$env:LOCALAPPDATA\mynote\plugins\"
mynote ext ls
```

## Configure options and secrets

Use `mynote ext config` to set non-secret options in `<data_dir>/plugin_options.json` and store `secret` options in the OS credential store without plaintext echo:

```bash
mynote ext config clip-inbox --set auto_promote=true
mynote ext config html-capsule --set-secret passphrase
```

## Rebuild WASM modules from source

Run the build script from the repository root (requires `rustup target add wasm32-unknown-unknown`):

```bash
./scripts/build-reference-plugins.sh
```
