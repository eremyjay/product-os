# Migrating to Product OS Pathway

Product OS Pathway is the native service and wrapper interface used by Flow,
Router, and Server. Its core is protocol independent. The optional `middleware`
feature provides shared HTTP request/response middleware contracts without
adding Tower; it does not replace Tokio, Hyper, Axum, or protocol-specific
middleware owned by other crates.

## Choose a feature profile

| Use | Cargo feature selection |
| --- | --- |
| Protocol-independent service primitives | `product-os-pathway` defaults; no runtime or Tower dependency is enabled by default |
| Tokio timers and spawning | `product-os-pathway` with `tokio-runtime` |
| HTTP body scoped admission | `product-os-pathway` with `http-body` |
| Product OS HTTP middleware contracts | `product-os-pathway` with `middleware` |
| Tower interoperability | `product-os-pathway` with `tower-compat` |
| Flow with Pathway service execution | `product-os-server` with `default-features = false` and `framework-flow,pathway-service,core,executor_tokio` |
| Flow with Tower service execution | `product-os-server` with `default-features = false` and `framework-flow,tower-service,core,executor_tokio` |
| Axum integration | `product-os-server` with `default-features = false` and `framework-axum,core,executor_tokio` |

Select one Router or Server framework per build. Flow also requires exactly one
service selection. Server integration features
such as Store or controller backends may have a higher Rust version requirement
than the base Flow/Axum profiles; see the Server README and feature table.

## Service and wrapper changes

Pathway's wrapper API uses wrapper terminology throughout. Replace
`Layer<S>` with `ServiceWrapper<S>`, `.layer(inner)` with `.wrap(inner)`,
`Stack` with `WrapperStack`, and `layer_fn` with `wrapper_fn`. Pathway's
`*Layer` types are now named `*Wrapper`. Flow and Router registration uses
`add_pathway_wrapper`; `MethodRouter::pathway_layer` is now
`MethodRouter::pathway_wrapper`. Tower's own `Layer` trait and `.layer(...)`
methods keep their Tower names at compatibility boundaries.

Implement `product_os_pathway::Service<Request>` for native request handling.
Its `execute` method receives a `RequestContext` and returns the service result;
there is no `poll_ready` reservation. Put explicit waiting or rejecting
admission in `ConcurrencyLimit`, `ConcurrencyWrapper`, or an integration policy.
Use `ServiceBuilder` to compose native wrappers. The first registered wrapper is
outermost for requests, and response/error processing unwinds in reverse.

`service_fn` accepts a request and returns an owned future.
`service_fn_with_context` passes an owned context clone to its function. If a
future must borrow the context, implement `Service` directly. Use `BoxService`
or `SendBoxService` only when a type-erased boundary is needed; the boxed
boundary allocates one future per call.

Deadlines and cancellation are cooperative. A context carries an absolute
deadline but does not enforce it unless the service or a deadline/timeout wrapper
does so. A service-future deadline ends when the response is returned; to keep
admission while a response body streams, enable `http-body` and use
`BodyConcurrencyWrapper` or wrap the body with `Permit::hold_body`. These APIs do
not automatically install an admission limit or a body timeout.

## Existing Tower code

Use `tower-compat` and the adapters under `product_os_pathway::compat::tower`
when a consumer still needs Tower. `FromTower` drives readiness and `call` on
the same shared Tower instance, then releases its driver while the response
future runs. The factory adapter creates one Tower service per call instead;
state and global limits must be shared explicitly. `ToTower` exposes a native
service to Tower with an explicit context factory and immediately-ready Tower
readiness. Adapter ownership, error, sendability, and allocation behavior are
documented in the crate API reference.

For HTTP policies, keep compatibility features where the policy is still
implemented by Tower or tower-http. Current examples include configurable CORS
and compression. Flow's `native-cors` and `native-csrf` are separate native
features, with their documented policy limits. Native CSRF token preparation
does not verify submitted tokens automatically.

## Move an application incrementally

1. Add `product-os-pathway` where application code owns the service policy.
   Start with the default core and add runtime, body, and Tower features only
   where needed.
2. Port one handler or wrapper stack and verify its order, request
   context, error mapping, and cancellation behavior.
3. Select `framework-flow` with `pathway-service` for Pathway service execution,
   or `framework-flow` with `tower-service` for Tower service execution. Select
   `framework-axum` separately when using Axum.
4. In Server, test Flow with `pathway-service`, Flow with `tower-service`, and
   `framework-axum` as separate feature configurations. Preserve Tower adapters
   for middleware that still depends on Tower readiness or tower-http behavior.
5. Keep a streamed response's permit and timeout scope explicit. A disconnect
   drops local body work but does not guarantee that remote work has stopped.

The [`Flow migration guide`](../product-os-flow/MIGRATION.md) maps Flow
registrations, the [`Router migration guide`](../product-os-router/MIGRATION.md)
lists retained Tower symbols and native replacements, and the
[`Server README`](../product-os-server/README.md) documents transport feature
profiles and body lifecycle scope. The `local` and `sendable` examples can be
run with `cargo run --release --example local` and
`cargo run --release --example sendable` from this crate directory.

## Deprecation and removal

No Product OS Pathway API or Tower compatibility API is currently marked
deprecated, and no removal release is scheduled. Existing `tower-compat`,
`framework-flow`, `framework-axum`, `pathway-service`, `tower-service`, and
Tower-backed HTTP policy features remain available under their documented
feature gates. Any future deprecation will
follow verified native parity and a published migration guide, and the API will
remain available for at least one approved minor release before removal. Exact
release versions and any minor or major version increase require the normal
release approval.
