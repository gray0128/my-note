# Official plugins (`plugins/`)

Release archives bundle clean runtime copies (`plugin.toml` plus `.wasm` or `.py` entrypoints) of the 13 official plugins and never enable plugins automatically.

## Catalog and trust boundaries

- **`wasm` plugins (`< 50 KiB`, zero WASM imports, Tier 2 Vault capable)**: Verified with `module.imports().is_empty()` before execution; run inside `wasmi` on Tier 1 blocks and inside an isolated `'self'` browser Web Worker on unlocked Tier 2 blocks (`0` `VKEK` exposure, `<= 16 MiB` linear memory).
- **`exec` plugins (Python 3.10+ stdlib only, Tier 1 unlocked blocks only)**: Run as same-UID child processes and mutate notes exclusively via `MYNOTE_BIN`. Daemon and CLI refuse `exec` plugins on locked Tier 2 blocks (`423 BLOCK_LOCKED` / exit `5`, `0` child spawns). **Install only `exec` plugins whose source you trust.**

| Plugin ID | Runtime | Tier 2 Vault | Primary actions & purpose |
| --- | --- | --- | --- |
| `calc` | `wasm` | Yes | `eval-gutter`, `eval-table`, `eval-replace` — reactive scratchpad math evaluator |
| `json-inspect` | `wasm` | Yes | `canonical-json`, `inspect-kv`, `inspect-table` — RFC 8259 key sorter, KV flattener, JSONL table view |
| `dev-toolkit` | `wasm` | Yes | `semantic-diff`, `inspect-tokens`, `inline-hints`, `base64-*`, `url-*` — JSON/text diff and JWT/epoch/CIDR/cron inspector |
| `agent-board` | `exec` (`worker`) | No | `init-board`, `claim-task`, `handoff-task`, `inspect-board`, `on-board-saved` — optimistic-lock agent task handoffs |
| `bi-translate` | `exec` (`worker`) | No | `interleave-translate`, `preview-bi-diff`, `dict-lookup`, `explain-english` — OpenAI-compatible LLM bidirectional paragraph-interleaved Markdown translator, Bob-style word/phrase dictionary & grammar inspector |
| `clip-inbox` | `exec` (`worker`) | No | `triage-latest`, `on-clip-received` — deduplicated `@inbox` text clip promotion into `inbox` buffer |
| `dead-drop` | `exec` (`worker`) | No | `send-drop`, `render-drop-client`, `inspect-drop`, `on-drop-received` — one-way `clip-write` E2EE alert archiving |
| `html-capsule` | `exec` (`oneshot`) | No | `preview-html`, `export-html`, `export-capsule` — zero-CDN GFM HTML brief & PBKDF2/AES-GCM self-decrypting capsule |
| `micro-handoff` | `exec` (`worker`) | No | `send-handoff`, `on-ephemeral-handoff` — zero-DB `--ephemeral` desktop link relay (`http(s)://` only, zero auto-exec) |
| `oplog-timeline` | `exec` (`oneshot`) | No | `context-handoff`, `preview-timeline`, `export-postmortem` — read-only OpLog 5-minute session summary |
| `piclist` | `exec` (`worker`) | No | `localize-images`, `inspect-images`, `check-health` — Markdown-only PicList auto-uploader & external article image localizer (zero local image backups) |
| `query-runner` | `exec` (`worker`) | No | `run-http`, `run-sql`, `inspect-sql` — SSRF-guarded HTTP runner & isolated read-only SQLite query tool |
| `quick-excerpt` | `exec` (`worker`) | No | `add-to-default-buffer` — one-step excerpt dedent, language inference, optional blockquote attribution, and insertion into configured `default_buffer` |

## Install and manage locally

Install via CLI (`mynote ext install ./plugins/<id> [--force]`), or copy desired plugin folders into `${XDG_CONFIG_HOME:-~/.config}/mynote/plugins/` (macOS/Linux) or `%LOCALAPPDATA%\mynote\plugins\` (Windows):

```bash
mynote ext ls --json
mynote ext info calc
mynote ext config clip-inbox --set auto_promote=true --json
mynote ext run calc --action eval-gutter --block <block_id> --json
```

Rebuild `.wasm` artifacts from source (requires `rustup target add wasm32-unknown-unknown`):

```bash
./scripts/build-reference-plugins.sh
```
