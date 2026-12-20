# Product OS Security

[![Crates.io](https://img.shields.io/crates/v/product-os-security)](https://crates.io/crates/product-os-security)
[![Documentation](https://docs.rs/product-os-security/badge.svg)](https://docs.rs/product-os-security)
[![Rust 1.81+](https://img.shields.io/badge/rust-1.81%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-security)

Product OS Security provides feature-gated cryptographic APIs for hashing, encryption, authentication, quantum signatures, key encapsulation, and TLS.

The `tls_policy::client_config` API builds TLS 1.3 client configurations with
explicit `ClientTlsPolicy` selection and caller-provided trust roots. It uses
the `quantum_tls` and `classical_tls` features for the corresponding policies and
does not install a process-wide provider. Strict quantum authentication
requires ML-DSA-65 signatures throughout the verified chain. The public-CA
policy uses hybrid key exchange with conventional CA authentication support.

Use ML-DSA-65 for signatures and ML-KEM-768 for key encapsulation. The AWS-LC TLS provider enables the `X25519MLKEM768` hybrid key exchange and ML-DSA-65 certificate signatures.

## Feature Flags

Enable specific features based on your needs:

```toml
[dependencies]
product-os-security = { version = "0.0.73", features = ["hash", "jwt_auth_verify", "password_hash"] }
```

Available features:

| Feature | Description |
|---------|-------------|
| `all` | Enable all features |
| `os-rng` | Enable the operating system random source for default nonce generation |
| `generator` | Random value generation (via `product-os-random/constrained`) |
| `hash` | Blake2b hashing (enables `generator`) |
| `hasher` | Custom hasher for collections |
| `mac` | Message Authentication Codes (Blake2) |
| `hmac_sha256` | AWS-LC-backed HMAC-SHA-256 verification |
| `password_hash` | Argon2 password hashing |
| `jwt_auth_verify` | JWT generation and verification |
| `jwt_encrypt_decrypt` | Encrypted JWT tokens |
| `jwt_encrypt_decrypt_std` | Encrypted JWT with std safe API |
| `byte_vector` | Byte vector serialization |
| `auth_verify` | Request authentication |
| `symmetric_encrypt_decrypt` | Symmetric encryption |
| `public_private_sign_verify` | ML-DSA-65 signatures (AWS-LC) |
| `ml_kem_key_store` | ML-KEM-768 key encapsulation (AWS-LC) |
| `quantum_tls` | Restricted TLS provider with X25519MLKEM768 and ML-DSA-65 |
| `time_otp` | Time-based OTP |
| `certificates` | ML-DSA certificate management (Rustls + AWS-LC) |
| `certificates-managed` | Managed certificate parsing and file-backed support |
| `string_safe` | URI encoding |
| `random` | Random number generation |
| `thread_send` | Thread-safe random (send-only) |
| `custom` | Custom random generators |
| `file` | File-based operations |

The `default` feature set enables std support, `product-os-random`, `product-os-async-executor`, and `chrono/clock`.

## Security migration

- Structured request, query and header tags use a new length-prefixed encoding. Deploy matching versions on both sides of a signing boundary.
- Supply a secret key when authenticating requests. An unkeyed hash provides no authenticity. Invalid keys produce an empty creation result and verification fails closed.
- JWT issuance sets `iss`, `sub`, `aud` and `jti` from the generator and arguments. Verification checks the configured issuer and default audience. Use `jwt_verify_auth_for_audience` for an explicit audience.
- Encrypted JWTs now carry their nonce in the token. The second return value is the signed JWT ID. Pass an empty nonce to verification for these tokens.
- TOTP now uses RFC 6238 HMAC-SHA-1 by default. Existing Blake2-based codes will change. Use `TimeOTP::try_totp_custom` for checked parameters and SHA-256 or SHA-512 selection. Secrets must contain at least 16 random bytes.
- `create_nonce` now returns a `Result`. With default features disabled, supply a secure RNG or enable `os-rng`.


## Overview

Cryptographic APIs for authentication, encryption, hashing, JWTs, and certificates. Feature flags select support for `std` and `no_std` targets.


## Features

Product OS Security provides a wide range of cryptographic operations:

### Authentication & Verification
- **Request Authentication** - Create and verify authenticated requests
- **JWT Tokens** - Generate, sign, encrypt, and verify JWT tokens with custom claims
- **Message Authentication** - Blake2 MAC and AWS-LC HMAC-SHA-256 verification

### Encryption
- **Symmetric Encryption** - XChaCha20-Poly1305 AEAD encryption
- **Key Encapsulation** - ML-KEM-768 for quantum shared-secret establishment

### #️⃣ Hashing
- **Blake2b Hashing** - Fast, secure hashing with salt support
- **Password Hashing** - Argon2 for secure password storage
- **Custom Hasher** - Blake2-based hasher for Rust collections

### ✍️ Digital Signatures
- **ML-DSA-65 Signatures** - Generate and verify quantum digital signatures
- **Key Generation** - Secure public/private key pair generation

### Key Management
- **Quantum Key Store** - ML-KEM-768 encapsulation and decapsulation

### Additional Features
- **Time-based OTP** - TOTP generation and verification
- **X.509 Certificates** - ML-DSA certificate management with Rustls and AWS-LC
- **URI Encoding** - Safe string encoding for URLs

### no_std Support

Most features work in `no_std` environments with `alloc`. The following require `std`:
- `jwt_encrypt_decrypt_std`
- `public_private_sign_verify`
- `certificates`

## Installation

Add to your `Cargo.toml`:

```toml
[dependencies]
product-os-security = "0.0.73"
```

Or use cargo:

```bash
cargo add product-os-security
```

## Quick Start

### Hashing

```rust
use product_os_security::create_hash;

let data = b"Hello, World!";
let hash = create_hash(data, None);
println!("Hash: {}", hex::encode(&hash));
```

### Password Hashing

```rust
use product_os_security::{password_hash, password_verify};

// Hash a password (requires "password_hash" and "thread_send" features)
let password = b"secure_password_123";
let hash = password_hash(
    password,
    // When using the "custom" feature (without "thread_send"),
    // also pass a crypto RNG: some_rng
).expect("Hashing failed");

// Verify password
let is_valid = password_verify(&hash, password);
assert!(is_valid);
```

### JWT Authentication

```rust
use product_os_security::{JWTGenerator, DefaultClaims};

let mut generator = JWTGenerator::new(
    None,
    None,
    "my-service".to_string(),
    3600, // 1 hour expiration
    "my-app".to_string(),
    32,
);

let secret = b"jwt-secret-key-minimum-32-bytes!!";
let (token, jti) = generator.jwt_auth(
    "user123".to_string(),
    None,
    None,
    None::<DefaultClaims>,
    None,
    secret,
    None,
).expect("JWT generation failed");

println!("JWT: {}", token);
```

### Symmetric Encryption

```rust
use product_os_security::{symmetric_encrypt, symmetric_decrypt};

let key = b"32-byte-encryption-key-xchacha!!";
let plaintext = b"Secret message";

// Encrypt
#[cfg(not(feature = "jwt_encrypt_decrypt_std"))]
let mut gen = None;

let (ciphertext, nonce) = symmetric_encrypt(
    key,
    plaintext,
    #[cfg(not(feature = "jwt_encrypt_decrypt_std"))]
    &mut gen
).expect("Encryption failed");

// Decrypt
let decrypted = symmetric_decrypt(key, &nonce, &ciphertext)
    .expect("Decryption failed");

assert_eq!(plaintext, decrypted.as_slice());
```

### Digital Signatures

```rust
use product_os_security::{
    generate_public_private_keys,
    get_public_key,
    private_key_sign,
    public_key_verify
};

// Generate key pair
let key_pair = generate_public_private_keys()
    .expect("Key generation failed");
let public_key = get_public_key(&key_pair)
    .expect("Failed to get public key");

// Sign message
let message = b"Important message";
let signature = private_key_sign(&key_pair, message)
    .expect("Signing failed");

// Verify signature
let is_valid = public_key_verify(&public_key, &signature, message)
    .expect("Verification failed");
assert!(is_valid);
```

### ML-KEM Key Encapsulation

```rust
use product_os_security::MlKemKeyStore;

// Alice creates session
let mut initiator = MlKemKeyStore::new();
let (session, encapsulation_key) = initiator.create_session().unwrap();

// Bob creates session
let mut responder = MlKemKeyStore::new();
let ciphertext = responder
    .encapsulate_key(&encapsulation_key, "initiator".to_string())
    .unwrap();

// Exchange public keys and generate shared secrets
initiator
    .decapsulate_key(&session, &ciphertext, "responder".to_string())
    .unwrap();
```

## Examples

See the [`examples/`](https://github.com/eremyjay/product-os/tree/main/product-os-security/examples) directory for complete, runnable examples:

- [`hash_example.rs`](https://github.com/eremyjay/product-os/blob/main/product-os-security/examples/hash_example.rs) - Blake2b hashing
- [`password_example.rs`](https://github.com/eremyjay/product-os/blob/main/product-os-security/examples/password_example.rs) - Argon2 password hashing
- [`jwt_example.rs`](https://github.com/eremyjay/product-os/blob/main/product-os-security/examples/jwt_example.rs) - JWT authentication
- [`encryption_example.rs`](https://github.com/eremyjay/product-os/blob/main/product-os-security/examples/encryption_example.rs) - Symmetric encryption
- [`signing_example.rs`](https://github.com/eremyjay/product-os/blob/main/product-os-security/examples/signing_example.rs) - ML-DSA-65 signatures
- [`key_exchange_example.rs`](https://github.com/eremyjay/product-os/blob/main/product-os-security/examples/key_exchange_example.rs) - ML-KEM-768 encapsulation

Run an example:

```bash
cargo run --release --example hash_example --features hash
cargo run --release --example jwt_example --features jwt_auth_verify
cargo run --release --example password_example --features password_hash,thread_send
```

## Documentation

Full API documentation is available at [docs.rs/product-os-security](https://docs.rs/product-os-security).

Build documentation locally:

```bash
cargo doc --no-deps --all-features --open
```

## Security Considerations

⚠️ **Important Security Notes:**

1. **Key Management** - Keep cryptographic keys secure and never commit them to version control
2. **Key Length** - Use minimum 32-byte keys for symmetric encryption
3. **Random Number Generation** - The library uses cryptographically secure RNGs
4. **Input Validation** - Always validate inputs before cryptographic operations
5. **Dependencies** - Keep dependencies updated for security patches
6. **Auditing** - Consider professional security audits for production use

### Cryptographic Primitives

This library uses well-established cryptographic primitives:

- **Blake2b** - Fast, secure hashing
- **Argon2** - Memory-hard password hashing
- **XChaCha20-Poly1305** - Authenticated encryption
- **ML-DSA-65** - Quantum digital signatures
- **ML-KEM-768** - Quantum key encapsulation
- **X25519MLKEM768** - TLS hybrid key exchange (default)
- **HMAC-SHA256** - JWT signing

## Performance

The library is optimized for both performance and security:

- **no_std compatible** - Works in embedded and resource-constrained environments
- **Zero-copy where possible** - Minimal allocations
- **Feature-gated** - Only compile what you need

## Testing

Run the crate checks from the repository root:

```bash
cargo test --release --manifest-path product-os-security/Cargo.toml
cargo check --release --manifest-path product-os-security/Cargo.toml
cargo doc --release --manifest-path product-os-security/Cargo.toml
```


## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
