//! # Product OS Router
//!
//! HTTP, HTTPS, WebSocket and SSE routing through a shared API with selectable
//! Flow or [Axum](https://github.com/tokio-rs/axum) backends and
//! [Tower](https://github.com/tower-rs/tower) integration.
//!
//! ## Features
//!
//! - **Routing**: Chainable route definitions
//! - **HTTP Methods**: Support for GET, POST, PUT, PATCH, DELETE, and more
//! - **State Management**: Both stateful and stateless routing options
//! - **WebSockets**: Built-in WebSocket support (with `ws` feature)
//! - **Server-Sent Events**: SSE support (with `sse` feature)
//! - **CORS**: Cross-Origin Resource Sharing support (with `cors` feature)
//! - **Pathway middleware contracts**: Shared HTTP middleware types (with `pathway-middleware`)
//! - **Tower middleware adapters**: Tower integration for Pathway contracts (with `tower-middleware`)
//! - **Default Headers**: Apply default headers to all responses
//! - **Protocol Upgrade**: HTTP to HTTPS automatic redirection
//! - **Path Parameters**: Express-style path parameter syntax (`:param`, `*wildcard`)
//! - **no_std Support**: Can be used in no_std environments with alloc
//!
//! ## Quick Start
//!
//! ```rust
//! #[cfg(feature = "pathway")]
//! use product_os_router::{
//!     pathway::{RequestContext, Service},
//!     shared::{Body, Request},
//!     ProductOSRouter,
//! };
//!
//! #[cfg(feature = "pathway")]
//! async fn hello_world() -> &'static str {
//!     "Hello, World!"
//! }
//!
//! #[cfg(feature = "pathway")]
//! # async fn example() {
//! let mut router = ProductOSRouter::new();
//! router.add_get_no_state("/", hello_world);
//!
//! let mut request = Request::new(Body::empty());
//! *request.uri_mut() = "/".parse().unwrap();
//! let response = router.execute(request, &RequestContext::new()).await.unwrap();
//! assert!(response.status().is_success());
//! # }
//! ```
//!
//! ## Path Parameter Syntax
//!
//! The router accepts Express-style parameters and adapts them to the selected backend:
//! - `:param` becomes `{param}` (single segment)
//! - `*wildcard` becomes `{wildcard}` (catch-all)
//!
//! ```rust
//! # use product_os_router::ProductOSRouter;
//! # use product_os_router::shared::Path;
//! async fn user_handler(Path(id): Path<u32>) -> String {
//!     format!("User ID: {}", id)
//! }
//!
//! # async fn example() {
//! let mut router = ProductOSRouter::new();
//! router.add_get_no_state("/users/:id", user_handler);
//! # }
//! ```
//!
//! ## With State
//!
//! ```rust
//! # use product_os_router::ProductOSRouter;
//! # use product_os_router::shared::State;
//! #[derive(Clone)]
//! struct AppState {
//!     counter: u32,
//! }
//!
//! async fn handler(State(state): State<AppState>) -> String {
//!     format!("Counter: {}", state.counter)
//! }
//!
//! # async fn example() {
//! let state = AppState { counter: 0 };
//! let mut router = ProductOSRouter::new_with_state(state);
//! router.add_get("/", handler);
//! # }
//! ```
//!
//! ## Feature Flags
//!
//! - `default`: Includes `framework-flow`, `pathway-service`, and `std`
//! - `framework-flow`: Flow framework selection
//! - `framework-axum`: Axum framework selection
//! - `pathway-service`: Select Pathway service execution for Flow
//! - `tower-service`: Select Tower service execution for Flow
//! - `tower-compat`: Add Tower compatibility APIs at the service boundary
//! - `std`: Standard library support
//! - `core`: Core routing functionality
//! - `ws`: WebSocket support
//! - `sse`: Server-Sent Events support
//! - `cors`, `compression`, `csrf`: Pathway HTTP wrappers for Flow
//! - `tower-cors`, `tower-compression`, `tower-csrf`: Tower-backed HTTP integrations
//! - `pathway-middleware`: Pathway HTTP middleware contracts
//! - `tower-middleware`: Tower adapters for Pathway middleware contracts
//! - `perf-portable`, `perf-native`: Pathway performance server dispatch
//! - `tower-perf-portable`, `tower-perf-native`: Tower performance server dispatch
//! - `debug`: Debug handler macros

#![no_std]
extern crate no_std_compat as std;

/// Native service and wrapper primitives used by the optional Pathway APIs.
#[cfg(feature = "pathway")]
pub use product_os_pathway as pathway;

use std::prelude::v1::*;

// ============================================================================
// Compile-Time Feature Validation
// ============================================================================

// Ensure exactly one framework is enabled.
#[cfg(not(any(feature = "framework-axum", feature = "framework-flow")))]
compile_error!("Enable exactly one framework feature: 'framework-flow' or 'framework-axum'");

// Framework selections are mutually exclusive.
#[cfg(all(feature = "framework-axum", feature = "framework-flow"))]
compile_error!("Choose either 'framework-flow' or 'framework-axum', not both");

#[cfg(all(
    feature = "framework-flow",
    not(any(feature = "pathway-service", feature = "tower-service"))
))]
compile_error!("Select either 'pathway-service' or 'tower-service' with 'framework-flow'");

#[cfg(all(
    feature = "framework-flow",
    feature = "pathway-service",
    feature = "tower-service"
))]
compile_error!("Choose either 'pathway-service' or 'tower-service' with 'framework-flow'");

#[cfg(all(
    feature = "framework-axum",
    any(feature = "pathway-service", feature = "tower-service")
))]
compile_error!("'pathway-service' and 'tower-service' select Flow services; use them only with 'framework-flow'");

#[cfg(all(feature = "pathway", feature = "tower-compat"))]
compile_error!("Pathway APIs cannot be enabled with Tower compatibility; select a Pathway or Tower-backed profile");

// ============================================================================
// Module Imports
// ============================================================================

#[cfg(all(feature = "tower-csrf", feature = "framework-axum"))]
mod csrf;
#[cfg(all(feature = "tower-csrf", feature = "framework-axum"))]
pub use csrf::{CsrfConfig, CsrfError, CsrfToken, CsrfWrapper, Key as CsrfKey};
#[cfg(all(
    any(feature = "csrf", feature = "tower-csrf"),
    feature = "framework-flow",
    not(feature = "framework-axum")
))]
pub use product_os_flow::{CsrfConfig, CsrfError, CsrfKey, CsrfToken, CsrfWrapper};
#[cfg(all(
    any(feature = "csrf", feature = "tower-csrf"),
    feature = "framework-flow",
    not(feature = "framework-axum")
))]
mod csrf_bridge;

#[cfg(all(feature = "compression", feature = "framework-flow"))]
pub use product_os_flow::flow_impl::middleware::compression::{
    CompressionConfig, CompressionWrapper,
};
#[cfg(all(feature = "tower-compression", feature = "framework-flow"))]
pub use product_os_flow::flow_impl::middleware::compression::{
    TowerCompressionConfig, TowerCompressionLayer,
};
#[cfg(all(feature = "cors", feature = "framework-flow"))]
pub use product_os_flow::{CorsConfig, CorsWrapper};

#[cfg(all(feature = "tower-cors", feature = "framework-axum"))]
mod cors;
mod route_path;

/// Portable HTTP, handler and service contracts.
#[cfg(feature = "core")]
pub mod shared;
pub use shared::RequestMethod;

// Native imports are private unless the legacy API is explicitly requested.
#[allow(unused_macros)]
macro_rules! native_use {
    ($($path:tt)*) => {
        #[cfg(feature = "legacy-api")]
        #[allow(hidden_glob_reexports)]
        pub use $($path)*;
        #[cfg(not(feature = "legacy-api"))]
        #[allow(hidden_glob_reexports, unused_imports)]
        use $($path)*;
    };
}

// Conditional module imports based on feature flags
#[cfg(feature = "framework-axum")]
mod axum_impl;

#[cfg(feature = "distributed-tracing")]
mod distributed_tracing;

#[cfg(all(feature = "distributed-tracing", feature = "framework-flow"))]
pub use product_os_flow::IngressSpanOwned;
/// Marks a request whose server span is owned by an outer HTTP boundary.
/// Insert this into request extensions before dispatching to a Product OS router.
#[cfg(all(feature = "distributed-tracing", feature = "framework-axum"))]
pub use product_os_log_trace::IngressSpanOwned;

