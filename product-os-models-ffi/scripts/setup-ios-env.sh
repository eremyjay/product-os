#!/usr/bin/env bash
# Setup environment for building product-os-models-ffi for iOS.
# Source this before manual cargo builds, or use scripts/build-ios.sh.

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
if [[ -f "$CARGO_HOME/env" ]]; then
  set +e
  # shellcheck source=/dev/null
  source "$CARGO_HOME/env"
  set -e
fi
export PATH="$CARGO_HOME/bin:$PATH"

echo "== Checking Rust iOS targets..."
for t in aarch64-apple-ios x86_64-apple-ios aarch64-apple-ios-sim; do
  if rustup target list 2>/dev/null | grep -qx "$t"; then
    if ! rustup target list --installed 2>/dev/null | grep -qx "$t"; then
      echo "Adding target: $t (may require network)..."
      rustup target add "$t" || {
        echo "Warning: rustup target add $t failed. Install manually: rustup target add $t"
      }
    fi
  fi
done

if [[ -d "${ORT_IOS_ROOT:-}" ]]; then
  echo "== ORT_IOS_ROOT=$ORT_IOS_ROOT"
else
  echo "== ORT_IOS_ROOT=$ORT_IOS_ROOT (not found; onnx_llm builds will fail until ORT is provided)"
fi
