#!/usr/bin/env bash
# T0 probe ② (docs/v0.5.0/plan.md §11): run the PasteProbe UI tests on a
# booted iOS simulator.
#
#   run_ios_pasteboard_probe.sh <UDID>
#
# Boot and shut down the simulator yourself; this script never opens
# Simulator.app (so the simulator's pasteboard is not synced with the Mac's).
# Needs xcodegen. Prints the PROBE lines and exits with xcodebuild's status.
set -euo pipefail

UDID="${1:?usage: $0 <UDID>}"
SRC="$(cd "$(dirname "$0")/ios-pasteboard" && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

cp -R "$SRC/." "$WORK/"
(cd "$WORK" && xcodegen generate --quiet)
rc=0
xcodebuild test -project "$WORK/PasteProbe.xcodeproj" -scheme PasteProbe \
  -destination "id=$UDID" -derivedDataPath "$WORK/dd" > "$WORK/test.log" 2>&1 || rc=$?
grep -E '^PROBE|Test Case .*(passed|failed)|error:' "$WORK/test.log" | sort -u || true
[ "$rc" -eq 0 ] && echo "RESULT PASS" || { tail -30 "$WORK/test.log"; echo "RESULT FAIL"; }
exit "$rc"
