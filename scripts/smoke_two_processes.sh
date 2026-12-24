#!/usr/bin/env bash
# Two-process CLI smoke test (protocol v2):
#   - Start nodes A and B in the same (fresh, random) group
#   - Each sees the other online
#   - A line typed into A reaches B, and the reverse
#   - B with --paused: online, but neither sends nor applies
#   - A clean exit (stdin closed) takes the peer offline at once
set -uo pipefail
. "$(dirname "$0")/smoke_lib.sh"
require_cli

CODE=$(new_code)   # never echoed

B_PORT=51741; C_PORT=51742   # fixed so loopback mode can --peer them
# shellcheck disable=SC2046
start_node A "$CLI" serve --name laptop --code "$CODE" $(peer_args "$B_PORT" "$C_PORT"); A_PID=$NODE_PID
start_node B "$CLI" serve --name desktop --code "$CODE" --port "$B_PORT"; B_PID=$NODE_PID

echo "[smoke] waiting for A and B to see each other..."
wait_for A '\[peer online\] desktop' 15 || fail "A never saw B online" A B
wait_for B '\[peer online\] laptop' 15 || fail "B never saw A online" A B

P1="hello-from-A-$(date +%s)"
send A "$P1"
wait_for_fixed B "$P1" 10 || fail "B never received the forward clip" A B
echo "[smoke] forward: OK"

P2="hello-from-B-$(date +%s)"
send B "$P2"
wait_for_fixed A "$P2" 10 || fail "A never received the reverse clip" A B
echo "[smoke] reverse: OK"

# Restart B paused: it must come back online but block both directions.
stop_node B "$B_PID"
wait_for A '\[peer offline\] ' 5 || fail "A did not see B leave within 5s of a clean exit" A B
echo "[smoke] clean exit -> offline: OK"
start_node C "$CLI" serve --name paused --code "$CODE" --port "$C_PORT" --paused; C_PID=$NODE_PID
wait_for A '\[peer online\] paused' 15 || fail "A never saw paused C online" A C
P3="to-paused-$(date +%s)"
send A "$P3"
P4="from-paused-$(date +%s)"
send C "$P4"
sleep 3
grep -Fq "$P3" "$(out C)" && fail "paused C applied a clip" A C
grep -Fq "$P4" "$(out A)" && fail "paused C sent a clip" A C
echo "[smoke] --paused blocks both directions: OK"

echo "[smoke] PASS — both directions, clean exit, --paused"
