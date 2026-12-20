//! Asynchronous HTTP requests using Hyper, Tokio and Rustls.
//!
//! No features are enabled by default. Enable `http_client` for the managed
//! request builder, or `std_hyper` for the lower-level transport API.
//! The `request` and `response` features also provide alloc-only types
//! without a network transport.
//!
//! The lower-level requester requires HTTPS by default. The managed
//! `HttpClient` permits HTTP unless `https_only(true)` is selected.
//! Both default to the strict quantum TLS profile from
//! `product-os-security`. Select `TlsProfile::PublicCa` for hybrid key
//! exchange with conventional public CA authentication, or explicitly enable
//! `classical_tls` and select `TlsProfile::Classical` when needed.
//!
//! Clients reuse connection pools. Configure deadlines, trust roots, redirects
//! and explicit proxies with the requester or client builder. System proxy
//! resolution is opt-in through `system_proxy` and returns redirects for
//! explicit handling. Optional `hyper_cookies` and `hyper_compression`
//! enable cookie storage and incremental gzip/Brotli decoding. The optional
//! `websocket` feature provides a dedicated WS/WSS client. Enable `sse` for
//! incremental server-sent events and optional GET subscriptions.
//!
//! Streaming bodies retain the request deadline until consumed or dropped.
//! The managed builder offers `no_timeout()` for long-lived responses.
//! `distributed-tracing` enables spans and opt-in, origin-scoped propagation.
//! See the crate README for examples, defaults and migration guidance.
//!
//! `ProductOSRequestClient` is an alias for `ProductOSHyperClient`.

#![no_std]
#![warn(missing_docs)]
#![warn(clippy::unwrap_used)]
#![warn(clippy::expect_used)]
#![warn(clippy::panic)]
#![warn(clippy::todo)]
#![warn(clippy::unimplemented)]

extern crate alloc;

#[cfg(feature = "form")]
pub use serde_urlencoded::ser::Error as FormEncodingError;

#[cfg(feature = "std_base")]
extern crate std;

#[cfg(feature = "std_hyper")]
mod encode;

#[cfg(feature = "std_hyper")]
mod validation;

#[cfg(feature = "std_hyper")]
mod response_body;

/// Convenience HTTP client built on the managed Hyper transport.
#[cfg(feature = "http_client")]
pub mod http_client;

/// Synchronous access to the managed HTTP client on a dedicated Tokio runtime.
#[cfg(feature = "blocking_client")]
pub mod blocking_client;

#[cfg(feature = "hyper_cookies")]
mod cookies;

// Module declarations
#[cfg(any(feature = "method", feature = "method_std"))]
mod method;

#[cfg(any(feature = "request", feature = "request_std"))]
mod protocol;

#[cfg(any(feature = "request", feature = "request_std"))]
mod policy;

#[cfg(any(feature = "request", feature = "request_std"))]
mod error;

#[cfg(any(feature = "request", feature = "request_std"))]
mod body;

#[cfg(any(feature = "request", feature = "request_std"))]
mod request;

#[cfg(any(feature = "response", feature = "response_std"))]
mod response;

#[cfg(any(feature = "request", feature = "request_std"))]
mod requester;

#[cfg(any(feature = "request", feature = "request_std"))]
mod client;
#[cfg(feature = "sse")]
pub mod sse;
#[cfg(feature = "std_hyper")]
mod tls_config;
#[cfg(feature = "distributed-tracing")]
mod trace_propagation;
#[cfg(feature = "websocket")]
pub mod websocket;
#[cfg(feature = "distributed-tracing")]
pub use trace_propagation::TracePropagation;

#[cfg(any(feature = "request", feature = "request_std"))]
pub mod events;

// Re-exports from modules

#[cfg(any(feature = "method", feature = "method_std"))]
pub use method::{HttpMethod, Method};

#[cfg(any(feature = "request", feature = "request_std"))]
pub use protocol::{Protocol, Proxy};

#[cfg(any(feature = "request", feature = "request_std"))]
pub use policy::RedirectPolicy;

#[cfg(any(feature = "request", feature = "request_std"))]
pub use error::{
    ConfigurationError, DecodeError, InvalidRequestError, ProductOSRequestError, ProxyError,
    RedirectError, SerializationError,
};

#[cfg(any(feature = "request", feature = "request_std"))]
pub use body::BodyType;

#[cfg(any(feature = "request", feature = "request_std"))]
pub use request::ProductOSRequest;

#[cfg(any(feature = "response", feature = "response_std"))]
pub use response::ProductOSResponse;

#[cfg(any(feature = "request", feature = "request_std"))]
pub use requester::ProductOSRequester;

#[cfg(feature = "std_hyper")]
pub use requester::TlsProfile;

#[cfg(feature = "http3")]
pub use error::Http3Error;
#[cfg(feature = "http3")]
pub use requester::{Http3ProxyMode, HttpTransportPolicy};

#[cfg(feature = "std_hyper")]
mod tls_info;
#[cfg(feature = "std_hyper")]
mod trailers;
#[cfg(feature = "std_hyper")]
pub use tls_info::TlsInfo;
#[cfg(feature = "std_hyper")]
pub use trailers::ResponseTrailers;

#[cfg(any(feature = "request", feature = "request_std"))]
pub use client::ProductOSClient;

// Concrete client exports
#[cfg(all(feature = "request_std", feature = "std_hyper"))]
pub use client::ProductOSHyperClient;

// Standard client alias.
#[cfg(all(feature = "request_std", feature = "std_hyper"))]
pub use client::ProductOSRequestClient;

// Re-export HTTP types from dependencies
#[cfg(any(
    feature = "request",
    feature = "response",
    feature = "request_std",
    feature = "response_std"
))]
pub use product_os_http::{
    header::{HeaderMap, HeaderName, HeaderValue},
    response::Parts,
    Request, Response, StatusCode,
};

#[cfg(any(feature = "request_std", feature = "response_std"))]
pub use product_os_http::Version;

#[cfg(any(
    feature = "uri",
    feature = "request",
    feature = "response",
    feature = "request_std",
    feature = "response_std"
))]
pub use product_os_http::Uri;

#[cfg(any(
    feature = "request",
    feature = "response",
    feature = "request_std",
    feature = "response_std"
))]
pub use product_os_http_body::*;

// Compile the README examples with the managed client features in doctests.
#[cfg(all(doctest, feature = "http_client"))]
#[doc = include_str!("../README.md")]
mod readme_examples {}
