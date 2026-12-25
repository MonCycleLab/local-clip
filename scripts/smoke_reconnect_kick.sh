#!/usr/bin/env bash
# Reconnect and soft-kick with two CLI peers (protocol v2):
#   1. A and B link up (pinned, stable device ids).
#   2. B dies hard, restarts with the SAME id -> A re-links automatically
#      (reconnect sweep), and a clip flows again.
#   3. A kicks B -> B goes offline at once and gets nothing while blocked.
#   4. A un-kicks B -> B re-links and a clip flows again.
set -uo pipefail
. "$(dirname "$0")/smoke_lib.sh"
require_cli

CODE=$(new_code)    # never echoed
A_ID="aaa-stable"   # smaller id -> A is the dialer/initiator
B_ID="bbb-stable"
A_PORT=51731
B_PORT=51732        # stable port so B keeps the same address across restarts

# shellcheck disable=SC2046
start_node A "$CLI" serve --name A --code "$CODE" --id "$A_ID" --port "$A_PORT" $(peer_args "$B_PORT"); A_PID=$NODE_PID

# --- 1. Initial link ---
start_node B "$CLI" serve --name B --code "$CODE" --id "$B_ID" --port "$B_PORT"; B_PID=$NODE_PID
wait_for A '\[peer online\] B' 15 || fail "initial link" A B
echo "[smoke] 1. initial link: OK"

# --- 2. Reconnect after B dies (no clean shutdown) and restarts with same id ---
kill_node B "$B_PID"
wait_for A "\\[peer offline\\] $B_ID" 25 || fail "A never saw B go offline" A
echo "[smoke] 2a. B offline detected: OK"
: > "$(out A)"  # clear so we can detect the fresh re-link
start_node B2 "$CLI" serve --name B --code "$CODE" --id "$B_ID" --port "$B_PORT"; B_PID=$NODE_PID
wait_for A '\[peer online\] B' 20 || fail "A did not auto-reconnect to B" A B2
MARK="reconnect-clip-$(date +%s)"
send A "$MARK"
wait_for_fixed B2 "$MARK" 10 || fail "clip did not flow after reconnect" A B2
echo "[smoke] 2b. auto-reconnect + clip flow: OK"

# --- 3. Kick ---
: > "$(out A)"
send A "@kick $B_ID"
wait_for A '>> kicked ' 5 || fail "kick did not return" A B2
grep -Fq "[peer offline] $B_ID" "$(out A)" || fail "kick returned before B was offline" A B2
NOPE="should-not-arrive-$(date +%s)"
send A "$NOPE"
sleep 3
grep -Fq "$NOPE" "$(out B2)" && fail "kicked peer still received a clip" A B2
grep -Fq "[peer online] B" "$(out A)" && fail "kicked peer re-linked" A B2
echo "[smoke] 3. kick blocks sync: OK"

# --- 4. Un-kick ---
: > "$(out B2)"
send A "@unkick $B_ID"
wait_for A '\[peer online\] B' 20 || fail "peer did not re-link after un-kick" A B2
YEP="after-unkick-$(date +%s)"
send A "$YEP"
wait_for_fixed B2 "$YEP" 10 || fail "clip did not flow after un-kick" A B2
echo "[smoke] 4. un-kick restores sync: OK"

echo "[smoke] PASS — reconnect + kick + un-kick all verified"
