#!/bin/sh
set -eu

CRATE_DIR=$(cd "$(dirname "$0")/.." && pwd)
PATCHWORK_MANIFEST="$CRATE_DIR/Cargo.toml"
cargo build --offline --locked --release --manifest-path "$PATCHWORK_MANIFEST" \
    --features git-shim --bin patchwork --bin git
PATCHWORK_BIN="$CRATE_DIR/target/release/patchwork"
PATCHWORK_GIT_BIN="$CRATE_DIR/target/release/git"
SSH_BIN=$(command -v ssh)
SSHD_BIN=$(command -v sshd || command -v /usr/sbin/sshd)
SSH_KEYGEN_BIN=$(command -v ssh-keygen)
TEST_DIR=$(mktemp -d /tmp/patchwork-real-sshd.XXXXXX)
SSHD_PID=

cleanup() {
    result=$?
    if [ "$result" -ne 0 ]; then
        if [ "${PATCHWORK_KEEP_SSH_TEST_DIR:-0}" = 1 ]; then
            echo "real-sshd exchange failed; keeping test directory: $TEST_DIR" >&2
        else
            echo "real-sshd exchange failed; captured diagnostics:" >&2
            find "$TEST_DIR" -maxdepth 1 -type f \( -name '*.err' -o -name 'sshd.log' \) \
                -exec sh -c 'echo "--- $1" >&2; tail -n 8 "$1" >&2' sh {} \;
        fi
    fi
    if [ -n "$SSHD_PID" ]; then
        kill "$SSHD_PID" 2>/dev/null || true
        wait "$SSHD_PID" 2>/dev/null || true
    fi
    if [ "${PATCHWORK_KEEP_SSH_TEST_DIR:-0}" != 1 ] || [ "$result" -eq 0 ]; then
        rm -rf "$TEST_DIR"
    fi
}
trap cleanup EXIT HUP INT TERM

mkdir -p "$TEST_DIR/allowed/remote" "$TEST_DIR/outside" "$TEST_DIR/source" \
    "$TEST_DIR/receiver" "$TEST_DIR/fetcher" "$TEST_DIR/bin"
printf 'local untracked work must survive fetch\n' \
    > "$TEST_DIR/local-untracked.expected"
(
    cd "$TEST_DIR/allowed/remote"
    "$PATCHWORK_BIN" init >/dev/null
)
(
    cd "$TEST_DIR/outside"
    "$PATCHWORK_BIN" init >/dev/null
)
(
    cd "$TEST_DIR/source"
    "$PATCHWORK_BIN" init >/dev/null
)
(
    cd "$TEST_DIR/receiver"
    "$PATCHWORK_BIN" init >/dev/null
)
ln -s "$TEST_DIR/outside" "$TEST_DIR/allowed/escape"

"$SSH_KEYGEN_BIN" -q -t ed25519 -N '' -f "$TEST_DIR/host_key"
"$SSH_KEYGEN_BIN" -q -t ed25519 -N '' -f "$TEST_DIR/authorized_key"
"$SSH_KEYGEN_BIN" -q -t ed25519 -N '' -f "$TEST_DIR/denied_key"
cp "$TEST_DIR/authorized_key.pub" "$TEST_DIR/authorized_keys"
chmod 600 "$TEST_DIR/host_key" "$TEST_DIR/authorized_key" "$TEST_DIR/denied_key" \
    "$TEST_DIR/authorized_keys"

PORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1]); s.close()')
HOST_KEY_DATA=$(awk '{print $1, $2}' "$TEST_DIR/host_key.pub")
printf '[127.0.0.1]:%s %s\n' "$PORT" "$HOST_KEY_DATA" > "$TEST_DIR/known_hosts"

write_client_config() {
    key_name=$1
    config_name=$2
    cat > "$TEST_DIR/$config_name" <<EOF
Host patchwork-real-sshd
  HostName 127.0.0.1
  Port $PORT
  User $(id -un)
  IdentityFile $TEST_DIR/$key_name
  IdentitiesOnly yes
  UserKnownHostsFile $TEST_DIR/known_hosts
  StrictHostKeyChecking yes
EOF
}
write_client_config authorized_key client_config
write_client_config denied_key denied_config

