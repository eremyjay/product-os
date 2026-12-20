# Flow separation

## Status tracker

| Phase | Deliverable | Status | Evidence |
| --- | --- | --- | --- |
| 1 | Audit dependencies, APIs and qualification coverage | Complete | Ownership and migration inventory recorded |
| 2 | Create public `product-os-flow` | Complete | Native routing, extractors, middleware and performance modules compile in release mode |
| 3 | Separate shared contracts | Complete | Portable registration lives in `product-os-routing`; transport lifecycle lives in `product-os-server-core` |
| 4 | Move HTTP, HTTPS and WebSocket serving | Complete | Standalone Flow server and shared lifecycle compile; standalone HTTP test passed |
| 5 | Remove Flow from `product-os-router` | Complete | Router exposes Axum only |
| 6 | Update `product-os-server` | Complete | Server dispatches to native Flow or Axum transport |
| 7 | Migrate in-tree consumers | Complete | Affected public crates and representative private consumers compile in release mode; 48 locked dependency graphs resolve |
| 8 | Qualify, benchmark and document | Complete | Both backend qualification and contract scripts passed, along with routing benchmarks and Linux native tests |

## Phase gates

1. Inventory native routing, shared extractors, listener lifecycle, feature
   forwarding, integration manifests, tests and benchmarks.
2. Move the native router, handler traits, extractors, middleware, performance
   backends and their tests into Flow. Require a standalone release build.
3. Give portable controller registration and shared transport observation
   single owners. Keep native extractor traits in their respective backends.
4. Move HTTP, TLS and WebSocket listeners to Flow. Verify readiness, shutdown,
   streaming, upgrade handling and bind failures.
5. Remove Flow dependencies and implementation from the Axum router. Inspect
   the normal and build dependency trees in both directions.
6. Update server dispatch, HTTP/3 coordination and serverless adapters to use
   the selected native backend. Verify both feature selections.
7. Migrate public and private integrations and application manifests. Exercise
   the portable contract under each backend and check representative consumers.
8. Run release-mode protocol, lifecycle and security tests. Run routing
   benchmarks and qualify the Linux native backend on Linux. Keep the
   qualification scripts and CI aligned with the new crate boundaries.

## Acceptance criteria

| Phase | Verification |
| --- | --- |
| 1 | Inventory the original router and server modules, feature flags, tests, benchmarks and downstream manifests. Assign an owner to each. |
| 2 | Build `product-os-flow` independently in release mode. Verify native routing, extraction, middleware and performance tests. |
| 3 | Exercise the same portable handler contract with Flow and Axum. Verify transport lifecycle tests against the shared core. |
| 4 | Run standalone HTTP, TLS and WebSocket tests, including bind errors, cancellation and graceful shutdown. |
| 5 | Inspect normal and build dependency trees. Flow must exclude router and server, and the Axum router must exclude Flow. |
| 6 | Run server checks and protocol tests with each backend, including HTTP/3 and serverless adapters. Reject conflicting backend features. |
| 7 | Update direct imports, feature forwarding, version requirements, local patches and lockfiles. Check affected public crates and representative private consumers in release mode. |
| 8 | Run the qualification scripts, benchmark smoke tests and Linux native backend tests. Record the release order and migration instructions. |

## Boundaries

- `product-os-flow` owns the native Flow router, extractors, middleware and HTTP/HTTPS/WebSocket serving. Its production dependency graph excludes router and server.
- `product-os-router` exposes Axum routing. Native Axum applications can use it directly.
- `product-os-routing` provides the portable registration interface used by controllers and integrations. Select exactly one backend.
- `product-os-server-core` owns shared shutdown, connection tracking, TLS configuration and transport observation.
- `product-os-server` owns application configuration, controller integration and HTTP/3 coordination. It calls the native Flow listeners when Flow is selected.

## Ownership map

| Area | Owner |
| --- | --- |
| Native routing, handlers and extractors | `product-os-flow/src/flow_impl` |
| Flow CORS, CSRF and tracing | `product-os-flow/src` |
| Flow HTTP, HTTPS and WebSocket listeners | `product-os-flow/src/flow_*.rs` |
| Axum framework exports | `product-os-router` |
| Portable handlers, registration and backend adapters | `product-os-routing/src` |
| Listener acceptance, TLS configuration, connection tracking and body observation | `product-os-server-core/src` |
| Application dispatch, HTTP/3 and serverless integration | `product-os-server/src` |

