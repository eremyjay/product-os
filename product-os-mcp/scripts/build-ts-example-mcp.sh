#!/usr/bin/env bash
# Build product-os-mcp-base + compiled TypeScript extension example artifacts.
#
# Output (release by default):
#   target/release/product-os-mcp-base
#   examples/typescript-extension/ts-process-built/dist/handler.js
#   examples/typescript-extension/ts-mcp-child-built/dist/server.js
#
# Usage:
#   ./scripts/build-ts-example-mcp.sh [--debug]
#
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
PROFILE="${PRODUCT_OS_MCP_BUILD_PROFILE:-release}"
EXAMPLE_DIR="${ROOT}/examples/typescript-extension"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --debug)
      PROFILE=debug
      shift
      ;;
    --release)
      PROFILE=release
      shift
      ;;
    -h|--help)
      cat <<EOF
Usage: $(basename "$0") [--debug|--release]

Build product-os-mcp-base and the compiled TypeScript extension example.

Environment:
  PRODUCT_OS_MCP_BUILD_PROFILE   release (default) or debug
  CARGO_TARGET_DIR               default: ${ROOT}/target
EOF
      exit 0
      ;;
    *)
      echo "error: unknown option: $1" >&2
      exit 1
      ;;
  esac
done

echo "==> Building TypeScript extension artifacts in ${EXAMPLE_DIR}" >&2
(
  cd "${EXAMPLE_DIR}"
  npm install --no-audit --no-fund
  npm run build -w ts-process-built -w ts-mcp-child-built
)

BUILD_ARGS=(--manifest-path "${ROOT}/Cargo.toml" --bin product-os-mcp-base)
if [[ "${PROFILE}" == "release" ]]; then
  BUILD_ARGS+=(--release)
fi

echo "==> Building ${PROFILE} product-os-mcp-base (target dir: ${CARGO_TARGET_DIR})" >&2
cargo build "${BUILD_ARGS[@]}"

BASE_BIN="${CARGO_TARGET_DIR}/${PROFILE}/product-os-mcp-base"
for artifact in \
  "${BASE_BIN}" \
  "${EXAMPLE_DIR}/ts-process-built/dist/handler.js" \
  "${EXAMPLE_DIR}/ts-mcp-child-built/dist/server.js"; do
  if [[ ! -f "${artifact}" ]]; then
    echo "error: missing artifact: ${artifact}" >&2
    exit 1
  fi
done

echo "==> Built:"
echo "    Base binary: ${BASE_BIN}"
echo "    Process JS:  ${EXAMPLE_DIR}/ts-process-built/dist/handler.js"
echo "    Child JS:    ${EXAMPLE_DIR}/ts-mcp-child-built/dist/server.js"
