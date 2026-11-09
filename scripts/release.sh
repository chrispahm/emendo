#!/usr/bin/env bash
# Builds a signed and notarized Emendo DMG for distribution.
#
# Tauri builds the release app, signs it with the Developer ID certificate
# (hardened runtime) and notarizes and staples the app. This script then
# notarizes and staples the DMG as well, so Gatekeeper accepts it offline.
#
# Usage:
#   scripts/release.sh
#
# Prerequisites (one-time):
#   - a "Developer ID Application" identity in the login keychain
#   - the app-specific password of the Apple ID in the keychain:
#       security add-generic-password -a "<apple-id>" -s emendo-notarize -w
#
# Environment (all optional):
#   APPLE_SIGNING_IDENTITY  codesign identity (default: first "Developer ID Application" identity)
#   APPLE_ID                Apple ID for notarization (default: account of the keychain item)
#   APPLE_PASSWORD          app-specific password (default: from the keychain item; set in CI)
#   APPLE_TEAM_ID           team ID (default: taken from the identity's name)
#   EMENDO_RELEASE_DIR      build directory (default: ~/Library/Developer/Emendo/release)
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
KEYCHAIN_SERVICE="emendo-notarize"
# Outside ~/Documents: iCloud's file provider adds Finder info to bundles
# there, which codesign rejects.
export CARGO_TARGET_DIR="${EMENDO_RELEASE_DIR:-$HOME/Library/Developer/Emendo/release}"

IDENTITY="${APPLE_SIGNING_IDENTITY:-}"
if [[ -z "$IDENTITY" ]]; then
  IDENTITY="$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -1)"
fi
if [[ -z "$IDENTITY" ]]; then
  echo "No 'Developer ID Application' signing identity found. Set APPLE_SIGNING_IDENTITY." >&2
  exit 1
fi

TEAM_ID="${APPLE_TEAM_ID:-$(sed -n 's/.*(\([A-Z0-9]*\))$/\1/p' <<<"$IDENTITY")}"
APPLE_ID_VALUE="${APPLE_ID:-$(security find-generic-password -s "$KEYCHAIN_SERVICE" 2>/dev/null | sed -n 's/.*"acct"<blob>="\(.*\)"/\1/p')}"
PASSWORD="${APPLE_PASSWORD:-$(security find-generic-password -s "$KEYCHAIN_SERVICE" -w 2>/dev/null || true)}"
if [[ -z "$PASSWORD" || -z "$APPLE_ID_VALUE" || -z "$TEAM_ID" ]]; then
  echo "Notarization credentials missing: store the app-specific password with" >&2
  echo "  security add-generic-password -a \"<apple-id>\" -s $KEYCHAIN_SERVICE -w" >&2
  exit 1
fi
export APPLE_SIGNING_IDENTITY="$IDENTITY" APPLE_ID="$APPLE_ID_VALUE" APPLE_PASSWORD="$PASSWORD" APPLE_TEAM_ID="$TEAM_ID"

VERSION="$(node -p "require('$ROOT/src-tauri/tauri.conf.json').version")"
if [[ -n "$(git -C "$ROOT" status --porcelain)" ]]; then
  echo "⚠ The working tree has uncommitted changes; they go into this build." >&2
fi

PRESET="$ROOT/src-tauri/preset/settings.json"
if [[ -f "$PRESET" ]]; then
  node -e 'const c = JSON.parse(require("fs").readFileSync(process.argv[1])); if (!c.base_url) throw new Error("base_url missing")' "$PRESET"
  echo "▸ Including preset settings (model server $(node -p 'require(process.argv[1]).base_url' "$PRESET"))"
else
  echo "▸ No preset settings; fresh installs start with the built-in defaults"
fi

echo "▸ Building Emendo $VERSION, signed by $IDENTITY"
(cd "$ROOT" && npx tauri build --bundles app,dmg)

DMG="$(ls -t "$CARGO_TARGET_DIR"/release/bundle/dmg/Emendo_"$VERSION"_*.dmg | head -1)"

echo "▸ Notarizing $(basename "$DMG")"
xcrun notarytool submit "$DMG" --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID" --wait
xcrun stapler staple "$DMG"

echo "▸ Checking with Gatekeeper"
spctl --assess --type open --context context:primary-signature --verbose=2 "$DMG"

echo "▸ Done: $DMG"
if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
  echo "dmg=$DMG" >>"$GITHUB_OUTPUT"
fi
