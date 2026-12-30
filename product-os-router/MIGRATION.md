# Migrating Router services and middleware

The default configuration selects `framework-flow` with `pathway-service` and
without Tower compatibility APIs. To use the Tower-backed Flow service, disable
defaults and select `framework-flow,tower-service`. To use Axum, select
`framework-axum`. Framework and Flow service selection are separate feature
axes, and `pathway-service` and `tower-service` cannot be selected together.
The Axum framework remains a Tower boundary.

`pathway-service` selects Pathway execution. `tower-service` and
`framework-axum` enable Router's Tower compatibility. The `tower-compat`
feature is an implementation feature selected by those Tower-backed profiles;
it cannot be combined with `pathway-service` or the `pathway` feature.
The `backend-adapter` feature exposes backend-specific types but does not itself
enable Tower. With `framework-flow,pathway-service`, the plain `cors`,
`compression`, and `csrf` features enable Pathway wrappers. Their Tower-backed
alternatives are `tower-cors`, `tower-compression`, and `tower-csrf`; Tower
middleware uses `tower-middleware`. These features cannot be combined with the
Pathway service profile.

`pathway-middleware` enables and re-exports Pathway's shared HTTP middleware
contracts without enabling Tower. `tower-middleware` adds the Router adapters
that implement those contracts as Tower services.

## Tower symbols

These Router root re-exports are available with `tower-compat`; the `backend`
module also re-exports them when `backend-adapter` is enabled. They are retained
compatibility APIs and have no announced deprecation date.

| Tower symbol | Native direction or retained boundary |
| --- | --- |
| `Service` | Implement `pathway::Service`; `execute` receives a `RequestContext`. It has no Tower readiness reservation. |
| `Layer` | Implement `pathway::ServiceWrapper`; it wraps a native service. |
| `service_fn` | Use `pathway::service_fn`, or `service_fn_with_context` when the handler needs context. |
| `ServiceFn` | Use the type returned by `pathway::service_fn` (`FnService`); bounds differ. |
| `ServiceBuilder` | Use `pathway::ServiceBuilder`; verify wrapper order and error types when migrating. |
| `ServiceExt` | Call `pathway::Service::execute` with a context; admission and deadline controls are explicit. There is no blanket replacement for every Tower extension method. |
| `MakeService` | Retain at a Tower transport boundary; there is no direct Pathway make-service equivalent. |
| `MakeConnection` | Retain at a Tower transport boundary; there is no direct Pathway connection factory equivalent. |
| `Shared` | Retain for Tower make-service integration; share a native service explicitly where appropriate. |
| `SharedFuture` | Retain for Tower make-service integration; there is no corresponding public Pathway future. |
| `AsService` | Retain for Tower make-service integration; no direct native equivalent is provided. |
| `IntoService` | Retain for Tower make-service integration; no direct native equivalent is provided. |

`shared::MapRequestLayer`, `shared::extension_layer`, and the backend
`extension_layer` remain Tower APIs. For a fixed extension use
`ProductOSRouter::add_extension`; for a native request transformation use
`pathway::map_request` with `add_pathway_wrapper`. `shared::PortableLayer`
and the hidden `shared::NativeService`, `shared::NativeLayer`, and
`shared::NativeMiddleware` types support the existing Tower facade; they are not
Pathway wrapper types.

## Registration and execution

| Existing API | Pathway service API or retained Tower boundary |
| --- | --- |
| `ProductOSRouter::into_service`, `into_shared_service`, and its Tower `Service` implementation | Execute the Flow-backed router with `pathway::Service::execute(&router, request, &context)`. Axum integrations should retain their Tower boundary. |
| `add_shared_service(path, method, service)` | Use `add_pathway_service_for_method(path, method, service, context_factory)`. Unlike `add_pathway_service`, this preserves method-specific registration. |
| `add_middleware`, `add_shared_middleware`, `add_backend_middleware` | Use `add_pathway_wrapper` with a native wrapper. Existing portable and backend Tower layer bounds do not become native bounds automatically. |
| `add_extension` and Tower extension layers | `add_extension` works with the Flow backend in both configurations. `pathway::map_request` can implement request-specific transformations. |
| Flow `from_fn`, `from_fn_with_state`, and `Next` | Flow's function wrappers support the selected service profile. Install native wrappers with `add_pathway_wrapper`; Axum types remain Axum/Tower-specific. |
| Flow `NextService` | Select the Pathway or Tower implementation in its matching profile. Router's native wrapper registration uses Flow's `PathwayNext` continuation. |
| `UpgradeHttpLayer` and `dual_protocol::UpgradeHttp` | Both implement native Pathway interfaces when `pathway` is enabled. Tower's `UpgradeHttpFuture` remains a compatibility type; native execution returns `PathwayUpgradeFuture`. |
| `SourceRateLimitLayer`, `DefaultHeadersLayer`, `CsrfWrapper`, `shared::observability::MetricsLayer` | These support Pathway wrappers under their documented backend and feature gates. `CsrfWrapper` issues an encrypted cookie and rejects unsafe requests with invalid tokens. |
| CORS middleware | `cors` provides configurable Pathway CORS through `add_cors_wrapper(CorsConfig)`. `tower-cors` selects Tower CORS. |
| Compression middleware | `compression` provides streaming Pathway compression through `add_compression_wrapper(CompressionConfig)`. `tower-compression` selects Tower compression. |

`add_pathway_service_for_method` follows Flow's normal method routing, including
HEAD handling and method-not-allowed responses. Use `Method::ANY` or
`add_pathway_service` for a wildcard. The service is shared across requests;
its factory is used only when the caller or an earlier native wrapper has not
already supplied a Pathway context. Context deadlines and cancellation need an
enforcing wrapper or service.

```rust
use product_os_router::{
    pathway::{service_fn, RequestContext}, Body, Method, ProductOSRouter, Request, Response,
};
use std::convert::Infallible;

let mut router = ProductOSRouter::new();
router.add_pathway_service_for_method(
    "/items/:id",
    Method::GET,
    service_fn(|_: Request<Body>| async {
        Ok::<_, Infallible>(Response::new(Body::from("item")))
    }),
    |_: &Request<Body>| RequestContext::new(),
);
```

To use Router's Tower-backed Flow integration, enable `tower-service`
and continue using the Tower registration methods. No Tower-facing Router
symbol above is currently marked deprecated by this migration.
