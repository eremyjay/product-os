//! Error types for HTTP body operations.
//!
//! This module defines the [`BodyError`] enum which represents various errors
//! that can occur when working with HTTP bodies.

use alloc::string::String;
use thiserror::Error;

/// Errors that can occur when working with HTTP bodies.
///
/// This enum covers common failure scenarios when reading, converting, or
/// processing HTTP body data.
///
/// # Examples
///
/// ```rust
/// use product_os_http_body::BodyError;
///
/// let error = BodyError::Network(String::from("connection timeout"));
/// assert!(error.to_string().contains("network error"));
/// ```
#[derive(Debug, Error)]
pub enum BodyError {
    /// A network-related error occurred.
    ///
    /// This variant is used for errors that occur during network operations,
    /// such as connection failures, timeouts, or protocol errors.
    #[error("network error")]
    Network(String),

    /// An I/O error occurred.
    ///
    /// This variant wraps standard I/O errors that may occur when reading
    /// or writing body data.
    #[error("io error")]
    Io(#[from] std::io::Error),

    /// Unable to convert body data to bytes.
    ///
    /// This error occurs when a body cannot be converted to a `Bytes` type,
    /// typically because the body type doesn't support that operation.
    #[error("unable to convert to bytes")]
    DecodeToBytes(String),

    /// Unable to decode the body.
    ///
    /// This is a generic decoding error for cases where the body data
    /// cannot be properly decoded or parsed.
    #[error("unable to decode body")]
    Decode,

    /// An unknown or unclassified error occurred.
    ///
    /// This is a catch-all variant for errors that don't fit into other categories.
    #[error("unknown error")]
    Unknown,
}
