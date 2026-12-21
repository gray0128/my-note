#!/bin/sh
# Explicit out-of-process Unix installer and upgrader for my-note (D13 / ADR-09).
# Strictly verifies SHA256SUMS.txt before modifying any target path; never performs
# background silent updates, and never creates mynote.db or starts the daemon on an
# uninitialized machine.

set -eu

DEFAULT_BASE_URL="https://github.com/gray0128/my-note/releases"
DEFAULT_API_LATEST="https://api.github.com/repos/gray0128/my-note/releases/latest"

VERSION_ARG=""
BASE_URL="$DEFAULT_BASE_URL"
BIN_DIR=""
DATA_DIR=""
CONFIG_DIR=""
WITH_MACOS_APP=0
NO_SERVICE_RESTART=0
DRY_RUN=0

usage() {
  cat <<'EOF'
Usage: install.sh [options]

Explicit out-of-process SHA-256 verified installer / upgrader for my-note.

Options:
  --version <vX.Y.Z>      Install a specific release tag (resolves latest when omitted)
  --base-url <url>        Release base URL (default: https://github.com/gray0128/my-note/releases)
  --bin-dir <dir>         Target directory for mynote binary
  --data-dir <dir>        Local data directory (default: $MYNOTE_DATA_DIR or ~/.local/share/mynote)
  --config-dir <dir>      Config base directory (default: $XDG_CONFIG_HOME or ~/.config)
  --with-macos-app        Install or update /Applications/MyNote.app on macOS Apple Silicon
  --no-service-restart    Skip restarting loaded launchd / systemd user daemon on upgrade
  --dry-run               Print resolved plan without downloading or modifying local files
  -h, --help              Show this help text
EOF
}

die() {
  printf 'install.sh: error: %s\n' "$*" >&2
  exit 1
}

die_usage() {
  printf 'install.sh: error: %s\n' "$*" >&2
  usage >&2
  exit 2
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version)
      [ "$#" -ge 2 ] || die_usage "--version requires a value"
      VERSION_ARG="$2"
      shift 2
      ;;
    --version=*)
      VERSION_ARG="${1#*=}"
      shift
      ;;
    --base-url)
      [ "$#" -ge 2 ] || die_usage "--base-url requires a value"
      BASE_URL="$2"
      shift 2
      ;;
    --base-url=*)
      BASE_URL="${1#*=}"
      shift
      ;;
    --bin-dir)
      [ "$#" -ge 2 ] || die_usage "--bin-dir requires a value"
      BIN_DIR="$2"
      shift 2
      ;;
    --bin-dir=*)
      BIN_DIR="${1#*=}"
      shift
      ;;
    --data-dir)
      [ "$#" -ge 2 ] || die_usage "--data-dir requires a value"
      DATA_DIR="$2"
      shift 2
      ;;
    --data-dir=*)
      DATA_DIR="${1#*=}"
      shift
      ;;
    --config-dir)
      [ "$#" -ge 2 ] || die_usage "--config-dir requires a value"
      CONFIG_DIR="$2"
      shift 2
      ;;
    --config-dir=*)
      CONFIG_DIR="${1#*=}"
      shift
      ;;
    --with-macos-app)
      WITH_MACOS_APP=1
      shift
      ;;
    --no-service-restart)
      NO_SERVICE_RESTART=1
      shift
      ;;
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      die_usage "unknown option '$1'"
      ;;
  esac
done

BASE_URL="${BASE_URL%/}"
case "$BASE_URL" in
  https://*|http://127.0.0.1/*|http://127.0.0.1:*|http://localhost/*|http://localhost:*|http://\[::1\]/*|http://\[::1\]:*)
    ;;
  *)
    die "refusing insecure or invalid --base-url '$BASE_URL' (https:// or loopback http:// required)"
    ;;
esac

OS_NAME="$(uname -s)"
ARCH_NAME="$(uname -m)"

