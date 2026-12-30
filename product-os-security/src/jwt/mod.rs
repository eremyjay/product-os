//! JSON Web Token (JWT) module
//!
//! This module provides JWT generation, signing, encryption, and verification
//! using HMAC-SHA256 (HS256) signatures and optional XChaCha20-Poly1305 encryption.
//!
//! # Features
//!
//! - JWT creation with standard and custom claims
//! - Optional JWT encryption for confidentiality
//! - Time-based expiration and not-before validation
//! - Configurable issuers, audiences, and JWT IDs
//!
//! # Examples
//!
//! ```rust,ignore
//! use product_os_security::jwt::{JWTGenerator, DefaultClaims};
//!
//! let mut generator = JWTGenerator::new(
//!     None,
//!     None,
//!     "my-service".to_string(),
//!     3600, // 1 hour
//!     "my-app".to_string(),
//!     32,
//! );
//!
//! let secret = b"jwt-signing-secret-key";
//! let (token, jti) = generator.jwt_auth(
//!     "user123".to_string(),
//!     None,
//!     None,
//!     None::<DefaultClaims>,
//!     None,
//!     secret,
//!     None,
//! ).unwrap();
//! ```

use std::collections::BTreeMap;
use std::prelude::v1::*;

#[cfg(feature = "jwt_auth_verify")]
use jwt_compact::{
    alg::{Hs256, Hs256Key},
    prelude::*,
};
#[cfg(feature = "jwt_auth_verify")]
use serde::{Deserialize, Serialize};
#[cfg(feature = "jwt_auth_verify")]
use serde_json::Value;

#[cfg(any(feature = "generator", feature = "symmetric_encrypt_decrypt"))]
use crate::{RandomGenerator, RandomGeneratorTemplate};

/// Trait for JWT custom claims
///
/// Implement this trait to create custom claim types that can be verified.
#[cfg(feature = "jwt_auth_verify")]
pub trait TokenClaims<'a, T>: Clone {
    /// Verifies these claims against expected values
    fn verify(&self, verify_map: &T) -> bool;
}

/// Standard JWT claims (issuer, subject, audience, JWT ID)
///
/// These are the minimal standard claims for JWT tokens.
#[cfg(feature = "jwt_auth_verify")]
#[derive(Debug, PartialEq, Clone, Serialize, Deserialize)]
pub struct DefaultClaims {
    #[serde(rename = "iss")]
    /// JWT issuer
    pub issuer: String,
    #[serde(rename = "sub")]
    /// JWT subject (usually user ID)
    pub subject: String,
    #[serde(rename = "aud")]
    /// JWT audience
    pub audience: String,
    #[serde(rename = "jti")]
    /// JWT ID (for replay prevention)
    pub jwt_id: String,
}

#[cfg(feature = "jwt_auth_verify")]
impl DefaultClaims {
    /// Creates DefaultClaims from a vector of key-value pairs
    pub fn from_vector(vector: Vec<(String, serde_json::Value)>) -> Self {
        let mut claims = Self {
            issuer: String::new(),
            subject: String::new(),
            audience: String::new(),
            jwt_id: String::new(),
        };

        for (claim, value) in vector.iter() {
            let value = match value {
                Value::Null => String::new(),
                Value::Bool(b) => b.to_string(),
                Value::Number(n) => n.to_string(),
                Value::String(s) => s.clone(),
                Value::Array(_) | Value::Object(_) => String::new(),
            };

            match claim.as_str() {
                "issuer" => claims.issuer = value,
                "subject" => claims.subject = value,
                "audience" => claims.audience = value,
                "jwt_id" => claims.jwt_id = value,
                _ => {}
            }
        }

        claims
    }
}

#[cfg(feature = "jwt_auth_verify")]
impl TokenClaims<'_, DefaultClaims> for DefaultClaims {
    fn verify(&self, verify_map: &DefaultClaims) -> bool {
        self.issuer == verify_map.issuer
            && self.subject == verify_map.subject
            && self.audience == verify_map.audience
            && self.jwt_id == verify_map.jwt_id
    }
}

/// Empty claims struct for JWTs without custom claims
#[cfg(feature = "jwt_auth_verify")]
#[derive(Debug, PartialEq, Clone, Serialize, Deserialize)]
pub struct EmptyClaims {}

