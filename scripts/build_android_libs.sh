#!/usr/bin/env bash
# Cross-compile the Rust JNI bridge for Android ABIs and copy the .so files
# into the Android project's jniLibs.
#
# Needs the Android NDK (26.x, API 26 wrappers). Set ANDROID_NDK_HOME to the
# NDK directory, or ANDROID_HOME to the SDK (the newest ndk/<version> in it is
# used). The script exports the per-target linker variables cargo reads
# (CARGO_TARGET_<TRIPLE>_LINKER), so nothing machine-specific is committed.
# To run `cargo build --target <android triple>` by hand, export them yourself.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
JNILIBS="$ROOT/mobile-android/app/src/main/jniLibs"

# The repository is public: keep build-machine paths (home directory, cargo
# registry, checkout location) out of the committed binaries. Panic
# locations then read /cargo/... and /localclip/... instead.
CARGO_HOME_DIR="${CARGO_HOME:-$HOME/.cargo}"
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=${CARGO_HOME_DIR}=/cargo"$'\x1f'"--remap-path-prefix=${ROOT}=/localclip"

# Rust target triple -> Android ABI dir name.
declare -a TRIPLES=( "aarch64-linux-android" "armv7-linux-androideabi" "x86_64-linux-android" )
declare -a ABIS=(    "arm64-v8a"            "armeabi-v7a"             "x86_64" )

if [ -z "${ANDROID_NDK_HOME:-}" ]; then
  SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}"
  ANDROID_NDK_HOME="$(ls -d "$SDK"/ndk/* 2>/dev/null | sort -V | tail -1)"
fi
case "$(uname -s)" in
  Darwin) HOST_TAG="darwin-x86_64" ;;   # the NDK ships x86_64 (universal) only
  Linux)  HOST_TAG="linux-x86_64" ;;
  *) echo "[android-libs] unsupported host $(uname -s)" >&2; exit 1 ;;
esac
BIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$HOST_TAG/bin"
if [ ! -d "$BIN" ]; then
  echo "[android-libs] NDK not found; set ANDROID_NDK_HOME (looked in: $BIN)" >&2
  exit 1
fi
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$BIN/aarch64-linux-android26-clang"
export CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER="$BIN/armv7a-linux-androideabi26-clang"
export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER="$BIN/x86_64-linux-android26-clang"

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
