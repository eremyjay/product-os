use alloc::vec;
use alloc::vec::Vec;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::io::prelude::*;

use super::chunk::{ProductOSPNGChunk, ProductOSPNGChunkType};
use super::color::ProductOSPNGColorType;

/// PNG encoder for creating PNG images.
///
/// Currently supports:
/// - Grayscale images with 1-bit depth
///
/// # Examples
///
/// ```
/// use product_os_png_encoder::{ProductOSPNG, ProductOSPNGColorType};
///
/// let mut png = ProductOSPNG::greyscale(8, 8);
/// png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 1);
/// png.set_image_data(&[0xFF]); // 8 white pixels
/// let bytes = png.binary();
/// ```
pub struct ProductOSPNG {
    signature: Vec<u8>,

    width: u32,
    height: u32,
    bit_depth: u8,
    color_type: u8,
    compression_method: u8,
    filter_method: u8,
    interlace_method: u8,

    data_chunks: Vec<ProductOSPNGChunk>,

    end: ProductOSPNGChunk,
}

impl ProductOSPNG {
    /// Create a new grayscale PNG image with the given dimensions.
    ///
    /// The image is initialized with 1-bit depth grayscale by default.
    ///
    /// # Examples
    ///
    /// ```
    /// use product_os_png_encoder::ProductOSPNG;
    ///
    /// let png = ProductOSPNG::greyscale(100, 50);
    /// assert_eq!(png.width(), 100);
    /// assert_eq!(png.height(), 50);
    /// ```
    #[must_use]
    pub fn greyscale(width: u32, height: u32) -> Self {
        Self {
            signature: Self::png_signature(),

            width,
            height,
            bit_depth: 1,
            color_type: 0,
            compression_method: 0,
            filter_method: 0,
            interlace_method: 0,

            data_chunks: vec![],

            end: Self::png_end(),
        }
    }

    /// Get the width of the image in pixels.
    ///
    /// # Examples
    ///
    /// ```
    /// use product_os_png_encoder::ProductOSPNG;
    ///
    /// let png = ProductOSPNG::greyscale(256, 128);
    /// assert_eq!(png.width(), 256);
    /// ```
    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Get the height of the image in pixels.
    ///
    /// # Examples
    ///
    /// ```
    /// use product_os_png_encoder::ProductOSPNG;
    ///
    /// let png = ProductOSPNG::greyscale(256, 128);
    /// assert_eq!(png.height(), 128);
    /// ```
    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Set the color type and bit depth for the image.
    ///
    /// Valid combinations:
    /// - Grayscale: 1, 2, 4, 8, 16 bits
    /// - RGB: 8, 16 bits
    /// - Palette: 8 bits (automatically set)
    /// - Grayscale + Alpha: 8, 16 bits
    /// - RGB + Alpha: 8, 16 bits
    ///
    /// If an invalid bit depth is provided, the default for that color type is used.
    ///
    /// # Examples
    ///
    /// ```
    /// use product_os_png_encoder::{ProductOSPNG, ProductOSPNGColorType};
    ///
    /// let mut png = ProductOSPNG::greyscale(8, 8);
    /// png.set_color_and_bit_depth(ProductOSPNGColorType::RGB, 8);
    /// ```
    #[allow(clippy::needless_pass_by_value)] // Enum is Copy but pattern matching is cleaner
    pub fn set_color_and_bit_depth(&mut self, color: ProductOSPNGColorType, depth: u8) {
        /*
        PNG Color Types (from specification):
        0       1,2,4,8,16  Each pixel is a grayscale sample.
        2       8,16        Each pixel is an R,G,B triple.
        3       1,2,4,8     Each pixel is a palette index;
                            a PLTE chunk must appear.
        4       8,16        Each pixel is a grayscale sample,
                            followed by an alpha sample.
        6       8,16        Each pixel is an R,G,B triple,
                            followed by an alpha sample.
        */
        match color {
            ProductOSPNGColorType::Grayscale => {
                self.bit_depth = if matches!(depth, 1 | 2 | 4 | 8 | 16) {
                    depth
                } else {
                    1
                };
                self.color_type = 0;
            }
            ProductOSPNGColorType::RGB => {
                self.color_type = 2;
                self.bit_depth = if matches!(depth, 8 | 16) { depth } else { 8 };
            }
            ProductOSPNGColorType::GrayscaleAlpha => {
                self.color_type = 4;
                self.bit_depth = if matches!(depth, 8 | 16) { depth } else { 8 };
            }
            ProductOSPNGColorType::RGBAlpha => {
                self.color_type = 6;
                self.bit_depth = if matches!(depth, 8 | 16) { depth } else { 8 };
            }
            ProductOSPNGColorType::Palette => {
                self.bit_depth = 8;
                self.color_type = 3;
            }
        }
    }

    /*
    PNG Specification notes:
    - At present, only compression method 0 (deflate/inflate compression with a sliding
      window of at most 32768 bytes) is defined. All standard PNG images must be compressed
      with this scheme.
    - At present, only filter method 0 (adaptive filtering with five basic filter types) is
      defined. Decoders must check this byte and report an error if it holds an unrecognized code.
    - Two values are currently defined for interlace: 0 (no interlace) or 1 (Adam7 interlace).
    */

    /// PNG signature bytes that identify a file as PNG format.
    fn png_signature() -> Vec<u8> {
        vec![137, 80, 78, 71, 13, 10, 26, 10]
    }

