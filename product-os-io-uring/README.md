# Product OS IO Uring

[![Crates.io](https://img.shields.io/crates/v/product-os-io-uring)](https://crates.io/crates/product-os-io-uring)
[![Documentation](https://docs.rs/product-os-io-uring/badge.svg)](https://docs.rs/product-os-io-uring)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-io-uring)

A TCP listener and worker runtime for Product OS.

- **Linux**: `io_uring` via `tokio-uring`, with optional **SQPOLL**, **IOPOLL**, and **kernel-registered buffers**
- **macOS and Windows**: Portable Tokio workers using kqueue or IOCP

Use [`product-os-async-executor`](https://crates.io/crates/product-os-async-executor) for task spawning and timers. HTTP servers can integrate through [`ConnectionHandler`](https://docs.rs/product-os-io-uring) without a dependency on Flow or Hyper.

## Scope

| Is | Is not |
|----|--------|
| Accept + worker topology | Hyper / Axum / Flow router |
| Linux io_uring + portable fallback | io_uring syscalls on macOS |
| SQPOLL / IOPOLL / registered buffers (Linux) | Drop-in replacement for `product-os-async-executor` |

## Platform matrix

| Capability | Linux | macOS | Windows |
|------------|-------|-------|---------|
| `AcceptServer::run` | io_uring (Auto) | tokio | tokio |
| `SO_REUSEPORT` | yes | yes | best-effort (`SO_REUSEADDR`) |
| Core pin | yes | yes | best-effort |
| SQPOLL / IOPOLL | yes | ignored† | ignored† |
| Kernel registered buffers | yes | userspace pool only | userspace pool only |

† With `strict_uring_features(true)`, unsupported advanced options return an error instead of being ignored.

## Feature flags

| Feature | Default | Purpose |
|---------|---------|---------|
| `rt` | yes | Runtime helpers |
| `net` | yes | Listener + `AcceptServer` |
| `portable` | yes | Tokio backend |
| `affinity` | yes | CPU pinning |
| `advanced` | yes | SQPOLL / IOPOLL / registered buffers (Linux) |
| `bridge_tokio` | no | `AcceptedStream` → `tokio::net::TcpStream` |
| `tracing` | no | Diagnostics |

## Quick start

```toml
[dependencies]
product-os-io-uring = { version = "0.0.10", features = ["bridge_tokio"] }
```

```rust,no_run
use product_os_io_uring::{AcceptServer, BackendPreference, FnHandler, RuntimeConfig};
use std::net::SocketAddr;

fn main() -> Result<(), product_os_io_uring::Error> {
    let config = RuntimeConfig::builder()
        .workers(2)
        .backend(BackendPreference::Auto)
        .build();
    let server = AcceptServer::new(config)?;
    let addr: SocketAddr = "127.0.0.1:8080".parse().unwrap();
    server.run(addr, FnHandler::new(|_stream, peer| async move {
        println!("connection from {peer}");
    }))
}
```

## Tuning (Linux)

### SQPOLL

```rust
RuntimeConfig::builder()
    .sqpoll(100)           // idle timeout ms
    .sqpoll_cpu(0)         // optional: pin kernel poller
    .build();
```

Uses a kernel thread to poll the submission queue (higher CPU, fewer syscalls). Prefer **kernel ≥ 5.11** for unprivileged / non-fixed-file SQPOLL.

### IOPOLL

```rust
RuntimeConfig::builder().iopoll(true).build();
```

Busy-waits completions. Intended for **`O_DIRECT` block/file** workloads. Leave it off for typical TCP servers.

### Registered buffers

```rust
use product_os_io_uring::BufferPoolConfig;

RuntimeConfig::builder()
    .register_buffers(BufferPoolConfig::new(16 * 1024, 256))
    .build();
```

Registers a fixed buffer pool with each worker ring at start. Use the userspace [`buffer`](https://docs.rs/product-os-io-uring/latest/product_os_io_uring/fn.get_buffer.html) pool on all platforms for allocation reuse without kernel registration.

## Flow and Hyper integration

Enable `bridge_tokio`, convert the stream, then serve with hyper:

```rust,ignore
use product_os_io_uring::{into_tokio_tcp_stream, AcceptServer, FnHandler, RuntimeConfig};

let server = AcceptServer::new(RuntimeConfig::builder().workers(n).build())?;
server.run(addr, FnHandler::new(move |stream, _peer| {
    let router = router.clone();
    async move {
        let tokio_stream = into_tokio_tcp_stream(stream).expect("bridge");
        // hyper_util::rt::TokioIo::new(tokio_stream) + serve_connection(...)
        let _ = (tokio_stream, router);
    }
}))?;
```


## Kernel requirements

| Feature | Typical minimum |
|---------|-----------------|
| Basic io_uring | Linux 5.1+ (recommend **5.11+**) |
| Unprivileged SQPOLL | 5.11+ / 5.13+ (see kernel docs) |
| Provided / fixed buffers | 5.7+ (varies by API) |

## License

Apache License 2.0. See [LICENSE](https://github.com/eremyjay/product-os/blob/main/product-os-io-uring/LICENSE).

## Structured runtime diagnostics

Inject a `LogTrace` with `RuntimeConfig::builder().log_trace(hook)`.
Listener and affinity helpers also offer `_with_log_trace` variants.
The tracing adapter provides `product_os_io_uring_default_policy`.

Events identify configuration warnings, worker failures and listener stages.
I/O errors retain their original source. Optional buffer registration failure
is a warning, while strict mode fails the worker. `Auto` selects a backend by
platform and does not retry Linux initialization with the portable backend.

For runtime gauges, attach a `MetricTrace` through
`RuntimeConfig::builder().metric_trace(metrics)`. Active worker and connection
task gauges track the lifetimes of the runtime's own work. They do not measure
kernel queue depth.

### Worker shutdown

Accept workers are supervised together. If a worker exits or panics, the
others stop accepting and their threads are joined. A spawn failure also stops
workers already started. Panic reporting requires unwinding.

Use `shutdown_channel()` and `AcceptServer::run_with_shutdown` to request
shutdown. Workers wait for active handlers up to `drain_timeout`, which defaults
to five seconds. At the deadline, remaining handlers are cancelled. Handlers
must yield to the runtime for the deadline to take effect.
