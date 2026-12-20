use alloc::string::ToString;
use alloc::vec;
use alloc::vec::Vec;

use flate2::read::ZlibDecoder;
use std::io::Read;

use super::error::{DecodeResult, PNGDecodeError};
use super::parser::{parse_ihdr, PNGParser};
use crate::encoder::color::ProductOSPNGColorType;

/// PNG decoder for reading PNG images.
///
/// This decoder can read PNG files and extract image data and metadata.
///
/// # Examples
///
/// (Requires the `std` feature.)
///
/// ```ignore
/// use product_os_png_encoder::ProductOSPNGDecoder;
///
/// # fn example() -> Result<(), Box<dyn std::error::Error>> {
/// // Read PNG data from somewhere
/// let png_data = std::fs::read("image.png")?;
///
/// // Decode the PNG
/// let decoder = ProductOSPNGDecoder::from_bytes(&png_data)?;
///
/// // Access image properties
/// println!("Width: {}, Height: {}", decoder.width(), decoder.height());
///
/// // Get the raw image data
/// let image_data = decoder.image_data()?;
/// # Ok(())
/// # }
/// ```
pub struct ProductOSPNGDecoder {
    width: u32,
    height: u32,
    bit_depth: u8,
    color_type: u8,
    #[allow(dead_code)]
    compression_method: u8,
    #[allow(dead_code)]
    filter_method: u8,
    #[allow(dead_code)]
    interlace_method: u8,
    image_data: Vec<u8>,
}

impl ProductOSPNGDecoder {
    /// Decode a PNG image from a byte slice.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - The data is not a valid PNG file
    /// - Required chunks are missing or invalid
    /// - The image uses unsupported features
    /// - CRC checksums don't match
    ///
    /// # Examples
    ///
    /// (Requires the `std` feature.)
    ///
    /// ```ignore
    /// use product_os_png_encoder::ProductOSPNGDecoder;
    ///
    /// # fn example() -> Result<(), Box<dyn std::error::Error>> {
    /// let png_data = std::fs::read("image.png")?;
    /// let decoder = ProductOSPNGDecoder::from_bytes(&png_data)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn from_bytes(data: &[u8]) -> DecodeResult<Self> {
        let mut parser = PNGParser::new(data);

        // Verify PNG signature
        parser.verify_signature()?;

        // Read all chunks
        let chunks = parser.read_all_chunks()?;

        // Find IHDR chunk
        let ihdr_chunk = chunks
            .iter()
            .find(|c| c.chunk_type == *b"IHDR")
            .ok_or_else(|| PNGDecodeError::MissingChunk("IHDR".to_string()))?;

        // Parse IHDR
        let (width, height, bit_depth, color_type, compression, filter, interlace) =
            parse_ihdr(&ihdr_chunk.data)?;

        // Check for interlacing
        if interlace != 0 {
            return Err(PNGDecodeError::UnsupportedFeature(
                "Interlaced images not yet supported".to_string(),
            ));
        }

        // Collect all IDAT chunks
        let mut compressed_data = Vec::new();
        for chunk in &chunks {
            if chunk.chunk_type == *b"IDAT" {
                compressed_data.extend_from_slice(&chunk.data);
            }
        }

        if compressed_data.is_empty() {
            return Err(PNGDecodeError::MissingChunk("IDAT".to_string()));
        }

        // Decompress the data
        let mut decoder = ZlibDecoder::new(&compressed_data[..]);
        let mut decompressed = Vec::new();
        decoder
            .read_to_end(&mut decompressed)
            .map_err(|e| PNGDecodeError::DecompressionError(e.to_string()))?;

        // Remove filter bytes and reconstruct image data
        let image_data =
            Self::unfilter_image_data(&decompressed, width, height, bit_depth, color_type)?;

