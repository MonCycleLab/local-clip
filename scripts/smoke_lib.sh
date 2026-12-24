# Shared helpers for the CLI smoke scripts. Source it; don't run it.
#
# Portable bash (macOS bash 3.2 and Windows Git Bash): no mkfifo, no
# macOS-only commands, no hardcoded checkout paths. Each node reads its stdin
# from a plain file through `tail -f`; appending a line to that file is
# typing a line into the CLI.
#
# Never print the group code: get it with `new_code` (captured, not echoed)
# and keep it out of every message. Node output dumped on failure contains
# no code, because the CLI only prints one when it generates it, and these
# scripts always pass --code.

#
# LOCALCLIP_SMOKE_LOOPBACK=1: for runners where mDNS multicast doesn't work
# (macos-latest in CI). Nodes also dial each other at 127.0.0.1 via
# `--peer`, which only exists in a `--features test-support` CLI build:
#   cd core && CARGO_TARGET_DIR=target/test-support cargo build --release \
#     -p localclip-cli --features test-support

SMOKE_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SMOKE_LOOPBACK="${LOCALCLIP_SMOKE_LOOPBACK:-0}"
if [ "$SMOKE_LOOPBACK" = 1 ]; then
  CLI="${LOCALCLIP_CLI:-$SMOKE_ROOT/core/target/test-support/release/localclip}"
  echo "[smoke] loopback mode: --peer 127.0.0.1 dialing, mDNS discovery not tested"
else
  CLI="${LOCALCLIP_CLI:-$SMOKE_ROOT/core/target/release/localclip}"
fi
[ -f "$CLI.exe" ] && CLI="$CLI.exe"
SMOKE_TMP=$(mktemp -d)
SMOKE_PIDS=""

smoke_cleanup() {
  local p
  for p in $SMOKE_PIDS; do kill "$p" 2>/dev/null; done
  for f in "$SMOKE_TMP"/*.tailpid; do
    [ -f "$f" ] && kill "$(cat "$f")" 2>/dev/null
  done
  wait 2>/dev/null
  rm -rf "$SMOKE_TMP"
}
trap smoke_cleanup EXIT
trap 'exit 1' INT TERM HUP PIPE   # so cleanup runs on signals too

require_cli() { # [path]
  local bin="${1:-$CLI}"
  if [ ! -f "$bin" ]; then
    echo "[smoke] FAIL: CLI not found at $bin (build: cd core && cargo build --release -p localclip-cli)"
    exit 1
  fi
}

new_code() { "$CLI" gen-code; }

# peer_args PORT... -> "--peer 127.0.0.1:PORT ..." in loopback mode, else nothing.
peer_args() {
  local p
  [ "$SMOKE_LOOPBACK" = 1 ] || return 0
  for p in "$@"; do printf -- '--peer 127.0.0.1:%s ' "$p"; done
}

# start_node TAG BIN serve-args...  -> runs BIN with stdin from $SMOKE_TMP/TAG.in,
# output appended to $SMOKE_TMP/TAG.out. Sets NODE_PID.
start_node() {
  local tag=$1 bin=$2
  shift 2
  : > "$SMOKE_TMP/$tag.in"
  touch "$SMOKE_TMP/$tag.out"
  ( tail -n +1 -f "$SMOKE_TMP/$tag.in" & echo $! > "$SMOKE_TMP/$tag.tailpid"; wait 2>/dev/null ) \
    | "$bin" "$@" >>"$SMOKE_TMP/$tag.out" 2>&1 &
  NODE_PID=$!
  SMOKE_PIDS="$SMOKE_PIDS $NODE_PID"
}

# send TAG LINE -> type a line into node TAG.
send() { printf '%s\n' "$2" >> "$SMOKE_TMP/$1.in"; }

# stop_node TAG PID -> close the node's stdin (clean exit), kill if it lingers.
stop_node() {
  local tag=$1 pid=$2 i
  [ -f "$SMOKE_TMP/$tag.tailpid" ] && kill "$(cat "$SMOKE_TMP/$tag.tailpid")" 2>/dev/null
  rm -f "$SMOKE_TMP/$tag.tailpid"
  for i in $(seq 1 50); do
    kill -0 "$pid" 2>/dev/null || break
    sleep 0.2
  done
  kill "$pid" 2>/dev/null
  { wait "$pid"; } 2>/dev/null
}

# kill_node TAG PID -> hard kill (no clean shutdown), like a crash or power cut.
kill_node() {
  {
    kill "$2"
    [ -f "$SMOKE_TMP/$1.tailpid" ] && kill "$(cat "$SMOKE_TMP/$1.tailpid")"
    rm -f "$SMOKE_TMP/$1.tailpid"
    wait "$2"
  } 2>/dev/null   # also hides bash's "Terminated" job notice
}

out() { echo "$SMOKE_TMP/$1.out"; }

# wait_for TAG EXTENDED-REGEX SECONDS
wait_for() {
  local i
  for i in $(seq 1 $(($3 * 5))); do
    grep -Eq "$2" "$(out "$1")" && return 0
    sleep 0.2
  done
  return 1
}

# wait_for_fixed TAG STRING SECONDS
wait_for_fixed() {
  local i
  for i in $(seq 1 $(($3 * 5))); do
    grep -Fq "$2" "$(out "$1")" && return 0
    sleep 0.2
  done
  return 1
}

fail() { # message tags...
  local msg=$1 t
  shift
  echo "[smoke] FAIL: $msg"
  for t in "$@"; do echo "--- $t output ---"; cat "$(out "$t")"; done
  exit 1
}
