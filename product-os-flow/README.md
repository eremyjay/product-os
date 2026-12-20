# Product OS : Flow

Flow provides native HTTP routing, request extractors, and middleware for Rust
applications. Use it directly to register handlers, or use
`product-os-routing` when an integration needs to support both Flow and Axum.

[![Crates.io](https://img.shields.io/crates/v/product-os-flow)](https://crates.io/crates/product-os-flow)
[![Documentation](https://docs.rs/product-os-flow/badge.svg)](https://docs.rs/product-os-flow)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache 2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

## Installation

Add the published crate to your dependencies.

```toml
[dependencies]
product-os-flow = "0.0.2"
```

For a local checkout, use a path dependency and adjust the path for your project.

```toml
[dependencies]
product-os-flow = { path = "../product-os-flow" }
```

## Usage

Register a GET handler on a native router.

```rust
use product_os_flow::Router;

let mut router = Router::new();
router.add_get("/", || async { "Hello from Flow" });
```

For a listening HTTP server, use `product-os-server` with the
`framework_flow` and `executor_tokio` features. Listener entry points, TLS
configuration, shutdown, and transport observation live in the server crate.

## Feature flags

The default features are `std` and `simd-json`. Enable additional features
as needed.

| Feature | Purpose |
| --- | --- |
| `ws`, `sse` | WebSocket upgrades and server-sent events |
| `cors`, `csrf` | Cross-origin and CSRF middleware |
| `extract_headers`, `form`, `multipart` | Request extraction support |
| `validation` | Request validation |
| `compression` | Response compression |
| `prometheus`, `distributed-tracing` | Metrics and tracing integration |
| `static-index`, `health-concurrent` | Static indexing and concurrent health checks |
| `perf-portable`, `perf-native` | Optional performance and transport helpers |

See [Cargo.toml](Cargo.toml) for the complete feature definitions and their
dependencies.

## Documentation

The [published API documentation](https://docs.rs/product-os-flow) covers the
latest published release. To build the documentation for this checkout, run
the following command from the repository root.

```bash
cargo doc --release --manifest-path product-os-flow/Cargo.toml --no-deps
```

## License

Licensed under [Apache-2.0](LICENSE).
