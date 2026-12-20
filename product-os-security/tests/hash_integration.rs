//! Integration test for hashing functionality
//!
//! Tests Blake2b hashing functionality.

#[cfg(feature = "hash")]
use product_os_security::{create_hash, create_string_hash, create_string_hash_hex};

#[test]
#[cfg(feature = "hash")]
fn test_basic_hash() {
    let data = b"Test data for hashing";
    let hash = create_hash(data, None);

    // Blake2b-512 produces 64 bytes
    assert_eq!(hash.len(), 64);

    // Same input should produce same output
    let hash2 = create_hash(data, None);
    assert_eq!(hash, hash2);

    // Different input should produce different output
    let different_data = b"Different test data";
    let hash3 = create_hash(different_data, None);
    assert_ne!(hash, hash3);
}

#[test]
#[cfg(feature = "hash")]
fn test_string_hash() {
    let data = "Test string";
    let hash_string = create_string_hash(data);

    // Should produce a non-empty string
    assert!(!hash_string.is_empty());

    // Length may vary due to UTF-8 replacement characters
    assert!(hash_string.len() >= 64);

    // Same input produces same output
    let hash_string2 = create_string_hash(data);
    assert_eq!(hash_string, hash_string2);
}

#[test]
#[cfg(feature = "hash")]
fn test_string_hash_hex_is_utf8_cache_key() {
    let data = "https://bootstrap.local/aOpTIN6jar0u3SvlBCTnoB3iPB/";
    let key = create_string_hash_hex(data);
    assert_eq!(key.len(), 128);
    assert!(key.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(key, create_string_hash_hex(data));
}

#[test]
#[cfg(feature = "hash")]
fn test_empty_input() {
    let empty = b"";
    let hash = create_hash(empty, None);

    // Should still produce a valid hash
    assert_eq!(hash.len(), 64);
}

#[test]
#[cfg(feature = "hash")]
fn test_large_input() {
    // Test with 1MB of data
    let large_data = vec![0x42u8; 1024 * 1024];
    let hash = create_hash(&large_data, None);

    // Should still produce correct length hash
    assert_eq!(hash.len(), 64);
}

#[test]
#[cfg(feature = "hash")]
fn test_deterministic_hash() {
    // Same data should always produce the same hash
    let data = b"Deterministic test data";
    let hash1 = create_hash(data, None);
    let hash2 = create_hash(data, None);
    let hash3 = create_hash(data, None);

    assert_eq!(hash1, hash2);
    assert_eq!(hash2, hash3);
}
