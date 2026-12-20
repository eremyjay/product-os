# Product OS : Net

[![Crates.io](https://img.shields.io/crates/v/product-os-net)](https://crates.io/crates/product-os-net)
[![Documentation](https://docs.rs/product-os-net/badge.svg)](https://docs.rs/product-os-net)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-net)

Networking address types re-exported from `std::net` or `no-std-net`.

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `std` | yes | Re-exports standard-library networking types; disable it to use `no-std-net`. |

**`default` features:** `std`


## Installation

```toml
[dependencies]
product-os-net = "0.0.4"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-net](https://docs.rs/product-os-net).


## Overview

The crate re-exports address types from `std::net` when `std` is enabled and from [`no-std-net`](https://crates.io/crates/no-std-net) otherwise.



## Purpose

Use `product-os-net` for address types shared by standard and embedded builds. Socket operations require `std`.

## Installation

Use the Rust crate package manager [cargo](https://www.rust-lang.org/tools/install) to install Product OS Net.

### For standard library projects (default)

```bash
cargo add product-os-net
```

or add to your `Cargo.toml`:

```toml
[dependencies]
product-os-net = "0.0.4"
```

### For no_std projects

```bash
cargo add product-os-net --no-default-features
```

or add to your `Cargo.toml`:

```toml
[dependencies]
product-os-net = { version = "0.0.4", default-features = false }
```

## Available Features

- **`std`** (enabled by default): Use standard library's `std::net` module. Provides full networking functionality including socket operations.
- **no default features**: Use `no-std-net` for embedded environments. Provides type definitions and serialization support.

## Available Types

### Always Available (std and no_std)

- **IP Addresses**: `IpAddr`, `Ipv4Addr`, `Ipv6Addr`
- **Socket Addresses**: `SocketAddr`, `SocketAddrV4`, `SocketAddrV6`
- **Error Types**: `AddrParseError` (std only)

### Only with `std` feature

- **TCP**: `TcpListener`, `TcpStream`
- **UDP**: `UdpSocket`
- **Enums**: `Shutdown`
- **Traits**: `ToSocketAddrs`

## Usage Examples

### Basic IP Address Manipulation

```rust
use product_os_net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

// Create an IPv4 address
let ip = Ipv4Addr::new(192, 168, 1, 1);
assert_eq!(ip.octets(), [192, 168, 1, 1]);
assert!(ip.is_private());

// Create an IPv6 address
let ip6 = Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1);
assert!(ip6.is_loopback());

// Create socket addresses
let socket_addr = SocketAddr::from(([127, 0, 0, 1], 8080));
assert_eq!(socket_addr.port(), 8080);
assert!(socket_addr.is_ipv4());
```

### TCP Server (requires std feature)

```rust
use product_os_net::{TcpListener, SocketAddr};
use std::io::{Read, Write};

fn main() -> std::io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:8080")?;
    println!("Server listening on port 8080");

    for stream in listener.incoming() {
        match stream {
            Ok(mut stream) => {
                let peer_addr = stream.peer_addr()?;
                println!("New connection from: {}", peer_addr);
                
                // Echo server example
                let mut buffer = [0; 1024];
                let n = stream.read(&mut buffer)?;
                stream.write_all(&buffer[..n])?;
            }
            Err(e) => eprintln!("Connection failed: {}", e),
        }
    }
    Ok(())
}
```

### UDP Socket (requires std feature)

```rust
use product_os_net::UdpSocket;

fn main() -> std::io::Result<()> {
    let socket = UdpSocket::bind("127.0.0.1:34254")?;
    
    // Send data
    socket.send_to(b"Hello, world!", "127.0.0.1:8080")?;
    
    // Receive data
    let mut buf = [0; 1024];
    let (amt, src) = socket.recv_from(&mut buf)?;
    println!("Received {} bytes from {}", amt, src);
    
    Ok(())
}
```

### no_std Environment Usage

```rust
#![no_std]

extern crate alloc;
use alloc::format;
use product_os_net::{Ipv4Addr, SocketAddr};

// Create and manipulate addresses without std
let ip = Ipv4Addr::new(10, 0, 0, 1);
let formatted = format!("{}", ip);
assert_eq!(formatted, "10.0.0.1");

let addr = SocketAddr::from(([192, 168, 1, 1], 443));
assert_eq!(addr.port(), 443);
```

### Checking Special IP Addresses

```rust
use product_os_net::{Ipv4Addr, Ipv6Addr};

// IPv4 special addresses
assert!(Ipv4Addr::new(127, 0, 0, 1).is_loopback());
assert!(Ipv4Addr::new(10, 0, 0, 1).is_private());
assert!(Ipv4Addr::new(224, 0, 0, 1).is_multicast());
assert!(Ipv4Addr::new(255, 255, 255, 255).is_broadcast());
assert!(Ipv4Addr::new(0, 0, 0, 0).is_unspecified());

// IPv6 special addresses
assert!(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1).is_loopback());
assert!(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 0).is_unspecified());
assert!(Ipv6Addr::new(0xff00, 0, 0, 0, 0, 0, 0, 1).is_multicast());
```

### Parsing from Strings (std only)

```rust
use product_os_net::{IpAddr, SocketAddr};
use std::str::FromStr;

// Parse IP addresses
let ip: IpAddr = "192.168.1.1".parse().unwrap();
assert!(ip.is_ipv4());

let ip6: IpAddr = "::1".parse().unwrap();
assert!(ip6.is_ipv6());

// Parse socket addresses
let addr: SocketAddr = "127.0.0.1:8080".parse().unwrap();
assert_eq!(addr.port(), 8080);
```

## Migration Guide

### From `std::net`

Import address types from `product_os_net`:

```rust
// Before
use std::net::{IpAddr, SocketAddr, TcpListener};

// After
use product_os_net::{IpAddr, SocketAddr, TcpListener};
```

Your code will work identically when the `std` feature is enabled (which is the default).

### From `no-std-net`

Replace your imports and update `Cargo.toml`:

```rust
// Before
use no_std_net::{IpAddr, SocketAddr};

// After
use product_os_net::{IpAddr, SocketAddr};
```

In your `Cargo.toml`:

```toml
[dependencies]
# Before
# no-std-net = "0.6.0"

# After
product-os-net = { version = "0.0.4", default-features = false }
```

## When to Use This Crate

Use `product-os-net` when you:

- Are writing a library that should work in both `std` and `no_std` environments
- Want to use standard networking types in embedded systems
- Need consistent networking type definitions across different environments
- Are building a cross-platform application that might target embedded devices
- Want a zero-cost abstraction over networking types

## Performance

The crate re-exports types without adding runtime wrappers.

## Platform Support

- **std mode**: All platforms supported by Rust's standard library
- **no_std mode**: Any platform with `alloc` support

## Documentation

Full API documentation is available at [docs.rs/product-os-net](https://docs.rs/product-os-net).

## Minimum Supported Rust Version (MSRV)

This crate requires Rust 1.85 or later.

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
