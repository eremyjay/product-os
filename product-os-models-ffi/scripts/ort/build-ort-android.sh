#!/usr/bin/env bash
# Build ONNX Runtime for Android (arm64-v8a, x86_64) from source and copy artifacts into
# vendor/onnxruntime/android/<abi>/ (static .a and/or .so depending on build output).
#
# Requires: git, cmake, Android SDK + NDK (ANDROID_HOME, ANDROID_NDK_HOME).
#
#   bash product-os-models-ffi/scripts/ort/build-ort-android.sh
#
# Optional env:
#   ONNX_RUNTIME_SOURCE — default vendor/onnxruntime/.build/onnxruntime-git
#   ORT_ANDROID_OUT     — default vendor/onnxruntime/android
#   ANDROID_API         — default 21
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-.}")" && pwd)"
CRATE_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
ORT_SOURCE="${ONNX_RUNTIME_SOURCE:-$CRATE_ROOT/vendor/onnxruntime/.build/onnxruntime-git}"
ORT_OUT="${ORT_ANDROID_OUT:-$CRATE_ROOT/vendor/onnxruntime/android}"
ANDROID_API="${ANDROID_API:-21}"

if [ -n "$ANDROID_NDK_HOME" ] && [ -d "$ANDROID_NDK_HOME" ]; then
  NDK="$ANDROID_NDK_HOME"
elif [ -n "$ANDROID_HOME" ] && [ -d "$ANDROID_HOME/ndk" ]; then
  NDK_VER=$(ls -1 "$ANDROID_HOME/ndk" 2>/dev/null | sort -V | tail -1)
  [ -n "$NDK_VER" ] && NDK="$ANDROID_HOME/ndk/$NDK_VER"
fi
if [ -z "${NDK:-}" ] || [ ! -d "$NDK" ]; then
  echo "Error: Set ANDROID_NDK_HOME or install NDK via ANDROID_HOME"
  exit 1
fi
SDK="${ANDROID_HOME:-}"
if [ -z "$SDK" ] || [ ! -d "$SDK" ]; then
  echo "Error: Set ANDROID_HOME to Android SDK root"
  exit 1
fi

echo "== ONNX Runtime for Android from source (product-os-models-ffi vendored)"
echo "  Crate:  $CRATE_ROOT"
echo "  Source: $ORT_SOURCE"
echo "  Output: $ORT_OUT"
echo "  NDK: $NDK"
echo "  SDK: $SDK"
echo "  API: $ANDROID_API"

if [ ! -f "$ORT_SOURCE/build.sh" ]; then
  if [ ! -d "$ORT_SOURCE/.git" ]; then
    echo "== Cloning ONNX Runtime (shallow)..."
    mkdir -p "$(dirname "$ORT_SOURCE")"
    git clone --depth 1 https://github.com/microsoft/onnxruntime.git "$ORT_SOURCE"
  fi
fi
if [ ! -f "$ORT_SOURCE/build.sh" ]; then
  echo "Error: No build.sh in $ORT_SOURCE (set ONNX_RUNTIME_SOURCE)"
  exit 1
fi

mkdir -p "$ORT_OUT"
cd "$ORT_SOURCE"

for ABI in arm64-v8a x86_64; do
  echo "== Building ONNX Runtime for $ABI..."
  ./build.sh --android \
    --android_sdk_path "$SDK" \
    --android_ndk_path "$NDK" \
    --android_abi "$ABI" \
    --android_api "$ANDROID_API" \
    --config Release \
    --skip_tests \
    --parallel 4

  LIB_DIR=""
  for candidate in build/Android/Release build/Release out/Android/Release "build/Android/$ABI/Release"; do
    if [ -f "$ORT_SOURCE/$candidate/libonnxruntime.a" ]; then
      LIB_DIR="$ORT_SOURCE/$candidate"
      break
    fi
  done
  if [ -z "$LIB_DIR" ]; then
    LIB_DIR=$(find build -name "libonnxruntime.a" -type f 2>/dev/null | head -1)
    LIB_DIR=$(dirname "$LIB_DIR")
  fi
  if [ -z "$LIB_DIR" ] || [ ! -f "$LIB_DIR/libonnxruntime.a" ]; then
    echo "Error: Could not find libonnxruntime.a after build for $ABI"
    exit 1
  fi
  DEST="$ORT_OUT/$ABI"
  mkdir -p "$DEST"
  cp -a "$LIB_DIR"/*.a "$DEST/" 2>/dev/null || true
  cp -a "$LIB_DIR"/*.so "$DEST/" 2>/dev/null || true
  echo "  Copied libs to $DEST"
  rm -rf build
done

echo ""
echo "== Done. ORT_ANDROID_ROOT for cargo (this crate):"
echo "  export ORT_ANDROID_ROOT=$ORT_OUT"
echo "  cargo test --test vendor_onnxruntime_artifacts"
echo ""
