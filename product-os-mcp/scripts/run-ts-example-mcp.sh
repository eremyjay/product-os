#!/usr/bin/env bash
# Launch product-os-mcp-base with the compiled TypeScript extension example (Cursor dogfooding).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CRATE_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
EXAMPLE_DIR="${CRATE_DIR}/examples/typescript-extension"
CONFIG="${EXAMPLE_DIR}/mcp-base.prod.config.json"

if [[ ! -f "${EXAMPLE_DIR}/ts-process-built/dist/handler.js" ]]; then
  (cd "${EXAMPLE_DIR}" && npm install --no-audit --no-fund && npm run build) >&2
fi

TARGET_DIR="${CARGO_TARGET_DIR:-${CRATE_DIR}/target}"
for profile in release debug; do
  BIN="${TARGET_DIR}/${profile}/product-os-mcp-base"
  if [[ -x "${BIN}" ]]; then
    exec "${BIN}" --config "${CONFIG}"
  fi
done

exec cargo run --quiet --manifest-path "${CRATE_DIR}/Cargo.toml" --bin product-os-mcp-base -- \
  --config "${CONFIG}"
