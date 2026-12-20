# Docker Desktop routed-workload fixture

This fixture runs an isolated Linux workload on Docker Desktop for macOS. Its
container namespace is the application-selection boundary: only the workload
and opt-in visual Chromium sidecar use the mobile relay; macOS applications and
unrelated containers retain their normal network paths.

## One-time local preparation

1. Start Docker Desktop and wait for `docker info` to succeed.
2. Start any authenticated SOCKS5 service reachable from Docker Desktop.
3. Resolve `host.docker.internal` to its numeric address, then set the VM
   transport inputs:

```bash
export PRODUCT_OS_VM_SOCKS5_PROXY='socks5://username:password@<numeric-host-gateway>:1081'
export PRODUCT_OS_VM_PROXY_BYPASS='<numeric-host-gateway>/32'
export PRODUCT_OS_VM_GATEWAY_BYPASS='<numeric-host-gateway>/32'
```

Keep the SOCKS credential in an owner-only environment file and never commit
it. Use the numeric host address in the URL—not `host.docker.internal`—so the
isolated workload's virtual DNS cannot route its control connection recursively
through the TUN.

## Run and verify

```bash
cargo run --release --manifest-path product-os-vm/Cargo.toml -- doctor
cargo run --release --manifest-path product-os-vm/Cargo.toml -- build
cargo run --release --manifest-path product-os-vm/Cargo.toml -- up

# Opt-in real Chromium fixture: TCP, DNS and UDP/QUIC share the same TUN route.
cargo run --release --manifest-path product-os-vm/Cargo.toml --features visual-chrome -- visual-up
```

Open `chrome://inspect/#devices`, add `localhost:${PRODUCT_OS_VM_VISUAL_DEVTOOLS_PORT}`,
then inspect Chromium. The setup helper selects a free loopback port from
`9225`–`9235`, leaving the usual `9224` available for a concurrently running
Colima or UTM fixture. Override it with `RELAY_VM_VISUAL_DEVTOOLS_PORT` before
preparing the profile if you need a specific port.
Visit `https://example.com/` for TCP and `https://cloudflare-quic.com/` for
HTTP/3/QUIC. The latter should report HTTP/3, while the SOCKS provider records
a UDP association.

For repeatable support verification, run the automated fixture smoke test. It
opens both pages in the isolated Chromium namespace, verifies Chromium's `h3`
next-hop protocol through DevTools, and requires fresh captured TCP and UDP
flows in the workload logs:

```bash
product-os-vm/scripts/smoke-docker-desktop-visual.sh
```

Clean up the fixture with:

```bash
cargo run --release --manifest-path product-os-vm/Cargo.toml --features visual-chrome -- visual-down
```

If Docker Desktop restarts, re-resolve its numeric host gateway before
recreating the workload.
