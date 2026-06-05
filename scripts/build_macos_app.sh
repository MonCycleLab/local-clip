#!/usr/bin/env bash
# Build a self-contained, double-clickable LocalClip.app from the SPM package.
#
# This is a lightweight bundle around the `swift build` product — enough to run
# the app day-to-day on macOS. (The eventual iOS work will introduce a proper
# Xcode workspace hosting both macOS + iOS; this script is the interim path to
# a usable .app.)
#
# Output: desktop-macos/LocalClipMac/dist/LocalClip.app
set -euo pipefail

ROOT="/Volumes/WD2T/dev/localClip"
PKG="$ROOT/desktop-macos/LocalClipMac"
DIST="$PKG/dist"
APP="$DIST/LocalClip.app"

echo "[build] compiling Rust core (release)…"
( cd "$ROOT/core" && cargo build --release -p localclip-ffi >/dev/null )

echo "[build] compiling Swift app (release)…"
( cd "$PKG" && LOCALCLIP_RUST_PROFILE=release swift build -c release >/dev/null )

BIN="$PKG/.build/release/LocalClipApp"
[ -x "$BIN" ] || { echo "[build] ERROR: $BIN not found"; exit 1; }

echo "[build] assembling $APP …"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/LocalClip"

cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>            <string>LocalClip</string>
  <key>CFBundleDisplayName</key>     <string>LocalClip</string>
  <key>CFBundleIdentifier</key>      <string>com.localclip.mac</string>
  <key>CFBundleExecutable</key>      <string>LocalClip</string>
  <key>CFBundlePackageType</key>     <string>APPL</string>
  <key>CFBundleShortVersionString</key> <string>0.2.0</string>
  <key>CFBundleVersion</key>         <string>0.2.0</string>
  <key>LSMinimumSystemVersion</key>  <string>13.0</string>
  <key>NSHighResolutionCapable</key> <true/>
  <!-- LocalClip needs the local network to discover and sync with peers. -->
  <key>NSLocalNetworkUsageDescription</key>
  <string>LocalClip syncs your clipboard with your other devices on this network.</string>
</dict>
</plist>
PLIST

# Ad-hoc codesign so it launches without "damaged app" errors locally.
echo "[build] ad-hoc codesigning…"
codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || echo "[build] (codesign skipped/failed; app may still run)"

echo "[build] done: $APP"
echo "[build] launch with:  open \"$APP\""
