#!/bin/zsh
# Builds the Rust app and wraps it as tmp/rp-app/PPLAY.app, signed ad hoc, for running on
# this Mac. Its own bundle id for now, so it sits beside the SwiftUI app; the in-place swap
# takes dev.couchjet.app (docs/mac-rust-app.md, phase 7).
#
#   crates/rp-app/bundle.sh [--release]
#
# Start it with `open`, not by running the executable from a terminal: macOS then asks Local
# Network access for the app itself. Run from a terminal, the terminal's access applies, and
# without it the console never answers ("no answer; sending wake-ups").
#   open -n --env RP_VERBOSE=1 "tmp/rp-app/PPLAY.app" --args <console address> <pairing file>
set -euo pipefail
cd "$(dirname "$0")/../.."
profile=debug
if [[ "${1:-}" == "--release" ]]; then
  cargo build -p rp-app --release
  profile=release
else
  cargo build -p rp-app
fi
app="tmp/rp-app/PPLAY.app"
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
  <key>CFBundleName</key><string>PPLAY</string>
  <key>CFBundleDisplayName</key><string>PPLAY</string>
  <key>CFBundleIconFile</key><string>PPLAY</string>
  <!-- The app's languages, as the SwiftUI app's catalog has them: AppKit words its own items
       (Enter Full Screen, the Services menu) in the first of these the person prefers. -->
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleLocalizations</key><array><string>en</string><string>zh-Hans</string></array>
  <key>CFBundlePackageType</key><string>APPL</string>
  <!-- A game, with Game Mode, as the SwiftUI app's: in full screen the system gives it the CPU
       and GPU first and polls Bluetooth controllers twice as often. -->
  <key>LSApplicationCategoryType</key><string>public.app-category.games</string>
  <key>LSSupportsGameMode</key><true/>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>15.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key><string>Couchjet finds and connects to your PlayStation on this network.</string>
  <key>NSBonjourServices</key><array><string>_rp._udp</string></array>
  <key>NSBluetoothAlwaysUsageDescription</key><string>PPLAY reads your controller's battery level over Bluetooth, so it can show it while you play.</string>
</dict>
</plist>
PLIST
# The permission prompts in Chinese, as the SwiftUI app's (apps/apple/Mac/zh-Hans.lproj).
mkdir -p "$app/Contents/Resources/zh-Hans.lproj"
grep -E '^"NS(Bluetooth|LocalNetwork)' apps/apple/Mac/zh-Hans.lproj/InfoPlist.strings | sed 's/PPlayer/PPLAY/g' > "$app/Contents/Resources/zh-Hans.lproj/InfoPlist.strings"
# The icon, drawn by crates/rp-app/icon/make.swift.
cp crates/rp-app/icon/PPLAY.icns "$app/Contents/Resources/"
codesign --force --sign - "$app"
echo "$app"
