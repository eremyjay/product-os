//! API Compatibility Tests for product-os-print-server
//!
//! These tests ensure that the public API surface remains stable across refactorings.
//! They serve as a contract that must not be broken without a major version bump.

use product_os_print_server::{ProductOSIPPServer, ProductOSIPPProcessor};
use std::sync::Arc;
use async_trait::async_trait;
use product_os_utilities::ProductOSError;

/// Mock processor for testing
struct MockProcessor;

#[async_trait]
impl ProductOSIPPProcessor for MockProcessor {
    async fn process(&self, _id: usize, _data: Vec<u8>) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn cancel(&self, _id: usize) -> Result<(), ProductOSError> {
        Ok(())
    }
}

#[test]
fn test_product_os_ipp_server_exists() {
    // Ensure the main server struct exists and is public
    let _type_check: Option<ProductOSIPPServer> = None;
}

#[test]
fn test_product_os_ipp_server_new() {
    // Test that ProductOSIPPServer::new exists with the correct signature
    let processor = Arc::new(MockProcessor);
    let name = "Test Printer".to_string();
    let uri = "ipp://localhost:8080/printers/test".to_string();
    let port: u16 = 8080;
    let is_secure = false;

    let _server = ProductOSIPPServer::new(name, uri, port, is_secure, processor);
    
    // new() returns Self directly, not Result
}

#[test]
fn test_product_os_ipp_server_new_with_empty_name() {
    // Test edge case: empty printer name
    let processor = Arc::new(MockProcessor);
    let _server = ProductOSIPPServer::new(
        String::new(),
        "ipp://localhost:8080/printers/test".to_string(),
        8080,
        false,
        processor
    );
    
    // Empty name is allowed
}

#[test]
#[should_panic(expected = "InvalidUri")]
fn test_product_os_ipp_server_new_with_empty_uri() {
    // Test edge case: empty URI causes panic
    // This documents current behavior - might want to return Result in future
    let processor = Arc::new(MockProcessor);
    let _server = ProductOSIPPServer::new(
        "Test".to_string(),
        String::new(),
        8080,
        false,
        processor
    );
}

#[test]
fn test_product_os_ipp_server_new_with_various_ports() {
    // Test that various port numbers are accepted
    let processor = Arc::new(MockProcessor);
    
    for port in [80, 443, 631, 8080, 9100, 65535] {
        let _server = ProductOSIPPServer::new(
            "Test".to_string(),
            format!("ipp://localhost:{}/printers/test", port),
            port,
            false,
            processor.clone()
        );
        // All ports should be valid
    }
}

#[test]
fn test_product_os_ipp_server_secure_flag() {
    // Test both secure and insecure modes
    let processor = Arc::new(MockProcessor);
    
    let _insecure = ProductOSIPPServer::new(
        "Test".to_string(),
        "ipp://localhost:631/printers/test".to_string(),
        631,
        false,
        processor.clone()
    );
    
    let _secure = ProductOSIPPServer::new(
        "Test".to_string(),
        "ipps://localhost:631/printers/test".to_string(),
        631,
        true,
        processor
    );
}

#[test]
fn test_processor_trait_exists() {
    // Ensure ProductOSIPPProcessor trait is public and has required methods
    let _processor: Arc<dyn ProductOSIPPProcessor> = Arc::new(MockProcessor);
}

#[tokio::test]
async fn test_processor_process_method() {
    // Test that the process method can be called
    let processor = MockProcessor;
    let result = processor.process(1, vec![1, 2, 3]).await;
    assert!(result.is_ok(), "Process method should be callable");
}

#[tokio::test]
async fn test_processor_cancel_method() {
    // Test that the cancel method can be called
    let processor = MockProcessor;
    let result = processor.cancel(1).await;
    assert!(result.is_ok(), "Cancel method should be callable");
}

#[test]
fn test_processor_is_send_sync() {
    // Ensure processor can be shared across threads
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<MockProcessor>();
}

#[test]
fn test_server_is_send_sync() {
    // Ensure server can be shared across threads
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<ProductOSIPPServer>();
}

// Test that the module structure is stable
#[test]
fn test_module_imports() {
    // This ensures the main exports are available at the crate root
    use product_os_print_server::ProductOSIPPServer;
    use product_os_print_server::ProductOSIPPProcessor;
    
    let _: Option<ProductOSIPPServer> = None;
    let _: Option<Arc<dyn ProductOSIPPProcessor>> = None;
}

// Feature trait compatibility tests
// Note: Disabled - requires capabilities feature
#[test]
#[ignore]
fn test_feature_trait_implementation() {
    use product_os_capabilities::Feature;
    
    // Ensure ProductOSIPPServer implements Feature
    fn assert_feature<T: Feature>() {}
    assert_feature::<ProductOSIPPServer>();
}

// Service trait compatibility tests  
// Note: Disabled - requires capabilities feature
#[test]
#[ignore]
fn test_service_trait_implementation() {
    use product_os_capabilities::Service;
    
    // Ensure ProductOSIPPServer implements Service
    fn assert_service<T: Service>() {}
    assert_service::<ProductOSIPPServer>();
}

/// Test that common use cases compile
#[test]
fn test_typical_usage_pattern() {
    // This test ensures the typical usage pattern remains stable
    let processor = Arc::new(MockProcessor);
    
    let _server = ProductOSIPPServer::new(
        "Office Printer".to_string(),
        "ipp://localhost:631/printers/office".to_string(),
        631,
        false,
        processor
    );
}

/// Test Arc wrapping (common pattern for shared state)
#[test]
fn test_arc_wrapping() {
    let processor = Arc::new(MockProcessor);
    let server = ProductOSIPPServer::new(
        "Test".to_string(),
        "ipp://localhost:631/printers/test".to_string(),
        631,
        false,
        processor
    );
    
    let _arc_server = Arc::new(server);
}

/// Test that cloning Arc<Processor> works (common pattern)
#[test]
fn test_processor_arc_clone() {
    let processor = Arc::new(MockProcessor);
    let processor_clone = processor.clone();
    
    // Both should be usable
    let _server1 = ProductOSIPPServer::new(
        "Test1".to_string(),
        "ipp://localhost:631/printers/test1".to_string(),
        631,
        false,
        processor
    );
    
    let _server2 = ProductOSIPPServer::new(
        "Test2".to_string(),
        "ipp://localhost:632/printers/test2".to_string(),
        632,
        false,
        processor_clone
    );
}

