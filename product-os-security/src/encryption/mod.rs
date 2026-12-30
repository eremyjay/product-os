//! Encryption module
//!
//! This module provides symmetric encryption operations.
//!
//! # Features
//!
//! - Symmetric encryption using XChaCha20-Poly1305
//! - Nonce generation for authenticated encryption
//!
//! # Examples
//!
//! ```rust,ignore
//! use product_os_security::encryption::{symmetric_encrypt, symmetric_decrypt};
//!
//! let key = b"32-byte-secret-key-for-encryption!!";
//! let message = b"Secret message";
//!
//! let (ciphertext, nonce) = symmetric_encrypt(key, message, &mut None).unwrap();
//! let plaintext = symmetric_decrypt(key, &nonce, &ciphertext).unwrap();
//! assert_eq!(plaintext, message);
//! ```

use std::prelude::v1::*;

/// Error type for cryptographic operations
#[derive(Debug)]
pub enum CryptoError {
    /// Unknown error with description
    Unknown(String),
    /// No cryptographically secure random source was supplied.
    RandomnessUnavailable,
}

/// Creates a nonce for XChaCha20-Poly1305 encryption
///
/// # Arguments
///
/// * `gen` - Optional RNG for non-std environments
///
/// # Returns
///
/// Returns a 24-byte nonce suitable for XChaCha20-Poly1305
///
/// # Security Considerations
///
/// - Never reuse a nonce with the same key
/// - Nonces are generated with a cryptographically secure RNG
#[cfg(any(feature = "jwt_encrypt_decrypt", feature = "symmetric_encrypt_decrypt"))]
pub fn create_nonce(
    #[cfg(not(feature = "jwt_encrypt_decrypt_std"))] gen: &mut Option<product_os_random::RNG>,
) -> Result<orion::hazardous::stream::xchacha20::Nonce, CryptoError> {
    #[cfg(feature = "jwt_encrypt_decrypt_std")]
    {
        orion::hazardous::stream::xchacha20::Nonce::generate()
            .map_err(|e| CryptoError::Unknown(e.to_string()))
    }
    #[cfg(not(feature = "jwt_encrypt_decrypt_std"))]
    {
        #[cfg(not(feature = "os-rng"))]
        if gen.is_none() {
            return Err(CryptoError::RandomnessUnavailable);
        }
        let bytes = product_os_random::RandomGenerator::get_random_bytes_one_time(24, gen);
        orion::hazardous::aead::xchacha20poly1305::Nonce::try_from(bytes.as_slice())
            .map_err(|e| CryptoError::Unknown(e.to_string()))
    }
}

/// Encrypts a message using XChaCha20-Poly1305 (AEAD).
///
/// The nonce is automatically generated.
///
/// # Arguments
///
/// * `key` - The 32-byte encryption key
/// * `message` - The plaintext message to encrypt
/// * `gen` - Optional RNG for non-std environments
///
/// # Returns
///
/// Returns `Ok((ciphertext, nonce))` on success, or `Err(CryptoError)` on failure
///
/// # Security Considerations
///
/// - Key must be exactly 32 bytes
/// - Each key+nonce combination must be unique
/// - The nonce is NOT secret and must be stored/transmitted with the ciphertext
/// - The ciphertext includes an authentication tag for integrity verification
///
/// # Panics
///
/// Panics if the key length is not 32 bytes
///
/// # Examples
///
/// ```rust,ignore
/// let key = b"32-byte-key-for-encryption-here!";
/// let message = b"Sensitive data";
///
/// let (ciphertext, nonce) = symmetric_encrypt(key, message, &mut None).unwrap();
/// // Store both ciphertext and nonce for decryption
/// ```
#[cfg(feature = "symmetric_encrypt_decrypt")]
#[allow(clippy::missing_errors_doc)]
pub fn symmetric_encrypt(
    key: &[u8],
    message: &[u8],
    #[cfg(not(feature = "jwt_encrypt_decrypt_std"))] gen: &mut Option<product_os_random::RNG>,
) -> Result<(Vec<u8>, Vec<u8>), CryptoError> {
    match orion::hazardous::aead::xchacha20poly1305::SecretKey::try_from(key) {
        Ok(secret) => {
            let nonce = create_nonce(
                #[cfg(not(feature = "jwt_encrypt_decrypt_std"))]
                gen,
            )?;
            let poly1305_outsize = 16;
            let mut output = vec![0u8; message.len() + poly1305_outsize];
            match orion::hazardous::aead::xchacha20poly1305::XChaCha20Poly1305::seal(
                &secret,
                &nonce,
                message,
                None,
                &mut output,
            ) {
                Ok(_) => Ok((output, nonce.as_ref().to_vec())),
                Err(e) => Err(CryptoError::Unknown(e.to_string())),
            }
        }
        Err(e) => Err(CryptoError::Unknown(format!("Invalid key: {}", e))),
    }
}

