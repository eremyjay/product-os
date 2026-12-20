# Product OS : Random

[![Crates.io](https://img.shields.io/crates/v/product-os-random)](https://crates.io/crates/product-os-random)
[![Documentation](https://docs.rs/product-os-random/badge.svg)](https://docs.rs/product-os-random)
[![Rust 1.69+](https://img.shields.io/badge/rust-1.69%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-random)

Random number, text, key, and name generation with selectable RNGs.

## Feature Flags

### Core Features

- `default` - Basic random generation with `StdRng` and getrandom support
- `core` - Full standard library support with `StdRng`, `ThreadRng`, and `OsRng`
- `send_only` - Send-safe RNG variants only
- `constrained` - Minimal allocation-only mode (requires user-provided RNG)
- `custom` - Custom RNG support with spin locks for `no_std`
- `custom_send_only` - Custom Send-safe RNG support

### Dataset Features

- `words` - Random word generation
- `nouns` - Random noun generation
- `adjectives` - Random adjective generation
- `names` - Random full name generation
- `first_names` - Random first name generation (requires `inflections`)
- `last_names` - Random last name generation (requires `inflections`)

### Example with Features

```toml
[dependencies]
product-os-random = { version = "0.0.34", features = ["core", "names", "first_names", "last_names"] }
```

```rust
use product_os_random::RandomGenerator;

// Generate random username
let username = RandomGenerator::get_simple_random_username_one_time(
    Some(2),
    Some(4),
    Some("_".to_string())
);

// Generate random email
let email = RandomGenerator::get_simple_random_email_one_time(
    Some(2),
    Some(3),
    None,
    vec!["example.com".to_string()]
);

// Generate random first and last names
let first_name = RandomGenerator::get_simple_random_first_name_one_time();
let last_name = RandomGenerator::get_simple_random_last_name_one_time();
```


## Installation

```toml
[dependencies]
product-os-random = "0.0.34"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-random](https://docs.rs/product-os-random).


## Overview

Random number, text, word, and name generators, with optional cryptographic RNG support and `no_std` configurations.


## Features

- **Multiple RNG Backends**: Support for `StdRng`, `ThreadRng`, `OsRng`, and custom RNGs
- **Cryptographic Security**: Dedicated `CryptoRNG` type for security-sensitive operations
- **`no_std` Support**: Works in embedded and constrained environments
- **Generators**: Random strings, passwords, keys, usernames, emails, and names
- **Datasets**: Built-in word lists, names, nouns, and adjectives
- **Generator APIs**: Both stateful generators and one-time generation functions

## Quick Start

Add to your `Cargo.toml`:

```toml
[dependencies]
product-os-random = "0.0.34"
```

### Basic Usage (Convenience Functions)

Use the top-level functions for one-time generation:

```rust
// Generate a random password
let password = product_os_random::random_password(16);

// Generate random alphanumeric string
let code = product_os_random::random_alphanumeric(10);

// Generate a random number in a range
let port = product_os_random::random_usize(1025, 65535);

// Generate random bytes
let bytes = product_os_random::random_bytes(32);

// Generate a cryptographic key
let key = product_os_random::generate_random_key(32);

// Generate a random string from a custom character set
let hex = product_os_random::random_from_characters(16, "0123456789abcdef");
```

### Stateful Generator

For repeated generation, create a `RandomGenerator` instance:

```rust
use product_os_random::{RandomGenerator, RandomGeneratorTemplate};

// Create a generator (uses default RNG)
let mut gen = RandomGenerator::new(None);

// Generate multiple random values efficiently
let bytes = gen.get_random_bytes(32);
let number = gen.get_random_usize(1, 100);
let text = gen.get_random_string(20);
```

### Custom RNG

For reproducible results or specific RNG backends, use the explicit API:

```rust
use product_os_random::{RandomGenerator, RandomGeneratorTemplate, RNG};
use rand::SeedableRng;

// Seeded RNG for reproducible output
let rng = RNG::Std(rand::rngs::StdRng::seed_from_u64(42));
let mut gen = RandomGenerator::new(Some(rng));
let number = gen.get_random_usize(1, 100);

// Or use the one-time functions with an explicit RNG
let mut rng = Some(rand::rngs::StdRng::seed_from_u64(42));
let key = RandomGenerator::generate_key_one_time(32, &mut rng);
```

### Cryptographic RNG

```rust
use product_os_random::{CryptoRNG, RngCore};

// Use OS randomness for maximum security
let mut rng = CryptoRNG::OS(rand::rngs::OsRng);

// Generate cryptographically secure random bytes
let mut key = [0u8; 32];
rng.fill_bytes(&mut key);
```

## Security Considerations

### Cryptographic vs Non-Cryptographic RNGs

- **`CryptoRNG`**: Use for passwords, keys, tokens, and any security-sensitive data
- **`RNG`**: Suitable for general-purpose randomness (simulations, games, testing)

### Thread Safety

- `RNG::Thread` uses thread-local storage
- Custom RNG wrappers use `Arc<Mutex<>>` for safe concurrent access
- Stateful RNGs and generators cannot be cloned because copying state repeats random streams. Create independently seeded generators for independent streams.

## Performance

- String generation pre-allocates with `String::with_capacity()`
- Helper functions optimize character filtering
- Lock-based custom RNGs may have contention under high concurrency
- Dataset features add to binary size (~400K lines of data)

## no_std Support

This crate supports `no_std` environments:

```toml
[dependencies]
product-os-random = { version = "0.0.34", default-features = false, features = ["constrained"] }
```

Note: In `constrained` mode, you must provide an RNG to all generation functions.

## Minimum Supported Rust Version (MSRV)

This crate requires Rust 1.69 or later.

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Feature bundle

`all` enables the full standard RNG, constrained/custom modes, and every bundled word and name dataset.
