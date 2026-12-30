# Product OS Server

[![Crates.io](https://img.shields.io/crates/v/product-os-server)](https://crates.io/crates/product-os-server)
[![Documentation](https://docs.rs/product-os-server/badge.svg)](https://docs.rs/product-os-server)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-server)

Product OS Server is a configurable Rust server library built on Hyper with Flow or Axum. It provides HTTP routing, optional TLS and middleware, and integrations with Product OS authentication, storage, and service crates.

## Feature flags

The default features select `framework-flow` with `pathway-service`, core
server functionality, and Tokio. To select Axum, disable defaults and enable
`framework-axum,core,executor_tokio`. See the
[backend migration guide](../product-os-router/BACKENDS.md).

| Feature | Purpose |
|---|---|
| `core` | Core HTTP server support |
| `std` | Standard library compatibility support |
| `framework-flow` | Flow framework selection; this is the default framework |
| `framework-axum` | Axum framework selection |
| `pathway-service` | Flow service execution through Pathway; this is the default service |
| `tower-service` | Flow service execution through Tower |
| `pathway-service-tls-nodelay` | Enable TCP_NODELAY on Pathway service TLS connections |
| `pathway` | Native Pathway dispatch for Flow HTTP, HTTPS, HTTP/3, and serverless |
| `pathway-http-body` | Enable Pathway's response-body concurrency scope for Flow wrappers |
| `cors`, `csrf`, `compression` | Pathway HTTP wrappers for the Flow service |
| `middleware` | Re-export Pathway's HTTP middleware contracts from Server |
| `tower-cors`, `tower-csrf`, `tower-compression` | Tower-backed HTTP integrations |
| `tower-middleware` | Pathway contracts with Tower middleware adapters; enabled by `tower-service` and `framework-axum` |
| `perf-portable`, `perf-native` | Pathway performance server backends |
| `tower-perf-portable`, `tower-perf-native` | Tower performance server backends |
| `executor_tokio` | Tokio executor support |
| `tls`, `dual_server` | HTTPS and the optional legacy dual TLS listener |
| `ws`, `sse` | WebSocket and Server-Sent Events support |
| `cspolicy` | Content security policy support |
| `prometheus` | Opt-in backend-neutral router metrics and scrape handler |
| `extract_headers` | Typed request header helpers |
| `controller` | Command-control, capabilities, and Store integration |
| `controller_framework_axum` | Controller integration using the Axum framework |
| `controller_framework_flow` | Controller integration using Flow |
| `postgres_store`, `sqlite_store` | PostgreSQL or SQLite Store backends |
| `redis_key_value_store`, `memory_key_value_store`, `file_key_value_store` | Key-value backends |
| `redis_queue_store`, `memory_queue_store` | Queue backends |
| `oidc`, `authentication`, `content`, `service_handler` | Higher-level Product OS integrations |
| `serverless-vercel` | Listenerless adapter for Vercel Functions on either backend |

For a Pathway service profile, enable `middleware` to use the shared Pathway
middleware contracts. `tower-service` and `framework-axum` activate
`tower-middleware` automatically, adding Tower adapters for those contracts.

Store backend flags enable the matching Store backend. Command-control backend forwarding applies when `controller` is also enabled. Select one framework for each application.

With the default `pathway-service`, `core`, and `executor_tokio` features, Flow
HTTP, HTTPS, HTTP/3, and serverless dispatch invoke the router through its Pathway service
interface (HTTP/3 also requires `http3`; serverless requires `serverless-vercel`). Each request receives a fresh context without a deadline and with a
cooperative cancellation token. The token is cancelled when the request service
returns a response or its future is dropped, including forced shutdown. Graceful
drain lets active requests finish. The scope ends before response-body streaming;
remote work and response-body consumption need their own controls. A client
disconnect cancels the token when the transport drops the request future. Other transport
paths and compatibility APIs may still use Tower.

The default Pathway service profile does not enable Tower compatibility. For
the Tower-backed Flow service, disable defaults and select
`framework-flow`, `tower-service`, `core`, and `executor_tokio`. Add `tls` for HTTPS.
The documented Pathway HTTP, HTTPS, HTTP/3, and controller integration profiles
contain no Tower packages. Tower middleware and serverless integrations belong
to the Tower or Axum profiles. For Pathway service HTTPS connections,
`pathway-service-tls-nodelay` enables TCP_NODELAY. For Tower service HTTPS
connections, use `tower-service-tls-nodelay`.
The plain `cors`, `csrf`, `compression`, and `perf-*` features select Pathway
wrappers or performance servers with the Flow service. Their Tower integrations
use the `tower-` prefix. These Tower features cannot be combined with the
default `pathway-service`. `legacy-api` also selects Tower compatibility.

The `cors` wrapper accepts a `CorsConfig` through
`server.get_router().add_cors_wrapper(config)`. It supports configured origins,
methods, headers, credentials, exposed headers, and preflight max age. The
`csrf` feature enables request verification and encrypted token cookies;
unsafe requests without a valid `x-csrf-token` are rejected with 403. Use
shared `CsrfConfig::from_keys` keys across replicas and secure cookies for
HTTPS. `compression` enables streaming negotiated response compression for
gzip, deflate, and Brotli through `ServerConfig`; direct Flow wrappers also
support zstd.
`pathway-http-body` enables body-scoped admission through Flow wrappers; it
does not install a limit automatically. Applications supply a limit, convert
the wrapped body to Flow's body type, and choose an overload response. The
[listener test](tests/pathway_body_concurrency_listener.rs) demonstrates this
composition and capacity recovery after disconnect or response-body timeout.
Flow runs the first registered wrapper outermost. To retain a permit for the
compressed response body, register the body-scoped wrapper before compression.
Compression supplied in `ServerConfig` is installed when the server starts;
`set_compression` installs it immediately, so its call order matters. If the
body-scoped wrapper is inside compression, it covers the uncompressed producer
and can release before the compressed body has finished.

With the Flow backend and `cors`, call
`server.get_router().add_cors_wrapper(config)` to register the configured CORS
policy. Preflight requests are answered directly with 204 when allowed and 403
when denied.

For secure startup, `allow_insecure = true` and `insecure_use_different_port = true`
starts cleartext HTTP on `insecure_port` (or redirects it when `insecure_force_secure` is
enabled). Setting `insecure_use_different_port = false` selects the legacy TLS listener on
`insecure_port` and requires the opt-in `dual_server` feature. Both backend selections
follow these modes.

The server returns an error before binding if the selected dual listener is unavailable.

The default Pathway service and explicit Axum server feature sets require Rust 1.88. Integration features that activate `product-os-store` require Rust 1.94, matching Store 0.0.48 and SQLx 0.9. See the backend migration guide for the feature-level MSRV table.

The optional `prometheus` feature is shared by Flow and Axum. Apply
`product_os_server::shared::observability::MetricsLayer` to the shared Tower
service and register `metrics_handler` as an application route. The exported
metrics use bounded method/status labels and exclude URL paths and query
strings. `http_active_requests` counts in-flight service requests.

With `sse` enabled, use
`product_os_server::shared::{Event, KeepAlive, Sse}` for backend-neutral event
handlers.

## Installation

```toml
[dependencies]
product-os-server = { version = "0.1.7" }
product-os-async-executor = "0.0.24"
tokio = { version = "1", features = ["macros", "rt-multi-thread", "signal"] }
```

## Quick start

This starts an HTTP server on loopback port `3000` and registers a single route:

```rust,no_run
use product_os_async_executor::TokioExecutor;
use product_os_server::{Body, ProductOSServer, Response, ServerConfig, StatusCode};

async fn hello() -> Result<Response<Body>, StatusCode> {
    Ok(Response::new(Body::from("Hello from Product OS Server")))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut config = ServerConfig::new();
    config.network.host = "127.0.0.1".to_owned();
    config.network.port = 3000;

    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);
    server.add_get("/", hello);
    server.start(false).await?;

    // Keep the process alive while the non-blocking server runs.
    tokio::signal::ctrl_c().await?;
    Ok(())
}
```

## Configuration

Start with `ServerConfig::new()` and set the network, certificate, compression, and
integration settings your application uses. OIDC settings belong in `ServerConfig.oidc`.
Token issuance requires an ML-DSA-65 signing key and at least one allowed audience. Keep
private keys and other credentials outside source control.

For consumer-owned event handling, use `ServerConfig::get_socket_address_with_log_trace`
or `socket_address_with_log_trace` to supply a `product_os_log_trace::LogTrace`. The
existing address helpers use a no-op hook.

## Documentation and integrations

Full API documentation is available at [docs.rs/product-os-server](https://docs.rs/product-os-server).
Feature flags enable integrations with Router, Configuration, Security, Store,
Capabilities, Command Control, and Authentication.

The `oidc` integration requires Rust 1.94 because it enables the controller and Product OS Store 0.0.48.

## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

Server startup and feature-dispatch events include required `reason`, `explanation`,
`stage` and `outcome` fields. Consumers should retain all four. The legacy
`product_os.server.listener.started` code reports successful TCP binding, not accept-loop,
TLS or application readiness. Its `port` is currently the configured port.

Zero requests an ephemeral port and does not identify the assigned port. Hook attachment
records assignment only. Verify downstream filtering and sink delivery separately. Shared
tracing and host policies preserve these details.

Command outcome events also retain operation-specific explanations and request
correlation. Their outcome denotes the selected response, before delivery. Lock
timeouts include the configured `deadline_ms`. This is a wait limit, not measured
latency. A successful local announcement does not establish durable or remote
registry state, and a successful exchange does not establish peer receipt.

Component and configuration events describe effects and limits, including ignored
configuration and skipped listeners. Consumers should include the new
`product_os.server.executor.default_requested` Info event: omitting an executor selects
default context acquisition and is no longer reported as an operation failure.

The event precedes acquisition and does not prove that it succeeded. Default acquisition
is also observed on return or unwind: success confirms only context acquisition, while
failure diagnostics preserve the original error/panic behavior and exclude its payload.

A Tokio constructor outside an entered runtime still panics, now with a structured
acquisition-unwind event when unwinding runs.

## HTTP body diagnostics

The Tokio server reports request frames consumed by handlers and response
frames yielded to the HTTP server. Events include counts, timing and validated
correlation IDs when available. They exclude body contents and raw errors.
Response completion does not confirm client receipt.

## WebSocket upgrade diagnostics

With `ws` and `executor_tokio`, an Axum endpoint can create a
`WebSocketUpgradeObserver` from the host's `LogTrace`, request `EventContext`
and optional `ConnectionId`. Call `failed()` in `on_failed_upgrade` and
`observer.session(handler_future).await` in `on_upgrade`. Flow's native
integration observes these stages automatically.

## Owned Tokio listener shutdown

The `create_*_with_shutdown` entry points accept an optional `ServerShutdown`.
Pass a clone to the listener, call `request()` to stop accepting connections,
and await the listener future.

```rust
use product_os_server::{create_http_tokio_service_with_shutdown, ServerShutdown};
use std::time::Duration;

let shutdown = ServerShutdown::new(Duration::from_secs(10));
let listener = tokio::spawn(create_http_tokio_service_with_shutdown(
    address, router, false, log_trace, Some(shutdown.clone()),
));
shutdown.request();
listener.await??;
```

Active connections receive a graceful shutdown signal. At the deadline, tracked
tasks are aborted and joined. Tokio cancellation is cooperative, so a task that
does not yield can delay the join. Application-owned tasks need their own
shutdown handling.

For `ProductOSServer`, call
`server.set_listener_shutdown(Some(shutdown.clone()))` before startup.
In background mode, startup waits for the requested TCP listeners to bind and
TLS configuration to complete. Binding does not confirm application readiness.

## Distributed tracing

The `distributed-tracing` feature enables request and response-body spans when
the host installs a compatible tracing/OpenTelemetry layer. Remote parent context
is accepted only when `PRODUCT_OS_TRACE_ACCEPT_REMOTE=1` is set. Enable it only
at a boundary where incoming trace headers are trusted. Trace identifiers are
correlation data and do not authenticate a caller.

## Native HTTP/3

Enable `http3` in both the build and server configuration. HTTP/3 uses UDP with
Quinn and the existing router, middleware, and certificate identity. HTTPS
continues to serve HTTP/1.1 and HTTP/2 over TCP.

```rust,ignore
use product_os_server::{ServerConfig, TlsMode};

let mut config = ServerConfig::new();
config.network.secure = true;
config.network.protocol = "https".into();
config.network.port = 443;
config.http3.enabled = true;
config.http3.advertised_port = Some(443);
config.http3.alt_svc_max_age = 86_400;
// Select classical TLS explicitly when using classical certificates.
// The default is the Product OS quantum provider.
config.tls_mode = TlsMode::Classical;
```

The coordinated `start` path binds both sockets before returning. Startup fails
if the UDP bind or TLS configuration fails. UDP defaults to the HTTPS address
and port. Override `http3.bind_ip`, `bind_port`, and `advertised_port` as needed.
Configure firewalls and load balancers to forward UDP to the listener.
Direct custom HTTPS listener APIs remain TCP-only.

The server advertises `Alt-Svc` on HTTPS responses while its UDP listener is ready. The
default cache lifetime is 86,400 seconds and is configurable. Existing alternatives are
preserved. Clients can retain a cached alternative until expiry after a port change or
disablement.

For immediate withdrawal, arrange to return `Alt-Svc: clear` for the origin, which clears
all cached alternatives.

### Limits and shutdown

The `http3` settings also configure TCP listeners started by `ProductOSServer`. Defaults
are 4,096 connections per listener, 256 concurrent HTTP/2 or HTTP/3 streams per
connection, 8,192 active requests per coordinated HTTPS/HTTP/3 pair and 64 KiB of request
headers.

Handshake, header and idle timeouts are expressed in seconds. Streaming bodies are
processed with backpressure. The HTTP/1 parser has a minimum buffer size of 8 KiB.
TCP-only listener APIs can be used independently of the coordinated path.

QUIC flow-control windows default to 1 MiB per receive stream and 8 MiB per connection for
both receive and send. Optional `max_request_body_bytes` and `max_response_body_secs` are
disabled by default. A known oversized request receives 413, and a streamed request
exceeding the limit fails while being read.

The response-body deadline starts when response headers are selected and is checked when
the body is polled. It does not impose a handler deadline or guarantee network delivery
within that time.

Use `shutdown_handle()` and call `request()` to stop accepting connections and drain
active requests. The configured grace period bounds the drain. HTTP/3 uses GOAWAY and
disables 0-RTT. TCP transports remain tracked after upgrades and are closed at the
deadline.

Flow and HTTP/3 upgrade tasks are also tracked. Native Axum upgrade callbacks and other
application-created tasks remain application-owned and must cooperate with transport
closure.

### WebSockets and protocol scope

Enable `ws` alongside `http3`. Axum and Flow/Axum compatibility handlers can register a CONNECT route with the `Http3WebSocketUpgrade` extractor and call `on_upgrade`. Existing TCP WebSocket handlers can remain registered for GET. Pure Flow's `add_ws_handler` supports the HTTP/3 bridge directly. Check application authorization and Origin policy before accepting upgrades.

Pathway service TCP and HTTP/3 upgrades pass through router middleware. Return the upgrade response from the handler to accept it. Replacing the response prevents the callback from starting.

HTTP/3 `ConnectInfo` records the peer address when the request is dispatched. QUIC can migrate afterward, so the address is a snapshot. Use authenticated application credentials for authorization.

HTTP/3 supports streaming, trailers, informational responses through the `Http3InformationalResponses` request extension and application-controlled CONNECT. Applications must authorize any outbound tunnel themselves. Server push is disabled. CONNECT-IP, CONNECT-UDP and browser WebTransport are outside the current feature.

The stock h3 0.0.9 stack has known conformance limitations involving discarded response-only pseudo-headers and decreasing MAX_PUSH_ID values. The adapter checks visible connection-specific fields and declared body lengths. Strict RFC conformance is not claimed.

Install a `LogTrace` hook with `set_log_trace` to receive structured events. Request and body events identify the negotiated HTTP version and include correlation where available. Body byte counts describe frames observed at the server boundary, not confirmed client receipt.

## Vercel Functions

With `serverless-vercel`, `run_vercel` dispatches Vercel requests through the selected
router and finalized middleware. Vercel owns the network listener and TLS termination.
Product OS listener ports and listener shutdown settings do not start local sockets in
this mode.

A configured Product OS HTTP/3 listener is rejected before the Vercel runtime starts
because the adapter cannot expose it. Configure TLS, redirects, and transport limits at
the Vercel platform boundary. `wait_until` is best-effort within the function's execution
lifetime.

Use a durable queue for work that must survive a timeout or process failure.
