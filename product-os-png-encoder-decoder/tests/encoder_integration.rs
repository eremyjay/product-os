//! Integration tests for PNG encoder functionality

use product_os_png_encoder::{ProductOSPNG, ProductOSPNGColorType};

#[test]
fn test_create_valid_png_signature() {
    let png = ProductOSPNG::greyscale(1, 1);
    let bytes = png.binary();

    // PNG signature: 137 80 78 71 13 10 26 10
    assert_eq!(&bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
}

#[test]
fn test_create_minimal_valid_png() {
    let png = ProductOSPNG::greyscale(1, 1);
    let bytes = png.binary();

    // Should have: signature (8) + IHDR chunk (25) + IEND chunk (12) = 45 bytes minimum
    assert!(bytes.len() >= 45);

    // Check for IHDR
    let ihdr_pos = bytes
        .windows(4)
        .position(|w| w == b"IHDR")
        .expect("IHDR not found");
    assert_eq!(ihdr_pos, 12); // Right after signature and length

    // Check for IEND
    assert!(bytes.windows(4).any(|w| w == b"IEND"), "IEND not found");
}

#[test]
fn test_8x8_white_image() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 1);
    png.set_image_data(&[0xFF; 8]); // 8 rows, 1 byte each (8 pixels per byte)

    let bytes = png.binary();

    // Should have PNG signature
    assert_eq!(&bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);

    // Should have IHDR with correct dimensions
    let ihdr_pos = bytes.windows(4).position(|w| w == b"IHDR").unwrap();
    let width_bytes = &bytes[ihdr_pos + 4..ihdr_pos + 8];
    let height_bytes = &bytes[ihdr_pos + 8..ihdr_pos + 12];
    assert_eq!(
        u32::from_be_bytes([
            width_bytes[0],
            width_bytes[1],
            width_bytes[2],
            width_bytes[3]
        ]),
        8
    );
    assert_eq!(
        u32::from_be_bytes([
            height_bytes[0],
            height_bytes[1],
            height_bytes[2],
            height_bytes[3]
        ]),
        8
    );
}

#[test]
fn test_16x16_checkerboard() {
    let mut png = ProductOSPNG::greyscale(16, 16);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 1);

    // Create checkerboard pattern
    let mut data = Vec::new();
    for row in 0..16 {
        if row % 2 == 0 {
            data.extend_from_slice(&[0xAA, 0xAA]); // 10101010 pattern
        } else {
            data.extend_from_slice(&[0x55, 0x55]); // 01010101 pattern
        }
    }

    png.set_image_data(&data);
    let bytes = png.binary();

    // Should have valid PNG structure
    assert_eq!(&bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
    assert!(bytes.windows(4).any(|w| w == b"IHDR"));
    assert!(bytes.windows(4).any(|w| w == b"IDAT"));
    assert!(bytes.windows(4).any(|w| w == b"IEND"));
}

#[test]
fn test_large_image() {
    let mut png = ProductOSPNG::greyscale(256, 256);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 1);

    // 256x256 at 1 bit per pixel = 256 * 32 bytes = 8192 bytes
    let data = vec![0x00; 256 * 32];
    png.set_image_data(&data);

    let bytes = png.binary();

    // Should be a valid PNG
    assert_eq!(&bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);

    // Verify dimensions in IHDR
    let ihdr_pos = bytes.windows(4).position(|w| w == b"IHDR").unwrap();
    let width_bytes = &bytes[ihdr_pos + 4..ihdr_pos + 8];
    let height_bytes = &bytes[ihdr_pos + 8..ihdr_pos + 12];
    assert_eq!(
        u32::from_be_bytes([
            width_bytes[0],
            width_bytes[1],
            width_bytes[2],
            width_bytes[3]
        ]),
        256
    );
    assert_eq!(
        u32::from_be_bytes([
            height_bytes[0],
            height_bytes[1],
            height_bytes[2],
            height_bytes[3]
        ]),
        256
    );
}

#[test]
fn test_non_square_dimensions() {
    let mut png = ProductOSPNG::greyscale(100, 50);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 1);

    // 100 pixels wide = 13 bytes per row (rounded up)
    // 50 rows
    let data = vec![0xFF; 50 * 13];
    png.set_image_data(&data);

    let bytes = png.binary();
    assert_eq!(&bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
}