#[cfg(any(feature = "framework-flow", feature = "framework-axum"))]
pub mod events;
#[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
use product_os_flow::flow_impl;

// BTreeMap needed by both frameworks
#[cfg(any(
    feature = "framework-axum",
    all(feature = "framework-flow", not(feature = "framework-axum"))
))]
use std::collections::BTreeMap;

#[cfg(any(feature = "framework-axum", feature = "core"))]
pub use product_os_http::{
    header::{HeaderMap, HeaderName, HeaderValue},
    request::Parts as RequestParts,
    response::Parts as ResponseParts,
    Request, Response, StatusCode,
};

#[cfg(feature = "core")]
pub use product_os_http_body::{BodyBytes, Bytes};

#[cfg(feature = "tower-middleware")]
#[allow(hidden_glob_reexports)]
// Axum's root Body intentionally shadows the body crate's Body trait.
pub use product_os_http_body::*;

#[cfg(feature = "framework-axum")]
native_use!(axum::{
    body::{Body, HttpBody},
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        ConnectInfo, FromRef, FromRequest, FromRequestParts, Path, Query, State,
    },
    handler::Handler,
    http::Uri,
    middleware::{from_fn, from_fn_with_state, Next},
    response::{IntoResponse, Redirect},
    routing::{any, delete, get, head, options, patch, post, put, trace, MethodRouter},
    BoxError, Form, Json, Router,
});

#[cfg(all(feature = "sse", feature = "framework-axum"))]
native_use!(axum::response::sse::{Event, KeepAlive, Sse});

#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(any())
))]
pub use flow_impl::from_fn::{from_fn, from_fn_with_state, Next};
#[cfg(all(any(), not(feature = "framework-axum")))]
native_use!(axum::middleware::{from_fn, from_fn_with_state, Next});

// When only Flow is enabled (without axum compat), re-export Flow-native types.
#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(feature = "framework-axum"),
    not(any())
))]
pub use flow_impl::core::body::Body;
#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(any())
))]
pub use flow_impl::core::response::Redirect;
#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(feature = "framework-axum"),
    not(any())
))]
pub use flow_impl::core::Handler;
#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(feature = "framework-axum"),
    not(any())
))]
pub use flow_impl::core::{FromRequest, FromRequestParts, IntoResponse};
#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(feature = "framework-axum"),
    not(any())
))]
pub use flow_impl::extractors::form::StreamingForm as Form;
#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(feature = "framework-axum"),
    not(any())
))]
pub use flow_impl::extractors::json::StreamingJson as Json;
#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(feature = "framework-axum"),
    not(any())
))]
pub use flow_impl::extractors::path::Path;
#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(feature = "framework-axum"),
    not(any())
))]
pub use flow_impl::extractors::query::Query;
#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(any())
))]
pub use flow_impl::extractors::state::FromRef;
#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(feature = "framework-axum"),
    not(any())
))]
pub use flow_impl::extractors::state::State;
#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(feature = "framework-axum"),
    not(any())
))]
pub use flow_impl::router::NextService;
#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(feature = "framework-axum"),
    not(any())
))]
pub use product_os_http::uri::Uri;
#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(feature = "framework-axum"),
    not(any())
))]
pub use product_os_http_body::Body as HttpBody;

#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(feature = "framework-axum"),
    not(any())
))]
pub type BoxError = std::boxed::Box<dyn core::error::Error + Send + Sync>;

#[cfg(all(
    feature = "sse",
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(feature = "framework-axum"),
    not(any())
))]
pub use flow_impl::sse::{Event, KeepAlive, Sse};

#[cfg(all(
    feature = "ws",
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(feature = "framework-axum"),
    not(any())
))]
pub use flow_impl::ws::{Message, WebSocket, WebSocketUpgrade};

#[cfg(any(feature = "framework-axum", feature = "core"))]
pub use product_os_http::uri::Scheme;

#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(any())
))]
pub use flow_impl::method_router::{
    any, delete, get, head, options, patch, post, put, trace, MethodRouter,
};

#[cfg(all(feature = "debug", any(feature = "framework-axum", any())))]
native_use!(axum_macros::debug_handler);

#[cfg(feature = "tower-compat")]
pub use tower::{
    make::future::SharedFuture, make::AsService, make::IntoService, make::MakeConnection,
    make::Shared, util::service_fn, util::ServiceFn, Layer, MakeService, Service, ServiceBuilder,
    ServiceExt,
};

#[cfg(feature = "core")]
pub use product_os_request::Method;

#[cfg(all(feature = "pathway-middleware", not(feature = "tower-middleware")))]
pub use product_os_pathway::{
    BeforeResult, BeforeResultBoxBody, ProductOSMiddleware, ProductOSMiddlewareAsync,
    ProductOSMiddlewareBoxBody, ProductOSMiddlewareBoxBodyAsync, ProductOSMiddlewareSync,
    RequestData,
};

#[cfg(feature = "tower-middleware")]
pub mod middleware;

#[cfg(feature = "framework-axum")]
mod default_headers;
#[cfg(feature = "core")]
pub mod dual_protocol;
#[cfg(feature = "framework-axum")]
mod service_wrapper;

#[cfg(feature = "framework-axum")]
pub use crate::default_headers::DefaultHeadersLayer;
#[cfg(feature = "core")]
pub use crate::dual_protocol::{Protocol, UpgradeHttpLayer};

#[cfg(feature = "tower-middleware")]
pub use crate::middleware::*;

#[cfg(all(
    feature = "framework-flow",
    not(feature = "framework-axum"),
    feature = "extract_headers"
))]
pub use flow_impl::extractors::headers::Headers;
#[cfg(all(feature = "framework-axum", feature = "extract_headers_axum"))]
native_use!(axum_extra::typed_header::TypedHeader as Headers);

#[cfg(all(
    feature = "framework-axum",
    feature = "backend-adapter",
    not(all(feature = "framework-flow", not(feature = "framework-axum")))
))]
mod axum_request_id;
#[cfg(all(
    feature = "framework-axum",
    feature = "backend-adapter",
    not(all(feature = "framework-flow", not(feature = "framework-axum")))
))]
mod axum_trace_context;

#[cfg(all(
    feature = "framework-axum",
    feature = "backend-adapter",
    not(all(feature = "framework-flow", not(feature = "framework-axum")))
))]
native_use!(axum_request_id::RequestId);
#[cfg(all(
    feature = "framework-axum",
    feature = "backend-adapter",
    not(all(feature = "framework-flow", not(feature = "framework-axum")))
))]
native_use!(axum_trace_context::TraceContext);

#[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
pub use flow_impl::extractors::trace_context::TraceContext;

#[cfg(all(
    all(feature = "framework-flow", not(feature = "framework-axum")),
    not(feature = "framework-axum"),
    not(any())
))]
pub use flow_impl::extractors::context::{ClientAddr, ConnectInfo, RequestId};
#[cfg(all(feature = "framework-flow", feature = "ws", not(feature = "framework-axum")))]
pub use flow_impl::ws::Http3Upgrade;

/// Native backend types for transport adapters and integrations.
///
/// Applications should use `shared` for portable contracts. The legacy root
/// reexports are available with the `legacy-api` feature.
#[cfg(feature = "backend-adapter")]
pub mod backend {
    pub use super::*;
    #[cfg(feature = "framework-axum")]
    pub use super::{axum_request_id::RequestId, axum_trace_context::TraceContext};
    #[cfg(all(feature = "sse", any(feature = "framework-axum", any())))]
    pub use axum::response::sse::{Event, KeepAlive, Sse};
    #[cfg(feature = "framework-axum")]
    pub use axum::{
        body::{Body, HttpBody},
        extract::{
            ws::{Message, WebSocket, WebSocketUpgrade},
            ConnectInfo, Extension, FromRef, FromRequest, FromRequestParts, Path, Query, State,
        },
        handler::Handler,
        http::Uri,
        middleware::{from_fn, from_fn_with_state, Next},
        response::{IntoResponse, Redirect},
        routing::{any, delete, get, head, options, patch, post, put, trace, MethodRouter},
        BoxError, Form, Json, Router,
    };
    #[cfg(all(any(), not(feature = "framework-axum")))]
    pub use axum::{
        body::{Body, HttpBody},
        extract::{
            ws::{Message, WebSocket, WebSocketUpgrade},
            ConnectInfo, Extension, FromRef, FromRequest, FromRequestParts, State,
        },
        http::Uri,
        middleware::{from_fn, from_fn_with_state, Next},
        response::{IntoResponse, Redirect},
        routing::MethodRouter,
        BoxError, Form, Json,
    };
    #[cfg(all(feature = "framework-axum", feature = "extract_headers_axum"))]
    pub use axum_extra::typed_header::TypedHeader as Headers;
}

