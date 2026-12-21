# Product OS Router

Shared HTTP route registration for Product OS applications and integrations.
Flow is the default backend. To use Axum instead, disable default features and
enable `framework_axum`. Select exactly one backend feature.

```toml
product-os-router = { version = "0.1.2", default-features = false, features = ["framework_axum"] }
```
