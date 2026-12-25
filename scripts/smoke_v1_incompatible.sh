#!/usr/bin/env bash
# Old-version detection: a v1 CLI (built from ca7e24e, the last v1 release
# point) and a v2 CLI with the same group code.
#   1. v2 reports the v1 device as incompatible; neither side goes online.
#   2. After 60+ s the notice is still there (no flicker) and nothing linked.
#   3. v1 exits -> the notice goes away.
# The update hint only exists on the v2 side; v1 simply never connects.
#
# The v1 CLI comes from $LOCALCLIP_V1_CLI, or is built (once) into
# core/target/v1-cli/ from `git archive ca7e24e core`.
set -uo pipefail
. "$(dirname "$0")/smoke_lib.sh"
require_cli

V1_REV=ca7e24e1c80e85c685fe525882190d5787a7517c   # ca7e24e
V1_DIR="$SMOKE_ROOT/core/target/v1-cli"
V1_CLI="${LOCALCLIP_V1_CLI:-$V1_DIR/target/release/localclip}"
[ -f "$V1_CLI.exe" ] && V1_CLI="$V1_CLI.exe"
if [ ! -f "$V1_CLI" ] && [ -z "${LOCALCLIP_V1_CLI:-}" ]; then
  echo "[smoke] building v1 CLI from ca7e24e (first run only)..."
  # Shallow CI checkouts don't have it; fetch just that commit.
  git -C "$SMOKE_ROOT" cat-file -e "$V1_REV^{commit}" 2>/dev/null \
    || git -C "$SMOKE_ROOT" fetch --depth 1 origin "$V1_REV" || fail "fetch ca7e24e"
  rm -rf "$V1_DIR/src"; mkdir -p "$V1_DIR/src"
  git -C "$SMOKE_ROOT" archive "$V1_REV" core | tar -x -C "$V1_DIR/src" || fail "git archive ca7e24e"
  CARGO_TARGET_DIR="$V1_DIR/target" "${CARGO:-cargo}" build --release --locked -p localclip-cli \
    --manifest-path "$V1_DIR/src/core/Cargo.toml" || fail "v1 CLI build"
  V1_CLI="$V1_DIR/target/release/localclip"
  [ -f "$V1_CLI.exe" ] && V1_CLI="$V1_CLI.exe"
fi
require_cli "$V1_CLI"

CODE=$(new_code)   # never echoed
OLD_PORT=51751
# shellcheck disable=SC2046
start_node NEW "$CLI" serve --name v2node --code "$CODE" --id v2-node $(peer_args "$OLD_PORT"); NEW_PID=$NODE_PID
start_node OLD "$V1_CLI" serve --name v1node --code "$CODE" --id v1-node --port "$OLD_PORT"; OLD_PID=$NODE_PID

no_link() {
  grep -Fq "[peer online]" "$(out NEW)" && fail "v2 linked with the v1 node" NEW OLD
  grep -Fq "[peer online]" "$(out OLD)" && fail "v1 linked with the v2 node" NEW OLD
  return 0
}

if [ "$SMOKE_LOOPBACK" = 1 ]; then
  # No mDNS: the discovery-phase notice can't be tested here (it is on the
  # Windows runner and on real machines). What we can check: the handshake
  # version gate stops v2 -> v1 at once, and neither side ever links.
  wait_for NEW 'handshake version 1' 20 || fail "v2 dial to v1 was not refused by the version gate" NEW OLD
  sleep 15
  no_link
  echo "[smoke] PASS (loopback) — v1/v2 handshake refused, no link for 15 s"
  exit 0
fi

# --- 1. Detected, not linked ---
wait_for NEW '\[peer incompatible\] v1node \(v1-node\) speaks protocol v1' 20 \
  || fail "v2 never reported the v1 node as incompatible" NEW OLD
no_link
echo "[smoke] 1. v1 node reported incompatible, no link: OK"

# --- 2. Still there after 60+ s ---
sleep 65
grep -Fq "[peer incompatible gone]" "$(out NEW)" && fail "incompatible notice went away while v1 was still up" NEW OLD
no_link
echo "[smoke] 2. notice persists for 65 s, still no link: OK"

# --- 3. v1 exits -> notice goes away ---
stop_node OLD "$OLD_PID"
wait_for NEW '\[peer incompatible gone\] v1-node' 30 \
  || fail "notice did not go away within 30 s of v1 exiting" NEW OLD
echo "[smoke] 3. notice cleared after v1 exit: OK"

echo "[smoke] PASS — v1/v2 incompatibility detected, stable, and cleared"
