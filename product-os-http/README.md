# Product OS : Http

[![Crates.io](https://img.shields.io/crates/v/product-os-http)](https://crates.io/crates/product-os-http)
[![Documentation](https://docs.rs/product-os-http/badge.svg)](https://docs.rs/product-os-http)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-http)

HTTP types adapted from the `http` crate for `std` and `no_std` targets.

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `std` | Yes | Standard library support. Re-exports the `http` crate for full HTTP types. |

When `std` is disabled, the crate provides minimal HTTP type stubs for `no_std` environments.


## Installation

```toml
[dependencies]
product-os-http = "0.0.12"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-http](https://docs.rs/product-os-http).


## Overview

A `no_std` compatible HTTP types library that provides HTTP primitives for the Product OS ecosystem. Re-exports the `http` crate in std environments and provides minimal implementations for `no_std`.


## Installation

```toml
[dependencies]
product-os-http = "0.0.12"
```

For `no_std` environments:

```toml
[dependencies]
product-os-http = { version = "0.0.12", default-features = false }
```

## Documentation

Full API documentation is available at [docs.rs/product-os-http](https://docs.rs/product-os-http).

## Features

- **`no_std` Support**: Works in `no_std` environments with alloc
- **Standard Library Mode**: Re-exports the full `http` crate when `std` feature is enabled
- **Error Handling Traits**: Provides `ErrorSendSync` trait for async-compatible errors

## Usage

### With Standard Library (default)

```rust
use product_os_http::{Request, Response, StatusCode, Method};

let request = Request::builder()
    .method(Method::GET)
    .uri("https://example.com")
    .body(())
    .unwrap();

let status = StatusCode::OK;
```

### In `no_std` Environment

```toml
[dependencies]
product-os-http = { version = "0.0.12", default-features = false }
```

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