#[cfg(feature = "jwt_auth_verify")]
impl EmptyClaims {
    /// Creates a new EmptyClaims instance
    pub fn new() -> Self {
        EmptyClaims {}
    }
}

#[cfg(feature = "jwt_auth_verify")]
impl Default for EmptyClaims {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "jwt_auth_verify")]
impl TokenClaims<'_, EmptyClaims> for EmptyClaims {
    /// Always returns `true` since there are no custom claims to verify.
    fn verify(&self, _verify_map: &EmptyClaims) -> bool {
        true
    }
}

/// Custom claims as a flexible key-value map
#[cfg(feature = "jwt_auth_verify")]
#[derive(Debug, PartialEq, Clone, Serialize, Deserialize)]
pub struct CustomClaims {
    /// Claims as string key-value pairs
    pub claims: BTreeMap<String, String>,
}

#[cfg(feature = "jwt_auth_verify")]
impl CustomClaims {
    /// Creates CustomClaims from a vector of key-value pairs
    pub fn from_vector(vector: Vec<(String, serde_json::Value)>) -> Self {
        let mut claims = BTreeMap::new();

        for (claim, value) in vector.iter() {
            let value = match value {
                Value::Null => String::new(),
                Value::Bool(b) => b.to_string(),
                Value::Number(n) => n.to_string(),
                Value::String(s) => s.clone(),
                Value::Array(_) | Value::Object(_) => String::new(),
            };

            claims.insert(claim.clone(), value);
        }

        Self { claims }
    }
}

#[cfg(feature = "jwt_auth_verify")]
impl TokenClaims<'_, CustomClaims> for CustomClaims {
    fn verify(&self, verify_map: &CustomClaims) -> bool {
        for (verify_claim, verify_value) in verify_map.claims.iter() {
            match self.claims.get(verify_claim.as_str()) {
                None => return false,
                Some(value) => {
                    if value.as_str() != verify_value.as_str() {
                        return false;
                    }
                }
            }
        }
        true
    }
}

/// JWT error types
#[cfg(feature = "jwt_auth_verify")]
#[derive(Debug)]
pub enum JWTError {
    /// Invalid signature
    InvalidSignature,
    /// Invalid encryption key
    InvalidKey,
    /// Failed to encode JWT
    EncodeFailure,
    /// Failed to decode JWT
    DecodeFailure,
    /// Invalid or expired claims
    InvalidClaims,
    /// Invalid nonce for encryption
    InvalidNonce,
}

#[cfg(feature = "jwt_auth_verify")]
impl std::fmt::Display for JWTError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JWTError::InvalidSignature => f.write_str("invalid signature"),
            JWTError::InvalidKey => f.write_str("invalid encryption key"),
            JWTError::EncodeFailure => f.write_str("failed to encode JWT"),
            JWTError::DecodeFailure => f.write_str("failed to decode JWT"),
            JWTError::InvalidClaims => f.write_str("invalid or expired claims"),
            JWTError::InvalidNonce => f.write_str("invalid nonce for encryption"),
        }
    }
}

#[cfg(feature = "jwt_auth_verify")]
impl std::error::Error for JWTError {}

/// JWT generator and verifier
///
/// This struct manages JWT creation with configurable defaults for
/// issuer, audience, expiration, and JWT ID length.
#[cfg(feature = "jwt_auth_verify")]
pub struct JWTGenerator {
    issuer: String,
    default_until: i64,
    default_audience: String,
    jti_length: usize,
    random_generator: RandomGenerator,
    time_generator: product_os_async_executor::moment::Moment,
}

#[cfg(feature = "jwt_auth_verify")]
impl JWTGenerator {
    /// Creates a new JWT generator
    ///
    /// # Arguments
    ///
    /// * `gen` - Optional custom RNG
    /// * `func` - Optional custom time function for testing
    /// * `issuer` - Default issuer claim
    /// * `default_until` - Default expiration in seconds from now
    /// * `default_audience` - Default audience claim
    /// * `jti_length` - Length of JWT ID to generate
    pub fn new(
        gen: Option<product_os_random::RNG>,
        func: Option<fn() -> chrono::DateTime<chrono::Utc>>,
        issuer: String,
        default_until: i64,
        default_audience: String,
        jti_length: usize,
    ) -> Self {
        let time_gen =
            product_os_async_executor::moment::Moment::new(Some(func.unwrap_or(chrono::Utc::now)));

        Self {
            issuer,
            default_until,
            default_audience,
            jti_length,
            random_generator: RandomGenerator::new(gen),
            time_generator: time_gen,
        }
    }

