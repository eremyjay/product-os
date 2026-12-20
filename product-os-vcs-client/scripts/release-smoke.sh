#!/bin/sh
# Exercise an extracted release bundle without modifying the user's Git setup.
set -eu
BUNDLE=$(cd "${1:?pass the extracted bundle directory}" && pwd)
REAL_GIT=$(command -v git)
ROOT=$(mktemp -d "${TMPDIR:-/tmp}/patchwork-release-smoke.XXXXXX")
trap 'rm -rf "$ROOT"' EXIT
trap 'exit 1' HUP INT TERM
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
export PRODUCT_OS_VCS_REAL_GIT="$REAL_GIT" PRODUCT_OS_VCS_CONFIG="$ROOT/user.toml"
unset PRODUCT_OS_VCS_MODE GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
printf 'schema_version = 1\n' > "$ROOT/user.toml"
MANAGER="$BUNDLE/libexec/product-os-vcs/vcs-client"
INSTALL="$ROOT/install"
"$MANAGER" install --directory "$INSTALL"
export PATH="$INSTALL:$BUNDLE/bin:$PATH"
mkdir "$ROOT/repo"
"$REAL_GIT" -C "$ROOT/repo" init -q -b main
"$REAL_GIT" -C "$ROOT/repo" config user.name 'Release Smoke'
"$REAL_GIT" -C "$ROOT/repo" config user.email 'smoke@example.test'
printf 'initial\n' > "$ROOT/repo/file"
(cd "$ROOT/repo" && git add file && git commit -qm initial)
"$MANAGER" bootstrap "$ROOT/repo" > "$ROOT/preview.json"
ID=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["preview"]["source_state_id"])' "$ROOT/preview.json")
"$MANAGER" bootstrap --apply --expect "$ID" "$ROOT/repo" >/dev/null
printf 'schema_version = 1\nmode = "dual"\nauthority = "git"\n' > "$ROOT/repo/.patchwork-client.toml"
printf 'updated\n' > "$ROOT/repo/file"
(cd "$ROOT/repo" && git add file && git commit -m 'dual smoke' && git status --porcelain >/dev/null)
"$MANAGER" coordination-status "$ROOT/repo" > "$ROOT/status.json"
python3 - "$ROOT/status.json" <<'PY'
import json, sys
state = json.load(open(sys.argv[1]))["state"]
assert state["git_head"] and state["native_tip"]
PY
mkdir "$ROOT/native"
PRODUCT_OS_VCS_MODE=patchwork "$INSTALL/git" init "$ROOT/native"
printf 'native\n' > "$ROOT/native/file"
(cd "$ROOT/native" && PRODUCT_OS_VCS_MODE=patchwork git add file &&
    PRODUCT_OS_VCS_MODE=patchwork git commit -m native &&
    PRODUCT_OS_VCS_MODE=patchwork git status --short >/dev/null)
(cd "$ROOT/native" && "$BUNDLE/bin/patchwork" verify >/dev/null)
LINK=$(readlink "$INSTALL/git")
rm "$INSTALL/git"
printf 'unowned\n' > "$INSTALL/git"
if "$MANAGER" uninstall --directory "$INSTALL" 2>/dev/null; then
    echo 'Uninstall unexpectedly removed a changed link' >&2
    exit 1
fi
rm "$INSTALL/git"
ln -s "$LINK" "$INSTALL/git"
"$MANAGER" uninstall --directory "$INSTALL"
test ! -e "$INSTALL/git" && test ! -e "$INSTALL/vcs-client"
echo 'Release bundle install, routing, dual commit and rollback passed.'
