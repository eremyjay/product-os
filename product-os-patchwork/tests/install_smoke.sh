#!/bin/sh
set -eu

CRATE_DIR=$(cd "$(dirname "$0")/.." && pwd)
INSTALL_ROOT=$(mktemp -d /tmp/patchwork-install-smoke.XXXXXX)
REPOSITORY=$(mktemp -d /tmp/patchwork-install-repo.XXXXXX)
cleanup() {
    rm -rf "$INSTALL_ROOT" "$REPOSITORY"
}
trap cleanup EXIT HUP INT TERM

cargo install --profile release --offline --locked --path "$CRATE_DIR" --root "$INSTALL_ROOT"
PATCHWORK_BIN="$INSTALL_ROOT/bin/patchwork"
PW_BIN="$INSTALL_ROOT/bin/pw"
test -x "$PATCHWORK_BIN"
test -x "$PW_BIN"
test -x "$INSTALL_ROOT/bin/patchwork-mcp"
test ! -e "$INSTALL_ROOT/bin/git"

(
    cd "$REPOSITORY"
    "$PATCHWORK_BIN" init >/dev/null
    "$PW_BIN" status --json > status.json
    "$PATCHWORK_BIN" verify >/dev/null
)

python3 - "$REPOSITORY/status.json" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as handle:
    status = json.load(handle)
if status.get("schema_version") != 1:
    raise SystemExit("installed pw returned an unexpected status schema")
PY

printf 'cargo install smoke passed for patchwork, pw and patchwork-mcp\n'
