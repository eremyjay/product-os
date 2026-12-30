# Flow migration to Pathway

Flow defaults to Pathway execution. Tower registration is available in a
separate `tower-compat` profile. A build must select one interface.

## Keep the previous Tower configuration

Use this feature selection to retain Flow's Tower APIs without enabling native
Pathway integration:

```toml
product-os-flow = { version = "0.0.9", default-features = false, features = [
    "std", "simd-json", "tower-compat",
] }
```

The plain `cors`, `csrf`, `compression`, `perf-portable`, and `perf-native`
features select Pathway implementations. Tower-backed equivalents use the
`tower-` prefix, such as `tower-cors`, `tower-csrf`, and `tower-compression`.
Do not combine a Pathway service feature or `pathway` with `tower-compat`.

## Move wrapper registrations

| Tower API | Native Pathway API |
| --- | --- |
| `router.add_middleware(layer)` | `router.add_pathway_wrapper(wrapper, context_factory)` |
| `method_router.layer(layer)` | `method_router.pathway_wrapper(wrapper, context_factory)` |
| `router.add_service(path, service)` | `router.add_pathway_service(path, service, context_factory)` |
| `tower::ServiceExt::oneshot(router, request)` | `product_os_pathway::Service::execute(&router, request, &context)` |
| Flow's Tower trait re-exports | `product_os_pathway::ServiceWrapper` / `product_os_pathway::Service` |

Native wrappers receive an explicit Pathway context factory. Downstream
native wrappers inherit the context created by the first Pathway wrapper;
Tower middleware keeps its Tower readiness and context semantics. `PathwayNext`
is the native continuation type for wrappers that need to call the next
service.

Flow's `from_fn` and `Next` types keep their request and continuation shape.
Register a native function wrapper with
`Router::add_pathway_wrapper`.

`extension_layer` remains a Tower compatibility helper. A native `from_fn`
wrapper can insert request extensions directly before calling `Next::run`.

## Tower compatibility surface

`tower-compat` controls Flow's Tower API surface. It retains these root
re-exports: `Layer`, `Service`, `ServiceBuilder`, and `ServiceExt`. It also
enables `Router::add_service`, `add_service_no_state`, `add_middleware`, and
`add_middleware_no_state`; `MethodRouter::layer`; Tower's `Layer` and
`Service` implementations for Flow's `from_fn` middleware; and
`extension_layer`. The `tower-cors`, `tower-csrf`, `tower-compression`, and
`tower-perf-*` features select Tower-backed implementations and enable this
feature. Plain `cors`, `csrf`, `compression`, and `perf-*` select Pathway.

## HTTP policies

`cors` provides configurable CORS through `CorsWrapper` and `CorsConfig`.
Register it with `Router::add_cors_wrapper`; allowed preflights receive 204 and
denied preflights receive 403. `tower-cors` retains the Tower integration.

`csrf` provides `CsrfWrapper`, which issues the encrypted cookie and rejects
unsafe requests without a valid `x-csrf-token`. Use the request's `CsrfToken`
extension to return an authenticity token to the client. `tower-csrf` selects
the Tower service implementation.

`compression` provides streaming response compression with gzip, deflate,
Brotli, and zstd negotiation. `tower-compression` selects the Tower
implementation. `perf-portable` and `perf-native` select Pathway performance
servers; `tower-perf-portable` and `tower-perf-native` select Tower dispatch.

## Roll back a consumer

Consumers can restore Tower registrations by disabling defaults and selecting
`std`, `simd-json`, and `tower-compat` as shown above. Pathway and Tower
profiles build from the same Flow source and are selected independently.
