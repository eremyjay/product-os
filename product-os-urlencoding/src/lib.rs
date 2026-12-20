//! # Product OS URL Encoding
//!
//! URL encoding and decoding for `std` and `no_std` targets.
//!
//! This crate provides percent-encoding (URL encoding) following [RFC 3986](https://tools.ietf.org/html/rfc3986).
//! Percent-encoding is used to encode characters in URLs that are not allowed or have special meaning.
//!
//! ## Features
//!
//! - **`no_std` support**: Requires `alloc`
//! - **Compatibility**: Uses `no-std-compat`
//! - **Buffers**: Pre-allocates output buffers
//! - **RFC 3986**: Leaves unreserved characters unchanged
//!
//! ## Cargo Features
//!
//! | Feature | Default | Description |
//! |---------|---------|-------------|
//! | `std` | Yes | Standard library support via `no-std-compat/std` |
//!
//! ## Usage
//!
//! ```
//! use product_os_urlencoding::{encode, decode};
//!
//! // Encoding
//! let encoded = encode("hello world!");
//! assert_eq!(encoded, "hello%20world%21");
//!
//! // Decoding
//! let decoded = decode("hello%20world%21").unwrap();
//! assert_eq!(decoded, "hello world!");
//!
//! // UTF-8 support
//! let encoded = encode("🦀 Rust");
//! let decoded = decode(&encoded).unwrap();
//! assert_eq!(decoded, "🦀 Rust");
//! ```
//!
//! ## Unreserved Characters
//!
//! According to RFC 3986, the following characters are unreserved and will not be encoded:
//! - Alphabetic: `A-Z`, `a-z`
//! - Numeric: `0-9`
//! - Special: `-`, `.`, `_`, `~`
//!
//! All other characters will be percent-encoded.
//!
//! ## Security Considerations
//!
//! ### Memory Safety
//!
//! This crate uses `unsafe` code in limited, well-documented scenarios:
//! - `String::from_utf8_unchecked` in encoding functions: Safe because the output
//!   consists only of ASCII alphanumeric characters, percent signs, and hex digits
//!   (all valid UTF-8).
//!
//! ### Integer Overflow
//!
//! All arithmetic operations are carefully bounded:
//! - Hex digit conversion: Operations on bytes 0-15 only, cannot overflow
//! - Bit shifts: `>> 4` and `& 15` always produce values 0-15
//! - Capacity calculations: May over-allocate but never under-allocate
//!
//! ### Malformed Input Handling
//!
//! The decoder is resilient to malformed input:
//! - Invalid percent sequences (e.g., `%GG`, `%2`) are passed through as-is
//! - Incomplete sequences (e.g., `%2`, `%`) are passed through as-is
//! - Only sequences that decode to invalid UTF-8 produce errors
//!
//! This permissive approach prevents data loss but means you should validate
//! input at the application level if strict RFC compliance is required.
//!
//! ### `DoS` Considerations
//!
//! - Memory allocation is bounded by input size (worst case: 3x input length for encoding)
//! - No recursive algorithms or unbounded loops
//! - No regex or complex parsing that could be exploited
//!
//! ### RFC 3986 Compliance
//!
//! This implementation follows RFC 3986 for percent-encoding. The unreserved character
//! set matches the specification exactly. Note that some applications may require
//! additional encoding (e.g., encoding `/` in path segments), which should be handled
//! at the application level.

#![no_std]
extern crate alloc;
extern crate no_std_compat as std;

use std::prelude::v1::*;

use std::fmt::{self, Display};
use std::string::FromUtf8Error;
use std::string::String;

/// Encodes a string using percent-encoding (URL encoding) according to RFC 3986.
///
/// Takes a UTF-8 string and returns a new string where all characters
/// except unreserved characters are percent-encoded. Unreserved characters include:
/// - Letters: `A-Z`, `a-z`
/// - Digits: `0-9`
/// - Special: `-`, `.`, `_`, `~`
///
/// # Arguments
///
/// * `data` - The string slice to encode
///
/// # Returns
///
/// A `String` containing the percent-encoded representation of the input.
///
/// # Examples
///
/// ```
/// use product_os_urlencoding::encode;
///
/// // Basic encoding
/// assert_eq!(encode("hello world"), "hello%20world");
///
/// // Special characters
/// assert_eq!(encode("user@example.com"), "user%40example.com");
///
/// // Unreserved characters are not encoded
/// assert_eq!(encode("test-file_name.txt~1"), "test-file_name.txt~1");
///
/// // UTF-8 support
/// assert_eq!(encode("🦀"), "%F0%9F%A6%80");
/// ```
///
/// # Performance
///
/// Pre-allocates memory based on worst-case encoding (3 bytes per input byte),
/// making it efficient for large inputs.
#[must_use]
pub fn encode(data: &str) -> String {
    let escaped = encode_into(data);
    // SAFETY: encode_into only produces valid UTF-8 sequences (either ASCII chars or valid percent-encoded sequences)
    // All output bytes are either unreserved ASCII characters or '%', hex digits (0-9, A-F)
    unsafe { String::from_utf8_unchecked(escaped) }
}

