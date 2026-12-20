#!/usr/bin/env bash
# Build product-os-models-ffi for Android.
# Usage: ./scripts/build-android.sh [all|arm64|x86_64|aarch64-linux-android|x86_64-linux-android]

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-.}")" && pwd)"
CRATE_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
export PRODUCT_OS_MODELS_FFI_CRATE="${PRODUCT_OS_MODELS_FFI_CRATE:-$CRATE_ROOT}"
# shellcheck source=setup-android-env.sh
source "$SCRIPT_DIR/setup-android-env.sh"

resolve_targets() {
  case "${1:-all}" in
    all|"") echo "x86_64-linux-android aarch64-linux-android" ;;
    arm64|device|aarch64-linux-android) echo "aarch64-linux-android" ;;
    x86_64|simulator|emulator|x86_64-linux-android) echo "x86_64-linux-android" ;;
    *)
      echo "Error: unsupported Android target selector '$1'" >&2
      echo "  Use one of: all, arm64, x86_64, aarch64-linux-android, x86_64-linux-android" >&2
      exit 1
      ;;
  esac
}

TARGET_SELECTOR="${1:-all}"
TARGETS_STR="$(resolve_targets "$TARGET_SELECTOR")"
read -r -a TARGETS <<< "$TARGETS_STR"
MODELS_FEATURES="${MODELS_FEATURES:-ffi,onnx_llm,speech}"
NEEDS_ORT=0
if [[ ",$MODELS_FEATURES," == *",onnx_llm,"* || ",$MODELS_FEATURES," == *",inference_onnx,"* || ",$MODELS_FEATURES," == *",ort_dynamic,"* ]]; then
  NEEDS_ORT=1
fi

if [[ ! -d "${ANDROID_NDK_HOME:-}" ]]; then
  echo "Error: Android NDK is required for product-os-models-ffi Android builds." >&2
  exit 1
fi

static_ort_abi_ready() {
  local abi="$1"
  [[ -f "$ORT_ANDROID_ROOT/$abi/libonnxruntime_common.a" && \
     -f "$ORT_ANDROID_ROOT/$abi/libonnxruntime_session.a" && \
     -d "$ORT_ANDROID_ROOT/$abi/_deps" ]]
}

if [[ "$NEEDS_ORT" -eq 1 ]]; then
  [[ -d "${ORT_ANDROID_ROOT:-}" ]] || {
    echo "Error: ONNX features require ORT_ANDROID_ROOT with static archives." >&2
    exit 1
  }
  for target in "${TARGETS[@]}"; do
    case "$target" in
      x86_64-linux-android) static_ort_abi_ready x86_64 ;;
      aarch64-linux-android) static_ort_abi_ready arm64-v8a ;;
    esac || {
      echo "Error: static ONNX Runtime archives are missing for $target under $ORT_ANDROID_ROOT." >&2
      echo "Build ONNX Runtime for the selected Android ABIs and set ORT_ANDROID_ROOT before building this crate." >&2
      exit 1
    }
  done
  # The mobile FFI is linked against the static archives above. Do not let a
  # pre-existing dynamic ORT environment switch this shared library back to a
  # runtime-loaded `.so`.
  unset ORT_PREFER_DYNAMIC_LINK || true
fi

echo "== Building product-os-models-ffi for Android"
echo "  Crate: $CRATE_ROOT"
echo "  Targets: ${TARGETS[*]}"
echo "  Features: $MODELS_FEATURES"
echo "  ORT_ANDROID_ROOT: ${ORT_ANDROID_ROOT:-<unset>}"

cd "$CRATE_ROOT"
for target in "${TARGETS[@]}"; do
  echo "--- $target ---"
  case "$target" in
    x86_64-linux-android)
      export ANDROID_ABI=x86_64
      if [[ "$NEEDS_ORT" -eq 1 ]]; then
        export ORT_LIB_PATH="$ORT_ANDROID_ROOT/x86_64"
        export ORT_LIB_LOCATION="$ORT_ANDROID_ROOT/x86_64"
      fi
      ;;
    aarch64-linux-android)
      export ANDROID_ABI=arm64-v8a
      if [[ "$NEEDS_ORT" -eq 1 ]]; then
        export ORT_LIB_PATH="$ORT_ANDROID_ROOT/arm64-v8a"
        export ORT_LIB_LOCATION="$ORT_ANDROID_ROOT/arm64-v8a"
      fi
      ;;
  esac
  [[ -d "${ORT_LIB_LOCATION:-}" ]] && echo "  ORT_LIB_LOCATION=$ORT_LIB_LOCATION"
  cargo build --release --features "$MODELS_FEATURES" --target "$target"
done

echo ""
echo "Built:"
for target in "${TARGETS[@]}"; do
  echo "  $CRATE_ROOT/target/$target/release/libproduct_os_models_ffi.so"
done
