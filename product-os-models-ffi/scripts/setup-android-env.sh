#!/usr/bin/env bash
# Setup environment for building product-os-models-ffi for Android.
# Source this before manual cargo builds, or use scripts/build-android.sh.

if [[ "${BASH_SOURCE[0]}" == "${0}" ]]; then
  echo "Source this file, do not execute: source $(basename "${BASH_SOURCE[0]}")" >&2
  exit 1
fi

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-.}")" && pwd)"
CRATE_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
# shellcheck source=ort/ensure-ort-env.sh
source "$SCRIPT_DIR/ort/ensure-ort-env.sh"

export PRODUCT_OS_MODELS_FFI_CRATE="${PRODUCT_OS_MODELS_FFI_CRATE:-$CRATE_ROOT}"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
if [[ "$CARGO_HOME" == *cursor-sandbox-cache* ]]; then
  export CARGO_HOME="$HOME/.cargo"
fi
export PATH="$CARGO_HOME/bin:$PATH"

echo "== Checking Rust Android targets..."
for t in x86_64-linux-android aarch64-linux-android; do
  if ! rustup target list --installed 2>/dev/null | grep -qx "$t"; then
    echo "Adding target: $t (may require network)..."
    rustup target add "$t" || {
      echo "Warning: rustup target add $t failed. Install manually: rustup target add $t"
    }
  fi
done

NDK=""
if [[ -n "${ANDROID_NDK_HOME:-}" && -d "$ANDROID_NDK_HOME" ]]; then
  NDK="$ANDROID_NDK_HOME"
elif [[ -n "${ANDROID_HOME:-}" && -d "$ANDROID_HOME/ndk" ]]; then
  NDK_VER="$(ls -1 "$ANDROID_HOME/ndk" 2>/dev/null | sort -V | tail -1)"
  [[ -n "$NDK_VER" ]] && NDK="$ANDROID_HOME/ndk/$NDK_VER"
fi

if [[ -z "$NDK" || ! -d "$NDK" ]]; then
  echo "Warning: Android NDK not found. Set ANDROID_NDK_HOME or install an NDK via ANDROID_HOME." >&2
  return 0
fi

echo "== Using NDK: $NDK"
PREBUILT_PARENT="$NDK/toolchains/llvm/prebuilt"
TOOLCHAIN=""
if [[ -d "$PREBUILT_PARENT/bin" ]]; then
  TOOLCHAIN="$PREBUILT_PARENT"
else
  PREBUILT="$(ls -d "$PREBUILT_PARENT/"* 2>/dev/null | head -1)"
  [[ -n "$PREBUILT" && -d "$PREBUILT/bin" ]] && TOOLCHAIN="$PREBUILT"
fi

if [[ -z "$TOOLCHAIN" || ! -d "$TOOLCHAIN/bin" ]]; then
  echo "Warning: Could not find NDK clang toolchain under $PREBUILT_PARENT" >&2
  return 0
fi

export ANDROID_NDK_HOME="$NDK"
export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER="$TOOLCHAIN/bin/x86_64-linux-android21-clang"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$TOOLCHAIN/bin/aarch64-linux-android21-clang"

SYSROOT="$TOOLCHAIN/sysroot"
if [[ -d "$SYSROOT" ]]; then
  export BINDGEN_EXTRA_CLANG_ARGS_x86_64_linux_android="--sysroot=$SYSROOT -target x86_64-linux-android21"
  export BINDGEN_EXTRA_CLANG_ARGS_aarch64_linux_android="--sysroot=$SYSROOT -target aarch64-linux-android21"
fi

NDK_SHIM_DIR="$CRATE_ROOT/target/.ndk-shim-bin"
mkdir -p "$NDK_SHIM_DIR"
for triple in x86_64-linux-android aarch64-linux-android; do
  for suffix in "" "++"; do
    name="${triple}-clang${suffix}"
    alt="${triple}21-clang${suffix}"
    if [[ -x "$TOOLCHAIN/bin/$alt" && ! -x "$NDK_SHIM_DIR/$name" ]]; then
      ln -sf "$TOOLCHAIN/bin/$alt" "$NDK_SHIM_DIR/$name" 2>/dev/null || true
    fi
  done
done
export PATH="$NDK_SHIM_DIR:$TOOLCHAIN/bin:$PATH"

if [[ -f "$SCRIPT_DIR/android-toolchain-abi-wrapper.cmake" ]]; then
  export CMAKE_TOOLCHAIN_FILE="$SCRIPT_DIR/android-toolchain-abi-wrapper.cmake"
elif [[ -f "$NDK/build/cmake/android.toolchain.cmake" ]]; then
  export CMAKE_TOOLCHAIN_FILE="$NDK/build/cmake/android.toolchain.cmake"
fi

if [[ -z "${CMAKE_MAKE_PROGRAM:-}" ]]; then
  if command -v make >/dev/null 2>&1; then
    export CMAKE_MAKE_PROGRAM="$(command -v make)"
  elif command -v ninja >/dev/null 2>&1; then
    export CMAKE_MAKE_PROGRAM="$(command -v ninja)"
  fi
fi

if [[ "${ALLOW_DYNAMIC_MODELS_ORT:-0}" == "1" && -d "$ORT_ANDROID_ROOT" ]] && [[ -f "$ORT_ANDROID_ROOT/arm64-v8a/libonnxruntime.so" || -f "$ORT_ANDROID_ROOT/x86_64/libonnxruntime.so" ]]; then
  export ORT_PREFER_DYNAMIC_LINK=1
  echo "== ORT_ANDROID_ROOT=$ORT_ANDROID_ROOT (development-only dynamic ORT enabled)"
else
  unset ORT_PREFER_DYNAMIC_LINK || true
  echo "== ORT_ANDROID_ROOT=$ORT_ANDROID_ROOT (static ORT policy)"
fi
