#!/usr/bin/env bash
# Fast macOS dev loop for Emendo.
#
# Builds the Rust binary in Tauri "dev" mode (it loads the UI from the Vite dev
# server, so frontend edits hot-reload), wraps it in a minimal .app bundle and
# signs it with a stable Apple Development identity. Because the signature's
# designated requirement no longer depends on the binary hash, macOS keeps the
# Accessibility permission across rebuilds — grant it once for
# "Emendo Dev.app" and you're done.
#
# Usage:
#   scripts/dev-app.sh            build, sign, (re)start Vite if needed, relaunch
#   scripts/dev-app.sh --stop     quit the dev app and the Vite server it started
#
# Environment:
#   APPLE_SIGNING_IDENTITY  codesign identity (default: first "Apple Development" identity)
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/src-tauri/target.nosync/dev-app"
# The bundle lives outside ~/Documents: iCloud's file provider keeps adding
# Finder info to bundles there (even under *.nosync), which codesign rejects.
APP="$HOME/Library/Developer/Emendo/Emendo Dev.app"
BUNDLE_ID="org.emendo.app.dev"
# launchd may not write into ~/Documents (TCC), so the native log lives here.
LOG="$HOME/Library/Logs/Emendo/dev.log"
VITE_LOG="$OUT/vite.log"
VITE_PID_FILE="$OUT/vite.pid"
PORT=1420

mkdir -p "$OUT" "$(dirname "$LOG")" "$(dirname "$APP")"

stop_app() {
  pkill -f "Emendo Dev.app/Contents/MacOS/emendo" 2>/dev/null || true
  for _ in {1..20}; do
    pgrep -f "Emendo Dev.app/Contents/MacOS/emendo" >/dev/null || return 0
    sleep 0.1
  done
  pkill -9 -f "Emendo Dev.app/Contents/MacOS/emendo" 2>/dev/null || true
}

if [[ "${1:-}" == "--stop" ]]; then
  stop_app
  if [[ -f "$VITE_PID_FILE" ]]; then
    kill "$(cat "$VITE_PID_FILE")" 2>/dev/null || true
    rm -f "$VITE_PID_FILE"
  fi
  echo "Stopped Emendo Dev."
  exit 0
fi

IDENTITY="${APPLE_SIGNING_IDENTITY:-}"
if [[ -z "$IDENTITY" ]]; then
  IDENTITY="$(security find-identity -v -p codesigning | sed -n 's/.*"\(Apple Development: [^"]*\)".*/\1/p' | head -1)"
fi
if [[ -z "$IDENTITY" ]]; then
  echo "No 'Apple Development' signing identity found. Set APPLE_SIGNING_IDENTITY." >&2
  exit 1
fi

# Vite 7 needs Node >= 20.19. If the active node is older, switch to the
# project's .nvmrc via nvm (nvm.sh is not `set -u` clean).
node_major() { node -p 'process.versions.node.split(".")[0]' 2>/dev/null || echo 0; }
if [[ "$(node_major)" -lt 20 ]]; then
  NVM_SH="${NVM_DIR:-$HOME/.nvm}/nvm.sh"
  if [[ -s "$NVM_SH" ]]; then
    set +u
    # shellcheck source=/dev/null
    source "$NVM_SH"
    cd "$ROOT" && nvm use --silent >/dev/null
    set -u
  fi
  if [[ "$(node_major)" -lt 20 ]]; then
    echo "Node $(node --version 2>/dev/null) is too old; Vite needs Node >= 20.19 (see .nvmrc)." >&2
    exit 1
  fi
fi

# 1. Vite dev server (serves the UI for both windows, with HMR).
if ! lsof -nP -iTCP:$PORT -sTCP:LISTEN >/dev/null 2>&1; then
  echo "▸ Starting Vite on :$PORT (log: $VITE_LOG)"
  # Fully detach (no inherited stdin/stdout), so callers piping this
  # script's output don't wait for Vite to exit.
  (cd "$ROOT" && nohup npm run dev </dev/null >"$VITE_LOG" 2>&1 & echo $! >"$VITE_PID_FILE")
  for _ in {1..50}; do
    lsof -nP -iTCP:$PORT -sTCP:LISTEN >/dev/null 2>&1 && break
    sleep 0.2
  done
fi

# 2. Rust binary in dev mode (no custom-protocol feature => uses devUrl).
echo "▸ cargo build"
cargo build --manifest-path "$ROOT/src-tauri/Cargo.toml"

# 3. Minimal bundle. Copy (not symlink) so the signature covers the real file.
mkdir -p "$APP/Contents/MacOS"
cp "$ROOT/src-tauri/target.nosync/debug/emendo" "$APP/Contents/MacOS/emendo"
cat >"$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDisplayName</key><string>Emendo Dev</string>
  <key>CFBundleExecutable</key><string>emendo</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Emendo Dev</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>0</string>
  <key>LSMinimumSystemVersion</key><string>10.13</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSUIElement</key><true/>
</dict>
</plist>
PLIST

echo "▸ codesign ($IDENTITY)"
# Extended attributes (Finder info, provenance) make codesign refuse the bundle.
xattr -cr "$APP"
codesign --force --sign "$IDENTITY" --identifier "$BUNDLE_ID" "$APP"

# 4. Relaunch through LaunchServices so the app is its own "responsible
#    process" for TCC (launching the binary from a shell would attribute the
#    Accessibility check to the terminal instead).
stop_app
# Keep the previous run's log: after a hang or crash it holds the evidence.
[ -f "$LOG" ] && mv "$LOG" "${LOG%.log}.previous.log"
: >"$LOG"
open -n --stdout "$LOG" --stderr "$LOG" "$APP"
echo "▸ Launched. Native log: $LOG"