cat > "$TEST_DIR/bin/ssh" <<'EOF'
#!/bin/sh
if [ -n "${PATCHWORK_TEST_DROP_DATA_CHUNK:-}" ]; then
    exec python3 "$SSH_FAULT_PROXY" "$@"
fi
exec "$REAL_SSH" -F "$SSH_TEST_CONFIG" "$@"
EOF
cat > "$TEST_DIR/ssh_fault_proxy.py" <<'PY'
import json
import os
import subprocess
import sys
import threading


command = [
    os.environ["REAL_SSH"],
    "-F",
    os.environ["SSH_TEST_CONFIG"],
    *sys.argv[1:],
]
child = subprocess.Popen(
    command,
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    stderr=subprocess.DEVNULL,
    bufsize=0,
)


def relay_stdin():
    try:
        while True:
            chunk = sys.stdin.buffer.read(65536)
            if not chunk:
                break
            child.stdin.write(chunk)
            child.stdin.flush()
    except (BrokenPipeError, OSError):
        pass
    finally:
        try:
            child.stdin.close()
        except OSError:
            pass


def read_exact(length):
    result = bytearray()
    while len(result) < length:
        chunk = child.stdout.read(min(65536, length - len(result)))
        if not chunk:
            break
        result.extend(chunk)
    return bytes(result)


def emit(data):
    sys.stdout.buffer.write(data)
    sys.stdout.buffer.flush()


threading.Thread(target=relay_stdin, daemon=True).start()
prefix = read_exact(4)
if len(prefix) != 4:
    emit(prefix)
    sys.exit(child.wait())
header_length = int.from_bytes(prefix, "big")
header = read_exact(header_length)
if len(header) != header_length:
    emit(prefix + header)
    sys.exit(child.wait())
try:
    response = json.loads(header)
except json.JSONDecodeError:
    emit(prefix + header)
    sys.exit(child.wait())

manifest_length = int(response.get("manifest_length", 0))
pack_chunk_length = int(response.get("pack_chunk_length", 0))
body_length = manifest_length + pack_chunk_length
if pack_chunk_length:
    counter_path = os.environ["PATCHWORK_TEST_DROP_COUNTER_FILE"]
    try:
        with open(counter_path, encoding="ascii") as handle:
            count = int(handle.read())
    except FileNotFoundError:
        count = 0
    count += 1
    with open(counter_path, "w", encoding="ascii") as handle:
        handle.write(str(count))
    if count == int(os.environ["PATCHWORK_TEST_DROP_DATA_CHUNK"]):
        emit(prefix + header)
        body = read_exact(manifest_length + min(
            int(os.environ.get("PATCHWORK_TEST_DROP_BYTES", "1048576")),
            pack_chunk_length,
        ))
        emit(body)
        child.kill()
        child.wait()
        sys.exit(86)

emit(prefix + header)
emit(read_exact(body_length))
while True:
    chunk = child.stdout.read(65536)
    if not chunk:
        break
    emit(chunk)
sys.exit(child.wait())
PY
cat > "$TEST_DIR/bin/patchwork" <<EOF
#!/bin/sh
exec "$PATCHWORK_BIN" "\$@"
EOF
chmod 755 "$TEST_DIR/bin/ssh" "$TEST_DIR/bin/patchwork"

cat > "$TEST_DIR/sshd_config" <<EOF
Port $PORT
ListenAddress 127.0.0.1
HostKey $TEST_DIR/host_key
PidFile $TEST_DIR/sshd.pid
AuthorizedKeysFile $TEST_DIR/authorized_keys
StrictModes no
PubkeyAuthentication yes
AuthenticationMethods publickey
PasswordAuthentication no
PermitEmptyPasswords no
PermitRootLogin no
UsePAM no
AllowUsers $(id -un)
SetEnv PATCHWORK_EXCHANGE_ROOT=$TEST_DIR/allowed PATH=$TEST_DIR/bin:/usr/bin:/bin
LogLevel VERBOSE
EOF
"$SSHD_BIN" -D -e -f "$TEST_DIR/sshd_config" > "$TEST_DIR/sshd.log" 2>&1 &
SSHD_PID=$!
sleep 1
"$SSH_BIN" -F "$TEST_DIR/client_config" patchwork-real-sshd true

