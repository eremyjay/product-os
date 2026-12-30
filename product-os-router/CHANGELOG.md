# Changelog

## 0.1.2

- Consolidate the shared routing API in `product-os-router`.
- Select Flow by default or enable `framework_axum` with defaults disabled.
- Migrate imports from `product_os_routing` to `product_os_router`.

## 0.1.0

- The minimum Rust version is 1.88, matching the selected `product-os-request`
  dependency used by both backend configurations.
- Axum-specific root exports are no longer part of the portable API. Existing
  code that needs native Axum extractors or router conversion must opt into
  `legacy-api` or `backend-adapter`; these features intentionally bring Axum
  into the dependency graph.
- Axum applications must disable defaults and select `framework-axum`.
  Select the same framework feature on every Product OS router, server, and
  integration dependency in the resolved Cargo graph.
- Flow defaults to `framework-flow` with `pathway-service`. Select
  `framework-flow,tower-service` for Tower-backed Flow execution. The former
  `framework_flow` and `native-flow` Router feature aliases were removed.
- Request bodies are one-shot. Replace `BodyBytes::clone()` with
  `BodyBytes::try_clone()` and handle `None` when a body is streaming or
  otherwise opaque.
- Shared source should use `product_os_router::shared` for extractors,
  responses, method routers, and middleware. Native Axum APIs remain available
  only through the explicit adapter surface.

See the [migration guide](../product-os-router/BACKENDS.md).
