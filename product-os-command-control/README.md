# Product OS : Command Control

[![Crates.io](https://img.shields.io/crates/v/product-os-command-control)](https://crates.io/crates/product-os-command-control)
[![Documentation](https://docs.rs/product-os-command-control/badge.svg)](https://docs.rs/product-os-command-control)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-command-control)

Service discovery, health monitoring, and workload coordination for Product OS servers.

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `std_base` | Yes | Standard library support. Pulls in core Product OS dependencies with their defaults. |
| `framework_axum` | Yes | Use Axum as the HTTP framework (forwarded to router and capabilities). |
| `framework_flow` | No | Use Flow as the HTTP framework (forwarded to router and capabilities). |
| `monitor` | Yes (via `std_base`) | Enable the monitoring service via `product-os-monitoring`. |
| `tokio` | No | Enable the Tokio async executor via `product-os-async-executor`. |
| `distributed` | No | Enable distributed node discovery and communication (placeholder). |
| `relational_store` | No | Base relational store support from `product-os-store`. |
| `postgres_store` | No | PostgreSQL relational store (enables `relational_store`). |
| `sqlite_store` | No | SQLite relational store (enables `relational_store`). |
| `redis_key_value_store` | No | Redis key-value store. |
| `memory_key_value_store` | No | In-memory key-value store. |
| `file_key_value_store` | No | File-based key-value store. |
| `redis_queue_store` | No | Redis queue store. |
| `memory_queue_store` | No | In-memory queue store. |

The `default` feature set is `["std_base", "framework_axum"]`.


## Features

- **Secure Communication**: ML-KEM-768 key encapsulation for establishing shared node secrets
- **Service Discovery**: Automatic node registration and discovery
- **Load Balancing**: Routes requests to available nodes based on capabilities
- **Health Monitoring**: Pulse checks and automatic failure detection
- **Feature Management**: Dynamic feature and service registration
- **No-std Compatible Structure**: Uses `no_std_compat` for structural no_std compatibility, though the crate currently requires an allocator and OS-level features (e.g., machine-uid, networking)

## Installation

Add Product OS : Command and Control to your `Cargo.toml`:

```toml
[dependencies]
product-os-command-control = { version = "0.0.39" }
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Quick Start

```rust
use product_os_command_control::ProductOSController;
use product_os_command_control::CommandControl;
use product_os_security::certificates::Certificates;

async fn example() {
    // Create configuration and certificates
    let config = CommandControl::default();
    let certs = Certificates::new_self_signed(
        vec![("CN".to_string(), "localhost".to_string())],
        None, None, None, None, None,
    );

    // Initialize the controller
    let controller = ProductOSController::new(
        config,
        certs,
        None, // Optional key-value store
    );

    // Access the registry
    let registry = controller.get_registry();
    let my_node = registry.get_me();
    println!("Node ID: {}", my_node.get_identifier());
}
```

## Architecture

The command and control system consists of several key components:

- **ProductOSController**: Main coordinator that manages nodes and services
- **Registry**: Tracks available nodes and their capabilities
- **Node**: Represents a single server instance in the cluster
- **Commands**: Structured way to send instructions to remote nodes

## Security

Node-to-node transport uses Product OS Security's restricted TLS configuration. The command-control authentication flow uses ML-KEM-768 to establish shared channel keys, with HMAC for message authentication. TLS certificate signatures use ML-DSA-65.

## Service Management

```rust
use product_os_command_control::ProductOSController;
use std::sync::Arc;

async fn manage_services(controller: &mut ProductOSController) {
    // Add a service
    let service = /* ... */;
    controller.add_service(service).await;

    // Start all services
    controller.start_services().await;

    // Start a specific service
    controller.start_service("my-service").await;

    // Stop a service
    controller.stop_service("my-service").await;
}
```

## Node Discovery

```rust
use product_os_command_control::ProductOSController;

async fn discover(controller: &mut ProductOSController) {
    // Discover other nodes in the cluster
    controller.discover_nodes().await;

    // Get the registry with all known nodes
    let registry = controller.get_registry();
}
```

## Documentation

Full API documentation is available at [docs.rs/product-os-command-control](https://docs.rs/product-os-command-control).

## Testing

```bash
# Check the default Axum configuration
cargo check --release

# Check the Flow configuration
cargo check --release --no-default-features --features std_base,framework_flow

# Generate documentation
cargo doc --release --open
```

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
## Structured diagnostics

Authentication events require a reason and reviewed explanation. Operation events
also require operation, outcome, and stage; registry diagnostics retain operation,
stage, and typed storage causes. Explanations cover verification/key exchange,
controller contention, scheduling, presence, service health, response handling,
and registry state without exporting credentials, node IDs, or raw payloads.

Command/query HTTP responses distinguish 2xx completion, 4xx rejection, other
unexpected statuses, and missing status. HTTP success does not itself establish
an application-level command result. Typed request errors preserve timeout, URI,
TLS, and body categories at command, query, key-exchange, pulse, and announcement
boundaries. Raw backend messages are not included in events.

Registry serialization failures are separate from writes. Stored-node decode
failures return no node with a diagnostic instead of panicking. Invalid stored
routes are reported and skipped. Missing values/rows use a Debug registry event;
backend failures remain Error. Authentication denial and operation rejection use
Warn; frequent successful operations remain Debug in the shared default policy.
Custom consumers should validate coverage against `events::ALL`.

Complete scenario counts/durations, deeper security/service causes, recovery and
retry outcomes, source pointers, and all downstream policy/filter checks remain
rollout work.

### Monitor health

With the `monitor` feature enabled, the controller checks sample freshness on
each scheduled pass. The default maximum age is twice the monitor interval.
Failed probes do not reset freshness or clear an existing threshold alert.
The controller emits a transition once when a sample becomes stale and again
when a successful sample restores freshness.

Hosts can set utilization thresholds before starting the controller.

```rust,ignore
use std::time::Duration;
use product_os_command_control::monitor_health::{MonitorHealthPolicy, Threshold};

let cpu = Threshold::new(80_000, 60_000)?; // 80% entry, 60% recovery
let memory = Threshold::new(90_000, 70_000)?;
controller.set_monitor_health_policy(MonitorHealthPolicy::new(
    Duration::from_secs(120), Some(cpu), Some(memory),
)?);
```

Threshold values are thousandths of a percent. CPU is the average since
process start and can exceed 100% on multiple cores. Threshold transitions use
the existing command-control operation events. Numeric measurements are emitted
by the Monitoring hook on the same sampling pass. Freshness is evaluated when
the scheduled pass returns, so a stopped or blocked scheduler needs an external
watchdog. The shared policy routes degradation to Warn and recovery to Debug.
