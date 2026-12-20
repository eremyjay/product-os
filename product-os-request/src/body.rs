//! Body type specification for requests
//!
//! This module provides types for specifying the body content type.

/// Request body content type
///
/// Specifies the format of the request body.
#[cfg(any(feature = "request", feature = "request_std"))]
pub enum BodyType {
    /// JSON content type (application/json)
    Json,
    /// Form-encoded content type (application/x-www-form-urlencoded)
    Form,
}
