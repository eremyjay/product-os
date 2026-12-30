# Backend selection and migration

Product OS Router and Server default to `framework-flow` with
`pathway-service`. Framework and service selection are separate. Select one of
`framework-flow` or `framework-axum`; when using Flow, select one of
`pathway-service` or `tower-service`. The two Flow service features are
mutually exclusive across the resolved Cargo graph.

## Select a backend

For a Pathway service application, use the normal dependency declaration.

```toml
[dependencies]
product-os-server = { version = "0.0.64" }
```

For an Axum application, disable defaults and enable the server capabilities it needs.

```toml
[dependencies]
product-os-server = { version = "0.0.64", default-features = false, features = ["framework-axum", "core", "executor_tokio"] }
```

If an application also depends directly on the router or integration crates, disable their defaults and select the same framework on each. Cargo features are additive. Use `cargo tree -e features -i product-os-router` to locate conflicting edges. The transitional `flow_axum_compat` feature brings Axum into the graph and is outside the pure Flow qualification.

## Rust version requirements

The backend choice does not change the minimum Rust version for the same
feature set. Product OS packages currently have feature-specific MSRV floors:

| Package and selected features | Minimum Rust |
| --- | ---: |
| `product-os-router` with Pathway service or Axum | 1.88 |
| `product-os-server` default `core,executor_tokio` with Pathway service or Axum | 1.88 |
| `product-os-server` with `controller`, `oidc`, `authentication`, `content`, `service_handler`, or a storage feature | 1.94 |
| `product-os-capabilities` with either backend | 1.88 |
| `product-os-command-control`, `product-os-authentication`, `product-os-content`, or `product-os-service-handler` default features | 1.94 |

The 1.88 floor comes from `product-os-request` 0.0.65. Store-backed features
resolve `product-os-store` 0.0.47, which requires Rust 1.94; authentication and
content also enable SQLx 0.9. Cargo reports the selected dependency's MSRV when
an application enables a feature above its compiler's support. Check the
resolved graph after changing feature selection.

## Shared application code

Use `product_os_router::shared` or `product_os_server::shared` for the portable HTTP, handler, extractor and Tower contracts. The router and server expose the same shared registration methods.

```rust
use product_os_router::{shared, ProductOSRouter};

async fn hello(shared::Path(name): shared::Path<String>) -> String {
    format!("Hello, {name}")
}

let mut router = ProductOSRouter::new();
router.add_route("/hello/:name", shared::MethodRouter::new().get(hello));
let service = router.into_shared_service();
```

Use `add_shared_handler` for a single method, `add_shared_service` for an infallible Tower service and `add_shared_middleware` for a Tower layer. Layers receive `shared::Request` and return `shared::Response`. They must translate errors into HTTP responses. Readiness is forwarded to the inner service. Global layers apply to routes registered before and after the layer.

Custom extractors implement `shared::FromRequestParts` or `shared::FromRequest`. Custom responses implement `shared::IntoResponse`. Use `shared::State`, `shared::Path`, `shared::Query` and `shared::Json` for portable extraction. `shared::Form` is available with the `form` feature. `shared::Multipart` is available with the opt-in `multipart` feature and streams fields through `next_field`, `chunk`, `bytes` and `text`; it enforces a 2 MiB stream and per-field limit. `shared::Extension` and `Option<shared::Extension<T>>` read required and optional request extensions. `shared::ConnectInfo`, `shared::ClientAddr`, `shared::RequestId` and `shared::TraceContext` expose portable request metadata. `shared::TypedHeader<T>` requires the opt-in `extract_headers` feature, and `shared::Validated<T>` requires `validation`. JSON, form and byte collection use the shared 2 MiB body limit. With the `ws` feature, `add_shared_ws_handler` accepts a callback over `shared::WebSocket` and application state. Use `shared::WebSocketUpgrade::protocols` to select a subprotocol, and `shared::Message::Close`/`shared::CloseFrame` to preserve close codes and reasons. Both transports currently enforce the same default limits: 64 MiB per message and 16 MiB per frame. The shared API does not yet expose limit overrides. The fixture tests rejection and close-frame conversion on both backends.

Bodies are one-shot. Replace `BodyBytes::clone()` with `try_clone()` when replay is optional and handle `None` for streaming or opaque bodies. Move a body when replay is required by ownership. The adapters preserve data frames and trailers.

The main `add_get`, `add_post`, `add_handler`, `add_route`, `set_fallback`, `add_ws_handler` and `add_middleware` methods now use portable contracts. Import extractors, response types and method routers from `shared`. The `add_shared_*` methods remain available as aliases for migration.

For breaking extractor migrations, replace Axum `Path`, `Query`, `State`, `Json` and `Form` imports with `shared` imports and implement custom extractors using `shared::FromRequestParts` or `shared::FromRequest`. Replace missing/optional extension handling with `shared::Extension<T>` or `Option<shared::Extension<T>>`; use `shared::ConnectInfo` and `shared::ClientAddr` for accepted peer metadata. Replace native typed-header extraction with `shared::TypedHeader<T>` and enable `extract_headers`. Replace native multipart extraction with `shared::Multipart` and enable `multipart`; the portable field object exposes metadata and incremental reads without exposing Axum or multer field types. Use `shared::Validated<T>` with `validation` for validated JSON. Response handlers can use `shared::Redirect`, status/header tuples, `Result` and `Option` with `shared::IntoResponse`.

