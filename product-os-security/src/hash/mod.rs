//! Hash functions module
//!
//! This module provides cryptographic hash functions using Blake2b.
//! It supports fast, general-purpose hashing and salted hashing for non-password data.
//! Use the `password_hash` API for password storage.
//!

//! # Features
//!
//! - Blake2b-512 hashing
//! - Salted hashing with automatic salt generation for general data
//! - Hash verification
//! - Custom hasher implementation for use with Rust collections
//!
//! # Examples
//!
//! ```rust,ignore
//! use product_os_security::hash::create_hash;
//!
//! let data = b"Hello, World!";
//! let hash = create_hash(data, None);
//! ```

use blake2::digest::Digest;
use std::prelude::v1::*;

#[cfg(any(feature = "generator", feature = "symmetric_encrypt_decrypt"))]
use crate::{RandomGenerator, RandomGeneratorTemplate};

/// Creates a salted hash of general-purpose input data.
///
/// Generates a random salt and combines it with the input data before hashing.
/// The salt is returned alongside the hash for storage and later verification.
/// This uses a fast Blake2b digest and is not suitable for password storage;
/// use the `password_hash` API, which uses Argon2id, for passwords.
///
/// # Arguments
///
/// * `data` - The data to hash
/// * `generator` - Random number generator for salt generation
/// * `algorithm` - Optional algorithm name ("blake2" or "paranoid_hash")
///
/// # Returns
///
/// Returns a tuple of (hash_bytes, salt_bytes)
///
/// # Security Considerations
///
/// - Always store the salt alongside the hash
/// - Use a unique salt for each piece of data
/// - The salt prevents reuse of precomputed lookup tables, but the fast digest
///   remains unsuitable for password storage.
///
/// # Examples
///
/// ```rust,ignore
/// let mut rng = RandomGenerator::new(None);
/// let (hash, salt) = create_salted_hash(b"example data", &mut rng, None);
/// // Store both hash and salt for later verification of this general data.
/// ```
#[cfg(feature = "hash")]
#[allow(clippy::unwrap_used)]
pub fn create_salted_hash(
    data: &[u8],
    generator: &mut RandomGenerator,
    algorithm: Option<&str>,
) -> (Vec<u8>, Vec<u8>) {
    let salt = generator.get_random_string(16).as_bytes().to_vec();
    let mut input = data.to_vec();
    input.extend_from_slice(&salt);

    (create_hash(input.as_slice(), algorithm), salt)
}

/// Creates a Blake2b-512 hash of the input data.
///
/// # Arguments
///
/// * `data` - The data to hash
/// * `algorithm` - Optional algorithm name ("blake2" or "paranoid_hash")
///
/// # Returns
///
/// Returns the hash as a byte vector (64 bytes for Blake2b-512).
/// The legacy `paranoid_hash` mode returns an empty vector for invalid UTF-8.
///
/// # Examples
///
/// ```rust,ignore
/// let hash = create_hash(b"data", Some("blake2"));
/// assert_eq!(hash.len(), 64); // Blake2b-512 produces 64 bytes
/// ```
#[cfg(feature = "hash")]
pub fn create_hash(data: &[u8], algorithm: Option<&str>) -> Vec<u8> {
    match algorithm {
        Some(alg) => match alg {
            "paranoid_hash" => std::str::from_utf8(data)
                .map(|text| create_string_hash(text).into_bytes())
                .unwrap_or_default(),
            "blake2" => blake2_hash(data),
            _ => blake2_hash(data),
        },
        None => blake2_hash(data),
    }
}

/// Verifies a hash against the original data.
///
/// Recomputes the hash (with optional salt) and compares it to the original.
///
/// # Arguments
///
/// * `data` - The data to verify
/// * `original_hash` - The hash to verify against
/// * `stored_salt` - Optional salt that was used when creating the original hash
/// * `algorithm` - Optional algorithm name
///
/// # Returns
///
/// Returns `true` if the hash matches, `false` otherwise
///
/// # Examples
///
/// ```rust,ignore
/// let data = b"example data";
/// let (hash, salt) = create_salted_hash(data, &mut rng, None);
///
/// // Later verification
/// assert!(verify_hash(data, &hash, Some(&salt), None));
/// ```
#[cfg(feature = "hash")]
pub fn verify_hash(
    data: &[u8],
    original_hash: &[u8],
    stored_salt: Option<&[u8]>,
    algorithm: Option<&str>,
) -> bool {
    let mut input = data.to_vec();
    if let Some(salt) = stored_salt {
        input.extend_from_slice(salt);
    }

    let hash = create_hash(input.as_slice(), algorithm);
    !hash.is_empty() && crate::constant_time_eq(hash.as_slice(), original_hash)
}

/// Creates a hash and returns it as a string.
///
/// Note: the resulting string may contain non-printable characters.
///
/// # Arguments
///
/// * `data` - The string data to hash
///
/// # Returns
///
/// Returns the hash as a UTF-8 string (may contain invalid UTF-8)
///
/// # Note
///
/// Mainly for legacy compatibility. Consider using
/// `create_hash` and hex-encoding the result instead.
#[cfg(feature = "hash")]
pub fn create_string_hash(data: &str) -> String {
    let mut hasher = blake2::Blake2b512::new();
    hasher.update(data.as_bytes());
    let hash = hasher.finalize();
    String::from_utf8_lossy(&hash[..]).to_string()
}

