//! Error handling example for product-os-monitoring
//!
//! This example demonstrates proper error handling patterns.

use product_os_monitoring::{memory_usage_info, process_statistics_info, MonitoringError};

fn main() {
    println!("=== Product OS Monitoring - Error Handling ===\n");

    // Handle memory read errors
    println!("1. Memory usage with error handling:");
    match memory_usage_info() {
        Ok(info) => {
            println!("   ✓ Success: {} ({}%)", info.used_formatted, info.percent);
        }
        Err(MonitoringError::MemoryReadError(msg)) => {
            eprintln!("   ✗ Memory read error: {}", msg);
        }
        Err(e) => {
            eprintln!("   ✗ Unexpected error: {}", e);
        }
    }

    // Handle successful process read
    println!("\n2. Current process (should succeed):");
    match process_statistics_info(None) {
        Ok(stats) => {
            println!(
                "   ✓ PID {}: CPU {}%, Memory {}",
                stats.pid, stats.cpu_percent, stats.memory.rss_formatted
            );
        }
        Err(e) => {
            eprintln!("   ✗ Error: {}", e);
        }
    }

    // Handle process not found
    println!("\n3. Non-existent process (should fail):");
    let fake_pid = 9999999;
    match process_statistics_info(Some(fake_pid)) {
        Ok(stats) => {
            println!("   ✓ Found process: {:?}", stats);
        }
        Err(MonitoringError::ProcessNotFound(pid)) => {
            println!("   ✓ Expected error: Process {} not found", pid);
        }
        Err(MonitoringError::ProcessReadError(msg)) => {
            println!("   ! Read error: {}", msg);
        }
        Err(e) => {
            eprintln!("   ✗ Unexpected error: {}", e);
        }
    }

    // Try reading init process (PID 1)
    println!("\n4. System init process (PID 1):");
    match process_statistics_info(Some(1)) {
        Ok(stats) => {
            println!(
                "   ✓ Success: CPU {}%, Memory {}",
                stats.cpu_percent, stats.memory.rss_formatted
            );
        }
        Err(e) => {
            println!("   ! Error (may lack permissions): {}", e);
        }
    }

    println!("\n=== Error handling demonstration complete ===");
}
