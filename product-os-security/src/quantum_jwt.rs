//! Strict ML-DSA-65 signed JSON web tokens for Product OS internal protocols.
//!
//! This compact format intentionally accepts only the private `ML-DSA-65`
//! algorithm identifier. It does not implement RSA, elliptic-curve, or
//! Edwards-curve token compatibility.

use alloc::{format, string::String};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{encoding, keys};

const ALGORITHM: &str = "ML-DSA-65";
const MAX_TOKEN_LEN: usize = 65_536;

/// Error returned when an ML-DSA token cannot be created or validated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuantumJwtError {
    /// Key bytes, token encoding, or signature were invalid.
    InvalidToken,
    /// The token has expired or is not active yet.
    InvalidTime,
    /// JSON serialization or deserialization failed.
    InvalidClaims,
    /// The quantum signing operation failed.
    SigningFailed,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    alg: String,
    typ: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    kid: Option<String>,
}

/// Sign serializable claims as a compact token using ML-DSA-65.
///
/// `private_key_pkcs8` must contain an AWS-LC ML-DSA-65 PKCS#8 key. The token
/// requires a numeric `exp` claim when verified.
pub fn sign<T: Serialize>(
    claims: &T,
    key_id: Option<&str>,
    private_key_pkcs8: &[u8],
) -> Result<String, QuantumJwtError> {
    let header = Header {
        alg: ALGORITHM.into(),
        typ: "JWT".into(),
        kid: key_id.map(String::from),
    };
    let header = encoding::base64_encode(
        &serde_json::to_vec(&header).map_err(|_| QuantumJwtError::InvalidClaims)?,
    );
    let payload = encoding::base64_encode(
        &serde_json::to_vec(claims).map_err(|_| QuantumJwtError::InvalidClaims)?,
    );
    let signing_input = format!("{header}.{payload}");
    let signature = keys::private_key_sign(private_key_pkcs8, signing_input.as_bytes())
        .map_err(|_| QuantumJwtError::SigningFailed)?;
    Ok(format!(
        "{signing_input}.{}",
        encoding::base64_encode(&signature)
    ))
}

/// Sign claims that use a protocol-specific expiration field.
///
/// The generated token also carries the standard integer `exp` claim, which
/// is checked by [`verify`]. Claims must serialize to an object without an
/// existing `exp` field.
pub fn sign_with_expiration<T: Serialize>(
    claims: &T,
    expires_at_unix_seconds: i64,
    key_id: Option<&str>,
    private_key_pkcs8: &[u8],
) -> Result<String, QuantumJwtError> {
    let mut claims = serde_json::to_value(claims).map_err(|_| QuantumJwtError::InvalidClaims)?;
    let object = claims.as_object_mut().ok_or(QuantumJwtError::InvalidClaims)?;
    if object.contains_key("exp") {
        return Err(QuantumJwtError::InvalidClaims);
    }
    object.insert("exp".into(), expires_at_unix_seconds.into());
    sign(&claims, key_id, private_key_pkcs8)
}

/// Verify an ML-DSA-65 compact token and deserialize its claims.
///
/// The key ID must match exactly when `expected_key_id` is provided. Tokens
/// must have a numeric `exp` in the future. An optional numeric `nbf` is
/// enforced as well; callers must validate issuer and audience for their
/// protocol.
pub fn verify<T: DeserializeOwned>(
    token: &str,
    public_key: &[u8],
    expected_key_id: Option<&str>,
    now_unix_seconds: i64,
) -> Result<T, QuantumJwtError> {
    if token.len() > MAX_TOKEN_LEN {
        return Err(QuantumJwtError::InvalidToken);
    }
    let (header_segment, rest) = token.split_once('.').ok_or(QuantumJwtError::InvalidToken)?;
    let (payload_segment, signature_segment) =
        rest.split_once('.').ok_or(QuantumJwtError::InvalidToken)?;
    if signature_segment.contains('.') {
        return Err(QuantumJwtError::InvalidToken);
    }

    let header_bytes =
        encoding::try_base64_decode(header_segment).map_err(|_| QuantumJwtError::InvalidToken)?;
    let header: Header =
        serde_json::from_slice(&header_bytes).map_err(|_| QuantumJwtError::InvalidToken)?;
    if header.alg != ALGORITHM
        || header.typ != "JWT"
        || expected_key_id.is_some_and(|expected| header.kid.as_deref() != Some(expected))
    {
        return Err(QuantumJwtError::InvalidToken);
    }

    let payload =
        encoding::try_base64_decode(payload_segment).map_err(|_| QuantumJwtError::InvalidToken)?;
    let claims_value: serde_json::Value =
        serde_json::from_slice(&payload).map_err(|_| QuantumJwtError::InvalidClaims)?;
    let claims_object = claims_value.as_object().ok_or(QuantumJwtError::InvalidClaims)?;
    let exp = claims_object
        .get("exp")
        .and_then(serde_json::Value::as_i64)
        .ok_or(QuantumJwtError::InvalidTime)?;
    if exp <= now_unix_seconds
        || claims_object
            .get("nbf")
            .and_then(serde_json::Value::as_i64)
            .is_some_and(|nbf| nbf > now_unix_seconds)
    {
        return Err(QuantumJwtError::InvalidTime);
    }

    let signature =
        encoding::try_base64_decode(signature_segment).map_err(|_| QuantumJwtError::InvalidToken)?;
    let signing_input = format!("{header_segment}.{payload_segment}");
    if !keys::public_key_verify(public_key, &signature, signing_input.as_bytes()) {
        return Err(QuantumJwtError::InvalidToken);
    }
    serde_json::from_slice(&payload).map_err(|_| QuantumJwtError::InvalidClaims)
}

/// Read the pinned key ID from a strictly quantum token header.
pub fn key_id(token: &str) -> Result<Option<String>, QuantumJwtError> {
    if token.len() > MAX_TOKEN_LEN {
        return Err(QuantumJwtError::InvalidToken);
    }
    let header_segment = token
        .split_once('.')
        .map(|(header, _)| header)
        .ok_or(QuantumJwtError::InvalidToken)?;
    let header_bytes =
        encoding::try_base64_decode(header_segment).map_err(|_| QuantumJwtError::InvalidToken)?;
    let header: Header =
        serde_json::from_slice(&header_bytes).map_err(|_| QuantumJwtError::InvalidToken)?;
    if header.alg != ALGORITHM || header.typ != "JWT" {
        return Err(QuantumJwtError::InvalidToken);
    }
    Ok(header.kid)
}
