//! Integration test for digital signature functionality
//!
//! Tests ML-DSA-65 key generation, signing, and verification.

#[cfg(feature = "public_private_sign_verify")]
use product_os_security::{
    generate_public_private_keys, get_public_key, private_key_sign, public_key_verify,
};

#[test]
#[cfg(feature = "public_private_sign_verify")]
fn test_key_generation() {
    let private_key = generate_public_private_keys().expect("Should generate key pair");
    let public_key = get_public_key(&private_key).expect("Should extract public key");

    // Private key document exists
    assert!(!private_key.is_empty());

    // ML-DSA-65 public key is 1,952 bytes.
    assert_eq!(public_key.len(), 1952);
}

#[test]
#[cfg(feature = "public_private_sign_verify")]
fn test_sign_and_verify() {
    let private_key = generate_public_private_keys().expect("Should generate key pair");
    let public_key = get_public_key(&private_key).expect("Should extract public key");
    let message = b"Test message for signing";

    // Sign the message
    let signature = private_key_sign(&private_key, message).expect("Signing should succeed");

    // ML-DSA-65 signatures are 3,309 bytes.
    assert_eq!(signature.len(), 3309);

    // Verify with correct key (note parameter order: public_key, signature, message)
    let is_valid = public_key_verify(&public_key, signature.as_ref(), message);
    assert!(is_valid);
}

#[test]
#[cfg(feature = "public_private_sign_verify")]
fn test_verify_tampered_message() {
    let private_key = generate_public_private_keys().expect("Should generate key pair");
    let public_key = get_public_key(&private_key).expect("Should extract public key");
    let message = b"Original message";

    let signature = private_key_sign(&private_key, message).expect("Signing should succeed");

    // Verify with tampered message
    let tampered_message = b"Tampered message";
    let is_valid = public_key_verify(&public_key, signature.as_ref(), tampered_message);
    assert!(!is_valid, "Tampered message should not verify");
}

#[test]
#[cfg(feature = "public_private_sign_verify")]
fn test_verify_wrong_public_key() {
    let private_key = generate_public_private_keys().expect("Should generate key pair");
    let wrong_private = generate_public_private_keys().expect("Should generate another key pair");
    let wrong_public = get_public_key(&wrong_private).expect("Should extract public key");
    let message = b"Message to sign";

    let signature = private_key_sign(&private_key, message).expect("Signing should succeed");

    // Verify with wrong public key
    let is_valid = public_key_verify(&wrong_public, signature.as_ref(), message);
    assert!(!is_valid, "Wrong public key should not verify");
}

#[test]
#[cfg(feature = "public_private_sign_verify")]
fn test_multiple_signatures() {
    let private_key = generate_public_private_keys().expect("Should generate key pair");
    let public_key = get_public_key(&private_key).expect("Should extract public key");

    let messages = vec![
        b"Message 1".as_slice(),
        b"Message 2".as_slice(),
        b"Message 3".as_slice(),
    ];

    for message in messages {
        let signature = private_key_sign(&private_key, message).expect("Signing should succeed");

        let is_valid = public_key_verify(&public_key, signature.as_ref(), message);
        assert!(is_valid);
    }
}

#[test]
#[cfg(feature = "public_private_sign_verify")]
fn test_empty_message() {
    let private_key = generate_public_private_keys().expect("Should generate key pair");
    let public_key = get_public_key(&private_key).expect("Should extract public key");
    let empty_message = b"";

    let signature =
        private_key_sign(&private_key, empty_message).expect("Should sign empty message");

    let is_valid = public_key_verify(&public_key, signature.as_ref(), empty_message);
    assert!(is_valid);
}

#[test]
#[cfg(feature = "public_private_sign_verify")]
fn test_large_message() {
    let private_key = generate_public_private_keys().expect("Should generate key pair");
    let public_key = get_public_key(&private_key).expect("Should extract public key");

    // 1MB message
    let large_message = vec![0x42u8; 1024 * 1024];

    let signature =
        private_key_sign(&private_key, &large_message).expect("Should sign large message");

    let is_valid = public_key_verify(&public_key, signature.as_ref(), &large_message);
    assert!(is_valid, "Should verify large message");
}
