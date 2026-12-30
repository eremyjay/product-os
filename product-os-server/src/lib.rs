//! Product OS Server
//!
//! A server library supporting HTTP/HTTPS, TLS, WebSockets,
//! Server-Sent Events (SSE), and command-and-control distributed networking.
//!
//! # Features
//!
//! - **HTTP/HTTPS Servers**: Full-featured web servers with TLS support
//! - **Dual Protocol Support**: Serve both HTTP and HTTPS simultaneously
//! - **Security**: Built-in CSP, CSRF protection, security headers
//! - **Compression**: Gzip, Deflate, and Brotli compression support
//! - **WebSockets**: Native WebSocket handler support
//! - **SSE**: Server-Sent Events for real-time updates
//! - **CORS**: Configurable Cross-Origin Resource Sharing
//! - **Command & Control**: Distributed network capabilities with authentication
//! - **Flexible Executors**: Support for Tokio and custom executors
//! - **no_std Support**: Can be used in embedded environments with appropriate features
//!
//! # Example
//!
//! ```no_run
//! use product_os_server::{ProductOSServer, StatusCode, Response};
//! use product_os_server::shared::Body;
//! use product_os_server::ServerConfig;
//! use product_os_async_executor::TokioExecutor;
//!
//! # #[cfg(feature = "executor_tokio")]
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! // Create server with default configuration
//! let config = ServerConfig::new();
//! let mut server: ProductOSServer<(), TokioExecutor, _> =
//!     ProductOSServer::new_with_config(config);
//!
//! // Add a simple GET handler
//! async fn hello_handler() -> Result<Response<Body>, StatusCode> {
//!     Ok(Response::new(Body::empty()))
//! }
//!
//! server.add_get("/hello", hello_handler);
//!
//! // Start the server (non-blocking)
//! // server.start(false).await?;
//! # Ok(())
//! # }
//! ```
//!
//! # Feature Flags
//!
//! - `core`: Core server functionality (hyper, axum, security)
//! - `executor_tokio`: Tokio executor support
//! - `tls`: HTTPS/TLS support via rustls
//! - `dual_server`: Dual HTTP/HTTPS protocol support
//! - `cors`: Configurable CORS wrapper for the Flow Pathway service
//! - `tower-cors`: Tower-backed CORS integration
//! - `ws`: WebSocket support
//! - `sse`: Server-Sent Events support
//! - `cspolicy`: Content Security Policy headers
//! - `csrf`: Pathway CSRF request verification and token cookies
//! - `tower-csrf`: Tower-backed CSRF request verification and token cookies
//! - `compression`: Streaming response compression for the Flow Pathway service.
//! - `tower-compression`: Tower-backed response compression.
//! - `perf-portable`, `perf-native`: Pathway performance server backends.
//! - `tower-perf-portable`, `tower-perf-native`: Tower performance server backends.
//! - `controller`: Command and control distributed networking.
//!   Enables command and feature HTTP endpoints on either backend.
//! - `middleware`: Pathway HTTP middleware contracts
//! - `tower-middleware`: Tower adapters for Pathway middleware contracts
//! - `extract_headers`: Typed header extraction
//!
//! # Service Selection
//!
//! Choose one framework. Flow also requires exactly one service profile:
//!
//! | Service | Cargo flags | Notes |
//! |---------|-------------|-------|
//! | Flow with Pathway service (default) | Default features (`framework-flow,pathway-service`) | No Tower compatibility dependency |
//! | Flow with Tower service | `--no-default-features --features framework-flow,tower-service,core,executor_tokio` | Tower-compatible Flow service |
//! | Axum | `--no-default-features --features framework-axum,core,executor_tokio` | Separate framework selection |
//!
//! **Important:** Disable default features when selecting Tower service or Axum explicitly. See FLOW-SEPARATION.md for feature forwarding.
//!
//! # Safety and Security
//!
//! This crate provides security features including:
//! - TLS/HTTPS with rustls
//! - Content Security Policy configuration
//! - CSRF token support with application-level verification
//! - Security headers (HSTS, X-Frame-Options, etc.)
//! - Authentication for command-and-control operations
//!
//! Always review your configuration for your specific security requirements.

#![no_std]
#![warn(missing_docs)]
#![warn(clippy::unwrap_used)]
#![warn(clippy::expect_used)]
#![warn(clippy::panic)]

#[cfg(all(feature = "pathway", feature = "tower-compat"))]
compile_error!("Pathway service APIs cannot be enabled with Tower compatibility; select pathway-service or a Tower-backed profile");

extern crate alloc;
extern crate no_std_compat as std;
#[cfg(all(feature = "framework-flow", feature = "executor_tokio"))]
pub use flow_http_server::{
    create_flow_http_service, create_flow_http_service_with_shutdown, serve_flow_http_with_policy,
    serve_flow_http_with_policy_readiness,
};
#[cfg(all(
    feature = "framework-flow",
    feature = "executor_tokio",
    feature = "tls"
))]
pub use flow_https_server::{
    create_flow_https_service, create_flow_https_service_with_shutdown,
    create_flow_https_with_mode, create_flow_https_with_mode_readiness,
    serve_flow_https_on_listener,
};

#[cfg(all(feature = "framework-flow", feature = "executor_tokio", feature = "ws"))]
mod flow_websocket_upgrade;
#[cfg(all(
    feature = "pathway",
    feature = "framework-flow",
    feature = "executor_tokio",
    not(feature = "framework-axum")
))]
mod pathway_request_scope;
// Transport internals are shared across backends and can be unused in builds
// that expose middleware contracts without a server listener.
#[cfg_attr(
    not(all(feature = "executor_tokio", any(feature = "framework-axum", feature = "framework-flow"))),
    allow(dead_code)
)]
mod server_core;
#[cfg(feature = "tower-compat")]
mod tower_dispatch;

#[cfg(all(feature = "controller", feature = "executor_tokio"))]
mod controller_shutdown;
#[cfg(all(feature = "controller", feature = "executor_tokio"))]
use controller_shutdown::observe_shutdown_signal;

use core::marker::PhantomData;
use core::str::FromStr;
use std::prelude::v1::*;

/// Error types for server operations.
pub mod error;
pub use error::{ProductOSServerError, Result as ServerResult};

/// Server configuration types (Network, Certificate, Compression, ServerConfig)
pub mod config;
pub use config::{
    Certificate, CertificateFiles, CertificateFilesKind, Compression, Http3Config, Network,
    ServerConfig, TlsMode,
};

#[cfg(all(
    feature = "tls",
    feature = "executor_tokio",
    feature = "framework-axum"
))]
mod https_server;

#[cfg(all(
    feature = "executor_tokio",
    any(feature = "framework-axum", feature = "framework-flow")
))]
mod response_advertisement;

#[cfg(all(
    feature = "http3",
    any(feature = "framework-axum", feature = "framework-flow")
))]
mod http3_integration;
#[cfg(all(
    feature = "http3",
    any(feature = "framework-axum", feature = "framework-flow")
))]
mod http3_server;
#[cfg(all(
    feature = "http3",
    any(feature = "framework-axum", feature = "framework-flow")
))]
mod http3_transport;
#[cfg(all(
    feature = "http3",
    any(feature = "framework-axum", feature = "framework-flow")
))]
pub use http3_server::Http3InformationalResponses;
#[cfg(all(
    feature = "http3",
    feature = "ws",
    any(feature = "framework-axum", feature = "framework-flow")
))]
mod http3_websocket;
#[cfg(all(
    feature = "http3",
    feature = "ws",
    any(feature = "framework-axum", feature = "framework-flow")
))]
pub use http3_websocket::Http3WebSocket;
#[cfg(all(
    feature = "http3",
    feature = "ws",
    any(feature = "framework-axum", feature = "framework-flow")
))]
pub use http3_websocket::Http3WebSocketUpgrade;

#[cfg(feature = "security_certificates")]
mod certificates;
mod security_middleware;

mod http_server;
#[cfg(all(feature = "executor_tokio", feature = "framework-axum"))]
pub use http_server::create_http_tokio_service_with_shutdown;
#[cfg(all(
    feature = "executor_tokio",
    feature = "framework-axum",
    feature = "tls"
))]
pub use https_server::create_https_tokio_service_with_alpn_and_log_trace_with_shutdown;

#[cfg(all(
    feature = "executor_tokio",
    any(feature = "framework-axum", feature = "framework-flow")
))]
mod connection_id;
#[cfg(any(
    feature = "controller",
    all(
        feature = "executor_tokio",
        any(feature = "framework-axum", feature = "framework-flow")
    )
))]
mod request_context;
#[cfg(all(
    feature = "executor_tokio",
    any(feature = "framework-axum", feature = "framework-flow")
))]
pub use connection_id::ConnectionId;
#[cfg(all(
    feature = "executor_tokio",
    any(feature = "framework-axum", feature = "framework-flow")
))]
mod listener_task_observation;
#[cfg(all(
    feature = "executor_tokio",
    any(
        feature = "framework-axum",
        all(feature = "framework-flow", feature = "http3")
    )
))]
mod request_body_observation;
#[cfg(all(
    feature = "executor_tokio",
    any(
        feature = "framework-axum",
        all(feature = "framework-flow", feature = "http3")
    )
))]
mod request_service_observation;
#[cfg(all(
    feature = "executor_tokio",
    any(
        feature = "framework-axum",
        all(feature = "framework-flow", feature = "http3")
    )
))]
mod response_body_observation;
#[cfg(all(
    feature = "executor_tokio",
    any(feature = "framework-axum", feature = "framework-flow")
))]
pub use listener_task_observation::ServerShutdown;
#[cfg(all(
    feature = "executor_tokio",
    any(feature = "framework-axum", feature = "framework-flow")
))]
mod tcp_io_registry;
mod unwind_observation;

/// Stable structured event descriptors emitted by Product OS Server.
pub mod events;

#[cfg(feature = "serverless-vercel")]
mod serverless;

#[cfg(feature = "serverless-vercel")]
pub use serverless::{rewrite_vercel_api_path, run_vercel, wait_until};

#[cfg(all(feature = "framework-flow", feature = "executor_tokio"))]
mod flow_http_server;

#[cfg(all(
    feature = "executor_tokio",
    any(feature = "framework-axum", feature = "framework-flow")
))]
mod upgrade_observation;
#[cfg(all(
    feature = "executor_tokio",
    any(feature = "framework-axum", feature = "framework-flow")
))]
pub use upgrade_observation::WebSocketUpgradeObserver;

#[cfg(all(
    feature = "framework-flow",
    feature = "tls",
    feature = "executor_tokio"
))]
mod flow_https_server;

#[cfg(all(feature = "framework-flow", feature = "executor_tokio"))]
fn into_flow_router<S>(
    router: product_os_router::ProductOSRouter<S>,
) -> product_os_flow::Router<S> {
    let product_os_router::ProductOSRouter::Flow(router) = router;
    #[cfg(feature = "flow_compiled_routes")]
    router.prepare_routes();
    router
}

#[cfg(feature = "cspolicy")]
mod csp;

#[cfg(feature = "controller")]
mod command_handler;

#[cfg(all(feature = "dual_server", feature = "framework-axum"))]
mod dual_server;
#[cfg(all(feature = "dual_server", feature = "framework-axum"))]
pub use dual_server::create_dual_tokio_service_with_shutdown;
#[cfg(feature = "controller")]
mod feature_handler;

#[cfg(any(
    all(feature = "framework-axum", feature = "core", feature = "controller"),
    all(
        feature = "executor_tokio",
        any(feature = "framework-axum", feature = "framework-flow")
    )
))]
mod server_executor;

#[cfg(any(
    feature = "oidc",
    feature = "authentication",
    feature = "content",
    feature = "service_handler"
))]
mod features_services;

use std::collections::BTreeMap;

use std::sync::Arc;

#[cfg(feature = "controller")]
use parking_lot::Mutex;

macro_rules! native_use {
    ($($path:tt)*) => {
        #[cfg(any(feature = "legacy-api", all(feature = "framework-flow", not(any()), not(feature = "framework-axum"))))]
        pub use $($path)*;
        #[cfg(not(any(feature = "legacy-api", all(feature = "framework-flow", not(any()), not(feature = "framework-axum")))))]
        #[allow(unused_imports)]
        use $($path)*;
    };
}

// Framework-independent exports remain available for every backend.
/// Backend-independent HTTP, handler and extractor contracts.
pub use product_os_router::shared;
pub use product_os_router::shared::Uri;
#[cfg(feature = "tower-compat")]
pub use product_os_router::{service_fn, Layer, Service, ServiceBuilder, ServiceExt};
pub use product_os_router::{
    BodyBytes, Bytes, HeaderMap, HeaderName, HeaderValue, Method, ProductOSRouter,
    ProductOSRouterError, Request, RequestParts, Response, ResponseParts, Scheme, StatusCode,
};

#[cfg(feature = "framework-axum")]
native_use!(product_os_router::backend::{Body, BoxError, ConnectInfo, Form, Handler, HttpBody,
    IntoResponse, Json, Path, Query, State});

#[cfg(all(any(), not(feature = "framework-axum")))]
native_use!(product_os_router::backend::{Body, BoxError, ClientAddr, ConnectInfo, Form, Handler,
    HttpBody, IntoResponse, Json, Path, Query, State});

#[cfg(all(
    feature = "framework-flow",
    not(feature = "framework-axum"),
    not(any())
))]
pub use product_os_router::backend::{
    Body, BoxError, ClientAddr, ConnectInfo, Form, Handler, HttpBody, IntoResponse, Json, Path,
    Query, State,
};

#[cfg(feature = "sse")]
native_use!(product_os_router::backend::{Event, KeepAlive, Sse});

#[cfg(feature = "ws")]
native_use!(product_os_router::backend::{Message, WebSocket});

#[cfg(feature = "ws")]
native_use!(product_os_router::backend::WebSocketUpgrade);

#[cfg(feature = "core")]
native_use!(product_os_router::backend::Extension);

#[cfg(any(
    feature = "controller",
    all(feature = "extract_headers", not(feature = "framework-axum"))
))]
native_use!(product_os_router::backend::Headers);
#[cfg(any(
    feature = "controller",
    all(feature = "extract_headers", not(feature = "framework-axum"))
))]
native_use!(product_os_router::backend::Headers as TypedHeader);

native_use!(product_os_router::backend::{from_fn, from_fn_with_state, Next, RequestId, TraceContext});

#[cfg(feature = "tower-middleware")]
pub use product_os_router::middleware::*;