export PATH="$TEST_DIR/bin:/usr/bin:/bin"
export REAL_SSH="$SSH_BIN"
export SSH_TEST_CONFIG="$TEST_DIR/client_config"
export SSH_FAULT_PROXY="$TEST_DIR/ssh_fault_proxy.py"

(
    cd "$TEST_DIR/source"
    printf 'authenticated exchange payload\n' > payload.txt
    "$PATCHWORK_BIN" include payload.txt >/dev/null
    "$PATCHWORK_BIN" record -m 'real sshd publish' >/dev/null
    "$PATCHWORK_BIN" thread exchange publish weft --to patchwork-real-sshd \
        --repository remote --json > "$TEST_DIR/publish.json"
    "$PATCHWORK_BIN" thread exchange list --from patchwork-real-sshd \
        --repository remote --json > "$TEST_DIR/list.json"
)
INITIAL_REMOTE_TIP=$(cat "$TEST_DIR/allowed/remote/.patchwork/threads/weft")
(
    cd "$TEST_DIR/receiver"
    "$PATCHWORK_BIN" thread exchange receive --from patchwork-real-sshd \
        --repository remote --thread weft --as from-real-sshd --json \
        > "$TEST_DIR/receive.json"
)

if SSH_TEST_CONFIG="$TEST_DIR/denied_config" "$PATCHWORK_BIN" \
    thread exchange list --from patchwork-real-sshd \
    --repository remote > "$TEST_DIR/denied-read.out" 2> "$TEST_DIR/denied-read.err"; then
    echo 'unauthorized SSH read unexpectedly succeeded' >&2
    exit 1
fi

(
    cd "$TEST_DIR/source"
    printf 'unauthorized update must not publish\n' > payload.txt
    "$PATCHWORK_BIN" include payload.txt >/dev/null
    "$PATCHWORK_BIN" record -m 'unauthorized update attempt' >/dev/null
    if SSH_TEST_CONFIG="$TEST_DIR/denied_config" "$PATCHWORK_BIN" \
        thread exchange publish weft --to patchwork-real-sshd \
        --repository remote --json > "$TEST_DIR/denied-write.out" \
        2> "$TEST_DIR/denied-write.err"; then
        echo 'unauthorized SSH write unexpectedly succeeded' >&2
        exit 1
    fi
)

(
    cd "$TEST_DIR/allowed/remote"
    "$PATCHWORK_BIN" thread list --json > "$TEST_DIR/remote-after-denied-write.json"
)

if "$PATCHWORK_BIN" thread exchange list --from patchwork-real-sshd \
    --repository escape --json > "$TEST_DIR/escape-read.out" \
    2> "$TEST_DIR/escape-read.err"; then
    echo 'repository selector escaped PATCHWORK_EXCHANGE_ROOT' >&2
    exit 1
fi
if (
    cd "$TEST_DIR/source"
    "$PATCHWORK_BIN" thread exchange publish weft --to patchwork-real-sshd \
        --repository escape --json
) > "$TEST_DIR/escape-write.out" 2> "$TEST_DIR/escape-write.err"; then
    echo 'repository selector escaped PATCHWORK_EXCHANGE_ROOT for publish' >&2
    exit 1
fi

python3 - "$TEST_DIR/publish.json" "$TEST_DIR/list.json" \
    "$TEST_DIR/receive.json" "$TEST_DIR/denied-read.err" \
    "$TEST_DIR/denied-write.err" "$TEST_DIR/remote-after-denied-write.json" <<'PY'
import json
import sys

for path in sys.argv[1:4]:
    with open(path, encoding="utf-8") as handle:
        json.load(handle)
for path in sys.argv[4:]:
    if path.endswith("remote-after-denied-write.json"):
        continue
    with open(path, encoding="utf-8") as handle:
        diagnostics = handle.read()
    if "OpenSSH exchange endpoint exited before replying" not in diagnostics:
        raise SystemExit(f"unexpected denied-key diagnostic in {path}: {diagnostics}")
