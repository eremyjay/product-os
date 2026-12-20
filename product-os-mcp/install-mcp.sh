#!/usr/bin/env bash
# Convenience entry: build release artifacts and install product-os-ts-example for Cursor.
#
#   ./install-mcp.sh
#   ./install-mcp.sh --no-build
#   ./install-mcp.sh --debug
#
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
exec "${ROOT}/scripts/install-cursor-mcp.sh" "$@"
