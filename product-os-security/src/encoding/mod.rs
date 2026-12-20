//! Encoding utilities module
//!
//! This module provides encoding and decoding functions for various formats:
//! - Hex encoding/decoding
//! - Base64 URL-safe encoding/decoding
//! - URI component encoding/decoding
//!
//! # Examples
//!
//! ```rust,ignore
//! use product_os_security::encoding::{hex_encode_bytes, try_hex_decode};
//!
//! let data = vec![0x48, 0x65, 0x6c, 0x6c, 0x6f];
//! let encoded = hex_encode_bytes(&data);
//! assert_eq!(encoded, "48656c6c6f");
//! ```

use core::fmt;
use std::prelude::v1::*;

// ---------------------------------------------------------------------------
// Hex encoding / decoding (replaces the `hex` crate)
// ---------------------------------------------------------------------------

#[cfg(any(feature = "auth_verify", feature = "ml_kem_key_store"))]
const HEX_CHARS: &[u8; 16] = b"0123456789abcdef";

/// Decodes a single hex character to its 4-bit value.
///
/// Returns `None` for characters that are not valid hexadecimal.
#[cfg(feature = "auth_verify")]
#[inline]
fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// Error returned when hex decoding fails.
///
/// # Variants
///
/// * `OddLength` - The input string has an odd number of characters.
/// * `InvalidChar` - A character in the input is not valid hexadecimal.
#[cfg(feature = "auth_verify")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HexDecodeError {
    /// The input has an odd number of characters.
    OddLength,
    /// An invalid character was found at the given byte index.
    InvalidChar {
        /// The invalid character.
        c: char,
        /// The byte index where the invalid character was found.
        index: usize,
    },
}

#[cfg(feature = "auth_verify")]
impl fmt::Display for HexDecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HexDecodeError::OddLength => write!(f, "hex string has odd length"),
            HexDecodeError::InvalidChar { c, index } => {
                write!(f, "invalid hex character '{}' at index {}", c, index)
            }
        }
    }
}

/// Encodes bytes as a lowercase hexadecimal string.
///
/// This is a crate-internal helper also used by the `ml_kem_key_store`
/// feature to generate session identifiers.
#[cfg(any(feature = "auth_verify", feature = "ml_kem_key_store"))]
pub(crate) fn hex_encode_impl(data: &[u8]) -> String {
    let mut s = String::with_capacity(data.len() * 2);
    for &b in data {
        s.push(HEX_CHARS[(b >> 4) as usize] as char);
        s.push(HEX_CHARS[(b & 0x0f) as usize] as char);
    }
    s
}

/// Encodes bytes as a hexadecimal string
///
/// # Deprecated
///
/// Takes an owned `Vec<u8>` unnecessarily.
/// Use [`hex_encode_bytes`] instead, which accepts `&[u8]`.
///
/// # Arguments
///
/// * `data` - The bytes to encode
///
/// # Returns
///
/// Returns a lowercase hexadecimal string representation
#[cfg(feature = "auth_verify")]
#[deprecated(
    since = "0.0.65",
    note = "Use hex_encode_bytes(&[u8]) instead, which accepts a borrowed slice."
)]
pub fn hex_encode(data: Vec<u8>) -> String {
    hex_encode_impl(&data)
}

/// Encodes bytes as a hexadecimal string
///
/// # Arguments
///
/// * `data` - The bytes to encode
///
/// # Returns
///
/// Returns a lowercase hexadecimal string representation
///
/// # Examples
///
/// ```rust,ignore
/// let bytes = &[0xDE, 0xAD, 0xBE, 0xEF];
/// let hex = hex_encode_bytes(bytes);
/// assert_eq!(hex, "deadbeef");
/// ```
#[cfg(feature = "auth_verify")]
pub fn hex_encode_bytes(data: &[u8]) -> String {
    hex_encode_impl(data)
}