The portable routing contract covers route registration with `shared::MethodRouter`, method fallbacks with `set_fallback`, and middleware access to the original request URI. It does not currently expose router nesting, router merging, or a matched-path extractor. The Product OS router/server consumer inventory found no required use of those APIs; backend-native router composition is outside the portable contract.

Axum root-level exports and native server registration methods require the explicit `legacy-api` feature. Prefer `shared` for new code. Applications retaining native extractors or layers can enable `legacy-api`, import native types from `legacy` and use the corresponding `add_backend_*` or `set_backend_*` methods. The router's `backend-adapter` feature exposes native types and registration methods for transport integrations. Raw Axum router conversion also requires that adapter feature. The server enables its router transport adapter internally and exposes transport types in its `backend` module.

For example, change `add_get(path, handler)` with an Axum `Path` extractor to use `shared::Path` in the handler. Change a native `MethodRouter` to `shared::MethodRouter` and native upgrade extractors to `shared::WebSocketUpgrade`. For a temporary native integration, use `add_backend_get`, `add_backend_route` or `add_backend_ws_handler` with the adapter enabled. Cargo features are additive, so an enabled legacy feature affects the resolved graph.

## Middleware and security behavior

Global middleware layers run in registration order on the request path and unwind in reverse order on the response path. The first registered layer is outermost. A layer may short-circuit; outer layers still receive its response, while inner layers and the route handler do not run. Layers are composed when the router is finalized by `get_router` or `into_service`; a built service is a snapshot and does not observe later router mutations.

Router-wide layers cover registered routes, fallbacks, generated 404 and 405 responses, and CORS preflight handling. Errors rejected before router dispatch, such as malformed HTTP, header admission, and configured request-size rejections, are transport responses and do not pass through application middleware. The server returns generic empty error responses at those transport boundaries.

The built-in CORS helpers use one fixed wildcard policy: any origin, method, and request header, with credentials disabled. They do not expose a configurable policy, so there are no CORS policy values to validate. Applications needing origin restrictions or credentialed requests must install an explicitly configured Tower CORS layer instead of the wildcard helper.

Tower middleware and services must be polled ready before a request is called. The Flow adapter shares readiness state across router clones, releases its readiness lock before awaiting response work, and permits concurrent requests after readiness. Axum route-service readiness failures and middleware/service failures are converted to a generic 500 response; internal error text is not returned to clients. Server security headers wrap routed success, error, fallback, and upgrade responses. HSTS is emitted only when the server is configured for secure connections. Authentication source limits use `VerifiedClientIp` when the trusted host supplies it, otherwise the accepted socket peer; forwarding headers are ignored, and requests without peer information share a bounded fallback budget.

## Optional features and security

Controller, OIDC, authentication, content, service handling, Vercel, CSRF and protocol extensions are opt-in. Enable only the features needed by the application. Controller and integration features forward the selected backend.

Prometheus metrics are also opt-in through the `prometheus` feature. Both
backends expose `shared::observability::MetricsLayer` and `metrics_handler`.
Request counts use only method and status labels, duration histograms use only
method, and paths and query strings are never metric labels. The
`http_active_requests` gauge counts in-flight service requests rather than
transport connections.

The `sse` feature exposes the portable `shared::{Event, KeepAlive, Sse}` API.
Both backends accept pinned event streams and use the same event framing and
keep-alive behavior.

Use `add_shared_ws_handler` for portable TCP and HTTP/3 upgrades. The legacy `WebSocketUpgrade` and `Http3WebSocketUpgrade` APIs remain available for existing applications. SSE accepts streams that need pinning on both backends. The `debug` handler macro remains Axum-specific. Select it with `default-features = false` and `framework-axum`.

When embedding `product-os-mcp` with defaults disabled, select its framework and service features alongside its `http` and integration features. Its default feature set selects Flow with Pathway service execution.

With the Flow Pathway service, `csrf` enables `CsrfWrapper`. It provides a `CsrfToken` extension, sets its authenticated encrypted cookie on responses, and rejects unsafe requests with 403 unless the submitted `x-csrf-token` verifies against that cookie. For multiple replicas, configure the same persistent `CsrfConfig::from_keys` keys on each instance and require secure cookies for HTTPS. The server's automatic configuration generates keys per instance; register `CsrfWrapper` with shared keys when replicas need a common key. Tower profiles use `tower-csrf`.

## Rollback and qualification

Select `framework-axum` with default features disabled to use Axum. Keep application code on the shared API. Run `public/product-os-server/scripts/qualify-backends.sh` from the repository checkout to check the feature graph, release builds, shared contracts, local protocol suites, SQLite integrations and the Vercel adapter. The script records logs in a temporary directory and requires local socket access. External storage, deployed Vercel, HTTP/3 interoperability and production performance still require their own qualification.