#[cfg(all(feature = "middleware", not(feature = "tower-middleware")))]
pub use product_os_router::{
    BeforeResult, BeforeResultBoxBody, ProductOSMiddleware, ProductOSMiddlewareAsync,
    ProductOSMiddlewareBoxBody, ProductOSMiddlewareBoxBodyAsync, ProductOSMiddlewareSync,
    RequestData,
};

/// Native backend types for transport integrations.
pub mod backend {
    #[cfg(all(feature = "dual_server", feature = "framework-axum"))]
    pub use super::create_dual_tokio_service_with_shutdown;
    #[cfg(all(feature = "executor_tokio", feature = "framework-axum"))]
    pub use super::create_http_tokio_service_with_shutdown;
    #[cfg(all(
        feature = "executor_tokio",
        feature = "framework-axum",
        feature = "tls"
    ))]
    pub use super::create_https_tokio_service_with_alpn_and_log_trace_with_shutdown;
    #[cfg(all(feature = "framework-flow", feature = "executor_tokio"))]
    pub use super::flow_http_server::create_flow_http_service_with_shutdown;
    #[cfg(all(
        feature = "framework-flow",
        feature = "executor_tokio",
        feature = "tls"
    ))]
    pub use super::flow_https_server::create_flow_https_service_with_shutdown;
    #[cfg(feature = "http3")]
    pub use super::Http3InformationalResponses;
    pub use super::{
        config, error, events, Certificate, CertificateFiles, CertificateFilesKind, Compression,
        ExecutorType, Http3Config, Network, ProductOSServer, ProductOSServerError, ServerConfig,
        ServerResult, TlsMode,
    };
    #[cfg(feature = "serverless-vercel")]
    pub use super::{rewrite_vercel_api_path, run_vercel, wait_until};
    #[cfg(feature = "executor_tokio")]
    pub use super::{ConnectionId, ServerShutdown, WebSocketUpgradeObserver};
    #[cfg(all(feature = "http3", feature = "ws"))]
    pub use super::{Http3WebSocket, Http3WebSocketUpgrade};
    #[cfg(any(
        feature = "controller",
        all(feature = "extract_headers", not(feature = "framework-axum"))
    ))]
    pub use product_os_router::backend::Headers as TypedHeader;
    pub use product_os_router::backend::*;
}

/// Opt-in native API for existing applications.
#[cfg(feature = "legacy-api")]
pub mod legacy {
    pub use super::backend::*;
}

#[cfg(feature = "controller")]
use product_os_command_control::ProductOSController;

#[cfg(feature = "controller")]
use product_os_store::{ProductOSKeyValueStore, ProductOSRelationalStore};

#[cfg(all(feature = "core", feature = "framework-axum", feature = "legacy-api"))]
use axum::routing::Route;

#[cfg(feature = "framework-axum")]
use product_os_router::backend::Router as AxumRouter;

#[cfg(all(feature = "tower-compression", feature = "framework-axum"))]
use tower_http::compression::CompressionLayer;

#[cfg(any(feature = "csrf", feature = "tower-csrf"))]
pub use product_os_router::{CsrfConfig, CsrfError, CsrfKey, CsrfToken, CsrfWrapper};

#[cfg(feature = "executor_tokio")]
use product_os_async_executor::TokioExecutor;

#[cfg(feature = "security_certificates")]
use crate::certificates::ProductOSServerCertificates;
#[allow(unused_imports)]
use product_os_async_executor::Executor;

/// Default timeout for controller lock acquisition (10 seconds).
#[cfg(feature = "controller")]
pub(crate) const CONTROLLER_LOCK_TIMEOUT: core::time::Duration =
    core::time::Duration::from_secs(10);

// The CSRF layer supplies a token for application-level verification.
// Reject configurations that cannot supply that token on this backend.
fn security_error(security: &product_os_security::Security) -> Option<&'static str> {
    if security.enable && security.csrf && !cfg!(any(feature = "csrf", feature = "tower-csrf")) {
        Some("CSRF token support is unavailable for this backend or Cargo feature set")
    } else {
        None
    }
}

fn configured_security_error(config: &crate::config::ServerConfig) -> Option<&'static str> {
    config.security.as_ref().and_then(|value| {
        match serde_json::from_value::<product_os_security::Security>(value.clone()) {
            Ok(security) => security_error(&security),
            Err(_) => Some("Invalid security configuration"),
        }
    })
}

#[cfg(feature = "executor_tokio")]
async fn await_listener_readiness(
    readiness: tokio::sync::oneshot::Receiver<Result<(), std::io::Error>>,
    listener: &'static str,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    match readiness.await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(Box::new(error)),
        Err(_) => Err(Box::new(std::io::Error::other(alloc::format!(
            "{listener} listener task exited before becoming ready"
        )))),
    }
}

/// Applies response compression middleware to a router.
///
/// This helper is used by both the constructor and `set_compression` to avoid duplication.
/// Note: `DecompressionLayer` was intentionally removed -- it decompresses *responses*
/// (client-side concern) and was undoing the server's compression.  If server-side
/// request-body decompression is ever needed, use `RequestDecompressionLayer` instead.
#[cfg(all(feature = "tower-compression", feature = "framework-axum"))]
fn apply_compression<S: Clone + Send + Sync + 'static>(
    router: &mut ProductOSRouter<S>,
    compression_config: &crate::config::Compression,
    _log_trace: &product_os_log_trace::LogTrace,
) {
    if !compression_config.enable {
        return;
    }
    let mut compression = CompressionLayer::new();
    if compression_config.gzip {
        compression = compression.gzip(true);
    }
    if compression_config.deflate {
        compression = compression.deflate(true);
    }
    if compression_config.brotli {
        compression = compression.br(true);
    }
    router.add_backend_middleware(compression);
}

#[cfg(all(
    feature = "tower-compression",
    feature = "framework-flow",
    feature = "tower-service",
    not(feature = "framework-axum"),
))]
fn apply_compression<S: Clone + Send + Sync + 'static>(
    router: &mut ProductOSRouter<S>,
    compression_config: &crate::config::Compression,
    _log_trace: &product_os_log_trace::LogTrace,
) {
    if !compression_config.enable {
        return;
    }
    use product_os_router::{TowerCompressionConfig, TowerCompressionLayer};
    let config = TowerCompressionConfig {
        min_size: 256,
        gzip: compression_config.gzip,
        brotli: compression_config.brotli,
        zstd: false,
        deflate: compression_config.deflate,
    };
    router.add_backend_middleware(TowerCompressionLayer::new(config));
}

#[cfg(all(
    feature = "compression",
    feature = "framework-flow",
    feature = "pathway-service",
    not(feature = "framework-axum"),
))]
fn apply_compression<S: Clone + Send + Sync + 'static>(
    router: &mut ProductOSRouter<S>,
    compression_config: &crate::config::Compression,
    _log_trace: &product_os_log_trace::LogTrace,
) {
    if !compression_config.enable {
        return;
    }
    let config = product_os_router::CompressionConfig {
        min_size: 256,
        gzip: compression_config.gzip,
        brotli: compression_config.brotli,
        zstd: false,
        deflate: compression_config.deflate,
    };
    router.add_compression_wrapper(config);
}

/// Specifies which async executor implementation to use for the server.
///
/// Currently, only Tokio is fully supported. Embassy is reserved for future
/// embedded system support.
pub enum ExecutorType {
    /// Use the Tokio async runtime. This is the recommended and fully-supported executor.
    Tokio,
    /// Use the Embassy async runtime (for embedded / no_std environments).
    /// **Note:** Embassy support is experimental and not yet fully implemented.
    Embassy,
}

/// The main server struct for Product OS Server
///
/// `ProductOSServer` provides a complete web server implementation with support for:
/// - HTTP and HTTPS protocols
/// - Routing and middleware
/// - TLS/SSL via rustls
/// - WebSockets and Server-Sent Events
/// - Command-and-control distributed networking (with `controller` feature)
/// - Compression, CORS, CSRF, and security headers
///
/// # Type Parameters
///
/// - `S`: The shared state type (must be `Clone + Send + Sync + 'static`)
/// - `E`: The executor type implementing `Executor` traits
/// - `X`: The underlying executor context type
///
/// # Examples
///
/// ## Basic HTTP Server
///
/// ```no_run
/// use product_os_server::{ProductOSServer, StatusCode, Response};
/// use product_os_server::shared::Body;
/// use product_os_server::ServerConfig;
/// use product_os_async_executor::TokioExecutor;
///
/// # #[cfg(feature = "executor_tokio")]
/// # async fn example() {
/// let config = ServerConfig::new();
/// let mut server: ProductOSServer<(), TokioExecutor, _> =
///     ProductOSServer::new_with_config(config);
///
/// async fn handler() -> Result<Response<Body>, StatusCode> {
///     Ok(Response::new(Body::empty()))
/// }
///
/// server.add_get("/", handler);
/// # }
/// ```
///
/// ## Server with Shared State
///
/// ```no_run
/// use product_os_server::{ProductOSServer, StatusCode, Response};
/// use product_os_server::ServerConfig;
/// use product_os_async_executor::TokioExecutor;
///
/// # #[cfg(feature = "executor_tokio")]
/// # async fn example() {
/// #[derive(Clone)]
/// struct AppState {
///     counter: std::sync::Arc<parking_lot::Mutex<i32>>,
/// }
///
/// let state = AppState {
///     counter: std::sync::Arc::new(parking_lot::Mutex::new(0)),
/// };
///
/// let config = ServerConfig::new();
/// let mut server: ProductOSServer<AppState, TokioExecutor, _> =
///     ProductOSServer::new_with_state_with_config(config, state);
/// # }
/// ```
pub struct ProductOSServer<S, E, X>
where
    E: product_os_async_executor::Executor<X>
        + product_os_async_executor::ExecutorPerform<X>
        + product_os_async_executor::Timer,
{
    router: ProductOSRouter<S>,

    /// Consumer-supplied event handler. Product OS Server never installs a
    /// process-global tracing subscriber.
    log_trace: product_os_log_trace::LogTrace,

    #[cfg(all(
        feature = "executor_tokio",
        any(feature = "framework-axum", feature = "framework-flow")
    ))]
    listener_shutdown: Option<ServerShutdown>,

    config: crate::config::ServerConfig,
    security_error: Option<&'static str>,
    security_policy: security_middleware::SecurityPolicy,
    #[cfg(feature = "security_certificates")]
    certificates: product_os_security::certificates::Certificates,

    #[cfg(feature = "controller")]
    controller: Option<Arc<Mutex<ProductOSController>>>,

    #[allow(dead_code)]
    executor: Arc<E>,
    executor_underlying: PhantomData<X>,

    #[cfg(any(feature = "compression", feature = "tower-compression"))]
    compression_applied: bool,
}

#[cfg(feature = "executor_tokio")]
impl<X> ProductOSServer<(), TokioExecutor, X>
where
    TokioExecutor: product_os_async_executor::Executor<X>,
    TokioExecutor: product_os_async_executor::ExecutorPerform<X>,
{
    /// Creates a new server with the given configuration and no shared state.
    ///
    /// This is a convenience constructor for Tokio-based servers that automatically
    /// creates and initializes the Tokio executor.
    ///
    /// # Arguments
    ///
    /// * `config` - Server configuration including network settings, security options, etc.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use product_os_server::ProductOSServer;
    /// use product_os_server::ServerConfig;
    /// use product_os_async_executor::TokioExecutor;
    ///
    /// # #[cfg(feature = "executor_tokio")]
    /// # fn example() {
    /// let config = ServerConfig::new();
    /// let server: ProductOSServer<(), TokioExecutor, _> =
    ///     ProductOSServer::new_with_config(config);
    /// # }
    /// ```
    #[allow(clippy::panic)]
    pub fn new_with_config(config: crate::config::ServerConfig) -> Self {
        let executor = match TokioExecutor::context_sync() {
            Ok(exec) => Arc::new(exec),
            Err(e) => ::std::panic!(
                "Failed to create Tokio executor context: {:?}. Ensure a Tokio runtime is active.",
                e
            ),
        };
        ProductOSServer::new_with_executor_with_state_with_config(Some(executor), config, ())
    }

    /// Creates a new server with default configuration and no shared state.
    ///
    /// This constructor uses default configuration settings and creates a Tokio executor.
    ///
    /// # Arguments
    ///
    /// * `executor` - Optional executor Arc. If None, a new executor will be created.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use product_os_server::ProductOSServer;
    /// use product_os_async_executor::TokioExecutor;
    ///
    /// # #[cfg(feature = "executor_tokio")]
    /// # fn example() {
    /// let server: ProductOSServer<(), TokioExecutor, _> =
    ///     ProductOSServer::new(None);
    /// # }
    /// ```
    #[allow(clippy::panic)]
    pub fn new(_executor: Option<Arc<TokioExecutor>>) -> Self {
        let executor = match TokioExecutor::context_sync() {
            Ok(exec) => Arc::new(exec),
            Err(e) => ::std::panic!(
                "Failed to create Tokio executor context: {:?}. Ensure a Tokio runtime is active.",
                e
            ),
        };
        ProductOSServer::new_with_executor_with_state(Some(executor), ())
    }
}

