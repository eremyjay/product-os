//! Error types for ProductOS Request
//!
//! This module provides error types used throughout the library.

use alloc::string::String;

/// A client configuration that could not be applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigurationError {
    /// A default header is invalid.
    InvalidHeader,
    /// A supplied certificate is invalid.
    InvalidCertificate,
    /// No trusted roots could be loaded.
    NoTrustedRoots,
    /// The proxy address or credentials are invalid.
    InvalidProxy,
    /// The DNS pin is invalid or conflicts with a proxy configuration.
    InvalidDnsPin,
    /// A timeout cannot be represented safely.
    InvalidTimeout,
    /// The required TLS provider could not be configured.
    TlsProvider,
    /// The transport could not be built.
    ClientBuild,
}

/// An invalid request field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidRequestError {
    /// A header name is invalid.
    HeaderName,
    /// A header value is invalid.
    HeaderValue,
    /// A bearer token is invalid.
    BearerCredential,
    /// The backend cannot preserve raw request extensions.
    RawExtensions,
}

/// A redirect that could not be followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedirectError {
    /// The configured redirect limit was reached.
    LimitExceeded,
    /// The redirect destination is invalid.
    InvalidLocation,
    /// The redirect requires replaying a streaming body.
    BodyNotReplayable,
}

/// A failure involving an explicitly configured proxy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProxyError {
    /// The proxy could not be reached.
    Connection,
    /// The proxy rejected authentication.
    Authentication,
    /// Proxy connection or tunnel negotiation failed.
    Negotiation,
}

/// A response decoding failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// The body is not valid UTF-8.
    Text,
    /// The body is not valid JSON.
    Json,
}

/// A sanitized HTTP/3 transport failure.
#[cfg(feature = "http3")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Http3Error {
    /// The destination or configured route cannot use QUIC.
    UnsupportedRoute,
    /// The request conflicts with HTTP/3 field rules.
    InvalidRequest,
    /// The HTTP/3 connection or stream failed.
    Protocol,
}

/// A request serialization failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SerializationError {
    /// A form could not be serialized.
    Form,
    /// JSON could not be serialized.
    Json,
}

/// Error type for ProductOS Request operations
///
/// Represents errors that can occur during HTTP request operations.
#[cfg(any(feature = "request", feature = "request_std"))]
#[derive(Debug)]
pub enum ProductOSRequestError {
    /// An HTTP/3 transport operation failed.
    #[cfg(feature = "http3")]
    Http3(Http3Error),
    /// An error occurred with the given message
    Error(String),
    /// Client configuration failed before a request could be sent.
    Configuration(ConfigurationError),
    /// A request field is invalid.
    InvalidRequest(InvalidRequestError),
    /// The configured policy requires HTTPS.
    HttpsRequired,
    /// A redirect could not be followed.
    Redirect(RedirectError),
    /// Proxy connection or negotiation failed.
    Proxy(ProxyError),
    /// A direct connection could not be established.
    Connection,
    /// Response text or JSON could not be decoded.
    Decode(DecodeError),
    /// A request body could not be serialized.
    Serialization(SerializationError),
    /// Invalid URI provided
    InvalidUri(String),
    /// Request timed out
    Timeout(String),
    /// TLS/certificate error
    Tls(String),
    /// Response body could not be read or parsed
    BodyError(String),
    /// A typed failure while reading or decoding a response body.
    #[cfg(feature = "std_hyper")]
    BodyRead(product_os_http_body::BodyError),
    /// A buffered response exceeded the configured decoded-byte limit.
    ResponseTooLarge(usize),
}

#[cfg(any(feature = "request", feature = "request_std"))]
impl core::fmt::Display for ProductOSRequestError {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match &self {
            #[cfg(feature = "http3")]
            ProductOSRequestError::Http3(kind) => write!(f, "HTTP/3 failed: {kind:?}"),
            ProductOSRequestError::Error(m) => write!(f, "{}", m),
            ProductOSRequestError::Configuration(kind) => {
                write!(f, "Client configuration failed: {:?}", kind)
            }
            ProductOSRequestError::InvalidRequest(kind) => write!(f, "Invalid request: {:?}", kind),
            ProductOSRequestError::HttpsRequired => write!(f, "HTTPS required by client policy"),
            ProductOSRequestError::Redirect(kind) => write!(f, "Redirect failed: {:?}", kind),
            ProductOSRequestError::Proxy(kind) => write!(f, "Proxy failed: {:?}", kind),
            ProductOSRequestError::Connection => write!(f, "Connection failed"),
            ProductOSRequestError::Decode(kind) => {
                write!(f, "Response decoding failed: {:?}", kind)
            }
            ProductOSRequestError::Serialization(kind) => {
                write!(f, "Request serialization failed: {:?}", kind)
            }
            ProductOSRequestError::InvalidUri(m) => write!(f, "Invalid URI: {}", m),
            ProductOSRequestError::Timeout(m) => write!(f, "Request timeout: {}", m),
            ProductOSRequestError::Tls(m) => write!(f, "TLS error: {}", m),
            ProductOSRequestError::BodyError(m) => write!(f, "Body error: {}", m),
            #[cfg(feature = "std_hyper")]
            ProductOSRequestError::BodyRead(error) => write!(f, "Body error: {}", error),
            ProductOSRequestError::ResponseTooLarge(limit) => {
                write!(f, "Response exceeds buffered size limit of {} bytes", limit)
            }
        }
    }
}

#[cfg(feature = "std_base")]
impl std::error::Error for ProductOSRequestError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        #[cfg(feature = "std_hyper")]
        if let Self::BodyRead(error) = self {
            return Some(error);
        }
        None
    }
}

#[cfg(feature = "form")]
impl From<serde_urlencoded::ser::Error> for ProductOSRequestError {
    fn from(_: serde_urlencoded::ser::Error) -> Self {
        Self::Serialization(SerializationError::Form)
    }
}
