#!/usr/bin/env bash
# Builds "OpenWatch.app" in ops/app/dist: the release binary, Info.plist (name, id, version) and the icon. Run it on a
# Mac, from anywhere. Without a bundle macOS shows the bare binary name ("ops-app") and a generic Dock icon.
#
#   ops/app/scripts/bundle.sh            build and assemble
#   ops/app/scripts/bundle.sh --open     ... and open it
#
# The bundle is signed ad hoc (no Apple Developer account): fine on this Mac. Another Mac will ask for a right-click >
# Open the first time; a developer-signed and notarised build is the next step.
set -euo pipefail

cd "$(dirname "$0")/.."
[ "$(uname)" = "Darwin" ] || { echo "The bundle is macOS only." >&2; exit 1; }

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
cargo build --release

app="dist/OpenWatch.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/ops-app "$app/Contents/MacOS/OpenWatch"
cp assets/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"
sed "s#<key>CFBundleShortVersionString</key><string>[^<]*</string>#<key>CFBundleShortVersionString</key><string>${version}</string>#" assets/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist" >/dev/null
codesign --force --deep --sign - "$app" >/dev/null 2>&1 || echo "Note: could not sign the bundle (it still runs here)." >&2

echo "Built $app (version $version)"
[ "${1:-}" = "--open" ] && open "$app"
exit 0
