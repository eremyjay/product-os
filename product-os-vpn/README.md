# Product OS : Vpn

[![Crates.io](https://img.shields.io/crates/v/product-os-vpn)](https://crates.io/crates/product-os-vpn)
[![Documentation](https://docs.rs/product-os-vpn/badge.svg)](https://docs.rs/product-os-vpn)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-vpn)

VPN connection and configuration management for tunneling application traffic.

## Installation

```toml
[dependencies]
product-os-vpn = "0.0.13"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-vpn](https://docs.rs/product-os-vpn).




## Features

- VPN Automation: Automatic connection management for VPN services
- Multi-Provider: Framework supporting multiple VPN providers (currently NordVPN)
- Protocol Support: OpenVPN protocol with plans for WireGuard
- Fully Async: Modern async Rust with tokio runtime
- Thread-Safe: Safe concurrent access with Arc/Mutex
- Config Management: Automatic download and extraction of VPN configurations
- Flexible Binding: Control which interface the VPN binds to
- Status Monitoring: Real-time connection status tracking

## Feature Flags

This crate does not define any Cargo feature flags.

## Installation

Add Product OS : VPN to your `Cargo.toml`:

```toml
[dependencies]
product-os-vpn = "0.0.13"
tokio = { version = "1", features = ["full"] }
```

Or use cargo:

```bash
cargo add product-os-vpn
```

## Quick Start

```rust
use product_os_vpn::{ProductOSVPN, VPNConfig, Status};
use product_os_vpn::{VPNProvider, NetworkProtocol, VPNProtocol};

#[tokio::main]
async fn main() {
    // Configure VPN
    #[allow(deprecated)]
    let config = VPNConfig {
        base_relative: false,
        config_path: "/path/to/vpn/configs".to_string(),
        credentials_path: "/path/to/credentials".to_string(),
        protocol: VPNProtocol::OpenVPN,
        provider: VPNProvider::NordVPN,
        bind_host: Some("127.0.0.1".to_string()),
        identifier: "your_username".to_string(),
        key: "your_password".to_string(),
        config_server_archive: Some(
            "https://downloads.nordcdn.com/configs/archives/servers/ovpn.zip".to_string()
        ),
        config_server_page: None,
        network_protocol: NetworkProtocol::TCP,
    };

    // Initialize VPN
    let mut vpn = ProductOSVPN::new(config);

    // Download and extract configurations (first time setup)
    match vpn.update_configuration(true, true).await {
        Ok(_) => println!("Configuration updated successfully"),
        Err(e) => eprintln!("Failed to update config: {:?}", e),
    }

    // Connect to VPN (async)
    let status = vpn.connect().await;
    match status {
        Status::CONNECTED => {
            println!("Connected to VPN!");
            println!("VPN Address: {}", vpn.get_address().await);
        }
        Status::FAILED => eprintln!("Connection failed"),
        Status::ERROR(e) => eprintln!("Error: {:?}", e),
        _ => println!("Status: {:?}", status),
    }

    // Do your work here...

    // Disconnect when done
    vpn.disconnect().await;
}
```

## Supported Providers

### NordVPN
- Protocol: OpenVPN (TCP/UDP)
- Features: Automatic server selection, configuration management
- Requirements: Active NordVPN subscription

## Configuration

Create a credentials file with your VPN username and password:

```
username
password
```

Ensure proper file permissions:

```bash
chmod 600 /path/to/credentials
```

## Network Protocols

- **TCP**: More reliable, better for unstable connections
- **UDP**: Faster, better for stable connections
- **ANY**: Randomly selects TCP or UDP at construction time

## Security Considerations

**Important Security Notes:**

- Never hardcode credentials in your source code
- Use environment variables or secure vaults for sensitive data
- Ensure config directories have appropriate permissions
- The VPN process runs with elevated privileges for network access
- Credentials are stored in memory - use secure memory practices in production

## Error Handling

The library uses a `Status` enum for operation results:

```rust
pub enum Status {
    CONNECTING,   // Connection in progress
    CONNECTED,    // Successfully connected
    FAILED,       // Connection failed
    ERROR(ProductOSError), // Error with details
    DISCONNECTED, // Not connected
}
```

## Testing

Run the test suite:

```bash
cargo test --release
```

Run with logging:

```bash
RUST_LOG=debug cargo test --release
```

## API Documentation

For detailed API documentation, visit [docs.rs/product-os-vpn](https://docs.rs/product-os-vpn).

## Requirements

- Rust 1.85 or higher
- OpenVPN installed on the system
- Active VPN subscription for your chosen provider

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```

## Expressive diagnostics

VPN events require stage, reason, outcome, and reviewed explanation. File discovery
and waiting events also require their counts; measured duration is included when
available. Directory creation preserves the operating-system error category. The
shared tracing adapter covers the complete manifest, mapping configuration progress
and waiting to Debug, lifecycle/discovery to Info, protocol fallback to Warn, and
failures to Error. A failed file-update stage now uses the failure event code.
Custom consumers must migrate to the expanded fields and disconnect/interruption
codes; events exclude paths, credentials, addresses, and arbitrary child output.

Startup now uses a real elapsed deadline rather than counting stdout lines as
seconds. EOF, invalid output, spawn/I/O failure, missing stdout, and deadline expiry
have distinct reasons. Wait events contain measured elapsed time. A polled startup
observation dropped without a result emits an unconfirmed interruption; it does
not claim child reaping or network cleanup. The initialization marker establishes
only what the client reported, not independently verified routing or DNS.

Failed startup terminates and reaps its owned child and reports cleanup separately.
Children also request termination on drop. Stderr is drained without retaining its
contents so a full stderr pipe cannot block initialization. Disconnect distinguishes
confirmed owned-child termination, no owned child, and unconfirmed kill/wait failure.
No-owned-child does not imply that external VPN processes or routes are absent.

Eight focused release tests cover manifest/required-field validation, typed directory
failure privacy, verbose and silent startup output, fragmented markers across wait
ticks, EOF/invalid UTF-8, interrupted observation, no-child disconnect, and terminating
and reaping a disposable local shell/sleep child. No actual VPN was launched.

Still open: atomic file replacement and extraction progress, bounded
stdout lines, provider-specific stderr/authentication classifications, concurrent lifecycle semantics, post-connect health, source/stack metadata,
dispatch counters, and deployed-host/real-VPN verification. Existing returned error
strings are not yet a comprehensive typed public error model.

Configuration refresh now forwards its hook to the request client and records
separate request/body, archive create/write/open/decode/extract, enumeration,
metadata, and configuration read/create/write stages. A missing source is rejected
before network access; an unsuccessful HTTP response is rejected before writing its
body as an archive. Filesystem errors retain their I/O category; archive errors have
reviewed invalid/unsupported/missing-entry/password categories. Error text, paths,
URLs, and provider content are excluded from events.

Every refresh summary requires elapsed time and discovered/updated/unchanged counts.
Updates count only writes that returned success; unchanged files are no longer
rewritten. Directory enumeration preserves the prior depth-five, hidden-entry, and
follow-symlink behavior while avoiding the utility's raw-path logs and metadata
unwrap. An explicitly configured hidden root is allowed, and non-UTF-8 path names
can be handled as paths rather than silently skipped. File processing is sorted for
predictable partial-progress reporting.

A failed recreate/write now returns failure rather than allowing overall success.
Earlier extraction and writes can persist, and a failed write can leave a truncated
or partial target. There is no transaction, atomic replacement, durable-write, or
archive-entry completion guarantee. Dropping an active refresh emits an unconfirmed
summary. The seeded guard test establishes event semantics, not cancellation of
synchronous filesystem work or a live download.

Thirteen release diagnostic tests pass, including real local archive extraction,
normalization and unchanged second pass, partial success before invalid UTF-8,
missing/corrupt archives, missing source, empty/missing directories, privacy, required
fields, and the shared consumer manifest. No provider request or VPN connection was
started. Live HTTP faults, extraction partial-entry totals, atomic writes, concurrent lifecycle behavior and deployed delivery remain open.


The provider retains its configuration base directory separately from the protocol's
selected file. Refresh and reconnect selection therefore do not accidentally append
protocol directories beneath a previously selected file. Selection enumerates
non-hidden `.ovpn` files (case-insensitive extension) within the existing depth limit,
reports candidate count, and rejects empty lists, traversal failures, unsupported
path encoding, and poisoned random state before launching a client. Unrelated files
are no longer candidates; selection alone does not validate their contents.

Repeated connect first checks the owned child. A running child retains the previous
local status and is not replaced by a duplicate launch. Confirmed exited children
are reaped/cleared before a new attempt; liveness-check errors retain the child and
stop the new attempt. The new `product_os.vpn.process.state` event includes available
nonnegative exit codes and Unix termination signals. It reports process state, not
a fresh tunnel, DNS, or route-health check. Shared consumers retain both optional
exit fields; custom consumers must adopt the new descriptor.

Seventeen release diagnostic tests pass, including actual base-directory refresh
after selection, candidate filtering, no-candidate/poisoned-state rejection before
launch, retaining a disposable local child across repeated connect, clearing an
exited child, and preserving its exit code. No OpenVPN client or provider request
was started. Concurrent lifecycle behavior and real tunnel-health verification
remain open.
