# Product OS : Png Encoder

[![Crates.io](https://img.shields.io/crates/v/product-os-png-encoder)](https://crates.io/crates/product-os-png-encoder)
[![Documentation](https://docs.rs/product-os-png-encoder/badge.svg)](https://docs.rs/product-os-png-encoder)
[![Rust 1.69+](https://img.shields.io/badge/rust-1.69%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-png-encoder-decoder)

PNG encoding and decoding types with CRC-32 support.

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `std` | Yes | Enables PNG encoding and decoding with `flate2`. |
| `decoder` | No | Reserved flag. Decoding currently requires `std`. |

The `default` feature set is `["std"]`.


## Installation

```toml
[dependencies]
product-os-png-encoder = "0.0.3"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-png-encoder](https://docs.rs/product-os-png-encoder).


## Overview

The crate provides PNG encoding, decoding, and CRC-32 utilities. Encoding and decoding require `std`; CRC-32 is available without it.


## Features

### Current

- **Grayscale PNG encoding**: Create 1-bit grayscale PNG images
- **PNG decoding**: Read PNG chunks and image data
- **CRC-32 checksums**: Calculate and verify chunk checksums
- **Decoder filters**: None, Sub, Up, Average, and Paeth
- **Dependencies**: `flate2` for compression and `no-std-compat` for compatibility

### Planned encoder work

- RGB, RGBA, and indexed-color encoding
- Additional encoding bit depths
- Adaptive filter selection

## Installation

Add this to your `Cargo.toml`:

```toml
[dependencies]
product-os-png-encoder = "0.0.3"
```

## Usage Examples

### Creating a Simple Grayscale PNG

```rust
use product_os_png_encoder::{ProductOSPNG, ProductOSPNGColorType};

// Create an 8x8 grayscale image
let mut png = ProductOSPNG::greyscale(8, 8);
png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 1);

// Set image data (1 byte = 8 pixels for 1-bit grayscale)
// 0xFF = all white pixels, 0x00 = all black pixels
png.set_image_data(&[0xFF]);

// Get the PNG file bytes
let bytes = png.binary();

// Write to file
std::fs::write("output.png", bytes)?;
```

### Creating a Checkerboard Pattern

```rust
use product_os_png_encoder::{ProductOSPNG, ProductOSPNGColorType};

// Create a 16x16 image
let mut png = ProductOSPNG::greyscale(16, 16);
png.set_color_and_bit_depth(ProductOSPNGColorType::Grayscale, 1);

// Create checkerboard pattern
// Each row alternates between 0xAA (10101010) and 0x55 (01010101)
let mut data = Vec::new();
for row in 0..16 {
    if row % 2 == 0 {
        data.extend_from_slice(&[0xAA, 0xAA]); // 16 pixels = 2 bytes
    } else {
        data.extend_from_slice(&[0x55, 0x55]);
    }
}

png.set_image_data(&data);
let bytes = png.binary();
```

### Working with CRC Checksums

```rust
use product_os_png_encoder::Crc32;

// Calculate CRC-32 checksum
let mut crc = Crc32::new();
crc.update(b"IHDR");
let checksum = crc.checksum();

// Reset and reuse
crc.reset();
crc.update(b"some other data");
let new_checksum = crc.checksum();
```

### Decoding PNG Images

```rust
use product_os_png_encoder::ProductOSPNGDecoder;

// Read a PNG file
let png_data = std::fs::read("input.png")?;

// Decode it
let decoder = ProductOSPNGDecoder::from_bytes(&png_data)?;

// Access image information
println!("Width: {}, Height: {}", decoder.width(), decoder.height());
println!("Bit depth: {}", decoder.bit_depth());

// Get the raw image data
let image_data = decoder.image_data()?;
```

## API Overview

### Main Types

- **`ProductOSPNG`**: Main encoder struct for creating PNG images
- **`ProductOSPNGDecoder`**: Decoder struct for reading PNG images
- **`ProductOSPNGColorType`**: Enum defining color types (Grayscale, RGB, RGBA, etc.)
- **`ProductOSPNGChunkType`**: PNG chunk type identifiers (IHDR, IDAT, IEND, etc.)
- **`PNGDecodeError`**: Error types for decoding operations
- **`Crc32`**: CRC-32 checksum calculator

### Key Methods

#### ProductOSPNG (Encoder)

- `greyscale(width, height)`: Create a new grayscale PNG
- `set_color_and_bit_depth(color, depth)`: Configure image format
- `set_image_data(data)`: Set the raw pixel data
- `binary()`: Generate the complete PNG file as bytes
- `width()`, `height()`: Get image dimensions

#### ProductOSPNGDecoder (Decoder)

- `from_bytes(data)`: Decode a PNG from bytes
- `width()`, `height()`: Get image dimensions
- `bit_depth()`: Get the bit depth
- `color_type()`: Get the color type
- `image_data()`: Extract raw pixel data

#### Crc32

- `new()`: Create a new CRC calculator
- `update(data)`: Add data to the checksum
- `checksum()`: Get the current checksum value
- `reset()`: Reset to initial state

## Supported PNG Formats

### Encoding

| Color Type | Bit Depths | Status |
|-----------|-----------|--------|
| Grayscale | 1 | ✅ Implemented |
| Grayscale | 2, 4, 8, 16 | 🔄 Planned |
| RGB | 8, 16 | 🔄 Planned |
| Palette | 1, 2, 4, 8 | 🔄 Planned |
| Grayscale+Alpha | 8, 16 | 🔄 Planned |
| RGB+Alpha | 8, 16 | 🔄 Planned |

### Decoding

The decoder supports non-interlaced PNG images with the following formats:
- Grayscale (1, 2, 4, 8, 16 bits)
- RGB (8, 16 bits)
- Palette (1, 2, 4, 8 bits)
- Grayscale + Alpha (8, 16 bits)
- RGB + Alpha (8, 16 bits)
- All filter types (None, Sub, Up, Average, Paeth)

## Current Limitations

### Encoder
- **Limited Format Support**: Only 1-bit grayscale images are fully functional
- **Filtering**: Only filter type 0 (None) is used
- **Interlacing**: Not supported
- **Ancillary Chunks**: Only critical chunks (IHDR, IDAT, IEND) are generated

### Decoder
- Non-interlaced PNG images
- All filter types supported
- Interlaced images not yet supported
- Some ancillary chunks may be ignored

### General
- **`no_std`**: Encoding and decoding require `std`; CRC-32 does not.

## Documentation

Full API documentation is available at [docs.rs/product-os-png-encoder](https://docs.rs/product-os-png-encoder).

Generate documentation locally:

```bash
cargo doc --no-deps --open
```

## Development

### Building

```bash
cargo build --release
```

### Testing

```bash
cargo test --release
```

### Linting

```bash
cargo clippy --release --all-targets --all-features
```

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```
