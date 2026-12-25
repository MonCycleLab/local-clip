#!/usr/bin/env bash
# T0 probe ① (docs/v0.5.0/plan.md §11): a host CLI peer (mdns-sd) and the
# dns_sd probe (scripts/probes/ios-dnssd) find each other through the system
# mDNSResponder and sync one text each way.
#
#   run_ios_dnssd_probe.sh host          # probe runs as a macOS process
#   run_ios_dnssd_probe.sh sim <UDID>    # probe runs inside a booted iOS
#                                        # simulator (xcrun simctl spawn)
#   run_ios_dnssd_probe.sh core <UDID>   # T3: same, but the probe uses the
#                                        # core's built-in dns_sd backend
#
# Needs the aarch64-apple-ios-sim Rust target for `sim`. Boot and shut down
# the simulator yourself; this script never opens Simulator.app. Prints the
# probe's PROBE lines (no addresses, host names or group data) and exits 0
# when every step passed.
set -euo pipefail

MODE="${1:-host}"
UDID="${2:-}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
export CARGO_TARGET_DIR="$ROOT/core/target/probes"
WORK="$(mktemp -d)"
CLI_PID=""
cleanup() {
  [ -n "$CLI_PID" ] && kill "$CLI_PID" 2>/dev/null || true
  exec 3>&- 2>/dev/null || true
  rm -rf "$WORK"
}
trap cleanup EXIT

(cd "$ROOT/core" && CARGO_TARGET_DIR="$ROOT/core/target" cargo build --release -q -p localclip-cli)
CLI="$ROOT/core/target/release/localclip"

CODE="$("$CLI" gen-code)"
PEER_ID="host-cli-$RANDOM$RANDOM"
if [ "$MODE" = "sim" ] || [ "$MODE" = "core" ]; then
  [ -n "$UDID" ] || { echo "usage: $0 sim|core <UDID>" >&2; exit 2; }
  (cd "$ROOT/scripts/probes/ios-dnssd" && cargo build --release -q --target aarch64-apple-ios-sim)
  PROBE="$CARGO_TARGET_DIR/aarch64-apple-ios-sim/release/localclip-probe-dnssd"
  FLAG=()
  [ "$MODE" = "core" ] && FLAG=(--core)
  RUN=(xcrun simctl spawn "$UDID" "$PROBE" ${FLAG[@]+"${FLAG[@]}"} "$CODE" "$PEER_ID" 25)
else
  (cd "$ROOT/scripts/probes/ios-dnssd" && cargo build --release -q)
  PROBE="$CARGO_TARGET_DIR/release/localclip-probe-dnssd"
  RUN=("$PROBE" "$CODE" "$PEER_ID" 25)
fi

# Host peer: stdin from a fifo so the script can type into it.
mkfifo "$WORK/in"
RUST_LOG=info,localclip_core=debug "$CLI" serve --name host-cli --id "$PEER_ID" --code "$CODE" < "$WORK/in" > "$WORK/cli.log" 2>&1 &
CLI_PID=$!
exec 3> "$WORK/in"
sleep 2

"${RUN[@]}" > "$WORK/probe.log" 2>&1 &
PROBE_PID=$!

# Once the CLI sees the probe, send the host -> probe text.
for _ in $(seq 1 50); do
  if grep -q '^\[peer online\]' "$WORK/cli.log"; then
    sleep 1
    echo "t0-from-host" >&3
    break
  fi
  kill -0 "$PROBE_PID" 2>/dev/null || break
  sleep 0.5
done

rc=0
wait "$PROBE_PID" || rc=$?
grep "^PROBE" "$WORK/probe.log" || true
[ "$rc" -eq 0 ] || { echo "--- probe log tail"; grep -v "^PROBE" "$WORK/probe.log" | tail -15; }
if grep -q '^\[clip from ios-probe\] t0-from-ios-sim' "$WORK/cli.log"; then
  echo "HOST receive_from_probe ok"
else
  echo "HOST receive_from_probe FAIL"; rc=1
fi
# Did the probe's dns_sd registration reach the CLI's own mdns-sd browser?
# (Reported, not required: the probe dials the CLI either way.)
if grep -q 'discovery: peer found.*device_id: "ios-probe-' "$WORK/cli.log"; then
  echo "HOST mdns_sd_sees_probe_registration yes"
else
  echo "HOST mdns_sd_sees_probe_registration no"
fi
if [ "$rc" -eq 0 ]; then echo "RESULT PASS ($MODE)"; else echo "RESULT FAIL ($MODE)"; fi
exit "$rc"
