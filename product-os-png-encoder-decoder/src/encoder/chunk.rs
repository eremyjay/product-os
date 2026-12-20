use alloc::vec::Vec;

use crate::crc::Crc32;

// PNG chunk type names must match the PNG specification exactly,
// which uses mixed-case naming that doesn't follow Rust conventions
#[allow(non_camel_case_types)]
/// PNG chunk types as defined in the PNG specification.
///
/// The ordering and capitalization of these chunk types follows
/// the PNG specification exactly and must not be changed.
pub enum ProductOSPNGChunkType {
    /// Image header - must be first chunk
    IHDR,
    /// Gamma correction
    gAMA,
    /// Primary chromaticities
    cHRM,
    /// Standard RGB color space
    sRGB,
    /// ICC color profile
    iCCP,
    /// Significant bits
    sBIT,
    /// Palette
    PLTE,
    /// Transparency
    tRNS,
    /// Background color
    bKGD,
    /// Histogram
    hIST,
    /// Physical pixel dimensions
    pHYs,
    /// Suggested palette
    sPLT,
    /// Image data
    IDAT,
    /// International textual data
    iTXt,
    /// Textual data
    tEXt,
    /// Compressed textual data
    zTXt,
    /// Image last-modification time
    tIME,
    /// Image end - must be last chunk
    IEND,
}

impl ProductOSPNGChunkType {
    /// Convert chunk type to its 4-byte representation.
    ///
    /// # Examples
    ///
    /// ```
    /// use product_os_png_encoder::ProductOSPNGChunkType;
    ///
    /// let chunk_type = ProductOSPNGChunkType::IHDR;
    /// assert_eq!(chunk_type.to_vec(), [0x49, 0x48, 0x44, 0x52]); // "IHDR"
    /// ```
    #[must_use]
    pub fn to_vec(&self) -> [u8; 4] {
        match self {
            Self::IHDR => [0x49, 0x48, 0x44, 0x52],
            Self::gAMA => [0x67, 0x41, 0x4D, 0x41],
            Self::cHRM => [0x63, 0x48, 0x52, 0x4D],
            Self::sRGB => [0x73, 0x52, 0x47, 0x42],
            Self::iCCP => [0x69, 0x43, 0x43, 0x50],
            Self::sBIT => [0x73, 0x42, 0x49, 0x54],
            Self::PLTE => [0x50, 0x4C, 0x54, 0x45],
            Self::tRNS => [0x74, 0x52, 0x4E, 0x53],
            Self::bKGD => [0x62, 0x4B, 0x47, 0x44],
            Self::hIST => [0x68, 0x49, 0x53, 0x54],
            Self::pHYs => [0x70, 0x48, 0x59, 0x73],
            Self::sPLT => [0x73, 0x50, 0x4C, 0x54],
            Self::IDAT => [0x49, 0x44, 0x41, 0x54],
            Self::iTXt => [0x69, 0x54, 0x58, 0x74],
            Self::tEXt => [0x74, 0x45, 0x58, 0x74],
            Self::zTXt => [0x7A, 0x54, 0x58, 0x74],
            Self::tIME => [0x74, 0x49, 0x4D, 0x45],
            Self::IEND => [0x49, 0x45, 0x4E, 0x44],
        }
    }
}

/// Internal representation of a PNG chunk.
///
/// A PNG chunk consists of:
/// - Length (4 bytes): number of bytes in the data field
/// - Chunk type (4 bytes): identifies the chunk type
/// - Data (length bytes): the actual chunk data
/// - CRC (4 bytes): CRC-32 checksum of chunk type and data
pub(crate) struct ProductOSPNGChunk {
    pub(crate) length: u32,
    pub(crate) chunk_type: [u8; 4],
    pub(crate) data: Vec<u8>,
    pub(crate) crc: u32,
}

impl ProductOSPNGChunk {
    /// Create a new PNG chunk with the given type and data.
    ///
    /// The CRC is automatically calculated from the chunk type and data.
    #[allow(clippy::needless_pass_by_value)] // We take ownership of data
    pub(crate) fn new(c_type: ProductOSPNGChunkType, data: Vec<u8>) -> Self {
        let chunk_type = c_type.to_vec();
        let length = data.len();

        // Calculate CRC over chunk type and data
        let mut crc_bytes: Vec<u8> = Vec::with_capacity(chunk_type.len() + data.len());
        crc_bytes.extend_from_slice(&chunk_type);
        crc_bytes.extend_from_slice(&data);

        let mut crc_generator = Crc32::new();
        crc_generator.update(&crc_bytes);
        let crc = crc_generator.checksum();

        Self {
            length: u32::try_from(length).expect("Chunk data too large"),
            chunk_type,
            data,
            crc,
        }
    }

    /// Get the length field as a byte array.
    pub(crate) fn length_as_bytes(&self) -> [u8; 4] {
        self.length.to_be_bytes()
    }

    /// Get the CRC field as a byte array.
    pub(crate) fn crc_as_bytes(&self) -> [u8; 4] {
        self.crc.to_be_bytes()
    }

    /// Serialize the chunk to bytes.
    ///
    /// Returns a vector containing: length + type + data + crc
    pub(crate) fn as_chunk(&self) -> Vec<u8> {
        let mut bytes: Vec<u8> = Vec::with_capacity(12 + self.data.len());
        bytes.extend_from_slice(&self.length_as_bytes());
        bytes.extend_from_slice(&self.chunk_type);
        bytes.extend_from_slice(&self.data);
        bytes.extend_from_slice(&self.crc_as_bytes());
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn test_chunk_types() {
        assert_eq!(ProductOSPNGChunkType::IHDR.to_vec(), *b"IHDR");
        assert_eq!(ProductOSPNGChunkType::IDAT.to_vec(), *b"IDAT");
        assert_eq!(ProductOSPNGChunkType::IEND.to_vec(), *b"IEND");
    }

    #[test]
    fn test_chunk_creation() {
        let data = vec![1, 2, 3, 4];
        let chunk = ProductOSPNGChunk::new(ProductOSPNGChunkType::IDAT, data.clone());

        assert_eq!(chunk.length, 4);
        assert_eq!(chunk.chunk_type, *b"IDAT");
        assert_eq!(chunk.data, data);
    }

    #[test]
    fn test_chunk_serialization() {
        let chunk = ProductOSPNGChunk::new(ProductOSPNGChunkType::IEND, vec![]);
        let bytes = chunk.as_chunk();

        // Should be 12 bytes total (4 length + 4 type + 0 data + 4 crc)
        assert_eq!(bytes.len(), 12);

        // Length should be 0
        assert_eq!(&bytes[0..4], &[0, 0, 0, 0]);

        // Type should be "IEND"
        assert_eq!(&bytes[4..8], b"IEND");
    }
}