case "$OS_NAME" in
  Darwin)
    case "$ARCH_NAME" in
      arm64|aarch64)
        TARGET="aarch64-apple-darwin"
        ;;
      x86_64)
        if [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = "1" ]; then
          TARGET="aarch64-apple-darwin"
        else
          die "Intel macOS prebuilt binary is not published; build from source with cargo build --release --locked --bin mynote"
        fi
        ;;
      *)
        die "unsupported macOS architecture '$ARCH_NAME'"
        ;;
    esac
    ;;
  Linux)
    if [ "$WITH_MACOS_APP" -eq 1 ]; then
      die_usage "--with-macos-app is only supported on macOS"
    fi
    case "$ARCH_NAME" in
      x86_64|amd64)
        TARGET="x86_64-unknown-linux-gnu"
        ;;
      aarch64|arm64)
        TARGET="aarch64-unknown-linux-gnu"
        ;;
      *)
        die "unsupported Linux architecture '$ARCH_NAME'"
        ;;
    esac
    ;;
  *)
    die "unsupported Unix OS '$OS_NAME' (on Windows use deploy/windows/upgrade.ps1)"
    ;;
esac

if [ -n "${MYNOTE_INSTALL_TARGET:-}" ]; then
  TARGET="$MYNOTE_INSTALL_TARGET"
fi

if [ -z "${HOME:-}" ]; then
  die "HOME environment variable is not set"
fi

if [ -z "$DATA_DIR" ]; then
  if [ -n "${MYNOTE_DATA_DIR:-}" ]; then
    DATA_DIR="$MYNOTE_DATA_DIR"
  elif [ -n "${XDG_DATA_HOME:-}" ]; then
    DATA_DIR="${XDG_DATA_HOME%/}/mynote"
  else
    DATA_DIR="${HOME%/}/.local/share/mynote"
  fi
fi
DATA_DIR="${DATA_DIR%/}"

if [ -z "$CONFIG_DIR" ]; then
  if [ -n "${XDG_CONFIG_HOME:-}" ]; then
    CONFIG_DIR="${XDG_CONFIG_HOME%/}"
  else
    CONFIG_DIR="${HOME%/}/.config"
  fi
fi
CONFIG_DIR="${CONFIG_DIR%/}"

resolve_default_bin_dir() {
  if command -v mynote >/dev/null 2>&1; then
    existing_bin="$(command -v mynote)"
    existing_dir="$(dirname "$existing_bin")"
    if [ -d "$existing_dir" ] && [ -w "$existing_dir" ]; then
      printf '%s\n' "$existing_dir"
      return 0
    fi
  fi
  if [ "$OS_NAME" = "Darwin" ]; then
    if [ -d /opt/homebrew/bin ] && [ -w /opt/homebrew/bin ]; then
      printf '%s\n' "/opt/homebrew/bin"
      return 0
    fi
    if [ -d /usr/local/bin ] && [ -w /usr/local/bin ]; then
      printf '%s\n' "/usr/local/bin"
      return 0
    fi
  else
    if [ -d "${HOME%/}/.local/bin" ] && [ -w "${HOME%/}/.local/bin" ]; then
      printf '%s\n' "${HOME%/}/.local/bin"
      return 0
    fi
    if [ -d /usr/local/bin ] && [ -w /usr/local/bin ]; then
      printf '%s\n' "/usr/local/bin"
      return 0
    fi
  fi
  printf '%s\n' "${HOME%/}/.local/bin"
}

if [ -z "$BIN_DIR" ]; then
  BIN_DIR="$(resolve_default_bin_dir)"
fi
BIN_DIR="${BIN_DIR%/}"

APPS_DIR="${MYNOTE_APPLICATIONS_DIR:-/Applications}"
APPS_DIR="${APPS_DIR%/}"
INSTALL_MACOS_APP=0
if [ "$OS_NAME" = "Darwin" ] && [ "$TARGET" = "aarch64-apple-darwin" ]; then
  if [ "$WITH_MACOS_APP" -eq 1 ] || [ -d "${APPS_DIR}/MyNote.app" ]; then
    INSTALL_MACOS_APP=1
  fi
fi

validate_semver_tag() {
  tag_val="$1"
  printf '%s\n' "$tag_val" | grep -Eq '^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?$'
}

http_download() {
  src_url="$1"
  dst_file="$2"
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL --retry 2 --connect-timeout 15 -o "$dst_file" "$src_url"
  elif command -v wget >/dev/null 2>&1; then
    wget -q -T 20 -O "$dst_file" "$src_url"
  else
    die "neither curl nor wget is installed"
  fi
}

