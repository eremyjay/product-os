# Product OS Server Core

Shared transport lifecycle, shutdown, connection tracking, request and response
observation, and TLS configuration for Product OS HTTP servers.

```toml
[dependencies]
product-os-server-core = { version = "0.1.0", features = ["tls"] }
```

Flow and the higher-level server use these contracts to share listener
lifecycle behavior. Enable `tls` for certificate configuration. See
[Cargo.toml](Cargo.toml) for other optional features.
