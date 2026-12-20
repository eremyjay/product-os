//! # Product OS: PNG Encoder/Decoder
//!
//! PNG encoding, decoding, and CRC-32 utilities. Encoding and decoding require `std`.
//!
//! ## Features
//!
//! ### Encoding (Current)
//! - Grayscale images with 1-bit depth
//! - Basic PNG chunk management
//! - CRC-32 checksum calculation
//!
//! ### Planned
//! - Full color type support (RGB, RGBA, etc.)
//! - All bit depths
//!
//! ## Cargo Features
//!
//! | Feature | Default | Description |
//! |---------|---------|-------------|
//! | `std` | Yes | Enables encoding and decoding with `flate2` |
//! | `decoder` | No | Reserved flag; decoding currently requires `std` |
//!
//! ## Examples
//!
//! ### Creating a simple grayscale PNG
//!
//! ```
//! use product_os_png_encoder::{ProductOSPNG, ProductOSPNGColorType};
//!
//! // Create an 8x8 grayscale image
//! let mut png = ProductOSPNG::greyscale(8, 8);
//! png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 1);
//!
//! // Set image data (8 white pixels in one byte)
//! png.set_image_data(&[0xFF]);
//!
//! // Get the PNG bytes
//! let bytes = png.binary();
//! // Write bytes to a file or send over network...
//! ```
//!
//! ### Working with CRC checksums
//!
//! ```
//! use product_os_png_encoder::Crc32;
//!
//! let mut crc = Crc32::new();
//! crc.update(b"IHDR");
//! let checksum = crc.checksum();
//! ```

#![no_std]
#![deny(missing_docs)]
#![warn(clippy::all, clippy::pedantic)]
#![allow(clippy::module_name_repetitions)]
#![allow(clippy::must_use_candidate)] // Too many false positives for our use case

extern crate alloc;
extern crate no_std_compat as std;

/// CRC-32 checksum implementation for PNG files.
pub mod crc;
/// PNG decoding functionality.
#[cfg(feature = "std")]
pub mod decoder;
/// PNG encoding functionality.
#[cfg(feature = "std")]
pub mod encoder;

// Re-export public API at crate root for convenience
pub use crc::Crc32;
#[cfg(feature = "std")]
pub use decoder::{DecodeResult, PNGDecodeError, ProductOSPNGDecoder};
#[cfg(feature = "std")]
pub use encoder::{ProductOSPNG, ProductOSPNGChunkType, ProductOSPNGColorType};
