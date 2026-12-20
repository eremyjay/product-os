//! Composite binary key helpers for graph / co-occurrence workloads.

/// Encode a single `u32` as little-endian bytes.
#[inline]
pub fn encode_u32(key: u32) -> [u8; 4] {
    key.to_le_bytes()
}

/// Encode a pair of `u32` values as 8 little-endian bytes (`a` then `b`).
#[inline]
pub fn encode_u32_pair(a: u32, b: u32) -> [u8; 8] {
    let mut out = [0u8; 8];
    out[..4].copy_from_slice(&a.to_le_bytes());
    out[4..].copy_from_slice(&b.to_le_bytes());
    out
}

/// Inclusive range start for all keys with prefix `id` as the first u32 field.
#[inline]
pub fn prefix_start(id: u32) -> [u8; 8] {
    encode_u32_pair(id, 0)
}

/// Inclusive range end for all keys with prefix `id` as the first u32 field.
#[inline]
pub fn prefix_end(id: u32) -> [u8; 8] {
    encode_u32_pair(id, u32::MAX)
}

/// Decode a little-endian u32 pair from at least 8 bytes.
#[inline]
pub fn decode_u32_pair(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 8 {
        return None;
    }
    let a = u32::from_le_bytes(bytes[0..4].try_into().ok()?);
    let b = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    Some((a, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_pair() {
        let key = encode_u32_pair(42, 99);
        assert_eq!(decode_u32_pair(&key), Some((42, 99)));
    }

    #[test]
    fn prefix_bounds() {
        let start = prefix_start(1);
        let end = prefix_end(1);
        assert!(start < end);
        assert_eq!(decode_u32_pair(&start), Some((1, 0)));
        assert_eq!(decode_u32_pair(&end), Some((1, u32::MAX)));
    }
}
