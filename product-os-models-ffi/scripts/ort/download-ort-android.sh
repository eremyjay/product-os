#!/usr/bin/env bash
# Download prebuilt ONNX Runtime for Android from Maven (AAR) and extract libonnxruntime.so
# into vendor/onnxruntime/android/{arm64-v8a,x86_64}/.
#
# Requires: curl, unzip.
#
#   bash product-os-models-ffi/scripts/ort/download-ort-android.sh
#
# Optional env:
#   ORT_ANDROID_VERSION — default 1.20.0 (matches ort 2.0.0-rc.9)
#   ORT_ANDROID_OUT     — default vendor/onnxruntime/android
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-.}")" && pwd)"
CRATE_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
ORT_OUT="${ORT_ANDROID_OUT:-$CRATE_ROOT/vendor/onnxruntime/android}"
ORT_VERSION="${ORT_ANDROID_VERSION:-1.20.0}"
MAVEN_URL="https://repo1.maven.org/maven2/com/microsoft/onnxruntime/onnxruntime-android/${ORT_VERSION}/onnxruntime-android-${ORT_VERSION}.aar"
AAR_NAME="onnxruntime-android-${ORT_VERSION}.aar"
TMP_DIR="${TMPDIR:-/tmp}/ort-android-download-$$"

echo "== Downloading prebuilt ONNX Runtime for Android (product-os-models-ffi vendored)"
echo "  Crate:   $CRATE_ROOT"
echo "  Version: $ORT_VERSION"
echo "  Output:  $ORT_OUT"
echo "  URL:     $MAVEN_URL"

mkdir -p "$TMP_DIR"
cd "$TMP_DIR"

if [ ! -f "$AAR_NAME" ]; then
  echo "  Downloading AAR..."
  curl -sL -o "$AAR_NAME" "$MAVEN_URL"
fi
if [ ! -f "$AAR_NAME" ] || [ ! -s "$AAR_NAME" ]; then
  echo "Error: Download failed or empty. Try ORT_ANDROID_VERSION=1.17.0"
  exit 1
fi

echo "  Extracting AAR..."
unzip -q -o "$AAR_NAME" -d aar_extract

mkdir -p "$ORT_OUT/arm64-v8a" "$ORT_OUT/x86_64"

for abi in arm64-v8a x86_64; do
  SRC="aar_extract/jni/$abi/libonnxruntime.so"
  if [ -f "$SRC" ]; then
    cp "$SRC" "$ORT_OUT/$abi/"
    echo "  $abi: $ORT_OUT/$abi/libonnxruntime.so"
  else
    echo "  Warning: $SRC not found"
  fi
done

if [ ! -f "$ORT_OUT/arm64-v8a/libonnxruntime.so" ] && [ -d "aar_extract/jni" ]; then
  echo "  Available ABIs in AAR:"
  ls -la aar_extract/jni/ 2>/dev/null || true
  for lib in aar_extract/jni/*/libonnxruntime.so; do
    [ -f "$lib" ] || continue
    ABI=$(basename "$(dirname "$lib")")
    mkdir -p "$ORT_OUT/$ABI"
    cp "$lib" "$ORT_OUT/$ABI/"
    echo "  $ABI: copied"
  done
fi

rm -rf "$TMP_DIR"

if [ ! -f "$ORT_OUT/arm64-v8a/libonnxruntime.so" ] && [ ! -f "$ORT_OUT/x86_64/libonnxruntime.so" ]; then
  echo "Error: No libonnxruntime.so found in AAR."
  exit 1
fi

echo ""
echo "== Done. ORT_ANDROID_ROOT for cargo (this crate):"
echo "  export ORT_ANDROID_ROOT=$ORT_OUT"
echo "  export ORT_PREFER_DYNAMIC_LINK=1"
echo "  cargo test --test vendor_onnxruntime_artifacts"
echo ""
