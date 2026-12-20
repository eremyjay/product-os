# Product OS : Urlencoding

[![Crates.io](https://img.shields.io/crates/v/product-os-urlencoding)](https://crates.io/crates/product-os-urlencoding)
[![Documentation](https://docs.rs/product-os-urlencoding/badge.svg)](https://docs.rs/product-os-urlencoding)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-urlencoding)

RFC 3986 percent-encoding and decoding for `std` and `no_std` targets.

## Feature Flags

- **`std`** (default): Enable standard library support
- Without `std`: Requires `alloc`, works in `no_std` environments


## Installation

```toml
[dependencies]
product-os-urlencoding = "0.0.4"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-urlencoding](https://docs.rs/product-os-urlencoding).


## Overview


The crate is based on `urlencoding` and supports both `std` and `no_std` with `alloc`.


## Features

- **Buffers**: Pre-allocates output buffers
- **RFC 3986**: Percent-encoding and decoding
- **`no_std` Support**: Requires `alloc`

## Installation

Use the Rust crate package manager [cargo](https://www.rust-lang.org/tools/install) to install Product OS : URL Encoding.

```bash
cargo add product-os-urlencoding
```

or add Product OS : URL Encoding to your `Cargo.toml` `[dependencies]` section:

```toml
[dependencies]
product-os-urlencoding = "0.0.4"
```

### For `no_std` environments:

```toml
[dependencies]
product-os-urlencoding = { version = "0.0.4", default-features = false }
```

## Usage

### Basic Encoding

```rust
use product_os_urlencoding::encode;

// Encode a string
let encoded = encode("hello world!");
assert_eq!(encoded, "hello%20world%21");

// Special characters
let encoded = encode("user@example.com");
assert_eq!(encoded, "user%40example.com");

// Unreserved characters are not encoded
let encoded = encode("test-file_name.txt~1");
assert_eq!(encoded, "test-file_name.txt~1");
```

### Basic Decoding

```rust
use product_os_urlencoding::decode;

// Decode a percent-encoded string
let decoded = decode("hello%20world%21").unwrap();
assert_eq!(decoded, "hello world!");

// Handles both uppercase and lowercase hex digits
let decoded = decode("%2B").unwrap();
assert_eq!(decoded, "+");

let decoded = decode("%2b").unwrap();
assert_eq!(decoded, "+");
```

### UTF-8 Support

```rust
use product_os_urlencoding::{encode, decode};

// Encode UTF-8 strings
let encoded = encode("🦀 Rust");
let decoded = decode(&encoded).unwrap();
assert_eq!(decoded, "🦀 Rust");

// Japanese characters
let encoded = encode("こんにちは");
let decoded = decode(&encoded).unwrap();
assert_eq!(decoded, "こんにちは");
```

### Error Handling

```rust
use product_os_urlencoding::decode;

// Malformed sequences are passed through
assert_eq!(decode("test%").unwrap(), "test%");
assert_eq!(decode("%GG").unwrap(), "%GG");

// Invalid UTF-8 returns an error
let result = decode("%FF%FF");
assert!(result.is_err());
```

### Round-trip Encoding

```rust
use product_os_urlencoding::{encode, decode};

let original = "user@example.com/path?query=value";
let encoded = encode(original);
let decoded = decode(&encoded).unwrap();
assert_eq!(decoded, original);
```

## Unreserved Characters (RFC 3986)

The following characters are considered "unreserved" and will **not** be encoded:

- **Alphabetic**: `A-Z`, `a-z`
- **Numeric**: `0-9`
- **Special**: `-`, `.`, `_`, `~`

All other characters, including spaces and special symbols, will be percent-encoded.

## Performance

The implementation uses the following techniques:

- **Pre-allocated buffers**: Avoids unnecessary reallocations
- **Byte operations**: Avoid copying where possible
- **`unsafe`**: Uses `from_utf8_unchecked` for known-valid UTF-8

## API Reference

### Functions

#### `encode(data: &str) -> String`

Encodes a string using percent-encoding according to RFC 3986.

#### `decode(string: &str) -> Result<String, FromUrlEncodingError>`

Decodes a percent-encoded string back to its original form.

### Error Types

#### `FromUrlEncodingError`

- `Utf8CharacterError`: The decoded bytes do not form valid UTF-8

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
