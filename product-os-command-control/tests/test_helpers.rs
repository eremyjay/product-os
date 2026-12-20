// Test helpers and fixtures for product-os-command-control tests

use product_os_command_control::CommandControl;
use product_os_security::certificates::{Certificates, CertificatesFormat};
use product_os_store::{KeyValueKind, KeyValueStore};
use std::sync::Arc;

#[cfg(feature = "relational_store")]
use product_os_store::{RelationalKind, RelationalStore};

/// Creates a minimal test configuration
pub fn create_test_configuration() -> CommandControl {
    CommandControl::default()
}

/// Creates test certificates
pub fn create_test_certificates() -> Certificates {
    // Create a simple self-signed certificate for testing
    let entries = vec![
        ("CN".to_string(), "localhost".to_string()),
        ("O".to_string(), "Test Organization".to_string()),
    ];

    Certificates::new_self_signed(
        entries,
        Some(vec!["localhost".to_string(), "127.0.0.1".to_string()]),
        None, // Use default algorithms
        None, // Use default serial
        None, // Use default validity
        Some(CertificatesFormat::Pem),
    )
}

/// Creates a test key-value store
#[allow(dead_code)]
pub fn create_test_key_value_store() -> Arc<product_os_store::ProductOSKeyValueStore> {
    let store_config = KeyValueStore {
        enabled: false,
        kind: KeyValueKind::Sink,
        host: String::new(),
        port: 0,
        secure: false,
        db_number: 0,
        db_name: None,
        username: None,
        password: None,
        pool_size: 0,
        default_limit: 0,
        default_offset: 0,
        prefix: None,
    };

    Arc::new(
        product_os_store::ProductOSKeyValueStore::try_new(&store_config)
            .expect("Sink store creation should not fail"),
    )
}

#[cfg(feature = "relational_store")]
pub fn create_test_relational_store() -> Arc<product_os_store::ProductOSRelationalStore> {
    let store_config = RelationalStore {
        enabled: false,
        kind: RelationalKind::Sink,
        host: String::new(),
        port: 0,
        secure: false,
        db_name: String::new(),
        username: None,
        password: None,
        pool_size: 0,
        default_limit: 0,
        default_offset: 0,
        prefix: None,
        connection_url: None,
    };

    Arc::new(
        product_os_store::ProductOSRelationalStore::try_new(&store_config)
            .expect("Sink store creation should not fail"),
    )
}
