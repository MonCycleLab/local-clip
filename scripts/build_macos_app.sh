#!/usr/bin/env bash
# Build the LocalClip desktop app for macOS (Tauri) and sign it with an
# Apple Development certificate. Not notarized (v0.4.0, D28): fine for your
# own Macs; Developer ID signing and notarization come before a public
# release (plan §1.3 R2).
#
# Usage: scripts/build_macos_app.sh
#   APPLE_SIGNING_IDENTITY  optional; defaults to the first "Apple Development"
#                           identity in the keychain.
#
# Output: desktop/src-tauri/target/release/bundle/{macos/LocalClip.app,dmg/LocalClip_*.dmg}
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT/desktop"

if [ -z "${APPLE_SIGNING_IDENTITY:-}" ]; then
  APPLE_SIGNING_IDENTITY="$(security find-identity -v -p codesigning \
    | sed -n 's/.*"\(Apple Development: [^"]*\)".*/\1/p' | head -1)"
fi
if [ -z "$APPLE_SIGNING_IDENTITY" ]; then
  echo "[build] no Apple Development identity in the keychain; set APPLE_SIGNING_IDENTITY" >&2
  exit 1
fi
export APPLE_SIGNING_IDENTITY
# Make sure no notarization credentials leak in from the environment.
unset APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH

echo "[build] npm ci"
npm ci
echo "[build] tauri build (app + dmg), signing with an Apple Development identity"
npx tauri build --bundles app,dmg

BUNDLE="src-tauri/target/release/bundle"
APP="$BUNDLE/macos/LocalClip.app"
DMG="$(ls -t "$BUNDLE"/dmg/*.dmg | head -1)"

echo "[build] verifying signature"
codesign --verify --deep --strict "$APP"
codesign -dv "$APP" 2>&1 | grep -E '^(Authority=Apple Development|TeamIdentifier|Runtime Version)'
/usr/libexec/PlistBuddy -c 'Print :NSBonjourServices:0' "$APP/Contents/Info.plist"

echo "[build] done"
echo "  app: $ROOT/desktop/$APP"
echo "  dmg: $ROOT/desktop/$DMG"
