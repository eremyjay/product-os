#!/usr/bin/env bash
# Smoke-test the TypeScript extension example against product-os-mcp-base (prod config).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
EXAMPLE_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
CRATE_DIR="$(cd "${EXAMPLE_DIR}/../.." && pwd)"

CONFIG="${EXAMPLE_DIR}/mcp-base.prod.config.json"

if [[ ! -f "${CONFIG}" ]]; then
  echo "smoke-ts-example: missing config ${CONFIG}" >&2
  exit 1
fi

if [[ ! -f "${EXAMPLE_DIR}/ts-process-built/dist/handler.js" ]]; then
  echo "smoke-ts-example: run npm run build in ${EXAMPLE_DIR} first" >&2
  exit 1
fi

if [[ ! -f "${EXAMPLE_DIR}/ts-mcp-child-built/dist/server.js" ]]; then
  echo "smoke-ts-example: run npm run build in ${EXAMPLE_DIR} first" >&2
  exit 1
fi

if [[ -n "${CARGO_BIN_EXE_product_os_mcp_base:-}" && -x "${CARGO_BIN_EXE_product_os_mcp_base}" ]]; then
  BASE_BIN="${CARGO_BIN_EXE_product_os_mcp_base}"
else
  TARGET_DIR="${CARGO_TARGET_DIR:-${CRATE_DIR}/target}"
  PROFILE="${CARGO_PROFILE:-debug}"
  BASE_BIN="${TARGET_DIR}/${PROFILE}/product-os-mcp-base"
  if [[ ! -x "${BASE_BIN}" ]]; then
    echo "smoke-ts-example: building product-os-mcp-base..." >&2
    (cd "${CRATE_DIR}" && cargo build --quiet --bin product-os-mcp-base)
  fi
fi

assert_contains() {
  local haystack="$1"
  local needle="$2"
  local label="$3"
  if [[ "${haystack}" != *"${needle}"* ]]; then
    echo "smoke-ts-example: ${label}: expected substring '${needle}' in: ${haystack}" >&2
    exit 1
  fi
}

read_rpc_result() {
  local want_id="$1"
  while IFS= read -r line; do
    line="${line//$'\r'/}"
    [[ -z "${line}" || "${line}" != "{"* ]] && continue
    local id
    id="$(printf '%s' "${line}" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(d.get("id",""))')"
    if [[ "${id}" == "${want_id}" ]]; then
      if printf '%s' "${line}" | python3 -c 'import json,sys; d=json.load(sys.stdin); sys.exit(0 if "result" in d else 1)'; then
        printf '%s' "${line}" | python3 -c 'import json,sys; print(json.dumps(json.load(sys.stdin)["result"]))'
        return 0
      fi
      echo "smoke-ts-example: rpc error for id=${want_id}: ${line}" >&2
      exit 1
    fi
  done
}

run_case() {
  local id="$1"
  local method="$2"
  local params="$3"
  local expect="$4"
  local payload
  payload="$(printf '%s\n' \
    '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"smoke","version":"0"}}}' \
    '{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}' \
    "$(printf '{"jsonrpc":"2.0","id":%s,"method":"%s","params":%s}' "${id}" "${method}" "${params}")")"
  local result
  result="$(printf '%s\n' "${payload}" | "${BASE_BIN}" --config "${CONFIG}" 2>/dev/null | read_rpc_result "${id}")"
  assert_contains "${result}" "${expect}" "id=${id} ${method}"
  echo "ok id=${id} ${method}"
}

echo "smoke-ts-example: using ${BASE_BIN}" >&2
echo "smoke-ts-example: config ${CONFIG}" >&2

run_case 3 tools/call '{"name":"ts_greet","arguments":{"name":"Ada"}}' "Hello, Ada, from TypeScript (built)"
run_case 4 tools/call '{"name":"ts_sum","arguments":{"values":[2,3,4]}}' "sum = 9"
run_case 5 tools/call '{"name":"mcp__ts-tools__reverse","arguments":{"text":"hello"}}' "olleh"
run_case 6 tools/call '{"name":"mcp__ts-tools__now","arguments":{}}' "202"

echo "smoke-ts-example: all checks passed" >&2
