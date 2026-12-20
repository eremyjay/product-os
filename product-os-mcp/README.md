# Product OS : MCP

[![Crates.io](https://img.shields.io/crates/v/product-os-mcp)](https://crates.io/crates/product-os-mcp)
[![Documentation](https://docs.rs/product-os-mcp/badge.svg)](https://docs.rs/product-os-mcp)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-mcp)

Product OS : MCP provides a server/client framework with module composition, capability registries, protocol routing over [`product-os-jsonrpc`](https://github.com/eremyjay/product-os/tree/main/product-os-jsonrpc), response shaping, governance hooks, and optional Product OS integrations.

## Feature Flags

| Feature | Purpose |
|---------|---------|
| `server` (default) | MCP method router and registries |
| `stdio` (default) | stdio serving via `product-os-jsonrpc` |
| `client` (default) | stdio client helpers and merged tool naming |
| `client-http` | Streamable HTTP client for modern MCP and legacy Streamable HTTP |
| `http` | Modern Streamable HTTP POST `/mcp` mount on `product-os-server` |
| `http-jwt` | HS256 JWT bearer validation via `product-os-security` |
| `http-oidc` | Async OIDC JWKS and RFC 7662 bearer validation |
| `http-product-os-oauth-oidc` | Direct async validation against `product-os-oauth-oidc` persisted access grants |
| `persist-store` | Extension persistence via `product-os-store` file KV backend |
| `configuration` | Optional `product-os-configuration` integration |
| `monitoring` | Optional `product-os-monitoring` integration |
| `openapi`, `request` | Optional Product OS HTTP/OpenAPI helpers |

See [`docs/mcp-support-matrix.md`](https://github.com/eremyjay/product-os/blob/main/product-os-mcp/docs/mcp-support-matrix.md) for supported protocol revisions, transport behavior,
OAuth profiles, MCP Apps behavior, and known gaps.

## Installation

```toml
[dependencies]
product-os-mcp = { version = "0.0.10", features = ["server", "stdio", "client"] }
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-mcp](https://docs.rs/product-os-mcp). The support matrix and examples in this repository describe the supported protocol and transport behavior.

## Usage

Build a server from one or more `McpModule` implementations and serve it over stdio or mount its HTTP routes in Product OS Server. The stdio quick start below shows the baseline setup.

## Overview

The crate composes MCP modules into a registry and routes protocol requests through JSON-RPC. Optional features add HTTP transports, authentication, persistence, OAuth resource discovery, and Product OS service integrations.

## Quick start (stdio)

Baseline tools (`server.health`, `server.version`, docs resources, `server.docs.search`,
`server.explain`) are registered automatically — you do not need to add `BaselineModule`
unless you want to override it.

```rust
use std::sync::Arc;
use product_os_mcp::{ProductOSMcpServer, composition::McpModule};

struct MyModule;

#[async_trait::async_trait]
impl McpModule for MyModule {
    fn manifest(&self) -> product_os_mcp::composition::McpManifest {
        product_os_mcp::composition::McpManifest {
            module_id: "my-service".into(),
            version: "0.1.0".into(),
            dependencies: vec![],
        }
    }
    async fn register(&self, registry: &mut product_os_mcp::registry::McpRegistry) -> product_os_mcp::Result<()> {
        // register tools/resources/prompts
        Ok(())
    }
}

#[tokio::main]
async fn main() -> product_os_mcp::Result<()> {
    let server = ProductOSMcpServer::builder("my-service")
        .instructions("My MCP service.")
        .module(Arc::new(MyModule))
        .build()
        .await?;
    ProductOSMcpServer::from_built(server).serve_stdio().await
}
```

## Restarting a stdio server

On Unix, opt in to the built-in `server.restart` tool with
`ProductOSMcpServerBuilder::enable_stdio_restart_tool()`. A caller must pass
`{"confirmRestart":"restart"}`. The server returns the tool result, flushes
`notifications/tools/list_changed`, then replaces its process with the
executable at the same path while preserving the stdio connection and legacy
initialize context. The replacement reloads the installed binary and
configuration without restarting the MCP client or Codex. In-memory
application state is intentionally rebuilt. The tool is omitted from HTTP
routers and is not registered unless explicitly enabled.

The MCP client must honor `notifications/tools/list_changed` and request a new
`tools/list` for its active connection. If `server.restart` itself is absent
from a cached tool catalog, the host must reload the MCP connection once to
bootstrap the new tool; an MCP server cannot invoke a tool the host has not
exposed.

`tools/list` confirms the server's advertised catalog, not the tools already
loaded into a host conversation. Hosts may cache or limit model-visible tool
metadata independently. After changing tools or instructions, verify both the
server response and the host-visible catalog in a fresh session. Keep shared
server instructions concise and put detailed workflows in skills or
tool-specific descriptions.

## HTTP mount

Enable the `http` feature and register routes on a `ProductOSServer` that carries
[`McpHttpState`](https://github.com/eremyjay/product-os/blob/main/product-os-mcp/src/http/mod.rs):

```rust
use product_os_mcp::http::{register_routes, HttpMountConfig, McpHttpState};
use product_os_server::ProductOSServer;

let built = ProductOSMcpServer::builder("my-service").build().await?;
let mut mount = HttpMountConfig::default();
mount.bearer_token = Some("local-dev-token".into());
let state = McpHttpState::new(ProductOSMcpServer::from_built(built), mount.clone());
let mut server = ProductOSServer::new_with_state(state);
register_routes(&mut server, &mount);
```

Routes: `POST /mcp` (modern Streamable HTTP), `GET /mcp/events` (Product OS compatibility event stream),
`GET /healthz`, `GET /readyz`, `GET /version`, and `GET /build`. The standard MCP endpoint is POST-only;
`GET /mcp` returns `405 Method Not Allowed`. It validates the protocol metadata and routing headers,
returns a direct JSON-RPC response, and uses `202 Accepted` with an empty body for accepted notifications.
It does not wrap MCP responses in a Product OS envelope. `GET /mcp/events` remains a separate Product OS
compatibility route and is not the modern MCP notification subscription mechanism.

`POST /mcp` and `GET /mcp/events` enforce `HttpMountConfig::allowed_origins` when an `Origin` header is present and
`HttpMountConfig::bearer_token` when configured. Override auth with
[`McpHttpAuthorizer`](https://github.com/eremyjay/product-os/blob/main/product-os-mcp/src/http/auth.rs) via [`McpHttpState::with_authorizer`] — chain static bearer tokens,
[`JwtHs256Authorizer`] (`http-jwt`), [`OidcJwksAuthorizer`] (`http-oidc`), or
[`ProductOSOIDCAuthorizer`] (`http-product-os-oauth-oidc`). OAuth resource metadata can be attached to the mount; the
metadata URL is served without authentication and missing/invalid tokens receive a `401` Bearer challenge. Configuring
metadata while keeping the default authorizer fails closed. Verified OIDC claims, issuer, audience, expiry, principal,
and scopes are propagated to `McpRequestContext`. Scope requirements can be assigned to tools, resources, and prompts;
HTTP requests with insufficient scopes receive a `403` `insufficient_scope` challenge before invocation. When pending server notifications exist on
`POST /mcp`, they remain available through Product OS notification-drain extensions rather than being added to the
JSON-RPC response envelope.

## MCP Apps UI resources

`product-os-mcp` can register portable MCP Apps resources using the stable `io.modelcontextprotocol/ui` extension.
The server advertises `_meta.ui.resourceUri` on a linked tool and reports its UI extension through `server/discover`.
It serves the view from `resources/read` with MIME type
`text/html;profile=mcp-app`, and preserves `_meta.ui` settings such as CSP origins, iframe permissions, domain, and
border preference. Tool results should include readable `content`, optional UI-oriented `structuredContent`, and
non-model-facing `_meta` when useful. Clients that do not advertise the UI extension receive the normal tool and
result fallback without the MCP Apps linkage.
Tools marked `visibility: ["app"]` are omitted from their model-facing list and rejected if called by a client that
did not advertise MCP Apps support. This check is a compatibility filter, not an authorization boundary: a client
can claim the capability. Hosts must mediate app-to-server tool calls and enforce the app-only visibility policy.

```rust
use product_os_mcp::protocol::apps::{
    McpAppsResource, McpAppsResourceUiMetadata, McpAppsToolUiMetadata,
};

registry.register_mcp_app_resource(
    McpAppsResource::new(
        "ui://example/weather/summary",
        "Weather summary",
        "<!doctype html><html><body><main id=\"app\"></main></body></html>",
    )
    .with_ui_metadata(McpAppsResourceUiMetadata::default()),
)?;
registry.register_tool_with_mcp_app_ui(
    registered_weather_tool,
    McpAppsToolUiMetadata::new("ui://example/weather/summary"),
)?;
```

Leave CSP origin lists empty and omit iframe permissions and `domain` unless the view has a specific need. Add only
the origins required by the view to `connect_domains`, `resource_domains`, or `frame_domains`; the host still applies
its own sandbox and policy. Permission and dedicated-origin requests are hints for the host to evaluate, not grants.
The `domain` value is intentionally host-defined by the MCP Apps standard and should be set only with the target
host's documented format.

The UI protocol includes the host-to-view JSON-RPC bridge over `postMessage` and requires a sandboxed iframe.
That bridge is part of the MCP Apps standard; the `@modelcontextprotocol/ext-apps` `AppBridge` class is an SDK
implementation of the host side. A host must implement the sandbox, lifecycle, message proxying, tool visibility,
and CSP enforcement. This crate is an MCP server/client library and does not render remote views or provide a browser
host. Its child-server federation keeps linked UI resources readable and rewrites their `ui://` URIs safely.

### Portable SDK reference app

`examples/mcp-app` contains a small view built with the official `@modelcontextprotocol/ext-apps` `App` SDK and a
Rust server example using this crate's registration API. The view demonstrates initial and partial tool input,
structured tool results, host theme/context updates, an app-only tool call, model-context updates, host-mediated
chat messages and external links, file downloads, display-mode requests, teardown, errors, and SDK-managed resize
notifications. It checks advertised host capabilities before showing optional actions and handles denied requests.
Vite bundles the SDK and styles into one HTML resource; the view makes no CDN requests and declares no external
origins or iframe permissions.

From `product-os-mcp`, build the view and start the stdio server:

```sh
npm --prefix examples/mcp-app ci
npm --prefix examples/mcp-app run build
cargo run --release --example mcp_apps_reference
```

The example is transport-independent at the app protocol layer. Connect it to any compatible host using the host's
normal MCP stdio configuration. `get_weather` is visible to both the model and app; `refresh_weather` is declared
with standard MCP Apps `visibility: ["app"]` metadata. The result keeps a readable text fallback and separately
provides `structuredContent` for the view. The static example data is illustrative and has no external API calls.

For modern MCP requests, protocol version and client capabilities travel in each request's `_meta`; the legacy
`initialize` handshake remains available on stdio for older protocol versions. The modern HTTP mount targets the
stateless `2026-07-28` revision. It currently returns request-scoped JSON responses and does not implement the
optional long-lived `subscriptions/listen` notification stream.

### Client list pagination

The stdio `McpClientSession` and Streamable HTTP `McpStreamableHttpClientSession` aggregate all pages for
`tools/list`, `resources/list`, and `prompts/list` in their `list_*` methods. Each session also exposes a `*_page`
method for callers that want to manage cursors directly. Aggregation rejects malformed or repeated cursors and
stops after 256 pages or 64 MiB of serialized page data.

### OAuth resource discovery

Applications that expose a protected remote resource configure
[`oauth_metadata::ProtectedResourceMetadata`](https://github.com/eremyjay/product-os/blob/main/product-os-mcp/src/oauth_metadata.rs) on the HTTP mount. `register_routes` publishes
the RFC 9728 document at the derived well-known path and automatically uses the same canonical resource URI in
`WWW-Authenticate` challenges. Metadata remains opt-in; stdio and unauthenticated HTTP mounts are unchanged.

```rust
use product_os_mcp::{
    http::{HttpMountConfig, McpHttpState, ProductOSOIDCAuthorizer},
    oauth_metadata::ProtectedResourceMetadata,
    ProductOSMcpServer,
};
use product_os_oauth_oidc::ProductOSOIDCServer;
use std::sync::Arc;

fn resource_discovery_example(
    oidc_server: Arc<ProductOSOIDCServer>,
    mcp_server: ProductOSMcpServer,
) -> Result<(), Box<dyn std::error::Error>> {
    let resource = "https://service.example/mcp";
    let issuer_url = "https://login.example";
    let metadata = ProtectedResourceMetadata::new(resource, vec![issuer_url.to_string()])?
    .with_scopes(["events:read"])
    .with_resource_name("Example MCP")
    .with_resource_documentation("https://service.example/integrations/mcp")?;

    let metadata_url = metadata.metadata_url()?;
    let mount = HttpMountConfig::default().with_protected_resource_metadata(metadata)?;
    let auth = ProductOSOIDCAuthorizer::new(oidc_server)
        .with_audience(resource)
        .with_issuer(issuer_url);
    let state = McpHttpState::new(mcp_server, mount.clone())
        .with_authorizer(Arc::new(auth));

    let _ = (state, metadata_url);
    Ok(())
}
```

The in-process `ProductOSOIDCAuthorizer` validates access tokens against the issuer's persisted, unexpired grant and
returns the associated subject, client, audience, expiry, and scopes. For a separately deployed issuer, use
`OidcIntrospectionAuthorizer` with its RFC 7662 endpoint and a confidential resource-server client:

```rust
use product_os_mcp::http::OidcIntrospectionAuthorizer;

let auth = OidcIntrospectionAuthorizer::new(
    "https://login.example/introspect",
    "mcp-resource-server",
    std::env::var("MCP_INTROSPECTION_CLIENT_SECRET")?,
)
.with_audience("https://service.example/mcp")
.with_issuer("https://login.example");
```

The verifier uses bounded asynchronous requests, rejects redirects and non-HTTPS remote endpoints, and accepts
`client_secret_basic` by default (`with_client_secret_post` is also available). The issuer signs tokens with a configured
ML-DSA-65 key and publishes its Product OS key profile at its JWKS endpoint; this in-process verifier checks the persisted grant
and does not need public-key parsing. Require `ToolAnnotations.required_scopes` (or the registry resource/prompt
scope APIs) for operations that need finer-grained permissions.

For the resource `https://service.example/mcp`, the metadata URL is
`https://service.example/.well-known/oauth-protected-resource/mcp`.

## Runtime extension base binary

`product-os-mcp-base` serves the baseline MCP surface plus startup-loaded extension
manifests:

```bash
cargo run --release --bin product-os-mcp-base -- --config tests/fixtures/mcp-base.config.json
```

Use it when non-Rust code should extend the Product OS MCP base without linking to
Rust. Extension manifests can mount docs/resources, add static prompts, call process
or HTTP handlers, and federate child MCP servers with `mcp__<server>__<tool>` names.

See [`docs/extensions.md`](https://github.com/eremyjay/product-os/blob/main/product-os-mcp/docs/extensions.md) for the manifest schema, handler
protocols, Cursor setup, examples, and regression test expectations.

- **TypeScript example** (process + mcpChild): [`examples/typescript-extension`](https://github.com/eremyjay/product-os/tree/main/product-os-mcp/examples/typescript-extension)
- **Process handler helper** (`@product-os/mcp-process-handler`): [`packages/mcp-process-handler`](https://github.com/eremyjay/product-os/tree/main/product-os-mcp/packages/mcp-process-handler)

## Persistence

Pass `.persist_dir(path)` to [`ProductOSMcpServerBuilder`] to persist tasks, idempotency keys, and
resource subscriptions across restarts (JSON files under the directory).

For production or multi-process deployments, enable `persist-store` and pass
`.persist_store(db_path)` to use a [`product-os-store`] file key-value backend instead of loose JSON files.

Modules can register domain-specific [`CompletionHandler`] implementations via
`McpModule::register_completions` and prompt `enumValues` (see baseline, agents-browser, semantic-layer).

## Composition API

- **`McpModule`** — register tools, resources, and prompts; declare `dependencies` on other module ids.
- **`McpOverlay`** — disable, rename, or replace tools after registration.
- **`ProductOSMcpServerBuilder`** — auto-inserts baseline module, validates dependencies, attaches registry-backed docs.
- **`CollisionPolicy`** — `Reject` (default), `Prefix`, or `Override` on namespace collisions.
- **`McpResponseBuilder`** — enforce Cursor-safe response envelopes.

## Client compatibility (`compat`)

| Rule | Behavior |
|------|----------|
| `nextCursor` | Omitted when absent (never `null`) |
| `prompts/list`, `resources/list` | Always answered (empty list if none) |
| Tool failures | `isError: true` in JSON-RPC **success** responses |
| Structured content | Mirrored into text blocks for Cursor |
| List cache | `_meta.revision` on list responses when extensions runtime is active |

Set `ClientProfile::Cursor` (default) or `ClientProfile::Generic` on the builder.

Regression fixtures: `tests/golden_protocol.rs`.

## Governance

- Tool annotations may include `required_scopes`; router denies calls when `McpRequestContext.scopes` is insufficient.
- `GovernedMcpRuntime` + `PolicyDecision` for audit hooks.
- `redact_tool_result` / `shape_tool_result` for sensitive field redaction.
- Structured `approval_required` and `rate_limited` tool results.

## Protocol extensions

| Method | Status |
|--------|--------|
| `completion/complete` | Registry defaults + [`CompletionHandler`] modules + prompt `enumValues` |
| `tasks/get`, `tasks/result`, `tasks/progress`, `tasks/cancel` | In-memory or persisted task store + progress notification queue |
| `resources/subscribe`, `resources/unsubscribe` | Subscription store (optional persistence) |
| `notifications/drain` | Drains queued transport notifications, including `notifications/tools/list_changed` |

The task and resource-subscription methods in this table are Product OS compatibility extensions. They do not implement
the `io.modelcontextprotocol/tasks` or `subscriptions/listen` contracts in core revision `2026-07-28`.

Stdio transports proactively flush queued notifications after each JSON-RPC response (same framing
as the inbound request).

## Migration from `rmcp`

1. Replace `rmcp` server setup with `ProductOSMcpServer::builder().module(...).build()`.
2. Implement `McpModule::register` instead of macro-generated tool tables.
3. Move tool dispatch into `ToolHandler` impls (or a module adapter that delegates to existing fns).
4. Use `serve_stdio()` from `product-os-mcp` (dual framing: newline-delimited + `Content-Length`).
5. Remove manual baseline registration — the builder includes it.

See migrated crates:

- `product-os-agents-browser` — `mcp_module.rs` + `mcp.rs`
- `product-os-semantic-layer` — `server/mcp.rs`
- `product-os-agents` — `mcp/mod.rs` (client)

## Operator notes

- **Build metadata**: `BuildInfo::from_env()` reads `CARGO_PKG_*` and optional `PRODUCT_OS_BUILD_*` vars.
- **Module order**: Baseline is inserted first when `include_baseline(true)` (default).
- **Duplicate baseline**: Skipped if a module with id `product-os-baseline` is already present.
- **Patches**: When building this crate standalone, `[patch.crates-io]` in `Cargo.toml` aligns `product-os-async-executor` with `product-os-server` for the `http` feature.

## Related crates

- [`product-os-jsonrpc`](https://github.com/eremyjay/product-os/tree/main/product-os-jsonrpc) — generic JSON-RPC 2.0 + stdio transport

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
## Structured operational diagnostics

MCP operation events require an operation, outcome, reason, reviewed explanation,
stage, and elapsed duration. Protocol error codes distinguish unavailable methods,
invalid parameters, and internal handler failures. An explicit tool error remains
a rejection with guidance to inspect the tool's own diagnostics; raw tool content
does not enter the event. The tracing adapter's `product_os_mcp_default_policy`
preserves these fields and is included in the shared server policy fallback.

Stdio clients support `spawn_with_options_and_log_trace` and
`spawn_uninitialized_with_options_and_log_trace`. The supplied hook reaches the
underlying JSON-RPC client for process, request, response, and cleanup diagnostics.
Existing constructors retain no-op hooks. Modern discovery fallback emits its
reason and duration without claiming legacy initialization succeeded. Agents
passes its host hook into initial stdio sessions and replacement sessions.

Custom consumers must update their field allowlists and cover `events::ALL`.
The server builder also passes its hook through runtime-extension manifest
registration into federated child sessions. Standalone loaders expose
`load_manifest_with_log_trace` and `register_manifest_with_log_trace`.
Manifest diagnostics distinguish read, decoding, and validation failures without
exporting paths or manifest content. Successful loading confirms validation only,
not completed capability registration.

HTTP clients, LSP callers, richer tool error causes, and complete host delivery
checks remain rollout work.