/// Opt-in compatibility exports for applications migrating to `shared`.
#[cfg(all(feature = "legacy-api", feature = "backend-adapter"))]
pub mod legacy {
    pub use super::backend::*;
}

/// Error types for router operations
///
/// Provides semantic error types for different HTTP error scenarios.
/// Each variant maps to an appropriate HTTP status code.
///
/// # Examples
///
/// ```rust
/// use product_os_router::{ProductOSRouterError, StatusCode};
///
/// let error = ProductOSRouterError::Authentication("Invalid token".to_string());
/// let response = ProductOSRouterError::handle_error(&error);
/// assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
/// ```
use core::fmt;

#[derive(Debug)]
pub enum ProductOSRouterError {
    /// Invalid header error (400 Bad Request)
    Headers(String),
    /// Invalid query parameter error (400 Bad Request)
    Query(String),
    /// Invalid request body error (400 Bad Request)
    Body(String),
    /// Authentication failure (401 Unauthorized)
    Authentication(String),
    /// Authorization failure (403 Forbidden)
    Authorization(String),
    /// Request rate limit exceeded (429 Too Many Requests)
    RateLimited(String),
    /// Processing timeout or failure (504 Gateway Timeout)
    Process(String),
    /// Service unavailable (503 Service Unavailable)
    Unavailable(String),
}

impl fmt::Display for ProductOSRouterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProductOSRouterError::Headers(m) => write!(f, "header error: {m}"),
            ProductOSRouterError::Query(m) => write!(f, "query error: {m}"),
            ProductOSRouterError::Body(m) => write!(f, "body error: {m}"),
            ProductOSRouterError::Authentication(m) => write!(f, "authentication error: {m}"),
            ProductOSRouterError::Authorization(m) => write!(f, "authorization error: {m}"),
            ProductOSRouterError::RateLimited(m) => write!(f, "rate limited: {m}"),
            ProductOSRouterError::Process(m) => write!(f, "process error: {m}"),
            ProductOSRouterError::Unavailable(m) => write!(f, "unavailable: {m}"),
        }
    }
}

#[cfg(feature = "std")]
extern crate std as _real_std;

#[cfg(feature = "std")]
impl _real_std::error::Error for ProductOSRouterError {}

impl ProductOSRouterError {
    /// Extract the error message from any variant.
    pub fn message(&self) -> &str {
        match self {
            ProductOSRouterError::Headers(m) => m,
            ProductOSRouterError::Query(m) => m,
            ProductOSRouterError::Body(m) => m,
            ProductOSRouterError::Authentication(m) => m,
            ProductOSRouterError::Authorization(m) => m,
            ProductOSRouterError::RateLimited(m) => m,
            ProductOSRouterError::Process(m) => m,
            ProductOSRouterError::Unavailable(m) => m,
        }
    }
}

#[cfg(feature = "core")]
impl ProductOSRouterError {
    /// Return the appropriate HTTP status code for this error variant.
    pub fn status_code(&self) -> StatusCode {
        match self {
            ProductOSRouterError::Headers(_) => StatusCode::BAD_REQUEST,
            ProductOSRouterError::Query(_) => StatusCode::BAD_REQUEST,
            ProductOSRouterError::Body(_) => StatusCode::BAD_REQUEST,
            ProductOSRouterError::Authentication(_) => StatusCode::UNAUTHORIZED,
            ProductOSRouterError::Authorization(_) => StatusCode::FORBIDDEN,
            ProductOSRouterError::RateLimited(_) => StatusCode::TOO_MANY_REQUESTS,
            ProductOSRouterError::Process(_) => StatusCode::GATEWAY_TIMEOUT,
            ProductOSRouterError::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

#[cfg(feature = "std")]
impl ProductOSRouterError {
    /// Build a JSON error response body from a message and status code.
    ///
    /// Quotes in the error message are replaced with single quotes to
    /// ensure valid JSON output.
    fn build_error_response(message: &str, status_code: &StatusCode) -> Response<Body> {
        let safe_message = message.replace("\"", "'");
        let status_code_u16 = status_code.as_u16();

        Response::builder()
            .status(status_code_u16)
            .header("content-type", "application/json")
            .body(Body::from(format!("{{\"error\": \"{safe_message}\"}}")))
            .unwrap_or_else(|_| {
                Response::builder()
                    .status(StatusCode::INTERNAL_SERVER_ERROR.as_u16())
                    .body(Body::from("{\"error\": \"internal error\"}"))
                    .expect("fallback response must be valid")
            })
    }

    /// Create an HTTP response from an error with a specific status code.
    ///
    /// Consumes the error and converts it into a JSON response with the error
    /// message. Quotes in the error message are replaced with single quotes.
    ///
    /// # Arguments
    ///
    /// * `error` - The error to convert (consumed)
    /// * `status_code` - The HTTP status code to use
    ///
    /// # Returns
    ///
    /// An HTTP response with JSON body containing the error message
    ///
    /// # Examples
    ///
    /// ```rust
    /// use product_os_router::{ProductOSRouterError, StatusCode};
    ///
    /// let error = ProductOSRouterError::Headers("Invalid header".to_string());
    /// let response = ProductOSRouterError::error_response(error, &StatusCode::BAD_REQUEST);
    /// ```
    pub fn error_response(error: ProductOSRouterError, status_code: &StatusCode) -> Response<Body> {
        Self::build_error_response(error.message(), status_code)
    }

    /// Handle an error and return an appropriate HTTP response.
    ///
    /// Automatically determines the appropriate HTTP status code based on the
    /// error variant and returns a JSON response with the error message.
    ///
    /// # Arguments
    ///
    /// * `error` - The error to handle
    ///
    /// # Returns
    ///
    /// An HTTP response with the appropriate status code and error message
    ///
    /// # Examples
    ///
    /// ```rust
    /// use product_os_router::ProductOSRouterError;
    ///
    /// let error = ProductOSRouterError::Authentication("Login required".to_string());
    /// let response = ProductOSRouterError::handle_error(&error);
    /// ```
    pub fn handle_error(error: &ProductOSRouterError) -> Response<Body> {
        Self::build_error_response(error.message(), &error.status_code())
    }
}

/// Main router enum for Product OS Router
///
/// Dispatches to either Axum or Flow implementation based on feature flags.
/// Provides a high-level API for defining routes, handlers, and middleware.
/// Supports both stateful and stateless routing.
///
/// # Type Parameters
///
/// * `S` - The state type (defaults to `()` for stateless routing)
///
/// # Examples
///
/// ## Stateless Router
///
/// ```rust
/// use product_os_router::ProductOSRouter;
///
/// async fn handler() -> &'static str {
///     "Hello!"
/// }
///
/// let mut router = ProductOSRouter::new();
/// router.add_get_no_state("/", handler);
/// ```
///
/// ## Stateful Router
///
/// ```rust
/// use product_os_router::ProductOSRouter;
/// use product_os_router::shared::State;
///
/// #[derive(Clone)]
/// struct AppState {
///     message: String,
/// }
///
/// async fn handler(State(state): State<AppState>) -> String {
///     state.message
/// }
///
/// let state = AppState { message: "Hello!".to_string() };
/// let mut router = ProductOSRouter::new_with_state(state);
/// router.add_get("/", handler);
/// ```
#[cfg(any(
    feature = "framework-axum",
    all(feature = "framework-flow", not(feature = "framework-axum"))
))]
pub enum ProductOSRouter<S = ()> {
    #[cfg(feature = "framework-axum")]
    Axum(axum_impl::AxumRouter<S>),

    #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
    Flow(flow_impl::Router<S>),
}

