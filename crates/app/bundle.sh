#!/bin/zsh
# Builds the Rust app and wraps it as tmp/app/PPLAY.app, signed ad hoc, for running on
# this Mac. Its own bundle id for now, so it sits beside an installed SwiftUI app
# (dev.couchjet.app; docs/mac-rust-app.md, phase 7).
#
#   crates/app/bundle.sh [--release | --install]
#
# --install also puts a release build in /Applications, under an identity of its own
# (dev.couchjet.pplay): macOS keeps its Local Network rule by that, and two apps sharing one get in
# each other's way (2026-12-25). Settings and consoles are shared by both.
#
# Start it with `open`, not by running the executable from a terminal: macOS then asks Local
# Network access for the app itself. Run from a terminal, the terminal's access applies, and
# without it the console never answers ("no answer; sending wake-ups").
#   open -n --env RP_VERBOSE=1 "tmp/app/PPLAY.app" --args <console address> <pairing file>
set -euo pipefail
cd "$(dirname "$0")/../.."
profile=debug
if [[ "${1:-}" == "--release" || "${1:-}" == "--install" ]]; then
  cargo build -p app --release
  profile=release
else
  cargo build -p app
fi
app="tmp/app/PPLAY.app"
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
# The permission prompts in Chinese.
mkdir -p "$app/Contents/Resources/zh-Hans.lproj"
cat > "$app/Contents/Resources/zh-Hans.lproj/InfoPlist.strings" <<'STRINGS'
"NSBluetoothAlwaysUsageDescription" = "PPLAY 通过蓝牙读取手柄电量，以便在游戏时显示。";
"NSLocalNetworkUsageDescription" = "PPLAY 会在你的网络中查找 PlayStation 主机，以便你在这台 Mac 上游玩。";
STRINGS
# The icon, drawn by crates/app/icon/make.swift.
cp crates/app/icon/PPLAY.icns "$app/Contents/Resources/"
codesign --force --sign - "$app"
echo "$app"
if [[ "${1:-}" == "--install" ]]; then
  there="/Applications/PPLAY.app"
  if pgrep -qf "^$there/Contents/MacOS/"; then
    echo "Quit PPLAY first: it is running from $there" >&2
    exit 1
  fi
  # Whole before it takes the place of the one there.
  new="/Applications/.PPLAY-new.app"
  rm -rf "$new"
  ditto "$app" "$new"
  /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier dev.couchjet.pplay" "$new/Contents/Info.plist"
  codesign --force --sign - "$new"
  rm -rf "$there"
  mv "$new" "$there"
  echo "$there"
fi