resolve_latest_tag() {
  if command -v curl >/dev/null 2>&1; then
    eff_url="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "${BASE_URL}/latest" 2>/dev/null || true)"
    case "$eff_url" in
      */tag/v*)
        cand="v${eff_url##*/tag/v}"
        cand="${cand%%\?*}"
        cand="${cand%%#*}"
        if validate_semver_tag "$cand"; then
          printf '%s\n' "$cand"
          return 0
        fi
        ;;
    esac
    if [ "$BASE_URL" = "$DEFAULT_BASE_URL" ]; then
      api_body="$(curl -fsSL --connect-timeout 15 "$DEFAULT_API_LATEST" 2>/dev/null || true)"
      cand="$(printf '%s\n' "$api_body" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
      if [ -n "$cand" ] && validate_semver_tag "$cand"; then
        printf '%s\n' "$cand"
        return 0
      fi
    fi
  elif command -v wget >/dev/null 2>&1 && [ "$BASE_URL" = "$DEFAULT_BASE_URL" ]; then
    api_body="$(wget -q -T 15 -O - "$DEFAULT_API_LATEST" 2>/dev/null || true)"
    cand="$(printf '%s\n' "$api_body" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
    if [ -n "$cand" ] && validate_semver_tag "$cand"; then
      printf '%s\n' "$cand"
      return 0
    fi
  fi
  die "failed to resolve latest release tag from '$BASE_URL'; pass --version vX.Y.Z explicitly"
}

if [ -n "$VERSION_ARG" ]; then
  case "$VERSION_ARG" in
    v*) TAG="$VERSION_ARG" ;;
    *)  TAG="v$VERSION_ARG" ;;
  esac
  validate_semver_tag "$TAG" || die_usage "invalid --version '$VERSION_ARG' (expected vX.Y.Z)"
else
  TAG="$(resolve_latest_tag)"
fi

ARCHIVE_NAME="mynote-${TARGET}.tar.gz"
ARCHIVE_URL="${BASE_URL}/download/${TAG}/${ARCHIVE_NAME}"
SUMS_URL="${BASE_URL}/download/${TAG}/SHA256SUMS.txt"
MACOS_APP_ZIP="MyNote-aarch64-apple-darwin.zip"
MACOS_APP_URL="${BASE_URL}/download/${TAG}/${MACOS_APP_ZIP}"

DB_PATH="${DATA_DIR}/mynote.db"
if [ -f "$DB_PATH" ]; then
  IS_INITIALIZED=1
  MODE_LABEL="upgrade"
else
  IS_INITIALIZED=0
  MODE_LABEL="fresh-install"
fi

if [ "$DRY_RUN" -eq 1 ]; then
  printf 'my-note install.sh dry-run plan:\n'
  printf '  mode:               %s\n' "$MODE_LABEL"
  printf '  version:            %s\n' "$TAG"
  printf '  target:             %s\n' "$TARGET"
  printf '  archive_url:        %s\n' "$ARCHIVE_URL"
  printf '  sha256sums_url:     %s\n' "$SUMS_URL"
  printf '  bin_dir:            %s\n' "$BIN_DIR"
  printf '  data_dir:           %s (mynote.db exists: %s)\n' "$DATA_DIR" "$IS_INITIALIZED"
  printf '  config_dir:         %s\n' "$CONFIG_DIR"
  printf '  update_macos_app:   %s\n' "$INSTALL_MACOS_APP"
  printf '  restart_daemon:     %s\n' "$( [ "$IS_INITIALIZED" -eq 1 ] && [ "$NO_SERVICE_RESTART" -eq 0 ] && echo 1 || echo 0 )"
  exit 0
fi

compute_sha256() {
  file_path="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    hash_out="$(sha256sum "$file_path" | awk '{print $1}')"
  elif command -v shasum >/dev/null 2>&1; then
    hash_out="$(shasum -a 256 "$file_path" | awk '{print $1}')"
  elif command -v openssl >/dev/null 2>&1; then
    hash_out="$(openssl dgst -sha256 -r "$file_path" | awk '{print $1}')"
  else
    die "no SHA-256 tool found (expected sha256sum, shasum, or openssl)"
  fi
  hash_lc="$(printf '%s' "$hash_out" | tr 'A-F' 'a-f')"
  printf '%s\n' "$hash_lc" | grep -Eq '^[0-9a-f]{64}$' || die "failed to compute valid SHA-256 for '$file_path'"
  printf '%s\n' "$hash_lc"
}