        Ok(Self {
            width,
            height,
            bit_depth,
            color_type,
            compression_method: compression,
            filter_method: filter,
            interlace_method: interlace,
            image_data,
        })
    }

    /// Remove filter bytes from scanlines and reconstruct image data.
    fn unfilter_image_data(
        data: &[u8],
        width: u32,
        height: u32,
        bit_depth: u8,
        color_type: u8,
    ) -> DecodeResult<Vec<u8>> {
        // Calculate bytes per pixel and bytes per scanline
        let bytes_per_pixel = Self::calculate_bytes_per_pixel(bit_depth, color_type);
        let scanline_bytes = Self::calculate_scanline_bytes(width, bit_depth, color_type);

        let mut result = Vec::with_capacity(scanline_bytes * height as usize);
        let mut prev_scanline = vec![0u8; scanline_bytes];

        for row in 0..height as usize {
            let row_start = row * (scanline_bytes + 1);

            if row_start >= data.len() {
                return Err(PNGDecodeError::InvalidData(
                    "Not enough data for all scanlines".to_string(),
                ));
            }

            let filter_type = data[row_start];
            let scanline_start = row_start + 1;
            let scanline_end = scanline_start + scanline_bytes;

            if scanline_end > data.len() {
                return Err(PNGDecodeError::InvalidData(
                    "Incomplete scanline data".to_string(),
                ));
            }

            let scanline = &data[scanline_start..scanline_end];

            // Apply unfiltering
            let unfiltered =
                Self::unfilter_scanline(filter_type, scanline, &prev_scanline, bytes_per_pixel)?;

            result.extend_from_slice(&unfiltered);
            prev_scanline = unfiltered;
        }

        Ok(result)
    }

    /// Apply PNG unfiltering to a scanline.
    #[allow(clippy::cast_possible_truncation)] // Truncation is intentional for wrapping arithmetic
    fn unfilter_scanline(
        filter_type: u8,
        scanline: &[u8],
        prev_scanline: &[u8],
        bytes_per_pixel: usize,
    ) -> DecodeResult<Vec<u8>> {
        let mut result = vec![0u8; scanline.len()];

        match filter_type {
            0 => {
                // None - no filtering
                result.copy_from_slice(scanline);
            }
            1 => {
                // Sub - add the byte to the left
                for (i, &byte) in scanline.iter().enumerate() {
                    let left = if i >= bytes_per_pixel {
                        result[i - bytes_per_pixel]
                    } else {
                        0
                    };
                    result[i] = byte.wrapping_add(left);
                }
            }
            2 => {
                // Up - add the byte above
                for (i, &byte) in scanline.iter().enumerate() {
                    result[i] = byte.wrapping_add(prev_scanline[i]);
                }
            }
            3 => {
                // Average - add average of left and above
                for (i, &byte) in scanline.iter().enumerate() {
                    let left = if i >= bytes_per_pixel {
                        result[i - bytes_per_pixel]
                    } else {
                        0
                    };
                    let above = prev_scanline[i];
                    let avg = ((u16::from(left) + u16::from(above)) / 2) as u8;
                    result[i] = byte.wrapping_add(avg);
                }
            }
            4 => {
                // Paeth - add Paeth predictor
                for (i, &byte) in scanline.iter().enumerate() {
                    let left = if i >= bytes_per_pixel {
                        result[i - bytes_per_pixel]
                    } else {
                        0
                    };
                    let above = prev_scanline[i];
                    let upper_left = if i >= bytes_per_pixel {
                        prev_scanline[i - bytes_per_pixel]
                    } else {
                        0
                    };
                    let predictor = Self::paeth_predictor(left, above, upper_left);
                    result[i] = byte.wrapping_add(predictor);
                }
            }
            _ => {
                return Err(PNGDecodeError::UnsupportedFeature(alloc::format!(
                    "Unknown filter type: {filter_type}"
                )));
            }
        }

        Ok(result)
    }

    /// Paeth predictor algorithm.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
        let a = i32::from(a);
        let b = i32::from(b);
        let c = i32::from(c);

        let p = a + b - c;
        let pa = (p - a).abs();
        let pb = (p - b).abs();
        let pc = (p - c).abs();

        if pa <= pb && pa <= pc {
            a as u8
        } else if pb <= pc {
            b as u8
        } else {
            c as u8
        }
    }

    /// Calculate bytes per pixel for given bit depth and color type.
    fn calculate_bytes_per_pixel(bit_depth: u8, color_type: u8) -> usize {
        let bits_per_pixel = match color_type {
            2 => bit_depth * 3, // RGB
            4 => bit_depth * 2, // Grayscale + Alpha
            6 => bit_depth * 4, // RGBA
            _ => bit_depth,     // Grayscale, Indexed, or unknown
        };

        usize::from((bits_per_pixel + 7) / 8) // Round up to nearest byte
    }

    /// Calculate bytes per scanline.
    fn calculate_scanline_bytes(width: u32, bit_depth: u8, color_type: u8) -> usize {
        let bits_per_pixel = match color_type {
            2 => u32::from(bit_depth) * 3, // RGB
            4 => u32::from(bit_depth) * 2, // Grayscale + Alpha
            6 => u32::from(bit_depth) * 4, // RGBA
            _ => u32::from(bit_depth),     // Grayscale, Indexed, or unknown
        };

        ((width * bits_per_pixel + 7) / 8) as usize
    }

    /// Get the width of the image in pixels.
    ///
    /// # Examples
    ///
    /// ```
    /// # use product_os_png_encoder::ProductOSPNGDecoder;
    /// # fn example(decoder: &ProductOSPNGDecoder) {
    /// let width = decoder.width();
    /// # }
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
    /// # use product_os_png_encoder::ProductOSPNGDecoder;
    /// # fn example(decoder: &ProductOSPNGDecoder) {
    /// let height = decoder.height();
    /// # }
    /// ```
    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Get the bit depth of the image.
    #[must_use]
    pub fn bit_depth(&self) -> u8 {
        self.bit_depth
    }

    /// Get the color type of the image as a `ProductOSPNGColorType`.
    ///
    /// # Errors
    ///
    /// Returns an error if the color type is not recognized.
    pub fn color_type(&self) -> DecodeResult<ProductOSPNGColorType> {
        match self.color_type {
            0 => Ok(ProductOSPNGColorType::Grayscale),
            2 => Ok(ProductOSPNGColorType::RGB),
            3 => Ok(ProductOSPNGColorType::Palette),
            4 => Ok(ProductOSPNGColorType::GrayscaleAlpha),
            6 => Ok(ProductOSPNGColorType::RGBAlpha),
            _ => Err(PNGDecodeError::InvalidData(alloc::format!(
                "Unknown color type: {}",
                self.color_type
            ))),
        }
    }

    /// Get the raw image data (without filter bytes).
    ///
    /// The data format depends on the color type and bit depth.
    ///
    /// # Errors
    ///
    /// Always succeeds for valid decoded images. Returns
    /// a Result for API consistency.
    ///
    /// # Examples
    ///
    /// ```
    /// # use product_os_png_encoder::ProductOSPNGDecoder;
    /// # fn example(decoder: &ProductOSPNGDecoder) -> Result<(), Box<dyn std::error::Error>> {
    /// let data = decoder.image_data()?;
    /// println!("Image has {} bytes of data", data.len());
    /// # Ok(())
    /// # }
    /// ```
    pub fn image_data(&self) -> DecodeResult<Vec<u8>> {
        Ok(self.image_data.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_paeth_predictor() {
        // Test with simple values
        assert_eq!(ProductOSPNGDecoder::paeth_predictor(0, 0, 0), 0);
        assert_eq!(ProductOSPNGDecoder::paeth_predictor(100, 100, 100), 100);
        assert_eq!(ProductOSPNGDecoder::paeth_predictor(10, 10, 5), 10);
    }

    #[test]
    fn test_calculate_bytes_per_pixel() {
        assert_eq!(ProductOSPNGDecoder::calculate_bytes_per_pixel(8, 0), 1); // Grayscale 8-bit
        assert_eq!(ProductOSPNGDecoder::calculate_bytes_per_pixel(8, 2), 3); // RGB 8-bit
        assert_eq!(ProductOSPNGDecoder::calculate_bytes_per_pixel(8, 6), 4); // RGBA 8-bit
        assert_eq!(ProductOSPNGDecoder::calculate_bytes_per_pixel(1, 0), 1); // Grayscale 1-bit
    }

    #[test]
    fn test_calculate_scanline_bytes() {
        assert_eq!(ProductOSPNGDecoder::calculate_scanline_bytes(8, 1, 0), 1); // 8 pixels at 1 bit
        assert_eq!(ProductOSPNGDecoder::calculate_scanline_bytes(8, 8, 0), 8); // 8 pixels at 8 bits
        assert_eq!(ProductOSPNGDecoder::calculate_scanline_bytes(10, 8, 2), 30);
        // 10 pixels RGB
    }
}
