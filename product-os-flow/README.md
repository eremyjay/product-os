# Product OS Flow

Native HTTP routing, extractors, middleware and serving for Product OS. Flow can
be used directly without the router or server crates.

```toml
[dependencies]
product-os-flow = { version = "0.0.1", features = ["server"] }
product-os-log-trace = "0.0.8"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

```rust,no_run
use product_os_flow::Router;
use product_os_log_trace::LogTrace;

#[tokio::main]
async fn main() {
    let mut router = Router::new();
    router.add_get("/", || async { "Hello from Flow" });
    product_os_flow::server::create_flow_http_service_with_shutdown(
        "127.0.0.1:8080".parse().unwrap(),
        router,
        false,
        LogTrace::noop(),
        None,
    )
    .await
    .unwrap();
}
```

The `server` feature enables HTTP serving. Enable `tls` for HTTPS and
`ws` or `sse` for upgrades or event streams. The server module also exposes
readiness and shutdown controls for supervised listeners. Feature names and
optional dependencies are listed in [Cargo.toml](Cargo.toml).

Applications selecting between Flow and Axum can use `product-os-routing`.
The `product-os-server` crate provides higher-level configuration and
orchestration. Shared transport lifecycle types live in
`product-os-server-core`.
