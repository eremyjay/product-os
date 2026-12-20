# Product OS : Async Executor

[![Crates.io](https://img.shields.io/crates/v/product-os-async-executor)](https://crates.io/crates/product-os-async-executor)
[![Documentation](https://docs.rs/product-os-async-executor/badge.svg)](https://docs.rs/product-os-async-executor)
[![Rust 1.81+](https://img.shields.io/badge/rust-1.81%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-async-executor)

Async executor and timer traits with selectable runtime implementations.

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `exec_async_std` | no | Enables: async-std, async-std/default |
| `exec_embassy` | no | Enables: embassy-executor, embassy-time |
| `exec_smol` | no | Enables: smol |
| `exec_tokio` | no | Enables: tokio, tokio/time, tokio/rt |
| `hyper_executor` | no | Hyper integration — pair with an `exec_*` feature (e.g. `exec_tokio`) |
| `moment` | no | Time abstraction utilities |

**`default` features:** `chrono/clock`


## Installation

```toml
[dependencies]
product-os-async-executor = "0.0.22"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-async-executor](https://docs.rs/product-os-async-executor).




## Features

- **Generic Executor Traits**: Define common interfaces for working with different async runtimes
- **Runtime Support**: Select Tokio, Smol, or async-std with feature flags
- **Timer Support**: One-time and interval timers that work across runtimes
- **Async I/O Traits**: `AsyncRead` and `AsyncWrite` traits for cross-runtime I/O
- **No-std Support**: Works in `no_std` environments with alloc
- **Hyper Integration**: Optional executor integration for Hyper

## Installation

Add Product OS : Async Executor to your `Cargo.toml`:

```toml
[dependencies]
product-os-async-executor = { version = "0.0.22", features = ["exec_tokio"] }
tokio = { version = "1", features = ["rt", "rt-multi-thread", "macros", "time"] }
```

## Quick Start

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

## Core Traits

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

## Testing

```bash
# Run tests with Tokio executor
cargo test --release --features exec_tokio

# Run tests with all features
cargo test --release --all-features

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