with open(sys.argv[1], encoding="utf-8") as handle:
    published = json.load(handle)
with open(sys.argv[6], encoding="utf-8") as handle:
    remote_after = json.load(handle)
remote_weft = next(thread for thread in remote_after["threads"] if thread["name"] == "weft")
if remote_weft["revision"] != published["thread_tip"]:
    raise SystemExit("unauthorized publish changed the remote thread pointer")
PY

(
    cd "$TEST_DIR/fetcher"
    "$PATCHWORK_BIN" init >/dev/null
    "$PATCHWORK_BIN" thread exchange peer add origin --to patchwork-real-sshd \
        --repository remote >/dev/null
    cp "$TEST_DIR/local-untracked.expected" local-untracked.txt
    "$PATCHWORK_BIN" thread list --json > "$TEST_DIR/fetcher-threads-before.json"
    "$PATCHWORK_BIN" status --json > "$TEST_DIR/fetcher-status-before.json"
    cp .patchwork/active-thread "$TEST_DIR/fetcher-active-before"
    cp .patchwork/threads/weft "$TEST_DIR/fetcher-weft-before"
    find .patchwork/worklooms -type f -exec shasum -a 256 {} \; | sort \
        > "$TEST_DIR/fetcher-worklooms-before"

    "$PATCHWORK_BIN" thread exchange prefetch origin weft > "$TEST_DIR/fetch-first.out" \
        2> "$TEST_DIR/fetch-first.err"
    grep -F 'Prefetched origin/weft (created)' "$TEST_DIR/fetch-first.out" >/dev/null
    cmp .patchwork/active-thread "$TEST_DIR/fetcher-active-before"
    cmp .patchwork/threads/weft "$TEST_DIR/fetcher-weft-before"
    cmp local-untracked.txt "$TEST_DIR/local-untracked.expected"
    "$PATCHWORK_BIN" thread list --json > "$TEST_DIR/fetcher-threads-after.json"
    "$PATCHWORK_BIN" status --json > "$TEST_DIR/fetcher-status-after.json"
    find .patchwork/worklooms -type f -exec shasum -a 256 {} \; | sort \
        > "$TEST_DIR/fetcher-worklooms-after"
    cmp "$TEST_DIR/fetcher-threads-before.json" "$TEST_DIR/fetcher-threads-after.json"
    cmp "$TEST_DIR/fetcher-status-before.json" "$TEST_DIR/fetcher-status-after.json"
    cmp "$TEST_DIR/fetcher-worklooms-before" "$TEST_DIR/fetcher-worklooms-after"
    python3 - "$TEST_DIR/fetcher/.patchwork/exchange-tips.json" \
        "$INITIAL_REMOTE_TIP" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as handle:
    refs = json.load(handle)
if refs["peers"]["origin"]["weft"] != sys.argv[2]:
    raise SystemExit("prefetch did not save the expected exchange tip")
PY

    cp .patchwork/exchange-tips.json "$TEST_DIR/fetcher-tips-before-noop.json"
    "$PATCHWORK_BIN" thread exchange prefetch origin > "$TEST_DIR/fetch-noop.out" \
        2> "$TEST_DIR/fetch-noop.err"
    grep -F 'Up to date: origin/weft' "$TEST_DIR/fetch-noop.out" >/dev/null
    cmp .patchwork/exchange-tips.json \
        "$TEST_DIR/fetcher-tips-before-noop.json"
)

