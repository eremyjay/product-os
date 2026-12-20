#!/usr/bin/env bash
# Build ONNX Runtime for iOS (device arm64 + Intel sim + Apple Silicon sim) and install
# libonnxruntime.a under vendor/onnxruntime/ios/<rust-triple>/.
#
# Requires: Xcode, Python 3, CMake, git.
#
# Run from anywhere:
#   bash product-os-models-ffi/scripts/ort/build-ort-ios.sh
#
# Optional env:
#   ONNX_RUNTIME_SOURCE  — onnxruntime repo (default: vendor/onnxruntime/.build/onnxruntime-git)
#   ORT_IOS_OUT          — output root (default: vendor/onnxruntime/ios)
#   APPLE_DEPLOY_TARGET  — default 14.0
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-.}")" && pwd)"
CRATE_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
ORT_SOURCE="${ONNX_RUNTIME_SOURCE:-}"
if [[ -z "$ORT_SOURCE" ]]; then
  ORT_SOURCE="$CRATE_ROOT/vendor/onnxruntime/.build/onnxruntime-git"
fi
if [[ ! -d "$ORT_SOURCE" ]] || [[ ! -f "$ORT_SOURCE/build.sh" ]]; then
  echo "Cloning ONNX Runtime (shallow) into $ORT_SOURCE ..."
  mkdir -p "$(dirname "$ORT_SOURCE")"
  git clone --depth 1 https://github.com/microsoft/onnxruntime.git "$ORT_SOURCE"
fi
ORT_OUT="${ORT_IOS_OUT:-$CRATE_ROOT/vendor/onnxruntime/ios}"
APPLE_DEPLOY="${APPLE_DEPLOY_TARGET:-14.0}"

echo "== ONNX Runtime for iOS (product-os-models-ffi vendored)"
echo "  Crate:  $CRATE_ROOT"
echo "  Source: $ORT_SOURCE"
echo "  Output: $ORT_OUT"
echo "  Deploy target: $APPLE_DEPLOY"

if [[ ! -f "$ORT_SOURCE/build.sh" ]]; then
  echo "Error: No build.sh in $ORT_SOURCE"
  exit 1
fi

cd "$ORT_SOURCE"

for SYSROOT_ARCH in "iphoneos:arm64:aarch64-apple-ios" "iphonesimulator:x86_64:x86_64-apple-ios" "iphonesimulator:arm64:aarch64-apple-ios-sim"; do
  IFS=: read -r SYSROOT ARCH RUST_TARGET <<< "$SYSROOT_ARCH"
  BUILD_SUBDIR="build_ios_${SYSROOT}_${ARCH}"
  echo "== Building ONNX Runtime for $SYSROOT ($ARCH)..."
  ./build.sh --config Release --use_xcode --ios --build_apple_framework \
    --apple_sysroot "$SYSROOT" \
    --osx_arch "$ARCH" \
    --apple_deploy_target "$APPLE_DEPLOY" \
    --build_dir "$BUILD_SUBDIR" \
    --skip_tests \
    --parallel 4

  BASE="$ORT_SOURCE/$BUILD_SUBDIR"
  STATIC_LIB=""
  for candidate in \
    "$BASE/Release/Release-${SYSROOT}/static_framework/onnxruntime.framework/onnxruntime" \
    "$BASE/Release/Release-${SYSROOT}/onnxruntime.framework/onnxruntime" \
    "$BASE/Release/Release-${SYSROOT}/libonnxruntime.a" \
    "$BASE/Release/libonnxruntime.a"; do
    if [[ -f "$candidate" ]]; then
      STATIC_LIB="$candidate"
      break
    fi
  done
  if [[ -z "$STATIC_LIB" ]]; then
    STATIC_LIB=$(find "$BASE" -name "onnxruntime" -type f 2>/dev/null | head -1)
    [[ -z "$STATIC_LIB" ]] && STATIC_LIB=$(find "$BASE" -name "libonnxruntime.a" -type f 2>/dev/null | head -1)
  fi
  if [[ -z "$STATIC_LIB" ]] || [[ ! -f "$STATIC_LIB" ]]; then
    echo "Error: Could not find static lib after build for $SYSROOT/$ARCH. Looked under $BASE"
    exit 1
  fi
  DEST="$ORT_OUT/$RUST_TARGET"
  mkdir -p "$DEST"
  cp "$STATIC_LIB" "$DEST/libonnxruntime.a"
  echo "  Copied to $DEST/libonnxruntime.a"
done

echo ""
echo "== Done. ORT_IOS_ROOT for cargo (this crate):"
echo "  export ORT_IOS_ROOT=$ORT_OUT"
echo "  cargo test --test vendor_onnxruntime_artifacts"
echo ""
