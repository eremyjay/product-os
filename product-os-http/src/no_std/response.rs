//! HTTP response parts (stub for `no_std`).

use super::{HeaderMap, StatusCode};

/// The non-body parts of an HTTP response.
#[derive(Debug)]
pub struct Parts {
    /// The response status code.
    pub status: StatusCode,
    /// The response headers.
    pub headers: HeaderMap,
}