    /// Gets the default expiration time
    pub fn get_default_until(&self) -> &i64 {
        &self.default_until
    }

    /// Gets the default audience
    pub fn get_default_audience(&self) -> String {
        self.default_audience.clone()
    }

    /// Generates default claims
    pub fn generate_default_claims(
        &self,
        subject: String,
        audience: Option<String>,
        jwt_id: String,
    ) -> DefaultClaims {
        let audience = audience.unwrap_or_else(|| self.default_audience.clone());

        DefaultClaims {
            issuer: self.issuer.clone(),
            subject,
            audience,
            jwt_id,
        }
    }

    /// Creates a JWT with optional encryption
    ///
    /// This is the main JWT creation function supporting:
    /// - Standard and custom claims
    /// - Time-based expiration
    /// - Optional JWT encryption
    ///
    /// # Arguments
    ///
    /// * `subject` - Subject claim (e.g., user ID)
    /// * `audience` - Optional audience (uses default if None)
    /// * `until` - Optional custom expiration time
    /// * `custom_claims` - Optional custom claims
    /// * `custom_header` - Optional custom JWT header
    /// * `jwt_secret` - HMAC signing key
    /// * `encryption_key` - Optional 32-byte encryption key
    /// * `gen` - Optional RNG for non-std environments
    ///
    /// # Returns
    ///
    /// Returns `Ok((token, jti))` where token is the JWT string and jti is the JWT ID
    ///
    /// # Security Considerations
    ///
    /// - Keep jwt_secret secure (minimum 32 bytes recommended)
    /// - If using encryption, keep encryption_key secure
    /// - JWT ID (jti) can be used to prevent replay attacks
    /// - Tokens include expiration and not-before times
    #[allow(
        clippy::too_many_arguments,
        clippy::missing_errors_doc,
        unused_variables,
        unused_mut
    )]
    pub fn jwt_auth<'a, T: TokenClaims<'a, T> + Serialize>(
        &mut self,
        subject: String,
        audience: Option<String>,
        until: Option<chrono::DateTime<chrono::Utc>>,
        custom_claims: Option<T>,
        custom_header: Option<Header>,
        jwt_secret: &[u8],
        encryption_key: Option<&[u8]>,
        #[cfg(not(feature = "jwt_encrypt_decrypt_std"))] mut gen: Option<product_os_random::RNG>,
    ) -> Result<(String, String), JWTError> {
        let header = custom_header.unwrap_or_else(Header::empty);
        let now = self.time_generator.now();
        let audience = audience.unwrap_or_else(|| self.default_audience.clone());
        if subject.is_empty() || audience.is_empty() || self.issuer.is_empty() {
            return Err(JWTError::InvalidClaims);
        }
        let mut custom = match custom_claims {
            Some(value) => serde_json::to_value(value).map_err(|_| JWTError::InvalidClaims)?,
            None => serde_json::Value::Object(Default::default()),
        };
        let object = custom.as_object_mut().ok_or(JWTError::InvalidClaims)?;
        // jwt-compact supplies these fields separately. Duplicate names would
        // produce ambiguous tokens after flattening.
        if ["exp", "nbf", "iat"]
            .iter()
            .any(|name| object.contains_key(*name))
        {
            return Err(JWTError::InvalidClaims);
        }
        let jti = object
            .get("jti")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(String::from)
            .unwrap_or_else(|| self.random_generator.get_random_string(self.jti_length));
        if jti.is_empty() {
            return Err(JWTError::InvalidClaims);
        }
        object.insert("iss".into(), Value::String(self.issuer.clone()));
        object.insert("sub".into(), Value::String(subject));
        object.insert("aud".into(), Value::String(audience));
        object.insert("jti".into(), Value::String(jti.clone()));

        let expiration = match until {
            Some(value) => value,
            None => now
                .checked_add_signed(
                    chrono::Duration::try_seconds(self.default_until)
                        .ok_or(JWTError::InvalidClaims)?,
                )
                .ok_or(JWTError::InvalidClaims)?,
        };
        if expiration <= now {
            return Err(JWTError::InvalidClaims);
        }
        let mut claims = Claims::new(custom).set_not_before(now);
        claims.issued_at = Some(now);
        claims.expiration = Some(expiration);
        let key = Hs256Key::new(jwt_secret);
        let jwt = Hs256
            .token(&header, &claims, &key)
            .map_err(|_| JWTError::EncodeFailure)?;
        match encryption_key {
            None => Ok((jwt, jti)),
            Some(enc_secret) => {
                #[cfg(feature = "jwt_encrypt_decrypt")]
                {
                    let nonce = crate::encryption::create_nonce(
                        #[cfg(not(feature = "jwt_encrypt_decrypt_std"))]
                        &mut gen,
                    )
                    .map_err(|_| JWTError::InvalidKey)?;
                    let secret =
                        orion::hazardous::aead::xchacha20poly1305::SecretKey::try_from(enc_secret)
                            .map_err(|_| JWTError::InvalidKey)?;
                    let mut output = vec![0; jwt.len() + 16];
                    orion::hazardous::aead::xchacha20poly1305::XChaCha20Poly1305::seal(
                        &secret,
                        &nonce,
                        jwt.as_bytes(),
                        None,
                        &mut output,
                    )
                    .map_err(|_| JWTError::EncodeFailure)?;
                    // Carry the public nonce with the ciphertext. The second
                    // return value remains the signed JWT ID in both modes.
                    let mut envelope = nonce.as_ref().to_vec();
                    envelope.extend_from_slice(&output);
                    Ok((crate::encoding::base64_encode(&envelope), jti))
                }
                #[cfg(not(feature = "jwt_encrypt_decrypt"))]
                {
                    let _ = enc_secret;
                    Err(JWTError::InvalidKey)
                }
            }
        }
    }

    /// Read signature-verified claims for inspection. This does not validate time, issuer or audience.
    /// Use `jwt_verify_auth` for authentication.
    ///
    /// # Arguments
    ///
    /// * `token` - The JWT token string
    /// * `jwt_secret` - HMAC signing key
    /// * `nonce` - Detached nonce for legacy tokens, or empty for new encrypted tokens
    /// * `decryption_key` - Optional decryption key
    ///
    /// # Returns
    ///
    /// Returns `Ok((token_string, Token<T>))` with the decrypted token and parsed claims
    #[cfg(feature = "jwt_auth_verify")]
    #[allow(clippy::missing_errors_doc, unused_variables)]
    pub fn jwt_get_token_claims<'a, T: TokenClaims<'a, T> + serde::de::DeserializeOwned>(
        &self,
        token: &str,
        jwt_secret: &[u8],
        nonce: &[u8],
        decryption_key: Option<&[u8]>,
    ) -> Result<(String, Token<T>), JWTError> {
        let token_string = match decryption_key {
            None => token.to_owned(),
            Some(dec_secret) => {
                #[cfg(feature = "jwt_encrypt_decrypt")]
                {
                    let decoded = crate::encoding::try_base64_decode(token)
                        .map_err(|_| JWTError::InvalidSignature)?;
                    // New tokens carry the nonce before the ciphertext.
                    // A supplied nonce permits reading legacy detached envelopes.
                    let (nonce_bytes, ciphertext) = if nonce.is_empty() {
                        if decoded.len() < 24 + 16 {
                            return Err(JWTError::InvalidSignature);
                        }
                        decoded.split_at(24)
                    } else {
                        (nonce, decoded.as_slice())
                    };
                    if ciphertext.len() < 16 {
                        return Err(JWTError::InvalidSignature);
                    }
                    let secret =
                        orion::hazardous::aead::xchacha20poly1305::SecretKey::try_from(dec_secret)
                            .map_err(|_| JWTError::InvalidKey)?;
                    let nonce =
                        orion::hazardous::aead::xchacha20poly1305::Nonce::try_from(nonce_bytes)
                            .map_err(|_| JWTError::InvalidNonce)?;
                    let mut output = vec![0; ciphertext.len() - 16];
                    orion::hazardous::aead::xchacha20poly1305::XChaCha20Poly1305::open(
                        &secret,
                        &nonce,
                        ciphertext,
                        None,
                        &mut output,
                    )
                    .map_err(|_| JWTError::InvalidSignature)?;
                    String::from_utf8(output).map_err(|_| JWTError::InvalidSignature)?
                }
                #[cfg(not(feature = "jwt_encrypt_decrypt"))]
                {
                    return Err(JWTError::InvalidKey);
                }
            }
        };

        let token = UntrustedToken::new(&token_string).map_err(|_| JWTError::DecodeFailure)?;

        let key = Hs256Key::new(jwt_secret);

        let token_claims: Token<T> = Hs256
            .validator(&key)
            .validate(&token)
            .map_err(|_| JWTError::InvalidSignature)?;

        Ok((token_string, token_claims))
    }

    /// Verifies a JWT and its claims.
    ///
    /// Performs complete JWT verification including:
    /// - Signature verification
    /// - Expiration checking
    /// - Not-before time checking
    /// - Custom claims verification
    ///
    /// # Arguments
    ///
    /// * `verify_claims` - Expected claim values to verify against
    /// * `token` - The JWT token string
    /// * `jwt_secret` - HMAC signing key
    /// * `nonce` - Nonce for encrypted JWTs
    /// * `decryption_key` - Optional decryption key
    ///
    /// # Returns
    ///
    /// Returns `Ok((token_string, claims))` if verification succeeds
    #[cfg(feature = "jwt_auth_verify")]
    #[allow(clippy::missing_errors_doc)]
    pub fn jwt_verify_auth<'a, T: TokenClaims<'a, T> + serde::de::DeserializeOwned>(
        &self,
        verify_claims: &T,
        token: &str,
        jwt_secret: &[u8],
        nonce: &[u8],
        decryption_key: Option<&[u8]>,
    ) -> Result<(String, T), JWTError> {
        self.jwt_verify_auth_for_audience(
            verify_claims,
            token,
            jwt_secret,
            nonce,
            decryption_key,
            &self.default_audience,
        )
    }

    /// Verify a token for an explicitly selected audience.
    ///
    /// Use this when issuing a token with an audience different from the default.
    #[allow(clippy::too_many_arguments)]
    pub fn jwt_verify_auth_for_audience<'a, T: TokenClaims<'a, T> + serde::de::DeserializeOwned>(
        &self,
        verify_claims: &T,
        token: &str,
        jwt_secret: &[u8],
        nonce: &[u8],
        decryption_key: Option<&[u8]>,
        expected_audience: &str,
    ) -> Result<(String, T), JWTError> {
        let (token_string, token_claims) =
            self.jwt_get_token_claims::<T>(token, jwt_secret, nonce, decryption_key)?;
        let time_options = TimeOptions::new(
            chrono::Duration::seconds(5),
            self.time_generator.get_function(),
        );
        let claims = token_claims.claims();
        claims
            .validate_expiration(&time_options)
            .map_err(|_| JWTError::InvalidClaims)?;
        claims
            .validate_maturity(&time_options)
            .map_err(|_| JWTError::InvalidClaims)?;

        // Inspect registered claims even when T ignores them during deserialization.
        let untrusted = UntrustedToken::new(&token_string).map_err(|_| JWTError::DecodeFailure)?;
        let registered: Token<Value> = Hs256
            .validator(&Hs256Key::new(jwt_secret))
            .validate(&untrusted)
            .map_err(|_| JWTError::InvalidSignature)?;
        let custom = &registered.claims().custom;
        if custom.get("iss").and_then(Value::as_str) != Some(self.issuer.as_str())
            || custom.get("aud").and_then(Value::as_str) != Some(expected_audience)
            || custom
                .get("sub")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
            || custom
                .get("jti")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
            || !claims.custom.verify(verify_claims)
        {
            return Err(JWTError::InvalidClaims);
        }
        Ok((token_string, claims.custom.clone()))
    }
}
