# Product OS Router

Shared HTTP route registration for Product OS applications and integrations.
The default combination is `framework-flow` with `pathway-service`. Framework
selection and Flow service selection are separate: use `framework-flow` with
`tower-service` for the Tower-backed Flow service, or select `framework-axum`
for Axum. Select one framework, and select one service when using Flow.

```toml
product-os-router = { version = "0.1.5", default-features = false, features = ["framework-axum"] }
```

The default `pathway-service` executes `ProductOSRouter` as a Pathway
service and registers Pathway services or wrappers with
`add_pathway_service` and `add_pathway_wrapper`. The caller's Pathway context
is passed to Flow's pipeline; deadlines and cancellation require the
configured Pathway controls. `tower-compat` and Tower middleware features
cannot be enabled with `pathway-service`. Select `framework-flow,tower-service`
for the Tower-backed Flow service. `UpgradeHttpLayer` supports the selected
Pathway service; redirects and errors use the same protocol and host rules as
its Tower interface in the separate Tower profile.

The default feature graph contains no Tower packages. Plain `cors`,
`compression`, and `csrf` enable their Pathway wrappers with the Flow backend.
Their Tower-backed alternatives are `tower-cors`, `tower-compression`, and
`tower-csrf`. `pathway-middleware` re-exports Pathway's HTTP middleware
contracts without enabling Tower; `tower-middleware` adds Tower adapters for
those contracts. `tower-service`, `framework-axum`, `tower-compat`, and
`legacy-api` select Tower compatibility; other features may introduce
third-party Tower dependencies.
`backend-adapter` exposes backend types without enabling Tower on its own.
For the Flow performance server, `perf-portable` and `perf-native` select
Pathway dispatch; `tower-perf-portable` and `tower-perf-native` select Tower
dispatch. The `perf-native` backend uses io_uring on Linux and portable I/O
elsewhere.

`pathway-http-body` enables Pathway's HTTP body-scoped concurrency wrapper and
forwards it to Flow when that backend is enabled. With the Flow backend, the
wrapper can be registered via `add_pathway_wrapper`; see Flow's body
concurrency integration example for body conversion and overload handling.

Use `add_pathway_service_for_method` to register a native service for one HTTP
method; `add_pathway_service` registers a wildcard. The [Tower migration map](MIGRATION.md)
describes the compatibility features, registration APIs and readiness differences.

With the Flow backend, `cors` enables `add_cors_wrapper(CorsConfig)`. The
configurable policy handles preflight requests and supports explicit origins,
methods, headers, credentials, exposed headers, and max age.
`compression` enables `add_compression_wrapper(CompressionConfig)` for
streaming negotiated response compression. `csrf` enables
`add_csrf_wrapper(CsrfConfig)`, which sets the encrypted cookie and rejects
unsafe requests with missing or invalid tokens. Their Tower alternatives use
the `tower-` prefix.

With `pathway` enabled, `SourceRateLimitLayer`, `UpgradeHttpLayer`, and the
feature-gated CSRF and Prometheus layers can wrap native services. The source
limiter shares its buckets across clones in the selected profile and trusts only
verified client metadata or the socket peer. For the Axum backend,
`DefaultHeadersLayer` also supports Pathway services and does not overwrite
headers already set by a response. The CSRF wrapper supplies a token; applications
must verify submitted tokens.

## Request diagnostics

Call `router.with_log_trace(trace)` once during setup to attach a
`product_os_log_trace::LogTrace` hook. Request events can include the registered
route pattern at diagnostic detail. Unmatched requests have no pattern.
Response timing ends when headers return and does not confirm body delivery.
Attach the hook before other Flow middleware to observe its early responses.
