#!/usr/bin/env bash
# Image-sync smoke test between the macOS GUI and a CLI peer.
#
#   Direction GUI -> CLI:
#     Put a PNG on NSPasteboard via AppleScript; the GUI's monitor reads it,
#     normalizes to PNG, broadcasts. The CLI prints "[image ...]".
#
#   Direction CLI -> GUI:
#     Clear the pasteboard to text, then have the CLI broadcast an image file.
#     The GUI writes it to NSPasteboard; we confirm via `clipboard info` that a
#     PNG now sits on the pasteboard.
set -uo pipefail

ROOT="/Volumes/WD2T/dev/localClip"
GUI_BIN="$ROOT/desktop-macos/LocalClipMac/.build/debug/LocalClipApp"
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

# A small valid PNG (8x8 red square), base64-encoded.
PNG_B64="iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAYAAADED76LAAAAFElEQVR4nGP8z8Dwn4EIwDiqkL4KAYx7BAVvxkbjAAAAAElFTkSuQmCC"
printf '%s' "$PNG_B64" | base64 -D > "$TMP/test.png" 2>/dev/null || printf '%s' "$PNG_B64" | base64 --decode > "$TMP/test.png"
if [ ! -s "$TMP/test.png" ]; then echo "[smoke] FAIL: could not create test png"; exit 1; fi

# Reset GUI defaults for a fresh code.
defaults delete LocalClipApp 2>/dev/null || true

GUI_OUT="$TMP/gui_out"
"$GUI_BIN" >"$GUI_OUT" 2>&1 &
GUI_PID=$!

echo "[smoke] waiting for GUI code..."
CODE=""
for _ in $(seq 1 50); do
  CODE=$(grep -E '^\[localclip\] ' "$GUI_OUT" 2>/dev/null | sed -E 's/.* code=([0-9]+).*/\1/' | head -1)
  [ -n "$CODE" ] && [[ "$CODE" =~ ^[0-9]{6}$ ]] && break
  sleep 0.2
done
if [ -z "$CODE" ]; then echo "[smoke] FAIL: no GUI code"; cat "$GUI_OUT"; exit 1; fi
echo "[smoke] GUI code: $CODE"

mkfifo "$TMP/cli_in"
exec 3<>"$TMP/cli_in"
CLI_OUT="$TMP/cli_out"
"$CLI_BIN" serve --name cli-peer --code "$CODE" <&3 >"$CLI_OUT" 2>&1 &
CLI_PID=$!

echo "[smoke] waiting for peer link..."
for _ in $(seq 1 75); do grep -q '\[peer online\]' "$CLI_OUT" && break; sleep 0.2; done
if ! grep -q '\[peer online\]' "$CLI_OUT"; then
  echo "[smoke] FAIL: no peer link"; echo "--GUI--"; cat "$GUI_OUT"; echo "--CLI--"; cat "$CLI_OUT"; exit 1
fi

# ---- Direction GUI -> CLI ----
echo "[smoke] GUI->CLI: placing PNG on pasteboard via AppleScript"
osascript -e "set the clipboard to (read (POSIX file \"$TMP/test.png\") as «class PNGf»)" >/dev/null 2>&1
for _ in $(seq 1 50); do grep -Eq '\[image from' "$CLI_OUT" && break; sleep 0.2; done
if ! grep -Eq '\[image from' "$CLI_OUT"; then
  echo "[smoke] FAIL: CLI never received the image"
  echo "--GUI--"; cat "$GUI_OUT"; echo "--CLI--"; cat "$CLI_OUT"; exit 1
fi
echo "[smoke] GUI->CLI image: OK ($(grep -E '\[image from' "$CLI_OUT" | head -1))"

# ---- Direction CLI -> GUI ----
# Clear pasteboard to plain text so the next PNG is detectable.
printf 'plain-text-marker' | pbcopy
sleep 0.6
echo "[smoke] CLI->GUI: CLI broadcasts image file"
printf '@img %s\n' "$TMP/test.png" >&3
PNG_ON_PB=0
for _ in $(seq 1 50); do
  if osascript -e 'clipboard info' 2>/dev/null | grep -q 'PNGf'; then PNG_ON_PB=1; break; fi
  sleep 0.2
done
if [ "$PNG_ON_PB" -ne 1 ]; then
  echo "[smoke] FAIL: GUI never wrote the image to NSPasteboard"
  echo "  clipboard info: $(osascript -e 'clipboard info' 2>/dev/null)"
  echo "--GUI--"; cat "$GUI_OUT"; echo "--CLI--"; cat "$CLI_OUT"; exit 1
fi
echo "[smoke] CLI->GUI image: OK (PNG present on pasteboard)"

echo "[smoke] PASS — image sync verified both directions"
