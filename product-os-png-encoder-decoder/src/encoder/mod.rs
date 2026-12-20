//! PNG encoding functionality.
//!
//! This module provides types and functions for creating PNG images.

pub(crate) mod chunk;
pub(crate) mod color;
pub(crate) mod writer;

// Re-export public types
pub use chunk::ProductOSPNGChunkType;
pub use color::ProductOSPNGColorType;
pub use writer::ProductOSPNG;