(
    cd "$TEST_DIR/source"
    "$PATCHWORK_BIN" thread exchange peer add origin --to patchwork-real-sshd \
        --repository remote >/dev/null
    "$PATCHWORK_BIN" thread exchange peer list > "$TEST_DIR/remote-list.out"
    grep -E '^origin[[:space:]]+patchwork-real-sshd[[:space:]]+remote$' \
        "$TEST_DIR/remote-list.out" >/dev/null
    "$PATCHWORK_BIN" thread exchange peer show origin > "$TEST_DIR/remote-show.out"
    grep -F 'endpoint: patchwork-real-sshd' "$TEST_DIR/remote-show.out" >/dev/null
    grep -F 'repository: remote' "$TEST_DIR/remote-show.out" >/dev/null
    "$PATCHWORK_BIN" thread exchange publish weft --peer origin --set-destination \
        > "$TEST_DIR/push-set-upstream.out" 2> "$TEST_DIR/push-set-upstream.err"
    "$PATCHWORK_BIN" thread exchange prefetch origin > "$TEST_DIR/source-fetch.out" \
        2> "$TEST_DIR/source-fetch.err"

    "$PATCHWORK_BIN" thread create topic >/dev/null
    "$PATCHWORK_BIN" thread activate topic >/dev/null
    printf 'new remote thread\n' > topic.txt
    "$PATCHWORK_BIN" include topic.txt >/dev/null
    "$PATCHWORK_BIN" record -m 'push new remote thread' >/dev/null
    "$PATCHWORK_BIN" thread exchange publish topic --peer origin \
        --as topic-upstream --set-destination \
        > "$TEST_DIR/push-new-thread.out" 2> "$TEST_DIR/push-new-thread.err"
    cmp .patchwork/threads/topic \
        "$TEST_DIR/allowed/remote/.patchwork/threads/topic-upstream"
    printf 'upstream push\n' >> topic.txt
    "$PATCHWORK_BIN" include topic.txt >/dev/null
    "$PATCHWORK_BIN" record -m 'push through saved upstream' >/dev/null
    "$PATCHWORK_BIN" thread exchange publish > "$TEST_DIR/push-upstream.out" \
        2> "$TEST_DIR/push-upstream.err"
    cmp .patchwork/threads/topic \
        "$TEST_DIR/allowed/remote/.patchwork/threads/topic-upstream"
    "$PATCHWORK_BIN" thread activate weft >/dev/null
    "$PATCHWORK_BIN" loom sync >/dev/null

    printf 'named-remote integration commit\n' >> payload.txt
    "$PATCHWORK_BIN" include payload.txt >/dev/null
    "$PATCHWORK_BIN" record -m 'named remote integration commit' >/dev/null
    "$PATCHWORK_GIT_BIN" status -sb > "$TEST_DIR/status-ahead.out"
    grep -F '[ahead 1]' "$TEST_DIR/status-ahead.out" >/dev/null
    "$PATCHWORK_GIT_BIN" push > "$TEST_DIR/git-push.out" \
        2> "$TEST_DIR/git-push.err"
    "$PATCHWORK_GIT_BIN" fetch origin > "$TEST_DIR/git-fetch.out" \
        2> "$TEST_DIR/git-fetch.err"
    "$PATCHWORK_GIT_BIN" status -sb > "$TEST_DIR/status-synced.out"
    if grep -E '\[(ahead|behind) ' "$TEST_DIR/status-synced.out" >/dev/null; then
        echo 'upstream status remained ahead or behind after fetch' >&2
        exit 1
    fi
    "$PATCHWORK_GIT_BIN" branch -r > "$TEST_DIR/remote-branches.out"
    grep -E '^origin/weft( |$)' "$TEST_DIR/remote-branches.out" >/dev/null
    grep -E '^origin/topic-upstream( |$)' "$TEST_DIR/remote-branches.out" >/dev/null
)

(
    cd "$TEST_DIR/allowed/remote"
    "$PATCHWORK_BIN" loom sync >/dev/null
    printf 'remote-only advance\n' > remote-only.txt
    "$PATCHWORK_BIN" include remote-only.txt >/dev/null
    "$PATCHWORK_BIN" record -m 'advance remote for behind status' >/dev/null
)
(
    cd "$TEST_DIR/source"
    "$PATCHWORK_GIT_BIN" fetch origin > "$TEST_DIR/git-fetch-behind.out" \
        2> "$TEST_DIR/git-fetch-behind.err"
    "$PATCHWORK_GIT_BIN" status -sb > "$TEST_DIR/status-behind.out"
    grep -F '[behind 1]' "$TEST_DIR/status-behind.out" >/dev/null
)

