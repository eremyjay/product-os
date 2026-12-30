# Product OS VPN

[![Crates.io](https://img.shields.io/crates/v/product-os-vpn)](https://crates.io/crates/product-os-vpn)
[![Documentation](https://docs.rs/product-os-vpn/badge.svg)](https://docs.rs/product-os-vpn)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-vpn)

VPN connection and configuration management for tunneling application traffic.

## Installation

```toml
[dependencies]
product-os-vpn = "0.0.16"
tokio = { version = "1", features = ["full"] }
```

## Documentation

Full API documentation is available at [docs.rs/product-os-vpn](https://docs.rs/product-os-vpn).

## Features

- Manage OpenVPN connections and download and extract provider configurations.
- Use the NordVPN provider and select the local binding interface.
- Monitor connection status through the asynchronous Tokio API.
- Share access through the crate’s synchronized connection types.

## Feature flags

This crate does not define any Cargo feature flags.

## Quick start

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

## Security considerations

Follow these precautions when configuring the VPN.

- Never hardcode credentials in your source code
- Use environment variables or secure vaults for sensitive data
- Ensure config directories have appropriate permissions
- The VPN process runs with elevated privileges for network access
- Credentials are stored in memory - use secure memory practices in production

## Error handling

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

## Requirements

- Rust 1.85 or higher
- OpenVPN installed on the system
- Active VPN subscription for your chosen provider

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Operational diagnostics

VPN events include stage, reason, outcome and explanation. Discovery and waiting
events include counts, and timing is recorded when available. Events exclude
paths, credentials, addresses and child output.

Startup uses an elapsed deadline. Events distinguish a closed output stream,
invalid output, spawn or I/O failure, missing stdout and deadline expiry.
The initialization marker records what the client reported. It does not verify
routing or DNS.

Failed startup terminates and reaps the owned child when possible. Disconnect
reports whether the child exited, no child was owned, or termination remains
unconfirmed. External VPN processes may still exist.

Configuration refresh reports request, archive, directory and file operations
separately. Its counts describe discovered, updated and unchanged files.
Earlier writes may remain after a failure, and a failed write can leave a
partial file.

The provider retains the configuration directory separately from the selected
file. Repeated connections keep a running owned child and stop if its state
cannot be checked.

Each new connection attempt carries a distinct operation ID. Attempt results
include elapsed time from configuration selection through provider return.
Child lifecycle events retain that ID through disconnect. A connected result
does not independently verify network routing or DNS.
