#!/usr/bin/env bash
# Builds the app (scripts/bundle.sh) and packs it into dist/OpenWatch-<version>.dmg: a disk image with the app and a
# shortcut to Applications to drag it onto. Run it on a Mac.
set -euo pipefail

cd "$(dirname "$0")/.."
[ "$(uname)" = "Darwin" ] || { echo "The dmg is macOS only." >&2; exit 1; }

scripts/bundle.sh
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
dmg="dist/OpenWatch-${version}.dmg"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT

cp -R "dist/OpenWatch.app" "$stage/"
ln -s /Applications "$stage/Applications"
rm -f "$dmg"
hdiutil create -volname "OpenWatch" -srcfolder "$stage" -ov -format UDZO "$dmg" >/dev/null
hdiutil verify "$dmg" >/dev/null
echo "Built $dmg ($(du -h "$dmg" | cut -f1))"
echo "sha256 $(shasum -a 256 "$dmg" | cut -d' ' -f1)  (put it, the version and the size in cms/apps/web/components/marketing/landing/download/content.ts)"