/// Decodes a hexadecimal string to bytes
///
/// # Deprecated
///
/// Panics on invalid input. Use [`try_hex_decode`] instead,
/// which returns a `Result`.
///
/// # Panics
///
/// Panics if the input string is not valid hexadecimal
#[cfg(feature = "auth_verify")]
#[deprecated(
    since = "0.0.65",
    note = "Use try_hex_decode(&str) instead, which returns Result and does not panic."
)]
#[allow(clippy::unwrap_used)]
pub fn hex_decode(value: String) -> Vec<u8> {
    try_hex_decode(&value).unwrap()
}

/// Decodes a hexadecimal string to bytes, returning an error for invalid input
///
/// # Arguments
///
/// * `value` - The hexadecimal string to decode
///
/// # Returns
///
/// Returns `Ok(Vec<u8>)` with the decoded bytes, or an error if the input
/// is not valid hexadecimal.
///
/// # Examples
///
/// ```rust,ignore
/// let bytes = try_hex_decode("deadbeef").unwrap();
/// assert_eq!(bytes, vec![0xDE, 0xAD, 0xBE, 0xEF]);
///
/// assert!(try_hex_decode("not-hex").is_err());
/// ```
#[cfg(feature = "auth_verify")]
pub fn try_hex_decode(value: &str) -> Result<Vec<u8>, HexDecodeError> {
    let bytes = value.as_bytes();
    if bytes.len() % 2 != 0 {
        return Err(HexDecodeError::OddLength);
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0;
    while i < bytes.len() {
        let hi = hex_val(bytes[i]).ok_or(HexDecodeError::InvalidChar {
            c: bytes[i] as char,
            index: i,
        })?;
        let lo = hex_val(bytes[i + 1]).ok_or(HexDecodeError::InvalidChar {
            c: bytes[i + 1] as char,
            index: i + 1,
        })?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Base64 URL-safe no-pad encoding / decoding (replaces the `base64` crate)
// ---------------------------------------------------------------------------

#[cfg(any(feature = "jwt_encrypt_decrypt", feature = "base64url"))]
const B64_URL_ENCODE: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Builds the decode table at compile time.
///
/// Returns 255 for invalid characters.
#[cfg(any(feature = "jwt_encrypt_decrypt", feature = "base64url"))]
const fn build_b64_url_decode_table() -> [u8; 256] {
    let mut table = [255u8; 256];
    let encode = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut i = 0;
    while i < 64 {
        table[encode[i] as usize] = i as u8;
        i += 1;
    }
    table
}

#[cfg(any(feature = "jwt_encrypt_decrypt", feature = "base64url"))]
const B64_URL_DECODE: [u8; 256] = build_b64_url_decode_table();

/// Error returned when base64 decoding fails.
#[cfg(any(feature = "jwt_encrypt_decrypt", feature = "base64url"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Base64DecodeError {
    /// An invalid character was found in the input.
    InvalidChar(u8),
    /// The input length is not valid for base64 (remainder 1 after mod 4).
    InvalidLength,
}

#[cfg(any(feature = "jwt_encrypt_decrypt", feature = "base64url"))]
impl fmt::Display for Base64DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Base64DecodeError::InvalidChar(c) => {
                write!(f, "invalid base64 character: 0x{:02x}", c)
            }
            Base64DecodeError::InvalidLength => write!(f, "invalid base64 input length"),
        }
    }
}

