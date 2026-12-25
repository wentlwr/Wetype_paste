#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
NDK="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
if [[ -z "$NDK" ]]; then
  SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
  if [[ -z "$SDK" && -f "$ROOT/local.properties" ]]; then
    SDK=$(sed -n 's/^[[:space:]]*sdk[.]dir[[:space:]]*=[[:space:]]*//p' "$ROOT/local.properties" | tr -d '\r' | sed 's/\\ / /g')
  fi
  if [[ -z "$SDK" ]]; then
    echo 'Set ANDROID_NDK_HOME, ANDROID_HOME or sdk.dir in android/local.properties.' >&2
    exit 1
  fi
  NDK="$SDK/ndk/${ANDROID_NDK_VERSION:-27.2.12479018}"
fi
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) HOST_TAG=linux-x86_64 ;;
  Darwin-x86_64|Darwin-arm64) HOST_TAG=darwin-x86_64 ;;
  *) echo 'Build on Linux x86_64 or macOS with the Android NDK.' >&2; exit 1 ;;
esac
TOOLCHAIN="$NDK/toolchains/llvm/prebuilt/$HOST_TAG"
CARGO="${CARGO_HOME:-$HOME/.cargo}/bin/cargo"
RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-1.92.0}"
API_LEVEL=29

if [[ ! -x "$CARGO" ]]; then
  CARGO="$(command -v cargo)"
fi
if [[ ! -d "$TOOLCHAIN/bin" ]]; then
  echo "Android NDK toolchain is missing: $TOOLCHAIN/bin" >&2
  exit 1
fi

export ANDROID_NDK_HOME="$NDK"
export ANDROID_NDK_ROOT="$NDK"
export PATH="$TOOLCHAIN/bin:$PATH"

TARGETS=(
  "aarch64-linux-android:aarch64-linux-android${API_LEVEL}-clang:arm64-v8a"
  "armv7-linux-androideabi:armv7a-linux-androideabi${API_LEVEL}-clang:armeabi-v7a"
)

cd "$ROOT"

for entry in "${TARGETS[@]}"; do
  IFS=: read -r target linker_name abi <<<"$entry"
  linker="$TOOLCHAIN/bin/$linker_name"
  if [[ ! -x "$linker" ]]; then
    echo "Android NDK linker is missing: $linker" >&2
    exit 1
  fi

  lower="${target//-/_}"
  upper=$(printf '%s' "$lower" | tr '[:lower:]' '[:upper:]')
  export "CARGO_TARGET_${upper}_LINKER=$linker"
  export "CC_${lower}=$linker"
  export "CXX_${lower}=$TOOLCHAIN/bin/${linker_name}++"
  export "AR_${lower}=$TOOLCHAIN/bin/llvm-ar"
  export "RANLIB_${lower}=$TOOLCHAIN/bin/llvm-ranlib"

  "$CARGO" "+$RUSTUP_TOOLCHAIN" build \
    --manifest-path core/Cargo.toml \
    --target "$target" \
    --release --locked

  out="target/$target/release/libwetype_core.so"
  dest="app/src/main/jniLibs/$abi/libwetype_core.so"
  mkdir -p "$(dirname "$dest")"
  cp "$out" "$dest"

  echo "Built $dest"
  if command -v readelf >/dev/null 2>&1; then
    readelf -lW "$dest" | awk '/ LOAD / {print "LOAD align=" $NF}'
  fi
done
