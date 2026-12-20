#!/usr/bin/env bash
# Build (release by default), stage the TypeScript extension example into ~/.cursor,
# and register product-os-ts-example in ~/.cursor/mcp.json.
#
# Staged layout:
#   ~/.cursor/product-os-ts-example/bin/product-os-mcp-base
#   ~/.cursor/product-os-ts-example/stage/{packages,examples/typescript-extension}
#
# Usage:
#   ./scripts/install-cursor-mcp.sh              # build release + install
#   ./scripts/install-cursor-mcp.sh --no-build   # stage existing artifacts
#   ./scripts/install-cursor-mcp.sh --debug      # debug build profile
#
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
PROFILE="${PRODUCT_OS_MCP_BUILD_PROFILE:-release}"
SERVER_NAME="product-os-ts-example"
EXAMPLE_SRC="${ROOT}/examples/typescript-extension"
HANDLER_PKG_SRC="${ROOT}/packages/mcp-process-handler"
DO_BUILD=1

usage() {
  cat <<EOF
Usage: $(basename "$0") [options]

Build and register ${SERVER_NAME} in ~/.cursor/mcp.json.

Options:
  --no-build     Skip build (use existing artifacts in target/ and examples/)
  --debug        Use debug profile (default: release)
  --release      Use release profile
  -h, --help     Show this help

After install, reload MCP in Cursor (Settings → MCP → restart ${SERVER_NAME}).
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-build)
      DO_BUILD=0
      shift
      ;;
    --debug)
      PROFILE=debug
      shift
      ;;
    --release)
      PROFILE=release
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

HOME_DIR="${HOME:?HOME is not set}"
INSTALL_DIR="${HOME_DIR}/.cursor/${SERVER_NAME}"
STAGE_DIR="${INSTALL_DIR}/stage"
BIN_DIR="${INSTALL_DIR}/bin"
CURSOR_MCP="${HOME_DIR}/.cursor/mcp.json"
BASE_BIN="${CARGO_TARGET_DIR}/${PROFILE}/product-os-mcp-base"
CONFIG_REL="examples/typescript-extension/mcp-base.prod.config.json"
CONFIG_PATH="${STAGE_DIR}/${CONFIG_REL}"

if [[ "${DO_BUILD}" -eq 1 ]]; then
  PRODUCT_OS_MCP_BUILD_PROFILE="${PROFILE}" "${ROOT}/scripts/build-ts-example-mcp.sh" \
    "$([[ "${PROFILE}" == debug ]] && echo --debug || echo --release)"
fi

for artifact in \
  "${BASE_BIN}" \
  "${EXAMPLE_SRC}/ts-process-built/dist/handler.js" \
  "${EXAMPLE_SRC}/ts-mcp-child-built/dist/server.js" \
  "${EXAMPLE_SRC}/mcp-base.prod.config.json"; do
  if [[ ! -f "${artifact}" ]]; then
    echo "error: missing artifact: ${artifact}" >&2
    echo "       run without --no-build or build manually first" >&2
    exit 1
  fi
done

echo "==> Staging ${SERVER_NAME} → ${INSTALL_DIR}" >&2
rm -rf "${STAGE_DIR}"
mkdir -p "${BIN_DIR}" "${STAGE_DIR}/packages/mcp-process-handler" "${STAGE_DIR}/examples/typescript-extension"

cp "${BASE_BIN}" "${BIN_DIR}/product-os-mcp-base"
chmod +x "${BIN_DIR}/product-os-mcp-base"

cp "${HANDLER_PKG_SRC}/package.json" "${STAGE_DIR}/packages/mcp-process-handler/"
cp -R "${HANDLER_PKG_SRC}/dist" "${STAGE_DIR}/packages/mcp-process-handler/"

for name in package.json package-lock.json mcp-base.prod.config.json; do
  cp "${EXAMPLE_SRC}/${name}" "${STAGE_DIR}/examples/typescript-extension/"
done

for workspace in ts-process-built ts-mcp-child-built; do
  dst="${STAGE_DIR}/examples/typescript-extension/${workspace}"
  mkdir -p "${dst}"
  cp "${EXAMPLE_SRC}/${workspace}/package.json" "${dst}/"
  cp "${EXAMPLE_SRC}/${workspace}/manifest.json" "${dst}/"
  cp -R "${EXAMPLE_SRC}/${workspace}/dist" "${dst}/"
done

(
  cd "${STAGE_DIR}/examples/typescript-extension"
  npm install --omit=dev --no-audit --no-fund
)

MCP_ENTRY="$(python3 - <<PY
import json
print(json.dumps({
    "command": "${BIN_DIR}/product-os-mcp-base",
    "args": ["--config", "${CONFIG_PATH}"],
    "enabled": True,
}))
PY
)"

python3 - <<PY
import json
from pathlib import Path

path = Path("${CURSOR_MCP}")
entry = json.loads("""${MCP_ENTRY}""")

if path.exists():
    root = json.loads(path.read_text())
else:
    root = {}

if not isinstance(root, dict):
    raise SystemExit(f"error: {path} root must be a JSON object")

servers = root.setdefault("mcpServers", {})
if not isinstance(servers, dict):
    raise SystemExit(f"error: {path} mcpServers must be a JSON object")

servers["${SERVER_NAME}"] = entry
path.parent.mkdir(parents=True, exist_ok=True)
path.write_text(json.dumps(root, indent=2) + "\n")
print(f"registered ${SERVER_NAME} → {path}")
PY

echo "==> Done (${PROFILE} profile)."
echo "    Binary:  ${BIN_DIR}/product-os-mcp-base"
echo "    Config:  ${CONFIG_PATH}"
echo "    Cursor:  ${CURSOR_MCP}"
echo "    Reload MCP in Cursor to connect."
