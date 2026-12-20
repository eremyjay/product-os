//! API Compatibility Tests
//!
//! These tests document and verify the existing public API behavior.
//! They serve as regression guards to ensure no breaking changes are introduced
//! during refactoring.

use product_os_png_encoder::{Crc32, ProductOSPNG, ProductOSPNGChunkType, ProductOSPNGColorType};

#[test]
fn test_png_greyscale_constructor() {
    let png = ProductOSPNG::greyscale(100, 50);
    assert_eq!(png.width(), 100);
    assert_eq!(png.height(), 50);
}

#[test]
fn test_png_width_getter() {
    let png = ProductOSPNG::greyscale(256, 128);
    assert_eq!(png.width(), 256);
}

#[test]
fn test_png_height_getter() {
    let png = ProductOSPNG::greyscale(256, 128);
    assert_eq!(png.height(), 128);
}

#[test]
fn test_set_color_and_bit_depth_grayscale_1bit() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 1);
    // API doesn't expose these, but we can test that it doesn't panic
}

#[test]
fn test_set_color_and_bit_depth_grayscale_2bit() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 2);
}

#[test]
fn test_set_color_and_bit_depth_grayscale_4bit() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 4);
}

#[test]
fn test_set_color_and_bit_depth_grayscale_8bit() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 8);
}

#[test]
fn test_set_color_and_bit_depth_grayscale_16bit() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 16);
}

#[test]
fn test_set_color_and_bit_depth_grayscale_invalid() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 7);
    // Should default to 1 bit
}

#[test]
fn test_set_color_and_bit_depth_rgb_8bit() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::RGB, 8);
}

#[test]
fn test_set_color_and_bit_depth_rgb_16bit() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::RGB, 16);
}

#[test]
fn test_set_color_and_bit_depth_rgb_invalid() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::RGB, 4);
    // Should default to 8 bit
}

#[test]
fn test_set_color_and_bit_depth_grayscale_alpha_8bit() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::GrayscaleAlpha, 8);
}

#[test]
fn test_set_color_and_bit_depth_grayscale_alpha_16bit() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::GrayscaleAlpha, 16);
}

#[test]
fn test_set_color_and_bit_depth_rgba_8bit() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::RGBAlpha, 8);
}

#[test]
fn test_set_color_and_bit_depth_rgba_16bit() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::RGBAlpha, 16);
}

#[test]
fn test_set_color_and_bit_depth_palette() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Palette, 8);
    // Palette always uses 8 bit
}

#[test]
fn test_set_image_data_empty() {
    let mut png = ProductOSPNG::greyscale(8, 8);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 1);
    png.set_image_data(&[]);
    // Should not panic
}

#[test]
fn test_set_image_data_simple() {
    let mut png = ProductOSPNG::greyscale(8, 1);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 1);
    let data = vec![0xFF]; // 8 white pixels
    png.set_image_data(&data);
}

