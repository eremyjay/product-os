# Product OS MCP support matrix

**Protocol profile:** MCP core `2026-07-28`, plus legacy stdio initialization for older clients  
**MCP Apps profile:** stable `io.modelcontextprotocol/ui`, `2026-01-26`  
**Status:** implementation inventory; wire conformance and host checks remain release work

This matrix separates what Product OS implements from what still needs conformance evidence. “Implemented” describes the current source surface; it does not claim a successful run against every independent SDK or host.

## Core protocol and transport

| Area | Status | Current behavior and limits |
|---|---|---|
| Modern request metadata | Implemented | Requires the `2026-07-28` protocol version and client-capabilities metadata. HTTP also checks the routing headers against the JSON-RPC method and name/URI. |
| Legacy initialization | Partial | Stdio accepts `initialize` and records client capabilities/version. The modern HTTP mount is stateless and rejects `initialize`. |
| Streamable HTTP | Partial | MCP POST returns request-scoped JSON responses. GET on the MCP endpoint is not used for a stream; the separate `/mcp/events` route is a Product OS compatibility stream. |
| Tools | Implemented | `tools/list` and `tools/call`, governance filtering, app visibility metadata, required tool scopes, and paged list responses. |
| Resources | Implemented | `resources/list`, `resources/read`, and resource templates listing. Resource listing is paged; templates are currently empty. Required scopes can be configured for registered resources. |
| Prompts | Implemented | `prompts/list`, `prompts/get`, required prompt scopes, and paged list responses. |
| Completions | Implemented | `completion/complete` uses dynamic handlers and registry values. |
| Errors and ping | Implemented | JSON-RPC dispatch includes method-not-found, invalid-parameter, and internal errors; `ping` is supported. |
| Pagination | Implemented with bounded clients | Server `tools/list`, `resources/list`, and `prompts/list` use opaque keyset cursors with a 100-item page size, after per-request capability/governance/scope filtering. Modern result typing and cache metadata are added at dispatch. Both clients aggregate all three lists with repeated-cursor, 256-page, and 64 MiB limits; low-level per-page methods remain available. |
| Descriptor and content schema coverage | Partial | Tool title/output schema and prompt title are represented. The typed models do not yet cover standard icons, resource title/size/annotations, annotation titles, or annotations on content blocks; content blocks currently cover text, image, and resource links rather than the full current set. |
| Logging | Deprecated / unsupported | The 2026-07-28 core deprecates logging; no legacy `logging/setLevel` handler is exposed. |
| Sampling and elicitation | Partial / unsupported | Sampling is deprecated in the 2026-07-28 core and not implemented. Elicitation requests and URL/form response handling are not implemented. |
| Multi Round-Trip Requests | Unsupported | No `inputRequests`/`inputResponses` task interaction is implemented. |
| Cancellation | Partial | `notifications/cancelled` is accepted as a no-op. There is no request cancellation propagation to active tool handlers. |
| Tasks extension | Unsupported for the current standard | Legacy `tasks/get`, `tasks/result`, `tasks/progress`, and `tasks/cancel` methods remain Product OS extensions. The server does not advertise `io.modelcontextprotocol/tasks`, return `resultType: "task"`, or implement standard `tasks/update`. |
| Subscriptions | Unsupported for the current standard | The modern `subscriptions/listen` stream is not implemented. Legacy resource subscribe/unsubscribe and the Product OS notification drain/events paths are not equivalent to it. |
| Client roots capability | Deprecated / unsupported | The client does not expose `roots/list`. The selected core revision deprecates roots and recommends passing paths explicitly through tool parameters, resource URIs, or server configuration; roots are informational and are not an access-control boundary. |

## MCP Apps

| Area | Status | Current behavior and limits |
|---|---|---|
| App resources and MIME type | Implemented | `ui://` resources use `text/html;profile=mcp-app` and carry standard resource UI metadata. |
| Tool linkage and visibility | Implemented | Registry validation rejects malformed UI metadata, unresolved `ui://` links, and links to resources without the required App HTML MIME type. `visibility: ["app"]` is hidden from non-App clients and app metadata is removed when the client does not advertise the UI capability. Hosts remain responsible for routing and enforcing app-only visibility. |
| Capability discovery | Implemented | The server recognizes client UI MIME-type capability and advertises the UI extension from `server/discover`. |
| Portable view bridge | Example implemented | The bundled example uses the official View SDK for initialization, complete/partial tool input, tool results, host context/theme, app tool calls, model-context updates, capability-gated chat messages, open-link and download requests, display-mode changes, automatic resize notifications, errors, and teardown. The host still controls mediation and can deny optional requests. |
| Host rendering and security | Host responsibility | Sandboxed iframe creation, host-side `postMessage` bridge, CSP enforcement, permissions, and display policy are outside this Rust server crate. |
| Host compatibility | Not verified here | The reference app is structured for independent MCP Apps hosts. ChatGPT and Meta Muse compatibility must be recorded against the actual host versions and connection setup before release. |

## Authorization and OAuth

