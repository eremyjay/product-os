# Changelog

## 0.1.2

- Forward Flow compiled routes and borrowed captures. Prepare the route index before serving when enabled.

## 0.0.66

- The minimum Rust version for the default server is 1.88. Integration and
  storage features that activate `product-os-store` require Rust 1.94.
- Select `framework-axum` with `default-features = false` to keep an Axum
  application on Axum. Forward that same feature through every Product OS
  integration in the resolved graph; combining backend features is an error.
- Flow defaults to `framework-flow` with `pathway-service`. Select
  `framework-flow,tower-service` for Tower-backed Flow execution. The former
  `framework_flow` and `native-flow` Server feature aliases were removed.
- Application handlers, extractors, responses, route registration and
  middleware should use `product_os_server::shared` or
  `product_os_router::shared` so the same source compiles with either backend.
- Native Axum exports and server registration require the explicit
  `legacy-api` feature. These compatibility APIs intentionally add Axum to the
  selected graph.
- Optional server integrations remain opt-in. Enable only the capabilities
  the application needs, and select the backend on each direct Product OS
  dependency.

## 0.1.0

- Separate native Flow routing and serving into `product-os-flow`.
- Move portable routing contracts to `product-os-router` and shared transport
  lifecycle into `product-os-server-core`.
- Coordinate breaking API and dependency changes across integrations.

See the [migration guide](../product-os-router/BACKENDS.md).
