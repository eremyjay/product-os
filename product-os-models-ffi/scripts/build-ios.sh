#!/usr/bin/env bash
# Build product-os-models-ffi for iOS.
# Usage: ./scripts/build-ios.sh [all|arm64|simulator|device|aarch64-apple-ios|x86_64-apple-ios|aarch64-apple-ios-sim]

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-.}")" && pwd)"
CRATE_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
export PRODUCT_OS_MODELS_FFI_CRATE="${PRODUCT_OS_MODELS_FFI_CRATE:-$CRATE_ROOT}"
# shellcheck source=setup-ios-env.sh
source "$SCRIPT_DIR/setup-ios-env.sh"

resolve_targets() {
  case "${1:-all}" in
    all|"") echo "aarch64-apple-ios x86_64-apple-ios aarch64-apple-ios-sim" ;;
    arm64|device|aarch64-apple-ios) echo "aarch64-apple-ios" ;;
    simulator|sim)
      if [[ "$(uname -m)" == "arm64" ]]; then
        echo "aarch64-apple-ios-sim"
      else
        echo "x86_64-apple-ios"
      fi
      ;;
    x86|x86_64|x86_64-apple-ios) echo "x86_64-apple-ios" ;;
    arm64-sim|aarch64-apple-ios-sim) echo "aarch64-apple-ios-sim" ;;
    *)
      echo "Error: unsupported iOS target selector '$1'" >&2
      echo "  Use one of: all, arm64, simulator, device, x86_64, arm64-sim, aarch64-apple-ios, x86_64-apple-ios, aarch64-apple-ios-sim" >&2
      exit 1
      ;;
  esac
}

TARGET_SELECTOR="${1:-all}"
TARGETS_STR="$(resolve_targets "$TARGET_SELECTOR")"
read -r -a TARGETS <<< "$TARGETS_STR"
MODELS_FEATURES="${MODELS_FEATURES:-ffi,onnx_llm}"
NEEDS_ORT=0
if [[ ",$MODELS_FEATURES," == *",onnx_llm,"* || ",$MODELS_FEATURES," == *",inference_onnx,"* || ",$MODELS_FEATURES," == *",ort_dynamic,"* ]]; then
  NEEDS_ORT=1
fi
export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-14.0}"

echo "== Building product-os-models-ffi for iOS"
echo "  Crate: $CRATE_ROOT"
echo "  Targets: ${TARGETS[*]}"
echo "  Features: $MODELS_FEATURES"
echo "  ORT_IOS_ROOT: ${ORT_IOS_ROOT:-<unset>}"

cd "$CRATE_ROOT"
for target in "${TARGETS[@]}"; do
  echo "--- $target ---"
  if [[ "$NEEDS_ORT" -eq 1 && ( ! -d "$ORT_IOS_ROOT/$target" || ! -f "$ORT_IOS_ROOT/$target/libonnxruntime.a" ) ]]; then
    echo "Error: expected $ORT_IOS_ROOT/$target/libonnxruntime.a for onnx_llm builds." >&2
    exit 1
  fi

  if [[ "$NEEDS_ORT" -eq 1 ]]; then
    export ORT_LIB_PATH="$ORT_IOS_ROOT/$target"
    export ORT_LIB_LOCATION="$ORT_IOS_ROOT/$target"
    echo "  ORT_LIB_LOCATION=$ORT_LIB_LOCATION"
  else
    unset ORT_LIB_PATH ORT_LIB_LOCATION || true
  fi

  # Cargo fingerprints include the target and enabled feature set. Cleaning
  # a shared target here discards unrelated app artifacts and is unnecessary
  # for normal relinks; opt in only for deliberate toolchain invalidation.
  if [[ "${MODELS_FFI_FORCE_CLEAN:-0}" == "1" ]]; then
    echo "  MODELS_FFI_FORCE_CLEAN=1: cleaning Cargo target $target..."
    cargo clean --target "$target"
  fi

  cargo build --release --features "$MODELS_FEATURES" --target "$target"
done

echo ""
echo "Built:"
for target in "${TARGETS[@]}"; do
  echo "  $CRATE_ROOT/target/$target/release/libproduct_os_models_ffi.a"
done