#[test]
fn test_idat_chunk_present() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 1);
    png.set_image_data(&[0xFF; 8]);

    let bytes = png.binary();

    // Find IDAT chunk
    let idat_pos = bytes
        .windows(4)
        .position(|w| w == b"IDAT")
        .expect("IDAT not found");

    // IDAT should come after IHDR
    let ihdr_pos = bytes.windows(4).position(|w| w == b"IHDR").unwrap();
    assert!(idat_pos > ihdr_pos, "IDAT should come after IHDR");

    // Get IDAT length (4 bytes before IDAT marker)
    let length = u32::from_be_bytes([
        bytes[idat_pos - 4],
        bytes[idat_pos - 3],
        bytes[idat_pos - 2],
        bytes[idat_pos - 1],
    ]);

    // Should have some compressed data
    assert!(length > 0, "IDAT should contain data");
}

#[test]
fn test_ihdr_chunk_content() {
    let png = ProductOSPNG::greyscale(123, 456);
    let bytes = png.binary();

    let ihdr_pos = bytes.windows(4).position(|w| w == b"IHDR").unwrap();

    // Width (4 bytes)
    let width = u32::from_be_bytes([
        bytes[ihdr_pos + 4],
        bytes[ihdr_pos + 5],
        bytes[ihdr_pos + 6],
        bytes[ihdr_pos + 7],
    ]);
    assert_eq!(width, 123);

    // Height (4 bytes)
    let height = u32::from_be_bytes([
        bytes[ihdr_pos + 8],
        bytes[ihdr_pos + 9],
        bytes[ihdr_pos + 10],
        bytes[ihdr_pos + 11],
    ]);
    assert_eq!(height, 456);

    // Bit depth (1 byte)
    let bit_depth = bytes[ihdr_pos + 12];
    assert_eq!(bit_depth, 1);

    // Color type (1 byte) - 0 for grayscale
    let color_type = bytes[ihdr_pos + 13];
    assert_eq!(color_type, 0);

    // Compression method (1 byte) - must be 0
    let compression = bytes[ihdr_pos + 14];
    assert_eq!(compression, 0);

    // Filter method (1 byte) - must be 0
    let filter = bytes[ihdr_pos + 15];
    assert_eq!(filter, 0);

    // Interlace method (1 byte) - 0 for no interlace
    let interlace = bytes[ihdr_pos + 16];
    assert_eq!(interlace, 0);
}

#[test]
fn test_iend_is_last_chunk() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_image_data(&[0xFF; 8]);

    let bytes = png.binary();

    // Find IEND position
    let iend_pos = bytes.windows(4).position(|w| w == b"IEND").unwrap();

    // IEND length should be 0
    let length = u32::from_be_bytes([
        bytes[iend_pos - 4],
        bytes[iend_pos - 3],
        bytes[iend_pos - 2],
        bytes[iend_pos - 1],
    ]);
    assert_eq!(length, 0);

    // After IEND type (4 bytes) and CRC (4 bytes), should be end of file
    assert_eq!(bytes.len(), iend_pos + 8, "IEND should be the last chunk");
}

#[test]
fn test_setting_rgb_color_type() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::RGB, 8);

    // Should not panic, even though RGB is not fully implemented
    let bytes = png.binary();
    assert_eq!(&bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
}

#[test]
fn test_setting_rgba_color_type() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::RGBAlpha, 8);

    // Should not panic
    let bytes = png.binary();
    assert_eq!(&bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
}

#[test]
fn test_empty_image_data() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 1);
    png.set_image_data(&[]);

    // Should still produce valid PNG structure
    let bytes = png.binary();
    assert_eq!(&bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
}

#[test]
fn test_crc_values_are_consistent() {
    // Create two identical PNGs
    let mut png1 = ProductOSPNG::greyscale(8, 8);
    png1.set_image_data(&[0xFF; 8]);
    let bytes1 = png1.binary();

    let mut png2 = ProductOSPNG::greyscale(8, 8);
    png2.set_image_data(&[0xFF; 8]);
    let bytes2 = png2.binary();

    // Should be identical
    assert_eq!(bytes1, bytes2);
}

#[test]
fn test_different_data_produces_different_output() {
    let mut png1 = ProductOSPNG::greyscale(8, 8);
    png1.set_image_data(&[0xFF; 8]);
    let bytes1 = png1.binary();

    let mut png2 = ProductOSPNG::greyscale(8, 8);
    png2.set_image_data(&[0x00; 8]);
    let bytes2 = png2.binary();

    // Should be different
    assert_ne!(bytes1, bytes2);
}
