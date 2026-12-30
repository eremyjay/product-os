#!/bin/sh
# Exercise the dual client against a temporary authenticated loopback OpenSSH server.
set -eu
CLIENT_DIR=$(cd "$(dirname "$0")/.." && pwd)
PATCHWORK_REPO=${PATCHWORK_REPO:-"$CLIENT_DIR/../../public-solutions/patchwork"}
PATCHWORK_DIR=$(cd "$PATCHWORK_REPO/product-os-patchwork" && pwd)
MCP_DIR=$(cd "$PATCHWORK_REPO/product-os-patchwork-mcp" && pwd)
REAL_GIT=$(command -v git)
REAL_SSH=$(command -v ssh)
SSHD=$(command -v sshd || printf /usr/sbin/sshd)
KEYGEN=$(command -v ssh-keygen)
TARGET=${CARGO_TARGET_DIR:-"$PATCHWORK_DIR/target"}
case "$TARGET" in /*) ;; *) TARGET="$(pwd)/$TARGET" ;; esac
TEST_DIR=$(mktemp -d /tmp/product-os-vcs-sshd.XXXXXX)
SSHD_PID=
cleanup() {
    result=$?
    if [ "$result" -ne 0 ]; then
        echo "Real SSH dual test failed." >&2
        [ ! -f "$TEST_DIR/sshd.log" ] || tail -20 "$TEST_DIR/sshd.log" >&2
    fi
    if [ -n "$SSHD_PID" ]; then
        kill "$SSHD_PID" 2>/dev/null || true
        wait "$SSHD_PID" 2>/dev/null || true
    fi
    rm -rf "$TEST_DIR"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
mkdir -p "$TEST_DIR/bin" "$TEST_DIR/allowed/demo" "$TEST_DIR/source" "$TEST_DIR/git-remote.git"
chmod 700 "$TEST_DIR"
"$KEYGEN" -q -t ed25519 -N '' -f "$TEST_DIR/host_key"
"$KEYGEN" -q -t ed25519 -N '' -f "$TEST_DIR/client_key"
"$KEYGEN" -q -t ed25519 -N '' -f "$TEST_DIR/denied_key"
cp "$TEST_DIR/client_key.pub" "$TEST_DIR/authorized_keys"
chmod 600 "$TEST_DIR/host_key" "$TEST_DIR/client_key" "$TEST_DIR/denied_key" "$TEST_DIR/authorized_keys"
PORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1]); s.close()')
printf '[127.0.0.1]:%s %s\n' "$PORT" "$(awk '{print $1, $2}' "$TEST_DIR/host_key.pub")" > "$TEST_DIR/known_hosts"
for key in client denied; do
    cat > "$TEST_DIR/$key.conf" <<CONFIG
Host vcs-test
  HostName 127.0.0.1
  Port $PORT
  User $(id -un)
  IdentityFile $TEST_DIR/${key}_key
  IdentitiesOnly yes
  UserKnownHostsFile $TEST_DIR/known_hosts
  StrictHostKeyChecking yes
  BatchMode yes
CONFIG
done
cat > "$TEST_DIR/sshd.conf" <<CONFIG
Port $PORT
ListenAddress 127.0.0.1
HostKey $TEST_DIR/host_key
PidFile $TEST_DIR/sshd.pid
AuthorizedKeysFile $TEST_DIR/authorized_keys
StrictModes no
PubkeyAuthentication yes
AuthenticationMethods publickey
PasswordAuthentication no
PermitRootLogin no
UsePAM no
AllowUsers $(id -un)
SetEnv PATCHWORK_EXCHANGE_ROOT=$TEST_DIR/allowed PATH=$TEST_DIR/bin:/usr/bin:/bin
LogLevel VERBOSE
CONFIG
"$SSHD" -D -e -f "$TEST_DIR/sshd.conf" > "$TEST_DIR/sshd.log" 2>&1 &
SSHD_PID=$!
sleep 1
"$REAL_SSH" -F "$TEST_DIR/client.conf" vcs-test true
if "$REAL_SSH" -F "$TEST_DIR/denied.conf" vcs-test true 2>/dev/null; then
    echo 'Unauthorized SSH key unexpectedly succeeded' >&2
    exit 1
fi
echo 'Authenticated loopback SSH and denied-key check passed.'
export CARGO_TARGET_DIR="$TARGET"
if [ "${PRODUCT_OS_VCS_TEST_PREBUILT:-0}" != 1 ]; then
cargo build --offline --locked --release --manifest-path "$PATCHWORK_DIR/Cargo.toml" --bin patchwork
cargo build --offline --locked --release --manifest-path "$CLIENT_DIR/Cargo.toml" --bin git --bin vcs-client
cargo build --offline --locked --release --manifest-path "$MCP_DIR/Cargo.toml" --bin patchwork-mcp
fi
PATCHWORK="$TARGET/release/patchwork"
CLIENT="$TARGET/release/vcs-client"
SHIM="$TARGET/release/git"
cat > "$TEST_DIR/bin/ssh" <<WRAPPER
#!/bin/sh
exec "$REAL_SSH" -F "$TEST_DIR/client.conf" "\$@"
WRAPPER
cat > "$TEST_DIR/bin/patchwork" <<WRAPPER
#!/bin/sh
exec "$PATCHWORK" "\$@"
WRAPPER
chmod 755 "$TEST_DIR/bin/ssh" "$TEST_DIR/bin/patchwork"
export PATH="$TEST_DIR/bin:$PATH" PRODUCT_OS_VCS_REAL_GIT="$REAL_GIT"
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0
export GIT_SSH_VARIANT=ssh
unset PRODUCT_OS_VCS_MODE PRODUCT_OS_VCS_CONFIG GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
# Confirm the remote shell receives the Patchwork executable and root restriction.
"$REAL_SSH" -F "$TEST_DIR/client.conf" vcs-test 'command -v patchwork >/dev/null'
"$REAL_GIT" -C "$TEST_DIR/git-remote.git" init --bare -q -b main
"$REAL_GIT" -C "$TEST_DIR/source" init -q -b main
"$REAL_GIT" -C "$TEST_DIR/source" config user.name 'SSH Test'
"$REAL_GIT" -C "$TEST_DIR/source" config user.email 'ssh-test@example.test'
printf 'initial\n' > "$TEST_DIR/source/file"
"$REAL_GIT" -C "$TEST_DIR/source" add file
"$REAL_GIT" -C "$TEST_DIR/source" commit -qm initial
"$REAL_GIT" -C "$TEST_DIR/source" remote add origin "vcs-test:$TEST_DIR/git-remote.git"
"$REAL_GIT" -C "$TEST_DIR/source" push -q origin main
"$REAL_GIT" clone -q "$TEST_DIR/source" "$TEST_DIR/allowed/demo"
bootstrap() {
    directory=$1
    "$CLIENT" bootstrap "$directory" > "$TEST_DIR/preview.json"
    id=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["preview"]["source_state_id"])' "$TEST_DIR/preview.json")
    "$CLIENT" bootstrap --apply --expect "$id" "$directory" >/dev/null
}
configure() {
    directory=$1
    cat > "$directory/.patchwork-client.toml" <<CONFIG
schema_version = 1
mode = "dual"
authority = "git"
[git]
remote = "origin"
[patchwork]
peer = "origin"
[dual]
publish = "both"
CONFIG
    (cd "$directory" && "$PATCHWORK" thread exchange peer add origin --to vcs-test --repository demo >/dev/null)
}
bootstrap "$TEST_DIR/source"
bootstrap "$TEST_DIR/allowed/demo"
configure "$TEST_DIR/source"
printf 'published over SSH\n' > "$TEST_DIR/source/file"
(cd "$TEST_DIR/source" && "$SHIM" add file && "$SHIM" commit -m 'SSH publication' && "$SHIM" push origin)
source_head=$("$REAL_GIT" -C "$TEST_DIR/source" rev-parse HEAD)
remote_head=$("$REAL_GIT" -C "$TEST_DIR/git-remote.git" rev-parse main)
[ "$source_head" = "$remote_head" ]
"$REAL_GIT" clone -q "vcs-test:$TEST_DIR/git-remote.git" "$TEST_DIR/reader"
"$REAL_GIT" -C "$TEST_DIR/reader" remote set-url origin "vcs-test:$TEST_DIR/git-remote.git"
bootstrap "$TEST_DIR/reader"
configure "$TEST_DIR/reader"
(cd "$TEST_DIR/source" && printf 'second SSH publication\n' > file &&
    "$SHIM" add file && "$SHIM" commit -m 'second SSH publication' && "$SHIM" push origin)
(cd "$TEST_DIR/reader" && "$SHIM" fetch origin && "$SHIM" pull --ff-only origin)
[ "$("$REAL_GIT" -C "$TEST_DIR/reader" rev-parse HEAD)" = "$("$REAL_GIT" -C "$TEST_DIR/source" rev-parse HEAD)" ]
cmp "$TEST_DIR/reader/file" "$TEST_DIR/source/file"
"$CLIENT" reconcile --dry-run "$TEST_DIR/reader" > "$TEST_DIR/reconcile.json"
python3 -c 'import json,sys; assert json.load(open(sys.argv[1]))["observation"]["relation"] == "synchronized"' "$TEST_DIR/reconcile.json"
"$REAL_GIT" -C "$TEST_DIR/reader" config user.name 'SSH Test'
"$REAL_GIT" -C "$TEST_DIR/reader" config user.email 'ssh-test@example.test'
python3 "$MCP_DIR/tests/real_sshd_client.py" \
    "$TARGET/release/patchwork-mcp" "$PATCHWORK" "$TEST_DIR/reader"
(cd "$TEST_DIR/source" && "$SHIM" fetch origin && "$SHIM" pull --ff-only origin)
cmp "$TEST_DIR/reader/file" "$TEST_DIR/source/file"
[ "$("$REAL_GIT" -C "$TEST_DIR/reader" rev-parse HEAD)" = "$("$REAL_GIT" -C "$TEST_DIR/source" rev-parse HEAD)" ]
ln -s "$TEST_DIR/source" "$TEST_DIR/allowed/escape"
if "$PATCHWORK" thread exchange list --from vcs-test --repository escape >/dev/null 2>&1; then
    echo 'SSH repository selector escaped the allowed root' >&2
    exit 1
fi
echo 'Real SSH dual push, fetch, pull, key rejection and root confinement passed.'
if [ "${PRODUCT_OS_VCS_BENCHMARK:-0}" = 1 ]; then
    # Each push runs the Git and Patchwork transfers concurrently.
    (
        cd "$TEST_DIR/source"
        for sample in 1 2 3; do
            python3 -c 'import hashlib,sys; sys.stdout.buffer.write(hashlib.shake_256(sys.argv[1].encode()).digest(1024*1024))' "$sample" > payload
            "$SHIM" add payload
            "$SHIM" commit -m "benchmark $sample" >/dev/null
            python3 - "$SHIM" <<'PY'
import subprocess, sys, time
start = time.perf_counter()
subprocess.run([sys.argv[1], "push", "origin"], check=True, stdout=subprocess.DEVNULL)
print("parallel_dual_push_1MiB_ms=%.2f" % ((time.perf_counter() - start) * 1000))
PY
        done
    )
fi
