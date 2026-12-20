#!/usr/bin/env bash
# Characterization baseline for product-os-browser (line counts, guards, clippy allows).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SRC="$ROOT/src"

echo "== product-os-browser baseline =="

todo_count="$(rg -c 'todo!\(' "$SRC" 2>/dev/null | awk -F: '{s+=$2} END {print s+0}' || true)"
todo_count="${todo_count:-0}"
echo "todo!(): $todo_count"

prod_panic_count="$(rg 'panic!\(' "$SRC" --glob '!**/tests/**' 2>/dev/null | wc -l | tr -d ' ')"
echo "panic! in src (excl tests): $prod_panic_count"

clippy_allow_count="$(rg -c '#!\[allow\(' "$ROOT/src/lib.rs" 2>/dev/null || echo 0)"
echo "lib.rs allow attributes: $clippy_allow_count"

browser_client_lines="$(wc -l < "$SRC/client/socket/browser_client.rs" | tr -d ' ')"
echo "browser_client.rs lines: $browser_client_lines"

inherent_lines="$(wc -l < "$SRC/client/socket/inherent.rs" | tr -d ' ')"
echo "inherent.rs lines: $inherent_lines"

echo "running cargo test --quiet..."
(cd "$ROOT" && cargo test --quiet)

echo "ok: baseline checks passed"
