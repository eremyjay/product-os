# Product OS Routing

Portable handlers and route registration for Product OS integrations. Select
exactly one of `framework_flow` and `framework_axum`. Flow is the default.

```toml
[dependencies]
product-os-routing = "0.0.2"
```

```rust
use product_os_routing::ProductOSRouter;

let mut router = ProductOSRouter::new();
router.add_get("/", || async { "Hello" });
```

For Axum, disable defaults and enable `framework_axum`. Forward the same
backend choice through your Product OS integrations.

Use `product_os_routing::shared` for portable extractors and middleware.
Native Flow applications can use `product-os-flow` directly. Native Axum
applications can use `product-os-router`.

See the [backend migration guide](BACKENDS.md).
