#!/usr/bin/env bash
# Cross-compile the Rust JNI bridge for Android ABIs and copy the .so files
# into the Android project's jniLibs.
set -euo pipefail

ROOT="/Volumes/WD2T/dev/localClip"
JNILIBS="$ROOT/mobile-android/app/src/main/jniLibs"

# Rust target triple -> Android ABI dir name.
declare -a TRIPLES=( "aarch64-linux-android" "armv7-linux-androideabi" "x86_64-linux-android" )
declare -a ABIS=(    "arm64-v8a"            "armeabi-v7a"             "x86_64" )

cd "$ROOT/core"
for i in "${!TRIPLES[@]}"; do
  t="${TRIPLES[$i]}"; abi="${ABIS[$i]}"
  echo "[android-libs] building $t -> $abi"
  cargo build --release -p localclip-jni --target "$t" >/dev/null
  mkdir -p "$JNILIBS/$abi"
  cp "target/$t/release/liblocalclip_jni.so" "$JNILIBS/$abi/liblocalclip_jni.so"
done
echo "[android-libs] done. jniLibs:"
find "$JNILIBS" -name '*.so' | sed "s|$JNILIBS/||"
