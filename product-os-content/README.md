# Product OS Content

[![Crates.io](https://img.shields.io/crates/v/product-os-content)](https://crates.io/crates/product-os-content)
[![Documentation](https://docs.rs/product-os-content/badge.svg)](https://docs.rs/product-os-content)
[![Rust 1.94+](https://img.shields.io/badge/rust-1.94%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-content)

Content storage, templates, and routing for Product OS Server.

## Feature flags

| Feature | Default | Description |
|---------|---------|-------------|
| `platform` | yes | Core content platform (templates, rendering, store integration) |
| `framework_flow` | yes | Selects the Flow framework |
| `framework_axum` | no | Selects the Axum framework |
| `pathway-service` | yes | Flow service execution through Pathway |
| `tower-service` | no | Flow service execution through Tower |
| `utils` | yes | Content utilities and helpers |
| `postgres_relational_store` | no | `platform` + PostgreSQL relational backend |
| `sqlite_relational_store` | no | `platform` + SQLite relational backend |

**`default` features:** `platform`, `utils`, `framework_flow`, `pathway-service`

Framework and Flow service selection are separate. To use the Tower-backed
Flow service, disable defaults and select `framework_flow,tower-service`.
Select `framework_axum` for Axum.

SQLite content lookup matches literal path segments and named `:parameter`
segments. PostgreSQL uses its `SIMILAR TO` operator; paths containing pattern
metacharacters can therefore behave differently between the backends.

## Installation

```toml
[dependencies]
product-os-content = "0.0.22"
```

## Documentation

Full API documentation is available at [docs.rs/product-os-content](https://docs.rs/product-os-content).

## Features

- Store and serve content through Product OS Server.
- Convert Markdown to HTML, sanitize HTML or extract text.
- Evaluate expressions with `evalexpr`.
- Use PostgreSQL or SQLite through Product OS Store.
- Control content access with JWTs and password hashing.

## Installation examples

Add Product OS Content to your `Cargo.toml`:

```toml
[dependencies]
product-os-content = { version = "0.0.22", features = ["platform"] }
tokio = { version = "1", features = ["full"] }
```

## Quick start

```rust
use product_os_content::*;

#[tokio::main]
async fn main() {
    // Content management functionality integrates with Product OS Server
    // and provides endpoints for storing and retrieving content
}
```

## Content Utilities

### Markdown to HTML

```rust
// Convert Markdown content to HTML
// Requires "utils" feature
```

### HTML Sanitization

```rust
// Sanitize untrusted HTML content
// Uses ammonia for safe HTML output
```

### Expression Evaluation

```rust
// Evaluate mathematical and logical expressions
// Uses evalexpr for expression parsing and evaluation
```

## Platform Integration

The `platform` feature integrates with the following crates.

- **Product OS Router**: HTTP endpoint handling
- **Product OS Store**: Database persistence
- **Product OS Security**: JWT authentication and password hashing
- **Product OS Capabilities**: Service and feature registration
- **Product OS Configuration**: Configuration management
- **Product OS Command Control**: Distributed system coordination

## Database Schema

The content store supports the following fields and relationships.

- Content metadata (title, description, timestamps)
- Content body (text, HTML, Markdown)
- User associations
- Categories and tags
- Version history

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Structured diagnostics

Content events include the operation, stage, reason, outcome and explanation.
The shared tracing policy maps schema acceptance to Info, rejection to Warn
and failure to Error. Custom policies should cover `events::ALL`.

`setup_content_store_with_log_trace` reports each schema step. Earlier steps
can remain applied if a later step fails. Acceptance of `CREATE IF NOT EXISTS`
does not confirm that a new table was created.

Asset and template lookups return `ProductOSContentError::StorageFailure`
with the store error available through `Error::source`. Other failures use
`Failure(ContentFailureKind)` to identify the operation category. Handle both
variants in exhaustive matches. Diagnostic fields exclude SQL, paths,
credentials and content.

The HTTP handler reports the response status and elapsed handler time.
`response_ready` means the response was constructed. Body transfer is outside
that duration. A dropped handler reports an unconfirmed outcome without a status.

Error-page fallback reports its lookup, render or build stage. If a custom page
cannot be constructed, the fallback retains the requested status. A missing
template reference uses the `template_missing` cause.
