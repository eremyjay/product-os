//! Integration tests for product-os-urlencoding
//!
//! These tests verify the public API contracts and ensure compatibility
//! for external dependents.

use product_os_urlencoding::{
    decode, decode_to_bytes, encode, encode_binary, FromUrlEncodingError,
};

#[cfg(test)]
mod encoding_tests {
    use super::*;

    #[test]
    fn test_encode_ascii_alphanumeric() {
        assert_eq!(encode("hello"), "hello");
        assert_eq!(encode("world123"), "world123");
        assert_eq!(encode("ABC"), "ABC");
    }

    #[test]
    fn test_encode_unreserved_chars() {
        // RFC 3986 unreserved characters: A-Z a-z 0-9 - . _ ~
        assert_eq!(encode("test-file"), "test-file");
        assert_eq!(encode("file.txt"), "file.txt");
        assert_eq!(encode("user_name"), "user_name");
        assert_eq!(encode("version~1"), "version~1");
        assert_eq!(encode("a-b.c_d~e"), "a-b.c_d~e");
    }

    #[test]
    fn test_encode_spaces() {
        assert_eq!(encode("hello world"), "hello%20world");
        assert_eq!(encode(" "), "%20");
        assert_eq!(encode("  "), "%20%20");
    }

    #[test]
    fn test_encode_special_chars() {
        assert_eq!(encode("hello!"), "hello%21");
        assert_eq!(encode("test@example"), "test%40example");
        assert_eq!(encode("a+b"), "a%2Bb");
        assert_eq!(encode("a=b"), "a%3Db");
        assert_eq!(encode("a&b"), "a%26b");
        assert_eq!(encode("a?b"), "a%3Fb");
        assert_eq!(encode("a/b"), "a%2Fb");
        assert_eq!(encode("a#b"), "a%23b");
    }

    #[test]
    fn test_encode_utf8() {
        assert_eq!(encode("hello™"), "hello%E2%84%A2");
        assert_eq!(
            encode("こんにちは"),
            "%E3%81%93%E3%82%93%E3%81%AB%E3%81%A1%E3%81%AF"
        );
        assert_eq!(encode("🦀"), "%F0%9F%A6%80");
        assert_eq!(encode("Ñoño"), "%C3%91o%C3%B1o");
    }

    #[test]
    fn test_encode_empty_string() {
        assert_eq!(encode(""), "");
    }

    #[test]
    fn test_encode_single_char() {
        assert_eq!(encode("a"), "a");
        assert_eq!(encode("!"), "%21");
        assert_eq!(encode(" "), "%20");
    }

    #[test]
    fn test_encode_all_special() {
        assert_eq!(encode("!@#$%^&*()"), "%21%40%23%24%25%5E%26%2A%28%29");
    }

    #[test]
    fn test_encode_boundary_values() {
        // Test boundary byte values
        assert_eq!(encode("\x00"), "%00");
        assert_eq!(encode("\x01"), "%01");
        assert_eq!(encode("\x7F"), "%7F");
        // Note: \x80 and \xFF are not valid UTF-8 strings, so we use actual UTF-8 chars
        assert_eq!(encode("€"), "%E2%82%AC"); // Euro sign (UTF-8: 0xE2 0x82 0xAC)
    }
}

#[cfg(test)]
mod decoding_tests {
    use super::*;

    #[test]
    fn test_decode_ascii_alphanumeric() {
        assert_eq!(decode("hello").unwrap(), "hello");
        assert_eq!(decode("world123").unwrap(), "world123");
        assert_eq!(decode("ABC").unwrap(), "ABC");
    }

    #[test]
    fn test_decode_unreserved_chars() {
        assert_eq!(decode("test-file").unwrap(), "test-file");
        assert_eq!(decode("file.txt").unwrap(), "file.txt");
        assert_eq!(decode("user_name").unwrap(), "user_name");
        assert_eq!(decode("version~1").unwrap(), "version~1");
    }

    #[test]
    fn test_decode_spaces() {
        assert_eq!(decode("hello%20world").unwrap(), "hello world");
        assert_eq!(decode("%20").unwrap(), " ");
        assert_eq!(decode("%20%20").unwrap(), "  ");
    }

