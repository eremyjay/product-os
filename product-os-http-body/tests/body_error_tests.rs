// API tests for BodyError.

use product_os_http_body::BodyError;
use std::error::Error;

#[test]
fn test_body_error_network() {
    let err = BodyError::Network(String::from("connection failed"));
    assert!(err.to_string().contains("network error"));
}

#[test]
fn test_body_error_io() {
    let io_err = std::io::Error::new(std::io::ErrorKind::BrokenPipe, "pipe broken");
    let err = BodyError::from(io_err);
    assert!(err.to_string().contains("io error"));
}

#[test]
fn test_body_error_decode_to_bytes() {
    let err = BodyError::DecodeToBytes(String::from("invalid format"));
    assert!(err.to_string().contains("unable to convert to bytes"));
}

#[test]
fn test_body_error_decode() {
    let err = BodyError::Decode;
    assert!(err.to_string().contains("unable to decode body"));
}

#[test]
fn test_body_error_unknown() {
    let err = BodyError::Unknown;
    assert!(err.to_string().contains("unknown error"));
}

#[test]
fn test_body_error_debug() {
    let err = BodyError::Network(String::from("test"));
    let debug_str = format!("{:?}", err);
    assert!(debug_str.contains("Network"));
}

#[test]
fn test_body_error_display() {
    let err = BodyError::Network(String::from("test error"));
    let display_str = format!("{}", err);
    assert!(display_str.contains("network error"));
}

#[test]
fn test_body_error_is_error() {
    let err = BodyError::Unknown;
    // Ensure it implements std::error::Error
    let _: &dyn Error = &err;
}

#[test]
fn test_body_error_from_io_error() {
    let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "not found");
    let body_err: BodyError = io_err.into();

    match body_err {
        BodyError::Io(_) => {}
        _ => panic!("Expected Io variant"),
    }
}

#[test]
fn test_body_error_network_with_different_messages() {
    let errors = vec![
        "connection timeout",
        "dns resolution failed",
        "tls handshake failed",
    ];

    for msg in errors {
        let err = BodyError::Network(msg.to_string());
        assert!(err.to_string().contains("network error"));
    }
}

#[test]
fn test_body_error_decode_to_bytes_with_different_messages() {
    let errors = vec!["invalid encoding", "truncated data", "corrupted stream"];

    for msg in errors {
        let err = BodyError::DecodeToBytes(msg.to_string());
        assert!(err.to_string().contains("unable to convert to bytes"));
    }
}

#[test]
fn test_body_error_variants_are_distinct() {
    let network = BodyError::Network(String::from("test"));
    let decode_bytes = BodyError::DecodeToBytes(String::from("test"));
    let decode = BodyError::Decode;
    let unknown = BodyError::Unknown;

    // Each variant should have a unique string representation
    let network_str = format!("{:?}", network);
    let decode_bytes_str = format!("{:?}", decode_bytes);
    let decode_str = format!("{:?}", decode);
    let unknown_str = format!("{:?}", unknown);

    assert_ne!(network_str, decode_bytes_str);
    assert_ne!(network_str, decode_str);
    assert_ne!(network_str, unknown_str);
    assert_ne!(decode_bytes_str, decode_str);
    assert_ne!(decode_bytes_str, unknown_str);
    assert_ne!(decode_str, unknown_str);
}

#[test]
fn test_error_source() {
    let io_err = std::io::Error::new(std::io::ErrorKind::TimedOut, "timeout");
    let body_err = BodyError::from(io_err);

    // Check if error has a source
    if let BodyError::Io(ref inner) = body_err {
        assert_eq!(inner.kind(), std::io::ErrorKind::TimedOut);
    } else {
        panic!("Expected Io variant");
    }
}

#[test]
fn test_error_cloning_messages() {
    let msg = String::from("original message");
    let err1 = BodyError::Network(msg.clone());
    let err2 = BodyError::Network(msg.clone());

    assert_eq!(format!("{:?}", err1), format!("{:?}", err2));
}

#[test]
fn test_empty_message_errors() {
    let err1 = BodyError::Network(String::new());
    let err2 = BodyError::DecodeToBytes(String::new());

    // Should still display the error type even with empty message
    assert!(err1.to_string().contains("network error"));
    assert!(err2.to_string().contains("unable to convert to bytes"));
}
