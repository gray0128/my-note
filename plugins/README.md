# Reference zero-import WASM plugins

This directory holds official `< 50 KiB` Core WASM 3-Export ABI v1 reference plugins (`docs/data-structures.md` §2.3):

- `calc`: Reactive scratchpad math evaluator (`eval-gutter`, `eval-table`, `eval-replace`).
- `json-inspect`: Lossless RFC 8259 JSON canonical key sorter, JSONL formatter, flattened KV path inspector, and array-of-objects table viewer (`canonical-json`, `inspect-kv`, `inspect-table`).

## Install locally

Copy a plugin directory into `${XDG_CONFIG_HOME:-~/.config}/mynote/plugins/` on macOS or Linux, or `%LOCALAPPDATA%\mynote\plugins\` on Windows:

```bash
mkdir -p ~/.config/mynote/plugins
cp -R plugins/calc plugins/json-inspect ~/.config/mynote/plugins/
mynote ext ls
```

## Rebuild from source

Run the build script from the repository root (requires `rustup target add wasm32-unknown-unknown`):

```bash
./scripts/build-reference-plugins.sh
```