Flow depends on neither the portable facade nor the application server.
The portable facade selects one native backend. The server coordinates the
selected backend and shared transport components.

## Migration

Breaking changes are intentional. Change imports of the former portable router
API to `product_os_routing` and use version 0.1 of the routing and server crates.
For native Flow applications, depend on `product-os-flow` and use
`product_os_flow::Router` and `product_os_flow::server` directly. For native
Axum applications, use `product_os_router`.

Disable default features when selecting `framework_axum`. The portable facade
and server reject simultaneous Flow and Axum selection. Native extractor and
handler traits belong to their respective backend. Update custom implementations
when switching between native and portable registration.

## Choosing an API

Use `product-os-flow` for native Flow handlers and `product_os_flow::server`
for standalone listeners. Use `product-os-router` for Axum exports. Use
`product_os_routing::shared` for portable extractors, handlers and method
routers, and `product_os_routing::ProductOSRouter` for portable registration.
Native method routers belong with native registration methods. Portable method
routers belong with `add_route`.

The migration changes public types and dependency versions. Update producers
and consumers together. The new router crate does not provide the old Flow
API. Workspace patches resolve unpublished versions during development.

## Qualification

Run `scripts/qualify-contract.sh` and `scripts/qualify-backends.sh` from
`product-os-server`. They use Cargo's release profile. The contract fixture
exercises portable handlers under both backends and checks feature conflicts.
The backend script checks standalone dependency direction, Flow and shared-core
tests, server protocols and integrations. Loopback tests require socket access.

Flow benchmarks live in `product-os-flow/benches`. Server transport profiles
remain in `product-os-server/benches`. Run benchmark smoke tests with
`cargo bench --profile release --manifest-path product-os-flow/Cargo.toml --bench routing_candidates`
from the public directory. Linux-specific performance backends require Linux.

The HTTP/3 suite runs serially because parallel execution produced an
intermittent failure during qualification. Its local throughput probe remains
ignored by default. Release checks also covered browser, collaboration and
runner integrations with both backends.

## Release order

All 22 versions below were published from merge commit `e7fd5be` and
verified on the crates.io index. The rows show the dependency release order.
Local patches are excluded from published packages.

| Order | Crates |
| --- | --- |
| 1 | `product-os-router 0.1.0`, `product-os-server-core 0.1.0` |
| 2 | `product-os-flow 0.0.1` |
| 3 | `product-os-routing 0.1.0` |
| 4 | `product-os-capabilities 0.0.40`, `product-os-relay 0.0.9` |
| 5 | `product-os-command-control 0.0.41`, `product-os-connector 0.0.38`, `product-os-oauth-oidc 0.0.33`, `product-os-print-server 0.0.11`, `product-os-relay-client 0.0.9` |
| 6 | `product-os-authentication 0.0.18`, `product-os-content 0.0.17`, `product-os-service-handler 0.0.24` |
| 7 | `product-os-content-setup 0.0.13`, `product-os-server 0.1.0` |
| 8 | `product-os-mcp 0.0.10`, `product-os-model-sandbox 0.3.0`, `product-os-proxy 0.0.28` |
| 9 | `product-os-browser 0.0.47`, `product-os-code-fixer 0.0.6` |
| 10 | `product-os-crawler 0.0.24` |

## Local performance comparison

Three release-profile runs compared the original Flow implementation at
`937501e` with the separated implementation on the same machine. Median
persistent HTTP/1 throughput increased by 38–67% across static and parameter
routes at concurrency 1 and 8. Process allocations per request were unchanged.
Median radix-tree lookup time decreased by 24–30% across the tested sizes.
These loopback measurements depend on hardware and system load.

Reproduce the HTTP workload with `BENCH_ITERATIONS=3000 cargo bench --profile release
--manifest-path product-os-server/Cargo.toml --no-default-features --features
framework_flow,core,executor_tokio --bench http_profile` from the repository root.
