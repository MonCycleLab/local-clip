#!/usr/bin/env bash
# End-to-end smoke test of the macOS GUI app talking to a CLI peer:
#   1. Reset the GUI's UserDefaults so we start with a fresh group code.
#   2. Start the GUI; capture the code it prints on startup.
#   3. Start a CLI peer with the same code.
#   4. From the CLI side, broadcast a message; verify NSPasteboard ends up
#      holding it (the GUI wrote it on receipt).
#   5. From the GUI side, write to NSPasteboard via pbcopy; verify the CLI
#      prints "[clip from ...]" with that text.
set -uo pipefail

ROOT="/Volumes/WD2T/dev/localClip"
GUI_BIN="${GUI_BIN:-$ROOT/desktop-macos/LocalClipMac/.build/debug/LocalClipApp}"
CLI_BIN="$ROOT/core/target/release/localclip"
TMP=$(mktemp -d)
GUI_PID=""
CLI_PID=""

cleanup() {
  [ -n "$GUI_PID" ] && kill "$GUI_PID" 2>/dev/null
  [ -n "$CLI_PID" ] && kill "$CLI_PID" 2>/dev/null
  wait 2>/dev/null
  rm -rf "$TMP"
}
trap cleanup EXIT

# Wipe the GUI's UserDefaults so it generates a fresh code/device-id.
defaults delete LocalClipApp 2>/dev/null || true
defaults delete .GlobalPreferences localclip.deviceId 2>/dev/null || true
defaults delete .GlobalPreferences localclip.deviceName 2>/dev/null || true
defaults delete .GlobalPreferences localclip.groupCode 2>/dev/null || true

# Start GUI; redirect stderr so we can pick up the code it logs.
GUI_OUT="$TMP/gui_out"
"$GUI_BIN" >"$GUI_OUT" 2>&1 &
GUI_PID=$!

echo "[smoke] waiting for GUI to publish its group code..."
CODE=""
for _ in $(seq 1 50); do
  CODE=$(grep -E '^\[localclip\] ' "$GUI_OUT" 2>/dev/null | sed -E 's/.* code=([A-Z0-9]+).*/\1/' | head -1)
  if [ -n "$CODE" ] && [[ "$CODE" =~ ^[A-Z0-9]+$ ]]; then break; fi
  sleep 0.2
done
if [ -z "$CODE" ]; then
  echo "[smoke] FAIL: never saw GUI code"
  cat "$GUI_OUT"
  exit 1
fi
echo "[smoke] GUI code: $CODE"

# Start CLI peer with that code.
mkfifo "$TMP/cli_in"
exec 3<>"$TMP/cli_in"
CLI_OUT="$TMP/cli_out"
"$CLI_BIN" serve --name cli-peer --code "$CODE" <&3 >"$CLI_OUT" 2>&1 &
CLI_PID=$!

echo "[smoke] waiting for CLI to see GUI online..."
for _ in $(seq 1 75); do
  if grep -q '\[peer online\]' "$CLI_OUT"; then break; fi
  sleep 0.2
done
if ! grep -q '\[peer online\]' "$CLI_OUT"; then
  echo "[smoke] FAIL: CLI never saw GUI online"
  echo "--- GUI ---"; cat "$GUI_OUT"
  echo "--- CLI ---"; cat "$CLI_OUT"
  exit 1
fi

# Direction 1: CLI broadcasts -> GUI writes to NSPasteboard.
PAYLOAD="cli-to-gui-$(date +%s)"
echo "[smoke] CLI broadcasts: $PAYLOAD"
printf '%s\n' "$PAYLOAD" >&3
for _ in $(seq 1 50); do
  PB=$(pbpaste 2>/dev/null)
  if [ "$PB" = "$PAYLOAD" ]; then break; fi
  sleep 0.2
done
if [ "$(pbpaste)" != "$PAYLOAD" ]; then
  echo "[smoke] FAIL: NSPasteboard does not contain CLI's payload"
  echo "  expected: $PAYLOAD"
  echo "  actual:   $(pbpaste)"
  echo "--- GUI ---"; cat "$GUI_OUT"
  echo "--- CLI ---"; cat "$CLI_OUT"
  exit 1
fi
echo "[smoke] direction CLI→GUI: OK"

# Direction 2: GUI's pasteboard monitor picks up pbcopy and broadcasts to CLI.
PAYLOAD2="gui-to-cli-$(date +%s)"
echo "[smoke] writing to NSPasteboard via pbcopy: $PAYLOAD2"
printf '%s' "$PAYLOAD2" | pbcopy
for _ in $(seq 1 50); do
  if grep -Fq "$PAYLOAD2" "$CLI_OUT"; then break; fi
  sleep 0.2
done
if ! grep -Fq "$PAYLOAD2" "$CLI_OUT"; then
  echo "[smoke] FAIL: CLI never received GUI's pbcopy"
  echo "--- GUI ---"; cat "$GUI_OUT"
  echo "--- CLI ---"; cat "$CLI_OUT"
  exit 1
fi
echo "[smoke] direction GUI→CLI: OK"

echo "[smoke] PASS — macOS GUI <-> CLI clipboard sync verified"
echo "--- GUI (tail) ---"; tail -8 "$GUI_OUT"
echo "--- CLI (tail) ---"; tail -8 "$CLI_OUT"
