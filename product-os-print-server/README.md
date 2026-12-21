# Product OS Print Server

[![Crates.io](https://img.shields.io/crates/v/product-os-print-server)](https://crates.io/crates/product-os-print-server)
[![Documentation](https://docs.rs/product-os-print-server/badge.svg)](https://docs.rs/product-os-print-server)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-print-server)

IPP 1.1 print server with optional mDNS discovery.

## Feature flags

| Feature | Default | Description |
|---------|---------|-------------|
| `std` | Yes | Standard library support. Enables `serde/std` and `serde_json/std`. |
| `compression` | Yes | IPP data compression/decompression via `flate2` (deflate and gzip). |
| `discovery` | Yes | Printer advertisement via the pure-Rust `mdns-sd` crate. |
| `logging` | Yes | Structured logging via the `tracing` crate. |
| `minimal` | No | Minimal build with no optional dependencies. |
| `serde-support` | No | Deprecated. No effect. Serde is always included. |
| `job-naming` | No | Deprecated. No effect. |

The `default` feature set is `["std", "compression", "discovery", "logging"]`.

## Installation

```toml
[dependencies]
product-os-print-server = "0.0.13"
```

## Documentation

Full API documentation is available at [docs.rs/product-os-print-server](https://docs.rs/product-os-print-server).

## Overview

The server implements IPP 1.1 and supports printer discovery through mDNS.

## Installation

```toml
[dependencies]
product-os-print-server = "0.0.13"
```

## Features

- Run an IPP or IPPS server and advertise printers through mDNS.
- Handle print, cancel and inquiry requests.
- Implement the processor trait to handle print jobs.

## Usage

```rust
use std::str::FromStr;
use std::sync::Arc;
use parking_lot::Mutex;

pub fn main() {
    let config = product_os_configuration::Configuration::from_file("./config.json");
    let mut server = product_os_server::ProductOSServer::new_with_config_sync(config.clone());

    let printer = Arc::new(Mutex::new(product_os_print_server::ProductOSIPPServer::new(String::from("test-ipp-printer-jd"), String::from("ipp://127.0.0.1:8443/"), 8443, false, Arc::new(print_processor::PrintProcessor::new()))));
    server.add_feature_service_mut_sync(printer.clone(), None);

    match server.start_sync() {
        Err(e) => println!("Error occurred: {}", e),
        Ok(r) => println!("Server Started: {:?}", r)
    };
}
```

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
## Operational diagnostics

Printer events distinguish request receipt, rejection, failure and job
lifecycle transitions. Events exclude request content and raw processor
messages.

Job acceptance means work was queued. Completion means the configured
processor returned success. Physical output depends on the processor's
contract. A cancellation request and the processor's cancellation result are
separate events.

Use `ipp_object_from_request_with_log_trace` to observe request decoding.
Events distinguish body reads, IPP framing, compression attributes and
decompression failures. Custom policies should cover `events::ALL`.
