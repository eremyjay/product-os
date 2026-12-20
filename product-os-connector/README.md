# Product OS : Connector

[![Crates.io](https://img.shields.io/crates/v/product-os-connector)](https://crates.io/crates/product-os-connector)
[![Documentation](https://docs.rs/product-os-connector/badge.svg)](https://docs.rs/product-os-connector)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-connector)

Configuration-driven API servers, outbound requests, and workflows with OpenAPI support.

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `connectors` | no | Connector runtime, workflows, and routing |
| `definition` | no | Connector definition parsing (`serde_json`, `matchit`, URI) |
| `openapi` | no | OpenAPI/Swagger import via `product-os-openapi` |

**`default` features:** forwards `product-os-capabilities`, `product-os-routing`, `product-os-openapi`, `product-os-request`, `product-os-random`, `product-os-security`, and `product-os-utilities` defaults. Enable `connectors` (and usually `definition` / `openapi`) for the full connector stack.


## Installation

```toml
[dependencies]
product-os-connector = "0.0.38"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-connector](https://docs.rs/product-os-connector).




## Features

- **Configuration-Driven**: Define APIs and workflows using JSON or YAML
- **OpenAPI Support**: Import and use OpenAPI/Swagger defined APIs
- **Workflow Engine**: Chain API calls and data transformations
- **JWT Authentication**: Built-in JWT token verification and encryption
- **No-std Support**: Works in `no_std` environments with alloc
- **Data transformations**: Convert data between workflow steps

## Installation

Add Product OS : Connector to your `Cargo.toml`:

```toml
[dependencies]
product-os-connector = { version = "0.0.38", features = ["connectors", "openapi"] }
```

## Quick Start

```rust
use product_os_connector::Definition;

// Load a connector definition from JSON
let definition_json = r#"{
    "name": "my-api",
    "version": "1.0.0",
    "base_url": "https://api.example.com",
    "endpoints": [
        {
            "name": "get_users",
            "method": "GET",
            "path": "/users"
        }
    ]
}"#;

let definition: Definition = serde_json::from_str(definition_json).unwrap();
```

## Workflow Definition

Define workflows that chain multiple API operations:

```json
{
  "name": "user-sync-workflow",
  "steps": [
    {
      "name": "fetch-users",
      "connector": "source-api",
      "endpoint": "get_users",
      "output": "users"
    },
    {
      "name": "transform",
      "type": "map",
      "input": "users",
      "transform": {
        "id": "$.id",
        "email": "$.email"
      },
      "output": "transformed_users"
    },
    {
      "name": "sync-users",
      "connector": "dest-api",
      "endpoint": "create_users",
      "input": "transformed_users"
    }
  ]
}
```

## OpenAPI Integration

Import existing OpenAPI specifications:

```rust
use product_os_connector::Definition;

// Load from OpenAPI specification
// Requires "openapi" feature
let openapi_spec = std::fs::read_to_string("openapi.yaml")?;
// Parse and convert to connector definition
```

## Authentication

The connector supports various authentication methods:

- JWT token verification
- API key authentication
- OAuth2 token handling
- Custom header-based auth

## Testing

```bash
# Run all tests
cargo test --release --all-features

# Run with specific features
cargo test --release --features "connectors"

# Generate documentation
cargo doc --all-features --open
```

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```

### Expressive operational diagnostics

Authentication and definition events require a reviewed `explanation` alongside
their existing method/operation/outcome/reason fields. Explanations distinguish
missing or wrongly typed tokens, refresh failure, payload injection/mapping,
credential generation, disabled/unsupported validation, definition fetch/JSON/schema
conversion, flow generation, and route-table conflicts. They exclude credentials,
URLs, request bodies, source documents, and route paths.

Failure/rejection outcomes now use distinct event codes. The shared tracing adapter
maps successful authentication to Debug, authentication rejection to Warn,
authentication failure to Error, definition completion to Info, and definition
failure to Error. Custom consumers must migrate from the old two-code manifest to
all of `events::ALL` and retain explanations. Existing helpers keep their signatures,
but failure outcomes no longer emit the legacy success/operation code.

OpenAPI fetch clients receive the same hook, exposing Product OS Request transport
and body diagnostics as well as the definition outcome. Consumers must map both
manifests; the shared server resolver covers both. Route registration failure can
leave successfully inserted routes in the rebuilt table; logs do not claim rollback
or full registration. A completed definition does not establish upstream readiness.

This migration does not change authentication fallback or request-abort behavior.
Generic `validation_failed` still lacks a typed denial-versus-infrastructure cause;
its explanation acknowledges that limitation. Full REST/GraphQL/WebSocket request
lifecycles, detailed source causes, timings/counts, source/stack metadata, live
provider failures, and deployed custom-host verification remain outstanding.

Route rebuilds emit `product_os.connector.route.rejected` (Warn),
`product_os.connector.routes.failed` (Error), or
`product_os.connector.routes.completed` (Info). Every event requires operation,
reason, outcome, explanation, duration in milliseconds, and attempted/registered/
rejected/fallback counts. Rejection events contain progress at that insertion;
final summaries contain totals. Conflict, invalid parameter, invalid parameter
segment, and invalid catch-all causes have distinct reasons and investigation hints.
Paths are excluded. Fallbacks count configured entries encountered, not active
normal routes; the last fallback wins. An empty rebuild reports zero counts.

Rebuilding inward routes now clears the previous fallback before loading current
entries, so removing a fallback also removes its stale runtime configuration.
Accepted normal routes remain installed when other entries are rejected.

Incremental `add_flow_with_log_trace` and `add_flows_with_log_trace` use the same
required fields, with `inward_routes_add`/`outward_routes_add` operation values.
Counts describe only the current addition batch, not the full routing table.
Batch insertion attempts every supplied entry, emits each rejection and a final
summary, then returns the first router error. Single insertion also returns its
actual result. Existing no-hook wrappers retain their signatures and discard the
returned error; callers needing diagnostics must use the hooked APIs.
Configuration entries are still retained when runtime insertion fails, preserving
existing behavior; explanations explicitly identify this possible divergence.

OpenAPI conversion now offers `from_openapi_with_log_trace`, and remote definition
loading passes its hook through to incremental insertion. Route rejection returns
a conversion error instead of claiming conversion succeeded; previously applied
metadata and routes remain in place. This is a behavior change for conflicting
imports, including repeated imports into an already populated router. It is not
an atomic replacement or rollback. Direct callers of the legacy `from_openapi`
receive the error but use a no-op hook.

Outbound REST and GraphQL dispatch now forwards the connector hook into the request
client and emits call summaries with required protocol, stage, reason, explanation,
outcome, and duration. Status is included only after a response is observed.
URI/route/method lookup, query/header extraction, payload/input/JSON transformation,
request execution, and JSON/text response reading have distinct failure reasons.
These are stage-level causes; underlying generic mapping errors are not yet fully
typed, and their arbitrary text is not copied into events.

Shared consumers map decoded responses to Debug, upstream 4xx to Warn, upstream
5xx and local failures to Error, and scope interruption to Info. A decoded HTTP
error body retains its actual status and is not logged as successful upstream work;
the existing return-value behavior for HTTP error statuses is unchanged. GraphQL
JSON envelopes are also classified as described below. Dropping a
polled call reports an unconfirmed outcome at its last stage; remote cancellation
or rollback is not implied. External custom consumers must adopt all
`product_os.connector.call.*` codes and the optional `status` field.

Outbound WebSocket dispatch now returns an unsupported-operation error with an
explanation instead of panicking at `todo!()`. No connection is attempted. Outbound
address selection also rejects an empty list before random selection, uses the
inclusive range ending at `len - 1`, and enables the default generator through the
`definition` feature. Single-address selection does not need randomness.

Tests cover actual local missing-route/method, empty-address, malformed query/header
mapping, and unsupported WebSocket paths; guard tests cover status classification,
decode-failure precedence, and dropping a pending future. They do not establish
live upstream TLS/body faults, full transport cancellation, or deployed delivery.

GraphQL JSON responses now retain a bounded structural summary: `graphql_outcome`,
`graphql_data_state`, and an error count when `errors` is an array. Partial data
with reported errors emits `call.partial` at Warn; error-only/null-data errors and
unexpected envelopes emit Error even for HTTP 200. The partial-event contract
requires all three GraphQL fields. HTTP 4xx/5xx classification remains primary and
retains the GraphQL summary. Return mappings remain unchanged, including partial
responses; callers must still interpret application results.

Envelope checks distinguish absent/null/object/unexpected data and verify that a
present errors value is a nonempty array whose entries contain string messages.
They do not validate the GraphQL schema, error extensions, locations, or response
paths. Provider messages and values are never copied into diagnostic fields.
The JSON branch accepts `application/json` and `application/graphql-response+json`,
including media parameters and case variations. Other media are read as text under
the existing API behavior and emit an unexpected-media diagnostic with uninspected
data and unconfirmed application outcome. Multipart/streaming parsing remains open.

References: [GraphQL response format](https://spec.graphql.org/September2026/)
and [GraphQL over HTTP guidance](https://graphql.org/learn/serving-over-http/).
