//! Custom formatting example for product-os-monitoring
//!
//! This example shows how to use raw data for custom output formats.

use product_os_monitoring::{memory_usage_info, process_statistics_info};

fn main() {
    println!("=== Product OS Monitoring - Custom Formatting ===\n");

    // Custom memory display
    if let Ok(info) = memory_usage_info() {
        println!("Memory Report:");
        println!("  Raw bytes: {}", info.used);
        println!("  In KB: {:.2}", info.used as f64 / 1024.0);
        println!("  In MB: {:.2}", info.used as f64 / 1_048_576.0);
        println!("  In GB: {:.2}", info.used as f64 / 1_073_741_824.0);
        println!("  Utilization: {:.1}%", info.percent);

        // Custom warning based on percentage
        if info.percent > 90.0 {
            println!("  ⚠️  WARNING: Memory usage is critically high!");
        } else if info.percent > 70.0 {
            println!("  ⚡ CAUTION: Memory usage is elevated");
        } else {
            println!("  ✓ Memory usage is normal");
        }
    }

    // Custom process display in table format
    println!(
        "\n{:>8} | {:>12} | {:>12} | {:>8} | {:>8}",
        "PID", "RSS", "VMS", "MEM %", "CPU %"
    );
    println!(
        "{:-<8}-+-{:-<12}-+-{:-<12}-+-{:-<8}-+-{:-<8}",
        "", "", "", "", ""
    );

    if let Ok(stats) = process_statistics_info(None) {
        println!(
            "{:>8} | {:>12} | {:>12} | {:>7.2}% | {:>7.2}%",
            stats.pid,
            stats.memory.rss_formatted,
            stats.memory.vms_formatted,
            stats.memory.percent,
            stats.cpu_percent
        );

        // JSON-like output
        println!("\nJSON-like output:");
        println!("{{");
        println!("  \"pid\": {},", stats.pid);
        println!("  \"memory\": {{");
        println!("    \"rss\": {},", stats.memory.rss);
        println!("    \"vms\": {},", stats.memory.vms);
        println!("    \"percent\": {:.2}", stats.memory.percent);
        println!("  }},");
        println!("  \"cpu_percent\": {:.2}", stats.cpu_percent);
        println!("}}");

        // Health check output
        println!("\nHealth Check:");
        let health_status = if stats.memory.percent < 50.0 && stats.cpu_percent < 50.0 {
            "HEALTHY"
        } else if stats.memory.percent < 80.0 && stats.cpu_percent < 80.0 {
            "DEGRADED"
        } else {
            "CRITICAL"
        };
        println!("  Status: {}", health_status);
    }
}
