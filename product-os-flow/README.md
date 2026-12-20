# Product OS Flow

Native HTTP routing, extractors and middleware for Product OS.

```toml
[dependencies]
product-os-flow = "0.0.1"
```

```rust
use product_os_flow::Router;

let mut router = Router::new();
router.add_get("/", || async { "Hello from Flow" });
```

Use `product-os-server` with its `framework_flow` and `executor_tokio`
features to serve a Flow router. Listener entry points, TLS configuration,
shutdown and transport observation live in the server crate.

Applications selecting between Flow and Axum can use `product-os-routing`.
