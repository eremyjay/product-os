# Product OS Monitoring

[![Crates.io](https://img.shields.io/crates/v/product-os-monitoring)](https://crates.io/crates/product-os-monitoring)
[![Documentation](https://docs.rs/product-os-monitoring/badge.svg)](https://docs.rs/product-os-monitoring)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-monitoring)

System and process monitoring with structured statistics and byte formatting.

## Feature flags

- `std` (default): Enables standard library support
- `logging` (default): Enables `tracing`-based logging for deprecated API

### Minimal Configuration (no_std)

For `no_std` environments:

```toml
[dependencies]
product-os-monitoring = { version = "0.0.13", default-features = false }
```

### With Logging Only

```toml
[dependencies]
product-os-monitoring = { version = "0.0.13", default-features = false, features = ["std", "logging"] }
```

## Installation

```toml
[dependencies]
product-os-monitoring = "0.0.13"
```

## Documentation

Full API documentation is available at [docs.rs/product-os-monitoring](https://docs.rs/product-os-monitoring).

## Overview

System and process monitoring for `std` and `no_std` targets.

Monitoring provides system memory and process statistics. Use structured return types for new code. Logging-only functions remain available for compatibility.

## Features

- Read system memory and per-process CPU and memory statistics.
- Use structured results for new code. The logging API remains available for compatibility.
- Format byte counts and enable optional backends through feature flags.
- Use the core functionality with `no_std`.

## Usage

### Structured return types

The new API returns `Result` types with structured data, providing better error handling and flexibility:

```rust
use product_os_monitoring::{memory_usage_info, process_statistics_info};

fn main() {
    // Get system memory information
    match memory_usage_info() {
        Ok(info) => {
            println!("Memory Usage:");
            println!("  Used: {} bytes", info.used);
            println!("  Formatted: {}", info.used_formatted);
            println!("  Percentage: {:.2}%", info.percent);
        }
        Err(e) => eprintln!("Error reading memory: {}", e),
    }

    // Get current process statistics
    match process_statistics_info(None) {
        Ok(stats) => {
            println!("\nProcess Statistics (PID {}):", stats.pid);
            println!("  RSS: {}", stats.memory.rss_formatted);
            println!("  VMS: {}", stats.memory.vms_formatted);
            println!("  Memory: {:.2}%", stats.memory.percent);
            println!("  CPU: {:.2}%", stats.cpu_percent);
        }
        Err(e) => eprintln!("Error reading process: {}", e),
    }

    // Get statistics for a specific process
    match process_statistics_info(Some(1234)) {
        Ok(stats) => println!("Process 1234 found: {:?}", stats),
        Err(e) => eprintln!("Error: {}", e),
    }
}
```

### Byte formatting

```rust
use product_os_monitoring::format_bytes;

let bytes = 1_073_741_824;
println!("{}", format_bytes(bytes)); // "1.00 GB"
```

### Logging API (deprecated)

The original API logs output using the `tracing` crate and is maintained for backward compatibility:

```rust
use product_os_monitoring::{memory_usage, process_statistics};
use tracing_subscriber;

fn main() {
    // Initialize tracing subscriber
    tracing_subscriber::fmt::init();

    // These functions log output at INFO level
    memory_usage();
    process_statistics(None); // Current process
    process_statistics(Some(1234)); // Specific PID
}
```

**Note**: These functions are deprecated. Consider migrating to the structured API.

## Platform support

The `psutil` backend supports:
- Linux
- macOS  
- Windows (limited support)

## Migration guide

### From v0.0.x to v0.1.x

The old API (v0.0.x) only logged output:

```rust
// Old API - only logs, no return value
memory_usage();
process_statistics(None);
```

The new API (v0.1.x) returns structured data:

```rust
// New API - returns Result with structured data
if let Ok(info) = memory_usage_info() {
    println!("Used: {}", info.used_formatted);
}

if let Ok(stats) = process_statistics_info(None) {
    println!("CPU: {}%", stats.cpu_percent);
}
```

The structured API provides the following.
- Better error handling with `Result` types
- Access to raw data for custom formatting
- No dependency on `tracing` initialization
- More testable code

## Error handling

The library provides a custom `MonitoringError` enum:

```rust
use product_os_monitoring::{process_statistics_info, MonitoringError};

match process_statistics_info(Some(9999)) {
    Ok(stats) => println!("Success: {:?}", stats),
    Err(MonitoringError::ProcessNotFound(pid)) => {
        eprintln!("Process {} not found", pid);
    }
    Err(MonitoringError::ProcessReadError(msg)) => {
        eprintln!("Failed to read process: {}", msg);
    }
    Err(e) => eprintln!("Error: {}", e),
}
```

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Structured sampling outcomes

Hook-aware probes emit `product_os.monitoring.sample` for numeric measurements.
Keep frequent samples at Debug or Trace, or route them to a metrics sink.
Failed and partial probes use Warn. Events include the resource, stage, reason,
explanation and count of valid samples.

A process probe can return valid RSS and CPU measurements even if total
memory is unavailable. In that case, it omits the RSS percentage and returns
`MemoryReadError`. An absent measurement means unavailable.

CPU time is cumulative. `cpu_percent_milli` and `ProcessStats::cpu_percent`
report average utilization since process start, which can exceed 100% for a
multithreaded process.

Each call performs one probe. Hosts own sampling intervals, thresholds and
staleness detection. Handle `MonitoringError::ProbeFailure(ProbeFailureKind)`
in exhaustive matches.
