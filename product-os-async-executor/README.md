# Product OS Async Executor

[![Crates.io](https://img.shields.io/crates/v/product-os-async-executor)](https://crates.io/crates/product-os-async-executor)
[![Documentation](https://docs.rs/product-os-async-executor/badge.svg)](https://docs.rs/product-os-async-executor)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-async-executor)

Async executor and timer traits with selectable runtime implementations.

## Feature flags

| Feature | Default | Description |
|---------|---------|-------------|
| `exec_async_std` | no | Enables: async-std, async-std/default |
| `exec_embassy` | no | Enables: embassy-executor, embassy-time |
| `exec_smol` | no | Enables: smol |
| `exec_tokio` | no | Enables: tokio, tokio/time, tokio/rt |
| `hyper_executor` | no | Hyper integration. Pair with an `exec_*` feature (e.g. `exec_tokio`) |
| `moment` | no | Time abstraction utilities |

**`default` features:** `chrono/clock`

## Installation

```toml
[dependencies]
product-os-async-executor = "0.0.23"
```

## Documentation

Full API documentation is available at [docs.rs/product-os-async-executor](https://docs.rs/product-os-async-executor).

## Features

- Choose Tokio, Smol or async-std through feature flags.
- Use common executor, timer and asynchronous I/O traits across runtimes.
- Enable Hyper integration with an executor feature.
- Use the core traits with `no_std` and `alloc`.

## Installation examples

Add Product OS Async Executor to your `Cargo.toml`:

```toml
[dependencies]
product-os-async-executor = { version = "0.0.23", features = ["exec_tokio"] }
tokio = { version = "1", features = ["rt", "rt-multi-thread", "macros", "time"] }
```

## Quick start

### Using with Tokio

```rust
use product_os_async_executor::{Executor, ExecutorPerform, TokioExecutor};

#[tokio::main]
async fn main() {
    // Create an executor context
    let executor = TokioExecutor::context().await.unwrap();

    // Spawn a task
    let result = TokioExecutor::spawn_in_context(async {
        42
    }).await;

    assert!(result.is_ok());
}
```

### Using Timers

```rust
use product_os_async_executor::{Timer, TokioExecutor};

#[tokio::main]
async fn main() {
    // One-shot timer
    let mut once = TokioExecutor::once(1000).await;
    once.tick().await; // Waits ~1 second

    // Interval timer
    let mut interval = TokioExecutor::interval(100).await;
    interval.tick().await; // Waits ~100ms
}
```

## Core traits

### Executor

The `Executor` trait provides a unified interface for creating and managing executor contexts:

```rust
use product_os_async_executor::{Executor, TokioExecutor};

#[tokio::main]
async fn main() {
    let executor = TokioExecutor::context().await.unwrap();
    executor.enter_context().await;
}
```

### ExecutorPerform

The `ExecutorPerform` trait provides methods for spawning and blocking on tasks:

```rust
use product_os_async_executor::{ExecutorPerform, TokioExecutor};

#[tokio::main]
async fn main() {
    let task = TokioExecutor::spawn_in_context(async {
        println!("Hello from spawned task!");
        42
    }).await;

    assert!(task.is_ok());
}
```

### Timer

The `Timer` trait provides cross-runtime timer functionality:

```rust
use product_os_async_executor::{Timer, TokioExecutor};

#[tokio::main]
async fn main() {
    // One-shot timer
    let mut once = TokioExecutor::once(1000).await;
    once.tick().await; // Waits ~1 second

    // Interval timer
    let mut interval = TokioExecutor::interval(100).await;
    interval.tick().await; // Waits ~100ms
}
```

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