    /// Set the image data for the PNG.
    ///
    /// The data should be raw pixel values in the format specified by the color type
    /// and bit depth. For 1-bit grayscale, each byte contains 8 pixels.
    ///
    /// # Current Limitations
    ///
    /// Currently only 1-bit grayscale is fully implemented. Other formats are accepted
    /// but will not produce valid image data.
    ///
    /// # Panics
    ///
    /// May panic if compression or encoding operations fail (this should be rare in practice).
    ///
    /// # Examples
    ///
    /// ```
    /// use product_os_png_encoder::{ProductOSPNG, ProductOSPNGColorType};
    ///
    /// let mut png = ProductOSPNG::greyscale(8, 1);
    /// png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 1);
    /// png.set_image_data(&[0xFF]); // 8 white pixels
    /// ```
    pub fn set_image_data(&mut self, d: &[u8]) {
        self.data_chunks = vec![];

        // Currently only grayscale 1-bit is implemented
        // Other color types and bit depths are silently ignored
        // TODO: Implement support for other color types and bit depths
        if self.color_type == 0 && self.bit_depth == 1 {
            // For 1-bit grayscale, each scanline needs (width + 7) / 8 bytes
            // Plus 1 byte for the filter type at the start of each scanline
            let bytes_per_row = ((self.width + 7) / 8) as usize;
            let total_rows = self.height as usize;

            // Process image data row by row
            for row in 0..total_rows {
                let row_start = row * bytes_per_row;
                let row_end = core::cmp::min(row_start + bytes_per_row, d.len());

                if row_start >= d.len() {
                    break;
                }

                let mut uncompressed_data = vec![];
                // Filter type 0 (None) - no filtering applied
                uncompressed_data.push(0);

                // Add the actual row data
                uncompressed_data.extend_from_slice(&d[row_start..row_end]);

                // Compress the row data
                let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
                encoder
                    .write_all(&uncompressed_data)
                    .expect("Failed to write to encoder");
                let compressed_data = encoder.finish().expect("Failed to compress data");

                /*
                Deflate-compressed datastreams within PNG are stored in the "zlib" format, which has the structure:

                Compression method/flags code: 1 byte
                Additional flags/check bits:   1 byte
                Compressed data blocks:        n bytes
                Check value:                   4 bytes
                */

                let chunk = ProductOSPNGChunk::new(ProductOSPNGChunkType::IDAT, compressed_data);
                self.data_chunks.push(chunk);
            }
        }
        // Other bit depths for grayscale and other color types not yet implemented
        // Silently ignored for now to maintain API compatibility
    }

    /// Create the IEND chunk.
    fn png_end() -> ProductOSPNGChunk {
        ProductOSPNGChunk::new(ProductOSPNGChunkType::IEND, vec![])
    }

    /// Create the IHDR chunk with image metadata.
    fn png_ihdr(&self) -> ProductOSPNGChunk {
        /*
        IHDR chunk data format:
        Width:              4 bytes
        Height:             4 bytes
        Bit depth:          1 byte
        Color type:         1 byte
        Compression method: 1 byte
        Filter method:      1 byte
        Interlace method:   1 byte
        */

        let mut data = vec![];
        data.extend_from_slice(&self.width.to_be_bytes());
        data.extend_from_slice(&self.height.to_be_bytes());
        data.push(self.bit_depth);
        data.push(self.color_type);
        data.push(self.compression_method);
        data.push(self.filter_method);
        data.push(self.interlace_method);

        ProductOSPNGChunk::new(ProductOSPNGChunkType::IHDR, data)
    }

    /// Generate the complete PNG file as a byte vector.
    ///
    /// The returned bytes represent a complete, valid PNG file that can be
    /// written directly to disk.
    ///
    /// # Examples
    ///
    /// ```
    /// use product_os_png_encoder::ProductOSPNG;
    ///
    /// let png = ProductOSPNG::greyscale(8, 8);
    /// let bytes = png.binary();
    /// // bytes can now be written to a file
    /// ```
    #[must_use]
    pub fn binary(&self) -> Vec<u8> {
        // Pre-calculate capacity to avoid reallocations
        let ihdr_chunk = self.png_ihdr().as_chunk();
        let end_chunk = self.end.as_chunk();
        let mut capacity = self.signature.len() + ihdr_chunk.len() + end_chunk.len();
        for chunk in &self.data_chunks {
            capacity += 12 + chunk.data.len(); // 4 (length) + 4 (type) + data + 4 (crc)
        }

        let mut binary = Vec::with_capacity(capacity);
        binary.extend_from_slice(&self.signature);
        binary.extend_from_slice(&ihdr_chunk);

        for data_chunk in &self.data_chunks {
            binary.extend_from_slice(&data_chunk.as_chunk());
        }

        binary.extend_from_slice(&end_chunk);

        binary
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_create_greyscale() {
        let png = ProductOSPNG::greyscale(100, 50);
        assert_eq!(png.width(), 100);
        assert_eq!(png.height(), 50);
    }

    #[test]
    fn test_binary_has_signature() {
        let png = ProductOSPNG::greyscale(8, 8);
        let binary = png.binary();
        assert_eq!(&binary[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
    }

    #[test]
    fn test_set_color_and_bit_depth() {
        let mut png = ProductOSPNG::greyscale(8, 8);
        png.set_color_and_bit_depth(ProductOSPNGColorType::RGB, 8);
        // Should not panic
    }
}
