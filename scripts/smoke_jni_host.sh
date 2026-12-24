#!/usr/bin/env bash
# Verify the JNI bridge (localclip-jni) on the host JVM, independent of Android:
#   - build the JNI lib for the host (dylib)
#   - compile the Java harness (binds Java_com_localclip_android_NativeBridge_*)
#   - run it as one peer + a CLI peer with the same code
#   - check a clip flows JVM -> CLI and CLI -> JVM
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
JT="$ROOT/scripts/jnitest"
CLI="$ROOT/core/target/release/localclip"
TMP=$(mktemp -d)
J_PID=""; C_PID=""
cleanup() { [ -n "$J_PID" ] && kill "$J_PID" 2>/dev/null; [ -n "$C_PID" ] && kill "$C_PID" 2>/dev/null; wait 2>/dev/null; rm -rf "$TMP"; }
trap cleanup EXIT

echo "[jni] building host JNI lib…"
( cd "$ROOT/core" && cargo build -p localclip-jni >/dev/null 2>&1 )
LIB="$ROOT/core/target/debug/liblocalclip_jni.dylib"
[ -f "$LIB" ] || { echo "[jni] FAIL: $LIB not built"; exit 1; }

echo "[jni] compiling Java harness…"
( cd "$JT" && javac com/localclip/android/NativeBridge.java HostHarness.java ) || { echo "[jni] FAIL: javac"; exit 1; }

CODE="271828"
J_OUT="$TMP/j_out"; C_OUT="$TMP/c_out"
mkfifo "$TMP/j_in" "$TMP/c_in"
exec 3<>"$TMP/j_in"; exec 4<>"$TMP/c_in"

java -Dlocalclip.lib="$LIB" -cp "$JT" HostHarness "$CODE" <&3 >"$J_OUT" 2>&1 &
J_PID=$!
"$CLI" serve --name cli --code "$CODE" <&4 >"$C_OUT" 2>&1 &
C_PID=$!

wait_for() { for _ in $(seq 1 "$3"); do grep -Eq "$2" "$1" && return 0; sleep 0.2; done; return 1; }

if ! wait_for "$J_OUT" '\[peer online\]' 100; then
  echo "[jni] FAIL: JVM peer never saw CLI online"; echo "--J--"; cat "$J_OUT"; echo "--C--"; cat "$C_OUT"; exit 1
fi
echo "[jni] link established: OK"

M1="jvm-to-cli-$(date +%s)"
printf '%s\n' "$M1" >&3
if ! wait_for "$C_OUT" "$M1" 50; then echo "[jni] FAIL: JVM->CLI clip"; echo "--C--"; cat "$C_OUT"; exit 1; fi
echo "[jni] JVM -> CLI text: OK"

M2="cli-to-jvm-$(date +%s)"
printf '%s\n' "$M2" >&4
if ! wait_for "$J_OUT" "$M2" 50; then echo "[jni] FAIL: CLI->JVM clip"; echo "--J--"; cat "$J_OUT"; exit 1; fi
echo "[jni] CLI -> JVM text: OK"

echo "[jni] PASS — JNI bridge verified on host JVM (both directions)"
