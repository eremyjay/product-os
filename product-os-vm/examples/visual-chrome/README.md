# Visual Chrome fixture

This is an opt-in observability fixture, not part of `product-os-vm`'s generic
runtime. Chromium joins the `relay-workload` container's network namespace,
so its TCP, UDP, DNS, and QUIC packets cannot bypass the workload TUN route.

With the standard Product OS VM environment variables set, run:

```bash
cargo run --release --manifest-path product-os-vm/Cargo.toml --features visual-chrome -- visual-up
```

Start an authenticated SOCKS5 service on the host first. Give this fixture only
its SOCKS URL in `PRODUCT_OS_VM_SOCKS5_PROXY`; the VM does not receive the
provider's enrollment or OAuth data.

Open `chrome://inspect/#devices` in a local Chrome instance, configure
`localhost:9224` as a network target, then inspect the fixture's Chromium
process. Its DevTools protocol is loopback-only. Visit the HTTP/3 test page
from the inspected browser; the gateway's source identity is
`com.productos.vm.visual_chrome`.

Check this fixture's own Compose project (rather than the generic workload
project) with:

```bash
cargo run --release --manifest-path product-os-vm/Cargo.toml --features visual-chrome -- visual-status
```

Stop it with:

```bash
cargo run --release --manifest-path product-os-vm/Cargo.toml --features visual-chrome -- visual-down
```

The launcher starts the generic workload through Compose and then attaches the
visual-only Chromium sidecar using the OCI `container:<id>` network namespace.
This is equivalent to Docker Compose's `network_mode: service:` but also works
with Colima's containerd/nerdctl Compose implementation. The workload owns the
loopback `:9224` DevTools port mapping, so Chromium remains visible only through
that same isolated namespace. Pin the browser image digest before using this
fixture in CI.

## Mobile console bridge

For a registered OCI workload, the fixture can also be the concrete display and
input producer behind the mobile VM console. After `visual-up`, create an
owner-only socket directory, register the same opaque VM ID, and start the
bridge on the host:

```bash
mkdir -m 700 /path/to/product-os-vm-console
cargo run --release --manifest-path product-os-vm/Cargo.toml -- vm-register visual-chrome oci
PRODUCT_OS_VM_CONSOLE_SOCKET_DIR=/path/to/product-os-vm-console \
PRODUCT_OS_VM_VISUAL_CONSOLE_VM_ID=visual-chrome \
cargo run --release --manifest-path product-os-vm/Cargo.toml --features visual-chrome -- visual-console-serve
```

The bridge creates only `visual-chrome.sock` with owner-only permissions. It
only connects to `127.0.0.1:${PRODUCT_OS_VM_VISUAL_DEVTOOLS_PORT:-9224}`, rejects
every other DevTools host, port, or target, translates a bounded HID subset to
Chrome DevTools input, and emits bounded JPEG frames. The mobile relay gateway
must be configured with the same socket directory; neither the iOS client nor
the WebView receives this directory, the DevTools endpoint, or raw console
bytes.
