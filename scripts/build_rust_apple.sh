#!/usr/bin/env bash
# Build LocalClipCore.xcframework — the Apple-platforms binary that ships the
# Rust core to macOS / iOS / iOS Simulator. Used by both the macOS app and the
# iOS app (and the Share Extension, indirectly via LocalClipKit).
#
# Output: desktop-macos/vendor/LocalClipCore.xcframework
#
# This contains three "slices":
#   - macOS:     universal binary (arm64 + x86_64)
#   - iOS:       arm64 only (device)
#   - iOS Sim:   universal binary (arm64 + x86_64)
#
# Plus the C header (`localclip.h`) and a module.modulemap so Swift can
# `import CLocalClip`.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CORE="$ROOT/core"
OUT="$ROOT/desktop-macos/vendor"
XCF="$OUT/LocalClipCore.xcframework"
WORK="$OUT/.build-xcframework"
PROFILE="release"

source "$HOME/.cargo/env"

# The repository is public: keep build-machine paths (home directory, cargo
# registry, checkout location) out of the committed binaries. Panic
# locations then read /cargo/... and /localclip/... instead.
CARGO_HOME_DIR="${CARGO_HOME:-$HOME/.cargo}"
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=${CARGO_HOME_DIR}=/cargo"$'\x1f'"--remap-path-prefix=${ROOT}=/localclip"

echo "[apple] cleaning previous artifacts"
rm -rf "$XCF" "$WORK"
mkdir -p "$WORK" "$OUT"

# Build the static lib for each target.
TARGETS=(
  "aarch64-apple-darwin"        # macOS Apple silicon
  "x86_64-apple-darwin"         # macOS Intel
  "aarch64-apple-ios"           # iOS device (arm64)
  "aarch64-apple-ios-sim"       # iOS Simulator on Apple silicon Macs
  "x86_64-apple-ios"            # iOS Simulator on Intel Macs
)

for t in "${TARGETS[@]}"; do
  echo "[apple] cargo build -p localclip-ffi --target $t --$PROFILE"
  ( cd "$CORE" && cargo build -p localclip-ffi --target "$t" --$PROFILE >/dev/null )
done

# Lipo the per-architecture .a files into fat libs.
echo "[apple] lipo macOS slice (arm64 + x86_64)"
mkdir -p "$WORK/macos"
lipo -create \
  "$CORE/target/aarch64-apple-darwin/$PROFILE/liblocalclip_ffi.a" \
  "$CORE/target/x86_64-apple-darwin/$PROFILE/liblocalclip_ffi.a" \
  -output "$WORK/macos/liblocalclip_ffi.a"

echo "[apple] lipo iOS Simulator slice (arm64 + x86_64)"
mkdir -p "$WORK/ios-sim"
lipo -create \
  "$CORE/target/aarch64-apple-ios-sim/$PROFILE/liblocalclip_ffi.a" \
  "$CORE/target/x86_64-apple-ios/$PROFILE/liblocalclip_ffi.a" \
  -output "$WORK/ios-sim/liblocalclip_ffi.a"

echo "[apple] copy iOS device slice (arm64)"
mkdir -p "$WORK/ios"
cp "$CORE/target/aarch64-apple-ios/$PROFILE/liblocalclip_ffi.a" "$WORK/ios/liblocalclip_ffi.a"

# Headers: drop the C header and a module.modulemap so Swift can import it
# as a module from each slice.
echo "[apple] assembling headers"
HEADERS_SRC="$CORE/localclip-ffi/include"
for slice in macos ios ios-sim; do
  mkdir -p "$WORK/$slice/include"
  cp "$HEADERS_SRC/localclip.h" "$WORK/$slice/include/localclip.h"
  cat > "$WORK/$slice/include/module.modulemap" <<'MAP'
module CLocalClip {
    header "localclip.h"
    export *
}
MAP
done

# Stitch into an xcframework.
echo "[apple] xcodebuild -create-xcframework"
xcodebuild -create-xcframework \
  -library "$WORK/macos/liblocalclip_ffi.a"   -headers "$WORK/macos/include" \
  -library "$WORK/ios/liblocalclip_ffi.a"     -headers "$WORK/ios/include" \
  -library "$WORK/ios-sim/liblocalclip_ffi.a" -headers "$WORK/ios-sim/include" \
  -output "$XCF"

rm -rf "$WORK"

echo
echo "[apple] done: $XCF"
echo
echo "  slices:"
find "$XCF" -name 'liblocalclip_ffi.a' | while read f; do
  size=$(du -h "$f" | awk '{print $1}')
  arch=$(lipo -info "$f" 2>&1 | sed 's/^.*://')
  printf "    %-40s %s  arch:%s\n" "${f#$XCF/}" "$size" "$arch"
done
