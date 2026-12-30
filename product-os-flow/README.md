# Product OS Flow

Flow provides Pathway-backed HTTP routing, request extractors, and wrappers for Rust
applications. Use it directly to register handlers, or use
`product-os-router` when an integration needs to support both Flow and Axum.

[![Crates.io](https://img.shields.io/crates/v/product-os-flow)](https://crates.io/crates/product-os-flow)
[![Documentation](https://docs.rs/product-os-flow/badge.svg)](https://docs.rs/product-os-flow)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache 2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

## Installation

Add the published crate to your dependencies.

```toml
[dependencies]
product-os-flow = "0.0.9"
```

## Usage

Register a GET handler on a Flow router.

```rust
use product_os_flow::Router;

let mut router = Router::new();
router.add_get("/", || async { "Hello from Flow" });
```

To serve requests over HTTP, enable `framework-flow` and `executor_tokio` in
`product-os-server`. The server crate handles listeners, TLS, shutdown, and
transport observation.

## Feature flags

The default features are `std`, `simd-json`, and `pathway`. Enable additional features
as needed.

| Feature | Purpose |
| --- | --- |
| `ws`, `sse` | WebSocket upgrades and server-sent events |
| `cors`, `csrf` | Configurable CORS and request-verifying CSRF wrappers for Pathway |
| `extract_headers`, `form`, `multipart` | Request extraction support |
| `validation` | Request validation |
| `compression` | Streaming response compression for Pathway |
| `pathway` | Pathway-backed Flow routing, wrappers, and service integration |
| `pathway-http-body` | Enable Pathway's body-scoped HTTP concurrency wrapper |
| `tower-cors`, `tower-csrf`, `tower-compression` | Tower-backed HTTP wrappers |
| `tower-compat` | Tower traits, `ServiceBuilder`, service extensions, and registration APIs |
| `prometheus`, `distributed-tracing` | Metrics and tracing integration |
| `static-index`, `health-concurrent` | Static indexing and concurrent health checks |
| `compiled-routes` | Optional contiguous route index |
| `borrowed-captures` | Optional compact or URI-backed path captures |
| `perf-portable`, `perf-native` | Optional performance and transport helpers |
| `tower-perf-portable`, `tower-perf-native` | Tower performance server backends |

See [Cargo.toml](Cargo.toml) for the complete feature definitions and their
dependencies.

Flow defaults to Pathway execution without Tower compatibility APIs. Tower
registration uses a separate feature profile: disable defaults and select
`std`, `simd-json`, and `tower-compat`:

```toml
product-os-flow = { version = "0.0.9", default-features = false, features = [
    "std", "simd-json", "tower-compat",
] }
```

Do not enable `tower-compat` alongside defaults or the `pathway` feature. A
Flow build selects one service interface: Pathway or Tower compatibility.
See the [Flow migration guide](MIGRATION.md) for API mappings and rollback
feature selections.
The plain `cors`, `compression`, `csrf`, `perf-portable`, and `perf-native`
features select Pathway implementations. Their Tower-backed alternatives use
the `tower-` prefix. Keep the service profiles separate: do not combine
`pathway` with `tower-compat`.

`perf-portable` uses the portable performance server. `perf-native` uses the
io_uring backend on Linux and the portable backend elsewhere. The corresponding
`tower-perf-*` features retain Tower dispatch. Each request receives a
cooperative cancellation scope that ends when the service future completes or
is dropped. The scope does not cover later response-body consumption.

`FlowServer` is available through `flow_impl::performance` when a `perf-*`
feature is enabled. For `product-os-router` and `product-os-server`, the same
Pathway performance features are `perf-portable` and `perf-native`; the Tower
dispatch variants begin with `tower-`.

With `pathway` enabled, `Router::add_pathway_service` registers a Pathway
service for any method. `Router::add_pathway_service_for_method` registers a
service for one method and follows the normal HEAD and method-not-allowed rules.
Supply a context factory for requests without an upstream
Pathway context; deadlines and cancellation are enforced by the service or its Pathway
wrappers. The service and its futures must be sendable. Dropping an in-flight
Flow request drops its service future. Flow's existing Tower service and
middleware registration remains available, and other Flow routing paths may
still use Tower.

`Router::add_pathway_wrapper` registers a native Pathway wrapper in the same
pipeline alongside Tower middleware. The first registered wrapper is outermost. The
first Pathway wrapper creates a context through its factory; downstream Pathway
wrappers and services inherit it. A wrapper can pass a child context through
`PathwayNext`. Preserve request extensions when forwarding a request because
they carry the Flow continuation. Flow uses boxed futures for these dynamic
pipeline boundaries.

With `pathway-http-body`, Pathway's `BodyConcurrencyWrapper` can hold admission
capacity until a streamed response body finishes or is dropped. Flow middleware
must return Flow's `Body` and an infallible response, so map the wrapped body
with `Response::map(Body::from_body)` and choose an overload/error response with
Pathway's `recover` wrapper. The [body concurrency integration test](tests/pathway_body_concurrency.rs)
shows the complete composition. Body timeouts and remote cancellation require
separate policies.

The `pathway` feature also implements Pathway `Service` for `Router`,
`NextService`, and `HandlerService`. A Pathway caller can execute a router
directly with its context; Flow passes that context to native wrappers and
registered native services. `MethodRouter::pathway_wrapper` applies a native
wrapper to its method endpoints and inherits the caller's context when available.
Context deadlines and cancellation remain the responsibility of configured
Pathway controls. Tower interfaces are available through the separate
`tower-compat` profile, which cannot be combined with `pathway`.

With `pathway` enabled, Flow's `RateLimitLayer` and `CircuitBreakerLayer` also
implement Pathway's `ServiceWrapper` interface. A wrapper instance and its
clones share limiter or breaker state within the selected service profile. Rate-limit
rejections retain Flow's `429` response and `Retry-After` header; an open
circuit retains its `503` response. A cancelled half-open probe releases its
probe slot.

`ValidationLayer` and `TracingLayer` also support Pathway wrappers. With both
`pathway` and `prometheus` enabled, `MetricsLayer` supports native services;
its active-request gauge is released when a request future is dropped.

`cors` enables `CorsWrapper` with a configurable `CorsConfig`. Add it with
`Router::add_cors_wrapper`; configure allowed origins, methods, and headers,
credential access, exposed headers, and preflight cache age. Allowed preflights
receive a direct 204 response and denied preflights receive 403. The
`tower-cors` feature keeps the Tower-backed CORS integration.

`csrf` enables `CsrfWrapper`. It inserts a `CsrfToken` into request extensions,
sets its encrypted cookie on responses, and rejects unsafe requests with 403
unless `x-csrf-token` contains a valid token paired with that cookie. Handlers
can return `CsrfToken::authenticity_token()` to the client. Configure stable
keys with `CsrfConfig::from_keys` when running multiple replicas and enable
secure cookies for HTTPS.

`compression` enables streaming response compression with negotiated gzip,
deflate, Brotli, and zstd encodings. `CompressionConfig` controls the enabled
codecs and minimum body size. The `tower-compression` feature selects the
Tower-backed implementation.

With `validation` enabled, `Validated<T>` extracts a JSON body and runs the
`validator::Validate` implementation before calling the handler:

```rust
use product_os_flow::{Router, Validated};
use serde::Deserialize;
use validator::Validate;

#[derive(Deserialize, Validate)]
struct CreateItem {
    #[validate(range(min = 1))]
    quantity: u32,
}

let mut router = Router::new();
router.add_post("/items", |Validated(item): Validated<CreateItem>| async move {
    item.quantity.to_string()
});
```

Add `validator` with its `derive` feature to use the derive macro. Invalid
values receive a `400` response; JSON and body failures retain the `Json`
extractor's rejection status.

To handle an extractor rejection in a handler, accept `Result` with the
extractor and its rejection type. For example,
`Result<Json<T>, product_os_flow::flow_impl::extractors::json::StreamingJsonRejection>` lets a
handler choose its response for invalid JSON. This also works for request-part
extractors such as `Path<T>`.

With `compiled-routes`, call `router.prepare_routes()` after registration to
build the index before serving. Route changes invalidate it. Benchmark the
index against your route table since it retains additional memory.

The `PathParams` extension exposes raw captures through `iter()` and
`get(index)`. Use `to_vec()` for owned pairs or `PathParams::from(pairs)`
to construct it from a vector. With `borrowed-captures`, longer or multiple
captures retain the request URI until the extension is dropped. The
`PathParams` tuple field is private. Replace direct construction with
`PathParams::from(pairs)` and field access with `iter()`, `get()` or `to_vec()`.

The tracing wrapper can include the registered route pattern in request events
when the hook requests diagnostic detail. It never uses the request URI as
the pattern. Unmatched routes and requests stopped before the endpoint is
invoked have no route pattern.

## Documentation

See the [API documentation](https://docs.rs/product-os-flow) for the published release.

## License

Licensed under [Apache-2.0](LICENSE).
