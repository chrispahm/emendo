#!/usr/bin/env bash
# Builds a signed and notarized Emendo DMG for distribution.
#
# Tauri builds the release app, signs it with the Developer ID certificate
# (hardened runtime) and notarizes and staples the app. This script then
# notarizes and staples the DMG as well, so Gatekeeper accepts it offline.
#
# With the update key it also writes the update files: the signed app
# archive (.app.tar.gz + .sig) and latest.json, which installed copies read
# from the newest GitHub release (plugins.updater in tauri.conf.json).
# --publish then creates the GitHub release v<version> from HEAD (which must
# be pushed) with the DMG and the update files, or adds them to it.
#
# Usage:
#   scripts/release.sh [--publish]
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
#   EMENDO_UPDATER_KEY      private update key (default: emendo-updater.key in the
#                           checkout, its password in emendo-updater.password next to it)
#   TAURI_SIGNING_PRIVATE_KEY, TAURI_SIGNING_PRIVATE_KEY_PASSWORD
#                           the key itself instead of the file (set in CI)
set -euo pipefail

PUBLISH=0
for arg in "$@"; do
  case "$arg" in
    --publish) PUBLISH=1 ;;
    *) echo "Unknown argument: $arg" >&2; exit 1 ;;
  esac
done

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

# The update signature needs the private update key.
KEY_FILE="${EMENDO_UPDATER_KEY:-$ROOT/emendo-updater.key}"
if [[ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" && -f "$KEY_FILE" ]]; then
  export TAURI_SIGNING_PRIVATE_KEY="$(cat "$KEY_FILE")"
  PASSWORD_FILE="${KEY_FILE%.key}.password"
  if [[ -f "$PASSWORD_FILE" ]]; then
    export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$(tr -d '\n' <"$PASSWORD_FILE")"
  fi
fi
BUILD_CONFIG=()
if [[ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ]]; then
  BUILD_CONFIG=(--config '{"bundle":{"createUpdaterArtifacts":true}}')
elif [[ "$PUBLISH" == 1 ]]; then
  echo "No update key at $KEY_FILE: installed copies could not update to this release." >&2
  exit 1
else
  echo "⚠ No update key at $KEY_FILE: building without update files." >&2
fi

echo "▸ Building Emendo $VERSION, signed by $IDENTITY"
(cd "$ROOT" && npx tauri build --bundles app,dmg ${BUILD_CONFIG[@]+"${BUILD_CONFIG[@]}"})

DMG="$(ls -t "$CARGO_TARGET_DIR"/release/bundle/dmg/Emendo_"$VERSION"_*.dmg | head -1)"

echo "▸ Notarizing $(basename "$DMG")"
xcrun notarytool submit "$DMG" --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID" --wait
xcrun stapler staple "$DMG"

echo "▸ Checking with Gatekeeper"
spctl --assess --type open --context context:primary-signature --verbose=2 "$DMG"

ASSETS=("$DMG")
ARCHIVE="$CARGO_TARGET_DIR/release/bundle/macos/Emendo.app.tar.gz"
if [[ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ]]; then
  # One name per version and architecture, so a release can carry several.
  ARCH="$(uname -m | sed 's/arm64/aarch64/')"
  UPDATE="$CARGO_TARGET_DIR/release/bundle/macos/Emendo_${VERSION}_${ARCH}.app.tar.gz"
  cp "$ARCHIVE" "$UPDATE"
  cp "$ARCHIVE.sig" "$UPDATE.sig"
  LATEST="$CARGO_TARGET_DIR/release/bundle/macos/latest.json"
  # Keeps the other platforms of a latest.json already in the release
  # (the Windows installer is built and uploaded separately).
  EXISTING="$(mktemp)"
  if [[ "$PUBLISH" == 1 ]]; then
    gh release download "v$VERSION" --pattern latest.json --output "$EXISTING" --clobber 2>/dev/null || true
  fi
  node - "$EXISTING" "$LATEST" "$VERSION" "darwin-$ARCH" "$UPDATE" <<'JS'
const fs = require("fs");
const [existing, out, version, platform, archive] = process.argv.slice(2);
let manifest = {};
try { manifest = JSON.parse(fs.readFileSync(existing, "utf8")); } catch {}
if (manifest.version !== version) manifest = {};
const name = require("path").basename(archive);
manifest = {
  version,
  notes: manifest.notes ?? "",
  pub_date: new Date().toISOString().replace(/\.\d+Z$/, "Z"),
  platforms: {
    ...manifest.platforms,
    [platform]: {
      signature: fs.readFileSync(`${archive}.sig`, "utf8").trim(),
      url: `https://github.com/chrispahm/emendo/releases/download/v${version}/${name}`,
    },
  },
};
fs.writeFileSync(out, JSON.stringify(manifest, null, 2) + "\n");
JS
  rm -f "$EXISTING"
  ASSETS+=("$UPDATE" "$UPDATE.sig" "$LATEST")
  echo "▸ Update files: $(basename "$UPDATE"), latest.json"
fi

if [[ "$PUBLISH" == 1 ]]; then
  COMMIT="$(git -C "$ROOT" rev-parse HEAD)"
  if ! git -C "$ROOT" branch -r --contains "$COMMIT" | grep -q .; then
    echo "HEAD ($COMMIT) is not pushed; push it before publishing." >&2
    exit 1
  fi
  if gh release view "v$VERSION" >/dev/null 2>&1; then
    echo "▸ Adding the files to the release v$VERSION"
    gh release upload "v$VERSION" "${ASSETS[@]}" --clobber
  else
    echo "▸ Publishing the release v$VERSION"
    gh release create "v$VERSION" "${ASSETS[@]}" --title "Emendo $VERSION" --generate-notes --target "$COMMIT"
  fi
fi

echo "▸ Done: $DMG"
if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
  echo "dmg=$DMG" >>"$GITHUB_OUTPUT"
fi