    #[test]
    fn test_decode_special_chars() {
        assert_eq!(decode("hello%21").unwrap(), "hello!");
        assert_eq!(decode("test%40example").unwrap(), "test@example");
        assert_eq!(decode("a%2Bb").unwrap(), "a+b");
        assert_eq!(decode("a%3Db").unwrap(), "a=b");
        assert_eq!(decode("a%26b").unwrap(), "a&b");
        assert_eq!(decode("a%3Fb").unwrap(), "a?b");
        assert_eq!(decode("a%2Fb").unwrap(), "a/b");
        assert_eq!(decode("a%23b").unwrap(), "a#b");
    }

    #[test]
    fn test_decode_lowercase_hex() {
        assert_eq!(decode("hello%20world").unwrap(), "hello world");
        assert_eq!(decode("test%2b").unwrap(), "test+");
        assert_eq!(decode("test%2B").unwrap(), "test+");
    }

    #[test]
    fn test_decode_utf8() {
        assert_eq!(decode("hello%E2%84%A2").unwrap(), "hello™");
        assert_eq!(
            decode("%E3%81%93%E3%82%93%E3%81%AB%E3%81%A1%E3%81%AF").unwrap(),
            "こんにちは"
        );
        assert_eq!(decode("%F0%9F%A6%80").unwrap(), "🦀");
        assert_eq!(decode("%C3%91o%C3%B1o").unwrap(), "Ñoño");
    }

    #[test]
    fn test_decode_empty_string() {
        assert_eq!(decode("").unwrap(), "");
    }

    #[test]
    fn test_decode_malformed_percent_only() {
        // Malformed sequences are passed through as-is
        assert_eq!(decode("%").unwrap(), "%");
        assert_eq!(decode("test%").unwrap(), "test%");
    }

    #[test]
    fn test_decode_malformed_incomplete_sequence() {
        // Incomplete sequences are passed through
        assert_eq!(decode("%2").unwrap(), "%2");
        assert_eq!(decode("test%2").unwrap(), "test%2");
        assert_eq!(decode("%G0").unwrap(), "%G0");
        assert_eq!(decode("%0G").unwrap(), "%0G");
    }

    #[test]
    fn test_decode_invalid_hex_chars() {
        // Invalid hex characters result in passthrough
        assert_eq!(decode("%GG").unwrap(), "%GG");
        assert_eq!(decode("%ZZ").unwrap(), "%ZZ");
        assert_eq!(decode("test%XY").unwrap(), "test%XY");
    }

    #[test]
    fn test_decode_invalid_utf8() {
        // Invalid UTF-8 sequences should return error
        let result = decode("%FF%FF");
        assert!(result.is_err());
        match result {
            Err(FromUrlEncodingError::Utf8CharacterError { .. }) => {}
            _ => panic!("Expected Utf8CharacterError"),
        }
    }

    #[test]
    fn test_decode_mixed_content() {
        assert_eq!(decode("hello%20world%21").unwrap(), "hello world!");
        assert_eq!(
            decode("test%2Fpath%2Ffile.txt").unwrap(),
            "test/path/file.txt"
        );
    }
}

#[cfg(test)]
mod roundtrip_tests {
    use super::*;

    #[test]
    fn test_roundtrip_ascii() {
        let original = "hello world!";
        let encoded = encode(original);
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded, original);
    }

    #[test]
    fn test_roundtrip_utf8() {
        let original = "hello™ 世界 🦀";
        let encoded = encode(original);
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded, original);
    }

    #[test]
    fn test_roundtrip_special_chars() {
        let original = "!@#$%^&*()_+-=[]{}|;':\",./<>?";
        let encoded = encode(original);
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded, original);
    }

    #[test]
    fn test_roundtrip_empty() {
        let original = "";
        let encoded = encode(original);
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded, original);
    }

    #[test]
    fn test_roundtrip_unreserved() {
        let original = "test-file_name.txt~version1";
        let encoded = encode(original);
        assert_eq!(encoded, original); // Should not be encoded
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded, original);
    }

    #[test]
    fn test_roundtrip_mixed() {
        let original = "user@example.com/path/to/file?query=value&key=测试";
        let encoded = encode(original);
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded, original);
    }
}

#[cfg(test)]
mod edge_case_tests {
    use super::*;

