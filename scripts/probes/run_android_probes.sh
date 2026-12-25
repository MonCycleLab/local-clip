#!/usr/bin/env bash
# T0 probes ③ and ④ (docs/v0.5.0/plan.md §11), run on a booted Android
# emulator (CI: reactivecircus/android-emulator-runner, x86_64).
#
# ③ A host CLI listens on a fixed port; a `test-support` CLI built for
#   x86_64-linux-android runs on the emulator (adb shell) and dials the host
#   through the emulator's host alias with `--peer` (the emulator's
#   multicast does not reach the host). One text each way.
# ④ The probe apps in scripts/probes/android-clip: the writer app puts a PNG
#   on the clipboard as a FileProvider URI, then the reader app (another
#   UID, writer process not running) reads and decodes it.
#
# Env: HOST_CLI (host localclip binary), EMU_CLI (x86_64-linux-android
# test-support localclip binary), PROBE_APKS (dir with the four probe APKs).
# Prints PROBE lines; exits 0 only if both probes pass.
set -uo pipefail

: "${HOST_CLI:?}" "${EMU_CLI:?}" "${PROBE_APKS:?}"
WORK="$(mktemp -d)"
EMU_HOST_ALIAS="10.0.2.2"   # fixed alias for the host's loopback inside the emulator
PORT=47123
HOST_PID=""
EMU_PID=""
cleanup() {
  exec 3>&- 4>&- 2>/dev/null
  [ -n "$EMU_PID" ] && kill "$EMU_PID" 2>/dev/null
  [ -n "$HOST_PID" ] && kill "$HOST_PID" 2>/dev/null
  rm -rf "$WORK"
}
trap cleanup EXIT

adb wait-for-device
adb shell input keyevent 82 >/dev/null 2>&1 || true   # wake / unlock
adb shell getprop ro.build.version.sdk | sed 's/^/PROBE emulator_api /'

# ---- ③ host CLI <-> emulator CLI over the host alias --------------------
fail3=0
CODE="$("$HOST_CLI" gen-code)"
mkfifo "$WORK/host_in" "$WORK/emu_in"
"$HOST_CLI" serve --name host-cli --id host-cli --code "$CODE" --port "$PORT" \
  < "$WORK/host_in" > "$WORK/host.log" 2>&1 &
HOST_PID=$!
exec 3> "$WORK/host_in"

adb push "$EMU_CLI" /data/local/tmp/localclip >/dev/null && adb shell chmod 755 /data/local/tmp/localclip
adb shell "/data/local/tmp/localclip serve --name emu-cli --id emu-cli --code $CODE --peer $EMU_HOST_ALIAS:$PORT" \
  < "$WORK/emu_in" > "$WORK/emu.log" 2>&1 &
EMU_PID=$!
exec 4> "$WORK/emu_in"

online=0
for _ in $(seq 1 60); do
  if grep -q '^\[peer online\]' "$WORK/host.log" && grep -q '^\[peer online\]' "$WORK/emu.log"; then
    online=1; break
  fi
  sleep 0.5
done
echo "PROBE alias_peer_online $([ $online = 1 ] && echo ok || echo FAIL)"
if [ $online = 1 ]; then
  echo "t0-from-host" >&3
  echo "t0-from-emu" >&4
  got_emu=0; got_host=0
  for _ in $(seq 1 40); do
    grep -q '^\[clip from host-cli\] t0-from-host' "$WORK/emu.log" && got_emu=1
    grep -q '^\[clip from emu-cli\] t0-from-emu' "$WORK/host.log" && got_host=1
    [ $got_emu = 1 ] && [ $got_host = 1 ] && break
    sleep 0.5
  done
  echo "PROBE alias_host_to_emu $([ $got_emu = 1 ] && echo ok || echo FAIL)"
  echo "PROBE alias_emu_to_host $([ $got_host = 1 ] && echo ok || echo FAIL)"
  [ $got_emu = 1 ] && [ $got_host = 1 ] || fail3=1
else
  fail3=1
fi
if [ $fail3 = 1 ]; then
  echo "--- host log"; tail -20 "$WORK/host.log"
  echo "--- emulator log"; tail -20 "$WORK/emu.log"
fi
exec 3>&- 4>&-
sleep 2
kill "$EMU_PID" "$HOST_PID" 2>/dev/null; EMU_PID=""; HOST_PID=""
adb shell pkill -f /data/local/tmp/localclip >/dev/null 2>&1 || true

# ---- ④ FileProvider image clip, written by one app, read by another ----
fail4=0
adb logcat -c
for apk in writer-debug.apk writer-debug-androidTest.apk reader-debug.apk reader-debug-androidTest.apk; do
  adb install -r -t "$PROBE_APKS/$apk" >/dev/null || { echo "install $apk failed"; fail4=1; }
done
run_instr() {
  local out
  out="$(adb shell am instrument -w "$1/androidx.test.runner.AndroidJUnitRunner" 2>&1)"
  if echo "$out" | grep -q '^OK (1 test)'; then
    echo "PROBE $2 ok"
  else
    echo "PROBE $2 FAIL"; echo "$out" | tail -25; fail4=1
  fi
}
run_instr com.localclip.probe.writer.test writer_instrumentation
adb shell am force-stop com.localclip.probe.writer   # reader must start the provider itself
run_instr com.localclip.probe.reader.test reader_instrumentation
adb logcat -d | grep -o 'PROBE .*' || true

if [ $fail3 = 0 ] && [ $fail4 = 0 ]; then echo "RESULT PASS"; exit 0; fi
echo "RESULT FAIL (alias=$fail3 fileprovider=$fail4)"; exit 1
