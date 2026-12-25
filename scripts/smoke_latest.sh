#!/usr/bin/env bash
# "Fetch the latest clip" CLI smoke test (v0.5.0 plan §3, §10.1):
#   - A copies a line (stdin); after a pause, B's `@latest` gets A's clip:
#     source A, a plausible age_ms, and the same content via LatestFetch
#   - the other way round: B copies, A's `@latest` gets B's clip
#   - a paused node answers with no clip
set -uo pipefail
. "$(dirname "$0")/smoke_lib.sh"
require_cli

CODE=$(new_code)   # never echoed

B_PORT=51751; C_PORT=51752   # fixed so loopback mode can --peer them
# shellcheck disable=SC2046
start_node A "$CLI" serve --name laptop --id laptop-0001 --code "$CODE" $(peer_args "$B_PORT" "$C_PORT"); A_PID=$NODE_PID
start_node B "$CLI" serve --name desktop --id desktop-0002 --code "$CODE" --port "$B_PORT"; B_PID=$NODE_PID

wait_for A '\[peer online\] desktop' 15 || fail "A never saw B online" A B
wait_for B '\[peer online\] laptop' 15 || fail "B never saw A online" A B

P1="latest-from-A-$(date +%s)"
send A "$P1"
wait_for_fixed B "$P1" 10 || fail "B never received A's clip live" A B
sleep 2
send B "@latest"
wait_for_fixed B "[latest content] $P1" 10 || fail "B's @latest did not fetch A's clip" A B
line=$(grep -F '[latest] from laptop:' "$(out B)" | tail -1)
echo "$line" | grep -Fq "source=laptop-0001 " || fail "summary source is not A: $line" A B
age=$(echo "$line" | sed -n 's/.*age_ms=\([0-9]*\).*/\1/p')
[ -n "$age" ] && [ "$age" -ge 1500 ] && [ "$age" -lt 15000 ] || fail "implausible age_ms '$age' (copied about 2 s earlier)" A B
echo "[smoke] B pulls A's clip (age_ms=$age): OK"

P2="latest-from-B-$(date +%s)"
send B "$P2"
wait_for_fixed A "$P2" 10 || fail "A never received B's clip live" A B
send A "@latest"
wait_for_fixed A "[latest content] $P2" 10 || fail "A's @latest did not fetch B's clip" A B
grep -F '[latest] from desktop:' "$(out A)" | tail -1 | grep -Fq "source=desktop-0002 " || fail "summary source is not B" A B
echo "[smoke] A pulls B's clip: OK"

# A paused node is online but answers with no clip.
stop_node B "$B_PID"
wait_for A '\[peer offline\] ' 5 || fail "A did not see B leave" A B
start_node C "$CLI" serve --name paused --id paused-0003 --code "$CODE" --port "$C_PORT" --paused; C_PID=$NODE_PID
wait_for A '\[peer online\] paused' 15 || fail "A never saw paused C online" A C
send C "copied-while-paused"
sleep 1
send A "@latest"
wait_for_fixed A '[latest] none' 10 || fail "A's @latest did not report 'none' for paused C" A C
grep -Fq "copied-while-paused" "$(out A)" && fail "paused C's clip reached A" A C
echo "[smoke] paused node answers with no clip: OK"

echo "[smoke] PASS — latest both directions, age_ms, paused"