#[test]
fn test_binary_output_has_png_signature() {
    let png = ProductOSPNG::greyscale(8, 8);
    let binary = png.binary();

    // PNG signature: 137 80 78 71 13 10 26 10
    assert!(binary.len() >= 8);
    assert_eq!(&binary[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
}

#[test]
fn test_binary_output_has_ihdr_chunk() {
    let png = ProductOSPNG::greyscale(8, 8);
    let binary = png.binary();

    // After signature (8 bytes), should have IHDR chunk
    // IHDR is 13 bytes of data: 4 (length) + 4 (type) + 13 (data) + 4 (crc) = 25 bytes
    assert!(binary.len() >= 33); // 8 signature + 25 IHDR

    // Check for IHDR chunk type at position 12-16
    assert_eq!(&binary[12..16], b"IHDR");
}

#[test]
fn test_binary_output_has_iend_chunk() {
    let png = ProductOSPNG::greyscale(8, 8);
    let binary = png.binary();

    // IEND chunk should be at the end
    // IEND has 0 bytes of data: 4 (length=0) + 4 (type) + 0 (data) + 4 (crc) = 12 bytes
    assert!(binary.len() >= 12);

    // Find IEND in the last part of the file
    let iend_pos = binary.len() - 12;
    assert_eq!(&binary[iend_pos + 4..iend_pos + 8], b"IEND");
}

#[test]
fn test_chunk_type_ihdr() {
    let chunk_type = ProductOSPNGChunkType::IHDR;
    assert_eq!(chunk_type.to_vec(), [0x49, 0x48, 0x44, 0x52]); // "IHDR"
}

#[test]
fn test_chunk_type_gama() {
    let chunk_type = ProductOSPNGChunkType::gAMA;
    assert_eq!(chunk_type.to_vec(), [0x67, 0x41, 0x4D, 0x41]); // "gAMA"
}

#[test]
fn test_chunk_type_chrm() {
    let chunk_type = ProductOSPNGChunkType::cHRM;
    assert_eq!(chunk_type.to_vec(), [0x63, 0x48, 0x52, 0x4D]); // "cHRM"
}

#[test]
fn test_chunk_type_srgb() {
    let chunk_type = ProductOSPNGChunkType::sRGB;
    assert_eq!(chunk_type.to_vec(), [0x73, 0x52, 0x47, 0x42]); // "sRGB"
}

#[test]
fn test_chunk_type_iccp() {
    let chunk_type = ProductOSPNGChunkType::iCCP;
    assert_eq!(chunk_type.to_vec(), [0x69, 0x43, 0x43, 0x50]); // "iCCP"
}

#[test]
fn test_chunk_type_sbit() {
    let chunk_type = ProductOSPNGChunkType::sBIT;
    assert_eq!(chunk_type.to_vec(), [0x73, 0x42, 0x49, 0x54]); // "sBIT"
}

#[test]
fn test_chunk_type_plte() {
    let chunk_type = ProductOSPNGChunkType::PLTE;
    assert_eq!(chunk_type.to_vec(), [0x50, 0x4C, 0x54, 0x45]); // "PLTE"
}

#[test]
fn test_chunk_type_trns() {
    let chunk_type = ProductOSPNGChunkType::tRNS;
    assert_eq!(chunk_type.to_vec(), [0x74, 0x52, 0x4E, 0x53]); // "tRNS"
}

#[test]
fn test_chunk_type_bkgd() {
    let chunk_type = ProductOSPNGChunkType::bKGD;
    assert_eq!(chunk_type.to_vec(), [0x62, 0x4B, 0x47, 0x44]); // "bKGD"
}

#[test]
fn test_chunk_type_hist() {
    let chunk_type = ProductOSPNGChunkType::hIST;
    assert_eq!(chunk_type.to_vec(), [0x68, 0x49, 0x53, 0x54]); // "hIST"
}

#[test]
fn test_chunk_type_phys() {
    let chunk_type = ProductOSPNGChunkType::pHYs;
    assert_eq!(chunk_type.to_vec(), [0x70, 0x48, 0x59, 0x73]); // "pHYs"
}

#[test]
fn test_chunk_type_splt() {
    let chunk_type = ProductOSPNGChunkType::sPLT;
    assert_eq!(chunk_type.to_vec(), [0x73, 0x50, 0x4C, 0x54]); // "sPLT"
}

#[test]
fn test_chunk_type_idat() {
    let chunk_type = ProductOSPNGChunkType::IDAT;
    assert_eq!(chunk_type.to_vec(), [0x49, 0x44, 0x41, 0x54]); // "IDAT"
}

#[test]
fn test_chunk_type_itxt() {
    let chunk_type = ProductOSPNGChunkType::iTXt;
    assert_eq!(chunk_type.to_vec(), [0x69, 0x54, 0x58, 0x74]); // "iTXt"
}

#[test]
fn test_chunk_type_text() {
    let chunk_type = ProductOSPNGChunkType::tEXt;
    assert_eq!(chunk_type.to_vec(), [0x74, 0x45, 0x58, 0x74]); // "tEXt"
}

#[test]
fn test_chunk_type_ztxt() {
    let chunk_type = ProductOSPNGChunkType::zTXt;
    assert_eq!(chunk_type.to_vec(), [0x7A, 0x54, 0x58, 0x74]); // "zTXt"
}

#[test]
fn test_chunk_type_time() {
    let chunk_type = ProductOSPNGChunkType::tIME;
    assert_eq!(chunk_type.to_vec(), [0x74, 0x49, 0x4D, 0x45]); // "tIME"
}

#[test]
fn test_chunk_type_iend() {
    let chunk_type = ProductOSPNGChunkType::IEND;
    assert_eq!(chunk_type.to_vec(), [0x49, 0x45, 0x4E, 0x44]); // "IEND"
}

#[test]
fn test_crc32_new() {
    let crc = Crc32::new();
    // Initial state should give specific checksum
    assert_eq!(crc.checksum(), 0xFFFFFFFF ^ 0xFFFFFFFF); // 0
}

#[test]
fn test_crc32_update_empty() {
    let mut crc = Crc32::new();
    crc.update(&[]);
    assert_eq!(crc.checksum(), 0);
}

#[test]
fn test_crc32_update_single_byte() {
    let mut crc = Crc32::new();
    crc.update(&[0x00]);
    // Verify it produces a deterministic result
    let checksum1 = crc.checksum();

    let mut crc2 = Crc32::new();
    crc2.update(&[0x00]);
    assert_eq!(checksum1, crc2.checksum());
}

#[test]
fn test_crc32_update_multiple_bytes() {
    let mut crc = Crc32::new();
    crc.update(&[0x49, 0x48, 0x44, 0x52]); // "IHDR"
    let checksum = crc.checksum();

    // Verify deterministic
    let mut crc2 = Crc32::new();
    crc2.update(&[0x49, 0x48, 0x44, 0x52]);
    assert_eq!(checksum, crc2.checksum());
}

#[test]
fn test_crc32_reset() {
    let mut crc = Crc32::new();
    crc.update(&[0x49, 0x48, 0x44, 0x52]);
    let checksum_before = crc.checksum();

    crc.reset();
    let checksum_after = crc.checksum();

    assert_eq!(checksum_after, 0); // Reset should give same as new()
    assert_ne!(checksum_before, checksum_after);
}

#[test]
fn test_crc32_is_copy() {
    let crc1 = Crc32::new();
    let crc2 = crc1; // Should copy, not move

    // Both should be usable
    assert_eq!(crc1.checksum(), crc2.checksum());
}

#[test]
fn test_multiple_set_image_data_calls() {
    let mut png = ProductOSPNG::greyscale(8, 1);
    png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 1);

    png.set_image_data(&[0xFF]);
    let binary1 = png.binary();

    png.set_image_data(&[0x00]);
    let binary2 = png.binary();

    // Second call should replace the first
    assert_ne!(binary1, binary2);
}

#[test]
fn test_color_type_variants_exist() {
    // Ensure all enum variants are accessible
    let _grayscale = ProductOSPNGColorType::Grayscale;
    let _rgb = ProductOSPNGColorType::RGB;
    let _palette = ProductOSPNGColorType::Palette;
    let _grayscale_alpha = ProductOSPNGColorType::GrayscaleAlpha;
    let _rgb_alpha = ProductOSPNGColorType::RGBAlpha;
}

#[test]
fn test_png_with_different_dimensions() {
    let png1 = ProductOSPNG::greyscale(1, 1);
    assert_eq!(png1.width(), 1);
    assert_eq!(png1.height(), 1);

    let png2 = ProductOSPNG::greyscale(1920, 1080);
    assert_eq!(png2.width(), 1920);
    assert_eq!(png2.height(), 1080);

    let png3 = ProductOSPNG::greyscale(65535, 65535);
    assert_eq!(png3.width(), 65535);
    assert_eq!(png3.height(), 65535);
}
