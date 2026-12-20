//! Message Authentication Code (MAC) module
//!
//! This module provides MAC functions using Blake2b-MAC for message authentication.
//! MACs provide both integrity and authenticity verification.
//!
//! # Security
//!
//! - Uses Blake2b-MAC-512 for strong cryptographic guarantees
//! - Requires a secret key shared between sender and verifier
//! - Provides protection against tampering and forgery
//!
//! # Examples
//!
//! ```rust,ignore
//! use product_os_security::mac::{blake2_mac, blake2_verify_mac};
//!
//! let key = b"secret-key-min-16-bytes-long-for-security";
//! let message = b"Important message";
//!
//! let mac = blake2_mac(message, key).unwrap();
//! assert!(blake2_verify_mac(message, &mac, key));
//! ```

use blake2::digest::{FixedOutput, Mac};
use std::prelude::v1::*;

/// Error returned when a MAC operation fails due to an invalid key.
#[cfg(feature = "mac")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MacError;

#[cfg(feature = "mac")]
impl core::fmt::Display for MacError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "invalid key length for Blake2b-MAC (must be 0-64 bytes)")
    }
}

/// Creates a Blake2b-MAC-512 authentication code.
///
/// The resulting MAC can verify both the integrity and authenticity of a message.
///
/// # Arguments
///
/// * `data` - The data to authenticate
/// * `key` - The secret key (must be 0-64 bytes; at least 16 recommended)
///
/// # Returns
///
/// Returns `Ok(Vec<u8>)` containing the 64-byte MAC, or `Err(MacError)` if the
/// key length is invalid.
///
/// # Security Considerations
///
/// - Use a key of at least 16 bytes (32 bytes recommended)
/// - Keep the key secret
/// - Use a unique key for different purposes
/// - Never reuse keys across different security contexts
///
/// # Examples
///
/// ```rust,ignore
/// let key = b"my-secret-key-that-is-long-enough!";
/// let message = b"Hello, World!";
/// let mac = blake2_mac(message, key).unwrap();
/// ```
#[cfg(feature = "mac")]
pub(crate) fn blake2_mac(data: &[u8], key: &[u8]) -> Result<Vec<u8>, MacError> {
    match blake2::Blake2bMac512::new_from_slice(key) {
        Ok(mut mac) => {
            mac.update(data);
            let hash = mac.finalize_fixed();
            Ok(hash.to_vec())
        }
        Err(_) => Err(MacError),
    }
}

/// Verifies a Blake2b-MAC authentication code.
///
/// Performs constant-time comparison of the MAC against the expected value.
///
/// # Arguments
///
/// * `msg` - The message to verify
/// * `tag` - The MAC tag to verify against
/// * `key` - The secret key used to create the MAC
///
/// # Returns
///
/// Returns `true` if the MAC is valid, `false` otherwise.
/// Also returns `false` if the key is invalid (rather than panicking).
///
/// # Security Considerations
///
/// - Uses constant-time comparison to prevent timing attacks
/// - Always verify MACs before processing authenticated data
/// - A failed verification means either:
///   - The message was tampered with
///   - The wrong key was used
///   - The MAC was corrupted
///   - The key length was invalid
///
/// # Examples
///
/// ```rust,ignore
/// let key = b"secret-key";
/// let message = b"data";
/// let mac = blake2_mac(message, key).unwrap();
///
/// // Verification succeeds
/// assert!(blake2_verify_mac(message, &mac, key));
///
/// // Verification fails with wrong message
/// assert!(!blake2_verify_mac(b"wrong", &mac, key));
/// ```
#[cfg(feature = "mac")]
pub(crate) fn blake2_verify_mac(msg: &[u8], tag: &[u8], key: &[u8]) -> bool {
    match blake2_mac(msg, key) {
        Ok(auth) => crate::constant_time_eq(auth.as_slice(), tag),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(feature = "mac")]
    fn test_blake2_mac() {
        let message = b"Test message for MAC";
        let key = b"secret-key-32-bytes-long-key!!!!";

        let mac = blake2_mac(message, key).unwrap();

        // MAC should be 64 bytes (Blake2b-512)
        assert_eq!(mac.len(), 64);

        // Same message and key should produce same MAC
        let mac2 = blake2_mac(message, key).unwrap();
        assert_eq!(mac, mac2);

        // Different key should produce different MAC
        let different_key = b"different-key-32-bytes-long!!!!!";
        let mac3 = blake2_mac(message, different_key).unwrap();
        assert_ne!(mac, mac3);
    }

    #[test]
    #[cfg(feature = "mac")]
    fn test_blake2_mac_empty_key() {
        let message = b"Test";
        // Blake2b-MAC accepts 0-64 byte keys (empty key is valid per spec)
        assert!(blake2_mac(message, b"").is_ok());
    }

    #[test]
    #[cfg(feature = "mac")]
    fn test_blake2_mac_key_too_long() {
        let message = b"Test";
        // Blake2b-MAC keys must be at most 64 bytes
        let long_key = [0u8; 65];
        assert!(blake2_mac(message, &long_key).is_err());
    }

    #[test]
    #[cfg(feature = "mac")]
    fn test_blake2_verify_mac_success() {
        let message = b"Authenticate this message";
        let key = b"authentication-key-32-bytes!!!!";

        let mac = blake2_mac(message, key).unwrap();

        // Verification should succeed with correct message and key
        assert!(blake2_verify_mac(message, &mac, key));
    }

    #[test]
    #[cfg(feature = "mac")]
    fn test_blake2_verify_mac_wrong_message() {
        let message = b"Original message";
        let key = b"mac-key-for-testing-32-bytes!!!";

        let mac = blake2_mac(message, key).unwrap();

        // Verification should fail with wrong message
        assert!(!blake2_verify_mac(b"Modified message", &mac, key));
    }

    #[test]
    #[cfg(feature = "mac")]
    fn test_blake2_verify_mac_wrong_key() {
        let message = b"Message to authenticate";
        let key = b"original-key-32-bytes-long!!!!!";
        let wrong_key = b"wrong-key-should-fail-verify!!!";

        let mac = blake2_mac(message, key).unwrap();

        // Verification should fail with wrong key
        assert!(!blake2_verify_mac(message, &mac, wrong_key));
    }

    #[test]
    #[cfg(feature = "mac")]
    fn test_blake2_verify_mac_invalid_key() {
        // Verifying with an empty key should return false, not panic
        assert!(!blake2_verify_mac(b"msg", b"tag", b""));
    }
}