#[cfg(feature = "framework-axum")]
impl<S: Clone + Send + Sync + 'static> Clone for ProductOSRouter<S> {
    fn clone(&self) -> Self {
        match self {
            Self::Axum(r) => Self::Axum(r.clone()),
        }
    }
}

#[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
impl<S: Clone + Send + Sync + 'static> Clone for ProductOSRouter<S> {
    fn clone(&self) -> Self {
        match self {
            Self::Flow(r) => Self::Flow(r.clone()),
        }
    }
}

#[cfg(any(
    feature = "framework-axum",
    all(feature = "framework-flow", not(feature = "framework-axum"))
))]
impl<S: Clone + Send + Sync + 'static> ProductOSRouter<S> {
    /// Attach request outcome diagnostics to the selected router backend.
    ///
    /// Call once when configuring the router. Flow adds a middleware layer,
    /// while Axum replaces its previously configured hook. Attach it before
    /// other Flow middleware to observe responses returned by that middleware.
    pub fn with_log_trace(&mut self, trace: product_os_log_trace::LogTrace) -> &mut Self {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(router) => router.set_log_trace(trace),
            #[cfg(all(
                feature = "framework-flow",
                not(feature = "framework-axum"),
                feature = "tower-compat"
            ))]
            Self::Flow(router) => router.add_middleware(
                flow_impl::observability::TracingLayer::new_with_log_trace(trace),
            ),
            #[cfg(all(
                feature = "framework-flow",
                not(feature = "framework-axum"),
                feature = "pathway",
                not(feature = "tower-compat")
            ))]
            Self::Flow(router) => router.add_pathway_wrapper(
                flow_impl::observability::TracingLayer::new_with_log_trace(trace),
                |_: &Request<Body>| product_os_pathway::RequestContext::new(),
            ),
        }
        self
    }

    /// Create a new router with the given shared state.
    pub fn new_with_state(state: S) -> Self {
        #[cfg(feature = "framework-axum")]
        return Self::Axum(axum_impl::AxumRouter::new_with_state(state));

        #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
        return Self::Flow(flow_impl::Router::new_with_state(state));
    }
}

#[cfg(any(
    feature = "framework-axum",
    all(feature = "framework-flow", not(feature = "framework-axum"))
))]
impl ProductOSRouter<()> {
    pub fn add_get_no_state<H, T>(&mut self, path: &str, handler: H)
    where
        H: shared::Handler<T, ()>,
        T: 'static,
    {
        self.add_get(path, handler);
    }
    pub fn add_post_no_state<H, T>(&mut self, path: &str, handler: H)
    where
        H: shared::Handler<T, ()>,
        T: 'static,
    {
        self.add_post(path, handler);
    }
    pub fn add_handler_no_state<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: shared::Handler<T, ()>,
        T: 'static,
    {
        self.add_handler(path, method, handler);
    }
    pub fn add_handlers_no_state<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: shared::Handler<T, ()>,
        T: 'static,
    {
        self.add_handlers(path, handlers);
    }
    pub fn set_fallback_handler_no_state<H, T>(&mut self, handler: H)
    where
        H: shared::Handler<T, ()>,
        T: 'static,
    {
        self.set_fallback_handler(handler);
    }
    #[cfg(feature = "ws")]
    pub fn add_ws_handler_no_state<H, T>(&mut self, path: &str, handler: H)
    where
        H: shared::Handler<T, ()>,
        T: 'static,
    {
        self.add_ws_handler(path, handler);
    }

    /// Create a new stateless router
    ///
    /// Creates a router without any shared state. Use [`new_with_state`](Self::new_with_state)
    /// if you need to share state between handlers.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use product_os_router::ProductOSRouter;
    ///
    /// let router = ProductOSRouter::new();
    /// ```
    pub fn new() -> Self {
        ProductOSRouter::new_with_state(())
    }

    /// Wraps a finalized stateless framework router for use with Product OS server APIs.
    ///
    /// This is intended for framework integrations that expose a complete router rather than
    /// individual handlers. Application hosts should keep using [`ProductOSRouter`] after this
    /// boundary conversion.
    #[cfg(all(feature = "framework-axum", feature = "backend-adapter"))]
    pub fn from_axum_router(router: axum::Router) -> Self {
        Self::Axum(axum_impl::AxumRouter::from_axum_router(router))
    }
}

#[cfg(any(
    feature = "framework-axum",
    all(feature = "framework-flow", not(feature = "framework-axum"))
))]
impl Default for ProductOSRouter<()> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(any(
    feature = "framework-axum",
    all(feature = "framework-flow", not(feature = "framework-axum"))
))]
impl ProductOSRouter<()> {
    /// Convert Express-style path parameters to the brace-style form used by the router.
    pub fn param_to_field(path: &str) -> String {
        #[cfg(feature = "framework-axum")]
        {
            axum_impl::AxumRouter::<()>::param_to_field(path)
        }
        #[cfg(all(
            all(feature = "framework-flow", not(feature = "framework-axum")),
            not(feature = "framework-axum")
        ))]
        {
            flow_impl::Router::<()>::param_to_field(path)
        }
    }

    /// Returns a 501 Not Implemented JSON response
    pub fn not_implemented() -> Response<Body> {
        Response::builder()
            .status(StatusCode::NOT_IMPLEMENTED.as_u16())
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap()
    }

    /// Returns a 404 Not Found JSON response
    #[deprecated(
        since = "0.0.41",
        note = "Use not_implemented() which correctly returns 501, or build a 404 response explicitly"
    )]
    pub fn not_implemented_legacy() -> Response<Body> {
        Response::builder()
            .status(StatusCode::NOT_FOUND.as_u16())
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap()
    }

    /// Add a GET route handler without state
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_get_no_state<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_get_no_state(path, handler),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_get_no_state(path, handler),
        }
    }

    /// Add a POST route handler without state
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_post_no_state<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_post_no_state(path, handler),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_post_no_state(path, handler),
        }
    }

    /// Add a handler for the given HTTP method without state
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_handler_no_state<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_handler_no_state(path, method, handler),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_handler_no_state(path, method, handler),
        }
    }

    /// Add a default header without state
    pub fn add_default_header_no_state(&mut self, header_name: &str, header_value: &str) {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_default_header_no_state(header_name, header_value),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_default_header_no_state(header_name, header_value),
        }
    }

    /// Set a fallback handler without state
    #[cfg(feature = "backend-adapter")]
    pub fn set_backend_fallback_handler_no_state<H, T>(&mut self, handler: H)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.set_fallback_handler_no_state(handler),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.set_fallback_handler_no_state(handler),
        }
    }

    /// Add a CORS handler without state
    #[cfg(feature = "tower-cors")]
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_cors_handler_no_state<H, T>(
        &mut self,
        path: &str,
        method: Method,
        handler: H,
    ) where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_cors_handler_no_state(path, method, handler),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_cors_handler(path, method, handler),
        }
    }

    /// Add an SSE handler without state
    #[cfg(feature = "sse")]
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_sse_handler_no_state<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_sse_handler_no_state(path, handler),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_sse_handler(path, handler),
        }
    }

    /// Add a WebSocket handler without state on the selected backend.
    #[cfg(feature = "ws")]
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_ws_handler_no_state<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_ws_handler_no_state(path, handler),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_ws_handler(path, handler),
        }
    }

    /// Add multiple handlers without state
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_handlers_no_state<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_handlers_no_state(path, handlers),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_handlers_no_state(path, handlers),
        }
    }

    /// Add multiple CORS-enabled handlers without state
    #[cfg(feature = "tower-cors")]
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_cors_handlers_no_state<H, T>(
        &mut self,
        path: &str,
        handlers: BTreeMap<Method, H>,
    ) where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_cors_handlers_no_state(path, handlers),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_cors_handlers_no_state(path, handlers),
        }
    }

    /// Add a CORS middleware without state
    #[cfg(feature = "tower-cors")]
    pub fn add_cors_middleware_no_state(&mut self) {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_cors_middleware_no_state(),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_cors_middleware(),
        }
    }
}

