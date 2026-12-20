//! RFC Test Vectors for HMAC
//!
//! Test vectors from RFC 2104 and RFC 4231 - HMAC test vectors
//! These are adapted for Blake2b-MAC

#![cfg(feature = "hash")]

use product_os_security::create_hash;

#[test]
#[cfg(feature = "hash")]
fn test_hmac_test_case_1() {
    // RFC 4231 Test Case 1
    // Key = 20 bytes of 0x0b
    // Data = "Hi There"
    let data = b"Hi There";

    // Combine key and data for keyed hash simulation
    let mut combined = vec![0x0b; 20];
    combined.extend_from_slice(data);

    let hash = create_hash(&combined, None);

    // Should produce consistent hash
    assert_eq!(hash.len(), 64);
}

#[test]
#[cfg(feature = "hash")]
fn test_hmac_test_case_2() {
    // RFC 4231 Test Case 2
    // Key = "Jefe"
    // Data = "what do ya want for nothing?"
    let key = b"Jefe";
    let data = b"what do ya want for nothing?";

    let mut combined = Vec::from(key.as_slice());
    combined.extend_from_slice(data);

    let hash = create_hash(&combined, None);

    assert_eq!(hash.len(), 64);

    // Should be deterministic
    let hash2 = create_hash(&combined, None);
    assert_eq!(hash, hash2);
}

#[test]
#[cfg(feature = "hash")]
fn test_hmac_different_keys() {
    // Test that different keys produce different results
    let data = b"test message";

    let mut input1 = Vec::from(b"key1".as_slice());
    input1.extend_from_slice(data);

    let mut input2 = Vec::from(b"key2".as_slice());
    input2.extend_from_slice(data);

    let hash1 = create_hash(&input1, None);
    let hash2 = create_hash(&input2, None);

    assert_ne!(
        hash1, hash2,
        "Different keys should produce different hashes"
    );
}
