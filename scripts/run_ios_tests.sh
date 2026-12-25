#!/usr/bin/env bash
# iOS tests, run locally (docs/v0.5.0/plan.md §10.2): the LocalClipKit
# package tests (sync engine over fakes, two in-process core nodes on
# loopback, stores) on an iOS simulator. Pasteboards are fakes; Simulator.app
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

cd "$ROOT/desktop-macos/LocalClipKit"
xcodebuild test -scheme LocalClipKit -destination "id=$UDID" -derivedDataPath "$DD" 2>&1 \
  | grep -E "^Test Case .*(passed|failed)|error:|Executed|\*\* TEST" | sed 's/^Test Case //'
status=${PIPESTATUS[0]}
[ $status = 0 ] && echo "RESULT PASS" || echo "RESULT FAIL"
exit $status