#[cfg(any(
    feature = "framework-axum",
    all(feature = "framework-flow", not(feature = "framework-axum"))
))]
impl<S> ProductOSRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    /// Return a clone of the router.
    ///
    /// For both Axum and Flow, returns `ProductOSRouter<S>`.
    /// Use `into_axum_router()` when you need the raw `axum::Router`.
    pub fn get_router(&self) -> ProductOSRouter<S> {
        self.clone()
    }

    /// Finalize the router as a backend-independent Tower service.
    ///
    /// Construct this once after registering routes and middleware, then clone it
    /// for requests. Middleware state is shared according to its clone semantics.
    #[cfg(feature = "tower-compat")]
    pub fn into_service(
        self,
    ) -> tower::util::BoxCloneService<shared::Request, shared::Response, core::convert::Infallible>
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(router) => {
                let router = router.get_router();
                let service = tower::service_fn(move |request: shared::Request| {
                    let router = router.clone();
                    async move {
                        let request = request.map(axum::body::Body::new);
                        match tower::ServiceExt::oneshot(router, request).await {
                            Ok(response) => Ok(response.map(shared::Body::from_send_body)),
                            Err(never) => match never {},
                        }
                    }
                });
                tower::util::BoxCloneService::new(service)
            }
            #[cfg(all(
                feature = "framework-flow",
                not(feature = "framework-axum"),
                not(any())
            ))]
            Self::Flow(router) => tower::util::BoxCloneService::new(router),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum"), any()))]
            Self::Flow(router) => {
                let service = tower::service_fn(move |request: shared::Request| {
                    let router = router.clone();
                    async move {
                        let request = request.map(axum::body::Body::new);
                        match tower::ServiceExt::oneshot(router, request).await {
                            Ok(response) => Ok(response.map(shared::Body::from_send_body)),
                            Err(never) => match never {},
                        }
                    }
                });
                tower::util::BoxCloneService::new(service)
            }
        }
    }

    /// Extract the inner `axum::Router`, consuming the wrapper.
    ///
    /// This is needed when handing the router to axum-specific server functions
    /// that expect a raw `axum::Router`.
    #[cfg(all(feature = "framework-axum", feature = "backend-adapter"))]
    pub fn into_axum_router(self) -> Router {
        match self {
            Self::Axum(r) => r.get_router(),
        }
    }

    /// Returns a clone of the shared state stored in the router.
    pub fn get_state(&self) -> S {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.get_state(),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.get_state(),
        }
    }

    /// Add a GET route handler
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_get<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_get(path, handler),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_get(path, handler),
        }
    }

    /// Add a POST route handler
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_post<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_post(path, handler),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_post(path, handler),
        }
    }

    /// Consume the router as a Tower service using portable HTTP types.
    #[cfg(feature = "tower-compat")]
    pub fn into_shared_service(
        self,
    ) -> impl tower::Service<
        shared::Request,
        Response = shared::Response,
        Error = core::convert::Infallible,
        Future: Send + 'static,
    > + Clone
           + Send
           + 'static {
        self.into_service()
    }

    /// Set a fallback using portable handler and response contracts.
    pub fn set_shared_fallback_handler<H, T>(&mut self, handler: H)
    where
        H: shared::Handler<T, S>,
        T: 'static,
    {
        let state = self.get_state();
        #[cfg(feature = "framework-axum")]
        self.native_fallback_handler(move |request: axum::extract::Request| {
            let handler = handler.clone();
            let state = state.clone();
            async move {
                let response = shared::Handler::<T, S>::call(
                    handler,
                    request.map(BodyBytes::from_send_body),
                    state,
                )
                .await;
                response.map(axum::body::Body::new)
            }
        });
        #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
        self.native_fallback_handler(move |request: Request<Body>| {
            let handler = handler.clone();
            let state = state.clone();
            async move {
                #[cfg(any())]
                let request = request.map(BodyBytes::from_send_body);
                let response = shared::Handler::<T, S>::call(handler, request, state).await;
                #[cfg(any())]
                return response.map(axum::body::Body::new);
                #[cfg(not(any()))]
                return response;
            }
        });
    }

    /// Register a portable handler for a method.
    pub fn add_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: shared::Handler<T, S>,
        T: 'static,
    {
        self.add_shared_handler(path, method, handler);
    }

    pub fn add_get<H, T>(&mut self, path: &str, handler: H)
    where
        H: shared::Handler<T, S>,
        T: 'static,
    {
        self.add_shared_handler(path, Method::GET, handler);
    }

    pub fn add_post<H, T>(&mut self, path: &str, handler: H)
    where
        H: shared::Handler<T, S>,
        T: 'static,
    {
        self.add_shared_handler(path, Method::POST, handler);
    }

    pub fn add_handlers<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: shared::Handler<T, S>,
        T: 'static,
    {
        for (method, handler) in handlers {
            self.add_shared_handler(path, method, handler);
        }
    }

    pub fn set_fallback_handler<H, T>(&mut self, handler: H)
    where
        H: shared::Handler<T, S>,
        T: 'static,
    {
        self.set_shared_fallback_handler(handler);
    }

    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        self.native_handler(path, method, handler);
    }

    #[cfg(feature = "backend-adapter")]
    pub fn set_backend_fallback_handler<H, T>(&mut self, handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        self.native_fallback_handler(handler);
    }

    /// Register a portable Tower layer.
    #[cfg(feature = "tower-compat")]
    pub fn add_middleware<L: shared::PortableLayer<S>>(&mut self, layer: L) {
        self.add_shared_middleware(layer);
    }

    #[cfg(feature = "sse")]
    pub fn add_sse_handler<H, T>(&mut self, path: &str, handler: H)
    where
        H: shared::Handler<T, S>,
        T: 'static,
    {
        self.add_get(path, handler);
    }

    #[cfg(feature = "tower-cors")]
    pub fn add_cors_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: shared::Handler<T, S>,
        T: 'static,
    {
        let state = self.get_state();
        #[cfg(feature = "framework-axum")]
        self.native_cors_handler(path, method, move |request: axum::extract::Request| {
            let handler = handler.clone();
            let state = state.clone();
            async move {
                let request = shared::with_axum_path(request, &state).await;
                let response = shared::Handler::<T, S>::call(
                    handler,
                    request.map(BodyBytes::from_send_body),
                    state,
                )
                .await;
                response.map(axum::body::Body::new)
            }
        });
        #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
        self.native_cors_handler(path, method, move |request: Request<Body>| {
            let handler = handler.clone();
            let state = state.clone();
            async move {
                #[cfg(any())]
                let request = request.map(BodyBytes::from_send_body);
                let response = shared::Handler::<T, S>::call(handler, request, state).await;
                #[cfg(any())]
                return response.map(axum::body::Body::new);
                #[cfg(not(any()))]
                return response;
            }
        });
    }

    #[cfg(feature = "tower-cors")]
    pub fn add_cors_handlers<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: shared::Handler<T, S>,
        T: 'static,
    {
        for (method, handler) in handlers {
            self.add_cors_handler(path, method, handler);
        }
    }

    #[cfg(all(feature = "tower-cors", feature = "backend-adapter"))]
    pub fn add_backend_cors_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        self.native_cors_handler(path, method, handler);
    }

    #[cfg(feature = "tower-cors")]
    pub fn add_cors_handler_no_state<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: shared::Handler<T, S>,
        T: 'static,
    {
        self.add_cors_handler(path, method, handler);
    }

    #[cfg(feature = "tower-cors")]
    pub fn add_cors_handlers_no_state<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: shared::Handler<T, S>,
        T: 'static,
    {
        self.add_cors_handlers(path, handlers);
    }

    #[cfg(feature = "sse")]
    pub fn add_sse_handler_no_state<H, T>(&mut self, path: &str, handler: H)
    where
        H: shared::Handler<T, S>,
        T: 'static,
    {
        self.add_sse_handler(path, handler);
    }

    /// Register a portable method router.
    pub fn add_route(&mut self, path: &str, route: shared::MethodRouter<S>) {
        self.add_shared_route(path, route);
    }

    /// Compose a portable method router.
    pub fn route(mut self, path: &str, route: shared::MethodRouter<S>) -> Self {
        self.add_route(path, route);
        self
    }

    /// Set the fallback using a portable method router.
    pub fn set_fallback(&mut self, route: shared::MethodRouter<S>) {
        self.set_shared_fallback_handler(
            move |shared::State(state): shared::State<S>, request: shared::Request| {
                route.clone().dispatch(request, state)
            },
        );
    }

    /// Register a portable WebSocket upgrade handler.
    #[cfg(feature = "ws")]
    pub fn add_ws_handler<H, T>(&mut self, path: &str, handler: H)
    where
        H: shared::Handler<T, S>,
        T: 'static,
    {
        self.add_shared_handler(path, Method::GET, handler.clone());
        self.add_shared_handler(path, Method::CONNECT, handler);
    }

    /// Register a collection of portable method handlers.
    pub fn add_shared_route(&mut self, path: &str, route: shared::MethodRouter<S>) {
        route.install(self, path);
    }

    /// Register a handler using the portable request, response and extractor contracts.
    pub fn add_shared_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: shared::Handler<T, S>,
        T: 'static,
    {
        let state = self.get_state();
        #[cfg(feature = "framework-axum")]
        self.native_handler(path, method, move |request: axum::extract::Request| {
            let handler = handler.clone();
            let state = state.clone();
            async move {
                let request = shared::with_axum_path(request, &state).await;
                let request = request.map(BodyBytes::from_send_body);
                let response = shared::Handler::<T, S>::call(handler, request, state).await;
                response.map(axum::body::Body::new)
            }
        });
        #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
        self.native_handler(path, method, move |request: Request<Body>| {
            let handler = handler.clone();
            let state = state.clone();
            async move {
                #[cfg(any())]
                let request = request.map(BodyBytes::from_send_body);
                let response = shared::Handler::<T, S>::call(handler, request, state).await;
                #[cfg(any())]
                return response.map(axum::body::Body::new);
                #[cfg(not(any()))]
                return response;
            }
        });
    }

    /// Register an infallible Tower service using portable HTTP types.
    ///
    /// Each request uses a service clone and waits for its readiness. Services
    /// requiring shared mutable state should share that state across clones.
    #[cfg(feature = "tower-compat")]
    pub fn add_shared_service<Z>(&mut self, path: &str, method: Method, service: Z)
    where
        Z: tower::Service<
                shared::Request,
                Response = shared::Response,
                Error = core::convert::Infallible,
            > + Clone
            + Send
            + Sync
            + 'static,
        Z::Future: Send + 'static,
    {
        self.add_shared_handler(path, method, move |request: shared::Request| {
            let service = service.clone();
            async move {
                match tower::ServiceExt::oneshot(service, request).await {
                    Ok(response) => response,
                    Err(never) => match never {},
                }
            }
        });
    }

    /// Add a Tower layer using portable request and response types.
    #[cfg(feature = "tower-compat")]
    pub fn add_shared_middleware<L: shared::PortableLayer<S>>(&mut self, layer: L) {
        layer.install(self);
    }

    /// Add a handler for the given HTTP method and path
    fn native_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_handler(path, method, handler),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_handler(path, method, handler),
        }
    }

    /// Add a default header
    pub fn add_default_header(&mut self, header_name: &str, header_value: &str) {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_default_header(header_name, header_value),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_default_header(header_name, header_value),
        }
    }

    /// Add CORS middleware
    #[cfg(feature = "tower-cors")]
    pub fn add_cors_middleware(&mut self) {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_cors_middleware(),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_cors_middleware(),
        }
    }

    /// Add multiple HTTP method handlers at a single path
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_handlers<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_handlers(path, handlers),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_handlers(path, handlers),
        }
    }

    /// Add CORS-enabled handlers for different methods on the same path
    #[cfg(feature = "tower-cors")]
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_cors_handlers<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_cors_handlers(path, handlers),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_cors_handlers(path, handlers),
        }
    }

    /// Add a CORS handler for a specific HTTP method and path
    #[cfg(feature = "tower-cors")]
    fn native_cors_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_cors_handler(path, method, handler),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_cors_handler(path, method, handler),
        }
    }

    /// Register a portable WebSocket handler for TCP and extended CONNECT.
    #[cfg(feature = "ws")]
    pub fn add_shared_ws_handler<F, Fut>(&mut self, path: &str, handler: F)
    where
        F: Fn(shared::WebSocket, S) -> Fut + Clone + Send + Sync + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let state = self.get_state();
        let route = move |upgrade: shared::WebSocketUpgrade| {
            let handler = handler.clone();
            let state = state.clone();
            async move { upgrade.on_upgrade(move |socket| handler(socket, state)) }
        };
        self.add_shared_handler(path, Method::GET, route.clone());
        self.add_shared_handler(path, Method::CONNECT, route);
    }

    /// Add a WebSocket handler for the specified path on the selected backend.
    #[cfg(feature = "ws")]
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_ws_handler<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_ws_handler(path, handler),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_ws_handler(path, handler),
        }
    }

    /// Register a Flow socket callback directly with the Pathway service.
    #[cfg(all(
        feature = "ws",
        all(feature = "framework-flow", not(feature = "framework-axum")),
        not(any())
    ))]
    pub fn add_ws_callback<F, Fut>(&mut self, path: &str, handler: F)
    where
        F: Fn(flow_impl::ws::WebSocket) -> Fut + Send + Sync + Clone + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        match self {
            Self::Flow(r) => r.add_ws_callback(path, handler),
        }
    }

    /// Look up a native WebSocket handler for the given path.
    #[cfg(all(
        feature = "ws",
        all(feature = "framework-flow", not(feature = "framework-axum")),
        not(feature = "framework-axum"),
        not(any())
    ))]
    pub fn lookup_ws_handler(
        &mut self,
        path: &str,
    ) -> Option<flow_impl::router::WsHandlerCallback> {
        match self {
            Self::Flow(r) => r.lookup_ws_handler(path),
        }
    }

    /// Add an SSE handler for the specified path
    #[cfg(feature = "sse")]
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_sse_handler<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_sse_handler(path, handler),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_sse_handler(path, handler),
        }
    }

    /// Add a route with a backend method router.
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_route(&mut self, path: &str, method_router: MethodRouter<S>)
    where
        S: Clone + Send + Sync + 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.add_route(path, method_router),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.add_route(path, method_router),
        }
    }

    /// Add a framework route and return the Product OS router for composition.
    ///
    /// This keeps application route assembly on `ProductOSRouter` while still
    /// allowing Axum-compatible handler combinations under `framework-axum`.
    #[cfg(feature = "backend-adapter")]
    pub fn backend_route(mut self, path: &str, method_router: MethodRouter<S>) -> Self {
        self.add_backend_route(path, method_router);
        self
    }

    /// Set the fallback service for unmatched routes using a Product OS `MethodRouter`.
    #[cfg(feature = "backend-adapter")]
    pub fn set_backend_fallback(&mut self, service_handler: MethodRouter<S>)
    where
        S: Clone + Send + Sync + 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.set_fallback(service_handler),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.set_fallback(service_handler),
        }
    }

    /// Set the fallback handler for unmatched routes.
    fn native_fallback_handler<H, T>(&mut self, handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        match self {
            #[cfg(feature = "framework-axum")]
            Self::Axum(r) => r.set_fallback_handler(handler),
            #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
            Self::Flow(r) => r.set_fallback_handler(handler),
        }
    }

    /// Add an Axum-compatible Tower middleware layer.
    #[cfg(feature = "framework-axum")]
    pub(crate) fn native_middleware<L, ResBody>(&mut self, middleware: L)
    where
        L: tower::Layer<axum::routing::Route> + Clone + Send + Sync + 'static,
        L::Service: tower::Service<Request<Body>, Response = Response<ResBody>>
            + Clone
            + Send
            + Sync
            + 'static,
        <L::Service as tower::Service<Request<Body>>>::Future: Send,
        <L::Service as tower::Service<Request<Body>>>::Error: Into<axum::BoxError>,
        ResBody: axum::body::HttpBody<Data = product_os_http_body::Bytes> + Send + 'static,
        ResBody::Error: Into<axum::BoxError>,
    {
        match self {
            Self::Axum(r) => r.add_middleware(middleware),
        }
    }

    /// Add a Tower middleware layer for the Flow framework.
    ///
    /// Uses body-erasing to convert arbitrary `Response<ResBody>` into
    /// `Response<Body>`, enabling standard Tower layers (CSRF, compression, etc.)
    /// to be used with Flow's middleware pipeline.
    #[cfg(all(
        all(feature = "framework-flow", not(feature = "framework-axum")),
        any()
    ))]
    pub(crate) fn native_middleware<L, ResBody>(&mut self, middleware: L)
    where
        L: tower::Layer<flow_impl::router::NextService<S>> + Clone + Send + Sync + 'static,
        L::Service: tower::Service<Request<Body>, Response = product_os_http::Response<ResBody>>
            + Clone
            + Send
            + Sync
            + 'static,
        <L::Service as tower::Service<Request<Body>>>::Future: Send + 'static,
        <L::Service as tower::Service<Request<Body>>>::Error: Into<axum::BoxError> + Send + 'static,
        ResBody: axum::body::HttpBody<Data = product_os_http_body::Bytes> + Send + 'static,
        ResBody::Error: Into<axum::BoxError>,
    {
        match self {
            Self::Flow(r) => r.add_middleware_erased(middleware),
        }
    }

    /// Add a Tower middleware layer for Flow.
    ///
    /// The layer wraps `NextService<S>` and must produce
    /// `Response<Body>` with `Error = Infallible`.
    #[cfg(all(
        all(feature = "framework-flow", not(feature = "framework-axum")),
        not(any()),
        not(feature = "framework-axum"),
        feature = "tower-compat"
    ))]
    pub(crate) fn native_middleware<L>(&mut self, middleware: L)
    where
        L: tower::Layer<flow_impl::router::NextService<S>> + Clone + Send + Sync + 'static,
        L::Service: tower::Service<
                Request<Body>,
                Response = flow_impl::core::body::Response,
                Error = core::convert::Infallible,
            > + Clone
            + Send
            + Sync
            + 'static,
        <L::Service as tower::Service<Request<Body>>>::Future: Send + 'static,
    {
        match self {
            Self::Flow(r) => r.add_middleware(middleware),
        }
    }
    #[cfg(feature = "framework-axum")]
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_middleware<L, ResBody>(&mut self, middleware: L)
    where
        L: tower::Layer<axum::routing::Route> + Clone + Send + Sync + 'static,
        L::Service: tower::Service<Request<Body>, Response = Response<ResBody>>
            + Clone
            + Send
            + Sync
            + 'static,
        <L::Service as tower::Service<Request<Body>>>::Future: Send,
        <L::Service as tower::Service<Request<Body>>>::Error: Into<axum::BoxError>,
        ResBody: axum::body::HttpBody<Data = product_os_http_body::Bytes> + Send + 'static,
        ResBody::Error: Into<axum::BoxError>,
    {
        self.native_middleware(middleware);
    }

    #[cfg(all(feature = "framework-flow", not(feature = "framework-axum"), any()))]
    #[cfg(feature = "backend-adapter")]
    pub fn add_backend_middleware<L, ResBody>(&mut self, middleware: L)
    where
        L: tower::Layer<flow_impl::router::NextService<S>> + Clone + Send + Sync + 'static,
        L::Service: tower::Service<Request<Body>, Response = product_os_http::Response<ResBody>>
            + Clone
            + Send
            + Sync
            + 'static,
        <L::Service as tower::Service<Request<Body>>>::Future: Send + 'static,
        <L::Service as tower::Service<Request<Body>>>::Error: Into<axum::BoxError> + Send + 'static,
        ResBody: axum::body::HttpBody<Data = product_os_http_body::Bytes> + Send + 'static,
        ResBody::Error: Into<axum::BoxError>,
    {
        self.native_middleware(middleware);
    }

    #[cfg(all(
        feature = "framework-flow",
        not(feature = "framework-axum"),
        not(any())
    ))]
    #[cfg(feature = "backend-adapter")]
    #[cfg(feature = "tower-compat")]
    pub fn add_backend_middleware<L>(&mut self, middleware: L)
    where
        L: tower::Layer<flow_impl::router::NextService<S>> + Clone + Send + Sync + 'static,
        L::Service: tower::Service<
                Request<Body>,
                Response = flow_impl::core::body::Response,
                Error = core::convert::Infallible,
            > + Clone
            + Send
            + Sync
            + 'static,
        <L::Service as tower::Service<Request<Body>>>::Future: Send + 'static,
    {
        self.native_middleware(middleware);
    }
}

