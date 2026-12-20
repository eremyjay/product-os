//! Minimal HTTP type stubs for `no_std` environments.
//!
//! These types mirror the public API of the `http` crate so that downstream
//! crates can compile in `no_std` mode. Full functionality is only available
//! when the `std` feature (and the real `http` crate) is enabled.

use alloc::string::String;
use core::fmt;
use core::str::FromStr;

pub mod header;
pub mod method;
pub mod request;
pub mod response;
pub mod uri;

pub use header::{HeaderMap, HeaderName, HeaderValue};

// ---------------------------------------------------------------------------
// Method
// ---------------------------------------------------------------------------

/// HTTP method (stub for `no_std`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Method(&'static str);

impl Method {
    /// GET
    pub const GET: Method = Method("GET");
    /// POST
    pub const POST: Method = Method("POST");
    /// PUT
    pub const PUT: Method = Method("PUT");
    /// DELETE
    pub const DELETE: Method = Method("DELETE");
    /// PATCH
    pub const PATCH: Method = Method("PATCH");
    /// HEAD
    pub const HEAD: Method = Method("HEAD");
    /// OPTIONS
    pub const OPTIONS: Method = Method("OPTIONS");
    /// CONNECT
    pub const CONNECT: Method = Method("CONNECT");
    /// TRACE
    pub const TRACE: Method = Method("TRACE");

    /// Returns the method as a string slice.
    pub fn as_str(&self) -> &str {
        self.0
    }
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl FromStr for Method {
    type Err = crate::Infallible;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "GET" => Ok(Method::GET),
            "POST" => Ok(Method::POST),
            "PUT" => Ok(Method::PUT),
            "DELETE" => Ok(Method::DELETE),
            "PATCH" => Ok(Method::PATCH),
            "HEAD" => Ok(Method::HEAD),
            "OPTIONS" => Ok(Method::OPTIONS),
            "CONNECT" => Ok(Method::CONNECT),
            "TRACE" => Ok(Method::TRACE),
            _ => Ok(Method::GET),
        }
    }
}

// ---------------------------------------------------------------------------
// Uri
// ---------------------------------------------------------------------------

/// HTTP URI (stub for `no_std`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Uri(String);

impl Uri {
    /// Returns the URI as a string slice.
    pub fn path(&self) -> &str {
        &self.0
    }
}

impl Default for Uri {
    fn default() -> Self {
        Uri(String::from("/"))
    }
}

impl FromStr for Uri {
    type Err = crate::Infallible;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Uri(String::from(s)))
    }
}

impl From<&'static str> for Uri {
    fn from(s: &'static str) -> Self {
        Uri(String::from(s))
    }
}

impl From<String> for Uri {
    fn from(s: String) -> Self {
        Uri(s)
    }
}

impl fmt::Display for Uri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

// ---------------------------------------------------------------------------
// StatusCode
// ---------------------------------------------------------------------------

/// HTTP status code (stub for `no_std`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StatusCode(u16);

impl StatusCode {
    /// 200 OK
    pub const OK: StatusCode = StatusCode(200);
    /// 500 Internal Server Error
    pub const INTERNAL_SERVER_ERROR: StatusCode = StatusCode(500);

    /// Returns the `u16` value of this status code.
    pub fn as_u16(&self) -> u16 {
        self.0
    }
}

impl From<u16> for StatusCode {
    fn from(code: u16) -> Self {
        StatusCode(code)
    }
}

impl fmt::Display for StatusCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

// ---------------------------------------------------------------------------
// Request
// ---------------------------------------------------------------------------

/// HTTP request (stub for `no_std`).
#[derive(Debug)]
pub struct Request<T> {
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: T,
}

impl<T> Request<T> {
    /// Create a new request with the given body.
    pub fn new(body: T) -> Self {
        Request {
            method: Method::GET,
            uri: Uri::default(),
            headers: HeaderMap::new(),
            body,
        }
    }

    /// Returns a `RequestBuilder`.
    pub fn builder() -> RequestBuilder {
        RequestBuilder::new()
    }

    /// Returns a reference to the request body.
    pub fn body(&self) -> &T {
        &self.body
    }

    /// Returns a mutable reference to the request body.
    pub fn body_mut(&mut self) -> &mut T {
        &mut self.body
    }

    /// Consumes the request, returning just the body.
    pub fn into_body(self) -> T {
        self.body
    }

    /// Returns a reference to the request headers.
    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    /// Returns a mutable reference to the request headers.
    pub fn headers_mut(&mut self) -> &mut HeaderMap {
        &mut self.headers
    }

    /// Returns the request method.
    pub fn method(&self) -> &Method {
        &self.method
    }

    /// Returns the request URI.
    pub fn uri(&self) -> &Uri {
        &self.uri
    }

