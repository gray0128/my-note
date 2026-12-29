# Official plugins (`plugins/`)

Release archives bundle runtime copies (`plugin.toml` + `.wasm`/`.py`) of all 13 official plugins (3 `wasm`, 10 `exec`) and never auto-enable them.

## Trust boundaries & manifest contract (`schema_version = 1`)

- **`wasm`**: Zero-import Core WASM ABI v1 exporting `memory`, `mynote_abi_version() -> i32` (`1`), `mynote_alloc(i32) -> i32`, `mynote_invoke(i32, i32) -> i64`, and optional `mynote_dealloc(i32, i32)`. Tier 1 allows up to `32 MiB` memory (default `16 MiB`); `< 50 KiB` is the CI budget for the 3 reference `.wasm` builds, not a host cap. `tier2_capable` defaults to `false`: Tier 2 runs only inside `mynote-desktop`'s dedicated `Tier2PluginWorker` thread (`<= 16 MiB`, no `VKEK`/network). CLI `mynote ext run --block` and Daemon invoke reject all locked Tier 2 blocks (including `wasm`) with exit `5` / HTTP `423`.
- **`exec`**: OS subprocesses via `python`/`node`/`pwsh`/`native`/`per_os` (`.bat`/`.cmd`/`cmd.exe` forbidden; the 10 bundled plugins use Python 3.10+ stdlib, with `query-runner` optionally calling `hurl` on `PATH`). Strictly Tier-1-only even while Vault is unlocked in desktop (locked blocks exit `5` / HTTP `423`). Declares `oneshot`/`worker` mode and `ExecScope` (`block:read|write|insert`, `clip:read|write`); `reactor` drops `plugin:*` echo events and caps at 30/min. Install only trusted sources.

## Install, configure, and run

Inspect `plugins/*/plugin.toml` locally (`mynote ext ls` lists installed plugins only). Install root: `MYNOTE_PLUGINS_DIR`, `${XDG_CONFIG_HOME:-~/.config}/mynote/plugins/` (macOS/Linux), or `%LOCALAPPDATA%\mynote\plugins\` (Windows):

```bash
mynote ext install ./plugins/<id>
mynote ext ls --json
mynote ext info <id>
mynote ext config <id> --set <key>=<value> --json
mynote ext config <id> --set-secret <key>
mynote ext run <id> --action <action_id> --block <block_id> --json
mynote ext uninstall <id> --purge-config
```

Rebuild `.wasm` artifacts: `./scripts/build-reference-plugins.sh`.
