#!/usr/bin/env bash
# Default ORT_IOS_ROOT / ORT_ANDROID_ROOT to this crate's vendored layout under vendor/onnxruntime/.
#
# Usage:
#   SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
#   # shellcheck source=ensure-ort-env.sh
#   source "$SCRIPT_DIR/ensure-ort-env.sh"
#
# Override by exporting the vars before sourcing.

if [[ "${BASH_SOURCE[0]}" == "${0}" ]]; then
  echo "Source this file, do not execute: source $(basename "${BASH_SOURCE[0]}")" >&2
  exit 1
fi

_ORT_ENV_SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
_CRATE_ROOT="$(cd "$_ORT_ENV_SCRIPT_DIR/../.." && pwd)"
unset _ORT_ENV_SCRIPT_DIR

: "${ORT_IOS_ROOT:=$_CRATE_ROOT/vendor/onnxruntime/ios}"
: "${ORT_ANDROID_ROOT:=$_CRATE_ROOT/vendor/onnxruntime/android}"
export ORT_IOS_ROOT ORT_ANDROID_ROOT

if [[ -d "$ORT_ANDROID_ROOT" ]] && [[ -f "$ORT_ANDROID_ROOT/arm64-v8a/libonnxruntime.so" || -f "$ORT_ANDROID_ROOT/x86_64/libonnxruntime.so" ]]; then
  export ORT_PREFER_DYNAMIC_LINK=1
fi

unset _CRATE_ROOT
