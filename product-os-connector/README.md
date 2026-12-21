# Product OS Connector

[![Crates.io](https://img.shields.io/crates/v/product-os-connector)](https://crates.io/crates/product-os-connector)
[![Documentation](https://docs.rs/product-os-connector/badge.svg)](https://docs.rs/product-os-connector)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-connector)

Configuration-driven API servers, outbound requests, and workflows with OpenAPI support.

## Feature flags

| Feature | Default | Description |
|---------|---------|-------------|
| `connectors` | no | Connector runtime, workflows, and routing |
| `definition` | no | Connector definition parsing (`serde_json`, `matchit`, URI) |
| `openapi` | no | OpenAPI/Swagger import via `product-os-openapi` |

The default features enable defaults in the supporting Product OS crates. Enable `connectors` for the runtime, `definition` to parse definitions, and `openapi` to import OpenAPI or Swagger files.

## Installation

```toml
[dependencies]
product-os-connector = "0.0.40"
```

## Documentation

Full API documentation is available at [docs.rs/product-os-connector](https://docs.rs/product-os-connector).

## Features

- Define APIs and workflows in JSON or YAML, or import OpenAPI and Swagger definitions.
- Chain API calls and transform data between steps.
- Verify and encrypt JWTs.
- Use the core types with `no_std` and `alloc`.

## Installation examples

Add Product OS Connector to your `Cargo.toml`:

```toml
[dependencies]
product-os-connector = { version = "0.0.40", features = ["connectors", "openapi"] }
```

## Quick start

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

## OpenAPI integration

Import existing OpenAPI specifications:

```rust
use product_os_connector::Definition;

// Load from OpenAPI specification
// Requires "openapi" feature
let openapi_spec = std::fs::read_to_string("openapi.yaml")?;
// Parse and convert to connector definition
```

## Authentication

The connector supports the following authentication methods.

- JWT token verification
- API key authentication
- OAuth2 token handling
- Custom authentication headers

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Operational diagnostics

Route registration reports acceptance, rejection or failure. Incremental
registration and `from_openapi_with_log_trace` use the supplied hook.
A rejected route returns an error. Earlier changes may remain applied.

REST and GraphQL calls pass the hook to the request client. Events include
protocol, stage, reason, outcome and duration. Status appears only after a
response is received. HTTP 4xx and 5xx responses retain their status even when
their bodies decode successfully. A dropped call reports an unconfirmed outcome.

GraphQL events include `graphql_outcome`, `graphql_data_state` and an error count
when available. Partial data with errors uses Warn. Error-only or unexpected
envelopes use Error. Events exclude provider messages and values.

Outbound WebSocket dispatch returns an unsupported-operation error without
opening a connection. Address selection rejects an empty list.