/// Encodes bytes as a URL-safe base64 string without padding
///
/// Uses base64 URL_SAFE_NO_PAD encoding (RFC 4648 Section 5) which is
/// suitable for use in URLs and doesn't require padding characters.
///
/// # Arguments
///
/// * `data` - The bytes to encode
///
/// # Returns
///
/// Returns a URL-safe base64 encoded string
///
/// # Examples
///
/// ```rust,ignore
/// let data = b"Hello, World!";
/// let encoded = base64_encode(data);
/// // Can be safely used in URLs
/// ```
#[cfg(any(feature = "jwt_encrypt_decrypt", feature = "base64url"))]
pub fn base64_encode(data: &[u8]) -> String {
    let mut result = String::with_capacity((data.len() + 2) / 3 * 4);
    let chunks = data.chunks_exact(3);
    let remainder = chunks.remainder();

    for chunk in chunks {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8) | u32::from(chunk[2]);
        result.push(B64_URL_ENCODE[((n >> 18) & 0x3F) as usize] as char);
        result.push(B64_URL_ENCODE[((n >> 12) & 0x3F) as usize] as char);
        result.push(B64_URL_ENCODE[((n >> 6) & 0x3F) as usize] as char);
        result.push(B64_URL_ENCODE[(n & 0x3F) as usize] as char);
    }

    match remainder.len() {
        1 => {
            let n = u32::from(remainder[0]) << 16;
            result.push(B64_URL_ENCODE[((n >> 18) & 0x3F) as usize] as char);
            result.push(B64_URL_ENCODE[((n >> 12) & 0x3F) as usize] as char);
        }
        2 => {
            let n = (u32::from(remainder[0]) << 16) | (u32::from(remainder[1]) << 8);
            result.push(B64_URL_ENCODE[((n >> 18) & 0x3F) as usize] as char);
            result.push(B64_URL_ENCODE[((n >> 12) & 0x3F) as usize] as char);
            result.push(B64_URL_ENCODE[((n >> 6) & 0x3F) as usize] as char);
        }
        _ => {}
    }

    result
}

/// Decodes a URL-safe base64 string to bytes, returning an error for invalid input.
///
/// # Arguments
///
/// * `value` - The base64 string to decode
///
/// # Returns
///
/// Returns `Ok(Vec<u8>)` with the decoded bytes, or an error if the input
/// is not valid URL-safe base64.
///
/// # Errors
///
/// Returns `Base64DecodeError::InvalidChar` if a character is not a valid
/// URL-safe base64 character, or `Base64DecodeError::InvalidLength` if the
/// input length is invalid (remainder 1 when divided by 4).
///
/// # Examples
///
/// ```rust,ignore
/// let bytes = try_base64_decode("SGVsbG8").unwrap();
/// assert_eq!(bytes, b"Hello");
/// ```
#[cfg(any(feature = "jwt_encrypt_decrypt", feature = "base64url"))]
pub fn try_base64_decode(value: &str) -> Result<Vec<u8>, Base64DecodeError> {
    let input = value.as_bytes();
    let len = input.len();

    if len % 4 == 1 {
        return Err(Base64DecodeError::InvalidLength);
    }

    let mut out = Vec::with_capacity(len / 4 * 3 + 2);
    let chunks = input.chunks_exact(4);
    let remainder = chunks.remainder();

    for chunk in chunks {
        let a = B64_URL_DECODE[chunk[0] as usize];
        let b = B64_URL_DECODE[chunk[1] as usize];
        let c = B64_URL_DECODE[chunk[2] as usize];
        let d = B64_URL_DECODE[chunk[3] as usize];

        if a == 255 {
            return Err(Base64DecodeError::InvalidChar(chunk[0]));
        }
        if b == 255 {
            return Err(Base64DecodeError::InvalidChar(chunk[1]));
        }
        if c == 255 {
            return Err(Base64DecodeError::InvalidChar(chunk[2]));
        }
        if d == 255 {
            return Err(Base64DecodeError::InvalidChar(chunk[3]));
        }

        let n = (u32::from(a) << 18) | (u32::from(b) << 12) | (u32::from(c) << 6) | u32::from(d);
        out.push((n >> 16) as u8);
        out.push((n >> 8) as u8);
        out.push(n as u8);
    }

    match remainder.len() {
        2 => {
            let a = B64_URL_DECODE[remainder[0] as usize];
            let b = B64_URL_DECODE[remainder[1] as usize];
            if a == 255 {
                return Err(Base64DecodeError::InvalidChar(remainder[0]));
            }
            if b == 255 {
                return Err(Base64DecodeError::InvalidChar(remainder[1]));
            }
            let n = (u32::from(a) << 18) | (u32::from(b) << 12);
            out.push((n >> 16) as u8);
        }
        3 => {
            let a = B64_URL_DECODE[remainder[0] as usize];
            let b = B64_URL_DECODE[remainder[1] as usize];
            let c = B64_URL_DECODE[remainder[2] as usize];
            if a == 255 {
                return Err(Base64DecodeError::InvalidChar(remainder[0]));
            }
            if b == 255 {
                return Err(Base64DecodeError::InvalidChar(remainder[1]));
            }
            if c == 255 {
                return Err(Base64DecodeError::InvalidChar(remainder[2]));
            }
            let n = (u32::from(a) << 18) | (u32::from(b) << 12) | (u32::from(c) << 6);
            out.push((n >> 16) as u8);
            out.push((n >> 8) as u8);
        }
        _ => {}
    }

    Ok(out)
}

