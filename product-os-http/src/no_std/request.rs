//! HTTP request parts (stub for `no_std`).

use super::{HeaderMap, Method, Uri};

/// The non-body parts of an HTTP request.
#[derive(Debug)]
pub struct Parts {
    /// The request method.
    pub method: Method,
    /// The request URI.
    pub uri: Uri,
    /// The request headers.
    pub headers: HeaderMap,
}