/// Encodes raw binary data using percent-encoding.
///
/// Unlike [`encode`], this function works with arbitrary byte slices and doesn't
/// require the input to be valid UTF-8. This is useful for encoding binary data
/// that needs to be transmitted in URL-safe format.
///
/// # Arguments
///
/// * `data` - The byte slice to encode
///
/// # Returns
///
/// A `String` containing the percent-encoded representation of the input bytes.
///
/// # Examples
///
/// ```
/// use product_os_urlencoding::encode_binary;
///
/// // Encode binary data
/// let binary = b"\x00\x01\x02\xFF";
/// let encoded = encode_binary(binary);
/// assert_eq!(encoded, "%00%01%02%FF");
///
/// // Can handle arbitrary byte sequences
/// let data = b"hello\x00world";
/// let encoded = encode_binary(data);
/// assert!(encoded.contains("%00"));
/// ```
#[must_use]
pub fn encode_binary(data: &[u8]) -> String {
    let escaped = encode_bytes_into(data);
    // SAFETY: encode_bytes_into only produces valid UTF-8 sequences (ASCII chars and percent-encoded sequences)
    unsafe { String::from_utf8_unchecked(escaped) }
}

/// Internal function that performs the actual encoding.
///
/// Converts the input string into a vector of bytes where special characters
/// are percent-encoded. Pre-allocates capacity for efficiency.
#[inline]
fn encode_into(data: &str) -> Vec<u8> {
    encode_bytes_into(data.as_bytes())
}

/// Internal function that encodes arbitrary bytes.
///
/// This is the core encoding logic used by both `encode` and `encode_binary`.
#[inline]
fn encode_bytes_into(data: &[u8]) -> Vec<u8> {
    // Pre-allocate with capacity estimate: worst case is 3 bytes per input byte
    // In practice, most URLs have many unreserved chars, so this is an upper bound
    let mut escaped = Vec::with_capacity(data.len() * 3);

    for byte in data {
        match *byte {
            b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'-' | b'.' | b'_' | b'~' => {
                escaped.push(*byte);
            }
            other => {
                escaped.push(b'%');
                escaped.push(to_hex_digit(other >> 4));
                escaped.push(to_hex_digit(other & 15));
            }
        }
    }

    escaped
}

