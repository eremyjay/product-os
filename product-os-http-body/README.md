# Product OS : Http Body

[![Crates.io](https://img.shields.io/crates/v/product-os-http-body)](https://crates.io/crates/product-os-http-body)
[![Documentation](https://docs.rs/product-os-http-body/badge.svg)](https://docs.rs/product-os-http-body)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-http-body)

HTTP body types and streaming adapters based on `http-body` and `http-body-util` for `std` and `no_std` targets.

## Feature Flags

| Feature | Description | Dependencies |
|---------|-------------|--------------|
| `std` (default) | Standard library support | Enables `http-body`, `http-body-util` |
| `stream` | Streaming body support | Requires `std`, adds `tokio`, `hyper`, `tokio-util` |
| `axum` | Axum framework integration | Requires `std`, adds `axum-core` |
| `box_body` | Boxed body types | Requires `std` |
| `incoming` | Hyper incoming bodies | Requires `stream` |


## Installation

```toml
[dependencies]
product-os-http-body = "0.0.27"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-http-body](https://docs.rs/product-os-http-body).




## Features

- **`std`** (default): Enables standard library support and re-exports `http-body` and `http-body-util`
- **`stream`**: Enables streaming body support with `tokio` and `hyper`
- **`axum`**: Provides integration with the Axum web framework  
- **`box_body`**: Enables boxed body types for type erasure
- **`incoming`**: Supports `hyper::body::Incoming` body type

## Installation

Use the Rust crate package manager [cargo](https://www.rust-lang.org/tools/install) to install Product OS : Http Body.

```bash
cargo add product-os-http-body
```

or add Product OS : Http Body to your `Cargo.toml` `[dependencies]` section:

```toml
product-os-http-body = "0.0.27"
```

### For `no_std` environments

```toml
[dependencies]
product-os-http-body = { version = "0.0.27", default-features = false }
```

This provides core body types (`Frame`, `Full`, `Empty`, `Collected`, etc.) without requiring the standard library.

## Usage Examples

### Basic Usage (std)

```rust
use product-os-http-body::{BodyBytes, Bytes};

// Create a body from bytes
let body = BodyBytes::new(Bytes::from("Hello, World!"));

// Create an empty body
let empty = BodyBytes::empty();

// Create from string types
let body_from_str = BodyBytes::from("string slice");
let body_from_string = BodyBytes::from(String::from("owned string"));

// Create from byte slices
let body_from_bytes = BodyBytes::from(&b"byte slice"[..]);
```

### Streaming Bodies

```rust
use product-os-http-body::{BodyBytes, Bytes};
use futures_util::stream;

let chunks = vec![
    Bytes::from("chunk1"),
    Bytes::from("chunk2"),
    Bytes::from("chunk3"),
];

let stream = stream::iter(chunks.into_iter().map(Ok::<_, std::io::Error>));
let body = BodyBytes::new_stream(stream);
```

### Converting Bodies to Bytes

```rust
use product_os_http_body::BodyBytes;

# tokio_test::block_on(async {
let body = BodyBytes::from("response data");
let bytes = body.convert_to_bytes().await.unwrap();
assert_eq!(bytes, "response data");
# });
```

### Working with HTTP Requests and Responses

```rust
use product_os_http_body::{BodyBytes, Bytes};
use product_os_http::{Request, Response};

// Create a request with a body
let request = Request::builder()
    .method("POST")
    .body(BodyBytes::new(Bytes::from("request body")))
    .unwrap();

// Create a response with a body  
let response = Response::builder()
    .status(200)
    .body(BodyBytes::new(Bytes::from("response body")))
    .unwrap();
```

### no_std Usage

```rust
use product_os_http_body::{Frame, Full, Empty, Bytes};

// Create a full body
let full = Full::new(Bytes::from("data"));

// Create an empty body
let empty = Empty::<Bytes>::new();

// Work with frames
let frame = Frame::data(Bytes::from("frame data"));
assert!(frame.is_data());
```

### Integration with Axum

With the `axum` feature enabled:

```rust
use product_os_http_body::{BodyBytes, Bytes};
use axum_core::response::IntoResponse;

fn handler() -> impl IntoResponse {
    BodyBytes::new(Bytes::from("Hello from Axum!"))
}
```

## API Compatibility

This crate maintains API compatibility with `http-body` and `http-body-util` when the `std` feature is enabled. You can use it as a drop-in replacement while gaining additional `no_std` support.

## Testing

Run tests with all features:

```bash
cargo test --release --all-features
```

Run tests with only default features:

```bash
cargo test --release
```

Run tests in no_std mode:

```bash
cargo test --release --no-default-features
```

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```
