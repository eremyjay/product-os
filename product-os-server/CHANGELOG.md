# Changelog

## 0.0.65 — planned

This coordinated breaking release makes Flow the default server backend while
keeping Axum available as an explicit Cargo selection.

### Breaking changes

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

### Added

- Shared server and router registration, response, middleware, and protocol
  contracts backed by Flow or Axum.
- Flow default dependency graphs without Axum for the default and pure Flow
  opt-in feature sets.

### Migration

See the [backend selection and migration guide](../product-os-router/BACKENDS.md)
for Cargo examples, API replacements, feature selection, rollback, and
qualification commands. The version and release sequence remain subject to the
coordinated release decision.