#[cfg(any(
    feature = "framework-axum",
    all(feature = "framework-flow", not(feature = "framework-axum"))
))]
impl<S: Clone + Send + Sync + 'static> ProductOSRouter<S> {
    /// Inserts a value into request extensions for all subsequent handlers.
    pub fn add_extension<T: Clone + Send + Sync + 'static>(&mut self, value: T) {
        #[cfg(feature = "framework-axum")]
        {
            match self {
                Self::Axum(r) => {
                    r.add_middleware(axum::Extension(value));
                }
            }
        }
        #[cfg(all(
            all(feature = "framework-flow", not(feature = "framework-axum")),
            not(feature = "framework-axum")
        ))]
        {
            match self {
                Self::Flow(r) => {
                    r.add_extension(value);
                }
            }
        }
    }
}

#[cfg(all(
    feature = "framework-flow",
    not(feature = "framework-axum"),
    feature = "flow_compiled_routes"
))]
impl<S: Clone + Send + Sync + 'static> ProductOSRouter<S> {
    /// Prepare the Flow route index before serving requests.
    pub fn prepare_routes(&self) {
        match self {
            Self::Flow(router) => router.prepare_routes(),
        }
    }
}

// Delegate tower::Service to the inner router variant.
// This enables `ProductOSRouter` to be used directly with hyper.
#[cfg(all(
    feature = "framework-flow",
    not(feature = "framework-axum"),
    feature = "tower-compat"
))]
impl<S> tower::Service<Request<Body>> for ProductOSRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    type Response = flow_impl::core::body::Response;
    type Error = core::convert::Infallible;
    type Future = flow_impl::router::RouterFuture;

    fn poll_ready(
        &mut self,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Result<(), Self::Error>> {
        match self {
            Self::Flow(r) => tower::Service::poll_ready(r, cx),
        }
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        match self {
            Self::Flow(r) => tower::Service::call(r, req),
        }
    }
}

