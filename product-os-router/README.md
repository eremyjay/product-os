# Product OS : Router

[![Crates.io](https://img.shields.io/crates/v/product-os-router)](https://crates.io/crates/product-os-router)
[![Documentation](https://docs.rs/product-os-router/badge.svg)](https://docs.rs/product-os-router)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-router)

HTTP, HTTPS, WebSocket and SSE routing with a shared API, Flow as the default
backend, optional Axum support, and Tower integration.

## Feature flags

| Feature | Purpose |
|---|---|
| `default` | Enables `framework_flow` and `std`. |
| `all` | Adds WebSocket, SSE, and CORS to the default features. |
| `framework_axum` | Explicit Axum routing and HTTP body integration. |
| `framework_flow` | Flow routing, selected by default, with optional `product-os-io-uring` performance support. |
| `flow_axum_compat` | Axum-compatible handlers and middleware for Flow. |
| `flow_perf_native` | Native Flow performance features, including Linux io_uring. |
| `flow_perf_portable` | Portable Flow performance features using the portable backend. |
| `core`, `std` | Core routing types and standard-library support. |
| `ws`, `sse`, `cors` | WebSocket, shared server-sent events, and CORS support. |
| `middleware`, `debug` | Custom middleware traits and debug handler macros. |
| `prometheus` | Opt-in shared Tower metrics layer and scrape handler. |
| `tracing` | Deprecated compatibility flag; router events use `product-os-log-trace`. |

Choose one framework for the application. The `all` feature includes Flow through
the default feature set. Axum applications should select individual capabilities
with defaults disabled.

Enable `prometheus` explicitly with either backend to use
`shared::observability::{MetricsLayer, metrics_handler}`. Metrics use bounded
labels (`method` and `status` for request counts, `method` for durations) and
never label samples with URL paths, query strings, or other request data. The
active-request gauge counts in-flight service requests, not transport
connections.

With the opt-in `sse` feature, both backends share `shared::{Event, KeepAlive,
Sse}`. SSE handlers may return streams that require pinning, and keep-alive
comments do not buffer the event stream.

## Installation

```toml
[dependencies]
product-os-router = { version = "0.0.53", features = ["all"] }
tokio = { version = "1", features = ["full"] }
```

## Documentation

Full API documentation is available at [docs.rs/product-os-router](https://docs.rs/product-os-router).

## Features

- **Routing API**: Define GET, POST, PUT, PATCH, DELETE, and other routes
- **Express-style Path Parameters**: Use `:param` and `*wildcard` syntax with shared `Path` extraction
- **State Management**: Full support for both stateful and stateless routing
- **WebSocket Support**: Built-in WebSocket handling (`ws` feature)
- **Server-Sent Events**: SSE support for real-time updates (`sse` feature)
- **CORS**: Cross-Origin Resource Sharing middleware (`cors` feature)
- **Custom Middleware**: Register middleware (`middleware` feature)
- **Default Headers**: Apply headers to all responses
- **HTTP to HTTPS Upgrade**: Automatic protocol upgrade layer
- **Error Handling**: Semantic error types for HTTP errors
- **no_std Support**: Works in no_std environments with alloc

## Quick Start

```rust
use product_os_router::{shared::{Json, Path}, ProductOSRouter};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct User {
    id: u32,
    name: String,
}

async fn hello_world() -> &'static str {
    "Hello, World!"
}

async fn get_user(Path(id): Path<u32>) -> Json<User> {
    Json(User {
        id,
        name: format!("User {}", id),
    })
}

let mut router = ProductOSRouter::new();

// Add routes with Express-style path parameters.
router.add_get_no_state("/", hello_world);
router.add_get_no_state("/users/:id", get_user);

// Finalize as a backend-independent Tower service.
let service = router.into_service();
// Pass `service` to Product OS Server or another compatible runtime.
```

## Path Parameters

Product OS Router accepts the same route syntax with either backend:

```rust
// Express-style (what you write)
router.add_get_no_state("/users/:id", handler);
router.add_get_no_state("/files/*path", handler);

// The selected backend handles the route syntax internally.
```

## Working with State

```rust
use product_os_router::ProductOSRouter;
use product_os_router::shared::State;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct AppState {
    counter: Arc<Mutex<u32>>,
}

async fn increment(State(state): State<AppState>) -> String {
    let mut count = state.counter.lock().unwrap();
    *count += 1;
    format!("Counter: {}", *count)
}

#[tokio::main]
async fn main() {
    let state = AppState {
        counter: Arc::new(Mutex::new(0)),
    };

    let mut router = ProductOSRouter::new_with_state(state);
    router.add_post("/increment", increment);

    let app = router.get_router();
    // ... start server
}
```

## Middleware and Default Headers

```rust
use product_os_router::ProductOSRouter;

let mut router = ProductOSRouter::new();

// Add default headers to all responses
router.add_default_header_no_state("X-API-Version", "1.0");
router.add_default_header_no_state("X-Custom-Header", "MyValue");

router.add_get_no_state("/", handler);
```

## Error Handling

```rust
use product_os_router::{ProductOSRouterError, StatusCode};

async fn protected_route() -> Result<&'static str, (StatusCode, String)> {
    let is_authenticated = check_auth();

    if !is_authenticated {
        return Err((
            StatusCode::UNAUTHORIZED,
            "Authentication required".to_string(),
        ));
    }

    Ok("Protected content")
}

// Using ProductOSRouterError
let error = ProductOSRouterError::Authentication("Invalid token".to_string());
let response = ProductOSRouterError::handle_error(&error);
```

## CORS Support

```rust
use product_os_router::{ProductOSRouter, Method};

let mut router = ProductOSRouter::new();
router.add_cors_handler_no_state("/api/data", Method::GET, handler);
```

## Examples

See the `examples/` directory for complete working examples:

- `basic_server.rs` - Simple HTTP server
- `stateful_server.rs` - Server with shared state
- `parameters.rs` - Path and query parameters
- `middleware_demo.rs` - Custom headers and middleware
- `error_handling.rs` - Error handling patterns

Run an example:

```bash
cargo run --release --example basic_server --features all
```

## Backend selection

Flow is the default. See the [backend migration guide](BACKENDS.md) for Cargo selection and shared APIs, and [CHANGELOG.md](CHANGELOG.md) for the planned breaking changes.

## Axum compatibility

Flow is the default implementation and Axum remains available through explicit
Cargo feature selection. Applications using the portable `shared` API can build
against either backend. Axum-specific extractors, router conversions and
registration methods require the opt-in `legacy-api` or `backend-adapter`
features. See [BACKENDS.md](BACKENDS.md) for the migration guide.

## Testing

Run the checks from the repository root:

```bash
cargo test --release --manifest-path product-os-router/Cargo.toml
cargo check --release --manifest-path product-os-router/Cargo.toml --features ws,sse,cors
cargo check --release --manifest-path product-os-router/Cargo.toml --no-default-features --features framework_flow,flow_perf_portable
```

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).


### Flow operational diagnostics

`TracingLayer::new_with_log_trace` observes the actual service call and response
future through the consuming application's hook. Returned HTTP 1xx/2xx/3xx
responses emit `request.completed` at Debug; 4xx emit `request.rejected` at Warn;
5xx emit `request.failed` at Error; nonstandard classes emit
`request.unexpected` at Warn. Each includes required method category, status,
duration, stage, reason, outcome and reviewed explanation. The duration ends at
the returned response; it does not measure body delivery or prove business
success. Raw methods outside the allowlist become `other`; paths, query strings,
headers, bodies and error/panic payloads are excluded.

Called futures dropped before a response emit `request.interrupted` at Info,
including when dropped before first poll after `Service::call`. Panic unwinding
emits `request.panicked` at Error. Stages distinguish `service_call`,
`future_not_polled` and `response_future`; neither event proves client disconnect,
rollback or retry safety. Process abort/termination is outside Drop observation.
The wrapper disarms before consumer emission.

The legacy `server.started` code is retained but now explicitly means startup was
requested before backend run or worker spawn. `worker_count` is requested, not
ready workers. Server failures retain stage, outcome, reason and explanation.
Known OS errors preserve their I/O kind without raw messages; runtime setup,
affinity, buffer registration, unsupported features and worker panic retain their
typed categories. Native backends on unsupported platforms emit rejection before
returning their existing error. No logging change implies listener readiness.

Consumers can use `product_os_router_default_policy` from the tracing adapter or
its shared Server policy, and should validate against `events::ALL`. Consumers
filtering only the old request completion code must also adopt the new response
and interruption codes. Default constructors still use no-op hooks; this does not
install request middleware automatically on every router or host. Independent upgraded-stream/body lifetimes, worker readiness, drain summaries
and deployment hook verification remain separate adoption work.


Performance server helpers observe each polled Hyper connection driver using the
server's hook. Successful driver return emits `connection.closed` at Debug;
recognized parse/incomplete-message/peer I/O failures emit `connection.degraded`
at Warn; application, unexpected transport and opaque errors emit
`connection.failed` at Error. Future drop is `connection.interrupted` at Info;
unwinding is `connection.panicked` at Error. Each carries backend, driver stage,
reason, explanation, outcome and elapsed time. Unpolled helper futures emit no
connection event. An upgraded stream may outlive a successful driver return;
these events do not prove body delivery or durable handler effects.

Failure classification inspects at most eight error nodes, including the root,
without formatting Display/Debug payloads. `cause_depth` reports the inspected
count and `cause_truncated` exposes omitted sources. A recognized nested I/O
cause adds `cause_reason` and `cause_explanation`. Hyper timeout introspection is
only used after the bounded traversal found the end of its source chain. Unknown
or truncated causes remain explicitly unclassified. Peer addresses, request
contents, OS error text and panic payloads are excluded from these events; the
standard runtime panic hook is unchanged.
