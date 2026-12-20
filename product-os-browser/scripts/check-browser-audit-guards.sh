#!/usr/bin/env bash
# Guard against re-introducing runtime panics in product-os-browser production code.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SRC="$ROOT/src"

count="$(rg -c 'todo!\(' "$SRC" 2>/dev/null | awk -F: '{s+=$2} END {print s+0}' || true)"
count="${count:-0}"
if [[ "$count" -gt 0 ]]; then
  echo "error: found $count todo!() in product-os-browser/src (must be 0)" >&2
  rg 'todo!\(' "$SRC" >&2 || true
  exit 1
fi

echo "ok: no todo!() in product-os-browser/src"