/// Execute the Flow backend directly using Pathway's request context.
#[cfg(all(
    feature = "pathway",
    feature = "framework-flow",
    not(feature = "framework-axum")
))]
impl<S: Clone + Send + Sync + 'static> product_os_pathway::Service<Request<Body>>
    for ProductOSRouter<S>
{
    type Response = flow_impl::core::body::Response;
    type Error = core::convert::Infallible;
    type Future<'a>
        = flow_impl::router::RouterFuture
    where
        Self: 'a,
        Request<Body>: 'a;

    fn execute<'a>(
        &'a self,
        request: Request<Body>,
        context: &'a product_os_pathway::RequestContext,
    ) -> Self::Future<'a>
    where
        Request<Body>: 'a,
    {
        match self {
            Self::Flow(router) => product_os_pathway::Service::execute(router, request, context),
        }
    }
}

#[cfg(all(
    feature = "pathway",
    feature = "framework-flow",
    not(feature = "framework-axum")
))]
impl<S: Clone + Send + Sync + 'static> ProductOSRouter<S> {
    /// Add a configurable CORS policy as a Pathway wrapper.
    #[cfg(feature = "cors")]
    pub fn add_cors_wrapper(&mut self, config: product_os_flow::CorsConfig) {
        self.add_pathway_wrapper(
            product_os_flow::CorsWrapper::new(config),
            |_: &Request<Body>| product_os_pathway::RequestContext::new(),
        );
    }

    /// Add a compression wrapper with the supplied codec policy.
    #[cfg(feature = "compression")]
    pub fn add_compression_wrapper(&mut self, config: CompressionConfig) {
        self.add_pathway_wrapper(
            CompressionWrapper::new(config),
            |_: &Request<Body>| product_os_pathway::RequestContext::new(),
        );
    }

    /// Verify mutating requests and expose a CSRF token to Flow handlers.
    #[cfg(feature = "csrf")]
    pub fn add_csrf_wrapper(&mut self, config: product_os_flow::CsrfConfig) {
        self.add_pathway_wrapper(
            product_os_flow::CsrfWrapper::new(config),
            |_: &Request<Body>| product_os_pathway::RequestContext::new(),
        );
    }

    /// Register a Pathway service in the Flow backend.
    pub fn add_pathway_service<Z, F>(&mut self, path: &str, service: Z, context_factory: F)
    where
        Z: product_os_pathway::Service<
                Request<Body>,
                Response = flow_impl::core::body::Response,
                Error = core::convert::Infallible,
            > + Send
            + Sync
            + 'static,
        for<'a> Z::Future<'a>: Send,
        F: Fn(&Request<Body>) -> product_os_pathway::RequestContext + Send + Sync + 'static,
    {
        match self {
            Self::Flow(router) => router.add_pathway_service(path, service, context_factory),
        }
    }

    /// Register a Pathway service for one method in the Flow backend.
    /// Use [`Method::ANY`] for the wildcard behavior of [`Self::add_pathway_service`].
    ///
    /// ```
    /// use product_os_router::{
    ///     pathway::{service_fn, RequestContext}, Body, Method, ProductOSRouter, Request, Response,
    /// };
    /// use std::convert::Infallible;
    ///
    /// let mut router = ProductOSRouter::new();
    /// router.add_pathway_service_for_method(
    ///     "/items/:id",
    ///     Method::GET,
    ///     service_fn(|_: Request<Body>| async {
    ///         Ok::<_, Infallible>(Response::new(Body::from("item")))
    ///     }),
    ///     |_: &Request<Body>| RequestContext::new(),
    /// );
    /// ```
    pub fn add_pathway_service_for_method<Z, F>(
        &mut self,
        path: &str,
        method: Method,
        service: Z,
        context_factory: F,
    ) where
        Z: product_os_pathway::Service<
                Request<Body>,
                Response = flow_impl::core::body::Response,
                Error = core::convert::Infallible,
            > + Send
            + Sync
            + 'static,
        for<'a> Z::Future<'a>: Send,
        F: Fn(&Request<Body>) -> product_os_pathway::RequestContext + Send + Sync + 'static,
    {
        match self {
            Self::Flow(router) => {
                router.add_pathway_service_for_method(path, method, service, context_factory)
            }
        }
    }

    /// Add a Pathway wrapper to the Flow service pipeline.
    pub fn add_pathway_wrapper<W, F>(&mut self, wrapper: W, context_factory: F)
    where
        W: product_os_pathway::ServiceWrapper<flow_impl::router::PathwayNext<S>>,
        W::Service: product_os_pathway::Service<
                Request<Body>,
                Response = flow_impl::core::body::Response,
                Error = core::convert::Infallible,
            > + Send
            + Sync
            + 'static,
        for<'a> <W::Service as product_os_pathway::Service<Request<Body>>>::Future<'a>: Send,
        F: Fn(&Request<Body>) -> product_os_pathway::RequestContext + Send + Sync + 'static,
    {
        match self {
            Self::Flow(router) => router.add_pathway_wrapper(wrapper, context_factory),
        }
    }
}

