#!/usr/bin/env bash
# Two-process CLI smoke test:
#   - Spawn node A (generates a fresh group code)
#   - Spawn node B (joins via that code)
#   - Send a line through A's stdin
#   - Verify B's stdout shows the propagated clip
#
# Uses bash "<>" (open for read+write) so opening the FIFO write side never
# blocks waiting for the reader.
set -uo pipefail

BIN="/Volumes/WD2T/dev/localClip/core/target/release/localclip"
TMP=$(mktemp -d)
A_PID=""
B_PID=""
cleanup() {
  [ -n "$A_PID" ] && kill "$A_PID" 2>/dev/null
  [ -n "$B_PID" ] && kill "$B_PID" 2>/dev/null
  wait 2>/dev/null
  rm -rf "$TMP"
}
trap cleanup EXIT

mkfifo "$TMP/a_in" "$TMP/b_in"
A_OUT="$TMP/a_out"
B_OUT="$TMP/b_out"

# Open both ends of the FIFO so writes never block and the child's read end
# stays open across our writes.
exec 3<>"$TMP/a_in"
exec 4<>"$TMP/b_in"

# Start node A (auto-generates the group code).
"$BIN" serve --name laptop <&3 >"$A_OUT" 2>&1 &
A_PID=$!

# Wait for A to print its generated code.
echo "[smoke] waiting for A to publish its group code..."
CODE=""
for _ in $(seq 1 40); do
  CODE=$(grep -E '^>> generated group code: ' "$A_OUT" 2>/dev/null | awk '{print $5}' | head -1)
  if [ -n "$CODE" ]; then break; fi
  sleep 0.2
done
if [ -z "$CODE" ]; then
  echo "[smoke] FAIL: never saw A's group code"
  cat "$A_OUT"
  exit 1
fi
echo "[smoke] got code: $CODE"

# Start node B with that code.
"$BIN" serve --name desktop --code "$CODE" <&4 >"$B_OUT" 2>&1 &
B_PID=$!

# Wait for A to see B online.
echo "[smoke] waiting for A to see B online..."
for _ in $(seq 1 75); do
  if grep -q '\[peer online\] desktop' "$A_OUT"; then break; fi
  sleep 0.2
done
if ! grep -q '\[peer online\] desktop' "$A_OUT"; then
  echo "[smoke] FAIL: A never saw B online"
  echo "--- A output ---"; cat "$A_OUT"
  echo "--- B output ---"; cat "$B_OUT"
  exit 1
fi

# Send a clip from A.
PAYLOAD="hello-from-A-$(date +%s)"
echo "[smoke] sending forward: $PAYLOAD"
printf '%s\n' "$PAYLOAD" >&3

echo "[smoke] waiting for B to receive..."
for _ in $(seq 1 50); do
  if grep -Fq "$PAYLOAD" "$B_OUT"; then break; fi
  sleep 0.2
done
if ! grep -Fq "$PAYLOAD" "$B_OUT"; then
  echo "[smoke] FAIL: B never received the forward clip"
  echo "--- A output ---"; cat "$A_OUT"
  echo "--- B output ---"; cat "$B_OUT"
  exit 1
fi

# Reverse direction.
PAYLOAD2="hello-from-B-$(date +%s)"
echo "[smoke] sending reverse: $PAYLOAD2"
printf '%s\n' "$PAYLOAD2" >&4
for _ in $(seq 1 50); do
  if grep -Fq "$PAYLOAD2" "$A_OUT"; then break; fi
  sleep 0.2
done
if ! grep -Fq "$PAYLOAD2" "$A_OUT"; then
  echo "[smoke] FAIL: A never received reverse clip"
  echo "--- A output ---"; cat "$A_OUT"
  echo "--- B output ---"; cat "$B_OUT"
  exit 1
fi

echo "[smoke] PASS — both directions propagated"
echo "--- A output (tail) ---"; tail -10 "$A_OUT"
echo "--- B output (tail) ---"; tail -10 "$B_OUT"
