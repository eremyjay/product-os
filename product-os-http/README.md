# Product OS Http

[![Crates.io](https://img.shields.io/crates/v/product-os-http)](https://crates.io/crates/product-os-http)
[![Documentation](https://docs.rs/product-os-http/badge.svg)](https://docs.rs/product-os-http)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-http)

HTTP types adapted from the `http` crate for `std` and `no_std` targets.

## Feature flags

| Feature | Default | Description |
|---------|---------|-------------|
| `std` | Yes | Standard library support. Re-exports the `http` crate for full HTTP types. |

When `std` is disabled, the crate provides minimal HTTP type stubs for `no_std` environments.

## Installation

```toml
[dependencies]
product-os-http = "0.0.13"
```

For `no_std`, disable default features:

```toml
[dependencies]
product-os-http = { version = "0.0.13", default-features = false }
```

## Documentation

Full API documentation is available at [docs.rs/product-os-http](https://docs.rs/product-os-http).

## Overview

With `std` enabled, the crate re-exports types from `http`. Without it, the crate provides minimal HTTP types. Use `ErrorSendSync` for errors that cross asynchronous boundaries.

## Usage

### With the standard library

```rust
use product_os_http::{Request, Response, StatusCode, Method};

let request = Request::builder()
    .method(Method::GET)
    .uri("https://example.com")
    .body(())
    .unwrap();

let status = StatusCode::OK;
```

### In a `no_std` environment

```toml
[dependencies]
product-os-http = { version = "0.0.13", default-features = false }
```

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