ADVANCED_REMOTE_TIP=$(cat "$TEST_DIR/allowed/remote/.patchwork/threads/weft")
(
    cd "$TEST_DIR/fetcher"
    "$PATCHWORK_BIN" thread exchange prefetch origin > "$TEST_DIR/fetch-advance.out" \
        2> "$TEST_DIR/fetch-advance.err"
    grep -F 'Prefetched origin/weft (advanced)' "$TEST_DIR/fetch-advance.out" >/dev/null
    cmp .patchwork/active-thread "$TEST_DIR/fetcher-active-before"
    cmp .patchwork/threads/weft "$TEST_DIR/fetcher-weft-before"
    cmp local-untracked.txt "$TEST_DIR/local-untracked.expected"
    python3 - "$TEST_DIR/fetcher/.patchwork/exchange-tips.json" \
        "$ADVANCED_REMOTE_TIP" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as handle:
    refs = json.load(handle)
if refs["peers"]["origin"]["weft"] != sys.argv[2]:
    raise SystemExit("prefetch did not advance the exchange tip")
PY
)

printf '%s' "$INITIAL_REMOTE_TIP" \
    > "$TEST_DIR/allowed/remote/.patchwork/threads/weft"
(
    cd "$TEST_DIR/fetcher"
    "$PATCHWORK_BIN" thread exchange prefetch origin > "$TEST_DIR/fetch-rewind.out" \
        2> "$TEST_DIR/fetch-rewind.err"
    grep -F 'Prefetched origin/weft (rewound)' "$TEST_DIR/fetch-rewind.out" >/dev/null
    cp .patchwork/exchange-tips.json "$TEST_DIR/fetcher-tips-before-delete.json"
)

rm "$TEST_DIR/allowed/remote/.patchwork/threads/weft"
(
    cd "$TEST_DIR/fetcher"
    "$PATCHWORK_BIN" thread exchange prefetch origin > "$TEST_DIR/fetch-delete.out" \
        2> "$TEST_DIR/fetch-delete.err"
    grep -F 'Up to date: origin/topic' "$TEST_DIR/fetch-delete.out" >/dev/null
    cmp .patchwork/exchange-tips.json \
        "$TEST_DIR/fetcher-tips-before-delete.json"
    "$PATCHWORK_BIN" thread exchange peer remove origin >/dev/null
    cmp .patchwork/exchange-tips.json \
        "$TEST_DIR/fetcher-tips-before-delete.json"
)

(
    cd "$TEST_DIR/source"
    "$PATCHWORK_BIN" thread create bulk >/dev/null
    "$PATCHWORK_BIN" thread activate bulk >/dev/null
    python3 - "$TEST_DIR/source/bulk.bin" <<'PY'
import os
import sys

with open(sys.argv[1], "wb") as handle:
    handle.write(os.urandom(16 * 1024 * 1024))
PY
    "$PATCHWORK_BIN" include bulk.bin >/dev/null
    "$PATCHWORK_BIN" record -m 'publish bulk transfer fixture' >/dev/null
    "$PATCHWORK_BIN" thread exchange publish bulk --peer origin --as bulk \
        > "$TEST_DIR/publish-bulk.out" 2> "$TEST_DIR/publish-bulk.err"
)

