# Product OS JSON-RPC

[![Crates.io](https://img.shields.io/crates/v/product-os-jsonrpc)](https://crates.io/crates/product-os-jsonrpc)
[![Documentation](https://docs.rs/product-os-jsonrpc/badge.svg)](https://docs.rs/product-os-jsonrpc)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-jsonrpc)

Product OS JSON-RPC provides JSON-RPC 2.0 transport and dispatch over stdio for Product OS MCP servers and clients.

## Feature flags

| Feature | Default | Description |
|---|---|---|
| `stdio` | Yes | Newline-delimited and `Content-Length` stdio transport and dispatch |
| `client` | No | Child-process client support; also enables `stdio` |

## Installation

```toml
[dependencies]
product-os-jsonrpc = { version = "0.0.6", features = ["stdio", "client"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

## Quick start

Implement `JsonRpcHandler` and pass it to `serve_stdio` to handle requests from an MCP host:

```rust
use product_os_jsonrpc::{serve_stdio, HandlerOutcome, JsonRpcHandler, Result};
use serde_json::{json, Value};

struct Ping;

impl JsonRpcHandler for Ping {
    fn handle(
        &self,
        method: &str,
        _params: Option<Value>,
        _id: Option<&product_os_jsonrpc::JsonRpcId>,
    ) -> Result<HandlerOutcome> {
        if method == "ping" {
            return Ok(HandlerOutcome::Result(json!({})));
        }
        Ok(HandlerOutcome::Result(Value::Null))
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    serve_stdio(Ping).await
}
```

## Transport behavior

The transport supports newline-delimited and `Content-Length` framing, graceful shutdown, and an optional child-process client. Messages are limited to 8 MiB and headers to 8 KiB by default. JSON parse and invalid-message errors do not end the loop, so later complete frames on the same connection can still be handled.

Remote JSON-RPC errors use a distinct `RemoteResponse` variant. `is_connection_failure()` identifies selected pipe failures and EOF; it does not mean a request is safe to replay. The caller must know that an operation is read-only or idempotent before retrying it.

## Documentation

See the [API documentation](https://docs.rs/product-os-jsonrpc) for the client, server, framing, and handler APIs.

## Testing

```bash
cargo test --release --manifest-path product-os-jsonrpc/Cargo.toml
cargo check --release --manifest-path product-os-jsonrpc/Cargo.toml
cargo doc --release --manifest-path product-os-jsonrpc/Cargo.toml
```

## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

### Structured diagnostics

Hook-aware stdio server loops emit required operation, outcome, reason, explanation,
stage, duration, and framing fields. Framing failures distinguish invalid UTF-8,
invalid Content-Length, size limits, truncated headers, and incomplete bodies.
Transport failures preserve typed I/O causes. Standard protocol errors distinguish
unknown methods, invalid parameters, and internal handler errors; internal errors
use failure severity and retain the original handler cause when available.
Operational events contain reviewed guidance, not peer messages or payloads.

`product_os_log_trace::tracing::product_os_jsonrpc_default_policy` maps normal
operations to Debug, rejections to Warn, failures to Error, and clean input closure
to Info. The shared server policy delegates to it. Custom consumers must allow
`explanation` and `stage`, and validate against `events::ALL`.
`JsonRpcError::Framing` is a new public variant; downstream exhaustive matches
must handle it. The public dispatch and wire-response contracts are unchanged.
Client lifecycle, cancellation, overload, source pointers, and optional exception
reporting still require additional rollout.

Rejections and handler errors are recorded before attempting error-response
writes, so a subsequent output failure does not erase the original cause.
`transport.lifecycle` reports restart only after response/notification flushing,
and shutdown as a request rather than proof that the blocking worker has stopped.
Worker panic/cancellation and signal-registration/wait failures emit separate
failure reasons/stages. The hook-aware server returns signal failures as errors
instead of treating them as successful shutdown. The legacy standalone
`shutdown_signal()` helper retains its unit-returning API.

Clients can inject a hook through `spawn_with_options_and_log_trace`; existing
constructors retain no-op logging. Client events distinguish spawn, I/O locks,
request writes, response reads, notification writes, and child status/kill/wait.
Spawn success confirms process creation only. Notification success confirms a
flush, not peer acknowledgement. Termination reports failures instead of silently
discarding kill/wait errors, and handles an already-exited child as completed
cleanup. Spawn failures now retain an I/O error variant for typed diagnostics.
Commands, arguments, environment, directories, method names outside the allowlist,
and protocol payloads are excluded from events.

Both client framing modes use the bounded frame reader and dispatch incoming
notifications to the registered callback. MCP/LSP hosts still need to pass their
hooks into this new constructor; adding the API alone does not enable logging in
existing callers. Dedicated timeout/deadline, notification-handler failure, and
partial process-setup cleanup coverage remain outstanding.
