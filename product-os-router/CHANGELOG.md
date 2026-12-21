# Changelog

## 0.1.2

- Consolidate the shared routing API in `product-os-router`.
- Select Flow by default or enable `framework_axum` with defaults disabled.
- Migrate imports from `product_os_routing` to `product_os_router`.

## 0.1.0

- Separate native Flow routing and serving into `product-os-flow`.
- Move portable routing contracts to `product-os-router` and shared transport
  lifecycle into `product-os-server-core`.
- Coordinate breaking API and dependency changes across integrations.

See the [migration guide](../product-os-router/BACKENDS.md).
