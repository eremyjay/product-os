# Changelog

## 0.0.53 — planned

This release makes the Product OS shared routing contract the canonical
application API and selects Flow by default.

### Breaking changes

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

### Added

- Shared method routing, extractor and response contracts, Tower middleware,
  streaming body preservation, portable WebSocket and SSE APIs, and opt-in
  request body limits.
- Flow-native route handling with no Axum package in the default or pure Flow
  normal/build dependency graph.

### Migration

See [BACKENDS.md](BACKENDS.md) for backend selection, feature forwarding,
portable APIs, and migration examples. The Axum selection is the Cargo-only
rollback path during rollout.