impl<E, X> ProductOSServer<(), E, X>
where
    E: product_os_async_executor::Executor<X>
        + product_os_async_executor::ExecutorPerform<X>
        + product_os_async_executor::Timer
        + 'static,
{
    /// Creates a new server with a custom executor and configuration.
    ///
    /// This constructor allows specifying a custom executor for handling async operations.
    ///
    /// # Arguments
    ///
    /// * `executor` - Optional executor Arc. If None, will panic.
    /// * `config` - Server configuration
    pub fn new_with_executor_with_config(
        executor: Option<Arc<E>>,
        config: crate::config::ServerConfig,
    ) -> Self {
        ProductOSServer::new_with_executor_with_state_with_config(executor, config, ())
    }

    /// Creates a new server with a custom executor and default configuration.
    ///
    /// # Arguments
    ///
    /// * `executor` - Optional executor Arc. If None, will panic.
    pub fn new_with_executor(executor: Option<Arc<E>>) -> Self {
        ProductOSServer::new_with_executor_with_state(executor, ())
    }

    #[cfg(feature = "controller")]
    /// Adds a feature to the server.
    ///
    /// # Panics
    ///
    /// Panics if no controller is configured. Use `try_add_feature` for a non-panicking alternative.
    #[deprecated(
        since = "0.0.53",
        note = "Use try_add_feature which returns Result instead of panicking"
    )]
    pub async fn add_feature(
        &mut self,
        feature_arc: Arc<dyn product_os_capabilities::Feature>,
        base_path: Option<String>,
    ) {
        self.try_add_feature(feature_arc, base_path)
            .await
            .unwrap_or_else(|e| ::std::panic!("{}", e));
    }

    #[cfg(feature = "controller")]
    /// Adds a feature to the server, returning an error if no controller is configured.
    ///
    /// Features provide modular functionality that can be dynamically added to the server.
    /// Requires the `controller` feature. HTTP endpoints use the selected backend.
    ///
    /// # Arguments
    ///
    /// * `feature_arc` - Arc-wrapped feature implementation
    /// * `base_path` - Optional base path for mounting the feature's routes
    ///
    /// # Errors
    ///
    /// Returns `ControllerError` if no controller is configured on the server.
    pub async fn try_add_feature(
        &mut self,
        feature_arc: Arc<dyn product_os_capabilities::Feature>,
        base_path: Option<String>,
    ) -> crate::error::Result<()> {
        match &self.controller {
            None => Err(ProductOSServerError::ControllerError {
                operation: "add_feature".to_string(),
                message: alloc::format!(
                    "Feature {} failed to add to server: no controller",
                    feature_arc.identifier()
                ),
            }),
            Some(c) => {
                let controller_unlocked = c.clone();
                let mut controller = controller_unlocked.lock();

                let feature_base_path = base_path.unwrap_or_default();

                controller
                    .add_feature(feature_arc.clone(), feature_base_path, &mut self.router)
                    .await;
                events::emit_operation_completed(&self.log_trace, "controller", "feature_added");
                Ok(())
            }
        }
    }

    #[cfg(feature = "controller")]
    /// Adds a mutable feature to the server.
    ///
    /// # Panics
    ///
    /// Panics if no controller is configured. Use `try_add_feature_mut` for a non-panicking alternative.
    #[deprecated(
        since = "0.0.53",
        note = "Use try_add_feature_mut which returns Result instead of panicking"
    )]
    pub async fn add_feature_mut(
        &mut self,
        feature_arc_mut: Arc<Mutex<dyn product_os_capabilities::Feature>>,
        base_path: Option<String>,
    ) {
        self.try_add_feature_mut(feature_arc_mut, base_path)
            .await
            .unwrap_or_else(|e| ::std::panic!("{}", e));
    }

    #[cfg(feature = "controller")]
    /// Adds a mutable feature to the server, returning an error if no controller is configured.
    ///
    /// Similar to `try_add_feature`, but accepts a mutable feature wrapped in an `Arc<Mutex>`.
    ///
    /// # Arguments
    ///
    /// * `feature_arc_mut` - Arc-wrapped mutex containing the feature implementation
    /// * `base_path` - Optional base path for mounting the feature's routes
    ///
    /// # Errors
    ///
    /// Returns `ControllerError` if no controller is configured on the server.
    pub async fn try_add_feature_mut(
        &mut self,
        feature_arc_mut: Arc<Mutex<dyn product_os_capabilities::Feature>>,
        base_path: Option<String>,
    ) -> crate::error::Result<()> {
        match &self.controller {
            None => {
                let feature_locked = feature_arc_mut.lock();
                Err(ProductOSServerError::ControllerError {
                    operation: "add_feature_mut".to_string(),
                    message: alloc::format!(
                        "Feature {} failed to add to server: no controller",
                        feature_locked.identifier()
                    ),
                })
            }
            Some(c) => {
                let controller_unlocked = c.clone();
                let mut controller = controller_unlocked.lock();

                let feature_base_path = base_path.unwrap_or_default();

                controller
                    .add_feature_mut(feature_arc_mut.clone(), feature_base_path, &mut self.router)
                    .await;
                events::emit_operation_completed(
                    &self.log_trace,
                    "controller",
                    "mutable_feature_added",
                );
                Ok(())
            }
        }
    }
}

#[cfg(feature = "executor_tokio")]
impl<S, X> ProductOSServer<S, TokioExecutor, X>
where
    S: Clone + Send + Sync + 'static,
    TokioExecutor: product_os_async_executor::Executor<X>,
    TokioExecutor: product_os_async_executor::ExecutorPerform<X>,
{
    /// Creates a new server with state and configuration (Tokio executor).
    ///
    /// # Arguments
    ///
    /// * `config` - Server configuration
    /// * `state` - Shared state available to all handlers
    #[allow(clippy::panic)]
    pub fn new_with_state_with_config(config: crate::config::ServerConfig, state: S) -> Self {
        let executor = match TokioExecutor::context_sync() {
            Ok(exec) => Arc::new(exec),
            Err(e) => ::std::panic!(
                "Failed to create Tokio executor context: {:?}. Ensure a Tokio runtime is active.",
                e
            ),
        };
        ProductOSServer::new_with_executor_with_state_with_config(Some(executor), config, state)
    }

    /// Creates a server with its consumer event hook available during setup.
    #[allow(clippy::panic)]
    pub fn new_with_state_with_config_and_log_trace(
        config: crate::config::ServerConfig,
        state: S,
        log_trace: product_os_log_trace::LogTrace,
    ) -> Self {
        let executor = match TokioExecutor::context_sync() {
            Ok(exec) => Arc::new(exec),
            Err(e) => ::std::panic!(
                "Failed to create Tokio executor context: {:?}. Ensure a Tokio runtime is active.",
                e
            ),
        };
        ProductOSServer::new_with_executor_with_state_with_config_and_log_trace(
            Some(executor),
            config,
            state,
            log_trace,
        )
    }

    /// Creates a new server with state and default configuration (Tokio executor).
    ///
    /// # Arguments
    ///
    /// * `state` - Shared state available to all handlers
    #[allow(clippy::panic)]
    pub fn new_with_state(state: S) -> Self {
        let executor = match TokioExecutor::context_sync() {
            Ok(exec) => Arc::new(exec),
            Err(e) => ::std::panic!(
                "Failed to create Tokio executor context: {:?}. Ensure a Tokio runtime is active.",
                e
            ),
        };
        ProductOSServer::new_with_executor_with_state(Some(executor), state)
    }
}

