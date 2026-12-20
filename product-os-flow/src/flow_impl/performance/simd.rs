//! SIMD-accelerated operations for performance-critical paths
//!
//! Uses `memchr` for byte-level search operations, which automatically
//! dispatches to SIMD instructions on supported platforms (SSE2, AVX2,
//! NEON). Falls back to scalar implementations otherwise.

use std::prelude::v1::*;

/// Find the position of a byte in a slice.
///
/// Delegates to `memchr::memchr` when the `memchr` crate is available,
/// which uses SIMD intrinsics on x86_64 and aarch64.
#[inline]
pub fn find_byte(haystack: &[u8], needle: u8) -> Option<usize> {
    memchr::memchr(needle, haystack)
}

/// Count occurrences of a byte in a slice.
#[inline]
pub fn count_byte(haystack: &[u8], needle: u8) -> usize {
    memchr::memchr_iter(needle, haystack).count()
}

/// Check if a byte slice contains only ASCII characters.
#[inline]
pub fn is_ascii(bytes: &[u8]) -> bool {
    bytes.iter().all(|&b| b.is_ascii())
}

/// Find all `/` separator positions in a path.
pub fn find_path_separators(path: &[u8]) -> Vec<usize> {
    let mut positions = Vec::new();
    let mut pos = 0;

    while pos < path.len() {
        if let Some(offset) = find_byte(&path[pos..], b'/') {
            positions.push(pos + offset);
            pos += offset + 1;
        } else {
            break;
        }
    }

    positions
}

/// Fast case-insensitive ASCII comparison.
#[inline]
pub fn ascii_eq_ignore_case(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b.iter())
        .all(|(&a, &b)| a.to_ascii_lowercase() == b.to_ascii_lowercase())
}

/// URL-decode bytes into `output`.
///
/// Handles `%XX` hex escapes and `+` as space.
pub fn url_decode_inplace(input: &[u8], output: &mut Vec<u8>) -> Result<(), &'static str> {
    output.clear();
    output.reserve(input.len());

    let mut i = 0;
    while i < input.len() {
        match input[i] {
            b'%' if i + 2 < input.len() => {
                let hex = &input[i + 1..i + 3];
                if let Ok(hex_str) = std::str::from_utf8(hex) {
                    if let Ok(byte) = u8::from_str_radix(hex_str, 16) {
                        output.push(byte);
                        i += 3;
                        continue;
                    }
                }
                return Err("Invalid URL encoding");
            }
            b'+' => {
                output.push(b' ');
                i += 1;
            }
            b => {
                output.push(b);
                i += 1;
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_byte() {
        let data = b"hello/world";
        assert_eq!(find_byte(data, b'/'), Some(5));
        assert_eq!(find_byte(data, b'x'), None);
    }

    #[test]
    fn test_count_byte() {
        assert_eq!(count_byte(b"/a/b/c", b'/'), 3);
        assert_eq!(count_byte(b"no slashes", b'/'), 0);
    }

    #[test]
    fn test_find_path_separators() {
        let path = b"/api/users/123";
        let positions = find_path_separators(path);
        assert_eq!(positions, vec![0, 4, 10]);
    }

    #[test]
    fn test_ascii_eq_ignore_case() {
        assert!(ascii_eq_ignore_case(b"Hello", b"hello"));
        assert!(ascii_eq_ignore_case(b"API", b"api"));
        assert!(!ascii_eq_ignore_case(b"hello", b"world"));
    }

    #[test]
    fn test_url_decode() {
        let mut output = Vec::new();

        url_decode_inplace(b"hello%20world", &mut output).unwrap();
        assert_eq!(&output, b"hello world");

        output.clear();
        url_decode_inplace(b"test+value", &mut output).unwrap();
        assert_eq!(&output, b"test value");
    }
}