/// Converts a hexadecimal digit character to its numeric value.
///
/// # Arguments
///
/// * `digit` - A byte representing a hex digit (`0-9`, `A-F`, `a-f`)
///
/// # Returns
///
/// `Some(u8)` with the numeric value (0-15) if valid, `None` otherwise.
#[inline]
fn from_hex_digit(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

/// Converts a numeric value (0-15) to its uppercase hexadecimal character.
///
/// # Arguments
///
/// * `digit` - A value from 0 to 15
///
/// # Returns
///
/// The ASCII byte for the hex digit (`0-9` or `A-F`).
///
/// # Safety & Correctness
///
/// Only called with values from 0-15 (the result of `byte >> 4` or `byte & 15`).
/// - For input 0-9: returns ASCII '0'-'9' (0x30-0x39)
/// - For input 10-15: returns ASCII 'A'-'F' (0x41-0x46)
///
/// The pattern `10..=255` in the second match arm is technically broader than needed
/// (only 10-15 will ever be passed), but this is safe and has no runtime cost.
/// The arithmetic `b'A' - 10 + digit` is guaranteed not to overflow for digit <= 15.
#[inline]
fn to_hex_digit(digit: u8) -> u8 {
    match digit {
        0..=9 => b'0' + digit,
        // Note: Only values 10-15 are passed in practice (from >> 4 or & 15 operations)
        // but we match 10..=255 for completeness. The arithmetic is safe.
        10..=255 => b'A' - 10 + digit,
    }
}

/// Decodes a percent-encoded string back to its original form.
///
/// Takes a percent-encoded string and converts it back to the original
/// UTF-8 string. Sequences like `%20` are converted back to their original characters.
///
/// # Arguments
///
/// * `string` - The percent-encoded string slice to decode
///
/// # Returns
///
/// * `Ok(String)` - Successfully decoded string
/// * `Err(FromUrlEncodingError)` - If the result contains invalid UTF-8 sequences
///
/// # Error Handling
///
/// Malformed percent-encoded sequences (e.g., `%GG`, `%2`, `%`) are passed through
/// as-is rather than causing an error. Only invalid UTF-8 in the final decoded result
/// will produce an error.
///
/// # Examples
///
/// ```
/// use product_os_urlencoding::decode;
///
/// // Basic decoding
/// assert_eq!(decode("hello%20world").unwrap(), "hello world");
///
/// // Special characters
/// assert_eq!(decode("user%40example.com").unwrap(), "user@example.com");
///
/// // Case-insensitive hex digits
/// assert_eq!(decode("%2b").unwrap(), "+");
/// assert_eq!(decode("%2B").unwrap(), "+");
///
/// // Malformed sequences are passed through
/// assert_eq!(decode("%GG").unwrap(), "%GG");
/// assert_eq!(decode("test%").unwrap(), "test%");
///
/// // Invalid UTF-8 results in error
/// assert!(decode("%FF%FF").is_err());
/// ```
///
/// # Errors
///
/// Returns `FromUrlEncodingError::Utf8CharacterError` if the decoded bytes do not form valid UTF-8.
pub fn decode(string: &str) -> Result<String, FromUrlEncodingError> {
    let bytes = decode_to_bytes(string);
    String::from_utf8(bytes).map_err(|error| FromUrlEncodingError::Utf8CharacterError { error })
}

/// Decodes a percent-encoded string to raw bytes without UTF-8 validation.
///
/// Similar to [`decode`] but returns raw bytes instead of a string.
/// It does not validate that the result is valid UTF-8, making it suitable for
/// decoding binary data that was percent-encoded.
///
/// # Arguments
///
/// * `string` - The percent-encoded string slice to decode
///
/// # Returns
///
/// A `Vec<u8>` containing the decoded bytes. Malformed percent sequences are
/// passed through as-is.
///
/// # Examples
///
/// ```
/// use product_os_urlencoding::decode_to_bytes;
///
/// // Decode to bytes
/// let bytes = decode_to_bytes("hello%20world");
/// assert_eq!(bytes, b"hello world");
///
/// // Can decode arbitrary byte sequences
/// let bytes = decode_to_bytes("%00%01%02%FF");
/// assert_eq!(bytes, vec![0x00, 0x01, 0x02, 0xFF]);
///
/// // Malformed sequences are passed through
/// let bytes = decode_to_bytes("%GG");
/// assert_eq!(bytes, b"%GG");
/// ```
#[must_use]
#[allow(clippy::single_match_else)] // Nested matches are more readable than if-let chains here
pub fn decode_to_bytes(string: &str) -> Vec<u8> {
    // Pre-allocate with capacity: output is at most the same length as input
    let mut out: Vec<u8> = Vec::with_capacity(string.len());
    let mut bytes = string.as_bytes().iter().copied();
    while let Some(b) = bytes.next() {
        match b {
            b'%' => match bytes.next() {
                Some(first) => match from_hex_digit(first) {
                    Some(first_val) => match bytes.next() {
                        Some(second) => match from_hex_digit(second) {
                            Some(second_val) => {
                                out.push((first_val << 4) | second_val);
                            }
                            None => {
                                out.push(b'%');
                                out.push(first);
                                out.push(second);
                            }
                        },
                        None => {
                            out.push(b'%');
                            out.push(first);
                        }
                    },
                    None => {
                        out.push(b'%');
                        out.push(first);
                    }
                },
                None => out.push(b'%'),
            },
            other => out.push(other),
        }
    }
    out
}

/// Error type for URL decoding operations.
///
/// This enum represents the different kinds of errors that can occur during
/// URL decoding.
#[derive(Debug)]
#[non_exhaustive]
pub enum FromUrlEncodingError {
    /// An invalid URI character was encountered.
    ///
    /// **Note**: This variant is currently unused but kept for backward compatibility.
    /// It may be used in future versions for stricter validation.
    #[deprecated(since = "0.0.1", note = "This error variant is not currently used")]
    UriCharacterError {
        /// The invalid character
        character: char,
        /// The position in the string where it was found
        index: usize,
    },

    /// The decoded bytes do not form valid UTF-8.
    ///
    /// This error occurs when the percent-decoded result contains byte sequences
    /// that are not valid UTF-8. This typically happens with corrupted or
    /// improperly encoded data.
    ///
    /// # Example
    ///
    /// ```
    /// use product_os_urlencoding::decode;
    ///
    /// // %FF%FF is not valid UTF-8
    /// let result = decode("%FF%FF");
    /// assert!(result.is_err());
    /// ```
    Utf8CharacterError {
        /// The underlying UTF-8 conversion error
        error: FromUtf8Error,
    },
}

impl Display for FromUrlEncodingError {
    fn fmt(&self, f: &mut fmt::Formatter) -> Result<(), fmt::Error> {
        match *self {
            #[allow(deprecated)]
            FromUrlEncodingError::UriCharacterError { character, index } => {
                write!(f, "invalid URI character '{character}' at position {index}")
            }
            FromUrlEncodingError::Utf8CharacterError { ref error } => {
                write!(f, "invalid UTF-8 in decoded result: {error}")
            }
        }
    }
}

// Implement Error trait when std feature is enabled
#[cfg(feature = "std")]
mod error_impl {
    use super::FromUrlEncodingError;
    // Import the actual std library (not no-std-compat) for Error trait
    extern crate std as real_std;

    impl real_std::error::Error for FromUrlEncodingError {
        fn source(&self) -> Option<&(dyn real_std::error::Error + 'static)> {
            match self {
                #[allow(deprecated)]
                FromUrlEncodingError::UriCharacterError { .. } => None,
                FromUrlEncodingError::Utf8CharacterError { error } => Some(error),
            }
        }
    }
}