| Area | Status | Current behavior and limits |
|---|---|---|
| RFC 9728 Protected Resource Metadata | Implemented, opt-in | HTTP mounts can publish metadata at the path-derived well-known URL. Configuration validates the resource path and trusted authorization-server URLs. |
| RFC 6750 challenges | Implemented, opt-in | Protected mounts return Bearer challenges that point to the metadata document, including invalid-token and insufficient-scope errors. |
| Verified request context | Implemented | Async authorizers can pass principal, issuer, audience, expiry, scopes, and verified claims into MCP handlers. Request `_meta` cannot supply these values. |
| Audience and issuer binding | Implemented for protected mounts | Tokens must target the canonical resource URI and come from an issuer listed in the Protected Resource Metadata. |
| Scope enforcement | Implemented | All configured required scopes must be present. HTTP returns `403 insufficient_scope`; tool handlers also receive the verified scopes. |
| Third-party OIDC/JWKS | Implemented behind `http-oidc` | RS256 tokens can be verified with configured JWKS URL, issuer, and audience. Fetches are async on the HTTP route, bounded by timeout, cached for a configurable lifetime, and refreshed for unknown key IDs. |
| Third-party RFC 7662 | Implemented behind `http-oidc` | A confidential resource-server client can validate tokens through the issuer's introspection endpoint using Basic or form client authentication. The response is size-bounded, redirects are disabled, and the trusted token context is propagated to handlers. |
| Product OS issuer integration | Release-profile compile passes; end-to-end evidence pending | Uses persisted access-token validation, rejects expired tokens and tokens whose client registration was removed, revokes a client's token records during deregistration, and checks confidential-client authentication independently of PKCE. Public clients require PKCE in the MCP OAuth profile. The issuer uses configured ML-DSA-65 signing material, exposes the Product OS ML-DSA JWKS profile, and rotates confidential-client refresh credentials with replay detection. |
| Authorization-server discovery contract | Implemented in source; conformance pending | OIDC discovery advertises `authorization_response_iss_parameter_supported` for a configured issuer and `code_challenge_methods_supported: ["S256"]` for the MCP profile. Grant types, response types, client-auth methods, CIMD/DCR, introspection, and advertised routes still need independent verification against each enabled feature combination. |
| OAuth client registration | Partial | Pre-registered clients are supported. CIMD and constrained DCR are opt-in. DCR is retained as an optional compatibility path; discovery and registration behavior must remain feature-accurate. Public clients require PKCE and cannot receive reusable refresh tokens until rotation/replay protection exists. |
| RFC 7662 introspection | Release-profile compile passes; end-to-end evidence pending | `/introspect` accepts confidential-client Basic or form authentication and returns standard active-token fields with no-store headers. Product OS's prior private request shape remains at `/introspect/product-os`. |
| MCP OAuth issuer profile | Release-profile compile passes; end-to-end evidence pending | Requires explicit protected resources and HTTPS/loopback URLs, resource-bound authorization and token requests, and PKCE S256. Missing, malformed, and unallowlisted resource indicators return `invalid_target`. Discovery advertises only the configured profile; no JWKS URI is advertised for the symmetric tokens. |
| OAuth Client Credentials MCP extension | Not implemented as an MCP profile; decision pending | Generic OAuth support for this grant does not establish conformance to `io.modelcontextprotocol/oauth-client-credentials`. Decide whether unattended machine-to-machine MCP access is in scope; if selected, implement and advertise the extension explicitly. |
| MCP client OAuth discovery | Not implemented | The MCP client can accept a supplied bearer token but does not yet discover Protected Resource Metadata and run authorization-code/PKCE automatically. |

## Release evidence still required

- Both `cargo check --release --manifest-path product-os-mcp/Cargo.toml --features 'http-oidc,http-jwt'` and the combined `http-oidc,http-jwt,http-product-os-oauth-oidc` feature set compile in the optimized release profile (2026-11-22).
- Run the MCP protocol conformance suite and maintain golden wire fixtures for each supported profile.
- Exercise OAuth success and failure cases against an independent client, including wrong issuer, wrong resource, expired/revoked token, missing scopes, confidential refresh, and public refresh rejection.
- Verify authorization-server discovery against mounted endpoints and enabled features, including PKCE S256 metadata, authorization-response `iss`, registration methods, introspection auth methods, resource indicators, and exact issuer identity.
- Decide whether to support the MCP OAuth Client Credentials extension; do not claim it based only on generic OAuth grant support.
- Exercise the reference app in the official SDK host and supported ChatGPT/Meta Muse setups, recording versions and unsupported host features.
- Keep both HTTP OIDC feature combinations in the release build matrix.

## Normative references

- [MCP core `2026-07-28` server tools and content schemas](https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/specification/2026-07-28/server/tools.mdx)
- [MCP core `2026-07-28` resources and annotations](https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/specification/2026-07-28/server/resources.mdx)
- [MCP core `2026-07-28` prompts](https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/specification/2026-07-28/server/prompts.mdx)
- [MCP core `2026-07-28` deprecated features](https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/specification/2026-07-28/deprecated.mdx)
