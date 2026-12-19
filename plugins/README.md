# Official plugins (`plugins/`)

Release archives bundle runtime copies (`plugin.toml` plus `.wasm` or `.py` entrypoints) of the official plugins and never enable plugins automatically.

## Trust boundaries

- **`wasm` plugins**: Zero-import Core WASM modules (`< 50 KiB`, `<= 16 MiB` memory) capable of running on both Tier 1 blocks and unlocked Tier 2 Vault blocks inside a dedicated client-side sandbox without `VKEK` or network access.
- **`exec` plugins**: Python 3.10+ standard-library child processes running under your OS user account on unlocked Tier 1 blocks only (refused on locked Tier 2 blocks with exit `5` / HTTP `423`). Install only `exec` plugins whose source you trust.

## Discover, install, and run

Inspect the live manifest catalog or install plugins into `${XDG_CONFIG_HOME:-~/.config}/mynote/plugins/` (macOS and Linux) or `%LOCALAPPDATA%\mynote\plugins\` (Windows):

```bash
mynote ext install ./plugins/<id>
mynote ext ls --json
mynote ext info <id>
mynote ext config <id> --set <key>=<value> --json
mynote ext run <id> --action <action_id> --block <block_id> --json
```

Rebuild `.wasm` plugin artifacts from source with `./scripts/build-reference-plugins.sh`.
