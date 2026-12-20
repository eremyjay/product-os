//! Integration tests to ensure the public API remains stable and functional.
//!
//! These tests verify that the existing public functions can be called
//! without breaking and maintain their expected behavior.

#![cfg(feature = "std")]
#![allow(deprecated)]

use product_os_monitoring::{memory_usage, process_statistics};

#[test]
fn test_memory_usage_api_exists() {
    // Verify the function exists and can be called
    memory_usage();
}

#[test]
fn test_process_statistics_with_none() {
    // Test the API with None (current process)
    process_statistics(None);
}

#[test]
fn test_process_statistics_with_current_pid() {
    // Test the API with explicit current process ID
    let pid = std::process::id();
    process_statistics(Some(pid));
}

#[test]
fn test_process_statistics_with_pid_1() {
    // Test with PID 1 (init/launchd on Unix systems)
    // This should not panic even if we can't read the process
    process_statistics(Some(1));
}

#[test]
fn test_multiple_calls_memory_usage() {
    // Ensure multiple calls don't cause issues
    for _ in 0..5 {
        memory_usage();
    }
}

#[test]
fn test_multiple_calls_process_statistics() {
    // Ensure multiple calls don't cause issues
    for _ in 0..5 {
        process_statistics(None);
    }
}

#[test]
fn test_api_signature_memory_usage() {
    // This test ensures the signature hasn't changed
    // Takes no parameters, returns nothing
    let _result: () = memory_usage();
}

#[test]
fn test_api_signature_process_statistics() {
    // This test ensures the signature hasn't changed
    // Takes Option<u32>, returns nothing
    let _result: () = process_statistics(None);
    let _result: () = process_statistics(Some(std::process::id()));
}
