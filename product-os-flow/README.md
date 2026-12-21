# Product OS Flow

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
product-os-flow = "0.0.5"
```

## Usage

Register a GET handler on a native router.

```rust
use product_os_flow::Router;

let mut router = Router::new();
router.add_get("/", || async { "Hello from Flow" });
```

To serve requests over HTTP, enable `framework_flow` and `executor_tokio` in
`product-os-server`. The server crate handles listeners, TLS, shutdown, and
transport observation.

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
| `compiled-routes` | Optional contiguous route index |
| `borrowed-captures` | Optional compact or URI-backed path captures |
| `perf-portable`, `perf-native` | Optional performance and transport helpers |

See [Cargo.toml](Cargo.toml) for the complete feature definitions and their
dependencies.

The default router shares unchanged branches between clones and uses compact
storage for small route branches. This makes snapshots and incremental route
updates inexpensive. The default configuration is the recommended starting
point for general HTTP workloads.

For an application with a stable, large route table, evaluate the optional
features individually against its own traffic.

```toml
[dependencies]
product-os-flow = { version = "0.0.5", features = ["compiled-routes", "borrowed-captures"] }
```

With `compiled-routes`, call `router.prepare_routes()` after registration to
build the index before serving. Route changes invalidate it. Benchmark the
index against your route table since it retains additional memory.

The `PathParams` extension exposes raw captures through `iter()` and
`get(index)`. Use `to_vec()` for owned pairs or `PathParams::from(pairs)`
to construct it from a vector. With `borrowed-captures`, longer or multiple
captures retain the request URI until the extension is dropped. The
`PathParams` tuple field is private. Replace direct construction with
`PathParams::from(pairs)` and field access with `iter()`, `get()` or `to_vec()`.

When using `product-os-server`, enable `flow_compiled_routes` and
`flow_borrowed_captures` there to forward these options. The server prepares
its Flow index at startup when compiled routes are enabled. For direct listener
use, call `prepare_routes()` on the Flow router before serving.

## Documentation

See the [API documentation](https://docs.rs/product-os-flow) for the published release.

## License

Licensed under [Apache-2.0](LICENSE).
