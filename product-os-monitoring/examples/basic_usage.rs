//! Basic usage example for product-os-monitoring
//!
//! This example demonstrates the recommended way to use the library
//! with structured return types.

use product_os_monitoring::{format_bytes, memory_usage_info, process_statistics_info};

fn main() {
    println!("=== Product OS Monitoring - Basic Usage ===\n");

    // Monitor system memory
    println!("System Memory:");
    match memory_usage_info() {
        Ok(info) => {
            println!("  Used: {} bytes", info.used);
            println!("  Formatted: {}", info.used_formatted);
            println!("  Percentage: {:.2}%", info.percent);
        }
        Err(e) => eprintln!("  Error: {}", e),
    }

    // Monitor current process
    println!("\nCurrent Process Statistics:");
    match process_statistics_info(None) {
        Ok(stats) => {
            println!("  PID: {}", stats.pid);
            println!("  Memory (RSS): {}", stats.memory.rss_formatted);
            println!("  Memory (VMS): {}", stats.memory.vms_formatted);
            println!("  Memory %: {:.2}%", stats.memory.percent);
            println!("  CPU %: {:.2}%", stats.cpu_percent);
        }
        Err(e) => eprintln!("  Error: {}", e),
    }

    // Demonstrate byte formatting
    println!("\nByte Formatting Examples:");
    let sizes = vec![512, 1024, 1_048_576, 1_073_741_824, 1_099_511_627_776];

    for size in sizes {
        println!("  {} bytes = {}", size, format_bytes(size));
    }
}
