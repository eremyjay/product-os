# Product OS : IO Uring

[![Crates.io](https://img.shields.io/crates/v/product-os-io-uring)](https://crates.io/crates/product-os-io-uring)
[![Documentation](https://docs.rs/product-os-io-uring/badge.svg)](https://docs.rs/product-os-io-uring)
[![Rust 1.81+](https://img.shields.io/badge/rust-1.81%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-io-uring)

Multi-backend TCP accept / runtime foundation for Product OS:

- **Linux**: `io_uring` via `tokio-uring`, with optional **SQPOLL**, **IOPOLL**, and **kernel-registered buffers**
- **macOS / Windows**: portable **tokio** workers (kqueue / IOCP) under the **same** `AcceptServer` API

This crate is **not** an async task executor. Use [`product-os-async-executor`](https://crates.io/crates/product-os-async-executor) for spawn/timers. This crate does **not** depend on Flow or hyper — HTTP servers integrate via [`ConnectionHandler`](https://docs.rs/product-os-io-uring).

## What this is / is not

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
product-os-io-uring = { version = "0.0.7", features = ["bridge_tokio"] }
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

Busy-waits completions. Intended for **`O_DIRECT` block/file** workloads — leave **off** for typical TCP accept servers.

### Registered buffers

```rust
use product_os_io_uring::BufferPoolConfig;

RuntimeConfig::builder()
    .register_buffers(BufferPoolConfig::new(16 * 1024, 256))
    .build();
```

Registers a fixed buffer pool with each worker ring at start. Use the userspace [`buffer`](https://docs.rs/product-os-io-uring/latest/product_os_io_uring/fn.get_buffer.html) pool on all platforms for allocation reuse without kernel registration.

## Integrating (Flow / hyper example)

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

Product OS Router `flow_perf_native` uses this pattern.

## Kernel requirements

| Feature | Typical minimum |
|---------|-----------------|
| Basic io_uring | Linux 5.1+ (recommend **5.11+**) |
| Unprivileged SQPOLL | 5.11+ / 5.13+ (see kernel docs) |
| Provided / fixed buffers | 5.7+ (varies by API) |

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

Apache License 2.0. See [LICENSE](https://github.com/eremyjay/product-os/blob/main/product-os-io-uring/LICENSE).


### Structured runtime diagnostics

Inject a `LogTrace` with `RuntimeConfig::builder().log_trace(hook)`; legacy
listener and affinity helpers remain silent unless their `_with_log_trace`
variants are used. The tracing adapter's `product_os_io_uring_default_policy`
and shared server resolver cover the complete producer manifest.

- Configuration warnings are Warn with `outcome=continued`; worker failures
  are Error with `outcome=failed`. Both carry a stable reason and a reviewed
  string explanation with investigation hints.
- Listener failures identify socket creation, address reuse, blocking mode,
  bind, listen, or nonblocking conversion. OS categories are preserved without
  exporting error strings, addresses, paths, or peer data.
- Runtime initialization, accept, and thread-spawn errors preserve their
  original I/O source. Linux registration errors now return `Error::Io` rather
  than flattening the OS cause into `BufferRegister(String)`; callers matching
  those variants should account for this more specific classification.
- Optional Linux buffer-registration failure is a configuration warning;
  strict mode fails the worker. Backend selection and individual worker
  readiness are Info events, and neither implies that all workers are ready.
- `Auto` selects by platform. It does not retry Linux initialization failures
  with the portable backend. Panic events do not export panic payloads or
  claim that other workers have stopped.

Remaining coverage includes native Linux runtime fault injection, task panic
observation inside connection handlers, per-worker correlation, startup timing,
shutdown/cancellation (the current API has no graceful shutdown controller),
sequential join supervision, missing-feature combinations, and host-specific
filter/delivery verification. Source pointers and opt-in sanitized stack reports
have not yet been wired into this crate. Ordinary event explanations never
include a raw stack trace.


Runtime configuration, worker-failure, and state descriptors now require all their
fields, including reason, reviewed explanation, outcome, backend, and the applicable
operation/stage. Incomplete events fail contract validation. Producer tests remove
each field from actual emitted events to verify that enforcement, and retain the
full manifest/default-consumer coverage check. This tightens the local contract;
custom downstream producers or policies must migrate with the descriptor update.

### Worker shutdown and failure handling

Accept workers are supervised together. A worker exit or panic stops the other
accept loops and joins their threads. A spawn failure also stops and joins
workers already started. Panic reporting requires unwinding in the host.

Use `shutdown_channel()` and `AcceptServer::run_with_shutdown` to request
shutdown from another thread. Workers stop accepting and wait for their active
handlers for the configured `drain_timeout` (five seconds by default). At the
deadline, remaining handlers are canceled. Drain events report the observed
completed, failed and interrupted totals. Handlers must yield to the runtime
for the deadline to take effect.
