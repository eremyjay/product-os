//! # Product OS : HTTP
//!
//! A `no_std` compatible HTTP types library that provides HTTP primitives
//! for the Product OS ecosystem. Re-exports the `http` crate in std environments
//! and provides minimal implementations for `no_std`.
//!
//! ## Features
//!
//! - **`no_std` Support**: Works in `no_std` environments with alloc
//! - **Standard Library Mode**: Re-exports the full `http` crate when `std` feature is enabled
//! - **Error Handling Traits**: Provides `ErrorSendSync` trait for async-compatible errors
//!
//! ## Feature Flags
//!
//! - `std` - Standard library support (default). Re-exports the `http` crate.
//! - When `std` is disabled, provides minimal HTTP type implementations.
//!
//! ## Usage
//!
//! ### With Standard Library (default)
//!
//! ```rust
//! use product_os_http::{Request, Response, StatusCode, Method};
//!
//! // All types from the `http` crate are available
//! let request = Request::builder()
//!     .method(Method::GET)
//!     .uri("https://example.com")
//!     .body(())
//!     .unwrap();
//!
//! let status = StatusCode::OK;
//! ```
//!
//! ### In `no_std` Environment
//!
//! ```toml
//! [dependencies]
//! product-os-http = { version = "0.0.10", default-features = false }
//! ```
//!
//! ## Error Handling
//!
//! The [`ErrorSendSync`] trait is provided for errors that need to be both
//! `Send` and `Sync`, which is required for many async contexts.

#![no_std]
#![warn(missing_docs)]
#![warn(clippy::all)]

#[cfg(not(feature = "std"))]
extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

#[cfg(not(feature = "std"))]
mod no_std;

#[cfg(not(feature = "std"))]
pub use crate::no_std::*;

#[cfg(feature = "std")]
pub use http::*;

pub use core::convert::Infallible;

/// A marker trait for error types that are both `Send` and `Sync`.
///
/// This trait is useful for error types that need to be used in async contexts
/// where errors may be sent across thread boundaries.
///
/// # Examples
///
/// ```rust
/// use product_os_http::ErrorSendSync;
/// use core::convert::Infallible;
///
/// fn requires_send_sync_error<E: ErrorSendSync>() {}
///
/// // Infallible implements ErrorSendSync
/// requires_send_sync_error::<Infallible>();
/// ```
pub trait ErrorSendSync: Send + Sync {}

impl ErrorSendSync for Infallible {}
