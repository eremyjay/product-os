# Product OS Daemon

[![Crates.io](https://img.shields.io/crates/v/product-os-daemon)](https://crates.io/crates/product-os-daemon)
[![Documentation](https://docs.rs/product-os-daemon/badge.svg)](https://docs.rs/product-os-daemon)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-daemon)

A standalone daemon with a job queue, file persistence, and a client SDK.

## Feature flags

| Feature | Description |
|---------|-------------|
| *(none)* | Core daemon, client, and job APIs only. |
| `service` | Shared service-install types; [`service::execute`](https://docs.rs/product-os-daemon/latest/product_os_daemon/service/fn.execute.html) returns `NoBackendForTarget` unless a platform feature below is also enabled for the target OS. |
| `service-linux` | systemd user/system units on Linux (`systemctl`). |
| `service-macos` | launchd LaunchAgents / LaunchDaemons on macOS (`launchctl`). |
| `service-windows` | Windows SCM (install/start/stop) via `windows-service`, plus [`service::windows_host`](https://docs.rs/product-os-daemon/latest/product_os_daemon/service/windows_host/index.html) for the service process entry. |
| `service-clap` | Optional `clap` [`ServiceSubcommand`](https://docs.rs/product-os-daemon/latest/product_os_daemon/service/clap_args/enum.ServiceSubcommand.html) enum to flatten into your CLI. |

Enable the backend that matches your build target, for example:

```toml
product-os-daemon = { version = "0.0.10", features = ["service-linux"] }
```

### OS services (systemd / launchd / SCM)

Use [`product_os_daemon::service`](https://docs.rs/product-os-daemon/latest/product_os_daemon/service/index.html) to install and control a long-running binary:

1. Build a binary that runs [`DaemonServer::start_without_signals`](https://docs.rs/product-os-daemon/latest/product_os_daemon/struct.DaemonServer.html#method.start_without_signals) (or [`start_with_external_shutdown`](https://docs.rs/product-os-daemon/latest/product_os_daemon/struct.DaemonServer.html#method.start_with_external_shutdown) when the supervisor does not deliver Unix signals).
2. Fill [`ServiceInstallSpec`](https://docs.rs/product-os-daemon/latest/product_os_daemon/service/struct.ServiceInstallSpec.html) with an absolute `program` path, `service_id`, `display_name`, and `run_arguments` (for example `vec!["run".into()]`).
3. Call [`service::execute(ServiceCommand::Install(...), &spec)`](https://docs.rs/product-os-daemon/latest/product_os_daemon/service/fn.execute.html) from your CLI.

**Privileges:** [`ServiceScope::User`](https://docs.rs/product-os-daemon/latest/product_os_daemon/service/enum.ServiceScope.html) is the default (per-user systemd units, `~/Library/LaunchAgents`). [`ServiceScope::System`](https://docs.rs/product-os-daemon/latest/product_os_daemon/service/enum.ServiceScope.html) targets system-wide paths and usually requires root or Administrator.

### Windows service setup

1. Choose a listener. Use `DaemonListenAddr::Tcp` for a loopback TCP address.
   For an ephemeral port, the daemon writes its bound address next to the PID
   file. Read it with `DaemonClient::read_tcp_addr_file`.
2. For a named pipe, use `DaemonListenAddr::named_pipe` with a logical name or
   a full path such as `\\.\pipe\MyDaemon`. Named pipes do not use the TCP
   address file.
3. Install the service with `windows_host::WINDOWS_SERVICE_ENTRY_ARG` at the
   start of `run_arguments`. The installer adds it automatically.
4. In `main`, call `windows_host::try_dispatch_windows_service` before the
   interactive CLI. When it returns `Some`, the thread blocks in the service
   dispatcher until shutdown.

## Installation

```toml
[dependencies]
product-os-daemon = "0.0.10"
```

## Documentation

Full API documentation is available at [docs.rs/product-os-daemon](https://docs.rs/product-os-daemon).

## Overview

A standalone, domain-agnostic daemon library for Rust that provides:

- **Unix domain socket, TCP loopback, or (on Windows) a named pipe** transport with the same length-prefixed JSON protocol
- **Generic job queue** with submit, track, cancel, and wait semantics
- **File-based persistence** for jobs (JSON) and logs (JSONL)
- **Crash recovery**. Jobs that were running when the daemon crashed are re-queued on restart
- **Per-job log streaming**. Append-only log files that clients can tail in real time
- **Client SDK**. `DaemonClient` with async methods for all operations
- **PID file management**. Detect stale daemons and prevent duplicate instances
- **Signal handling**. Graceful shutdown on SIGTERM/SIGINT

## Architecture

Implement `JobHandler` and register handlers at startup to define how the daemon runs jobs.

```
┌──────────┐ UDS / TCP / pipe ┌──────────────┐
│  Client   │ ──────────────► │ DaemonServer │
│  (SDK)    │ ◄────────────── │              │
└──────────┘   JSON frames    │  ┌────────┐  │
                              │  │  Job   │  │
                              │  │Manager │  │
                              │  └───┬────┘  │
                              │      │       │
                              │  ┌───▼────┐  │
                              │  │  Job   │  │
                              │  │ Store  │  │
                              │  └────────┘  │
                              └──────────────┘
```

## Quick start

### 1. Define a job handler

```rust
use std::future::Future;
use std::pin::Pin;
use product_os_daemon::{JobHandler, JobLogger, Job};

struct EchoHandler;

impl JobHandler for EchoHandler {
    fn handle<'a>(
        &'a self,
        job: &'a Job,
        logger: &'a dyn JobLogger,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, String>> + Send + 'a>> {
        Box::pin(async move {
            logger.log_info("Processing echo job".to_string()).await;
            Ok(job.payload.clone())
        })
    }

    fn supported_job_types(&self) -> Vec<String> {
        vec!["echo".to_string()]
    }
}
```

### 2. Start the server

```rust
use std::sync::Arc;
use product_os_daemon::{DaemonListenAddr, DaemonServer, DaemonConfig, JobHandler};

#[tokio::main]
async fn main() {
    let config = DaemonConfig {
        listen: {
            #[cfg(unix)]
            {
                DaemonListenAddr::Unix("/tmp/my-daemon.sock".into())
            }
            #[cfg(all(not(unix), not(windows)))]
            {
                DaemonListenAddr::Tcp(([127, 0, 0, 1], 9753).into())
            }
            #[cfg(windows)]
            {
                DaemonListenAddr::named_pipe("my-daemon").expect("pipe name")
            }
        },
        jobs_dir: "/tmp/my-daemon/jobs".into(),
        pid_file: "/tmp/my-daemon.pid".into(),
        max_concurrent_jobs: 10,
        shutdown_timeout_secs: 30,
    };

    let handlers: Vec<Arc<dyn JobHandler>> = vec![Arc::new(EchoHandler)];
    DaemonServer::start(config, handlers).await.unwrap();
}
```

### 3. Use the client SDK

```rust
use product_os_daemon::{DaemonClient, DaemonListenAddr};

#[tokio::main]
async fn main() {
    #[cfg(unix)]
    let client = DaemonClient::new(DaemonListenAddr::Unix("/tmp/my-daemon.sock".into()));
    #[cfg(all(not(unix), not(windows)))]
    let client = DaemonClient::new(DaemonListenAddr::Tcp(([127, 0, 0, 1], 9753).into()));
    #[cfg(windows)]
    let client = DaemonClient::new(DaemonListenAddr::named_pipe("my-daemon").expect("pipe name"));

    // Submit a job
    let job_id = client
        .submit_job("echo", serde_json::json!({"message": "hello"}))
        .await
        .unwrap();

    // Wait for completion
    let job = client.wait_for_job(job_id, Some(30)).await.unwrap();
    println!("Result: {:?}", job.result);

    // Stream logs
    let (entries, has_more) = client.stream_logs(job_id, 0).await.unwrap();
    for entry in entries {
        println!("[{}] {}", entry.level, entry.message);
    }
}
```

If a client may retry a submission after losing the RPC response, use a stable
idempotency key for that logical submission:

```rust
let job_id = client
    .submit_job_idempotent(
        "echo",
        serde_json::json!({"message": "hello"}),
        "example:hello:request-17",
    )
    .await?;
```

Submitting the same key, job type, and payload again returns the original job
ID. Reusing the key with a different job type or payload is rejected. The key
is stored in daemon-owned job metadata and is not added to the handler payload
or returned job record.

## Wire Protocol

All messages are framed with a 4-byte big-endian length prefix followed by a JSON payload:

```
[4 bytes: length (big-endian u32)] [N bytes: JSON]
```

### Request types

| Request | Description |
|---------|-------------|
| `SubmitJob` | Submit a new job for execution |
| `SubmitJobIdempotent` | Submit or resolve a job by a stable idempotency key |
| `GetJob` | Get details of a specific job |
| `ListJobs` | List jobs with optional status filter and limit |
| `CancelJob` | Cancel a running or queued job |
| `StreamLogs` | Get log entries starting from an index |
| `WaitForJob` | Block until a job reaches terminal status |
| `GetResult` | Get the result of a completed job |
| `DaemonStatus` | Query daemon health and statistics |
| `Shutdown` | Request graceful shutdown |

### Response types

| Response | Description |
|----------|-------------|
| `JobSubmitted` | Contains the UUID of the submitted job |
| `JobDetail` | Full job details |
| `JobList` | List of jobs |
| `JobCancelled` | Confirmation of cancellation |
| `LogEntries` | Log entries with `has_more` indicator |
| `JobResult` | Status, result value, and error |
| `Status` | Running/queued/total counts and uptime |
| `Ok` | Generic success |
| `Error` | Error message |

## Job Lifecycle

```
Queued ──► Running ──► Completed
                  ├──► Failed
                  └──► Cancelled
```

- **Queued**: Job is submitted and waiting for a handler slot.
- **Running**: A handler is actively processing the job.
- **Completed**: Handler returned a result successfully.
- **Failed**: Handler returned an error.
- **Cancelled**: Job was cancelled by the user or system.

## Persistence

- **Job files**: Each job is stored as `{uuid}.json` in the configured jobs directory. Atomic writes (temp file + rename) prevent corruption.
- **Log files**: Each job's logs are stored as `{uuid}.log` in JSONL format (one entry per line). Append-only for efficient streaming.
- **Crash recovery**: On startup, any jobs with `Running` status are re-queued to `Queued` and re-executed.

## Modules

| Module | Description |
|--------|-------------|
| `job_types` | Core types: `Job`, `JobStatus`, `JobLogEntry`, `LogLevel` |
| `protocol` | `DaemonRequest`, `DaemonResponse`, framing helpers |
| `handler` | `JobHandler` and `JobLogger` traits |
| `handler_compat` | Deprecated re-exports for `async-trait` migration |
| `job_store` | File-based persistence for jobs and logs |
| `job_manager` | Job submission, execution, cancellation, and crash recovery |
| `listen` | `DaemonListenAddr` (Unix socket path, TCP socket address, or Windows named pipe) |
| `server` | `DaemonServer` and `DaemonConfig` |
| `client` | `DaemonClient` SDK |
| `pid` | PID file management |
| `signals` | Signal handling for graceful shutdown |
| `service` | OS service install/control (optional Cargo features. See **Feature Flags**) |
| `error` | `DaemonError` enum and `Result` type alias |

## Dependencies

- `tokio`. Async runtime (Unix sockets on Unix, TCP on all platforms)
- `serde` / `serde_json`. Serialization
- `uuid`. Job identifiers
- `chrono`. Timestamps
- `tracing`. Structured logging
- `tokio-util`. Cancellation tokens
- `thiserror`. Error derive macros

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Job-store diagnostics

Hosts can pass a Log Trace hook through `DaemonServer::start_with_log_trace`,
`DaemonServer::start_with_external_shutdown_and_log_trace`, or
`JobStore::new_with_log_trace`. The existing constructors retain their no-op
hook behavior. Hosts select policy for `events::STORE_ALL` and can validate
coverage using `events::STORE_KEYS`.

Storage failures report the operation, stage, elapsed time, typed cause and
confirmed write or deletion steps. Bulk reads report the number of skipped
records. Individual job operations carry the job UUID as trace context.
Paths, job payloads and log messages are excluded. A returned write step does
not establish crash durability.

Server diagnostics report listener readiness, shutdown and drain outcomes.
Request decode failures are rejections, while connection write failures report
unconfirmed response delivery. The events use transport categories without
addresses or request contents. Validate `events::SERVER_ALL` against
`events::SERVER_KEYS` alongside the store policy.
