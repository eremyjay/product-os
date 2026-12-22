# Product OS Router

Shared HTTP route registration for Product OS applications and integrations.
Flow is the default backend. To use Axum instead, disable default features and
enable `framework_axum`. Select exactly one backend feature.

```toml
product-os-router = { version = "0.1.2", default-features = false, features = ["framework_axum"] }
```

## Request diagnostics

Call `router.with_log_trace(trace)` once during setup to attach a
`product_os_log_trace::LogTrace` hook. Request events can include the registered
route pattern at diagnostic detail. Unmatched requests have no pattern.
Response timing ends when headers return and does not confirm body delivery.
Attach the hook before other Flow middleware to observe its early responses.
