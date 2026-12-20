# Backend selection and migration

Flow is the default for `product-os-routing` and `product-os-server`. Select
exactly one framework throughout the dependency graph. Cargo features are
additive, so disable defaults when selecting Axum.

## Choose an API

- Use `product-os-flow` for native Flow handlers and standalone listeners.
- Use `product-os-router` for native Axum exports.
- Use `product_os_routing::shared` or `product_os_server::shared` for portable
  handlers, extractors, responses and middleware. Register routes through
  `ProductOSRouter` or `ProductOSServer`.
- Use the explicit `backend` adapter surface for native framework integrations.

## Select a server backend

```toml
[dependencies]
product-os-server = "0.0.66"
```

```toml
[dependencies]
product-os-server = { version = "0.0.66", default-features = false, features = ["framework_axum", "core", "executor_tokio"] }
```

Forward the same framework choice to each integration. Inspect conflicts with
`cargo tree -e features -i product-os-routing`.

## Migrate

The router crate now exposes Axum only. Move portable imports from
`product_os_router::shared` and `product_os_router::ProductOSRouter` to
`product_os_routing::shared` and `product_os_routing::ProductOSRouter`.
Move native Flow imports to `product_os_flow`. Native method routers and
extractors belong to their selected backend. Enable `backend-adapter` when
using native registration methods on the portable router.

Bodies are consumed once. Use `try_clone` only when replay is supported.
See the [separation plan](../FLOW-SEPARATION.md) for ownership and release order.

## Qualification

From the server directory, run `scripts/qualify-contract.sh` and
`scripts/qualify-backends.sh`. Protocol tests require loopback sockets.
Use the release profile for Rust builds and benchmarks. Feature sets that
activate Store require Rust 1.94. Check each manifest for its minimum version.
