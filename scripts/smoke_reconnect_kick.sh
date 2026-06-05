#!/usr/bin/env bash
# Verifies Phase 2 robustness/kick behavior with two CLI peers:
#   1. A and B link up (pinned, stable device ids).
#   2. Kill B, restart B with the SAME id -> A re-links automatically
#      (reconnect sweep), and a clip flows again.
#   3. A kicks B -> B is dropped and cannot re-link while blocked.
#   4. A un-kicks B -> B re-links and a clip flows again.
set -uo pipefail

ROOT="/Volumes/WD2T/dev/localClip"
CLI="$ROOT/core/target/release/localclip"
TMP=$(mktemp -d)
A_PID=""; B_PID=""
cleanup() {
  [ -n "$A_PID" ] && kill "$A_PID" 2>/dev/null
  [ -n "$B_PID" ] && kill "$B_PID" 2>/dev/null
  wait 2>/dev/null
  rm -rf "$TMP"
}
trap cleanup EXIT

CODE="314159"
A_ID="aaa-stable"   # smaller id -> A is the dialer/initiator
B_ID="bbb-stable"
A_PORT=51731
B_PORT=51732        # stable port so B keeps the same address across restarts
A_OUT="$TMP/a_out"; B_OUT="$TMP/b_out"

mkfifo "$TMP/a_in"
exec 3<>"$TMP/a_in"
"$CLI" serve --name A --code "$CODE" --id "$A_ID" --port "$A_PORT" <&3 >"$A_OUT" 2>&1 &
A_PID=$!

start_b() {
  mkfifo "$TMP/b_in_$1"
  eval "exec $2<>\"$TMP/b_in_$1\""
  "$CLI" serve --name B --code "$CODE" --id "$B_ID" --port "$B_PORT" <&"$2" >>"$B_OUT" 2>&1 &
  B_PID=$!
}

wait_for() { # file pattern timeout_ticks
  for _ in $(seq 1 "$3"); do grep -Eq "$2" "$1" && return 0; sleep 0.2; done
  return 1
}

# --- 1. Initial link ---
start_b 1 4
if ! wait_for "$A_OUT" '\[peer online\] B' 75; then
  echo "[smoke] FAIL: initial link"; echo "--A--"; cat "$A_OUT"; echo "--B--"; cat "$B_OUT"; exit 1
fi
echo "[smoke] 1. initial link: OK"

# --- 2. Reconnect after B restarts with same id ---
kill "$B_PID" 2>/dev/null; wait "$B_PID" 2>/dev/null; exec 4>&-
if ! wait_for "$A_OUT" '\[peer offline\] '"$B_ID" 120; then
  echo "[smoke] FAIL: A never saw B go offline"; echo "--A--"; cat "$A_OUT"; exit 1
fi
echo "[smoke] 2a. B offline detected: OK"
: > "$A_OUT"  # clear so we can detect the fresh re-link
start_b 2 5
if ! wait_for "$A_OUT" '\[peer online\] B' 100; then
  echo "[smoke] FAIL: A did not auto-reconnect to B"; echo "--A--"; cat "$A_OUT"; echo "--B--"; cat "$B_OUT"; exit 1
fi
MARK="reconnect-clip-$(date +%s)"
printf '%s\n' "$MARK" >&3
if ! wait_for "$B_OUT" "$MARK" 50; then
  echo "[smoke] FAIL: clip did not flow after reconnect"; echo "--A--"; cat "$A_OUT"; echo "--B--"; cat "$B_OUT"; exit 1
fi
echo "[smoke] 2b. auto-reconnect + clip flow: OK"

# --- 3. Kick ---
: > "$A_OUT"
printf '@kick %s\n' "$B_ID" >&3
sleep 1
# After kick, a clip from A must NOT reach B.
NOPE="should-not-arrive-$(date +%s)"
printf '%s\n' "$NOPE" >&3
sleep 3
if grep -Fq "$NOPE" "$B_OUT"; then
  echo "[smoke] FAIL: kicked peer still received a clip"; echo "--B--"; cat "$B_OUT"; exit 1
fi
echo "[smoke] 3. kick blocks sync: OK"

# --- 4. Un-kick ---
: > "$B_OUT"
printf '@unkick %s\n' "$B_ID" >&3
if ! wait_for "$A_OUT" '\[peer online\] B' 100; then
  echo "[smoke] FAIL: peer did not re-link after un-kick"; echo "--A--"; cat "$A_OUT"; exit 1
fi
YEP="after-unkick-$(date +%s)"
printf '%s\n' "$YEP" >&3
if ! wait_for "$B_OUT" "$YEP" 50; then
  echo "[smoke] FAIL: clip did not flow after un-kick"; echo "--A--"; cat "$A_OUT"; echo "--B--"; cat "$B_OUT"; exit 1
fi
echo "[smoke] 4. un-kick restores sync: OK"

echo "[smoke] PASS — reconnect + kick + un-kick all verified"