/// Creates a Blake2b-512 hash as lowercase hex — safe for UTF-8 KV store keys.
#[cfg(feature = "hash")]
pub fn create_string_hash_hex(data: &str) -> String {
    let hash = blake2_hash(data.as_bytes());
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Internal function: Creates a Blake2b-512 hash
///
/// This is the core hashing function used by other public functions.
///
/// # Arguments
///
/// * `data` - The data to hash
///
/// # Returns
///
/// Returns the 64-byte Blake2b-512 hash
#[cfg(feature = "hash")]
pub(crate) fn blake2_hash(data: &[u8]) -> Vec<u8> {
    let mut hasher = blake2::Blake2b512::new();
    hasher.update(data);
    let hash = hasher.finalize();
    hash[..].to_vec()
}

/// A cryptographic hasher implementation using Blake2b
///
/// This struct implements the `std::hash::Hasher` and `std::hash::BuildHasher` traits,
/// allowing it to be used with Rust's standard collections like HashMap and HashSet.
///
/// # Security Note
///
/// While this uses a cryptographic hash function, it's designed for use with
/// standard Rust collections. For security-critical hashing, use the dedicated
/// hash functions in this module.
///
/// # Examples
///
/// ```rust,ignore
/// use std::collections::HashMap;
/// use product_os_security::hash::ProductOSHasher;
///
/// let hasher = ProductOSHasher::new();
/// let mut map: HashMap<String, i32, ProductOSHasher> = HashMap::with_hasher(hasher);
/// ```
#[cfg(feature = "hasher")]
#[derive(Clone, Debug)]
pub struct ProductOSHasher {
    hasher: blake2::Blake2b<blake2::digest::typenum::U8>,
}

#[cfg(feature = "hasher")]
impl ProductOSHasher {
    /// Creates a new ProductOSHasher
    pub fn new() -> Self {
        Self {
            hasher: blake2::Blake2b::default(),
        }
    }
}

#[cfg(feature = "hasher")]
impl std::hash::Hasher for ProductOSHasher {
    fn finish(&self) -> u64 {
        u64::from_be_bytes(self.hasher.clone().finalize().into())
    }

    fn write(&mut self, bytes: &[u8]) {
        self.hasher.update(bytes)
    }
}

#[cfg(feature = "hasher")]
impl std::hash::BuildHasher for ProductOSHasher {
    type Hasher = ProductOSHasher;

    fn build_hasher(&self) -> Self::Hasher {
        ProductOSHasher::default()
    }
}

#[cfg(feature = "hasher")]
impl Default for ProductOSHasher {
    fn default() -> Self {
        ProductOSHasher::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(feature = "hash")]
    fn test_create_hash() {
        let data = b"Hello, World!";
        let hash = create_hash(data, None);

        // Blake2b-512 produces 64-byte hashes by default
        assert_eq!(hash.len(), 64);

        // Same input should produce same hash
        let hash2 = create_hash(data, None);
        assert_eq!(hash, hash2);
    }

    #[test]
    #[cfg(feature = "hash")]
    fn test_create_string_hash() {
        let data = "Test String";
        let hash_string = create_string_hash(data);

        // Should return a string (uses from_utf8_lossy which may insert replacement chars)
        assert!(!hash_string.is_empty());
        // Length varies due to UTF-8 replacement characters for invalid bytes
        assert!(hash_string.len() >= 64);
    }

    #[test]
    #[cfg(feature = "hash")]
    fn test_verify_hash() {
        let data = b"Verify me";
        let hash = create_hash(data, None);

        // Correct data should verify
        assert!(verify_hash(data, &hash, None, None));

        // Wrong data should not verify
        assert!(!verify_hash(b"Wrong data", &hash, None, None));
    }

    #[test]
    #[cfg(all(feature = "hash", feature = "generator"))]
    fn test_create_salted_hash() {
        let data = b"Salted data";
        use product_os_random::{SeedableRng, StdRng, RNG};
        let rng = RNG::Std(StdRng::from_seed([0u8; 32]));
        let mut generator = RandomGenerator::new(Some(rng));

        let (hash1, salt1) = create_salted_hash(data, &mut generator, None);

        // Create new generator for second hash
        let rng2 = RNG::Std(StdRng::from_seed([1u8; 32]));
        let mut generator2 = RandomGenerator::new(Some(rng2));
        let (hash2, salt2) = create_salted_hash(data, &mut generator2, None);

        // Different salts should produce different hashes
        assert_ne!(salt1, salt2);
        assert_ne!(hash1, hash2);

        // But both should be valid lengths (64 bytes for Blake2b-512)
        assert_eq!(hash1.len(), 64);
        assert_eq!(hash2.len(), 64);
    }

    #[test]
    #[cfg(feature = "hasher")]
    fn test_product_os_hasher() {
        use std::collections::HashMap;

        let hasher_builder = ProductOSHasher::default();
        let mut map = HashMap::with_hasher(hasher_builder);

        map.insert("key1", "value1");
        map.insert("key2", "value2");

        assert_eq!(map.get("key1"), Some(&"value1"));
        assert_eq!(map.get("key2"), Some(&"value2"));
        assert_eq!(map.get("key3"), None);
    }
}
