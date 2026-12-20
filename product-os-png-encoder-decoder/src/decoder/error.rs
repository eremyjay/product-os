use alloc::string::String;
use alloc::vec::Vec;

/// Errors that can occur during PNG decoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PNGDecodeError {
    /// Invalid PNG signature
    InvalidSignature,
    /// Invalid chunk structure
    InvalidChunk(String),
    /// CRC mismatch in chunk
    CRCMismatch {
        /// Expected CRC value
        expected: u32,
        /// Actual calculated CRC value
        actual: u32,
    },
    /// Missing required chunk
    MissingChunk(String),
    /// Invalid IHDR data
    InvalidIHDR(String),
    /// Unsupported feature
    UnsupportedFeature(String),
    /// Decompression error
    DecompressionError(String),
    /// Unexpected end of data
    UnexpectedEOF,
    /// Invalid data format
    InvalidData(String),
}

impl core::fmt::Display for PNGDecodeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidSignature => write!(f, "Invalid PNG signature"),
            Self::InvalidChunk(msg) => write!(f, "Invalid chunk: {msg}"),
            Self::CRCMismatch { expected, actual } => {
                write!(f, "CRC mismatch: expected {expected:#x}, got {actual:#x}")
            }
            Self::MissingChunk(name) => write!(f, "Missing required chunk: {name}"),
            Self::InvalidIHDR(msg) => write!(f, "Invalid IHDR: {msg}"),
            Self::UnsupportedFeature(msg) => write!(f, "Unsupported feature: {msg}"),
            Self::DecompressionError(msg) => write!(f, "Decompression error: {msg}"),
            Self::UnexpectedEOF => write!(f, "Unexpected end of file"),
            Self::InvalidData(msg) => write!(f, "Invalid data: {msg}"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for PNGDecodeError {}

/// Result type for PNG decoding operations.
pub type DecodeResult<T> = Result<T, PNGDecodeError>;

/// Internal representation of a decoded PNG chunk.
#[derive(Debug, Clone)]
pub(crate) struct DecodedChunk {
    pub(crate) chunk_type: [u8; 4],
    pub(crate) data: Vec<u8>,
}

impl DecodedChunk {
    /// Get the chunk type as a string (for debugging).
    #[allow(dead_code)]
    pub(crate) fn type_string(&self) -> String {
        String::from_utf8_lossy(&self.chunk_type).into()
    }
}