impl<S, E, X> ProductOSServer<S, E, X>
where
    S: Clone + Send + Sync + 'static,
    E: product_os_async_executor::Executor<X>
        + product_os_async_executor::ExecutorPerform<X>
        + product_os_async_executor::Timer
        + 'static,
{
    /// Creates a new server with custom executor, state, and configuration.
    ///
    /// This is the most flexible constructor, allowing full customization of executor,
    /// state, and configuration.
    ///
    /// # Arguments
    ///
    /// * `executor` - Optional executor Arc. If None, will panic.
    /// * `config` - Server configuration including network, security, compression settings
    /// * `state` - Shared state that will be available to all handlers
    #[allow(clippy::panic)]
    pub fn new_with_executor_with_state_with_config(
        executor: Option<Arc<E>>,
        config: crate::config::ServerConfig,
        state: S,
    ) -> Self {
        Self::new_with_executor_with_state_with_config_and_log_trace(
            executor,
            config,
            state,
            product_os_log_trace::LogTrace::noop(),
        )
    }

    /// Creates a server with an explicitly injected consumer event hook.
    /// The hook is available to configured stores before their initial connection.
    #[allow(clippy::panic)]
    pub fn new_with_executor_with_state_with_config_and_log_trace(
        executor: Option<Arc<E>>,
        config: crate::config::ServerConfig,
        state: S,
        log_trace: product_os_log_trace::LogTrace,
    ) -> Self {
        let mut router = ProductOSRouter::new_with_state(state);

        // Setup certificates
        #[cfg(feature = "security_certificates")]
        let certificates = ProductOSServerCertificates::setup_certificates_with_mode(
            &config.certificate,
            log_trace.clone(),
            config.tls_mode,
        );

        // Parse security config from raw JSON
        let security_config: Option<product_os_security::Security> =
            config.security.as_ref().and_then(|v| {
                serde_json::from_value(v.clone())
                    .map_err(|error| {
                        events::emit_operation_failed(
                            &log_trace,
                            "configuration",
                            "parse_security",
                            "invalid_json",
                        );
                        error
                    })
                    .ok()
            });
        let security_policy = security_middleware::SecurityPolicy::new();
        security_policy.update(
            security_config.as_ref(),
            &config.network.host,
            config.is_secure(),
            configured_security_error(&config).is_some(),
        );
        security_policy.install(&mut router);

        #[cfg(feature = "controller")]
        let mut option_controller_mutex = None;

        #[cfg(feature = "controller")]
        {
            // Parse command_control and store configs from raw JSON
            let cc_config: Option<product_os_command_control::CommandControl> =
                config.command_control.as_ref().and_then(|v| {
                    serde_json::from_value(v.clone())
                        .map_err(|error| {
                            events::emit_operation_failed(
                                &log_trace,
                                "configuration",
                                "parse_command_control",
                                "invalid_json",
                            );
                            error
                        })
                        .ok()
                });
            let store_config: Option<product_os_store::Stores> =
                config.store.as_ref().and_then(|v| {
                    serde_json::from_value(v.clone())
                        .map_err(|error| {
                            events::emit_operation_failed(
                                &log_trace,
                                "configuration",
                                "parse_store",
                                "invalid_json",
                            );
                            error
                        })
                        .ok()
                });

            match &cc_config {
                None => {}
                Some(command_control) => {
                    if command_control.enable {
                        // Setup stores
                        match &store_config {
                            None => {}
                            Some(store) => {
                                match &store.key_value {
                                    None => {}
                                    Some(key_value_config) => {
                                        if let Ok(mut key_value) =
                                            ProductOSKeyValueStore::try_new(key_value_config)
                                                .map_err(|_| {
                                                    events::emit_operation_failed(
                                                        &log_trace,
                                                        "store",
                                                        "key_value_create",
                                                        "configuration_error",
                                                    );
                                                })
                                        {
                                            key_value.set_log_trace(log_trace.clone());
                                            match key_value.connect() {
                                                Ok(_) => {
                                                    events::emit_operation_completed(
                                                        &log_trace,
                                                        "store",
                                                        "key_value_connect",
                                                    );
                                                }
                                                Err(_) => {
                                                    events::emit_operation_failed(
                                                        &log_trace,
                                                        "store",
                                                        "key_value_connect",
                                                        "backend_error",
                                                    );
                                                }
                                            }
                                            key_value.set_group("product-os-node");

                                            let key_value_store = Arc::new(key_value);

                                            if let Some(relational_config) = &store.relational {
                                                if let Ok(mut relational) =
                                                    ProductOSRelationalStore::try_new(
                                                        relational_config,
                                                    )
                                                    .map_err(|_| {
                                                        events::emit_operation_failed(
                                                            &log_trace,
                                                            "store",
                                                            "relational_create",
                                                            "configuration_error",
                                                        );
                                                    })
                                                {
                                                    relational.set_log_trace(log_trace.clone());
                                                    match relational.connect_sync() {
                                                        Ok(_) => {
                                                            events::emit_operation_completed(
                                                                &log_trace,
                                                                "store",
                                                                "relational_connect",
                                                            );
                                                        }
                                                        Err(_) => {
                                                            events::emit_operation_failed(
                                                                &log_trace,
                                                                "store",
                                                                "relational_connect",
                                                                "backend_error",
                                                            );
                                                        }
                                                    };

                                                    // ----- Add Route Handlers

                                                    {
                                                        router.add_extension(log_trace.clone());
                                                        command_handler::command_responder(
                                                            &mut router,
                                                        );
                                                        feature_handler::feature_responder(
                                                            &mut router,
                                                            None,
                                                        );
                                                    }

                                                    // ----- Add Middleware

                                                    #[cfg(any(
                                                        feature = "postgres_store",
                                                        feature = "sqlite_store"
                                                    ))]
                                                    let controller = ProductOSController::new(
                                                        command_control.clone(),
                                                        certificates.clone(),
                                                        Some(key_value_store.clone()),
                                                        Some(Arc::new(relational)),
                                                    )
                                                    .with_log_trace(log_trace.clone());
                                                    #[cfg(not(any(
                                                        feature = "postgres_store",
                                                        feature = "sqlite_store"
                                                    )))]
                                                    let controller = {
                                                        let _ = relational;
                                                        ProductOSController::new(
                                                            command_control.clone(),
                                                            certificates.clone(),
                                                            Some(key_value_store.clone()),
                                                            None,
                                                        )
                                                        .with_log_trace(log_trace.clone())
                                                    };
                                                    let controller_mutex =
                                                        Arc::new(Mutex::new(controller));

                                                    router.add_extension(controller_mutex.clone());
                                                    events::emit_operation_completed(
                                                        &log_trace,
                                                        "server",
                                                        "controller_initialized",
                                                    );
                                                    option_controller_mutex =
                                                        Some(controller_mutex);
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let executor = match executor {
            Some(exec) => exec,
            None => {
                match events::acquire_default_executor(&log_trace, E::context_sync) {
                    Ok(exec) => Arc::new(exec),
                    Err(e) => ::std::panic!("Failed to create default executor context: {:?}. An executor must be available.", e),
                }
            }
        };

        // Return Server
        Self {
            router,

            log_trace,

            #[cfg(all(
                feature = "executor_tokio",
                any(feature = "framework-axum", feature = "framework-flow")
            ))]
            listener_shutdown: Some(ServerShutdown::new(std::time::Duration::from_secs(
                config.http3.shutdown_grace_secs,
            ))),

            security_error: configured_security_error(&config),
            security_policy,
            config,
            #[cfg(feature = "security_certificates")]
            certificates,

            #[cfg(feature = "controller")]
            controller: option_controller_mutex,

            executor,
            executor_underlying: PhantomData,

            #[cfg(any(feature = "compression", feature = "tower-compression"))]
            compression_applied: false,
        }
    }

    /// Creates a new server with custom executor and state.
    ///
    /// Uses default configuration.
    ///
    /// # Arguments
    ///
    /// * `executor` - Optional executor Arc. If None, will panic.
    /// * `state` - Shared state available to all handlers
    #[allow(clippy::panic)]
    pub fn new_with_executor_with_state(executor: Option<Arc<E>>, state: S) -> Self {
        let config = crate::config::ServerConfig::new();

        let mut router = ProductOSRouter::new_with_state(state);
        let security_policy = security_middleware::SecurityPolicy::new();
        security_policy.install(&mut router);

        // Setup certificates
        #[cfg(feature = "security_certificates")]
        let certificates = ProductOSServerCertificates::setup_certificates_with_mode(
            &config.certificate,
            product_os_log_trace::LogTrace::noop(),
            config.tls_mode,
        );

        let executor = match executor {
            Some(exec) => exec,
            None => {
                match E::context_sync() {
                    Ok(exec) => Arc::new(exec),
                    Err(e) => ::std::panic!("Failed to create default executor context: {:?}. An executor must be available.", e),
                }
            }
        };

        // Return Server
        Self {
            router,

            log_trace: product_os_log_trace::LogTrace::noop(),

            #[cfg(all(
                feature = "executor_tokio",
                any(feature = "framework-axum", feature = "framework-flow")
            ))]
            listener_shutdown: Some(ServerShutdown::new(std::time::Duration::from_secs(
                config.http3.shutdown_grace_secs,
            ))),

            security_error: configured_security_error(&config),
            security_policy,
            config,
            #[cfg(feature = "security_certificates")]
            certificates,

            #[cfg(feature = "controller")]
            controller: None,

            executor,
            executor_underlying: PhantomData,

            #[cfg(any(feature = "compression", feature = "tower-compression"))]
            compression_applied: false,
        }
    }

    /// Injects the consuming application's event hook.
    ///
    /// This is explicit per-server configuration. The server does not install
    /// or modify a process-global tracing subscriber.
    pub fn set_log_trace(&mut self, log_trace: product_os_log_trace::LogTrace) {
        self.log_trace = log_trace;
        events::emit_log_trace_attached(&self.log_trace);
    }

    /// Configure a shared shutdown control before starting listeners.
    ///
    /// Each listener stops accepting and drains its tracked connection tasks
    /// when the control is requested. Background listeners report their
    /// results through the event hook. Controllers and upgraded application
    /// tasks require their own shutdown handling.
    #[cfg(all(
        feature = "executor_tokio",
        any(feature = "framework-axum", feature = "framework-flow")
    ))]
    pub fn set_listener_shutdown(&mut self, shutdown: Option<ServerShutdown>) {
        self.listener_shutdown = shutdown;
    }

    /// Return the shared shutdown control for listeners started by this server.
    #[cfg(all(
        feature = "executor_tokio",
        any(feature = "framework-axum", feature = "framework-flow")
    ))]
    pub fn shutdown_handle(&self) -> Option<ServerShutdown> {
        self.listener_shutdown.clone()
    }

    /// Returns the public TLS certificate chain configured for this server.
    ///
    /// This exposes certificate bytes only, never the corresponding private key.
    #[cfg(feature = "security_certificates")]
    pub fn tls_certificate_chain(&self) -> &[Vec<u8>] {
        &self.certificates.certificates
    }

    /// Sets or updates the TLS certificate configuration.
    ///
    /// # Arguments
    ///
    /// * `certificate_config` - Optional certificate configuration. If None, will generate self-signed.
    #[cfg(feature = "security_certificates")]
    pub fn set_certificate(&mut self, certificate_config: &Option<crate::config::Certificate>) {
        self.certificates = ProductOSServerCertificates::setup_certificates_with_mode(
            certificate_config,
            self.log_trace.clone(),
            self.config.tls_mode,
        );
    }

    #[cfg(any(
        feature = "framework-axum",
        all(feature = "framework-flow", feature = "executor_tokio")
    ))]
    fn validate_security(&self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        match self.security_error {
            Some(error) => Err(error.into()),
            None => Ok(()),
        }
    }

    /// Sets or updates the security configuration.
    ///
    /// This includes settings for security headers, CSRF protection, etc.
    ///
    /// # Arguments
    ///
    /// * `security` - Optional security configuration. If None, security features are disabled.
    pub fn set_security(&mut self, security: Option<product_os_security::Security>) {
        self.security_error = security.as_ref().and_then(security_error);
        self.security_policy.update(
            security.as_ref(),
            &self.config.network.host,
            self.config.is_secure(),
            self.security_error.is_some(),
        );
        self.config.security = security.and_then(|value| serde_json::to_value(value).ok());
    }

    /// Sets or updates the compression configuration.
    ///
    /// This configures the compression middleware for HTTP responses.
    /// Supports gzip, deflate, and brotli compression.
    ///
    /// # Arguments
    ///
    /// * `compression_config` - Optional compression configuration. If None, compression is disabled.
    #[cfg(any(feature = "compression", feature = "tower-compression"))]
    pub fn set_compression(&mut self, compression_config: Option<crate::config::Compression>) {
        if let Some(ref compress) = compression_config {
            apply_compression(&mut self.router, compress, &self.log_trace);
            self.compression_applied = true;
        }
    }

    /// Applies deferred compression middleware if configured but not yet applied.
    ///
    /// This must be called after all routes are registered (but before serving)
    /// because Axum's `Router::layer()` only wraps routes that already exist.
    #[cfg(any(feature = "compression", feature = "tower-compression"))]
    fn ensure_compression(&mut self) {
        if self.compression_applied {
            return;
        }
        if let Some(ref compress) = self.config.compression.clone() {
            apply_compression(&mut self.router, &compress, &self.log_trace);
            self.compression_applied = true;
        }
    }

    /// Sets or replaces the controller.
    ///
    /// # Arguments
    ///
    /// * `controller` - Optional controller mutex. If None, removes the controller.
    #[cfg(feature = "controller")]
    pub fn set_controller(&mut self, controller: Option<Arc<Mutex<ProductOSController>>>) {
        self.controller = controller;
    }

    /// Adds a service to the server.
    ///
    /// # Panics
    ///
    /// Panics if no controller is configured. Use `try_add_service` for a non-panicking alternative.
    #[cfg(feature = "controller")]
    #[deprecated(
        since = "0.0.54",
        note = "Use try_add_service which returns Result instead of panicking"
    )]
    pub async fn add_service(&mut self, service_arc: Arc<dyn product_os_capabilities::Service>) {
        self.try_add_service(service_arc)
            .await
            .unwrap_or_else(|e| ::std::panic!("{}", e));
    }

    /// Adds a service to the server, returning an error if no controller is configured.
    ///
    /// Services are background tasks that run alongside the server.
    ///
    /// # Arguments
    ///
    /// * `service_arc` - Arc-wrapped service implementation
    ///
    /// # Errors
    ///
    /// Returns `ControllerError` if no controller is configured on the server.
    #[cfg(feature = "controller")]
    pub async fn try_add_service(
        &mut self,
        service_arc: Arc<dyn product_os_capabilities::Service>,
    ) -> crate::error::Result<()> {
        match &self.controller {
            None => Err(ProductOSServerError::ControllerError {
                operation: "add_service".to_string(),
                message: alloc::format!(
                    "Service {} failed to add to server: no controller",
                    service_arc.identifier()
                ),
            }),
            Some(c) => {
                let controller_unlocked = c.clone();
                let mut controller = controller_unlocked.lock();

                controller.add_service(service_arc.clone()).await;
                events::emit_operation_completed(&self.log_trace, "controller", "service_added");
                Ok(())
            }
        }
    }

    /// Adds a mutable service to the server.
    ///
    /// # Panics
    ///
    /// Panics if no controller is configured. Use `try_add_service_mut` for a non-panicking alternative.
    #[cfg(feature = "controller")]
    #[deprecated(
        since = "0.0.54",
        note = "Use try_add_service_mut which returns Result instead of panicking"
    )]
    pub async fn add_service_mut(
        &mut self,
        service_arc_mut: Arc<Mutex<dyn product_os_capabilities::Service>>,
    ) {
        self.try_add_service_mut(service_arc_mut)
            .await
            .unwrap_or_else(|e| ::std::panic!("{}", e));
    }

    /// Adds a mutable service to the server, returning an error if no controller is configured.
    ///
    /// Similar to `try_add_service`, but accepts a mutable service wrapped in an `Arc<Mutex>`.
    ///
    /// # Arguments
    ///
    /// * `service_arc_mut` - Arc-wrapped mutex containing the service implementation
    ///
    /// # Errors
    ///
    /// Returns `ControllerError` if no controller is configured on the server.
    #[cfg(feature = "controller")]
    pub async fn try_add_service_mut(
        &mut self,
        service_arc_mut: Arc<Mutex<dyn product_os_capabilities::Service>>,
    ) -> crate::error::Result<()> {
        match &self.controller {
            None => {
                let service_locked = service_arc_mut.lock();
                Err(ProductOSServerError::ControllerError {
                    operation: "add_service_mut".to_string(),
                    message: alloc::format!(
                        "Service {} failed to add to server: no controller",
                        service_locked.identifier()
                    ),
                })
            }
            Some(c) => {
                let controller_unlocked = c.clone();
                let mut controller = controller_unlocked.lock();

                controller.add_service_mut(service_arc_mut.clone()).await;
                events::emit_operation_completed(
                    &self.log_trace,
                    "controller",
                    "mutable_service_added",
                );
                Ok(())
            }
        }
    }

    /*
    #[cfg(all(feature = "controller", feature = "support_feature_service"))]
    pub async fn add_feature_service(&mut self, feature_service_arc: Arc<dyn product_os_capabilities::FeatureService>, base_path: Option<String>) {
        self.add_feature(feature_service_arc.clone(), base_path);
        self.add_service(feature_service_arc);
    }

    #[cfg(all(feature = "controller", feature = "support_feature_service"))]
    pub async fn add_feature_service_mut(&mut self, feature_service_arc_mut: Arc<Mutex<dyn product_os_capabilities::FeatureService>>, base_path: Option<String>) {
        self.add_feature_mut(feature_service_arc_mut.clone(), base_path);
        self.add_service_mut(feature_service_arc_mut);
    }
    */

    /// Gets the controller.
    ///
    /// # Panics
    ///
    /// Panics if no controller is configured. Use `try_get_controller` for a non-panicking alternative.
    #[cfg(feature = "controller")]
    #[deprecated(
        since = "0.0.53",
        note = "Use try_get_controller which returns Result instead of panicking"
    )]
    pub fn get_controller(&self) -> Arc<Mutex<ProductOSController>> {
        self.try_get_controller()
            .unwrap_or_else(|e| ::std::panic!("{}", e))
    }

    /// Gets the controller, returning an error if none is configured.
    ///
    /// # Returns
    ///
    /// An `Arc<Mutex<ProductOSController>>` if a controller is configured.
    ///
    /// # Errors
    ///
    /// Returns `ControllerError` if no controller is configured.
    #[cfg(feature = "controller")]
    pub fn try_get_controller(&self) -> crate::error::Result<Arc<Mutex<ProductOSController>>> {
        match &self.controller {
            None => Err(ProductOSServerError::ControllerError {
                operation: "get_controller".to_string(),
                message: "No controller configured on this server".to_string(),
            }),
            Some(c) => Ok(c.clone()),
        }
    }

    /// Retrieves a mutable reference to the router.
    ///
    /// This allows direct manipulation of the underlying router for advanced use cases.
    ///
    /// # Returns
    ///
    /// A mutable reference to the `ProductOSRouter`.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_server::ProductOSServer;
    /// # use product_os_server::ServerConfig;
    /// # use product_os_async_executor::TokioExecutor;
    /// # #[cfg(feature = "executor_tokio")]
    /// # fn example() {
    /// # let config = ServerConfig::new();
    /// # let mut server: ProductOSServer<(), TokioExecutor, _> =
    /// #     ProductOSServer::new_with_config(config);
    /// let router = server.get_router();
    /// // Perform advanced router operations
    /// # }
    /// ```
    pub fn get_router(&mut self) -> &mut ProductOSRouter<S> {
        &mut self.router
    }

    /// Add a portable Tower layer.
    #[cfg(feature = "tower-compat")]
    pub fn add_middleware<L: product_os_router::shared::PortableLayer<S>>(&mut self, layer: L) {
        self.router.add_middleware(layer);
    }

    #[cfg(feature = "tower-cors")]
    /// Register a handler for a route with the server's CORS policy.
    pub fn add_cors_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: product_os_router::shared::Handler<T, S>,
        T: 'static,
    {
        self.router.add_cors_handler(path, method, handler);
    }

    #[cfg(feature = "tower-cors")]
    /// Register handlers for several CORS-enabled methods on one path.
    pub fn add_cors_handlers<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: product_os_router::shared::Handler<T, S>,
        T: 'static,
    {
        self.router.add_cors_handlers(path, handlers);
    }

    /// Add the configurable CORS wrapper to Flow's Pathway service.
    #[cfg(feature = "cors")]
    pub fn add_cors_wrapper(&mut self, config: product_os_router::CorsConfig) {
        self.router.add_cors_wrapper(config);
    }

    #[cfg(feature = "sse")]
    /// Register a portable handler for an SSE response.
    pub fn add_sse_handler<H, T>(&mut self, path: &str, handler: H)
    where
        H: product_os_router::shared::Handler<T, S>,
        T: 'static,
    {
        self.router.add_sse_handler(path, handler);
    }

    /// Register a portable method router.
    /// Register a portable method router at a path.
    pub fn add_route(&mut self, path: &str, route: product_os_router::shared::MethodRouter<S>) {
        self.router.add_route(path, route);
    }

    /// Set a portable method router to handle paths without a matching route.
    pub fn set_fallback(&mut self, route: product_os_router::shared::MethodRouter<S>) {
        self.router.set_fallback(route);
    }

    /// Register a portable handler for one HTTP method.
    pub fn add_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: product_os_router::shared::Handler<T, S>,
        T: 'static,
    {
        self.router.add_handler(path, method, handler);
    }

    /// Register a portable GET handler.
    pub fn add_get<H, T>(&mut self, path: &str, handler: H)
    where
        H: product_os_router::shared::Handler<T, S>,
        T: 'static,
    {
        self.router.add_get(path, handler);
    }

    /// Register a portable POST handler.
    pub fn add_post<H, T>(&mut self, path: &str, handler: H)
    where
        H: product_os_router::shared::Handler<T, S>,
        T: 'static,
    {
        self.router.add_post(path, handler);
    }

    /// Register portable handlers for several methods on one path.
    pub fn add_handlers<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: product_os_router::shared::Handler<T, S>,
        T: 'static,
    {
        self.router.add_handlers(path, handlers);
    }

    /// Register a portable handler for requests without a matching route.
    pub fn set_fallback_handler<H, T>(&mut self, handler: H)
    where
        H: product_os_router::shared::Handler<T, S>,
        T: 'static,
    {
        self.router.set_fallback_handler(handler);
    }

    #[cfg(feature = "ws")]
    /// Register a portable WebSocket upgrade handler.
    pub fn add_ws_handler<H, T>(&mut self, path: &str, handler: H)
    where
        H: product_os_router::shared::Handler<T, S>,
        T: 'static,
    {
        self.router.add_ws_handler(path, handler);
    }

    /// Adds a route with a Product OS `MethodRouter`.
    #[cfg(feature = "legacy-api")]
    pub fn add_backend_route(
        &mut self,
        path: &str,
        service_handler: product_os_router::backend::MethodRouter<S>,
    ) {
        self.router.add_backend_route(path, service_handler);
    }

    /// Sets a fallback handler using a Product OS `MethodRouter`.
    #[cfg(feature = "legacy-api")]
    pub fn set_backend_fallback(
        &mut self,
        service_handler: product_os_router::backend::MethodRouter<S>,
    ) {
        self.router.set_backend_fallback(service_handler);
    }

    /// Adds a GET request handler.
    ///
    /// Convenience method for adding a handler that responds to GET requests.
    ///
    /// # Arguments
    ///
    /// * `path` - The URL path (e.g., "/api/users")
    /// * `handler` - The async function handling the request
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_server::{ProductOSServer, Response, StatusCode};
    /// # use product_os_server::shared::Body;
    /// # use product_os_server::ServerConfig;
    /// # use product_os_async_executor::TokioExecutor;
    /// # #[cfg(feature = "executor_tokio")]
    /// # fn example() {
    /// # let config = ServerConfig::new();
    /// # let mut server: ProductOSServer<(), TokioExecutor, _> =
    /// #     ProductOSServer::new_with_config(config);
    /// async fn get_users() -> Result<Response<Body>, StatusCode> {
    ///     Ok(Response::new(Body::empty()))
    /// }
    ///
    /// server.add_get("/api/users", get_users);
    /// # }
    /// ```
    #[cfg(feature = "legacy-api")]
    pub fn add_backend_get<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        self.router.add_backend_get(path, handler);
    }

    /// Adds a POST request handler.
    ///
    /// Convenience method for adding a handler that responds to POST requests.
    ///
    /// # Arguments
    ///
    /// * `path` - The URL path (e.g., "/api/users")
    /// * `handler` - The async function handling the request
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_server::{ProductOSServer, Response, StatusCode};
    /// # use product_os_server::shared::{Json, Body};
    /// # use product_os_server::ServerConfig;
    /// # use product_os_async_executor::TokioExecutor;
    /// # use serde::{Deserialize, Serialize};
    /// # #[cfg(feature = "executor_tokio")]
    /// # fn example() {
    /// # let config = ServerConfig::new();
    /// # let mut server: ProductOSServer<(), TokioExecutor, _> =
    /// #     ProductOSServer::new_with_config(config);
    /// # #[derive(Deserialize, Serialize)]
    /// # struct User { name: String }
    /// async fn create_user(Json(user): Json<User>) -> Result<Response<Body>, StatusCode> {
    ///     Ok(Response::new(Body::empty()))
    /// }
    ///
    /// server.add_post("/api/users", create_user);
    /// # }
    /// ```
    #[cfg(feature = "legacy-api")]
    pub fn add_backend_post<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        self.router.add_backend_post(path, handler);
    }

    /// Adds a handler for a specific HTTP method and path.
    ///
    /// # Arguments
    ///
    /// * `path` - The URL path
    /// * `method` - The HTTP method (GET, POST, PUT, DELETE, etc.)
    /// * `handler` - The async function to handle the request
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_server::{ProductOSServer, Response, StatusCode, Method};
    /// # use product_os_server::ServerConfig;
    /// # use product_os_async_executor::TokioExecutor;
    /// # #[cfg(feature = "executor_tokio")]
    /// # fn example() {
    /// # let config = ServerConfig::new();
    /// # let mut server: ProductOSServer<(), TokioExecutor, _> =
    /// #     ProductOSServer::new_with_config(config);
    /// async fn patch_handler() -> Result<Response<product_os_server::shared::Body>, StatusCode> {
    ///     Ok(Response::new(product_os_server::shared::Body::empty()))
    /// }
    /// server.add_handler("/resource", Method::PATCH, patch_handler);
    /// # }
    /// ```
    #[cfg(feature = "legacy-api")]
    pub fn add_backend_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        self.router.add_backend_handler(path, method, handler);
    }

    /// Set a fallback using portable handler and response contracts.
    pub fn set_shared_fallback_handler<H, T>(&mut self, handler: H)
    where
        H: product_os_router::shared::Handler<T, S>,
        T: 'static,
    {
        self.router.set_shared_fallback_handler(handler);
    }

    /// Register a collection of portable method handlers.
    pub fn add_shared_route(
        &mut self,
        path: &str,
        route: product_os_router::shared::MethodRouter<S>,
    ) {
        self.router.add_shared_route(path, route);
    }

    /// Register a handler using the backend-independent Product OS contracts.
    pub fn add_shared_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: product_os_router::shared::Handler<T, S>,
        T: 'static,
    {
        self.router.add_shared_handler(path, method, handler);
    }

    /// Register an infallible Tower service using portable HTTP types.
    #[cfg(feature = "tower-compat")]
    pub fn add_shared_service<Z>(&mut self, path: &str, method: Method, service: Z)
    where
        Z: product_os_router::backend::Service<
                product_os_router::shared::Request,
                Response = product_os_router::shared::Response,
                Error = core::convert::Infallible,
            > + Clone
            + Send
            + Sync
            + 'static,
        Z::Future: Send + 'static,
    {
        self.router.add_shared_service(path, method, service);
    }

    /// Add a Tower layer using portable request and response types.
    #[cfg(feature = "tower-compat")]
    pub fn add_shared_middleware<L: product_os_router::shared::PortableLayer<S>>(
        &mut self,
        layer: L,
    ) {
        self.router.add_shared_middleware(layer);
    }

    /// Register a WebSocket handler using the portable message contract.
    #[cfg(feature = "ws")]
    pub fn add_shared_ws_handler<F, Fut>(&mut self, path: &str, handler: F)
    where
        F: Fn(product_os_router::shared::WebSocket, S) -> Fut + Clone + Send + Sync + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        self.router.add_shared_ws_handler(path, handler);
    }

    /// Sets a fallback handler that will be called for unmatched routes.
    ///
    /// # Arguments
    ///
    /// * `handler` - The async function to handle unmatched requests
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_server::{ProductOSServer, Response, StatusCode};
    /// # use product_os_server::ServerConfig;
    /// # use product_os_async_executor::TokioExecutor;
    /// # #[cfg(feature = "executor_tokio")]
    /// # fn example() {
    /// # let config = ServerConfig::new();
    /// # let mut server: ProductOSServer<(), TokioExecutor, _> =
    /// #     ProductOSServer::new_with_config(config);
    /// async fn not_found() -> Result<Response<product_os_server::shared::Body>, StatusCode> {
    ///     Err(StatusCode::NOT_FOUND)
    /// }
    /// server.set_fallback_handler(not_found);
    /// # }
    /// ```
    #[cfg(feature = "legacy-api")]
    pub fn set_backend_fallback_handler<H, T>(&mut self, handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        self.router.set_backend_fallback_handler(handler);
    }

    /// Adds a CORS-enabled handler for a specific HTTP method and path.
    ///
    /// Wraps the handler with CORS middleware.
    ///
    /// # Arguments
    ///
    /// * `path` - The URL path
    /// * `method` - The HTTP method
    /// * `handler` - The async function handling the request
    #[cfg(feature = "tower-cors")]
    #[cfg(feature = "legacy-api")]
    pub fn add_backend_cors_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        self.router.add_backend_cors_handler(path, method, handler);
    }

    /// Register a WebSocket upgrade handler on either backend.
    #[cfg(feature = "ws")]
    #[cfg(feature = "legacy-api")]
    pub fn add_backend_ws_handler<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        self.router.add_backend_ws_handler(path, handler);
    }

    /// Register a Flow socket callback directly with the Pathway service.
    #[cfg(all(feature = "ws", feature = "framework-flow", not(any())))]
    pub fn add_ws_callback<F, Fut>(&mut self, path: &str, handler: F)
    where
        F: Fn(product_os_router::WebSocket) -> Fut
            + Send
            + Sync
            + Clone
            + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        self.router.add_ws_callback(path, handler);
    }

    /// Adds a Server-Sent Events (SSE) handler for the specified path.
    ///
    /// SSE handlers are added as GET routes since SSE uses HTTP GET requests.
    ///
    /// # Arguments
    ///
    /// * `path` - The URL path for SSE connections
    /// * `sse_handler` - The handler producing SSE events
    #[cfg(feature = "sse")]
    #[cfg(feature = "legacy-api")]
    pub fn add_backend_sse_handler<H, T>(&mut self, path: &str, sse_handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        self.router.add_backend_sse_handler(path, sse_handler);
    }

    /// Adds multiple handlers for different HTTP methods on the same path.
    ///
    /// # Arguments
    ///
    /// * `path` - The URL path
    /// * `handlers` - A map of HTTP methods to their handlers
    ///
    /// # Examples
    ///
    /// ```ignore
    /// // Note: This API requires handlers of the same type. In practice,
    /// // use add_get, add_post, etc. for different handler implementations.
    /// # use product_os_server::{ProductOSServer, Response, StatusCode, Method};
    /// # use product_os_server::shared::Body;
    /// # use product_os_server::ServerConfig;
    /// # use product_os_async_executor::TokioExecutor;
    /// # use std::collections::BTreeMap;
    /// # #[cfg(feature = "executor_tokio")]
    /// # fn example() {
    /// # let config = ServerConfig::new();
    /// # let mut server: ProductOSServer<(), TokioExecutor, _> =
    /// #     ProductOSServer::new_with_config(config);
    /// async fn handler() -> Result<Response<Body>, StatusCode> {
    ///     Ok(Response::new(Body::empty()))
    /// }
    ///
    /// // Use add_handler for each method instead:
    /// server.add_handler("/resource", Method::GET, handler);
    /// server.add_handler("/resource", Method::POST, handler);
    /// # }
    /// ```
    #[cfg(feature = "legacy-api")]
    pub fn add_backend_handlers<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        self.router.add_backend_handlers(path, handlers);
    }

    /// Adds multiple CORS-enabled handlers for different HTTP methods on the same path.
    ///
    /// # Arguments
    ///
    /// * `path` - The URL path
    /// * `handlers` - A map of HTTP methods to their handlers
    #[cfg(feature = "tower-cors")]
    #[cfg(feature = "legacy-api")]
    pub fn add_backend_cors_handlers<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        self.router.add_backend_cors_handlers(path, handlers);
    }

    /// Adds a global CORS middleware layer that applies to all routes.
    ///
    /// This permits any origin, any HTTP method, and any request header,
    /// making it suitable for development servers and APIs consumed by
    /// third-party front-ends.  For production you may want to use
    /// [`add_middleware`] with a more restrictive `CorsLayer` instead.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// # use product_os_server::ProductOSServer;
    /// # use product_os_async_executor::TokioExecutor;
    /// // Enable permissive CORS on all routes
    /// server.add_cors_middleware();
    /// ```
    #[cfg(feature = "tower-cors")]
    pub fn add_cors_middleware(&mut self) {
        self.router.add_cors_middleware();
    }

    /// Adds middleware to the server (`framework-axum` variant).
    ///
    /// The `Layer` must wrap `axum::routing::Route`, which is an Axum-specific type.
    /// For framework-agnostic middleware, prefer Tower layers via the router directly.
    #[cfg(all(feature = "core", feature = "framework-axum"))]
    #[cfg(feature = "legacy-api")]
    pub fn add_backend_middleware<L, ResBody>(&mut self, middleware: L)
    where
        L: Layer<Route> + Clone + Send + Sync + 'static,
        L::Service:
            Service<Request<Body>, Response = Response<ResBody>> + Clone + Send + Sync + 'static,
        <L::Service as Service<Request<Body>>>::Future: Send + 'static,
        <L::Service as Service<Request<Body>>>::Error: Into<BoxError> + 'static,
        ResBody: HttpBody<Data = Bytes> + Send + 'static,
        ResBody::Error: Into<BoxError>,
    {
        self.router.add_backend_middleware(middleware);
    }

    /// Adds a Tower layer to the Tower-backed Flow router.
    #[cfg(all(
        feature = "core",
        feature = "framework-flow",
        feature = "tower-service",
        not(feature = "framework-axum")
    ))]
    #[cfg(feature = "legacy-api")]
    pub fn add_backend_middleware<L>(&mut self, middleware: L)
    where
        L: Layer<product_os_router::backend::NextService<S>> + Clone + Send + Sync + 'static,
        L::Service: Service<Request<Body>, Response = Response<Body>, Error = core::convert::Infallible>
            + Clone
            + Send
            + Sync
            + 'static,
        <L::Service as Service<Request<Body>>>::Future: Send + 'static,
    {
        self.router.add_backend_middleware(middleware);
    }

    /// Sets the entire router, replacing the existing one.
    ///
    /// # Arguments
    ///
    /// * `router` - The new router to use
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_server::{ProductOSServer, ProductOSRouter};
    /// # use product_os_server::ServerConfig;
    /// # use product_os_async_executor::TokioExecutor;
    /// # #[cfg(feature = "executor_tokio")]
    /// # fn example() {
    /// # let config = ServerConfig::new();
    /// # let mut server: ProductOSServer<(), TokioExecutor, _> =
    /// #     ProductOSServer::new_with_config(config);
    /// let new_router = ProductOSRouter::new();
    /// server.set_router(new_router);
    /// # }
    /// ```
    pub fn set_router(&mut self, mut router: ProductOSRouter<S>)
    where
        S: Clone + Send + Sync + 'static,
    {
        self.security_policy.install(&mut router);
        self.router = router;
    }

    /// Creates and starts a dual protocol (HTTP/HTTPS) server.
    #[cfg(all(feature = "dual_server", feature = "framework-axum"))]
    pub async fn create_dual_service_server(
        &mut self,
        serve_on_main_thread: bool,
        listen_all_interfaces: bool,
        custom_port: Option<u16>,
        custom_router: Option<ProductOSRouter<S>>,
        with_connect_info: bool,
        _force_secure: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.validate_security()?;
        #[cfg(any(feature = "compression", feature = "tower-compression"))]
        self.ensure_compression();
        #[cfg(feature = "tls")]
        {
            let certificates = Some(self.certificates.to_owned());

            let custom_router = custom_router.map(|mut router| {
                self.security_policy.install(&mut router);
                router
            });
            let router: AxumRouter = match custom_router {
                None => self.router.clone().into_axum_router(),
                Some(r) => r.into_axum_router(),
            };

            let address = self
                .config
                .socket_address(custom_port, listen_all_interfaces);

            let shutdown = self.listener_shutdown.clone();
            let mode = self.config.tls_mode;
            self.config.http3.validate()?;
            let settings = Some(self.config.http3.clone());
            if serve_on_main_thread {
                dual_server::create_dual_tokio_service_with_options(
                    address,
                    certificates,
                    router,
                    with_connect_info,
                    self.log_trace.clone(),
                    shutdown.clone(),
                    mode,
                    settings,
                )
                .await?;
            } else {
                let log_trace = self.log_trace.clone();
                let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
                if let Err(e) =
                    server_executor::ServerExecutor::spawn(self.executor.clone(), async move {
                        let task_log_trace = log_trace.clone();
                        match dual_server::create_dual_tokio_service_with_readiness(
                            certificates,
                            address,
                            router,
                            with_connect_info,
                            log_trace.clone(),
                            shutdown.clone(),
                            mode,
                            settings,
                            Some(ready_tx),
                        )
                        .await
                        {
                            Ok(_) => {}
                            Err(_) => events::emit_operation_failed(
                                &task_log_trace,
                                "server",
                                "dual_listener_start",
                                "listener_error",
                            ),
                        }
                    })
                {
                    events::emit_operation_failed(
                        &self.log_trace,
                        "server",
                        "dual_listener_spawn",
                        "task_spawn_error",
                    );
                    return Err(e.into());
                }
                await_listener_readiness(ready_rx, "dual HTTPS").await?;
            }
        }

        #[cfg(not(feature = "tls"))]
        {
            events::emit_configuration_warning(
                &self.log_trace,
                "https_listener",
                "tls_feature_disabled",
            );
            Err("HTTPS requires the tls Cargo feature".into())
        }

        #[cfg(feature = "tls")]
        Ok(())
    }

    /// Creates and starts an HTTPS server.
    #[cfg(feature = "framework-axum")]
    pub async fn create_https_server(
        &mut self,
        serve_on_main_thread: bool,
        listen_all_interfaces: bool,
        custom_port: Option<u16>,
        custom_router: Option<ProductOSRouter<S>>,
        with_connect_info: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.validate_security()?;
        self.create_https_server_with_alpn(
            serve_on_main_thread,
            listen_all_interfaces,
            custom_port,
            custom_router,
            with_connect_info,
            vec![b"h2".to_vec(), b"http/1.1".to_vec()],
        )
        .await
    }

    /// Creates and starts an HTTPS server with an explicit TLS ALPN protocol list.
    ///
    /// Use `[b"http/1.1".to_vec()]` for browser `WebSocket` endpoints. Use the default
    /// [`Self::create_https_server`] for HTTP/2 and RFC 8441 extended-CONNECT support.
    #[cfg(feature = "framework-axum")]
    pub async fn create_https_server_with_alpn(
        &mut self,
        serve_on_main_thread: bool,
        listen_all_interfaces: bool,
        custom_port: Option<u16>,
        custom_router: Option<ProductOSRouter<S>>,
        with_connect_info: bool,
        alpn_protocols: Vec<Vec<u8>>,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.validate_security()?;
        #[cfg(any(feature = "compression", feature = "tower-compression"))]
        self.ensure_compression();
        #[cfg(all(feature = "tls", feature = "executor_tokio"))]
        {
            let certificates = Some(self.certificates.to_owned());

            let custom_router = custom_router.map(|mut router| {
                self.security_policy.install(&mut router);
                router
            });
            let router: AxumRouter = match custom_router {
                None => self.router.clone().into_axum_router(),
                Some(r) => r.into_axum_router(),
            };

            let address = self
                .config
                .socket_address(custom_port, listen_all_interfaces);

            let shutdown = self.listener_shutdown.clone();
            let tls_mode = self.config.tls_mode;
            self.config.http3.validate()?;
            let policy =
                response_advertisement::Advertisement::limits_only(self.config.http3.clone());
            if serve_on_main_thread {
                https_server::create_https_with_mode(
                    address,
                    certificates,
                    router,
                    with_connect_info,
                    alpn_protocols,
                    self.log_trace.clone(),
                    shutdown.clone(),
                    tls_mode,
                    Some(policy),
                )
                .await?;
            } else {
                let log_trace = self.log_trace.clone();
                let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
                if let Err(e) =
                    server_executor::ServerExecutor::spawn(self.executor.clone(), async move {
                        let task_log_trace = log_trace.clone();
                        match https_server::create_https_with_mode_readiness(
                            address,
                            certificates,
                            router,
                            with_connect_info,
                            alpn_protocols,
                            log_trace,
                            shutdown.clone(),
                            tls_mode,
                            Some(policy),
                            Some(ready_tx),
                        )
                        .await
                        {
                            Ok(_) => {}
                            Err(_) => events::emit_operation_failed(
                                &task_log_trace,
                                "server",
                                "https_listener_start",
                                "listener_error",
                            ),
                        }
                    })
                {
                    events::emit_operation_failed(
                        &self.log_trace,
                        "server",
                        "https_listener_spawn",
                        "task_spawn_error",
                    );
                    return Err(e.into());
                }
                await_listener_readiness(ready_rx, "HTTPS").await?;
            }
        }
        #[cfg(not(feature = "tls"))]
        {
            // Mark parameters as used to avoid warnings when tls feature is disabled
            let _ = (
                serve_on_main_thread,
                listen_all_interfaces,
                custom_port,
                custom_router,
                with_connect_info,
                alpn_protocols,
            );
            events::emit_configuration_warning(
                &self.log_trace,
                "https_listener",
                "tls_feature_disabled",
            );
            Err("HTTPS requires the tls Cargo feature".into())
        }

        #[cfg(feature = "tls")]
        Ok(())
    }

    /// Start the redirect listener alongside the HTTPS listener.
    #[cfg(feature = "framework-axum")]
    async fn spawn_http_redirect(
        &self,
        address: product_os_net::SocketAddr,
        router: AxumRouter,
        with_connect_info: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        #[cfg(feature = "executor_tokio")]
        {
            let log_trace = self.log_trace.clone();
            let shutdown = self.listener_shutdown.clone();
            let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
            if let Err(error) =
                server_executor::ServerExecutor::spawn(self.executor.clone(), async move {
                    let task_log_trace = log_trace.clone();
                    if http_server::serve_http_with_policy_readiness(
                        address,
                        router,
                        with_connect_info,
                        log_trace,
                        shutdown,
                        None,
                        Some(ready_tx),
                    )
                    .await
                    .is_err()
                    {
                        events::emit_operation_failed(
                            &task_log_trace,
                            "server",
                            "http_redirect_listener",
                            "listener_error",
                        );
                    }
                })
            {
                events::emit_operation_failed(
                    &self.log_trace,
                    "server",
                    "http_redirect_spawn",
                    "task_spawn_error",
                );
                return Err(error.into());
            }
            await_listener_readiness(ready_rx, "HTTP redirect").await
        }
        #[cfg(not(feature = "executor_tokio"))]
        {
            let _ = (address, router, with_connect_info);
            Err("HTTP redirect requires the Tokio executor".into())
        }
    }

    /// Creates and starts an HTTP server.
    #[cfg(feature = "framework-axum")]
    pub async fn create_http_server(
        &mut self,
        serve_on_main_thread: bool,
        listen_all_interfaces: bool,
        custom_port: Option<u16>,
        custom_router: Option<ProductOSRouter<S>>,
        with_connect_info: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.validate_security()?;
        events::emit_http_listener_starting(&self.log_trace);
        #[cfg(any(feature = "compression", feature = "tower-compression"))]
        self.ensure_compression();
        #[cfg(feature = "executor_tokio")]
        {
            let custom_router = custom_router.map(|mut router| {
                self.security_policy.install(&mut router);
                router
            });
            let router: AxumRouter = match custom_router {
                None => self.router.clone().into_axum_router(),
                Some(r) => r.into_axum_router(),
            };

            let address = self
                .config
                .socket_address(custom_port, listen_all_interfaces);

            let shutdown = self.listener_shutdown.clone();
            self.config.http3.validate()?;
            let policy =
                response_advertisement::Advertisement::limits_only(self.config.http3.clone());
            if serve_on_main_thread {
                http_server::serve_http_with_policy(
                    address,
                    router,
                    with_connect_info,
                    self.log_trace.clone(),
                    shutdown.clone(),
                    Some(policy),
                )
                .await?;
            } else {
                let log_trace = self.log_trace.clone();
                let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
                if let Err(e) =
                    server_executor::ServerExecutor::spawn(self.executor.clone(), async move {
                        let task_log_trace = log_trace.clone();
                        match http_server::serve_http_with_policy_readiness(
                            address,
                            router,
                            with_connect_info,
                            log_trace,
                            shutdown.clone(),
                            Some(policy),
                            Some(ready_tx),
                        )
                        .await
                        {
                            Ok(_) => {}
                            Err(_) => events::emit_operation_failed(
                                &task_log_trace,
                                "server",
                                "http_listener_start",
                                "listener_error",
                            ),
                        }
                    })
                {
                    events::emit_operation_failed(
                        &self.log_trace,
                        "server",
                        "http_listener_spawn",
                        "task_spawn_error",
                    );
                    return Err(e.into());
                }
                await_listener_readiness(ready_rx, "HTTP").await?;
            }
        }
        #[cfg(not(feature = "executor_tokio"))]
        {
            let _ = (
                serve_on_main_thread,
                listen_all_interfaces,
                custom_port,
                custom_router,
                with_connect_info,
            );
            events::emit_configuration_warning(
                &self.log_trace,
                "http_listener",
                "tokio_executor_disabled",
            );
        }

        Ok(())
    }

    /// Serve TLS through Flow using the historical dual-server API.
    #[cfg(all(feature = "dual_server", feature = "framework-flow"))]
    pub async fn create_dual_service_server(
        &mut self,
        serve_on_main_thread: bool,
        listen_all_interfaces: bool,
        custom_port: Option<u16>,
        custom_router: Option<ProductOSRouter<S>>,
        with_connect_info: bool,
        _force_secure: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.create_https_server(
            serve_on_main_thread,
            listen_all_interfaces,
            custom_port,
            custom_router,
            with_connect_info,
        )
        .await
    }

    /// Creates and starts an HTTPS server using the Flow router.
    #[cfg(all(feature = "framework-flow", feature = "executor_tokio"))]
    pub async fn create_https_server(
        &mut self,
        serve_on_main_thread: bool,
        listen_all_interfaces: bool,
        custom_port: Option<u16>,
        custom_router: Option<ProductOSRouter<S>>,
        with_connect_info: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.create_https_server_with_alpn(
            serve_on_main_thread,
            listen_all_interfaces,
            custom_port,
            custom_router,
            with_connect_info,
            vec![b"h2".to_vec(), b"http/1.1".to_vec()],
        )
        .await
    }

    /// Create a Flow HTTPS listener with an explicit ALPN protocol list.
    #[cfg(all(feature = "framework-flow", feature = "executor_tokio"))]
    pub async fn create_https_server_with_alpn(
        &mut self,
        serve_on_main_thread: bool,
        listen_all_interfaces: bool,
        custom_port: Option<u16>,
        custom_router: Option<ProductOSRouter<S>>,
        with_connect_info: bool,
        alpn_protocols: Vec<Vec<u8>>,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.validate_security()?;
        #[cfg(any(feature = "compression", feature = "tower-compression"))]
        self.ensure_compression();
        #[cfg(feature = "tls")]
        {
            let certs = Some(self.certificates.to_owned());
            let router = custom_router
                .map(|mut router| {
                    self.security_policy.install(&mut router);
                    router
                })
                .unwrap_or_else(|| self.router.clone());
            let address = self
                .config
                .socket_address(custom_port, listen_all_interfaces);

            let shutdown = self.listener_shutdown.clone();
            let tls_mode = self.config.tls_mode;
            self.config.http3.validate()?;
            let policy =
                response_advertisement::Advertisement::limits_only(self.config.http3.clone());
            if serve_on_main_thread {
                flow_https_server::create_flow_https_with_mode(
                    address,
                    certs,
                    into_flow_router(router),
                    with_connect_info,
                    self.log_trace.clone(),
                    shutdown.clone(),
                    tls_mode,
                    Some(policy),
                    alpn_protocols,
                )
                .await?;
            } else {
                let log_trace = self.log_trace.clone();
                let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
                if let Err(e) =
                    server_executor::ServerExecutor::spawn(self.executor.clone(), async move {
                        if flow_https_server::create_flow_https_with_mode_readiness(
                            address,
                            certs,
                            into_flow_router(router),
                            with_connect_info,
                            log_trace.clone(),
                            shutdown.clone(),
                            tls_mode,
                            Some(policy),
                            alpn_protocols,
                            Some(ready_tx),
                        )
                        .await
                        .is_err()
                        {
                            events::emit_operation_failed(
                                &log_trace,
                                "server",
                                "flow_https_listener_start",
                                "listener_error",
                            );
                        }
                    })
                {
                    events::emit_operation_failed(
                        &self.log_trace,
                        "server",
                        "flow_https_listener_spawn",
                        "task_spawn_error",
                    );
                    return Err(e.into());
                }
                await_listener_readiness(ready_rx, "HTTPS").await?;
            }
        }
        #[cfg(not(feature = "tls"))]
        {
            let _ = (
                serve_on_main_thread,
                listen_all_interfaces,
                custom_port,
                custom_router,
                with_connect_info,
                alpn_protocols,
            );
            events::emit_configuration_warning(
                &self.log_trace,
                "flow_https_listener",
                "tls_feature_disabled",
            );
            Err("HTTPS requires the tls Cargo feature".into())
        }

        #[cfg(feature = "tls")]
        Ok(())
    }

    /// Creates and starts an HTTP server using the Flow router.
    #[cfg(all(feature = "framework-flow", feature = "executor_tokio"))]
    pub async fn create_http_server(
        &mut self,
        serve_on_main_thread: bool,
        listen_all_interfaces: bool,
        custom_port: Option<u16>,
        custom_router: Option<ProductOSRouter<S>>,
        with_connect_info: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.validate_security()?;
        #[cfg(any(feature = "compression", feature = "tower-compression"))]
        self.ensure_compression();
        let router = custom_router
            .map(|mut router| {
                self.security_policy.install(&mut router);
                router
            })
            .unwrap_or_else(|| self.router.clone());
        let address = self
            .config
            .socket_address(custom_port, listen_all_interfaces);

        let shutdown = self.listener_shutdown.clone();
        self.config.http3.validate()?;
        let policy = response_advertisement::Advertisement::limits_only(self.config.http3.clone());
        if serve_on_main_thread {
            flow_http_server::serve_flow_http_with_policy(
                address,
                into_flow_router(router),
                with_connect_info,
                self.log_trace.clone(),
                shutdown.clone(),
                Some(policy),
            )
            .await?;
        } else {
            let log_trace = self.log_trace.clone();
            let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
            if let Err(e) =
                server_executor::ServerExecutor::spawn(self.executor.clone(), async move {
                    if flow_http_server::serve_flow_http_with_policy_readiness(
                        address,
                        into_flow_router(router),
                        with_connect_info,
                        log_trace.clone(),
                        shutdown.clone(),
                        Some(policy),
                        Some(ready_tx),
                    )
                    .await
                    .is_err()
                    {
                        events::emit_operation_failed(
                            &log_trace,
                            "server",
                            "flow_http_listener_start",
                            "listener_error",
                        );
                    }
                })
            {
                events::emit_operation_failed(
                    &self.log_trace,
                    "server",
                    "flow_http_listener_spawn",
                    "task_spawn_error",
                );
                return Err(e.into());
            }
            await_listener_readiness(ready_rx, "HTTP").await?;
        }

        Ok(())
    }

    /// Initializes data stores.
    ///
    /// Internal method for store initialization. Currently a no-op but reserved
    /// for future store initialization logic.
    pub async fn init_stores(&mut self) {
        // Do nothing for now
    }

    /// Gets the relational store.
    ///
    /// # Panics
    ///
    /// Panics if no controller is configured. Use `try_get_relational_store` for a non-panicking alternative.
    #[cfg(feature = "controller")]
    #[deprecated(
        since = "0.0.54",
        note = "Use try_get_relational_store which returns Result instead of panicking"
    )]
    pub fn get_relational_store(&mut self) -> Result<Arc<ProductOSRelationalStore>, ()> {
        self.try_get_relational_store().map_err(|_| ())
    }

    /// Gets the relational store, returning an error if the controller is missing or locked.
    ///
    /// # Errors
    ///
    /// Returns `ControllerError` if no controller is configured, or `LockError` if
    /// the controller lock could not be acquired.
    #[cfg(feature = "controller")]
    pub fn try_get_relational_store(
        &mut self,
    ) -> crate::error::Result<Arc<ProductOSRelationalStore>> {
        let controller_arc = self.try_get_controller()?;
        controller_arc
            .try_lock_for(CONTROLLER_LOCK_TIMEOUT)
            .map(|mut controller| controller.get_relational_store())
            .ok_or_else(|| ProductOSServerError::LockError {
                resource: "controller".to_string(),
            })
    }

    /// Gets the key-value store.
    ///
    /// # Panics
    ///
    /// Panics if no controller is configured. Use `try_get_key_value_store` for a non-panicking alternative.
    #[cfg(feature = "controller")]
    #[deprecated(
        since = "0.0.54",
        note = "Use try_get_key_value_store which returns Result instead of panicking"
    )]
    pub fn get_key_value_store(&mut self) -> Result<Arc<ProductOSKeyValueStore>, ()> {
        self.try_get_key_value_store().map_err(|_| ())
    }

    /// Gets the key-value store, returning an error if the controller is missing or locked.
    ///
    /// # Errors
    ///
    /// Returns `ControllerError` if no controller is configured, or `LockError` if
    /// the controller lock could not be acquired.
    #[cfg(feature = "controller")]
    pub fn try_get_key_value_store(&mut self) -> crate::error::Result<Arc<ProductOSKeyValueStore>> {
        let controller_arc = self.try_get_controller()?;
        controller_arc
            .try_lock_for(CONTROLLER_LOCK_TIMEOUT)
            .map(|mut controller| controller.get_key_value_store())
            .ok_or_else(|| ProductOSServerError::LockError {
                resource: "controller".to_string(),
            })
    }

    /// Gets the server configuration.
    ///
    /// # Returns
    ///
    /// A clone of the current server configuration.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_server::ProductOSServer;
    /// # use product_os_server::ServerConfig;
    /// # use product_os_async_executor::TokioExecutor;
    /// # #[cfg(feature = "executor_tokio")]
    /// # fn example() {
    /// # let config = ServerConfig::new();
    /// # let server: ProductOSServer<(), TokioExecutor, _> =
    /// #     ProductOSServer::new_with_config(config);
    /// let current_config = server.get_config();
    /// println!("Server port: {}", current_config.network.port);
    /// # }
    /// ```
    pub fn get_config(&self) -> crate::config::ServerConfig {
        self.config.clone()
    }

    /// Updates the server configuration.
    ///
    /// # Arguments
    ///
    /// * `config` - The new configuration to apply
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_server::ProductOSServer;
    /// # use product_os_server::ServerConfig;
    /// # use product_os_async_executor::TokioExecutor;
    /// # #[cfg(feature = "executor_tokio")]
    /// # fn example() {
    /// # let config = ServerConfig::new();
    /// # let mut server: ProductOSServer<(), TokioExecutor, _> =
    /// #     ProductOSServer::new_with_config(config);
    /// let mut new_config = ServerConfig::new();
    /// new_config.network.port = 8080;
    /// server.update_config(new_config);
    /// # }
    /// ```
    pub fn update_config(&mut self, config: crate::config::ServerConfig) {
        #[cfg(feature = "security_certificates")]
        if self.config.tls_mode != config.tls_mode {
            self.certificates = ProductOSServerCertificates::setup_certificates_with_mode(
                &config.certificate,
                self.log_trace.clone(),
                config.tls_mode,
            );
        }
        self.security_error = configured_security_error(&config);
        let security = config.security.as_ref().and_then(|value| {
            serde_json::from_value::<product_os_security::Security>(value.clone()).ok()
        });
        self.security_policy.update(
            security.as_ref(),
            &config.network.host,
            config.is_secure(),
            self.security_error.is_some(),
        );
        self.config = config;
    }

    /// Gets the base URL of the server.
    ///
    /// Returns the URL where the server is accessible, constructed from the
    /// configuration's host and port settings.
    ///
    /// # Returns
    ///
    /// A `Uri` representing the server's base URL.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_server::ProductOSServer;
    /// # use product_os_server::ServerConfig;
    /// # use product_os_async_executor::TokioExecutor;
    /// # #[cfg(feature = "executor_tokio")]
    /// # fn example() {
    /// # let config = ServerConfig::new();
    /// # let server: ProductOSServer<(), TokioExecutor, _> =
    /// #     ProductOSServer::new_with_config(config);
    /// let base_url = server.get_base_url();
    /// println!("Server available at: {}", base_url);
    /// # }
    /// ```
    #[allow(clippy::panic)]
    #[deprecated(
        since = "0.0.53",
        note = "Use try_get_base_url() which returns Result instead of panicking"
    )]
    pub fn get_base_url(&self) -> Uri {
        self.try_get_base_url()
            .unwrap_or_else(|e| ::std::panic!("Failed to parse base URL: {:?}", e))
    }

    /// Returns the base URL as a `Uri`, or an error if URL parsing fails.
    ///
    /// This is the non-panicking version of `get_base_url`.
    pub fn try_get_base_url(&self) -> crate::error::Result<Uri> {
        let url = self.config.try_url_address()?;
        Uri::from_str(&url).map_err(|e| ProductOSServerError::ConfigurationError {
            component: "base_url".to_string(),
            message: alloc::format!("Failed to parse URL as URI: {}", e),
        })
    }

    #[cfg(all(feature = "core", feature = "framework-axum"))]
    async fn start_configured_https(
        &mut self,
        foreground: bool,
        with_connect_info: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        if self.config.http3.enabled {
            #[cfg(feature = "http3")]
            return self.start_http3(foreground).await;
            #[cfg(not(feature = "http3"))]
            return Err("HTTP/3 enabled without the http3 Cargo feature".into());
        }
        self.create_https_server(
            foreground,
            self.config.network.listen_all_interfaces,
            None,
            None,
            with_connect_info,
        )
        .await
    }

    /// Starts the server.
    ///
    /// Initializes and starts the HTTP/HTTPS server(s) based on the configuration.
    /// Handles:
    /// - Starting HTTPS server if TLS is configured
    /// - Starting HTTP server for insecure connections (if allowed)
    /// - Setting up dual protocol servers
    /// - Initializing the command-and-control system (if controller feature is enabled)
    ///
    /// # Arguments
    ///
    /// * `serve_on_main_thread` - If true, blocks the main thread; if false, spawns background tasks
    ///
    /// # Returns
    ///
    /// Returns `Ok(())` if the server starts successfully, or an error if initialization fails.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_server::ProductOSServer;
    /// # use product_os_server::ServerConfig;
    /// # use product_os_async_executor::TokioExecutor;
    /// # #[cfg(feature = "executor_tokio")]
    /// # async fn example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    /// # let config = ServerConfig::new();
    /// # let mut server: ProductOSServer<(), TokioExecutor, _> =
    /// #     ProductOSServer::new_with_config(config);
    /// // Start server in background
    /// server.start(false).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Note
    ///
    /// When `serve_on_main_thread` is true and the controller feature is enabled,
    /// this method will block indefinitely after starting the controller.
    #[cfg(all(feature = "core", feature = "framework-axum"))]
    pub async fn start(
        &mut self,
        serve_on_main_thread: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.validate_security()?;
        #[cfg(not(feature = "tls"))]
        if self.config.is_secure() {
            return Err("HTTPS requires the tls Cargo feature".into());
        }
        if self.config.http3.enabled && !self.config.is_secure() {
            return Err("HTTP/3 requires secure transport".into());
        }
        #[cfg(not(feature = "http3"))]
        if self.config.http3.enabled {
            return Err("HTTP/3 enabled without the http3 Cargo feature".into());
        }
        self.config.http3.validate()?;
        events::emit_server_starting(&self.log_trace);
        #[cfg(any(feature = "compression", feature = "tower-compression"))]
        self.ensure_compression();
        let with_connect_info = self.config.network.connect_info;
        // ----- Start Server
        if self.config.is_secure() {
            #[cfg(feature = "controller")]
            {
                if self.config.network.allow_insecure {
                    if !&self.config.network.insecure_use_different_port {
                        #[cfg(feature = "dual_server")]
                        self.create_dual_service_server(
                            false,
                            self.config.network.listen_all_interfaces,
                            Some(self.config.insecure_port()),
                            None,
                            false,
                            self.config.network.insecure_force_secure,
                        )
                        .await?;
                        #[cfg(not(feature = "dual_server"))]
                        return Err(
                            "the configured dual listener requires the dual_server Cargo feature"
                                .into(),
                        );
                    } else {
                        if self.config.network.insecure_force_secure {
                            let secure_cfg = ForceSecureConfig {
                                host: self.config.network.host.clone(),
                                port: self.config.network.port,
                            };
                            let router: AxumRouter = AxumRouter::new()
                                .fallback(
                                    product_os_router::backend::MethodRouter::new()
                                        .get(force_secure_handler)
                                        .post(force_secure_handler)
                                        .put(force_secure_handler)
                                        .patch(force_secure_handler)
                                        .delete(force_secure_handler)
                                        .trace(force_secure_handler)
                                        .head(force_secure_handler)
                                        .options(force_secure_handler),
                                )
                                .layer(axum::extract::Extension(secure_cfg));

                            let address = self.config.socket_address(
                                Some(self.config.insecure_port()),
                                self.config.network.listen_all_interfaces,
                            );
                            self.spawn_http_redirect(address, router, with_connect_info)
                                .await?;
                        } else {
                            self.create_http_server(
                                false,
                                self.config.network.listen_all_interfaces,
                                Some(self.config.insecure_port()),
                                None,
                                with_connect_info,
                            )
                            .await?;
                        }
                    }
                }

                if let Err(error) = self.start_configured_https(false, with_connect_info).await {
                    if let Some(shutdown) = self.listener_shutdown.as_ref() {
                        shutdown.request();
                    }
                    return Err(error);
                }
            }
            #[cfg(not(feature = "controller"))]
            {
                if self.config.network.allow_insecure {
                    if !self.config.network.insecure_use_different_port {
                        #[cfg(feature = "dual_server")]
                        self.create_dual_service_server(
                            false,
                            self.config.network.listen_all_interfaces,
                            Some(self.config.insecure_port()),
                            None,
                            with_connect_info,
                            self.config.network.insecure_force_secure,
                        )
                        .await?;
                        #[cfg(not(feature = "dual_server"))]
                        return Err(
                            "the configured dual listener requires the dual_server Cargo feature"
                                .into(),
                        );
                    } else if self.config.network.insecure_force_secure {
                        let secure_cfg = ForceSecureConfig {
                            host: self.config.network.host.clone(),
                            port: self.config.network.port,
                        };
                        let router: AxumRouter = AxumRouter::new()
                            .fallback(
                                product_os_router::backend::MethodRouter::new()
                                    .get(force_secure_handler)
                                    .post(force_secure_handler)
                                    .put(force_secure_handler)
                                    .patch(force_secure_handler)
                                    .delete(force_secure_handler)
                                    .trace(force_secure_handler)
                                    .head(force_secure_handler)
                                    .options(force_secure_handler),
                            )
                            .layer(axum::extract::Extension(secure_cfg));

                        let address = self.config.socket_address(
                            Some(self.config.network.insecure_port),
                            self.config.network.listen_all_interfaces,
                        );
                        self.spawn_http_redirect(address, router, with_connect_info)
                            .await?;
                    } else {
                        self.create_http_server(
                            false,
                            self.config.network.listen_all_interfaces,
                            Some(self.config.network.insecure_port),
                            None,
                            with_connect_info,
                        )
                        .await?;
                    }
                }

                if let Err(error) = self
                    .start_configured_https(serve_on_main_thread, with_connect_info)
                    .await
                {
                    if let Some(shutdown) = self.listener_shutdown.as_ref() {
                        shutdown.request();
                    }
                    return Err(error);
                }
            }
        } else {
            #[cfg(feature = "controller")]
            {
                self.create_http_server(
                    false,
                    self.config.network.listen_all_interfaces,
                    None,
                    None,
                    with_connect_info,
                )
                .await?;
            }
            #[cfg(not(feature = "controller"))]
            {
                self.create_http_server(
                    serve_on_main_thread,
                    self.config.network.listen_all_interfaces,
                    None,
                    None,
                    with_connect_info,
                )
                .await?;
            }
        };

        #[cfg(feature = "controller")]
        {
            if self.config.command_control.is_none() {
                return Ok(());
            }
            self.init_stores().await;

            let cc_cfg: Option<product_os_command_control::CommandControl> =
                self.parse_command_control_config();
            let command_control_config =
                cc_cfg.ok_or_else(|| -> Box<dyn std::error::Error + Send + Sync> {
                    alloc::format!("No controller config").into()
                })?;

            if command_control_config.enable {
                let controller_arc = self.try_get_controller().map_err(
                    |e| -> Box<dyn std::error::Error + Send + Sync> {
                        alloc::format!("{}", e).into()
                    },
                )?;
                let controller_unlocked = controller_arc.clone();
                let executor = self.executor.clone();

                if serve_on_main_thread {
                    product_os_command_control::run_controller(controller_unlocked, executor).await;
                    #[cfg(feature = "executor_tokio")]
                    observe_shutdown_signal(&self.log_trace, tokio::signal::ctrl_c().await)?;
                    #[cfg(not(feature = "executor_tokio"))]
                    return Err("Controller shutdown signal requires the Tokio executor".into());
                } else {
                    if let Err(_) =
                        server_executor::ServerExecutor::spawn(self.executor.clone(), async move {
                            product_os_command_control::run_controller(
                                controller_unlocked,
                                executor,
                            )
                            .await;
                        })
                    {
                        events::emit_operation_failed(
                            &self.log_trace,
                            "controller",
                            "task_spawn",
                            "task_spawn_error",
                        );
                    }
                }
            }
        }

        Ok(())
    }

    /// Start the server using the Flow framework.
    ///
    /// Supports HTTP, HTTPS (with `tls` feature), dual protocol, controller
    /// startup, and custom ports -- mirroring the Axum `start()` behaviour.
    #[cfg(all(
        feature = "core",
        feature = "framework-flow",
        not(feature = "framework-axum"),
        feature = "executor_tokio"
    ))]
    pub async fn start(
        &mut self,
        serve_on_main_thread: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.validate_security()?;
        #[cfg(not(feature = "tls"))]
        if self.config.is_secure() {
            return Err("HTTPS requires the tls Cargo feature".into());
        }
        if self.config.http3.enabled && !self.config.is_secure() {
            return Err("HTTP/3 requires secure transport".into());
        }
        #[cfg(not(feature = "http3"))]
        if self.config.http3.enabled {
            return Err("HTTP/3 enabled without the http3 Cargo feature".into());
        }
        self.config.http3.validate()?;
        events::emit_server_starting(&self.log_trace);
        #[cfg(any(feature = "compression", feature = "tower-compression"))]
        self.ensure_compression();
        #[cfg(feature = "flow_compiled_routes")]
        self.router.prepare_routes();
        let with_connect_info = self.config.network.connect_info;
        let router = self.router.clone();
        let shutdown = self.listener_shutdown.clone();

        if self.config.is_secure() {
            // Start insecure HTTP redirect / mirror if allowed
            if self.config.network.allow_insecure {
                if !self.config.network.insecure_use_different_port {
                    #[cfg(feature = "dual_server")]
                    self.create_dual_service_server(
                        false,
                        self.config.network.listen_all_interfaces,
                        Some(self.config.insecure_port()),
                        None,
                        with_connect_info,
                        self.config.network.insecure_force_secure,
                    )
                    .await?;
                    #[cfg(not(feature = "dual_server"))]
                    return Err(
                        "the configured dual listener requires the dual_server Cargo feature"
                            .into(),
                    );
                } else {
                    let insecure_addr = self.config.socket_address(
                        Some(self.config.insecure_port()),
                        self.config.network.listen_all_interfaces,
                    );
                    let insecure_router = if self.config.network.insecure_force_secure {
                        build_flow_force_secure_router::<S>(
                            ForceSecureConfig {
                                host: self.config.network.host.clone(),
                                port: self.config.network.port,
                            },
                            self.router.get_state(),
                        )
                    } else {
                        router.clone()
                    };
                    let log_trace = self.log_trace.clone();
                    let shutdown = shutdown.clone();
                    let policy = response_advertisement::Advertisement::limits_only(
                        self.config.http3.clone(),
                    );
                    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
                    if let Err(e) =
                        server_executor::ServerExecutor::spawn(self.executor.clone(), async move {
                            if flow_http_server::serve_flow_http_with_policy_readiness(
                                insecure_addr,
                                into_flow_router(insecure_router),
                                with_connect_info,
                                log_trace.clone(),
                                shutdown.clone(),
                                Some(policy),
                                Some(ready_tx),
                            )
                            .await
                            .is_err()
                            {
                                events::emit_operation_failed(
                                    &log_trace,
                                    "server",
                                    "insecure_flow_http_listener",
                                    "listener_error",
                                );
                            }
                        })
                    {
                        events::emit_operation_failed(
                            &self.log_trace,
                            "server",
                            "insecure_flow_http_listener_spawn",
                            "task_spawn_error",
                        );
                        return Err(e.into());
                    }
                    await_listener_readiness(ready_rx, "insecure HTTP").await?;
                }
            }

            // Start secure transport only after the insecure listener is ready.
            // If secure startup fails, stop any listener already started here.
            let secure_start = if self.config.http3.enabled {
                #[cfg(feature = "http3")]
                {
                    self.start_http3(serve_on_main_thread && !cfg!(feature = "controller"))
                        .await
                }
                #[cfg(not(feature = "http3"))]
                {
                    Err("HTTP/3 enabled without the http3 Cargo feature".into())
                }
            } else {
                self.create_https_server(
                    serve_on_main_thread && !cfg!(feature = "controller"),
                    self.config.network.listen_all_interfaces,
                    None,
                    None,
                    with_connect_info,
                )
                .await
            };
            if let Err(error) = secure_start {
                if let Some(shutdown) = self.listener_shutdown.as_ref() {
                    shutdown.request();
                }
                return Err(error);
            }
        } else {
            self.create_http_server(
                serve_on_main_thread && !cfg!(feature = "controller"),
                self.config.network.listen_all_interfaces,
                None,
                None,
                with_connect_info,
            )
            .await?;
        }

        // Controller startup
        #[cfg(feature = "controller")]
        {
            if self.config.command_control.is_none() {
                return Ok(());
            }
            self.init_stores().await;

            let cc_cfg: Option<product_os_command_control::CommandControl> =
                self.parse_command_control_config();
            let command_control_config =
                cc_cfg.ok_or_else(|| -> Box<dyn std::error::Error + Send + Sync> {
                    alloc::format!("No controller config").into()
                })?;

            if command_control_config.enable {
                let controller_arc = self.try_get_controller().map_err(
                    |e| -> Box<dyn std::error::Error + Send + Sync> {
                        alloc::format!("{}", e).into()
                    },
                )?;
                let controller_unlocked = controller_arc.clone();
                let executor = self.executor.clone();

                if serve_on_main_thread {
                    product_os_command_control::run_controller(controller_unlocked, executor).await;
                    observe_shutdown_signal(&self.log_trace, tokio::signal::ctrl_c().await)?;
                } else {
                    if let Err(_) =
                        server_executor::ServerExecutor::spawn(self.executor.clone(), async move {
                            product_os_command_control::run_controller(
                                controller_unlocked,
                                executor,
                            )
                            .await;
                        })
                    {
                        events::emit_operation_failed(
                            &self.log_trace,
                            "controller",
                            "task_spawn",
                            "task_spawn_error",
                        );
                    }
                }
            }
        }

        Ok(())
    }

    /// Parses the command-and-control configuration from the raw JSON value.
    #[cfg(feature = "controller")]
    fn parse_command_control_config(&self) -> Option<product_os_command_control::CommandControl> {
        self.config.command_control.as_ref().and_then(|v| {
            serde_json::from_value(v.clone())
                .map_err(|error| {
                    events::emit_operation_failed(
                        &self.log_trace,
                        "configuration",
                        "parse_command_control",
                        "invalid_json",
                    );
                    error
                })
                .ok()
        })
    }

    /// Parses and validates the command-and-control configuration, returning an error
    /// if missing or disabled.
    #[cfg(feature = "controller")]
    fn require_enabled_command_control(
        &self,
        operation: &str,
    ) -> Result<product_os_command_control::CommandControl, ProductOSServerError> {
        let config = self.parse_command_control_config().ok_or_else(|| {
            ProductOSServerError::ControllerError {
                operation: operation.to_string(),
                message: "No controller config".to_string(),
            }
        })?;
        if !config.enable {
            return Err(ProductOSServerError::ControllerError {
                operation: operation.to_string(),
                message: "Controller not enabled".to_string(),
            });
        }
        Ok(config)
    }

    /// Starts all registered services.
    ///
    /// # Errors
    ///
    /// Returns `ControllerError` if the controller is not configured, not enabled,
    /// cannot be locked, or if starting services fails.
    #[cfg(feature = "controller")]
    pub async fn start_services(&mut self) -> Result<(), ProductOSServerError> {
        self.require_enabled_command_control("start_services")?;
        let controller_arc = self.try_get_controller()?;
        let mut controller = controller_arc
            .try_lock_for(CONTROLLER_LOCK_TIMEOUT)
            .ok_or_else(|| ProductOSServerError::LockError {
                resource: "controller".to_string(),
            })?;
        controller
            .start_services()
            .await
            .map_err(|e| ProductOSServerError::ControllerError {
                operation: "start_services".to_string(),
                message: alloc::format!("Failed to start services: {:?}", e),
            })
    }

    /// Starts a specific service by its identifier.
    ///
    /// # Arguments
    ///
    /// * `identifier` - The unique identifier of the service to start
    ///
    /// # Errors
    ///
    /// Returns `ControllerError` if the controller is not configured, not enabled,
    /// cannot be locked, or if starting the service fails.
    #[cfg(feature = "controller")]
    pub async fn start_service(&mut self, identifier: &str) -> Result<(), ProductOSServerError> {
        self.require_enabled_command_control("start_service")?;
        let controller_arc = self.try_get_controller()?;
        let mut controller = controller_arc
            .try_lock_for(CONTROLLER_LOCK_TIMEOUT)
            .ok_or_else(|| ProductOSServerError::LockError {
                resource: "controller".to_string(),
            })?;
        controller.start_service(identifier).await.map_err(|e| {
            ProductOSServerError::ControllerError {
                operation: "start_service".to_string(),
                message: alloc::format!("Failed to start service '{}': {:?}", identifier, e),
            }
        })
    }

    /// Stops a specific service by its identifier.
    ///
    /// # Arguments
    ///
    /// * `identifier` - The unique identifier of the service to stop
    ///
    /// # Errors
    ///
    /// Returns `ControllerError` if the controller is not configured, not enabled,
    /// cannot be locked, or if stopping the service fails.
    #[cfg(feature = "controller")]
    pub async fn stop_service(&mut self, identifier: &str) -> Result<(), ProductOSServerError> {
        self.require_enabled_command_control("stop_service")?;
        let controller_arc = self.try_get_controller()?;
        let mut controller = controller_arc
            .try_lock_for(CONTROLLER_LOCK_TIMEOUT)
            .ok_or_else(|| ProductOSServerError::LockError {
                resource: "controller".to_string(),
            })?;
        controller.stop_service(identifier).await.map_err(|e| {
            ProductOSServerError::ControllerError {
                operation: "stop_service".to_string(),
                message: alloc::format!("Failed to stop service '{}': {:?}", identifier, e),
            }
        })
    }
}

