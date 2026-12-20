# Agents daemon mission appliance

This appliance runs the Product OS Agents daemon as one unprivileged container
inside the Product OS VM. It does not use a relay, SOCKS proxy, shared network
namespace, relay credential, Docker socket, `NET_ADMIN`, or host filesystem
mount. It uses Docker's ordinary VM network; each Mission's durable policy
controls which agent actions and network destinations are permitted.

The included `agents-daemon` operator CLI is the recommended way to run the
appliance. It creates and protects the local operator token, supplies the
compose configuration, reports the URLs and ports, and provides health and
diagnostic checks. The token is mounted read-only at runtime and is not copied
into an image or Mission state.

From this directory:

```bash
./agents-daemon build
./agents-daemon start --dev
./agents-daemon status
```

The appliance is available only from the host loopback interface:

- UX: <http://127.0.0.1:8741> (Agents: `/agents`, Missions: `/missions`)
- API: <http://127.0.0.1:8740> (bearer token required)

For everyday operation:

```bash
./agents-daemon urls
./agents-daemon logs agents-daemon --follow
./agents-daemon pause
./agents-daemon resume
./agents-daemon stop
./agents-daemon doctor
```

`start --dev` serves the UX through Vite hot reload on the same `:8741` URL.
Omit `--dev` for the built-in production UX. Dedicated Mission VM control is
enabled by default; pass `--no-mission-vm-control` only when it is intentionally
unavailable. Run `./agents-daemon help` for all commands, including token
status/rotation, configuration inspection/editing/validation, and raw Compose
access. Configuration changes take effect after `./agents-daemon restart`.

If manual Compose use is needed, set a pinned daemon image and provide a local
file containing the API bearer token. Then start the appliance:

For a local appliance image, provide the agents daemon build context:

```bash
docker build -f "$PRODUCT_OS_AGENTS_BUILD_CONTEXT/product-os-agents-daemon/Dockerfile" -t product-os-agents-daemon:local "$PRODUCT_OS_AGENTS_BUILD_CONTEXT"
```

```bash
cd product-os-vm
PRODUCT_OS_AGENTS_DAEMON_IMAGE=product-os-agents-daemon:local \
  PRODUCT_OS_AGENTS_DAEMON_TOKEN_FILE="$HOME/.local/state/product-os/agents-daemon/operator-token" \
  docker compose -f examples/agents-daemon/compose.yaml up -d
```

Mission records, event timelines, and sessions persist in `mission-state`.
Each Mission must use a dedicated directory below `/workspaces`; do not mount a
host-wide worktree. Management ingress is loopback-only and the daemon API
requires its configured bearer authentication.

## Operating and recovery checks

Before upgrading, stop the appliance, back up the `mission-state` volume, and
restore it only to the same or a forward-compatible daemon version. Rotate API
tokens through the daemon's auth configuration, never through Mission metadata.
After every image or credential rotation, verify all of the following:

- a new Mission can be created but does not run until an operator starts it;
- a sleeping Mission survives a container restart and retains its next wake;
- stopping a Mission with an active cycle records a cancellation receipt;
- a denied Mission network destination is rejected before the tool executes,
  while an approved destination remains available through normal VM networking;
  and
- the UI and API remain available only through the intended management ingress.

The appliance intentionally does not grant daemon workloads Docker access,
network-administration privileges, host filesystem access, or relay credentials.

## Optional dedicated Mission VMs

Dedicated Mission VMs use the separate Product OS VM lifecycle controller. The
controller runs on the VM host and owns Docker/containerd; the appliance sees
only its one typed Unix socket. It does not receive Docker's socket or a shell
command channel.

Build the controller and Product OS VM CLI on the host, prepare an approved
template file, and start the controller from an owner-only socket directory.
For a containerized appliance, the controller must run with a group shared by
the appliance's `productos` user (GID `10001`), and that group must own the
socket directory:

```bash
# Install or build the mission-control and VM CLI binaries first.
install -d -m 770 -g 10001 /var/run/product-os-mission-control
export PRODUCT_OS_VM_MISSION_CONTROL_SOCKET=/var/run/product-os-mission-control/control.sock
export PRODUCT_OS_VM_MISSION_CONTROL_GID=10001
export PRODUCT_OS_VM_CLI="$(command -v product-os-vm)"
export PRODUCT_OS_VM_MISSION_TEMPLATES="$PWD/templates.json"
product-os-vm-mission-control serve
```

`templates.json` is host-owned and maps approved template IDs to pinned worker
images and fixed commands. See
[`../../mission-workloads/templates.json`](../mission-workloads/templates.json)
for the minimal lifecycle test fixture; production templates must use an
approved agent-worker image.

Start the appliance with the optional overlay:

```bash
PRODUCT_OS_VM_MISSION_CONTROL_SOCKET=/var/run/product-os-mission-control/control.sock \
docker compose -f examples/agents-daemon/compose.yaml \
  -f examples/agents-daemon/compose.mission-vm-control.yaml up -d
```

The Missions page requires an approved template for a dedicated environment.
Operators can provision, freeze, resume, save-image-and-remove, or remove that
environment manually. On Mission stop or completion, the selected terminal
policy automatically destroys, freezes, saves, or retains it.

## Direct remote model or API endpoints

Missions can call a model/API on the hosting machine or a different VM directly.
Copy `remote.agent-config.yaml` into the dedicated Mission workspace as
`product-os-agents.yaml`, then adjust `root_url` and the model name. Use
`http://host.docker.internal:PORT` for a service on the VM's host, or a private
IP/DNS name such as `http://10.0.10.24:8000` for a different VM. For remote
HTTPS providers, use their `https://` endpoint and keep credentials in the
provider's normal secret/config mechanism, never Mission metadata.

The compose file maps `host.docker.internal` directly to Docker's host gateway
on Linux and is also compatible with Docker Desktop. Add the exact hostname or
IP to the Mission's network destinations before granting connected authority.

### Remote CLI backends

The appliance includes direct SSH adapters for Codex, Claude, and Cursor:
`/usr/local/bin/product-os-remote-codex`, `-claude`, and `-cursor`. Point a
workspace profile's `cli_binary` at the matching adapter and configure its
target as `user@host-or-ip` with `PRODUCT_OS_REMOTE_CODEX_SSH_TARGET`,
`PRODUCT_OS_REMOTE_CLAUDE_SSH_TARGET`, or
`PRODUCT_OS_REMOTE_CURSOR_SSH_TARGET`. The remote machine runs the actual CLI
and retains its provider login. Mount a least-privilege SSH key or agent for
the daemon user; adapters use non-interactive SSH and fail rather than asking
for a password. This is a direct SSH connection, not a relay.

Enable the credential mount only for remote CLI profiles:

```bash
PRODUCT_OS_AGENTS_SSH_DIR=/absolute/path/to/remote-cli-ssh \
PRODUCT_OS_REMOTE_CODEX_SSH_TARGET=agent@host.docker.internal \
docker compose -f compose.yaml -f compose.remote-cli.yaml up -d
```
