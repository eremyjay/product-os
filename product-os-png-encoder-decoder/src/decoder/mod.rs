//! PNG decoding functionality.
//!
//! This module provides types and functions for reading and decoding PNG images.

pub(crate) mod error;
pub(crate) mod parser;
pub(crate) mod reader;

// Re-export public types
pub use error::{DecodeResult, PNGDecodeError};
pub use reader::ProductOSPNGDecoder;
