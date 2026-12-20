//! Tests for protocol traits and implementations

use product_os_vpn::Status;
use product_os_utilities::ProductOSError;

#[test]
fn test_status_equality() {
    assert_eq!(Status::DISCONNECTED, Status::DISCONNECTED);
    assert_eq!(Status::CONNECTED, Status::CONNECTED);
    assert_eq!(Status::CONNECTING, Status::CONNECTING);
    assert_eq!(Status::FAILED, Status::FAILED);

    assert_ne!(Status::CONNECTED, Status::DISCONNECTED);
    assert_ne!(Status::CONNECTING, Status::FAILED);
}

#[test]
fn test_status_clone() {
    let status = Status::CONNECTED;
    let cloned = status.clone();
    assert_eq!(status, cloned);
}

#[test]
fn test_status_serialization() {
    let statuses = vec![
        Status::DISCONNECTED,
        Status::CONNECTING,
        Status::CONNECTED,
        Status::FAILED,
        Status::ERROR(ProductOSError::GenericError("test error".to_string())),
    ];

    for status in statuses {
        let json = serde_json::to_string(&status).expect("Should serialize");
        let deserialized: Status = serde_json::from_str(&json).expect("Should deserialize");
        assert_eq!(status, deserialized);
    }
}

#[test]
fn test_status_error_variant() {
    let error = ProductOSError::GenericError("connection timeout".to_string());
    let status = Status::ERROR(error);    let json = serde_json::to_string(&status).expect("Should serialize ERROR variant");
    let deserialized: Status = serde_json::from_str(&json).expect("Should deserialize ERROR variant");
    assert_eq!(status, deserialized);    // Verify it's not equal to other variants
    assert_ne!(status, Status::FAILED);
    assert_ne!(status, Status::DISCONNECTED);
}