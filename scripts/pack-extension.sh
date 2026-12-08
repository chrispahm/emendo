#!/usr/bin/env bash
# Packs the Google Docs extension for the Chrome Web Store and Firefox Add-ons.
# Firefox uses an event page, and older Chrome versions refuse that declaration.
#
# Usage:
#   scripts/pack-extension.sh
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
src="$root/extension"
version="$(node -p 'require(process.argv[1]).version' "$src/manifest.json")"
out="$root/dist/emendo-docs-$version.zip"
firefox="$root/dist/emendo-docs-firefox-$version.xpi"
amo="$root/dist/emendo-docs-firefox-amo-$version.xpi"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT

cp -R "$src/_locales" "$src/icons" "$src/src" "$src/manifest.json" "$stage/"
rm "$stage/src/firefox-paste.js"
find "$stage" -name .DS_Store -delete
node -e '
  const fs = require("fs");
  const file = process.argv[1];
  const manifest = JSON.parse(fs.readFileSync(file, "utf8"));
  delete manifest.key;
  fs.writeFileSync(file, JSON.stringify(manifest, null, 2) + "\n");
' "$stage/manifest.json"

mkdir -p "$root/dist"
rm -f "$out"
(cd "$stage" && zip -qr "$out" .)
echo "$out"

cp "$src/src/firefox-paste.js" "$stage/src/"
node -e '
  const fs = require("node:fs");
  const [file, firefox] = process.argv.slice(1);
  const manifest = JSON.parse(fs.readFileSync(file, "utf8"));
  Object.assign(manifest, JSON.parse(fs.readFileSync(firefox, "utf8")));
  delete manifest.minimum_chrome_version;
  manifest.action.default_title = "__MSG_firefoxSiteAccess__";
  manifest.content_scripts.find(script => script.world === "MAIN").js.push("src/firefox-paste.js");
  fs.writeFileSync(file, JSON.stringify(manifest, null, 2) + "\n");
' "$stage/manifest.json" "$src/manifest.firefox.json"
rm -f "$firefox"
(cd "$stage" && zip -qr "$firefox" .)
echo "$firefox"

# Firefox 140 can show the data consent prompt when installing from AMO.
# The temporary development add-on can still test the APIs from Firefox 128.
node -e '
  const fs = require("node:fs");
  const file = process.argv[1];
  const manifest = JSON.parse(fs.readFileSync(file, "utf8"));
  manifest.browser_specific_settings.gecko.strict_min_version = "140.0";
  fs.writeFileSync(file, JSON.stringify(manifest, null, 2) + "\n");
' "$stage/manifest.json"
rm -f "$amo"
(cd "$stage" && zip -qr "$amo" .)
echo "$amo"
