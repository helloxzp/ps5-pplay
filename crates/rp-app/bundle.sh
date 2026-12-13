#!/bin/zsh
# Builds the Rust app and wraps it as tmp/rp-app/Couchjet RS.app, signed ad hoc, for running on
# this Mac. Its own bundle id for now, so it sits beside the SwiftUI app; the in-place swap
# takes dev.couchjet.app (docs/mac-rust-app.md, phase 7).
#
#   crates/rp-app/bundle.sh [--release]
set -euo pipefail
cd "$(dirname "$0")/../.."
profile=debug
if [[ "${1:-}" == "--release" ]]; then
  cargo build -p rp-app --release
  profile=release
else
  cargo build -p rp-app
fi
app="tmp/rp-app/Couchjet RS.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "target/$profile/couchjet" "$app/Contents/MacOS/couchjet"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>couchjet</string>
  <key>CFBundleIdentifier</key><string>dev.couchjet.rs</string>
  <key>CFBundleName</key><string>Couchjet RS</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>15.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key><string>Couchjet finds and connects to your PlayStation on this network.</string>
  <key>NSBonjourServices</key><array><string>_rp._udp</string></array>
</dict>
</plist>
PLIST
codesign --force --sign - "$app"
echo "$app"