/// Decodes a URL-safe base64 string to bytes
///
/// # Arguments
///
/// * `value` - The base64 string to decode
///
/// # Returns
///
/// Returns the decoded bytes, or an empty vector if decoding fails
#[cfg(any(feature = "jwt_encrypt_decrypt", feature = "base64url"))]
pub fn base64_decode(value: &str) -> Vec<u8> {
    try_base64_decode(value).unwrap_or_else(|_| vec![])
}

// ---------------------------------------------------------------------------
// URI component encoding / decoding (delegates to product-os-urlencoding)
// ---------------------------------------------------------------------------

/// Percent-encodes a string for safe use in URI components.
///
/// # Arguments
///
/// * `value` - The string to encode
///
/// # Returns
///
/// Returns the URI-encoded string
///
/// # Examples
///
/// ```rust,ignore
/// let unsafe_string = "hello world!";
/// let safe = encode_uri_component(unsafe_string);
/// assert_eq!(safe, "hello%20world%21");
/// ```
#[cfg(feature = "string_safe")]
pub fn encode_uri_component(value: &str) -> String {
    product_os_urlencoding::encode(value).to_string()
}

/// Decodes a URI-encoded string
///
/// # Deprecated
///
/// Panics on invalid input. Use [`try_decode_uri_component`]
/// instead, which returns a `Result`.
///
/// # Panics
///
/// Panics if the input is not valid URI encoding
#[cfg(feature = "string_safe")]
#[deprecated(
    since = "0.0.65",
    note = "Use try_decode_uri_component(&str) instead, which returns Result and does not panic."
)]
#[allow(clippy::unwrap_used)]
pub fn decode_uri_component(value: &str) -> String {
    product_os_urlencoding::decode(value).unwrap().to_string()
}

