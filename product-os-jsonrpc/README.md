# Product OS JSON-RPC

[![Crates.io](https://img.shields.io/crates/v/product-os-jsonrpc)](https://crates.io/crates/product-os-jsonrpc)
[![Documentation](https://docs.rs/product-os-jsonrpc/badge.svg)](https://docs.rs/product-os-jsonrpc)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-jsonrpc)

JSON-RPC 2.0 transport and dispatch over standard I/O for Product OS MCP servers and clients.

## Feature flags

| Feature | Default | Description |
|---|---|---|
| `stdio` | Yes | Newline-delimited and `Content-Length` stdio transport and dispatch |
| `client` | No | Child-process client support. Also enables `stdio` |

## Installation

```toml
[dependencies]
product-os-jsonrpc = { version = "0.0.7", features = ["stdio", "client"] }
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

Remote JSON-RPC errors use the `RemoteResponse` variant. `is_connection_failure()` identifies certain pipe failures and EOF. Retry only when the operation is read-only or idempotent.

## Documentation

See the [API documentation](https://docs.rs/product-os-jsonrpc) for the client, server, framing, and handler APIs.

## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Structured diagnostics

Hook-aware stdio servers report framing and transport failures with a stage,
reason and outcome. Framing reasons distinguish invalid UTF-8, invalid
Content-Length, size limits, truncated headers and incomplete bodies.
Events exclude peer messages and payloads.

The tracing adapter's `product_os_jsonrpc_default_policy` maps normal operations
to Debug, rejections to Warn and failures to Error. Clean input closure uses
Info. Custom policies should cover `events::ALL`.

Use `spawn_with_options_and_log_trace` to observe client operations. Events
cover process creation, I/O locks, writes, response reads and child cleanup.
A flushed notification does not confirm peer acknowledgement. A successful
spawn does not confirm that the child is ready.

Both framing modes use a bounded reader and pass notifications to the
registered callback. Commands, arguments, environment values and protocol
payloads are excluded from events.
