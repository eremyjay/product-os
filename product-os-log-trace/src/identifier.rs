//! Allocation-free parsing for correlation metadata.

use crate::Identifier;

impl Identifier {
    /// Parse an opaque request ID in 32-digit hexadecimal or UUID form.
    /// Invalid input is discarded without retaining the original header.
    pub fn from_request_header(value: &str) -> Option<Self> {
        let bytes = value.as_bytes();
        match bytes.len() {
            32 => {}
            36 if [8, 13, 18, 23].iter().all(|&index| bytes[index] == b'-') => {}
            _ => return None,
        }
        let mut digits = bytes.iter().copied().filter(|&byte| byte != b'-');
        let mut result = [0; 16];
        for byte in &mut result {
            let high = hex_digit(digits.next()?)?;
            let low = hex_digit(digits.next()?)?;
            *byte = high << 4 | low;
        }
        if digits.next().is_some() {
            return None;
        }
        Some(Self(result))
    }

    /// Parse the trace ID from a valid version-zero W3C traceparent header.
    /// Unsupported versions, malformed or zero IDs, and uppercase hex are
    /// ignored for correlation. This does not authenticate the sender.
    pub fn from_traceparent(value: &str) -> Option<Self> {
        let mut parts = value.split('-');
        if parts.next()? != "00" {
            return None;
        }
        let trace = parts.next()?;
        let parent = parts.next()?;
        let flags = parts.next()?;
        let lower_hex = |s: &str| {
            s.bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        };
        if parts.next().is_some()
            || trace.len() != 32
            || parent.len() != 16
            || flags.len() != 2
            || !lower_hex(trace)
            || !lower_hex(parent)
            || !lower_hex(flags)
            || trace.bytes().all(|byte| byte == b'0')
            || parent.bytes().all(|byte| byte == b'0')
        {
            return None;
        }
        Self::from_request_header(trace)
    }
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_ids_accept_only_exact_hex_or_uuid_shapes() {
        let expected = Some(Identifier([0xab; 16]));
        assert_eq!(
            Identifier::from_request_header("abababababababababababababababab"),
            expected
        );
        assert_eq!(
            Identifier::from_request_header("ABABABAB-ABAB-ABAB-ABAB-ABABABABABAB"),
            expected
        );
        for invalid in [
            "",
            "private request",
            "abababab-abab-abab-abab-abababababac-",
            "abababab-abab-abab-abab-abababababag",
            "abababab_abab-abab-abab-abababababab",
            "abababababababababababababababaé",
        ] {
            assert_eq!(Identifier::from_request_header(invalid), None);
        }
    }

    #[test]
    fn traceparent_requires_valid_nonzero_version_zero_ids() {
        assert_eq!(
            Identifier::from_traceparent("00-11111111111111111111111111111111-2222222222222222-01"),
            Some(Identifier([0x11; 16]))
        );
        for invalid in [
            "01-11111111111111111111111111111111-2222222222222222-01",
            "00-00000000000000000000000000000000-2222222222222222-01",
            "00-11111111111111111111111111111111-0000000000000000-01",
            "00-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA-2222222222222222-01",
            "00-11111111111111111111111111111111-2222222222222222-0g",
            "00-11111111111111111111111111111111-2222222222222222-01-extra",
        ] {
            assert_eq!(Identifier::from_traceparent(invalid), None);
        }
    }
}
