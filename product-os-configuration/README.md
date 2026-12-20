# Product OS : Configuration

[![Crates.io](https://img.shields.io/crates/v/product-os-configuration)](https://crates.io/crates/product-os-configuration)
[![Documentation](https://docs.rs/product-os-configuration/badge.svg)](https://docs.rs/product-os-configuration)
[![Rust 1.69+](https://img.shields.io/badge/rust-1.69%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-configuration)

Configuration traits, validation errors, and JSON file loading for Product OS crates.

## Feature Flags

- `default`: Minimal `no_std` support
- `std`: Standard library support
- `config_file`: Enable loading configuration from JSON files
- `full`: Enable all features


## Installation

```toml
[dependencies]
product-os-configuration = "0.0.48"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-configuration](https://docs.rs/product-os-configuration).




## Features

- **Network Configuration**: Host, port, TLS/SSL, compression settings
- **Security**: CSP (Content Security Policy), CSRF protection
- **Authentication**: OAuth2/OIDC provider configuration
- **Data Stores**: Key-value, queue, and relational store configuration
- **Browser Automation**: Browser and crawler configuration
- **Network Proxy**: Proxy with MITM capabilities
- **VPN Integration**: VPN configuration support
- **No-std Support**: Works in `no_std` environments with alloc

## Installation

Add Product OS : Configuration to your `Cargo.toml`:

```toml
[dependencies]
product-os-configuration = { version = "0.0.48", features = ["config_file"] }
```

For `no_std` environments:

```toml
[dependencies]
product-os-configuration = { version = "0.0.48", default-features = false }
```

## Quick Start

### Creating a Default Configuration

```rust
use product_os_configuration::Configuration;

let config = Configuration::new();
assert_eq!(config.environment, "development");
```

### Loading from File

```rust
use product_os_configuration::Configuration;

// Requires the "config_file" feature
let config = Configuration::from_file("config.json");
```

## Configuration Sections

### Network

```rust
use product_os_configuration::{Configuration, Network};

let config = Configuration::new();
let host = config.get_host();
let socket_addr = config.socket_address(Some(8080), false);
let is_secure = config.is_secure();
```

### Data Stores

```rust
use product_os_configuration::Configuration;

let config = Configuration::new();

// Key-Value Store
let kv_enabled = config.get_store_key_value_enabled();
let kv_host = config.get_store_key_value_host();
let kv_port = config.get_store_key_value_port();

// Queue Store
let queue_enabled = config.get_store_queue_enabled();

// Relational Store
let rel_enabled = config.get_store_relational_enabled();
let db_name = config.get_store_relational_db_identifier();
```

### Authentication

```rust
use product_os_configuration::Configuration;

let config = Configuration::new();

let client_id = config.get_authentication_client_id();
let client_secret = config.get_authentication_client_secret();
let scopes = config.get_authentication_scopes();
let oidc_providers = config.get_authentication_oidc_providers();
```

### Compression

```rust
use product_os_configuration::Configuration;

let config = Configuration::new();

let gzip = config.is_compression_gzip();
let brotli = config.is_compression_brotli();
let deflate = config.is_compression_deflate();
```

## JSON Configuration Example

```json
{
  "environment": "production",
  "rootPath": "/api",
  "network": {
    "protocol": "https",
    "secure": true,
    "host": "localhost",
    "port": 8443,
    "listenAllInterfaces": false,
    "allowInsecure": true,
    "insecurePort": 8080,
    "insecureUseDifferentPort": true,
    "insecureForceSecure": true
  },
  "logging": {
    "level": "INFO"
  },
  "compression": {
    "enable": true,
    "gzip": true,
    "deflate": false,
    "brotli": true
  },
  "store": {
    "keyValue": {
      "enabled": true,
      "kind": "Redis",
      "host": "localhost",
      "port": 6379,
      "secure": false,
      "dbNumber": 0
    }
  }
}
```

## Available Configuration Structures

- `Configuration` - Main configuration container
- `Network` - Network settings
- `Logging` - Log level configuration
- `Certificate` - TLS certificate configuration
- `Compression` - Response compression settings
- `Security` - Security settings (CSP, CSRF)
- `Authentication` - OAuth2/OIDC settings
- `KeyValueStore` - Key-value store configuration
- `QueueStore` - Queue store configuration
- `RelationalStore` - Relational database configuration
- `Browser` - Browser automation settings
- `Crawler` - Web crawler settings
- `NetworkProxy` - Proxy configuration
- `VPN` - VPN configuration

## Testing

```bash
# Run all tests
cargo test --release --all-features

# Run with specific features
cargo test --release --features "config_file"

# Generate documentation
cargo doc --all-features --open
```

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```