    #[test]
    fn test_encode_all_bytes() {
        // Test that all byte values can be encoded
        let test_str = (0u8..=127).map(|b| b as char).collect::<String>();
        let encoded = encode(&test_str);
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded, test_str);
    }

    #[test]
    fn test_decode_uppercase_hex() {
        assert_eq!(decode("%2B").unwrap(), "+");
        assert_eq!(decode("%2F").unwrap(), "/");
        assert_eq!(decode("%3A").unwrap(), ":");
    }

    #[test]
    fn test_decode_lowercase_hex() {
        assert_eq!(decode("%2b").unwrap(), "+");
        assert_eq!(decode("%2f").unwrap(), "/");
        assert_eq!(decode("%3a").unwrap(), ":");
    }

    #[test]
    fn test_decode_mixed_case_hex() {
        assert_eq!(decode("%2B%2f%3A").unwrap(), "+/:");
    }

    #[test]
    fn test_encode_only_unreserved() {
        let input = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._~";
        let encoded = encode(input);
        assert_eq!(encoded, input); // Should remain unchanged
    }

    #[test]
    fn test_decode_consecutive_percent() {
        assert_eq!(decode("%%").unwrap(), "%%");
        assert_eq!(decode("%%%").unwrap(), "%%%");
    }

    #[test]
    fn test_encode_null_byte() {
        let input = "test\0data";
        let encoded = encode(input);
        assert!(encoded.contains("%00"));
    }
}

#[cfg(test)]
mod api_contract_tests {
    use super::*;

    #[test]
    fn test_encode_signature() {
        // Verify the function signature is as expected
        fn check_encode(_f: fn(&str) -> String) {}
        check_encode(encode);
    }

    #[test]
    fn test_decode_signature() {
        // Verify the function signature is as expected
        fn check_decode(_f: fn(&str) -> Result<String, FromUrlEncodingError>) {}
        check_decode(decode);
    }

    #[test]
    fn test_error_is_debug() {
        let result = decode("%FF%FF");
        if let Err(e) = result {
            let debug_str = format!("{:?}", e);
            assert!(!debug_str.is_empty());
        }
    }

    #[test]
    fn test_error_is_display() {
        let result = decode("%FF%FF");
        if let Err(e) = result {
            let display_str = format!("{}", e);
            assert!(!display_str.is_empty());
        }
    }

    #[test]
    #[cfg(feature = "std")]
    fn test_error_is_std_error() {
        use std::error::Error;
        let result = decode("%FF%FF");
        if let Err(e) = result {
            // Verify it implements Error trait
            let _: &dyn Error = &e;
            // Verify source() works
            assert!(e.source().is_some());
        }
    }
}

#[cfg(test)]
mod binary_api_tests {
    use super::*;

    #[test]
    fn test_encode_binary_basic() {
        let data = b"hello world";
        assert_eq!(encode_binary(data), "hello%20world");
    }

    #[test]
    fn test_encode_binary_null_bytes() {
        let data = b"\x00\x01\x02";
        assert_eq!(encode_binary(data), "%00%01%02");
    }

    #[test]
    fn test_encode_binary_full_range() {
        let data = b"\x00\xFF";
        assert_eq!(encode_binary(data), "%00%FF");
    }

    #[test]
    fn test_encode_binary_mixed() {
        let data = b"hello\x00world";
        assert_eq!(encode_binary(data), "hello%00world");
    }

    #[test]
    fn test_decode_to_bytes_basic() {
        let bytes = decode_to_bytes("hello%20world");
        assert_eq!(bytes, b"hello world");
    }

    #[test]
    fn test_decode_to_bytes_binary() {
        let bytes = decode_to_bytes("%00%01%02%FF");
        assert_eq!(bytes, vec![0x00, 0x01, 0x02, 0xFF]);
    }

    #[test]
    fn test_decode_to_bytes_malformed() {
        let bytes = decode_to_bytes("%GG");
        assert_eq!(bytes, b"%GG");
    }

    #[test]
    fn test_roundtrip_binary() {
        let original = b"\x00\x01\x7F\x80\xFF";
        let encoded = encode_binary(original);
        let decoded = decode_to_bytes(&encoded);
        assert_eq!(decoded, original);
    }

    #[test]
    fn test_decode_to_bytes_allows_invalid_utf8() {
        // This should not panic - decode_to_bytes doesn't validate UTF-8
        let bytes = decode_to_bytes("%FF%FF");
        assert_eq!(bytes, vec![0xFF, 0xFF]);
    }
}
