# Product OS : Escp Parser

[![Crates.io](https://img.shields.io/crates/v/product-os-escp-parser)](https://crates.io/crates/product-os-escp-parser)
[![Documentation](https://docs.rs/product-os-escp-parser/badge.svg)](https://docs.rs/product-os-escp-parser)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-escp-parser)

ESC/P, ESC/P2, ESC/POS, and 9-pin printer protocol parser for `no_std` targets.

## Feature Flags

This crate has no optional Cargo features. It is `no_std` and uses `alloc`, so it can be used on embedded targets that provide an allocator.


## Installation

```toml
[dependencies]
product-os-escp-parser = "0.0.2"
```

Or use `cargo add product-os-escp-parser@0.0.2`.

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-escp-parser](https://docs.rs/product-os-escp-parser).

## Overview

The parser converts binary printer output into structured instructions.


## Features

The parser supports the following formats and operations.

- ESC/P, ESC/P2, ESC/POS, and 9-pin protocols
- Instruction parsing and interpretation
- Graphics data handling
- `no_std` with `alloc`
- Typed command representation
- Debug and text output extraction

## Quick Start

### Basic Parsing

```rust
use product_os_escp_parser::ESCParser;

fn main() {
    // Create a new parser
    let mut parser = ESCParser::new();
    
    // Check if data starts with ESC
    let data = vec![0x1b, 0x40]; // ESC @ (Initialize printer)
    assert!(ESCParser::is_escp(&data));
    
    // Parse instructions
    let mut data = vec![0x1b, 0x40];
    parser.process_instructions(&mut data).unwrap();
    
    println!("Parsed {} instructions", parser.get_instructions().len());
}
```

### Processing Multiple Instructions

```rust
use product_os_escp_parser::ESCParser;

fn main() {
    let mut parser = ESCParser::new();
    
    // Parse a sequence of control characters
    let mut data = vec![
        0x0d, // Carriage Return
        0x0a, // Line Feed
        0x1b, 0x40, // ESC @ (Initialize)
    ];
    
    match parser.process_instructions(&mut data) {
        Ok(_) => {
            println!("Successfully parsed {} instructions", 
                     parser.get_instructions().len());
            
            // Extract text content
            let text = parser.text();
            
            // Get debug information
            let debug = parser.debug();
            println!("Debug: {}", debug);
        }
        Err(e) => eprintln!("Parse error: {:?}", e),
    }
}
```

### Working with Graphics Data

```rust
use product_os_escp_parser::ESCDefineGraphicsData;

fn main() {
    // Create graphics data (example with normal mode)
    let mut data = vec![1, 2, 48, 65]; // pl, ph, m, f
    let gfx = ESCDefineGraphicsData::new(&mut data, false, false);
    
    println!("Graphics: m={}, f={}", gfx.m, gfx.f);
}
```

## Supported Protocols

- **ESC/POS**: Point of sale receipt printer protocol
- **ESC/P**: Standard Epson printer control language
- **ESC/P2**: Extended Epson protocol with advanced features
- **9-Pin**: Legacy 9-pin dot matrix printer support

## API Overview

### Core Types

- `ESCParser` - Main parser struct
- `ESCInstruction` - Represents a parsed instruction
- `ESCAction` - Trait for instruction actions
- `ESCDefineGraphicsData` - Graphics data representation

### Enums

- `ESCMode` - Parser mode (EscPos, EscP, EscP2, EscP9Pin)
- `ESCParserError` - Error types
- `CharacterSetting` - Character rendering mode
- `CharacterMode` - Print quality (Draft/LQ)
- `ESCColor` - Available colors

## Error Handling

The parser returns `Result<(), ESCParserError>` when processing instructions:

```rust
use product_os_escp_parser::{ESCParser, ESCParserError};

let mut parser = ESCParser::new();
let mut data = vec![0x1b]; // Incomplete ESC sequence

match parser.process_instructions(&mut data) {
    Ok(_) => println!("Success"),
    Err(ESCParserError::InvalidESCInstruction) => {
        eprintln!("Invalid instruction encountered");
    }
}
```

## Testing

Run the crate's unit, integration, and documentation tests from its directory:

```bash
cargo test --release
cargo check --release
```

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```
