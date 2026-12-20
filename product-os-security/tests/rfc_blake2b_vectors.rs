//! RFC Test Vectors for Blake2b
//!
//! Test vectors from RFC 7693 - The BLAKE2 Cryptographic Hash and MAC
//! https://tools.ietf.org/html/rfc7693

#![cfg(feature = "hash")]

use product_os_security::create_hash;

/// Local hex encoding helper for tests (avoids needing the `hex` dev-dependency).
fn hex_encode(data: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(data.len() * 2);
    for &b in data {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

#[test]
#[cfg(feature = "hash")]
fn test_blake2b_empty_input() {
    // RFC 7693 Appendix A - Test vector for empty input
    let input = b"";
    let hash = create_hash(input, None);

    // Blake2b-512 hash of empty string (64 bytes)
    let expected_hex = "786a02f742015903c6c6fd852552d272912f4740e15847618a86e217f71f5419\
                        d25e1031afee585313896444934eb04b903a685b1448b755d56f701afe9be2ce";

    assert_eq!(hex_encode(&hash), expected_hex);
}

#[test]
#[cfg(feature = "hash")]
fn test_blake2b_abc() {
    // Test vector for "abc"
    let input = b"abc";
    let hash = create_hash(input, None);

    // Blake2b-512 hash of "abc"
    let expected_hex = "ba80a53f981c4d0d6a2797b69f12f6e94c212f14685ac4b74b12bb6fdbffa2d1\
                        7d87c5392aab792dc252d5de4533cc9518d38aa8dbf1925ab92386edd4009923";

    assert_eq!(hex_encode(&hash), expected_hex);
}

#[test]
#[cfg(feature = "hash")]
fn test_blake2b_long_input() {
    // Test with longer input
    let input = b"The quick brown fox jumps over the lazy dog";
    let hash = create_hash(input, None);

    // Blake2b-512 known hash
    let expected_hex = "a8add4bdddfd93e4877d2746e62817b116364a1fa7bc148d95090bc7333b3673\
                        f82401cf7aa2e4cb1ecd90296e3f14cb5413f8ed77be73045b13914cdcd6a918";

    assert_eq!(hex_encode(&hash), expected_hex);
}

#[test]
#[cfg(feature = "hash")]
fn test_blake2b_all_zeros() {
    // Test with all zero bytes
    let input = [0u8; 64];
    let hash = create_hash(&input, None);

    assert_eq!(hash.len(), 64); // Blake2b-512 outputs 64 bytes
                                // Hash should be deterministic
    let hash2 = create_hash(&input, None);
    assert_eq!(hash, hash2);
}

#[test]
#[cfg(feature = "hash")]
fn test_blake2b_incremental_lengths() {
    // Test that different input lengths produce different hashes
    let base = b"a";

    let hash1 = create_hash(base, None);
    let hash2 = create_hash(b"aa", None);
    let hash3 = create_hash(b"aaa", None);

    assert_ne!(hash1, hash2);
    assert_ne!(hash2, hash3);
    assert_ne!(hash1, hash3);
}