/// Configuration passed to the force-secure redirect handler via an `Extension`.
#[cfg(feature = "core")]
#[derive(Clone, Debug)]
struct ForceSecureConfig {
    host: String,
    port: u16,
}

/// Redirects HTTP requests to their HTTPS equivalent using the configured host and port.
///
/// Builds a full `https://host:port/path?query` URL and issues a 301 Permanent Redirect.
#[cfg(all(feature = "core", feature = "framework-axum"))]
async fn force_secure_handler(
    Extension(secure_cfg): Extension<ForceSecureConfig>,
    request: Request<Body>,
) -> Response<BodyBytes> {
    let uri = request.uri();
    let path = uri.path();
    let query = uri
        .query()
        .map(|q| alloc::format!("?{}", q))
        .unwrap_or_default();

    let https_url = if secure_cfg.port == 443 {
        alloc::format!("https://{}{}{}", secure_cfg.host, path, query)
    } else {
        alloc::format!(
            "https://{}:{}{}{}",
            secure_cfg.host,
            secure_cfg.port,
            path,
            query
        )
    };

    Response::builder()
        .status(StatusCode::MOVED_PERMANENTLY)
        .header("location", https_url)
        .body(BodyBytes::empty())
        .unwrap_or_else(|_e| Response::new(BodyBytes::empty()))
}

