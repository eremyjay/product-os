//! # Product OS : Http Body
//!
//! HTTP body types for `std` and `no_std` targets.
//!
//! This crate is a derivative of the [`http-body`](https://docs.rs/http-body) and
//! [`http-body-util`](https://docs.rs/http-body-util) crates, restructured to provide
//! support for `no_std` targets with `alloc`.
//!
//! ## Features
//!
//! - **`std`** (default): Enables standard library support and re-exports `http-body` and `http-body-util`
//! - **`stream`**: Enables streaming body support with `tokio` and `hyper`
//! - **`axum`**: Provides integration with the Axum web framework
//! - **`box_body`**: Enables boxed body types for type erasure
//! - **`incoming`**: Supports `hyper::body::Incoming` body type
//!
//! ## no_std Support
//!
//! When used without default features, this crate works in `no_std` environments with `alloc`:
//!
//! ```toml
//! [dependencies]
//! product-os-http-body = { version = "0.0.25", default-features = false }
//! ```
//!
//! In `no_std` mode, you get access to core body types like `Frame`, `Full`, `Empty`,
//! `Collected`, and utilities for working with HTTP bodies without requiring the standard library.
//!
//! ## Examples
//!
//! ### Basic Usage with `std`
//!
//! ```rust
//! use product_os_http_body::{BodyBytes, Bytes};
//!
//! // Create a body from bytes
//! let body = BodyBytes::new(Bytes::from("Hello, World!"));
//!
//! // Create an empty body
//! let empty = BodyBytes::empty();
//! ```
//!
//! ### Streaming Bodies
//!
//! ```rust,ignore
//! #[cfg(feature = "stream")]
//! use product_os_http_body::{BodyBytes, Bytes};
//! use futures_util::stream;
//!
//! let chunks = vec![
//!     Bytes::from("chunk1"),
//!     Bytes::from("chunk2"),
//! ];
//!
//! let stream = stream::iter(chunks.into_iter().map(Ok::<_, std::io::Error>));
//! let body = BodyBytes::new_stream(stream);
//! ```
//!
//! ### no_std Usage
//!
//! ```rust
//! # #![allow(unused)]
//! # // This is a conceptual example - in practice you'd use this in a no_std environment
//! use product_os_http_body::{Frame, Full, Empty, Bytes};
//!
//! // Create a full body
//! let full = Full::new(Bytes::from("data"));
//!
//! // Create an empty body
//! let empty = Empty::<Bytes>::new();
//!
//! // Work with frames
//! let frame = Frame::data(Bytes::from("frame data"));
//! ```
//!
//! ## Conversions
//!
//! Use the `From` implementations to construct bodies:
//!
//! ```rust
//! use product_os_http_body::BodyBytes;
//!
//! // From string types
//! let body1 = BodyBytes::from("string slice");
//! let body2 = BodyBytes::from(String::from("owned string"));
//!
//! // From byte types
//! let body3 = BodyBytes::from(&b"byte slice"[..]);
//! ```

#![no_std]

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

#[cfg(not(feature = "std"))]
mod no_std;

#[cfg(not(feature = "std"))]
pub use crate::no_std::*;

#[cfg(feature = "std")]
pub use http_body::*;

#[cfg(feature = "std")]
pub use http_body_util::*;

#[cfg(feature = "std")]
mod body_bytes;
#[cfg(feature = "std")]
mod data_stream;
#[cfg(feature = "std")]
mod error;

#[cfg(feature = "std")]
pub use body_bytes::BodyBytes;
pub use bytes::Bytes;
#[cfg(feature = "std")]
pub use error::BodyError;