/// Decodes a URI-encoded string, returning an error for invalid input
///
/// # Arguments
///
/// * `value` - The URI-encoded string to decode
///
/// # Returns
///
/// Returns `Ok(String)` with the decoded string, or an error if the input
/// contains invalid URI encoding (e.g., invalid UTF-8 after decoding).
///
/// # Errors
///
/// Returns `FromUrlEncodingError` if the decoded bytes are not valid UTF-8.
///
/// # Examples
///
/// ```rust,ignore
/// let decoded = try_decode_uri_component("hello%20world").unwrap();
/// assert_eq!(decoded, "hello world");
/// ```
#[cfg(feature = "string_safe")]
pub fn try_decode_uri_component(
    value: &str,
) -> Result<String, product_os_urlencoding::FromUrlEncodingError> {
    product_os_urlencoding::decode(value)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(feature = "auth_verify")]
    fn test_hex_encode_bytes() {
        assert_eq!(hex_encode_bytes(&[]), "");
        assert_eq!(hex_encode_bytes(&[0x00]), "00");
        assert_eq!(hex_encode_bytes(&[0xff]), "ff");
        assert_eq!(hex_encode_bytes(&[0xDE, 0xAD, 0xBE, 0xEF]), "deadbeef");
        assert_eq!(
            hex_encode_bytes(&[0x48, 0x65, 0x6c, 0x6c, 0x6f]),
            "48656c6c6f"
        );
    }

    #[test]
    #[cfg(feature = "auth_verify")]
    fn test_try_hex_decode() {
        assert_eq!(try_hex_decode("").unwrap(), Vec::<u8>::new());
        assert_eq!(try_hex_decode("00").unwrap(), vec![0x00]);
        assert_eq!(try_hex_decode("ff").unwrap(), vec![0xff]);
        assert_eq!(try_hex_decode("FF").unwrap(), vec![0xff]);
        assert_eq!(
            try_hex_decode("deadbeef").unwrap(),
            vec![0xDE, 0xAD, 0xBE, 0xEF]
        );
        assert_eq!(
            try_hex_decode("DEADBEEF").unwrap(),
            vec![0xDE, 0xAD, 0xBE, 0xEF]
        );
    }

    #[test]
    #[cfg(feature = "auth_verify")]
    fn test_try_hex_decode_errors() {
        assert_eq!(try_hex_decode("0"), Err(HexDecodeError::OddLength));
        assert_eq!(try_hex_decode("abc"), Err(HexDecodeError::OddLength));
        assert_eq!(
            try_hex_decode("zz"),
            Err(HexDecodeError::InvalidChar { c: 'z', index: 0 })
        );
        assert_eq!(
            try_hex_decode("0g"),
            Err(HexDecodeError::InvalidChar { c: 'g', index: 1 })
        );
    }

    #[test]
    #[cfg(feature = "auth_verify")]
    fn test_hex_roundtrip() {
        let original = vec![0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF];
        let encoded = hex_encode_bytes(&original);
        let decoded = try_hex_decode(&encoded).unwrap();
        assert_eq!(original, decoded);
    }

    #[test]
    #[cfg(feature = "jwt_encrypt_decrypt")]
    fn test_base64_encode() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg");
        assert_eq!(base64_encode(b"fo"), "Zm8");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    #[cfg(feature = "jwt_encrypt_decrypt")]
    fn test_try_base64_decode() {
        assert_eq!(try_base64_decode("").unwrap(), Vec::<u8>::new());
        assert_eq!(try_base64_decode("Zg").unwrap(), b"f");
        assert_eq!(try_base64_decode("Zm8").unwrap(), b"fo");
        assert_eq!(try_base64_decode("Zm9v").unwrap(), b"foo");
        assert_eq!(try_base64_decode("Zm9vYg").unwrap(), b"foob");
        assert_eq!(try_base64_decode("Zm9vYmE").unwrap(), b"fooba");
        assert_eq!(try_base64_decode("Zm9vYmFy").unwrap(), b"foobar");
    }

    #[test]
    #[cfg(feature = "jwt_encrypt_decrypt")]
    fn test_base64_url_safe_chars() {
        let data: Vec<u8> = (0..=255).collect();
        let encoded = base64_encode(&data);
        for c in encoded.chars() {
            assert!(
                c.is_ascii_alphanumeric() || c == '-' || c == '_',
                "unexpected character in URL-safe base64: {:?}",
                c
            );
        }
        let decoded = try_base64_decode(&encoded).unwrap();
        assert_eq!(data, decoded);
    }
    #[test]
    #[cfg(feature = "jwt_encrypt_decrypt")]
    fn test_base64_roundtrip() {
        let cases: &[&[u8]] = &[
            b"",
            b"a",
            b"ab",
            b"abc",
            b"Hello, World!",
            &[0u8; 100],
            &(0..=255).collect::<Vec<u8>>(),
        ];
        for &data in cases {
            let encoded = base64_encode(data);
            let decoded = try_base64_decode(&encoded).unwrap();
            assert_eq!(data, decoded.as_slice());
        }
    }
    #[test]
    #[cfg(feature = "jwt_encrypt_decrypt")]
    fn test_base64_decode_errors() {
        assert!(try_base64_decode("A").is_err());
        assert!(try_base64_decode("====").is_err());
        assert!(try_base64_decode("A===").is_err());
    }
    #[test]
    #[cfg(feature = "jwt_encrypt_decrypt")]
    fn test_base64_decode_backward_compat() {
        assert_eq!(base64_decode("Zm9v"), b"foo");
        assert_eq!(base64_decode("!!!invalid!!!"), Vec::<u8>::new());
    }
}
