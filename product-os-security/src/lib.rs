//! Product OS Security
//!
//! A cryptographic library providing authentication, encryption,
//! hashing, JWT management, and certificate operations for the Product OS ecosystem.
//!
//! # Features
//!
//! This crate is designed to work in both `std` and `no_std` environments, with
//! features that can be selectively enabled:
//!
//! ## Authentication & Verification
//! - `auth_verify` - Request authentication and verification
//! - `jwt_auth_verify` - JWT token generation and verification
//! - `jwt_encrypt_decrypt` - Encrypted JWT tokens
//!
//! ## Cryptographic Operations
//! - `hash` - Blake2b hashing with salt support
//! - `hasher` - Custom hasher for Rust collections
//! - `mac` - Message Authentication Codes
//! - `hmac_sha256` - AWS-LC-backed HMAC-SHA-256 verification
//! - `password_hash` - Argon2 password hashing
//!
//! ## Encryption
//! - `symmetric_encrypt_decrypt` - XChaCha20-Poly1305 AEAD
//! - `public_private_sign_verify` - ML-DSA-65 signatures via AWS-LC
//!
//! ## Key Exchange
//! - `ml_kem_key_store` - ML-KEM-768 key encapsulation via AWS-LC
//!
//! ## Other Features
//! - `time_otp` - Time-based One-Time Passwords (TOTP)
//! - `certificates` - X.509 certificate material using ML-DSA-65
//! - `string_safe` - URI encoding/decoding
//! - `generator` - Random value generation
//!
//! # Examples
//!
//! ## Basic Hashing
//!
//! ```rust,ignore
//! use product_os_security::create_hash;
//!
//! let data = b"Hello, World!";
//! let hash = create_hash(data, None);
//! ```
//!
//! ## Password Hashing
//!
//! ```rust,ignore
//! use product_os_security::{password_hash, password_verify};
//!
//! let password = b"user-password";
//! let hash = password_hash(password).unwrap();
//! assert!(password_verify(&hash, password));
//! ```
//!
//! ## JWT Authentication
//!
//! ```rust,ignore
//! use product_os_security::JWTGenerator;
//!
//! let mut generator = JWTGenerator::new(
//!     None, None,
//!     "issuer".to_string(),
//!     3600,
//!     "audience".to_string(),
//!     32,
//! );
//!
//! let secret = b"jwt-secret-key";
//! let (token, jti) = generator.jwt_auth(
//!     "user123".to_string(),
//!     None, None, None, None,
//!     secret, None,
//! ).unwrap();
//! ```
//!
//! # Security Considerations
//!
//! - Always use cryptographically secure random number generators
//! - Protect secret keys and never commit them to version control
//! - Use appropriate key lengths (minimum 32 bytes for symmetric keys)
//! - Validate all inputs before cryptographic operations
//! - Keep dependencies updated for security patches
//!
//! # no_std Support
//!
//! This crate supports `no_std` environments with `alloc`. Some features require `std`:
//! - `public_private_sign_verify` - Requires std
//! - `certificates` - Requires std
//! - `jwt_encrypt_decrypt_std` - Uses std for RNG

#![no_std]
extern crate alloc;
extern crate no_std_compat as std;

/// Constant-time byte comparison to prevent timing attacks.
///
/// Compares two byte slices in constant time. Returns `false` immediately
/// if the lengths differ (this leaks length information, which is acceptable
/// for fixed-length cryptographic values like hashes and MACs).
///
/// # Arguments
///
/// * `a` - First byte slice
/// * `b` - Second byte slice
///
/// # Returns
///
/// Returns `true` if both slices are equal, `false` otherwise.
#[inline]
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut result: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        result |= x ^ y;
    }
    result == 0
}

/// Security configuration types (Security, CSPConfig)
pub mod config;
pub use config::{CSPConfig, Security};

// Module declarations with feature gates
#[cfg(feature = "certificates")]
pub mod certificates;

#[cfg(feature = "quantum_tls")]
pub mod quantum_tls;

#[cfg(any(feature = "quantum_tls", feature = "classical_tls"))]
pub mod tls_policy;

#[cfg(feature = "classical_tls")]
pub mod classical_tls;

#[cfg(feature = "hmac_sha256")]
pub mod hmac;

/// Create a Reqwest async client builder after installing the repository's
/// restricted quantum TLS provider. The calling crate must depend on
/// Reqwest with a no-provider Rustls feature.
#[cfg(feature = "quantum_tls")]
#[macro_export]
macro_rules! quantum_reqwest_client_builder {
    () => {{
        if !$crate::quantum_tls::install_quantum_tls_provider() {
            panic!("a non-Product OS TLS provider is already installed");
        }
        ::reqwest::Client::builder()
    }};
}

/// Create a Reqwest blocking client builder after installing the repository's
/// restricted quantum TLS provider. The calling crate must depend on
/// Reqwest with a no-provider Rustls feature.
#[cfg(feature = "quantum_tls")]
#[macro_export]
macro_rules! quantum_reqwest_blocking_client_builder {
    () => {{
        if !$crate::quantum_tls::install_quantum_tls_provider() {
            panic!("a non-Product OS TLS provider is already installed");
        }
        ::reqwest::blocking::Client::builder()
    }};
}

