#!/usr/bin/env bash
# Packs the Google Docs extension (extension/) into a zip for the Chrome Web
# Store: dist/emendo-docs-<version>.zip, without the tests and the README.
# The "key" field of the manifest, if set for development, is left out, as the
# store refuses an upload that has one (see extension/README.md).
#
# Usage:
#   scripts/pack-extension.sh
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
src="$root/extension"
version="$(node -p "require('$src/manifest.json').version")"
out="$root/dist/emendo-docs-$version.zip"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT

cp -R "$src/." "$stage/"
rm -rf "$stage/test" "$stage/README.md"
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
