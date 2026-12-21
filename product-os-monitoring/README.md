# Product OS : Monitoring

[![Crates.io](https://img.shields.io/crates/v/product-os-monitoring)](https://crates.io/crates/product-os-monitoring)
[![Documentation](https://docs.rs/product-os-monitoring/badge.svg)](https://docs.rs/product-os-monitoring)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-monitoring)

System and process monitoring with structured statistics and byte formatting.

## Feature Flags

- `std` (default): Enables standard library support
- `logging` (default): Enables `tracing`-based logging for deprecated API

### Minimal Configuration (no_std)

For `no_std` environments:

```toml
[dependencies]
product-os-monitoring = { version = "0.0.12", default-features = false }
```

### With Logging Only

```toml
[dependencies]
product-os-monitoring = { version = "0.0.12", default-features = false, features = ["std", "logging"] }
```


## Installation

```toml
[dependencies]
product-os-monitoring = "0.0.13"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-monitoring](https://docs.rs/product-os-monitoring).


## Overview

System and process monitoring for `std` and `no_std` targets.

Product OS : Monitoring provides functionality to monitor system memory usage and process statistics with both logging-only functions (for backward compatibility) and structured return types for more flexible usage.


## Features

- **System Memory Monitoring**: Track total memory usage and percentage
- **Process Statistics**: Monitor CPU and memory usage for specific processes  
- **No-std Support**: Core functionality works in `no_std` environments
- **Structured Return Types**: New API provides `Result` types with detailed information
- **Backward Compatible**: Original logging-based API preserved
- **Byte formatting**: Formats byte counts using logarithmic calculations
- **Feature-gated Dependencies**: Minimal dependency footprint

## Installation

Add Product OS: Monitoring to your `Cargo.toml`:

```toml
[dependencies]
product-os-monitoring = "0.0.13"
```

Or use cargo:

```bash
cargo add product-os-monitoring
```

## Usage

### Using Structured Return Types (Recommended)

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

### Byte Formatting Utility

```rust
use product_os_monitoring::format_bytes;

let bytes = 1_073_741_824;
println!("{}", format_bytes(bytes)); // "1.00 GB"
```

### Using Logging API (Deprecated)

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

## Platform Support

This crate uses `psutil` under the hood, which supports:
- Linux
- macOS  
- Windows (limited support)

## Migration Guide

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

**Benefits of migrating:**
- Better error handling with `Result` types
- Access to raw data for custom formatting
- No dependency on `tracing` initialization
- More testable code

## Error Handling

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

## Examples

See the [`examples/`](https://github.com/eremyjay/product-os/tree/main/product-os-monitoring/examples) directory for complete working examples:

- `basic_usage.rs` - Simple memory and process monitoring
- `error_handling.rs` - Error handling examples
- `custom_formatting.rs` - Using raw data for custom output

Run examples with:

```bash
cargo run --release --example basic_usage
```

## Performance

The library uses the following techniques:
- **Byte formatting**: Logarithmic calculation instead of iterative division
- **Memory use**: Uses references where possible to limit allocations
- **Zero-cost abstractions**: No runtime overhead for structured types

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

### Structured sampling outcomes

Hook-aware probes emit `product_os.monitoring.sample` for each numeric measurement.
Consumer policies should keep frequent sample points at Debug/Trace or route them to a
metrics sink. Map `sample.failed` and `sample.partial` to Warn and allow `resource`,
`stage`, `reason`, `explanation`, and `available_sample_count`. The producer `events::ALL`
manifest includes all three outcomes. No process IDs or raw OS error messages enter these events.

A process probe may obtain RSS and CPU measurements but fail to read total system
memory. It emits those valid measurements and a `sample.partial` event, omits the
RSS percentage, and returns `MemoryReadError`. Zero total memory is also rejected.
This replaces the previous denominator-of-one fallback. Consumers must treat an absent
measurement as unavailable, not zero. `cpu_seconds_milli` is cumulative CPU time in
milliseconds, not an instantaneous utilization percentage.
The `cpu_percent_milli` measurement and `ProcessStats::cpu_percent` report
average CPU utilization since process start. A multithreaded process can exceed
100%. Invalid elapsed times and counter overflow produce a partial failure.
Linux uses the boot-time clock and procfs start ticks. macOS uses the process
start timestamp and the system clock.

These APIs perform one probe per call. They do not own a sampling loop, thresholds,
staleness detection, or recovery state; hosts must implement those policies when using them.

Platform probe errors now expose `MonitoringError::ProbeFailure(ProbeFailureKind)`
for permission denial, unavailable probes, malformed data, invalid measurements,
unsupported platforms, missing features, and other read failures. This is an enum
addition: downstream exhaustive matches must handle the new variant. Legacy
string-bearing error variants remain supported, but event explanations never copy
those strings. Linux no longer substitutes missing CPU fields or invalid clock
values with zero/default measurements, or silently treats missing `SReclaimable`
as zero. These cases return typed errors. Pure procfs parser tests also run on
non-Linux hosts; they do not replace native Linux integration testing.