/// Build a Reqwest async client with the restricted quantum TLS provider.
#[cfg(feature = "quantum_tls")]
#[macro_export]
macro_rules! quantum_reqwest_client {
    () => {{
        $crate::quantum_reqwest_client_builder!()
            .build()
            .expect("failed to build the restricted quantum Reqwest client")
    }};
}

/// Build a Reqwest blocking client with the restricted quantum TLS provider.
#[cfg(feature = "quantum_tls")]
#[macro_export]
macro_rules! quantum_reqwest_blocking_client {
    () => {{
        $crate::quantum_reqwest_blocking_client_builder!()
            .build()
            .expect("failed to build the restricted quantum Reqwest client")
    }};
}

#[cfg(feature = "quantum_jwt")]
pub mod quantum_jwt;

#[cfg(any(feature = "auth_verify", feature = "byte_vector"))]
pub mod auth;

#[cfg(any(feature = "hash", feature = "hasher"))]
pub mod hash;

#[cfg(feature = "mac")]
pub(crate) mod mac;

#[cfg(feature = "jwt_auth_verify")]
pub mod jwt;

#[cfg(any(feature = "public_private_sign_verify", feature = "ml_kem_key_store"))]
pub mod keys;

#[cfg(any(feature = "symmetric_encrypt_decrypt", feature = "jwt_encrypt_decrypt"))]
pub mod encryption;

#[cfg(feature = "password_hash")]
pub mod password;

#[cfg(feature = "time_otp")]
pub mod otp;

#[cfg(any(
    feature = "auth_verify",
    feature = "jwt_encrypt_decrypt",
    feature = "string_safe",
    feature = "ml_kem_key_store",
    feature = "base64url"
))]
pub mod encoding;

// Re-export commonly used types and functions for backwards compatibility

#[cfg(any(feature = "generator", feature = "symmetric_encrypt_decrypt"))]
pub use product_os_random::{RandomGenerator, RandomGeneratorTemplate};

#[cfg(any(feature = "random", feature = "thread_send"))]
pub use product_os_random::RNG;

#[cfg(all(feature = "random", not(feature = "thread_send")))]
pub use product_os_random::{CryptoRNG, OsRng, ThreadRng};

#[cfg(any(feature = "random", feature = "thread_send"))]
pub use product_os_random::StdRng;

#[cfg(any(feature = "thread_send", feature = "random"))]
pub use product_os_random::SeedableRng;

#[cfg(any(
    feature = "generator",
    feature = "symmetric_encrypt_decrypt",
    feature = "random",
    feature = "thread_send"
))]
pub use product_os_random::{
    generate_random_key, random_alphanumeric, random_bytes, random_from_characters,
    random_password, random_string, random_usize,
};

// Auth module re-exports
#[cfg(any(feature = "auth_verify", feature = "byte_vector"))]
pub use auth::AsByteVector;

#[cfg(feature = "auth_verify")]
#[allow(deprecated)]
pub use auth::{
    create_auth, create_auth_headers, create_auth_json, create_auth_payload, create_auth_query,
    create_auth_request, create_auth_request_json, verify_auth, verify_auth_headers,
    verify_auth_headers_v2, verify_auth_json, verify_auth_payload, verify_auth_query,
    verify_auth_request, verify_auth_request_json,
};

// Hash module re-exports
#[cfg(feature = "hash")]
pub use hash::{
    create_hash, create_salted_hash, create_string_hash, create_string_hash_hex, verify_hash,
};

#[cfg(feature = "hasher")]
pub use hash::ProductOSHasher;

// JWT module re-exports
#[cfg(feature = "jwt_auth_verify")]
pub use jwt::{CustomClaims, DefaultClaims, EmptyClaims, JWTError, JWTGenerator, TokenClaims};

#[cfg(feature = "quantum_tls")]
pub use quantum_tls::{
    install_quantum_tls_provider, quantum_tls_provider,
    quantum_tls_public_ca_provider,
};

#[cfg(feature = "hmac_sha256")]
pub use hmac::verify_hmac_sha256;

// Keys module re-exports
#[cfg(feature = "public_private_sign_verify")]
pub use keys::{
    generate_public_private_keys, get_public_key, private_key_sign, public_key_verify, KeyError,
};

#[cfg(feature = "ml_kem_key_store")]
pub use keys::MlKemKeyStore;

// Encryption module re-exports
#[cfg(any(feature = "jwt_encrypt_decrypt", feature = "symmetric_encrypt_decrypt"))]
pub use encryption::create_nonce;

#[cfg(feature = "symmetric_encrypt_decrypt")]
pub use encryption::{symmetric_decrypt, symmetric_encrypt, CryptoError};

// Password module re-exports
#[cfg(feature = "password_hash")]
pub use password::{password_hash, password_verify};

// OTP module re-exports
#[cfg(feature = "time_otp")]
pub use otp::TimeOTP;

// Encoding module re-exports
#[cfg(feature = "auth_verify")]
#[allow(deprecated)]
pub use encoding::{hex_decode, hex_encode};

#[cfg(feature = "auth_verify")]
pub use encoding::{hex_encode_bytes, try_hex_decode, HexDecodeError};

#[cfg(any(feature = "jwt_encrypt_decrypt", feature = "base64url"))]
pub use encoding::{base64_decode, base64_encode, try_base64_decode, Base64DecodeError};

#[cfg(feature = "string_safe")]
#[allow(deprecated)]
pub use encoding::{decode_uri_component, encode_uri_component};

#[cfg(feature = "string_safe")]
pub use encoding::try_decode_uri_component;