/// Decrypts a message encrypted with XChaCha20-Poly1305.
///
/// Fails if the ciphertext has been tampered with or the wrong key is used.
///
/// # Arguments
///
/// * `key` - The 32-byte encryption key (same as used for encryption)
/// * `nonce` - The 24-byte nonce (returned from encryption)
/// * `cipher` - The ciphertext to decrypt (includes authentication tag)
///
/// # Returns
///
/// Returns `Ok(plaintext)` on success, or `Err(CryptoError)` if:
/// - The key is wrong
/// - The ciphertext has been tampered with
/// - The nonce is incorrect
/// - The key/nonce length is invalid
///
/// # Panics
///
/// Panics if the key length is not 32 bytes
///
/// # Examples
///
/// ```rust,ignore
/// let key = b"32-byte-key-for-encryption-here!";
/// let (ciphertext, nonce) = symmetric_encrypt(key, b"message", &mut None).unwrap();
///
/// // Decrypt the message
/// match symmetric_decrypt(key, &nonce, &ciphertext) {
///     Ok(plaintext) => println!("Decrypted: {:?}", plaintext),
///     Err(e) => eprintln!("Decryption failed: {:?}", e),
/// }
/// ```
#[cfg(feature = "symmetric_encrypt_decrypt")]
#[allow(clippy::missing_errors_doc)]
pub fn symmetric_decrypt(key: &[u8], nonce: &[u8], cipher: &[u8]) -> Result<Vec<u8>, CryptoError> {
    match orion::hazardous::aead::xchacha20poly1305::SecretKey::try_from(key) {
        Ok(secret) => match orion::hazardous::aead::xchacha20poly1305::Nonce::try_from(nonce) {
            Ok(nonce) => {
                let poly1305_outsize = 16;
                if cipher.len() < poly1305_outsize {
                    return Err(CryptoError::Unknown(
                        "Ciphertext too short to contain authentication tag".to_string(),
                    ));
                }
                let mut output = vec![0u8; cipher.len() - poly1305_outsize];
                match orion::hazardous::aead::xchacha20poly1305::XChaCha20Poly1305::open(
                    &secret,
                    &nonce,
                    cipher,
                    None,
                    &mut output,
                ) {
                    Ok(_) => Ok(output),
                    Err(e) => Err(CryptoError::Unknown(e.to_string())),
                }
            }
            Err(e) => Err(CryptoError::Unknown(e.to_string())),
        },
        Err(e) => Err(CryptoError::Unknown(format!("Invalid key: {}", e))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(all(
        feature = "symmetric_encrypt_decrypt",
        feature = "jwt_encrypt_decrypt_std"
    ))]
    fn test_symmetric_encrypt_decrypt() {
        let plaintext = b"Quantum migration keeps symmetric AEAD";
        let key = b"32-byte-key-for-xchacha20-poly!!";
        let (ciphertext, nonce) = symmetric_encrypt(key, plaintext).expect("encrypt");
        let decrypted = symmetric_decrypt(key, &nonce, &ciphertext).expect("decrypt");
        assert_eq!(decrypted, plaintext);
    }
}
