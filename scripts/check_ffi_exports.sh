#!/usr/bin/env bash
# v0.5.0 plan §4.7: the hand-written C header and the exported symbols agree,
# and release libraries carry no test hooks (lc_node_add_test_peer /
# nativeAddTestPeer exist only with the test-support feature).
# macOS host build (nm -gU, .dylib). Run from anywhere.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT/core"
HDR=localclip-ffi/include/localclip.h

clang -fsyntax-only -Wall -Werror -x c "$HDR"
echo "[ffi] header compiles"

CARGO_TARGET_DIR=target/ffi-check cargo build -q --release -p localclip-ffi -p localclip-jni
CARGO_TARGET_DIR=target/ffi-check-ts cargo build -q --release -p localclip-ffi --features test-support
REL=target/ffi-check/release
TS=target/ffi-check-ts/release

fail=0
for f in $(grep -oE '\blc_[a-z0-9_]+\(' "$HDR" | tr -d '(' | sort -u); do
  lib="$REL/liblocalclip_ffi.dylib"
  [ "$f" = lc_node_add_test_peer ] && lib="$TS/liblocalclip_ffi.dylib"
  if ! nm -gU "$lib" | grep -qE "[[:space:]]_${f}$"; then
    echo "[ffi] declared but not exported: $f"; fail=1
  fi
done
for f in $(nm -gU "$TS/liblocalclip_ffi.dylib" | grep -oE '_lc_[a-z0-9_]+$' | sed 's/^_//' | sort -u); do
  grep -qE "\b${f}\(" "$HDR" || { echo "[ffi] exported but not declared: $f"; fail=1; }
done
if nm -gU "$REL/liblocalclip_ffi.dylib" | grep -q lc_node_add_test_peer; then
  echo "[ffi] release library exports lc_node_add_test_peer"; fail=1
fi
if nm -gU "$REL/liblocalclip_jni.dylib" | grep -q nativeAddTestPeer; then
  echo "[jni] release library exports nativeAddTestPeer"; fail=1
fi
[ "$fail" -eq 0 ] || exit 1
echo "[ffi] PASS — header and exports agree; release libraries have no test hooks"