lookup_expected_sha256() {
  sums_file="$1"
  asset_name="$2"
  expected="$(awk -v want="$asset_name" '
    NF >= 2 {
      h = tolower($1)
      f = $2
      sub(/^\*/, "", f)
      sub(/^\.\//, "", f)
      if (f == want) {
        print h
      }
    }
  ' "$sums_file")"
  line_count="$(printf '%s\n' "$expected" | sed '/^$/d' | wc -l | tr -d ' ')"
  if [ "$line_count" -ne 1 ]; then
    die "expected exactly 1 checksum entry for '$asset_name' in SHA256SUMS.txt, found $line_count"
  fi
  printf '%s\n' "$expected" | grep -Eq '^[0-9a-f]{64}$' || die "malformed SHA-256 entry for '$asset_name' in SHA256SUMS.txt"
  printf '%s\n' "$expected"
}

verify_asset_sha256() {
  sums_file="$1"
  asset_path="$2"
  asset_name="$3"
  [ -s "$asset_path" ] || die "downloaded asset '$asset_name' is empty or missing"
  want_hash="$(lookup_expected_sha256 "$sums_file" "$asset_name")"
  got_hash="$(compute_sha256 "$asset_path")"
  if [ "$got_hash" != "$want_hash" ]; then
    die "SHA-256 verification failed for '$asset_name': expected $want_hash, got $got_hash"
  fi
}

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/mynote-install.XXXXXX")"
cleanup() {
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM

SUMS_FILE="${TMP_DIR}/SHA256SUMS.txt"
ARCHIVE_FILE="${TMP_DIR}/${ARCHIVE_NAME}"

printf 'Downloading %s and SHA256SUMS.txt (%s)...\n' "$ARCHIVE_NAME" "$TAG"
http_download "$SUMS_URL" "$SUMS_FILE"
[ -s "$SUMS_FILE" ] || die "downloaded SHA256SUMS.txt is empty"

http_download "$ARCHIVE_URL" "$ARCHIVE_FILE"
verify_asset_sha256 "$SUMS_FILE" "$ARCHIVE_FILE" "$ARCHIVE_NAME"

if [ "$INSTALL_MACOS_APP" -eq 1 ]; then
  MACOS_ZIP_FILE="${TMP_DIR}/${MACOS_APP_ZIP}"
  printf 'Downloading %s (%s)...\n' "$MACOS_APP_ZIP" "$TAG"
  http_download "$MACOS_APP_URL" "$MACOS_ZIP_FILE"
  verify_asset_sha256 "$SUMS_FILE" "$MACOS_ZIP_FILE" "$MACOS_APP_ZIP"
fi

EXTRACT_DIR="${TMP_DIR}/extract"
mkdir -p "$EXTRACT_DIR"
tar -xzf "$ARCHIVE_FILE" -C "$EXTRACT_DIR"

STAGE_DIR="${EXTRACT_DIR}/mynote-${TARGET}"
if [ ! -d "$STAGE_DIR" ] && [ -f "${EXTRACT_DIR}/mynote" ]; then
  STAGE_DIR="$EXTRACT_DIR"
fi
[ -f "${STAGE_DIR}/mynote" ] && [ -s "${STAGE_DIR}/mynote" ] || die "archive '$ARCHIVE_NAME' is missing non-empty mynote binary"

if [ "$INSTALL_MACOS_APP" -eq 1 ]; then
  MACOS_EXTRACT_DIR="${TMP_DIR}/macos-app"
  mkdir -p "$MACOS_EXTRACT_DIR"
  if command -v ditto >/dev/null 2>&1; then
    ditto -x -k "$MACOS_ZIP_FILE" "$MACOS_EXTRACT_DIR"
  elif command -v unzip >/dev/null 2>&1; then
    unzip -q "$MACOS_ZIP_FILE" -d "$MACOS_EXTRACT_DIR"
  else
    die "neither ditto nor unzip is available to extract $MACOS_APP_ZIP"
  fi
  [ -d "${MACOS_EXTRACT_DIR}/MyNote.app" ] || die "archive '$MACOS_APP_ZIP' did not unpack MyNote.app"
fi

# --- All downloads & cryptographic checks succeeded; apply idempotent local mutations ---

TARGET_BIN="${BIN_DIR}/mynote"
if [ "$IS_INITIALIZED" -eq 1 ] && [ -f "$TARGET_BIN" ]; then
  BACKUP_DIR="${DATA_DIR}/backups"
  mkdir -p "$BACKUP_DIR"
  chmod 700 "$BACKUP_DIR" 2>/dev/null || true
  BACKUP_TMP="${BACKUP_DIR}/.mynote.prev.tmp.$$"
  cp -p "$TARGET_BIN" "$BACKUP_TMP"
  chmod 755 "$BACKUP_TMP"
  mv -f "$BACKUP_TMP" "${BACKUP_DIR}/mynote.prev"
  printf 'Backed up previous binary to %s/mynote.prev\n' "$BACKUP_DIR"
fi

mkdir -p "$BIN_DIR"
BIN_TMP="${BIN_DIR}/.mynote.new.$$"
cp "${STAGE_DIR}/mynote" "$BIN_TMP"
chmod 755 "$BIN_TMP"
mv -f "$BIN_TMP" "$TARGET_BIN"
printf 'Installed %s\n' "$TARGET_BIN"

if [ -f "${STAGE_DIR}/mynote-desktop" ] && [ -s "${STAGE_DIR}/mynote-desktop" ]; then
  DESKTOP_BIN="${BIN_DIR}/mynote-desktop"
  if [ "$IS_INITIALIZED" -eq 1 ] && [ -f "$DESKTOP_BIN" ]; then
    BACKUP_DIR="${DATA_DIR}/backups"
    mkdir -p "$BACKUP_DIR"
    chmod 700 "$BACKUP_DIR" 2>/dev/null || true
    DESKTOP_BACKUP_TMP="${BACKUP_DIR}/.mynote-desktop.prev.tmp.$$"
    cp -p "$DESKTOP_BIN" "$DESKTOP_BACKUP_TMP"
    chmod 755 "$DESKTOP_BACKUP_TMP"
    mv -f "$DESKTOP_BACKUP_TMP" "${BACKUP_DIR}/mynote-desktop.prev"
  fi
  DESKTOP_TMP="${BIN_DIR}/.mynote-desktop.new.$$"
  cp "${STAGE_DIR}/mynote-desktop" "$DESKTOP_TMP"
  chmod 755 "$DESKTOP_TMP"
  mv -f "$DESKTOP_TMP" "$DESKTOP_BIN"
  printf 'Installed %s\n' "$DESKTOP_BIN"

  if [ "$OS_NAME" = "Linux" ] && [ -f "${STAGE_DIR}/deploy/linux/dev.mynote.desktop.desktop" ]; then
    XDG_APP_BASE="${XDG_DATA_HOME:-${HOME%/}/.local/share}"
    APPS_XDG_DIR="${XDG_APP_BASE%/}/applications"
    ICONS_XDG_DIR="${XDG_APP_BASE%/}/icons/hicolor/scalable/apps"
    mkdir -p "$APPS_XDG_DIR" "$ICONS_XDG_DIR"
    DESKTOP_ENTRY_TMP="${APPS_XDG_DIR}/.dev.mynote.desktop.desktop.new.$$"
    awk -v bin_path="$DESKTOP_BIN" '
      BEGIN { gsub(/\\/, "\\\\", bin_path); gsub(/&/, "\\&", bin_path) }
      { gsub(/^Exec=mynote-desktop/, "Exec=" bin_path); print }
    ' "${STAGE_DIR}/deploy/linux/dev.mynote.desktop.desktop" > "$DESKTOP_ENTRY_TMP"
    chmod 644 "$DESKTOP_ENTRY_TMP"
    mv -f "$DESKTOP_ENTRY_TMP" "${APPS_XDG_DIR}/dev.mynote.desktop.desktop"
    if [ -f "${STAGE_DIR}/deploy/linux/dev.mynote.desktop.svg" ]; then
      cp "${STAGE_DIR}/deploy/linux/dev.mynote.desktop.svg" "${ICONS_XDG_DIR}/dev.mynote.desktop.svg"
      chmod 644 "${ICONS_XDG_DIR}/dev.mynote.desktop.svg"
    fi
    printf 'Installed desktop entry %s/dev.mynote.desktop.desktop\n' "$APPS_XDG_DIR"
  fi
fi

# Refresh ONLY already-installed official plugins; never force-install unchosen plugins
# and never touch plugin_options.json.
PLUGINS_ROOT="${CONFIG_DIR}/mynote/plugins"
if [ -d "${STAGE_DIR}/plugins" ] && [ -d "$PLUGINS_ROOT" ]; then
  for src_plugin in "${STAGE_DIR}/plugins"/*; do
    [ -d "$src_plugin" ] || continue
    [ -f "${src_plugin}/plugin.toml" ] || continue
    plugin_id="$(basename "$src_plugin")"
    dst_plugin="${PLUGINS_ROOT}/${plugin_id}"
    [ -d "$dst_plugin" ] || continue

    for src_item in "${src_plugin}/plugin.toml" "${src_plugin}"/*.wasm "${src_plugin}"/*.py; do
      [ -f "$src_item" ] || continue
      item_name="$(basename "$src_item")"
      item_tmp="${dst_plugin}/.${item_name}.new.$$"
      cp "$src_item" "$item_tmp"
      chmod 644 "$item_tmp"
      mv -f "$item_tmp" "${dst_plugin}/${item_name}"
    done
    printf 'Refreshed installed official plugin: %s\n' "$plugin_id"
  done
fi

# Install daemon service template when absent (without loading or starting it prematurely).
if [ "$OS_NAME" = "Darwin" ] && [ -f "${STAGE_DIR}/deploy/launchd/com.mynote.daemon.plist" ]; then
  LAUNCHD_DIR="${MYNOTE_LAUNCHD_DIR:-${HOME%/}/Library/LaunchAgents}"
  PLIST_DST="${LAUNCHD_DIR%/}/com.mynote.daemon.plist"
  if [ ! -f "$PLIST_DST" ]; then
    mkdir -p "$LAUNCHD_DIR" "${HOME%/}/Library/Logs/mynote"
    chmod 700 "${HOME%/}/Library/Logs/mynote" 2>/dev/null || true
    PLIST_TMP="${LAUNCHD_DIR%/}/.com.mynote.daemon.plist.new.$$"
    awk -v bin_path="$TARGET_BIN" -v home_dir="${HOME%/}" '
      BEGIN {
        gsub(/\\/, "\\\\", bin_path)
        gsub(/&/, "\\&", bin_path)
        gsub(/\\/, "\\\\", home_dir)
        gsub(/&/, "\\&", home_dir)
      }
      {
        gsub(/\/opt\/homebrew\/bin\/mynote/, bin_path)
        gsub(/__HOME__/, home_dir)
        print
      }
    ' "${STAGE_DIR}/deploy/launchd/com.mynote.daemon.plist" > "$PLIST_TMP"
    chmod 644 "$PLIST_TMP"
    mv -f "$PLIST_TMP" "$PLIST_DST"
    printf 'Installed LaunchAgent template: %s\n' "$PLIST_DST"
  fi
elif [ "$OS_NAME" = "Linux" ] && [ -f "${STAGE_DIR}/deploy/systemd/mynote-daemon.service" ]; then
  SYSTEMD_DIR="${CONFIG_DIR}/systemd/user"
  UNIT_DST="${SYSTEMD_DIR}/mynote-daemon.service"
  if [ ! -f "$UNIT_DST" ]; then
    mkdir -p "$SYSTEMD_DIR"
    UNIT_TMP="${SYSTEMD_DIR}/.mynote-daemon.service.new.$$"
    awk -v bin_path="$TARGET_BIN" '
      BEGIN {
        gsub(/\\/, "\\\\", bin_path)
        gsub(/&/, "\\&", bin_path)
      }
      {
        gsub(/\/usr\/bin\/mynote/, bin_path)
        print
      }
    ' "${STAGE_DIR}/deploy/systemd/mynote-daemon.service" > "$UNIT_TMP"
    chmod 644 "$UNIT_TMP"
    mv -f "$UNIT_TMP" "$UNIT_DST"
    printf 'Installed systemd user unit template: %s\n' "$UNIT_DST"
  fi
fi

APP_WAS_RUNNING=0
APP_DST=""
if [ "$INSTALL_MACOS_APP" -eq 1 ]; then
  mkdir -p "$APPS_DIR"
  APP_DST="${APPS_DIR}/MyNote.app"
  if [ "$NO_SERVICE_RESTART" -eq 0 ] && command -v pgrep >/dev/null 2>&1 && pgrep -x MyNote >/dev/null 2>&1; then
    APP_WAS_RUNNING=1
    killall MyNote 2>/dev/null || true
    # Brief wait so the old app bundle releases open handles before replacement.
    i=0
    while [ "$i" -lt 20 ] && pgrep -x MyNote >/dev/null 2>&1; do
      sleep 0.1
      i=$((i + 1))
    done
  fi
  APP_STAGE="${APPS_DIR}/.MyNote.app.new.$$"
  rm -rf "$APP_STAGE"
  if command -v ditto >/dev/null 2>&1; then
    ditto "${MACOS_EXTRACT_DIR}/MyNote.app" "$APP_STAGE"
  else
    cp -R "${MACOS_EXTRACT_DIR}/MyNote.app" "$APP_STAGE"
  fi
  xattr -dr com.apple.quarantine "$APP_STAGE" 2>/dev/null || true
  rm -rf "$APP_DST"
  mv "$APP_STAGE" "$APP_DST"
  xattr -dr com.apple.quarantine "$APP_DST" 2>/dev/null || true
  printf 'Updated %s\n' "$APP_DST"
fi

INSTALLED_VER="$("$TARGET_BIN" --version)"
printf 'Verified binary: %s\n' "$INSTALLED_VER"

if [ "$IS_INITIALIZED" -eq 1 ]; then
  if [ "$NO_SERVICE_RESTART" -eq 0 ]; then
    if [ "$OS_NAME" = "Darwin" ] && command -v launchctl >/dev/null 2>&1; then
      UID_NUM="$(id -u)"
      if launchctl print "gui/${UID_NUM}/com.mynote.daemon" >/dev/null 2>&1; then
        launchctl kickstart -k "gui/${UID_NUM}/com.mynote.daemon"
        printf 'Restarted launchd service gui/%s/com.mynote.daemon\n' "$UID_NUM"
      fi
    elif [ "$OS_NAME" = "Linux" ] && command -v systemctl >/dev/null 2>&1; then
      systemctl --user daemon-reload >/dev/null 2>&1 || true
      if systemctl --user is-active --quiet mynote-daemon.service 2>/dev/null; then
        systemctl --user restart mynote-daemon.service
        printf 'Restarted systemd user service mynote-daemon.service\n'
      fi
    fi

    if [ "$INSTALL_MACOS_APP" -eq 1 ] && [ -n "$APP_DST" ] && command -v open >/dev/null 2>&1; then
      if [ "$APP_WAS_RUNNING" -eq 1 ] || [ "${MYNOTE_RELAUNCH_DESKTOP:-0}" = "1" ]; then
        if [ "${MYNOTE_ACTIVATE_AFTER_UPGRADE:-0}" = "1" ]; then
          open "$APP_DST" 2>/dev/null || true
        else
          open -g "$APP_DST" 2>/dev/null || true
        fi
        printf 'Restarted %s\n' "$APP_DST"
      fi
    elif [ "$OS_NAME" = "Linux" ] && [ "${MYNOTE_RELAUNCH_DESKTOP:-0}" = "1" ] && [ -x "${BIN_DIR}/mynote-desktop" ]; then
      if command -v pkill >/dev/null 2>&1; then
        pkill -x mynote-desktop 2>/dev/null || true
        sleep 0.2
      fi
      nohup "${BIN_DIR}/mynote-desktop" --activate >/dev/null 2>&1 &
      printf 'Restarted %s/mynote-desktop\n' "$BIN_DIR"
    fi
  fi
else
  if [ -e "$DB_PATH" ]; then
    die "anti-wipe invariant violated: '$DB_PATH' was unexpectedly created during fresh install"
  fi
  printf 'Fresh installation complete (database not created and daemon not started prematurely).\n'
  printf 'Next: run "mynote device bootstrap --url <worker-url>", "mynote space create <invite>", or "mynote device claim", then start the daemon and run "mynote open".\n'
fi