(
    cd "$TEST_DIR/fetcher"
    "$PATCHWORK_BIN" thread exchange peer add origin --to patchwork-real-sshd \
        --repository remote >/dev/null
    if PATCHWORK_TEST_DROP_DATA_CHUNK=2 \
        PATCHWORK_TEST_DROP_COUNTER_FILE="$TEST_DIR/dropped-chunk-count" \
        PATCHWORK_TEST_DROP_BYTES=1048576 \
        "$PATCHWORK_BIN" thread exchange prefetch origin bulk \
        > "$TEST_DIR/prefetch-interrupted.out" \
        2> "$TEST_DIR/prefetch-interrupted.err"; then
        echo 'interrupted network prefetch unexpectedly succeeded' >&2
        exit 1
    fi
    python3 - "$TEST_DIR/dropped-chunk-count" <<'PY'
import json
import sys
from pathlib import Path

with open(sys.argv[1], encoding="ascii") as handle:
    if int(handle.read()) != 2:
        raise SystemExit("network fault did not interrupt the second data chunk")
states = [
    json.loads(path.read_text(encoding="utf-8"))
    for path in Path(".patchwork/network-exchange").rglob("state.json")
]
if not any(
    state.get("next_offset", 0) >= 4 * 1024 * 1024
    and state.get("next_offset", 0) < state.get("pack_length", 0)
    for state in states
):
    raise SystemExit("interrupted prefetch did not retain a completed chunk offset")
PY
    "$PATCHWORK_BIN" thread exchange prefetch origin bulk \
        > "$TEST_DIR/prefetch-resumed.out" 2> "$TEST_DIR/prefetch-resumed.err"
    grep -F 'Prefetched origin/bulk (created)' \
        "$TEST_DIR/prefetch-resumed.out" >/dev/null
    "$PATCHWORK_BIN" verify >/dev/null
    "$PATCHWORK_BIN" thread exchange peer remove origin >/dev/null
)

(
    cd "$TEST_DIR/source"
    "$PATCHWORK_BIN" thread activate weft >/dev/null
    "$PATCHWORK_BIN" thread create race-a >/dev/null
    cp .patchwork/threads/race-a "$TEST_DIR/race-base-tip"
    "$PATCHWORK_BIN" thread activate race-a >/dev/null
    printf 'writer A\n' > race-a.txt
    "$PATCHWORK_BIN" include race-a.txt >/dev/null
    "$PATCHWORK_BIN" record -m 'concurrent writer A' >/dev/null

    "$PATCHWORK_BIN" thread activate weft >/dev/null
    "$PATCHWORK_BIN" thread create race-b >/dev/null
    cmp .patchwork/threads/race-b "$TEST_DIR/race-base-tip"
    "$PATCHWORK_BIN" thread activate race-b >/dev/null
    printf 'writer B\n' > race-b.txt
    "$PATCHWORK_BIN" include race-b.txt >/dev/null
    "$PATCHWORK_BIN" record -m 'concurrent writer B' >/dev/null
)

(
    cd "$TEST_DIR/source"
    "$PATCHWORK_BIN" thread exchange publish race-a --peer origin --as race \
        --json > "$TEST_DIR/race-a-publish.json" \
        2> "$TEST_DIR/race-a-publish.err" &
    publisher_a=$!
    "$PATCHWORK_BIN" thread exchange publish race-b --peer origin --as race \
        --json > "$TEST_DIR/race-b-publish.json" \
        2> "$TEST_DIR/race-b-publish.err" &
    publisher_b=$!
    if wait "$publisher_a"; then
        status_a=0
    else
        status_a=$?
    fi
    if wait "$publisher_b"; then
        status_b=0
    else
        status_b=$?
    fi
    if [ "$status_a" -eq "$status_b" ]; then
        echo "concurrent writers had unexpected statuses: $status_a and $status_b" >&2
        exit 1
    fi
    python3 - "$status_a" "$status_b" \
        "$TEST_DIR/race-a-publish.json" "$TEST_DIR/race-b-publish.json" \
        "$TEST_DIR/allowed/remote/.patchwork/threads/race" <<'PY'
import json
import sys

status_a, status_b = int(sys.argv[1]), int(sys.argv[2])
winner_path = sys.argv[3] if status_a == 0 else sys.argv[4]
with open(winner_path, encoding="utf-8") as handle:
    winner = json.load(handle)
with open(sys.argv[5], encoding="ascii") as handle:
    remote_tip = handle.read()
if winner["thread_tip"] != remote_tip:
    raise SystemExit("the remote pointer does not match the sole successful writer")
PY
)
(
    cd "$TEST_DIR/allowed/remote"
    "$PATCHWORK_BIN" verify >/dev/null
)

printf 'real-sshd exchange passed: authenticated publish/list/receive, remote config, new and upstream pushes, fetch invariants/no-op/advance/rewind/deletion, interrupted mid-chunk prefetch and resume, concurrent-writer compare-and-swap, ahead/behind status, Git shim refs, denied-key read/write, and repository-root confinement\n'
