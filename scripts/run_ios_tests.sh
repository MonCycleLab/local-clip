#!/usr/bin/env bash
# iOS tests, run locally (docs/v0.5.0/plan.md §10.2): the LocalClipKit
# package tests (sync engine over fakes, two in-process core nodes on
# loopback, stores) and the app's UI tests (screens over fixed state, debug
# build) on an iOS simulator, then checks that a release build carries no
# UI-test fixture (debug-only). Pasteboards are fakes; Simulator.app
# is never opened. A simulator this script boots is shut down afterwards.
#
#   scripts/run_ios_tests.sh                 # first available iPhone
#   SIM_UDID=<udid> scripts/run_ios_tests.sh
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

UDID="${SIM_UDID:-$(xcrun simctl list devices available | grep -E '^ +iPhone' | head -1 | grep -oE '[0-9A-F-]{36}')}"
[ -n "$UDID" ] || { echo "no iPhone simulator available"; exit 1; }
was_booted=0
xcrun simctl list devices | grep "$UDID" | grep -q Booted && was_booted=1

DD="$(mktemp -d)"
cleanup() {
  [ $was_booted = 0 ] && xcrun simctl shutdown "$UDID" >/dev/null 2>&1
  rm -rf "$DD"
}
trap cleanup EXIT

filter() { grep -E "^Test Case .*(passed|failed)|error:|Executed|\*\* TEST" | sed 's/^Test Case //'; }

cd "$ROOT/desktop-macos/LocalClipKit"
xcodebuild test -scheme LocalClipKit -destination "id=$UDID" -derivedDataPath "$DD/kit" 2>&1 | filter
kit=${PIPESTATUS[0]}

cd "$ROOT/desktop-macos"
xcodebuild test -project LocalClip.xcodeproj -scheme LocalClipiOS -destination "id=$UDID" -derivedDataPath "$DD/app" 2>&1 | filter
ui=${PIPESTATUS[0]}

# The fixture behind -uiTestScenario is debug-only; a release build has none of it.
xcodebuild build -project LocalClip.xcodeproj -scheme LocalClipiOS -configuration Release \
  -destination 'generic/platform=iOS Simulator' -derivedDataPath "$DD/rel" CODE_SIGNING_ALLOWED=NO >/dev/null 2>&1
rel=$?
app="$DD/rel/Build/Products/Release-iphonesimulator/LocalClip.app"
if [ $rel = 0 ] && [ -f "$app/LocalClip" ]; then
  if grep -r -a -q -e uiTestScenario -e FixtureModel "$app"; then echo "release build contains the UI-test fixture"; rel=1
  else echo "release build: no UI-test fixture"; fi
else echo "release build failed"; rel=1; fi

status=$(( kit != 0 || ui != 0 || rel != 0 ))
[ $status = 0 ] && echo "RESULT PASS" || echo "RESULT FAIL (package $kit, ui $ui, release $rel)"
exit $status
