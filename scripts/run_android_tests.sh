#!/usr/bin/env bash
# Android emulator tests (docs/v0.5.0/plan.md §10.2), run on a booted
# emulator (CI: reactivecircus/android-emulator-runner, x86_64 API 34).
#
# A CLI on the host listens on a fixed port with "cli-preset" as its current
# clip. The app's instrumentation tests (built with the test-support JNI
# library) run with the CLI's address at the emulator's host alias and its
# group code; CliPeerTest pulls "cli-preset" and sends "phone-to-cli", which
# this script then looks for in the CLI's output. The other tests use a
# second node inside the test process. Clipboards are fakes throughout.
#
# Env: HOST_CLI (host localclip binary), APP_APK, TEST_APK.
set -uo pipefail

: "${HOST_CLI:?}" "${APP_APK:?}" "${TEST_APK:?}"
WORK="$(mktemp -d)"
PORT=47124
HOST_PID=""
cleanup() {
  exec 3>&- 2>/dev/null
  [ -n "$HOST_PID" ] && kill "$HOST_PID" 2>/dev/null
  rm -rf "$WORK"
}
trap cleanup EXIT

adb wait-for-device
adb shell input keyevent 82 >/dev/null 2>&1 || true

CODE="$("$HOST_CLI" gen-code)"
mkfifo "$WORK/host_in"
"$HOST_CLI" serve --name host-cli --id host-cli --code "$CODE" --port "$PORT" \
  < "$WORK/host_in" > "$WORK/host.log" 2>&1 &
HOST_PID=$!
exec 3> "$WORK/host_in"
sleep 1
echo "cli-preset" >&3

adb install -r -t "$APP_APK" >/dev/null || { echo "install app failed"; exit 1; }
adb install -r -t "$TEST_APK" >/dev/null || { echo "install test apk failed"; exit 1; }

OUT="$(adb shell am instrument -w -r \
  -e cliPeer "10.0.2.2:$PORT" -e cliCode "$CODE" \
  com.localclip.android.test/androidx.test.runner.AndroidJUnitRunner 2>&1)"
echo "$OUT" | grep -E '^INSTRUMENTATION_STATUS: test=' | sed 's/INSTRUMENTATION_STATUS: test=/TEST /' | sort -u

fail=0
if echo "$OUT" | grep -q '^OK ('; then
  echo "$OUT" | grep '^OK ('
else
  fail=1
  echo "$OUT" | grep -A40 -E '^(FAILURES|INSTRUMENTATION_RESULT|There was)' | head -120
fi
if echo "$OUT" | grep -q 'AssumptionViolatedException'; then
  echo "a test was skipped (assumption)"; fail=1
fi

exec 3>&-
sleep 1
if grep -q '^\[clip from android-test\] phone-to-cli$' "$WORK/host.log"; then
  echo "CHECK cli_received_phone_clip ok"
else
  echo "CHECK cli_received_phone_clip FAIL"; tail -20 "$WORK/host.log"; fail=1
fi

[ $fail = 0 ] && echo "RESULT PASS" || echo "RESULT FAIL"
exit $fail