#[cfg(all(feature = "std", feature = "framework-axum"))]
mod extension_impl {
    use crate::{Body, FromRequestParts, Request};
    use std::ops::{Deref, DerefMut};
    use std::prelude::v1::*;

    /// Extractor that gets a value from request extensions.
    ///
    /// This is commonly used with middleware that inserts data into extensions.
    /// In axum 0.7+, prefer using `State` for application-wide state.
    ///
    /// # Example
    ///
    /// ```ignore
    /// use product_os_router::{Extension, ServiceBuilder, MethodRouter};
    /// use std::sync::Arc;
    ///
    /// async fn handler(Extension(value): Extension<Arc<String>>) -> String {
    ///     (*value).clone()
    /// }
    ///
    /// let shared_data = Arc::new("Hello".to_string());
    /// let route = MethodRouter::new()
    ///     .get(handler)
    ///     .layer(ServiceBuilder::new().layer(tower::layer::util::AddExtensionLayer::new(shared_data)));
    /// ```
    #[derive(Debug, Clone, Copy, Default)]
    pub struct Extension<T>(pub T);

    impl<T> Deref for Extension<T> {
        type Target = T;

        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }

    impl<T> DerefMut for Extension<T> {
        fn deref_mut(&mut self) -> &mut Self::Target {
            &mut self.0
        }
    }

    impl<T, S> FromRequestParts<S> for Extension<T>
    where
        T: Clone + Send + Sync + 'static,
        S: Send + Sync,
    {
        type Rejection = (product_os_http::StatusCode, &'static str);

        fn from_request_parts(
            parts: &mut product_os_http::request::Parts,
            _state: &S,
        ) -> impl core::future::Future<Output = Result<Self, Self::Rejection>> + Send {
            let value = parts.extensions.get::<T>().cloned().map(Extension).ok_or((
                product_os_http::StatusCode::INTERNAL_SERVER_ERROR,
                "Extension not found in request",
            ));

            async move { value }
        }
    }

    #[cfg(all(
        all(feature = "framework-flow", not(feature = "framework-axum")),
        not(any())
    ))]
    impl<T, S> FromRequestParts<S> for Option<Extension<T>>
    where
        T: Clone + Send + Sync + 'static,
        S: Send + Sync,
    {
        type Rejection = core::convert::Infallible;
        async fn from_request_parts(
            parts: &mut product_os_http::request::Parts,
            _: &S,
        ) -> Result<Self, Self::Rejection> {
            Ok(parts.extensions.get::<T>().cloned().map(Extension))
        }
    }

    #[cfg(any(feature = "framework-axum", any()))]
    impl<T, S> axum::extract::OptionalFromRequestParts<S> for Extension<T>
    where
        T: Clone + Send + Sync + 'static,
        S: Send + Sync,
    {
        type Rejection = core::convert::Infallible;

        async fn from_request_parts(
            parts: &mut axum::http::request::Parts,
            _state: &S,
        ) -> Result<Option<Self>, Self::Rejection> {
            Ok(parts.extensions.get::<T>().cloned().map(Extension))
        }
    }

    pub fn extension_layer<T>(
        value: T,
    ) -> tower::util::MapRequestLayer<impl Fn(Request<Body>) -> Request<Body> + Clone>
    where
        T: Clone + Send + Sync + 'static,
    {
        tower::util::MapRequestLayer::new(move |mut req: Request<Body>| {
            req.extensions_mut().insert(value.clone());
            req
        })
    }
}

#[cfg(all(feature = "std", feature = "framework-axum"))]
pub use extension_impl::{extension_layer, Extension};
#[cfg(all(feature = "std", feature = "framework-flow", feature = "tower-compat"))]
pub use product_os_flow::extension_layer;
#[cfg(all(feature = "std", feature = "framework-flow"))]
pub use product_os_flow::Extension;

#[cfg(feature = "std")]
mod source_rate_limit;
#[cfg(feature = "std")]
pub use source_rate_limit::{SourceRateLimitLayer, VerifiedClientIp};

#[cfg(all(test, feature = "framework-flow", not(feature = "framework-axum")))]
mod flow_observability_tests {
    use crate::_real_std::{
        prelude::v1::*,
        sync::{Arc, Mutex},
        vec,
    };
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    #[cfg(not(feature = "tower-compat"))]
    use product_os_pathway::Service;
    #[cfg(feature = "tower-compat")]
    use tower::ServiceExt;

    #[derive(Default)]
    struct Capture(Mutex<Vec<Option<String>>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let route = event.fields.iter().find_map(|field| match field.value {
                FieldValue::RouteTemplate(route) => Some(route.as_str().to_owned()),
                _ => None,
            });
            self.0.lock().unwrap().push(route);
            Ok(())
        }
    }

    #[test]
    fn registered_patterns_are_reported_by_flow_router() {
        futures::executor::block_on(async {
            let capture = Arc::new(Capture::default());
            let mut router = crate::ProductOSRouter::new();
            router.with_log_trace(LogTrace::from_arc(capture.clone()));
            router.add_get_no_state("/users/:id", || async { "ok" });
            #[cfg(feature = "tower-compat")]
            let service = router.into_service();
            for uri in [
                "/users/PRIVATE_ID?token=PRIVATE_TOKEN",
                "/unknown/PRIVATE_ID",
            ] {
                let request = product_os_http::Request::builder()
                    .uri(uri)
                    .body(crate::shared::Body::empty())
                    .unwrap();
                #[cfg(feature = "tower-compat")]
                service.clone().oneshot(request).await.unwrap();
                #[cfg(not(feature = "tower-compat"))]
                router
                    .execute(request, &product_os_pathway::RequestContext::new())
                    .await
                    .unwrap();
            }
            assert_eq!(
                *capture.0.lock().unwrap(),
                vec![Some("/users/{id}".into()), None]
            );
        });
    }
}
