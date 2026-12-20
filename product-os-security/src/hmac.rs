//! HMAC-SHA-256 verification backed by AWS-LC.
//!
//! This module is feature-gated so applications can opt into the exact MAC
//! primitive they need without exposing a general-purpose signing interface.

/// Verifies an HMAC-SHA-256 tag for `message` using `key`.
///
/// The tag must be the full 32-byte SHA-256 output. AWS-LC performs the tag
/// comparison in constant time. This function returns `false` for malformed
/// tag lengths or mismatched tags and does not expose cryptographic errors.
pub fn verify_hmac_sha256(key: &[u8], message: &[u8], tag: &[u8]) -> bool {
    if tag.len() != 32 {
        return false;
    }

    let key = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, key);
    aws_lc_rs::hmac::verify(&key, message, tag).is_ok()
}

#[cfg(test)]
mod tests {
    use super::verify_hmac_sha256;

    #[test]
    fn verifies_rfc_4231_sha256_vector() {
        let key = [0x0b; 20];
        let expected = [
            0xb0, 0x34, 0x4c, 0x61, 0xd8, 0xdb, 0x38, 0x53, 0x5c, 0xa8, 0xaf, 0xce, 0xaf, 0x0b,
            0xf1, 0x2b, 0x88, 0x1d, 0xc2, 0x00, 0xc9, 0x83, 0x3d, 0xa7, 0x26, 0xe9, 0x37, 0x6c,
            0x2e, 0x32, 0xcf, 0xf7,
        ];

        assert!(verify_hmac_sha256(&key, b"Hi There", &expected));
    }

    #[test]
    fn rejects_wrong_or_truncated_tags() {
        let key = [0x0b; 20];
        let mut wrong = [0u8; 32];
        wrong[0] = 1;

        assert!(!verify_hmac_sha256(&key, b"Hi There", &wrong));
        assert!(!verify_hmac_sha256(&key, b"Hi There", &wrong[..31]));
    }
}
