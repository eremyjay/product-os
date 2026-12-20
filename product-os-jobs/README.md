# Product OS : Jobs

[![Crates.io](https://img.shields.io/crates/v/product-os-jobs)](https://crates.io/crates/product-os-jobs)
[![Documentation](https://docs.rs/product-os-jobs/badge.svg)](https://docs.rs/product-os-jobs)
[![Rust 1.94+](https://img.shields.io/badge/rust-1.94%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

Scheduling and durable job orchestration primitives for Rust services. Define
triggers, reconcile schedules, dispatch runs, and record outcomes using
in-memory, file-backed, or optional relational storage.

## Installation

```toml
[dependencies]
product-os-jobs = "0.0.1"
serde_json = "1"
```

For local source, use a path dependency pointing to this directory.

## Quick start

This example reconciles an immediate schedule and records a demonstration
dispatch. Replace the dispatcher with your execution integration.

```rust
use product_os_jobs::{
    DispatchReceipt, InMemorySchedulerStore, JobDispatcher, JobSpec, ScheduleSpec,
    ScheduledRun, SchedulerEngine, SystemClock, TriggerSpec,
};

struct PrintDispatcher;

impl JobDispatcher for PrintDispatcher {
    fn dispatch(&self, run: &ScheduledRun) -> product_os_jobs::Result<DispatchReceipt> {
        println!("Dispatching {}", run.job.job_type);
        Ok(DispatchReceipt {
            run_id: run.id,
            execution_id: run.id,
        })
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let store = InMemorySchedulerStore::new();
    let engine = SchedulerEngine::new(SystemClock, store.clone(), PrintDispatcher, store);
    let schedule = ScheduleSpec::new(
        "startup",
        TriggerSpec::Immediate,
        JobSpec::new("maintenance.compact", serde_json::json!({})),
    );
    engine.register_schedule(schedule)?;
    engine.reconcile_due_schedules(10)?;
    engine.dispatch_ready_runs(10)?;
    Ok(())
}
```

The in-memory store is intended for tests and examples. A dispatcher must
provide its own execution and completion handling.

## Features

| Cargo feature | Default | Description |
| --- | --- | --- |
| `daemon` | yes | Integrates with `product-os-daemon` |
| `relational-store` | no | Enables the relational scheduler adapter |
| `relational-sqlite-tests` | no | Enables SQLite integration tests |
| `distributed-tracing` | no | Enables OpenTelemetry integration |

Disable default features to omit the daemon integration.

```toml
[dependencies]
product-os-jobs = { version = "0.0.1", default-features = false }
```

## Scheduling

Triggers include immediate, one-time, interval, five-field cron with IANA
time zones, calendar, and externally evaluated events. Schedules support
misfire and recovery policies. Runs support priorities, dependencies,
concurrency limits, idempotency keys, and configurable retry policies.
Dispatchers must explicitly opt in to retrying failed operations.

## Storage and coordination

### Production storage

Use [`IndexedSchedulerStore`](src/indexed_store.rs) for single-writer file-backed deployments. The plain [`FileSchedulerStore`](src/storage.rs) scans all run files on hot paths and is intended for tests only.

### Single-writer constraint

The embedded JSON backend assumes **one scheduler process** owns the store directory. Do not run multiple daemons against the same path.

### Relational storage

Enable `product-os-jobs/relational-store` and the desired backend feature on
`product-os-store`, such as `postgres_relational_store` or
`sqlite_relational_store` on your direct `product-os-store` dependency. Construct an unconnected `ProductOSRelationalStore`
with `try_new`, then pass it to `RelationalSchedulerStore::new`. The adapter
connects and creates its tables and indexes if they do not exist. Clone it for
the scheduler's `SchedulerStore` and `LeaseManager` arguments.

The adapter uses an isolated worker to bridge the synchronous scheduler API to
the asynchronous store API. PostgreSQL and SQLite use the same SQL. Payloads
and arbitrary strings are stored as hexadecimal text. The database user needs
permission to create the `product_os_job_*` tables and indexes.

### Coordinated scheduling

For multiple scheduler instances, use
[`CoordinatedScheduler`](src/coordination.rs) with the relational store.
Use this API exclusively against the database. The legacy `SchedulerEngine`
and direct `SchedulerStore` / `LeaseManager` writes bypass coordination.
Drain legacy workers before switching and reconcile any in-flight legacy
executions separately.

Each instance can run the following operations periodically.

1. `reconcile` advances schedules and inserts occurrences in one transaction.
2. `prepare` claims eligible runs and records dispatch intents atomically.
3. `deliver_one` relays an intent and records its execution ID.
4. `recover` requeues expired claims. Running executors call `renew` before
   expiry and return the claim identity and execution ID to `complete`.

Implement `IdempotentDispatcher` so repeated delivery of
`DispatchIntent::idempotency_key()` returns the same execution ID. When a
claim is replaced, the executor must associate completion with the current
claim. Retry completion callbacks that arrive before the dispatch receipt is
persisted. A stale or expired claim cannot complete or renew. Administrative
`cancel` invalidates the claim; stopping external work remains the executor's
responsibility.

The default `daemon` feature provides `DaemonIdempotentDispatcher` for
`product-os-daemon`. It submits with the run's stable idempotency key and
polls execution status. Completion uses the current claim from the scheduler
database, including after redelivery or a daemon restart.

```rust,ignore
use std::time::Duration as Timeout;
use chrono::Duration;
use product_os_jobs::{DaemonIdempotentDispatcher, DaemonListenAddr, SystemClock};
use product_os_jobs::coordination::CoordinatedScheduler;

// `store` is a RelationalSchedulerStore connected to the shared database.
let dispatcher = DaemonIdempotentDispatcher::new(
    DaemonListenAddr::Tcp(([127, 0, 0, 1], 9845).into()),
    Timeout::from_secs(5),
)?;
let scheduler = CoordinatedScheduler::new(SystemClock, store, dispatcher, "scheduler-1");
// Run these periodically, along with reconciliation.
scheduler.recover(100)?;
scheduler.prepare(100, Duration::minutes(5))?;
while scheduler.deliver_one(Duration::seconds(30))? {}
let report = scheduler.poll_daemon_completions(100, Duration::minutes(5))?;
// Inspect report.errors and retry on the next pass.
```

All dispatchers must target the same logical daemon with its persistent job
directory retained. Independent daemon instances with separate directories
cannot deduplicate each other's submissions. Retryable job types can be
explicitly enabled with `with_retryable_job_types`. Poll often enough to
renew live claims before expiry.

Schedule revisions, occurrence uniqueness, queue admission, keyed concurrency
limits, completion effects and outbox state are coordinated in database
transactions. Lease deadlines use the database clock. Coordinated writes
serialize on one database row, which limits write throughput. PostgreSQL and
SQLite share the SQL except for their clock expressions. External side effects
require executor deduplication or downstream fencing for safe redelivery.
Validate the PostgreSQL backend against your deployment before production rollout.

## Scheduler diagnostics

`dispatch_ready_runs_with_log_trace` and `complete_run_with_log_trace`
accept a caller-owned hook. Existing methods use a no-op hook. Host policies
can validate `events::ALL` against `events::KEYS`.

Events describe returned dispatch, save, lease, and retry-enqueue calls. A
dispatch can return before saving the run fails, and lease release can fail
after a dispatch rejection. These counts do not establish exactly-once
execution or crash durability. Backend messages and job payloads are excluded.

## Development

Run the checks from this crate’s directory with Rust 1.94 or newer.

```bash
cargo test --release
cargo test --release --no-default-features
cargo test --release --features relational-sqlite-tests
cargo clippy --release --all-targets --all-features
cargo package --locked --allow-dirty --no-verify
```

The opt-in daemon restart test requires permission to bind a local Unix socket.

```bash
cargo test --release --features relational-sqlite-tests --test daemon_coordination -- --ignored
```

## License

[Apache-2.0](https://www.apache.org/licenses/LICENSE-2.0). See the bundled `LICENSE` file.
