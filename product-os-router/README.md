# Product OS Router

Native Axum routing exports for Product OS applications. Use
`product-os-flow` for native Flow routing and `product-os-routing` for
portable backend selection.

```toml
[dependencies]
product-os-router = "0.0.55"
```

```rust
use product_os_router::{routing::get, Router};

let app = Router::new().route("/", get(|| async { "Hello" }));
```

The crate forwards Axum features such as `ws`, `json`, `http1` and
`http2`. See [Cargo.toml](Cargo.toml) for defaults and feature selection.
