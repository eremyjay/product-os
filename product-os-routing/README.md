# Product OS Routing

Route registration across Flow and Axum for Product OS integrations.
Select exactly one of `framework_flow` and `framework_axum`. Flow is selected
by default. For Axum, disable default features.

Use `product-os-flow` directly for native Flow applications. Use
`product-os-router` for native Axum routing. The shared API is for controllers and integrations that support both backends.

## Flow performance options

The default Flow backend uses shared route storage. The optional index and
capture representations can be enabled independently. Measure them with your
route table and traffic before enabling them in production.

```toml
[dependencies]
product-os-routing = { version = "0.1.2", features = ["flow_compiled_routes", "flow_borrowed_captures"] }
```

With `flow_compiled_routes`, call `ProductOSRouter::prepare_routes()` after
registration and before serving. Route changes invalidate the index. The
server crate performs this preparation at startup when its matching feature is
enabled. These options affect Flow only.