    /// Consumes the request, returning its parts and body.
    pub fn into_parts(self) -> (request::Parts, T) {
        let parts = request::Parts {
            method: self.method,
            uri: self.uri,
            headers: self.headers,
        };
        (parts, self.body)
    }
}

/// Builder for constructing `Request` values.
pub struct RequestBuilder {
    method: Method,
    uri: Uri,
    headers: HeaderMap,
}

impl RequestBuilder {
    fn new() -> Self {
        RequestBuilder {
            method: Method::GET,
            uri: Uri::default(),
            headers: HeaderMap::new(),
        }
    }

    /// Set the HTTP method.
    pub fn method(mut self, method: Method) -> Self {
        self.method = method;
        self
    }

    /// Set the URI.
    pub fn uri<U: Into<Uri>>(mut self, uri: U) -> Self {
        self.uri = uri.into();
        self
    }

    /// Append a header.
    pub fn header<K: Into<HeaderName>, V: Into<HeaderValue>>(mut self, key: K, val: V) -> Self {
        self.headers.insert(key.into(), val.into());
        self
    }

    /// Build the request with the given body.
    pub fn body<T>(self, body: T) -> Result<Request<T>, crate::Infallible> {
        Ok(Request {
            method: self.method,
            uri: self.uri,
            headers: self.headers,
            body,
        })
    }
}

// ---------------------------------------------------------------------------
// Response
// ---------------------------------------------------------------------------

/// HTTP response (stub for `no_std`).
#[derive(Debug)]
pub struct Response<T> {
    status: StatusCode,
    headers: HeaderMap,
    body: T,
}

impl<T> Response<T> {
    /// Create a response from its status, headers, and body.
    pub fn from_parts(parts: response::Parts, body: T) -> Self {
        Self {
            status: parts.status,
            headers: parts.headers,
            body,
        }
    }

    /// Create a new response with the given body and status 200.
    pub fn new(body: T) -> Self {
        Response {
            status: StatusCode::OK,
            headers: HeaderMap::new(),
            body,
        }
    }

    /// Returns a `ResponseBuilder`.
    pub fn builder() -> ResponseBuilder {
        ResponseBuilder::new()
    }

    /// Returns a reference to the response body.
    pub fn body(&self) -> &T {
        &self.body
    }

    /// Returns a mutable reference to the response body.
    pub fn body_mut(&mut self) -> &mut T {
        &mut self.body
    }

    /// Consumes the response, returning just the body.
    pub fn into_body(self) -> T {
        self.body
    }

    /// Returns the response status code.
    pub fn status(&self) -> StatusCode {
        self.status
    }

    /// Returns a reference to the response headers.
    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    /// Returns a mutable reference to the response headers.
    pub fn headers_mut(&mut self) -> &mut HeaderMap {
        &mut self.headers
    }

    /// Consumes the response, returning its parts and body.
    pub fn into_parts(self) -> (response::Parts, T) {
        let parts = response::Parts {
            status: self.status,
            headers: self.headers,
        };
        (parts, self.body)
    }
}

#[cfg(test)]
mod response_parts_tests {
    use super::{response, HeaderMap, HeaderName, HeaderValue, Response, StatusCode};

    #[test]
    fn response_from_parts_preserves_headers_and_status() {
        let mut headers = HeaderMap::new();
        headers.append(
            HeaderName::from_static("x-test"),
            HeaderValue::from_static("one"),
        );
        headers.append(
            HeaderName::from_static("x-test"),
            HeaderValue::from_static("two"),
        );
        let response = Response::from_parts(
            response::Parts {
                status: StatusCode::from(201),
                headers,
            },
            42,
        );
        assert_eq!(response.status().as_u16(), 201);
        assert_eq!(response.headers().len(), 2);
        assert_eq!(response.into_body(), 42);
    }
}

/// Builder for constructing `Response` values.
pub struct ResponseBuilder {
    status: StatusCode,
    headers: HeaderMap,
}

impl ResponseBuilder {
    fn new() -> Self {
        ResponseBuilder {
            status: StatusCode::OK,
            headers: HeaderMap::new(),
        }
    }

    /// Set the status code.
    pub fn status<S: Into<StatusCode>>(mut self, status: S) -> Self {
        self.status = status.into();
        self
    }

    /// Append a header.
    pub fn header<K: Into<HeaderName>, V: Into<HeaderValue>>(mut self, key: K, val: V) -> Self {
        self.headers.insert(key.into(), val.into());
        self
    }

    /// Build the response with the given body.
    pub fn body<T>(self, body: T) -> Result<Response<T>, crate::Infallible> {
        Ok(Response {
            status: self.status,
            headers: self.headers,
            body,
        })
    }
}