/// Build a Flow redirect router that 301-redirects all HTTP requests to their
/// HTTPS equivalent using the given host/port. Returns a `ProductOSRouter<S>`
/// suitable for the insecure HTTP listener.
#[cfg(all(
    feature = "core",
    feature = "framework-flow",
    not(feature = "framework-axum")
))]
fn build_flow_force_secure_router<S: Clone + Send + Sync + 'static>(
    secure_cfg: ForceSecureConfig,
    state: S,
) -> ProductOSRouter<S> {
    let mut redirect_router = ProductOSRouter::<S>::new_with_state(state);
    let cfg = secure_cfg;
    redirect_router.set_fallback_handler(move |request: shared::Request| {
        let cfg = cfg.clone();
        async move {
            let uri = request.uri();
            let path = uri.path();
            let query = uri
                .query()
                .map(|q| alloc::format!("?{}", q))
                .unwrap_or_default();

            let https_url = if cfg.port == 443 {
                alloc::format!("https://{}{}{}", cfg.host, path, query)
            } else {
                alloc::format!("https://{}:{}{}{}", cfg.host, cfg.port, path, query)
            };

            Response::builder()
                .status(StatusCode::MOVED_PERMANENTLY)
                .header("location", https_url)
                .body(shared::Body::empty())
                .unwrap()
        }
    });
    redirect_router
}
