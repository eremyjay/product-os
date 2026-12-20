//! Password hashing module
//!
//! This module provides secure password hashing using Argon2id, the winner of the
//! Password Hashing Competition and recommended by OWASP for password storage.
//!
//! # Security
//!
//! - Uses Argon2id algorithm (hybrid of Argon2i and Argon2d)
//! - Automatic salt generation
//! - Memory-hard and CPU-hard to resist attacks

//! - Constant-time verification
//!
//! # Examples
//!
//! ```rust,ignore
//! use product_os_security::password::{password_hash, password_verify};
//!
//! // Hash a password
//! let password = b"user-password";
//! let hash = password_hash(password).expect("Failed to hash");
//!
//! // Verify the password
//! assert!(password_verify(&hash, password));
//! assert!(!password_verify(&hash, b"wrong-password"));
//! ```

use std::prelude::v1::*;

#[cfg(feature = "password_hash")]
use argon2::password_hash::{PasswordHasher, PasswordVerifier};

/// Hashes a password using Argon2id.
///
/// Creates a secure hash with auto-generated salt, returning the result
/// in PHC string format (includes algorithm parameters, salt, and hash).
///
/// # Arguments
///
/// * `password` - The password bytes to hash
/// * `crypto_rng` - Optional custom cryptographic RNG (when using custom feature)
///
/// # Returns
///
/// Returns `Ok(Vec<u8>)` containing the PHC-encoded hash string, or an error
///
/// # Algorithm Parameters
///
/// - Memory cost: 15000 KiB (~15 MB)
/// - Time cost (iterations): 2
/// - Parallelism: 1
/// - Algorithm: Argon2id v0x13
///
/// # Security Considerations
///
/// - Store the returned hash securely (e.g., in a database)
/// - Never store plain text passwords
/// - The hash includes the salt, so no separate storage is needed
/// - The parameters are tuned for a balance of security and performance
/// - Consider increasing memory/time costs for higher security environments
///
/// # Examples
///
/// ```rust,ignore
/// let password = b"super-secret-password";
/// match password_hash(password) {
///     Ok(hash) => {
///         // Store hash in database
///         println!("Hash length: {}", hash.len());
///     }
///     Err(e) => eprintln!("Hashing failed: {}", e),
/// }
/// ```
///
/// # Errors
///
/// Returns an error if:
/// - The password is too long (>4GB)
/// - Memory allocation fails
/// - Internal argon2 error occurs
#[cfg(feature = "password_hash")]
#[allow(clippy::unwrap_used, clippy::missing_panics_doc)]
pub fn password_hash(
    password: &[u8],
    #[cfg(all(feature = "custom", not(feature = "thread_send")))]
    crypto_rng: impl product_os_random::RngCrypto + 'static,
) -> Result<Vec<u8>, argon2::password_hash::errors::Error> {
    let argon2 = argon2::Argon2::new(
        argon2::Algorithm::Argon2id,
        argon2::Version::V0x13,
        argon2::Params::new(15000, 2, 1, None).unwrap(),
    );

    let salt = {
        #[cfg(feature = "thread_send")]
        {
            use product_os_random::SeedableRng;
            argon2::password_hash::SaltString::generate(product_os_random::CryptoRNG::Std(
                product_os_random::StdRng::from_entropy(),
            ))
        }
        #[cfg(all(feature = "custom", not(feature = "thread_send")))]
        {
            argon2::password_hash::SaltString::generate(product_os_random::CustomCryptoRng::new(
                crypto_rng,
            ))
        }
        #[cfg(not(any(feature = "thread_send", feature = "custom")))]
        {
            use product_os_random::SeedableRng;
            argon2::password_hash::SaltString::generate(product_os_random::CryptoRNG::Std(
                product_os_random::StdRng::from_entropy(),
            ))
        }
    };

    let password_hash = argon2.hash_password(password, &salt)?;

    Ok(password_hash.to_string().as_bytes().to_vec())
}

/// Verifies a password against a stored hash.
///
/// Performs constant-time verification against an Argon2 hash in PHC string
/// format (as produced by `password_hash`).
///
/// # Arguments
///
/// * `hash` - The stored password hash (PHC string format)
/// * `input` - The password to verify
///
/// # Returns
///
/// Returns `true` if the password matches, `false` otherwise
///
/// # Security Considerations
///
/// - Verification is performed in constant time to prevent timing attacks
/// - Always use this function rather than comparing hashes directly
/// - A `false` return could mean:
///   - Wrong password
///   - Invalid hash format
///   - Corrupted hash data
///
/// # Examples
///
/// ```rust,ignore
/// let password = b"user-password";
/// let hash = password_hash(password).unwrap();
///
/// // Correct password
/// assert!(password_verify(&hash, password));
///
/// // Wrong password
/// assert!(!password_verify(&hash, b"wrong"));
///
/// // Invalid hash format
/// assert!(!password_verify(b"invalid", password));
/// ```
///
/// # Performance
///
/// Verification performs the same computation as hashing, so it will take
/// approximately the same time (intentionally slow to resist brute force).
#[cfg(feature = "password_hash")]
pub fn password_verify(hash: &[u8], input: &[u8]) -> bool {
    let hash_str = String::from_utf8_lossy(hash);
    match argon2::PasswordHash::new(hash_str.as_ref()) {
        Ok(password_hash) => argon2::Argon2::default()
            .verify_password(input, &password_hash)
            .is_ok(),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(all(feature = "password_hash", feature = "thread_send"))]
    fn test_password_hash_and_verify() {
        let password = b"my_secure_password_123";

        // Hash the password
        let hash = password_hash(password).expect("Password hashing should succeed");

        // Hash should not be empty
        assert!(!hash.is_empty());

        // Correct password should verify
        assert!(password_verify(&hash, password));

        // Wrong password should not verify
        assert!(!password_verify(&hash, b"wrong_password"));
    }

    #[test]
    #[cfg(feature = "password_hash")]
    fn test_password_verify_invalid_hash() {
        let password = b"test_password";
        let invalid_hash = b"not_a_valid_argon2_hash";

        // Should return false for invalid hash format
        assert!(!password_verify(invalid_hash, password));
    }
}
