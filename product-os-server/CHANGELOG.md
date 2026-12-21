# Changelog

## 0.1.2

- Forward Flow compiled routes and borrowed captures. Prepare the route index before serving when enabled.

## 0.0.66

Move shared transport and Flow listeners into the server crate. Flow listener APIs are now available from `product_os_server`.

## 0.1.0

- Separate native Flow routing and serving into `product-os-flow`.
- Move portable routing contracts to `product-os-routing` and shared transport
  lifecycle into `product-os-server-core`.
- Coordinate breaking API and dependency changes across integrations.

See the [migration guide](../product-os-routing/BACKENDS.md).
