use alloc::string::ToString;
use alloc::vec::Vec;

use super::error::{DecodeResult, DecodedChunk, PNGDecodeError};
use crate::crc::Crc32;

/// PNG file parser for reading and validating PNG structure.
pub(crate) struct PNGParser<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> PNGParser<'a> {
    /// Create a new parser for the given PNG data.
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }

    /// Verify the PNG signature.
    pub(crate) fn verify_signature(&mut self) -> DecodeResult<()> {
        const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

        if self.data.len() < 8 {
            return Err(PNGDecodeError::UnexpectedEOF);
        }

        if self.data[0..8] != PNG_SIGNATURE {
            return Err(PNGDecodeError::InvalidSignature);
        }

        self.position = 8;
        Ok(())
    }

    /// Read the next chunk from the PNG data.
    pub(crate) fn read_chunk(&mut self) -> DecodeResult<Option<DecodedChunk>> {
        // Check if we have enough data for chunk length
        if self.position + 4 > self.data.len() {
            return Ok(None);
        }

        // Read chunk length (4 bytes, big-endian)
        let length = u32::from_be_bytes([
            self.data[self.position],
            self.data[self.position + 1],
            self.data[self.position + 2],
            self.data[self.position + 3],
        ]) as usize;
        self.position += 4;

        // Check if we have enough data for chunk type
        if self.position + 4 > self.data.len() {
            return Err(PNGDecodeError::UnexpectedEOF);
        }

        // Read chunk type (4 bytes)
        let chunk_type = [
            self.data[self.position],
            self.data[self.position + 1],
            self.data[self.position + 2],
            self.data[self.position + 3],
        ];
        self.position += 4;

        // Check if we have enough data for chunk data and CRC
        if self.position + length + 4 > self.data.len() {
            return Err(PNGDecodeError::UnexpectedEOF);
        }

        // Read chunk data
        let data = self.data[self.position..self.position + length].to_vec();
        self.position += length;

        // Read CRC (4 bytes, big-endian)
        let stored_crc = u32::from_be_bytes([
            self.data[self.position],
            self.data[self.position + 1],
            self.data[self.position + 2],
            self.data[self.position + 3],
        ]);
        self.position += 4;

        // Verify CRC
        let mut crc = Crc32::new();
        crc.update(&chunk_type);
        crc.update(&data);
        let calculated_crc = crc.checksum();

        if calculated_crc != stored_crc {
            return Err(PNGDecodeError::CRCMismatch {
                expected: stored_crc,
                actual: calculated_crc,
            });
        }

        Ok(Some(DecodedChunk { chunk_type, data }))
    }

    /// Read all chunks from the PNG file.
    pub(crate) fn read_all_chunks(&mut self) -> DecodeResult<Vec<DecodedChunk>> {
        let mut chunks = Vec::new();

        while let Some(chunk) = self.read_chunk()? {
            let is_iend = chunk.chunk_type == *b"IEND";
            chunks.push(chunk);
            if is_iend {
                break;
            }
        }

        Ok(chunks)
    }
}

/// Parse IHDR chunk data.
pub(crate) fn parse_ihdr(data: &[u8]) -> DecodeResult<(u32, u32, u8, u8, u8, u8, u8)> {
    if data.len() < 13 {
        return Err(PNGDecodeError::InvalidIHDR("IHDR too short".to_string()));
    }

    let width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
    let height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
    let bit_depth = data[8];
    let color_type = data[9];
    let compression = data[10];
    let filter = data[11];
    let interlace = data[12];

    // Validate compression method
    if compression != 0 {
        return Err(PNGDecodeError::InvalidIHDR(
            "Unsupported compression method".to_string(),
        ));
    }

    // Validate filter method
    if filter != 0 {
        return Err(PNGDecodeError::InvalidIHDR(
            "Unsupported filter method".to_string(),
        ));
    }

    // Validate interlace method
    if interlace > 1 {
        return Err(PNGDecodeError::InvalidIHDR(
            "Invalid interlace method".to_string(),
        ));
    }

    Ok((
        width,
        height,
        bit_depth,
        color_type,
        compression,
        filter,
        interlace,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn test_verify_signature_valid() {
        let data = vec![137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 0];
        let mut parser = PNGParser::new(&data);
        assert!(parser.verify_signature().is_ok());
        assert_eq!(parser.position, 8);
    }

    #[test]
    fn test_verify_signature_invalid() {
        let data = vec![0, 1, 2, 3, 4, 5, 6, 7];
        let mut parser = PNGParser::new(&data);
        assert!(matches!(
            parser.verify_signature(),
            Err(PNGDecodeError::InvalidSignature)
        ));
    }

    #[test]
    fn test_parse_ihdr() {
        let data = vec![
            0, 0, 0, 100, // width = 100
            0, 0, 0, 50, // height = 50
            8,  // bit depth = 8
            0,  // color type = 0 (grayscale)
            0,  // compression = 0
            0,  // filter = 0
            0,  // interlace = 0
        ];

        let result = parse_ihdr(&data).unwrap();
        assert_eq!(result, (100, 50, 8, 0, 0, 0, 0));
    }
}
