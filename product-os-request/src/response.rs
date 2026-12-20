//! HTTP response handling
//!
//! This module provides the `ProductOSResponse` type for handling HTTP responses.

use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};

#[cfg(any(feature = "response", feature = "response_std"))]
pub use product_os_http::{response::Parts, Response, StatusCode};

/// HTTP response wrapper
///
/// Wraps an HTTP response with additional metadata.
#[cfg(any(feature = "response", feature = "response_std"))]
pub struct ProductOSResponse<DRes: product_os_http_body::Body> {
    response_url: String,
    pub(crate) response_async: Option<Response<DRes>>,
}

#[cfg(any(feature = "response", feature = "response_std"))]
impl<DRes: product_os_http_body::Body> ProductOSResponse<DRes> {
    /// Create a new response from a body and URL
    ///
    /// Creates a response with default status (200 OK). Prefer `from_parts()`
    /// or `from_response()` to preserve actual HTTP status codes and headers.
    ///
    /// # Arguments
    ///
    /// * `body` - The response body
    /// * `url` - The final URL (after redirects)
    pub fn from_body(body: DRes, url: String) -> Self {
        Self {
            response_url: url,
            response_async: Some(Response::new(body)),
        }
    }

    /// Create a response from a full HTTP response object
    ///
    /// Preserves the status code, headers, and body from the original response.
    ///
    /// # Arguments
    ///
    /// * `response` - The full HTTP response
    /// * `url` - The final URL (after redirects)
    pub fn from_response(response: Response<DRes>, url: String) -> Self {
        Self {
            response_url: url,
            response_async: Some(response),
        }
    }

    /// Create a response from parts and body
    ///
    /// Allows constructing a response with specific status code, headers, and body.
    ///
    /// # Arguments
    ///
    /// * `parts` - Response parts (status, headers, etc.)
    /// * `body` - The response body
    /// * `url` - The final URL (after redirects)
    pub fn from_parts(parts: Parts, body: DRes, url: String) -> Self {
        Self {
            response_url: url,
            response_async: Some(Response::from_parts(parts, body)),
        }
    }

    /// Decompose the response into parts and body
    ///
    /// Returns `Some((Parts, Body))` if the response hasn't been consumed,
    /// or `None` if it has.
    pub fn try_parts(self) -> Option<(Parts, DRes)> {
        self.response_async.map(|r| r.into_parts())
    }

    /// Get the response status code as `StatusCode`
    ///
    /// Returns `None` if the response has been consumed.
    pub fn try_status(&self) -> Option<StatusCode> {
        self.response_async.as_ref().map(|r| r.status())
    }

    /// Get the response status code as u16
    ///
    /// Returns 0 if the response has been consumed.
    pub fn status_code(&self) -> u16 {
        self.try_status().map(|s| s.as_u16()).unwrap_or(0)
    }

    /// Borrow the complete header map, including repeated and non-text values.
    #[cfg(feature = "response_std")]
    pub fn try_headers(&self) -> Option<&product_os_http::HeaderMap> {
        self.response_async.as_ref().map(Response::headers)
    }

    /// Return the negotiated HTTP version.
    #[cfg(feature = "response_std")]
    pub fn try_version(&self) -> Option<product_os_http::Version> {
        self.response_async.as_ref().map(Response::version)
    }

    /// Borrow transport-provided response extensions.
    #[cfg(feature = "response_std")]
    pub fn try_extensions(&self) -> Option<&product_os_http::Extensions> {
        self.response_async.as_ref().map(Response::extensions)
    }

    /// Get all response headers as a map
    ///
    /// Returns `Some(BTreeMap)` of header names to header values, or `None`
    /// if the response has been consumed. Non-text values are skipped and
    /// repeated names are collapsed. Use `try_headers` for the complete map.
    #[allow(irrefutable_let_patterns)] // The alloc-only header value is always text.
    pub fn try_get_headers(&self) -> Option<BTreeMap<String, String>> {
        self.response_async.as_ref().map(|r| {
            let mut map = BTreeMap::new();
            for (name, value) in r.headers().iter() {
                if let Ok(v) = value.to_str() {
                    map.insert(name.to_string(), v.to_string());
                }
            }
            map
        })
    }

    /// Get the response URL (after redirects)
    pub fn response_url(&self) -> &str {
        &self.response_url
    }

    /// Extract the response body
    ///
    /// Consumes the response and returns the body if present.
    pub fn into_body(self) -> Option<DRes> {
        self.response_async.map(|response| response.into_body())
    }
}
