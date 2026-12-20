# Product OS : Content

[![Crates.io](https://img.shields.io/crates/v/product-os-content)](https://crates.io/crates/product-os-content)
[![Documentation](https://docs.rs/product-os-content/badge.svg)](https://docs.rs/product-os-content)
[![Rust 1.94+](https://img.shields.io/badge/rust-1.94%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-content)

Content storage, templates, and routing for Product OS Server.

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `platform` | yes | Core content platform (templates, rendering, store integration) |
| `utils` | yes | Content utilities and helpers |
| `postgres_relational_store` | no | `platform` + PostgreSQL relational backend |
| `sqlite_relational_store` | no | `platform` + SQLite relational backend |

**`default` features:** `platform`, `utils`


## Installation

```toml
[dependencies]
product-os-content = "0.0.17"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-content](https://docs.rs/product-os-content).




## Features

- **Content Management**: Store and serve content through Product OS Server
- **Markdown Processing**: Convert Markdown to HTML with pulldown-cmark
- **HTML Processing**: Sanitize HTML with ammonia, convert HTML to text
- **Expression Evaluation**: Evaluate expressions with evalexpr
- **Database Integration**: PostgreSQL and SQLite support via Product OS Store
- **JWT Authentication**: Secure content access with JWT tokens
- **Password Hashing**: Secure user authentication

## Installation

Add Product OS : Content to your `Cargo.toml`:

```toml
[dependencies]
product-os-content = { version = "0.0.17", features = ["platform"] }
tokio = { version = "1", features = ["full"] }
```

## Quick Start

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

The platform feature provides full integration with:

- **Product OS Router**: HTTP endpoint handling
- **Product OS Store**: Database persistence
- **Product OS Security**: JWT authentication and password hashing
- **Product OS Capabilities**: Service and feature registration
- **Product OS Configuration**: Configuration management
- **Product OS Command Control**: Distributed system coordination

## Database Schema

Content is stored with support for:

- Content metadata (title, description, timestamps)
- Content body (text, HTML, Markdown)
- User associations
- Categories and tags
- Version history

## Testing

```bash
# Run all tests
cargo test --release --all-features

# Run with platform features
cargo test --release --features "platform"

# Run with utility features only
cargo test --release --features "utils"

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

### Structured diagnostics

Content events require operation, stage, reason, outcome, and a reviewed
explanation. The shared tracing adapter's content policy maps schema acceptance
to Info, request rejection to Warn, and operation failure to Error. Consumers
with custom registries must preserve all five fields and validate against
`events::ALL`.

`setup_content_store_with_log_trace` retains typed backend causes at each schema
step. Success means the backend accepted that step; `CREATE IF NOT EXISTS` does
not establish that a new table was created or that the entire schema is compatible.
Earlier steps can remain applied when a later step fails.

Content asset/template lookup now returns `ProductOSContentError::StorageFailure`
with the original store error available through `Error::source`. Its Display text
is generic; logging classifies the typed cause without SQL, paths, data, or raw
backend messages. This new platform-gated enum variant requires downstream
exhaustive matches to be updated. The HTTP handler retains the existing storage
failure response status. Legacy string-based storage and processing variants are
still accepted; their explanations explicitly acknowledge missing typed detail.

Missing, non-text, and empty Host headers emit explicit routing rejection reasons.
They retain the handler's existing 500 rejection-response convention; empty hosts
now stop before content lookup. Authentication denial and missing content have
separate reviewed explanations. Deeper authentication, transformation, response
construction, cache, timing/count, cancellation, and source/stack scenarios still
require further adoption. Default constructors remain no-op until a host supplies
a hook; this local implementation does not establish deployed consumer output.

`ProductOSContentError::Failure(ContentFailureKind)` now retains finite categories
for host/token input, authentication controller setup/lock/dispatch/request,
template and element format/shape, placeholder compilation, transformation
value/format/expression failures, and response construction. HTTP handlers classify
missing/invalid credential input as Warn rejection; unavailable or failed
controller operations remain Error rather than being described as proven
credential denial. Existing response-status mappings are preserved independently
of diagnostic severity. Downstream exhaustive error matches must handle this new
variant as well as `StorageFailure`.

Authentication request data is constructed as structured JSON; quotes, backslashes,
and control characters in token/scope values are encoded as values rather than
interpolated into JSON syntax. The diagnostic fields never include these values.
Controller dispatch/request failures currently retain their boundary, not the
underlying controller error chain; deeper controller-cause propagation remains
open. Direct `generate_content` callers receive typed causes but still need to
handle/report them; the built-in HTTP handler emits the events.

The built-in HTTP handler also emits a response summary with actual status,
elapsed handler time, and the last stage (`request_host`, `generate_content`, or
`error_response`). Normal/redirect responses are Debug, 4xx responses Warn, and
5xx responses Error. These summaries supplement the causal failure event; a
legacy HTTP status is not treated as proof of a particular failure cause.
`response_ready` means response construction finished, not that the body was
transferred to the client.

A dropped handler scope emits an Info interruption with an unconfirmed outcome
and no status. Cancellation or unwinding may cause this; it does not establish
client disconnect, rollback, or termination of downstream work. Custom policies
must cover the expanded `events::ALL`, including response and interruption
fields. Response timing excludes subsequent body transfer. Detailed internal-stage timing still needs further instrumentation.


Error-page fallback emits its own status, duration, and lookup/render/build stage.
No configured custom page is a Debug `error_page.default` event. Storage, rendering,
or response construction failures use Warn `error_page.degraded`, because an empty
fallback response was still constructed. The original requested status is retained;
fallback success does not establish delivery to the client. Typed storage and
rendering causes are preserved without backend messages, domain, references, or
content. A missing template reference now has the explicit `template_missing`
configuration cause, while retaining the existing HTTP error mapping.

Release tests exercise the real fallback branch with an injected lookup error,
a real missing-template rendering error, and the sink backend's absent-page result.
They verify distinct causes/stages and preserved 401/404/500 status values; they do
not simulate live database failure or successful custom-page rendering.
