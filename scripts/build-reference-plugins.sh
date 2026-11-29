#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT_DIR/target}/reference-plugins"
MAX_BYTES=$((50 * 1024))

build_plugin() {
  local dir_name="$1"
  local crate_stem="$2"
  local out_wasm_name="$3"
  local plugin_dir="$ROOT_DIR/plugins/$dir_name"

  echo "[build-plugins] Building $dir_name -> $out_wasm_name (wasm32-unknown-unknown --release)..."
  CARGO_TARGET_DIR="$TARGET_DIR" cargo build \
    --manifest-path "$plugin_dir/Cargo.toml" \
    --target wasm32-unknown-unknown \
    --release

  local built="$TARGET_DIR/wasm32-unknown-unknown/release/${crate_stem}.wasm"
  local dest="$plugin_dir/$out_wasm_name"
  cp "$built" "$dest"

  local bytes
  bytes="$(wc -c < "$dest" | tr -d ' ')"
  echo "[build-plugins] $dest: ${bytes} B (budget < ${MAX_BYTES} B)"
  if [ "$bytes" -ge "$MAX_BYTES" ]; then
    echo "ERROR: $dest (${bytes} B) exceeds < 50 KiB reference plugin budget!" >&2
    exit 1
  fi
}

build_plugin "calc" "mynote_plugin_calc" "calc.wasm"
build_plugin "json-inspect" "mynote_plugin_json_inspect" "json_inspect.wasm"
build_plugin "dev-toolkit" "mynote_plugin_dev_toolkit" "dev_toolkit.wasm"
