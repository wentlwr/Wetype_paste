#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
NDK="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-/home/yz/android-sdk/ndk/27.2.12479018}}"
HOST_TAG="linux-x86_64"
TOOLCHAIN="$NDK/toolchains/llvm/prebuilt/$HOST_TAG"
CARGO="${CARGO_HOME:-$HOME/.cargo}/bin/cargo"
RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-1.92.0}"
TARGET="aarch64-linux-android"
API_LEVEL=29
LINKER="$TOOLCHAIN/bin/aarch64-linux-android${API_LEVEL}-clang"

if [[ ! -x "$CARGO" ]]; then
  CARGO="$(command -v cargo)"
fi
if [[ ! -x "$LINKER" ]]; then
  echo "Android NDK linker is missing: $LINKER" >&2
  exit 1
fi

export ANDROID_NDK_HOME="$NDK"
export ANDROID_NDK_ROOT="$NDK"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$LINKER"
export CC_aarch64_linux_android="$LINKER"
export AR_aarch64_linux_android="$TOOLCHAIN/bin/llvm-ar"
export RANLIB_aarch64_linux_android="$TOOLCHAIN/bin/llvm-ranlib"
export PATH="$TOOLCHAIN/bin:$PATH"

cd "$ROOT"
"$CARGO" "+$RUSTUP_TOOLCHAIN" build \
  --manifest-path core/Cargo.toml \
  --target "$TARGET" \
  --release

OUT="target/$TARGET/release/libwetype_core.so"
DEST="app/src/main/jniLibs/arm64-v8a/libwetype_core.so"
mkdir -p "$(dirname "$DEST")"
cp "$OUT" "$DEST"

echo "Built $DEST"
if command -v readelf >/dev/null 2>&1; then
  readelf -lW "$DEST" | awk '/ LOAD / {print "LOAD align=" $NF}'
fi
