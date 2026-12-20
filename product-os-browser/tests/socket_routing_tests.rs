//! Socket message routing and mock client smoke tests.

mod common;

use common::{create_test_config, MockBrowserClient};
use product_os_browser::BrowserClientStatus;

#[test]
fn mock_browser_client_lifecycle_transitions_status() {
    let client = MockBrowserClient::new("mock-1".into());
    assert_eq!(client.get_status(), BrowserClientStatus::Created);

    let rt = tokio::runtime::Runtime::new().expect("runtime");
    rt.block_on(async {
        client.init().await;
        assert_eq!(client.get_status(), BrowserClientStatus::Initialized);
    });
}

#[test]
fn test_config_generator_sets_socket_mode() {
    let config = create_test_config();
    assert_eq!(config.kind, "chromium");
    assert!(config.socket_identifier.is_some());
}
