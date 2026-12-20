# Product OS : Print Server

[![Crates.io](https://img.shields.io/crates/v/product-os-print-server)](https://crates.io/crates/product-os-print-server)
[![Documentation](https://docs.rs/product-os-print-server/badge.svg)](https://docs.rs/product-os-print-server)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-print-server)

IPP 1.1 print server with optional mDNS discovery.

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `std` | Yes | Standard library support. Enables `serde/std` and `serde_json/std`. |
| `compression` | Yes | IPP data compression/decompression via `flate2` (deflate and gzip). |
| `discovery` | Yes | Printer advertisement via the pure-Rust `mdns-sd` crate. |
| `logging` | Yes | Structured logging via the `tracing` crate. |
| `minimal` | No | Minimal build with no optional dependencies. |
| `serde-support` | No | **Deprecated** -- no-op. Serde is now always included. |
| `job-naming` | No | **Deprecated** -- no-op. Job naming was never implemented. |

The `default` feature set is `["std", "compression", "discovery", "logging"]`.


## Installation

```toml
[dependencies]
product-os-print-server = "0.0.11"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-print-server](https://docs.rs/product-os-print-server).


## Overview

The server implements IPP 1.1 and supports printer discovery through mDNS.


## Installation

Use the Rust crate package manager [cargo](https://www.rust-lang.org/tools/install) to install Product OS : Print Server.

```bash
cargo add product-os-print-server
```

or add Product OS : Print Server to your cargo.toml ```[packages]``` section.

```rust
product-os-print-server = { version = "0.0.11", features = [], default-features = true, optional = false }
```

## Features

The server supports the following operations.

- Establish an IPP or IPPS print server
- Advertise printers via mDNS
- Support basic printing operations including print, cancel and inquiry
- A processor trait for custom print-job handling

To make the most of Print Server, you should use the Product OS : Server crate.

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

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
## Structured operational diagnostics

Print-server rejection, failure, printer-state, and job events carry required
reason, explanation, and stage fields. Processor outcomes include document byte
count and measured duration. No document bytes, job/user names, printer addresses,
or raw processor messages enter these events. The default tracing policy keeps
request receipt at Debug, request rejection at Warn, failures at Error, and printer
and job lifecycle transitions at Info.

Job acceptance means queued work; completion means the configured processor
returned success. Physical output depends on the processor's contract.
Cancellation request and processor cancellation result are separate events,
including callback failure and worker-lock timeout. The existing local canceled
state does not prove processor cleanup succeeded.

Hook-aware request decoding distinguishes body-read, IPP framing, invalid
compression attributes, unsupported compression, and decompression failures.
Standalone callers can use `ipp_object_from_request_with_log_trace`; the legacy
decoder retains a no-op hook. Consumer policies should cover `events::ALL`.

Device-specific causes remain limited by the processor's ProductOSError category.
Full request routing/queue correctness, initial handler lock acquisition, discovery,
worker panic/shutdown, resource limits, retries, and physical-device integration
still require additional work and verification.
