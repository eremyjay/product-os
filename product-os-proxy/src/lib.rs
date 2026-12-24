//! # Product OS : Proxy
//!
//! HTTP and HTTPS proxy with request and response middleware and optional
//! VPN or Tor tunneling. The proxy builds on `hudsucker`.

#![cfg_attr(docsrs, feature(doc_cfg))]
#![warn(missing_docs)]
#![warn(clippy::all)]
#![warn(clippy::pedantic)]
#![allow(clippy::module_name_repetitions)]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::missing_panics_doc)]

//!
//! ## Features
//!
//! - **MITM Proxying**: Intercept and modify HTTP/HTTPS traffic with custom middleware
//! - **WebSocket Support**: Handle WebSocket connections with custom message processing
//! - **TLS Certificate Authority**: Automatic certificate generation for HTTPS interception
//! - **Content Decoding**: Support for gzip, brotli, deflate, and zstd compression (with `decoder` feature)
//! - **VPN Tunneling**: Route proxy traffic through VPN connections (with `vpn` feature)
//! - **Tor Network**: Route traffic through the Tor network (with `tor` feature)
//! - **HTTP/2 Support**: Full HTTP/2 protocol support (with `http2` feature)
//! - **Custom Middleware**: Implement custom request/response handlers
//!
//! ## Quick Start
//!
//! ```rust,no_run
//! use product_os_proxy::{Proxy, ProxyMiddleware};
//! use product_os_proxy::NetworkProxy;
//!
//! #[tokio::main]
//! async fn main() {
//!     // Create proxy configuration
//!     let config = NetworkProxy {
//!         // ... configuration ...
//!         # network: product_os_proxy::NetworkProxyNetwork {
//!         #     secure: true,
//!         #     host: "127.0.0.1".to_string(),
//!         #     port: 8080,
//!         #     listen_all_interfaces: false,
//!         #     allow_insecure: false,
//!         #     insecure_port: 0,
//!         # },
//!         # certificate_authority: None,
//!         # compression: product_os_proxy::NetworkProxyCompression::None,
//!         # custom_requester: false,
//!         # enable_tunnel: false,
//!         # ..Default::default()
//!     };
//!
//!     // Create and start proxy
//!     let mut proxy = Proxy::new(config);
//!     proxy.run().await.expect("proxy startup");
//! }
//! ```
//!
//! ## Custom Middleware
//!
//! Implement custom request/response handling by creating a middleware:
//!
//! ```rust,no_run
//! use product_os_proxy::ProxyMiddleware;
//! use product_os_server::{ProductOSMiddlewareAsync, BeforeResult};
//! use std::sync::Arc;
//!
//! // Your custom middleware implementation
//! struct MyMiddleware;
//! impl product_os_server::ProductOSMiddleware for MyMiddleware {}
//!
//! #[async_trait::async_trait]
//! impl ProductOSMiddlewareAsync for MyMiddleware {
//!     async fn before(&self, request: product_os_http::Request<product_os_http_body::BodyBytes>)
//!         -> BeforeResult {
//!         // Inspect or modify request
//!         BeforeResult::Result(request)
//!     }
//!     
//!     async fn after(&self, response: product_os_http::Response<product_os_http_body::BodyBytes>,
//!                    request_data: product_os_server::RequestData)
//!         -> product_os_http::Response<product_os_http_body::BodyBytes> {
//!         // Inspect or modify response
//!         response
//!     }
//!     
//!     // ... implement other required methods ...
//!     # async fn success(&self, response: product_os_http::Response<product_os_http_body::BodyBytes>,
//!     #                  request_data: product_os_server::RequestData)
//!     #     -> product_os_http::Response<product_os_http_body::BodyBytes> { response }
//!     # async fn failure(&self, response: product_os_http::Response<product_os_http_body::BodyBytes>,
//!     #                  request_data: product_os_server::RequestData)
//!     #     -> product_os_http::Response<product_os_http_body::BodyBytes> { response }
//!     # async fn error(&self) -> product_os_http::Response<product_os_http_body::BodyBytes> {
//!     #     product_os_http::Response::new(product_os_http_body::BodyBytes::empty())
//!     # }
//!     # async fn before_product_os_response(&self, request: product_os_http::Request<product_os_http_body::BodyBytes>)
//!     #     -> BeforeResult { BeforeResult::Result(request) }
//!     # async fn after_product_os_response(&self, response: product_os_request::ProductOSResponse<product_os_http_body::BodyBytes>,
//!     #                                    request_data: product_os_server::RequestData)
//!     #     -> product_os_http::Response<product_os_http_body::BodyBytes> {
//!     #     product_os_http::Response::new(product_os_http_body::BodyBytes::empty())
//!     # }
//! }
//!
//! // Use your middleware
//! let middleware = ProxyMiddleware::new(Arc::new(MyMiddleware));
//! # let config = product_os_proxy::NetworkProxy {
//! #     network: product_os_proxy::NetworkProxyNetwork {
//! #         secure: true,
//! #         host: "127.0.0.1".to_string(),
//! #         port: 8080,
//! #         listen_all_interfaces: false,
//! #         allow_insecure: false,
//! #         insecure_port: 0,
//! #     },
//! #     certificate_authority: None,
//! #     compression: product_os_proxy::NetworkProxyCompression::None,
//! #     custom_requester: false,
//! #     enable_tunnel: false,
//! #     ..Default::default()
//! # };
//! let mut proxy = product_os_proxy::Proxy::new(config);
//! proxy.set_middleware(Some(middleware));
//! ```
//!
//! ## Certificate Authority Setup
//!
//! For HTTPS interception, you need to generate and trust a CA certificate.
//! Use [`Proxy::generate_certificate_authority`] for an in-memory CA, or
//! [`Proxy::load_or_create_managed_certificate_authority`] for a persistent managed CA:
//!
//! ```rust,no_run
//! use product_os_proxy::Proxy;
//!
//! // Generate a new in-memory CA certificate
//! let certs = Proxy::generate_certificate_authority(None);
//!
//! // Or load/create a persistent managed CA on disk
//! let managed = Proxy::load_or_create_managed_certificate_authority(None).unwrap();
//!
//! // Or load existing certificate from files
//! let certs = Proxy::generate_certificate_authority(
//!     Some(("path/to/cert.pem".to_string(), "path/to/key.pem".to_string()))
//! );
//! ```
//!
//! **Security Warning**: Clients must be configured to trust the CA certificate, or certificate
//! errors must be explicitly ignored. Never share your CA private key.
//!
//! ## Feature Flags
//!
//! - `default`: Enables `decoder`, `rcgen_ca`, `rustls_client`, and `http2`
//! - `decoder`: HTTP content encoding/decoding support (gzip, brotli, etc.)
//! - `http2`: HTTP/2 protocol support
//! - `rcgen_ca`: Certificate authority using rcgen (recommended)
//! - `rustls_client`: TLS client using rustls (recommended)
//! - `tor`: Route traffic through Tor network
//! - `vpn`: Route traffic through VPN connections
//! - `vendored_openssl`: Use vendored OpenSSL build
//!
//! ## Architecture
//!
//! The proxy operates as a MITM proxy that:
//! 1. Accepts incoming client connections
//! 2. Intercepts CONNECT requests for HTTPS traffic
//! 3. Generates temporary certificates signed by the CA
//! 4. Establishes TLS connections with clients
//! 5. Forwards requests through optional VPN/Tor tunnels
//! 6. Applies middleware transformations
//! 7. Returns responses to clients
//!
//! ## Thread Safety
//!
//! The `Proxy` struct is not `Send` or `Sync` by design, as it manages mutable state.
//! However, the underlying proxy implementation uses `Arc` for shared state and can handle
//! multiple concurrent connections safely.

use std::sync::Arc;

use async_trait::async_trait;
#[cfg(feature = "rustls_client")]
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::connect::HttpConnector;
use parking_lot::Mutex;
#[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
use product_os_server::ServerConfig;

use product_os_capabilities::{RegistryService, Service};
use product_os_log_trace::LogTrace;

#[cfg(feature = "rcgen_ca")]
use crate::mitm::certificate_authority::RcgenAuthority;
#[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
use crate::proxy_middleware::DefaultAsyncMiddleware;
use product_os_security::certificates::{Certificates, CertificatesFormat};
use product_os_security::RandomGeneratorTemplate;
#[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
use product_os_utilities::ProductOSError;

#[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
type ProxyClient = HttpsConnector<HttpConnector>;
#[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
type ProxyCa = RcgenAuthority;

#[cfg(not(all(feature = "rustls_client", feature = "rcgen_ca")))]
type ProxyClient = HttpConnector;
#[cfg(not(all(feature = "rustls_client", feature = "rcgen_ca")))]
type ProxyCa = ();

#[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
mod ca;

mod config;
mod error;
pub mod events;
mod mitm;
pub use mitm::tokio_tungstenite;
#[cfg(feature = "relay")]
pub use mitm::RelayRuntime;
#[cfg(feature = "relay")]
pub use mitm::RemoteRelayTransport;
pub use mitm::{WebSocketConnectionContext, WebSocketContext};
pub use proxy_middleware::WebSocketObserver;
mod proxy_middleware;
#[cfg(feature = "relay")]
pub mod relay;

pub use crate::config::{
    NetworkProxy, NetworkProxyCSPManipulators, NetworkProxyCertificateAuthority,
    NetworkProxyCertificateAuthorityFiles, NetworkProxyCertificateAuthorityManaged,
    NetworkProxyCertificateAuthorityTrust, NetworkProxyCompression, NetworkProxyHeaderManipulators,
    NetworkProxyManipulatorAction, NetworkProxyNetwork, NetworkProxyOnMissingTrust,
    NetworkProxyRelayRoute, NetworkProxyTrustTarget, NetworkProxyTunnel, TunnelType,
};
pub use crate::error::ProxyError;

#[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
pub use crate::ca::{
    active_https_self_test, active_platform_https_self_test, build_setup_prompt,
    default_browser_trust_targets, ensure_ca_trust, load_certificate_authority, manual_trust_steps,
    needs_reinstall, probe_connect_host, probe_trust_report, run_cert_guide_wizard,
    run_post_startup_active_probe, run_startup_trust_guide, session_trust_targets,
    strict_all_trusted, system_trust_install_command, trust_status_str, wait_for_proxy_ready,
    CaServeMiddleware, CaSetupPrompt, CaTrustReport, CaTrustSetup, EnsureTrustOptions,
    EnsureTrustResult, LoadedCa, TargetInstallResult, TargetTrustStatus, TrustInstaller,
    TrustProbe, TrustStatus, CA_PEM_PATH, CA_SETUP_PATH,
};

/// Proxy state enumeration representing the lifecycle of the proxy server.
///
/// The proxy transitions through these states during its lifecycle:
/// `Uninitialized` → `Initialized` → `Started` → `StopRequested` → `Stopped`
pub use crate::mitm::ProxyState;

/// Middleware wrapper for handling HTTP requests and responses in the proxy pipeline.
///
/// See the [crate-level documentation](crate) for usage examples.
pub use crate::proxy_middleware::ProxyMiddleware;

/// Main proxy server struct that manages the lifecycle and configuration of the MITM proxy.
///
/// The `Proxy` struct provides a high-level interface for creating and managing a
/// man-in-the-middle proxy server. It handles:
/// - Certificate authority management for HTTPS interception
/// - Middleware pipeline for request/response transformation
/// - Optional VPN/Tor tunneling
/// - Graceful startup and shutdown
///
/// # Examples
///
/// ```no_run
/// use product_os_proxy::Proxy;
/// use product_os_proxy::NetworkProxy;
///
/// # async fn example() {
/// let config = NetworkProxy {
///     // ... configuration ...
///     # network: product_os_proxy::NetworkProxyNetwork {
///     #     secure: true,
///     #     host: "127.0.0.1".to_string(),
///     #     port: 8080,
///     #     listen_all_interfaces: false,
///     #     allow_insecure: false,
///     #     insecure_port: 0,
///     # },
///     # certificate_authority: None,
///     # compression: product_os_proxy::NetworkProxyCompression::None,
///     # custom_requester: false,
///     # enable_tunnel: false,
///     # ..Default::default()
/// };
///
/// let mut proxy = Proxy::new(config);
/// proxy.run().await;
/// # }
/// ```
///
/// # Thread Safety
///
/// `Proxy` is neither `Send` nor `Sync` as it manages mutable state. Use it within
/// a single async task. The internal proxy implementation is thread-safe and handles
/// concurrent connections.
pub struct Proxy {
    key: String,

    config: crate::config::NetworkProxy,
    log_trace: LogTrace,
    vpn_config: Option<product_os_vpn::VPN>,

    middleware: Option<ProxyMiddleware>,
    #[allow(dead_code, clippy::struct_field_names)]
    underlying_proxy:
        Option<Arc<mitm::Proxy<ProxyClient, ProxyCa, ProxyMiddleware, ProxyMiddleware>>>,
    /// `JoinHandle` for the server task, so callers can await it after `halt()` if desired.
    server_task: Option<tokio::task::JoinHandle<Result<(), String>>>,
    #[cfg(feature = "relay")]
    relay_runtime: Option<Arc<RelayRuntime>>,
}

impl Proxy {
    /// Creates a new proxy instance with the given configuration.
    ///
    /// This constructor initializes the proxy with a unique key and assigns random ports
    /// if they are set to 0 in the configuration.
    ///
    /// # Arguments
    ///
    /// * `config` - Network proxy configuration including host, port, TLS settings, and tunneling options
    ///
    /// # Returns
    ///
    /// A new `Proxy` instance in the uninitialized state
    ///
    /// # Examples
    ///
    /// ```
    /// use product_os_proxy::Proxy;
    /// use product_os_proxy::NetworkProxy;
    ///
    /// let config = NetworkProxy {
    ///     # network: product_os_proxy::NetworkProxyNetwork {
    ///     #     secure: true,
    ///     #     host: "127.0.0.1".to_string(),
    ///     #     port: 0, // Random port will be assigned
    ///     #     listen_all_interfaces: false,
    ///     #     allow_insecure: false,
    ///     #     insecure_port: 0,
    ///     # },
    ///     # certificate_authority: None,
    ///     # compression: product_os_proxy::NetworkProxyCompression::None,
    ///     # custom_requester: false,
    ///     # enable_tunnel: false,
    ///     # ..Default::default()
    /// };
    ///
    /// let proxy = Proxy::new(config);
    /// assert!(proxy.get_port() > 0); // Port was assigned
    /// ```
    #[must_use]
    pub fn new(mut config: crate::config::NetworkProxy) -> Self {
        config.apply_timeout_defaults();
        let mut random_generator = product_os_security::RandomGenerator::new(None);
        let key = random_generator.get_random_string(10);

        // Define the proxy port if set to zero
        if config.network.port == 0 {
            config.network.port = u16::try_from(random_generator.get_random_usize(1025, 65535))
                .expect("random port must fit in u16");
        }

        if config.network.insecure_port == 0 {
            loop {
                let insecure_port = u16::try_from(random_generator.get_random_usize(1025, 65535))
                    .expect("random port must fit in u16");
                if insecure_port != config.network.port {
                    config.network.insecure_port = insecure_port;
                    break;
                }
            }
        }

        Self {
            key,
            config,
            log_trace: LogTrace::noop(),
            vpn_config: None,
            middleware: None,
            underlying_proxy: None,
            server_task: None,
            #[cfg(feature = "relay")]
            relay_runtime: None,
        }
    }

    /// Supplies the consuming application's event hook before this proxy starts.
    ///
    /// The proxy defaults to a no-op hook for library compatibility. Hosts that
    /// need proxy diagnostics should inject their registry-owned hook here.
    pub fn with_log_trace(&mut self, log_trace: LogTrace) -> &mut Self {
        self.log_trace = log_trace;
        self
    }

    /// Adds a consuming hook alongside the currently configured hook.
    ///
    /// Both hooks are attempted even when one returns an error. Existing hook
    /// counters remain attached. Repeated additions are not deduplicated; use
    /// `with_log_trace` when replacement is intended.
    pub fn add_log_trace(&mut self, log_trace: LogTrace) -> &mut Self {
        let previous = std::mem::replace(&mut self.log_trace, LogTrace::noop());
        self.log_trace = LogTrace::new(product_os_log_trace::CompositeHook::new(vec![previous, log_trace]));
        self
    }

    /// Supplies the live gateway runtime for a configured relay-only route.
    ///
    /// The runtime is injected rather than serialized so credentials and gateway connections
    /// never appear in the proxy configuration file.
    #[cfg(feature = "relay")]
    pub fn use_relay_runtime(&mut self, relay_runtime: Arc<RelayRuntime>) -> &mut Self {
        self.relay_runtime = Some(relay_runtime);
        self
    }

    /// Registers the exact ephemeral worker loopback port used by its private
    /// browser automation WebSocket. No other local destination bypasses relay
    /// routing through this exception.
    #[cfg(feature = "relay")]
    pub fn register_local_automation_port(&self, port: u16) {
        if let Some(runtime) = &self.relay_runtime {
            runtime.register_local_automation_port(port);
        }
    }

    /// Removes a previously registered local automation port.
    #[cfg(feature = "relay")]
    pub fn unregister_local_automation_port(&self, port: u16) {
        if let Some(runtime) = &self.relay_runtime {
            runtime.unregister_local_automation_port(port);
        }
    }

    /// Sets the middleware to be used for request/response processing.
    ///
    /// Middleware allows you to intercept, inspect, and modify HTTP requests and responses
    /// as they flow through the proxy. Pass `None` to use the default pass-through middleware.
    ///
    /// # Arguments
    ///
    /// * `middleware` - Optional middleware instance, or `None` for default behavior
    ///
    /// # Examples
    ///
    /// ```
    /// use product_os_proxy::{Proxy, ProxyMiddleware};
    /// use product_os_server::ProductOSMiddlewareAsync;
    /// use std::sync::Arc;
    ///
    /// # let config = product_os_proxy::NetworkProxy {
    /// #     network: product_os_proxy::NetworkProxyNetwork {
    /// #         secure: true,
    /// #         host: "127.0.0.1".to_string(),
    /// #         port: 8080,
    /// #         listen_all_interfaces: false,
    /// #         allow_insecure: false,
    /// #         insecure_port: 0,
    /// #     },
    /// #     certificate_authority: None,
    /// #     compression: product_os_proxy::NetworkProxyCompression::None,
    /// #     custom_requester: false,
    /// #     enable_tunnel: false,
    /// #     ..Default::default()
    /// # };
    /// let mut proxy = Proxy::new(config);
    ///
    /// // Set custom middleware
    /// // let my_middleware = ProxyMiddleware::new(Arc::new(MyMiddleware));
    /// // proxy.set_middleware(Some(my_middleware));
    ///
    /// // Or use default
    /// proxy.set_middleware(None);
    /// ```
    pub fn set_middleware(&mut self, middleware: Option<ProxyMiddleware>) {
        self.middleware = middleware;
    }

    /// Sets the VPN configuration for tunneling proxy traffic.
    ///
    /// When VPN tunneling is enabled in the proxy configuration, all outbound traffic
    /// will be routed through the specified VPN connection.
    ///
    /// # Arguments
    ///
    /// * `vpn_config` - Optional VPN configuration, or `None` to disable VPN tunneling
    ///
    /// # Note
    ///
    /// This requires the `vpn` feature to be enabled.
    ///
    /// # Examples
    ///
    /// ```
    /// use product_os_proxy::Proxy;
    ///
    /// # let config = product_os_proxy::NetworkProxy {
    /// #     network: product_os_proxy::NetworkProxyNetwork {
    /// #         secure: true,
    /// #         host: "127.0.0.1".to_string(),
    /// #         port: 8080,
    /// #         listen_all_interfaces: false,
    /// #         allow_insecure: false,
    /// #         insecure_port: 0,
    /// #     },
    /// #     certificate_authority: None,
    /// #     compression: product_os_proxy::NetworkProxyCompression::None,
    /// #     custom_requester: false,
    /// #     enable_tunnel: false,
    /// #     ..Default::default()
    /// # };
    /// let mut proxy = Proxy::new(config);
    /// proxy.set_vpn_config(None);
    /// ```
    pub fn set_vpn_config(&mut self, vpn_config: Option<product_os_vpn::VPN>) {
        self.vpn_config = vpn_config;
    }

    /// Starts the proxy server.
    ///
    /// Initializes and starts the proxy server in the background via `tokio::spawn`.
    /// It performs the following operations:
    /// 1. Loads or generates TLS certificates
    /// 2. Configures the proxy builder with all settings
    /// 3. Sets up VPN or Tor tunneling if enabled
    /// 4. Starts accepting connections on the configured port
    ///
    /// The proxy runs in a spawned task, but this method waits until startup has definitively
    /// succeeded before returning.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - Certificate authority configuration or files are not provided
    /// - Tor client fails to initialize (with `tor` feature)
    /// - Proxy builder fails to build
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use product_os_proxy::Proxy;
    ///
    /// # async fn example() -> Result<(), product_os_utilities::ProductOSError> {
    /// # let config = product_os_proxy::NetworkProxy {
    /// #     network: product_os_proxy::NetworkProxyNetwork {
    /// #         secure: true,
    /// #         host: "127.0.0.1".to_string(),
    /// #         port: 8080,
    /// #         listen_all_interfaces: false,
    /// #         allow_insecure: false,
    /// #         insecure_port: 0,
    /// #     },
    /// #     certificate_authority: None,
    /// #     compression: product_os_proxy::NetworkProxyCompression::None,
    /// #     custom_requester: false,
    /// #     enable_tunnel: false,
    /// #     ..Default::default()
    /// # };
    /// let mut proxy = Proxy::new(config);
    /// proxy.run().await?;
    /// // Proxy is now running in the background
    /// # Ok(())
    /// # }
    /// ```
    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    #[allow(clippy::unused_async, clippy::too_many_lines)]
    pub async fn run(&mut self) -> Result<(), ProductOSError> {
        let mut config = product_os_server::ServerConfig::new();
        config.network = product_os_server::Network {
            protocol: if self.config.network.secure {
                "https".to_string()
            } else {
                "http".to_string()
            },
            secure: self.config.network.secure,
            host: self.config.network.host.clone(),
            port: self.config.network.port,
            listen_all_interfaces: self.config.network.listen_all_interfaces,
            allow_insecure: self.config.network.allow_insecure,
            insecure_port: self.config.network.insecure_port,
            insecure_use_different_port: false,
            insecure_force_secure: false,
            connect_info: false,
        };

        let cert_config = self
            .config
            .certificate_authority
            .clone()
            .ok_or_else(|| {
                events::lifecycle_cause_failed(&self.log_trace, events::LifecycleStage::CaLoad,
                    "ca_configuration_missing", "The proxy has no certificate authority configuration.");
                ProductOSError::from(ProxyError::NoCertificateAuthority)
            })?;

        let loaded_ca = crate::ca::loader::load_certificate_authority_with_log_trace(
            &cert_config, &self.log_trace,
        )?;

        if let Some(trust) = &cert_config.trust {
            match loaded_ca.to_managed_config() {
                Some(managed_config) => {
                    match product_os_security::certificates::ManagedCa::load_or_create(
                        &managed_config,
                    ) {
                        Ok(managed) => {
                            let _ = crate::ca::run_startup_trust_guide_with_log_trace(
                                &managed,
                                trust,
                                &self.config.network.host,
                                self.config.network.port,
                                &self.log_trace,
                            )
                            .await;
                        }
                        Err(error) => events::certificate_failed(
                            &self.log_trace,
                            events::LifecycleStage::CaTrust,
                            &error,
                        ),
                    }
                }
                None => events::lifecycle_degraded(
                    &self.log_trace,
                    events::LifecycleStage::CaTrust,
                    events::FailureReason::Unavailable,
                ),
            }
        }

        let post_startup_trust = cert_config.trust.clone();
        let post_startup_cert_paths = (loaded_ca.cert_path.clone(), loaded_ca.key_path.clone());
        let post_startup_host = self.config.network.host.clone();
        let post_startup_port = self.config.network.port;

        let certificates = loaded_ca.certificates.clone();

        let socket_address = ServerConfig::get_socket_address(
            self.config.network.host.as_str(),
            self.config.network.port,
            self.config.network.listen_all_interfaces,
        );

        let base_middleware = self
            .middleware
            .clone()
            .unwrap_or_else(|| ProxyMiddleware::new(Arc::new(DefaultAsyncMiddleware::new())));
        let opaque_tls = self.config.opaque_tls || base_middleware.opaque_tls_enabled();
        let base_middleware = base_middleware.with_opaque_tls(opaque_tls);

        let serve_endpoint = cert_config
            .managed
            .as_ref()
            .is_some_and(|m| m.serve_cert_endpoint);

        let http_handler = if serve_endpoint {
            let inner = base_middleware.middleware_handler();
            ProxyMiddleware::new(Arc::new(crate::ca::CaServeMiddleware::new(
                inner,
                loaded_ca.cert_pem.clone(),
                self.config.network.host.clone(),
                self.config.network.port,
            )))
            .with_opaque_tls(opaque_tls)
        } else {
            base_middleware
        };

        let mut proxy_builder = mitm::Proxy::https_builder()
            .use_address(socket_address)
            .use_certificate_authority(certificates.clone())
            .with_log_trace(self.log_trace.clone())
            .use_compression(self.config.compression)
            .use_rustls_client()?
            .use_http_handler(http_handler.clone())
            .use_websocket_handler(http_handler);

        if self.config.connect_timeout > 0 {
            proxy_builder = proxy_builder.use_connect_timeout(self.config.connect_timeout);
        }
        if self.config.request_timeout > 0 {
            proxy_builder = proxy_builder.use_request_timeout(self.config.request_timeout);
        }

        #[cfg(feature = "relay")]
        if self.config.relay_route.is_some() {
            let relay_runtime = self.relay_runtime.clone().ok_or_else(|| {
                ProductOSError::GenericError(
                    "relay_route is configured but no live RelayRuntime was supplied".into(),
                )
            })?;
            proxy_builder = proxy_builder.use_relay_runtime(relay_runtime);
        }

        #[cfg(not(feature = "relay"))]
        if self.config.relay_route.is_some() {
            return Err(ProductOSError::GenericError(
                "relay_route is configured but product-os-proxy was built without the relay feature"
                    .into(),
            ));
        }

        if self.config.custom_requester {
            proxy_builder = proxy_builder
                .use_custom_requester(product_os_request::ProductOSRequestClient::new());
        }

        if self.config.enable_tunnel {
            match self.config.tunnel_settings.tunnel_type {
                crate::config::TunnelType::Tor => {
                    #[cfg(any())]
                    {
                        proxy_builder = proxy_builder.use_tor_client().await.map_err(|_| {
                            events::lifecycle_failed(
                                &self.log_trace,
                                events::LifecycleStage::TorInit,
                                events::FailureReason::Failed,
                            );
                            ProductOSError::from(ProxyError::TorBootstrapFailed(
                                "tor bootstrap failed".into(),
                            ))
                        })?;
                    }
                                    {
                        events::lifecycle_failed(
                            &self.log_trace,
                            events::LifecycleStage::TorInit,
                            events::FailureReason::Unavailable,
                        );
                        return Err(ProductOSError::from(ProxyError::TorFeatureDisabled));
                    }
                }
                crate::config::TunnelType::Vpn => {
                    #[cfg(feature = "vpn")]
                    {
                        match &self.vpn_config {
                            None => {
                                events::lifecycle_failed(
                                    &self.log_trace,
                                    events::LifecycleStage::VpnInit,
                                    events::FailureReason::Unavailable,
                                );
                                return Err(ProductOSError::from(ProxyError::VpnConfigMissing));
                            }
                            Some(vpn_conf) => {
                                proxy_builder = proxy_builder.use_vpn_client(vpn_conf.clone());
                            }
                        }
                    }
                    #[cfg(not(feature = "vpn"))]
                    {
                        events::lifecycle_failed(
                            &self.log_trace,
                            events::LifecycleStage::VpnInit,
                            events::FailureReason::Unavailable,
                        );
                        return Err(ProductOSError::from(ProxyError::VpnFeatureDisabled));
                    }
                }
            }
        }

        let proxy = proxy_builder
            .build()
            .map_err(|e| ProductOSError::from(ProxyError::BuildFailed(format!("{e:?}"))))?;

        self.underlying_proxy = Some(Arc::new(proxy));

        if let Some(proxy) = &self.underlying_proxy {
            let proxy_clone = proxy.clone();
            let log_trace = self.log_trace.clone();
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();

            let handle = tokio::spawn(async move {
                let result = proxy_clone.start_with_signal(Some(started_tx)).await;
                match result {
                    Ok(()) => Ok(()),
                    Err(e) => {
                        events::lifecycle_failed(
                            &log_trace,
                            events::LifecycleStage::ServerRuntime,
                            events::FailureReason::Failed,
                        );
                        let message = e.to_string();
                        Err(message)
                    }
                }
            });
            match started_rx.await {
                Ok(Ok(())) => {
                    self.server_task = Some(handle);
                }
                Ok(Err(message)) => {
                    let _ = handle.await;
                    self.underlying_proxy = None;
                    return Err(ProductOSError::from(ProxyError::StartupFailed(message)));
                }
                Err(_) => {
                    events::lifecycle_failed(
                        &self.log_trace,
                        events::LifecycleStage::ServerStart,
                        events::FailureReason::EarlyExit,
                    );
                    let task_result = handle.await.ok().and_then(Result::err);
                    self.underlying_proxy = None;
                    let message = task_result.unwrap_or_else(|| {
                        "proxy startup task ended before signaling readiness".to_string()
                    });
                    return Err(ProductOSError::from(ProxyError::StartupFailed(message)));
                }
            }

            if let Some(trust) = post_startup_trust {
                if trust.active_https_probe {
                    if let (Some(cert_path), Some(key_path)) = post_startup_cert_paths {
                        let managed_config = crate::ca::LoadedCa {
                            cert_path: Some(cert_path),
                            key_path: Some(key_path),
                            certificates: certificates.clone(),
                            cert_pem: Vec::new(),
                        }
                        .to_managed_config();
                        let post_startup_log_trace = self.log_trace.clone();
                        tokio::spawn(async move {
                            let Some(managed_config) = managed_config else {
                                events::lifecycle_degraded(
                                    &post_startup_log_trace,
                                    events::LifecycleStage::CaTrust,
                                    events::FailureReason::Unavailable,
                                );
                                return;
                            };
                            let managed =
                                match product_os_security::certificates::ManagedCa::load_or_create(
                                    &managed_config,
                                ) {
                                    Ok(managed) => managed,
                                    Err(error) => {
                                        events::certificate_failed(
                                            &post_startup_log_trace,
                                            events::LifecycleStage::CaTrust,
                                            &error,
                                        );
                                        return;
                                    }
                                };
                            let _ = crate::ca::run_post_startup_active_probe_with_log_trace(
                                &managed,
                                &trust,
                                &post_startup_host,
                                post_startup_port,
                                &post_startup_log_trace,
                            )
                            .await;
                        });
                    }
                }
            }
        }

        Ok(())
    }

    /// Stops the running proxy server gracefully.
    ///
    /// Requests the proxy to stop accepting new connections and shut down.
    /// It waits for the proxy to complete its shutdown sequence.
    ///
    /// # Returns
    ///
    /// * `Ok(())` - If the proxy was successfully stopped
    /// * `Err(ProductOSError)` - If the proxy was not running or could not be stopped
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - The proxy was never started (no underlying proxy exists)
    /// - The proxy is not in a running state
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use product_os_proxy::Proxy;
    ///
    /// # async fn example() -> Result<(), product_os_utilities::ProductOSError> {
    /// # let config = product_os_proxy::NetworkProxy {
    /// #     network: product_os_proxy::NetworkProxyNetwork {
    /// #         secure: true,
    /// #         host: "127.0.0.1".to_string(),
    /// #         port: 8080,
    /// #         listen_all_interfaces: false,
    /// #         allow_insecure: false,
    /// #         insecure_port: 0,
    /// #     },
    /// #     certificate_authority: None,
    /// #     compression: product_os_proxy::NetworkProxyCompression::None,
    /// #     custom_requester: false,
    /// #     enable_tunnel: false,
    /// #     ..Default::default()
    /// # };
    /// let mut proxy = Proxy::new(config);
    /// proxy.run().await?;
    ///
    /// // Stop the proxy
    /// proxy.halt().await?;
    /// # Ok(())
    /// # }
    /// ```
    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    pub async fn halt(&mut self) -> Result<(), ProductOSError> {
        match &self.underlying_proxy {
            None => Err(ProductOSError::from(ProxyError::NoUnderlyingProxy)),
            Some(proxy) => {
                let proxy_clone = proxy.clone();
                proxy_clone.stop().await?;
                // Wait for the server task to finish exiting
                if let Some(handle) = self.server_task.take() {
                    match handle.await {
                        Ok(Ok(())) => {}
                        Ok(Err(message)) => {
                            self.underlying_proxy = None;
                            return Err(ProductOSError::from(ProxyError::StartupFailed(message)));
                        }
                        Err(err) => {
                            self.underlying_proxy = None;
                            return Err(ProductOSError::from(ProxyError::StartupFailed(
                                err.to_string(),
                            )));
                        }
                    }
                }
                self.underlying_proxy = None;
                Ok(())
            }
        }
    }

    /// Restarts the proxy server.
    ///
    /// This is a convenience method that stops the proxy and then starts it again.
    /// It performs a graceful shutdown followed by reinitialization.
    ///
    /// # Returns
    ///
    /// * `Ok(())` - If the proxy was successfully restarted
    /// * `Err(ProductOSError)` - If the proxy could not be stopped or started
    ///
    /// # Errors
    ///
    /// Returns an error if the proxy was not running or if the restart sequence fails.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use product_os_proxy::Proxy;
    ///
    /// # async fn example() -> Result<(), product_os_utilities::ProductOSError> {
    /// # let config = product_os_proxy::NetworkProxy {
    /// #     network: product_os_proxy::NetworkProxyNetwork {
    /// #         secure: true,
    /// #         host: "127.0.0.1".to_string(),
    /// #         port: 8080,
    /// #         listen_all_interfaces: false,
    /// #         allow_insecure: false,
    /// #         insecure_port: 0,
    /// #     },
    /// #     certificate_authority: None,
    /// #     compression: product_os_proxy::NetworkProxyCompression::None,
    /// #     custom_requester: false,
    /// #     enable_tunnel: false,
    /// #     ..Default::default()
    /// # };
    /// let mut proxy = Proxy::new(config);
    /// proxy.run().await?;
    ///
    /// // Restart to apply new configuration
    /// proxy.rerun().await?;
    /// # Ok(())
    /// # }
    /// ```
    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    pub async fn rerun(&mut self) -> Result<(), ProductOSError> {
        self.halt().await?;
        self.run().await
    }

    /// Returns the current state of the proxy server.
    ///
    /// # Returns
    ///
    /// The current [`ProxyState`], which can be:
    /// - `Uninitialized` - Proxy was created but never started
    /// - `Initialized` - Proxy is built but not yet accepting connections
    /// - `Started` - Proxy is running and accepting connections
    /// - `StopRequested` - Stop has been requested but not yet completed
    /// - `Stopped` - Proxy has been stopped
    ///
    /// # Examples
    ///
    /// ```
    /// use product_os_proxy::{Proxy, ProxyState};
    ///
    /// # let config = product_os_proxy::NetworkProxy {
    /// #     network: product_os_proxy::NetworkProxyNetwork {
    /// #         secure: true,
    /// #         host: "127.0.0.1".to_string(),
    /// #         port: 8080,
    /// #         listen_all_interfaces: false,
    /// #         allow_insecure: false,
    /// #         insecure_port: 0,
    /// #     },
    /// #     certificate_authority: None,
    /// #     compression: product_os_proxy::NetworkProxyCompression::None,
    /// #     custom_requester: false,
    /// #     enable_tunnel: false,
    /// #     ..Default::default()
    /// # };
    /// let proxy = Proxy::new(config);
    /// assert_eq!(proxy.get_state(), ProxyState::Uninitialized);
    /// ```
    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    #[must_use]
    pub fn get_state(&self) -> ProxyState {
        match &self.underlying_proxy {
            None => ProxyState::Uninitialized,
            Some(proxy) => proxy.get_state(),
        }
    }

    /// Returns the current state of the proxy (always `Uninitialized` without TLS features).
    #[cfg(not(all(feature = "rustls_client", feature = "rcgen_ca")))]
    #[must_use]
    pub fn get_state(&self) -> ProxyState {
        ProxyState::Uninitialized
    }

    /// Returns a reference to the proxy configuration.
    ///
    /// This allows inspection of the current proxy settings without taking ownership.
    ///
    /// # Returns
    ///
    /// A reference to the [`NetworkProxy`] configuration
    ///
    /// # Examples
    ///
    /// ```
    /// use product_os_proxy::Proxy;
    ///
    /// # let config = product_os_proxy::NetworkProxy {
    /// #     network: product_os_proxy::NetworkProxyNetwork {
    /// #         secure: true,
    /// #         host: "127.0.0.1".to_string(),
    /// #         port: 8080,
    /// #         listen_all_interfaces: false,
    /// #         allow_insecure: false,
    /// #         insecure_port: 0,
    /// #     },
    /// #     certificate_authority: None,
    /// #     compression: product_os_proxy::NetworkProxyCompression::None,
    /// #     custom_requester: false,
    /// #     enable_tunnel: false,
    /// #     ..Default::default()
    /// # };
    /// let proxy = Proxy::new(config);
    /// let config = proxy.get_config();
    /// println!("Proxy host: {}", config.network.host);
    /// ```
    #[must_use]
    pub fn get_config(&self) -> &crate::config::NetworkProxy {
        &self.config
    }

    /// Returns the port the proxy is configured to listen on.
    ///
    /// # Returns
    ///
    /// The TCP port number (1025-65535) that the proxy will bind to
    ///
    /// # Examples
    ///
    /// ```
    /// use product_os_proxy::Proxy;
    ///
    /// # let config = product_os_proxy::NetworkProxy {
    /// #     network: product_os_proxy::NetworkProxyNetwork {
    /// #         secure: true,
    /// #         host: "127.0.0.1".to_string(),
    /// #         port: 8080,
    /// #         listen_all_interfaces: false,
    /// #         allow_insecure: false,
    /// #         insecure_port: 0,
    /// #     },
    /// #     certificate_authority: None,
    /// #     compression: product_os_proxy::NetworkProxyCompression::None,
    /// #     custom_requester: false,
    /// #     enable_tunnel: false,
    /// #     ..Default::default()
    /// # };
    /// let proxy = Proxy::new(config);
    /// println!("Proxy listening on port: {}", proxy.get_port());
    /// ```
    #[must_use]
    pub fn get_port(&self) -> u16 {
        self.config.network.port
    }

    #[cfg(test)]
    #[must_use]
    /// Test-only accessor for middleware (avoids making the field pub).
    pub fn test_middleware(&self) -> &Option<ProxyMiddleware> {
        &self.middleware
    }

    #[cfg(test)]
    #[must_use]
    /// Test-only accessor for `vpn_config` (avoids making the field pub).
    pub fn test_vpn_config(&self) -> &Option<product_os_vpn::VPN> {
        &self.vpn_config
    }

    /// Generates or loads a Certificate Authority for HTTPS interception.
    ///
    /// This static method creates a new CA certificate that can be used to sign
    /// temporary certificates for intercepted HTTPS connections.
    ///
    /// # Arguments
    ///
    /// * `cert_path` - Optional tuple of (`certificate_file`, `key_file`) paths.
    ///   - `None` - Generates a new self-signed CA certificate
    ///   - `Some((cert, key))` - Loads existing certificate and private key from files
    ///
    /// # Returns
    ///
    /// A [`Certificates`] instance containing the CA certificate and private key
    ///
    /// # Security Warning
    ///
    /// The generated or loaded CA certificate must be trusted by clients for HTTPS
    /// interception to work. Never share the private key. Store it securely.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use product_os_proxy::Proxy;
    ///
    /// // Generate new in-memory CA
    /// let ca = Proxy::generate_certificate_authority(None);
    ///
    /// // Or load/create a managed CA on disk
    /// let managed = Proxy::load_or_create_managed_certificate_authority(None).unwrap();
    ///
    /// // Or load existing CA
    /// let ca = Proxy::generate_certificate_authority(
    ///     Some(("ca.pem".to_string(), "ca-key.pem".to_string()))
    /// );
    /// ```
    #[must_use]
    pub fn generate_certificate_authority(cert_path: Option<(String, String)>) -> Certificates {
        match cert_path {
            None => Certificates::new_ca_with_profile(
                &product_os_security::certificates::CaProfile::development(),
                Some(CertificatesFormat::Pkcs8),
            ),
            Some((cert_file, key_file)) => {
                Certificates::new_ca_from_file(cert_file, key_file, None)
            }
        }
    }

    /// Load or create a managed Certificate Authority backed by on-disk storage.
    ///
    /// When `storage_path` is `None`, the default managed CA storage directory is used.
    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    pub fn load_or_create_managed_certificate_authority(
        storage_path: Option<std::path::PathBuf>,
    ) -> Result<LoadedCa, ProductOSError> {
        let ca_config = crate::config::NetworkProxyCertificateAuthority {
            managed: Some(crate::config::NetworkProxyCertificateAuthorityManaged {
                enabled: true,
                storage_path: storage_path.map(|path| path.display().to_string()),
                ..Default::default()
            }),
            ..Default::default()
        };
        crate::ca::load_certificate_authority(&ca_config)
    }
}

#[async_trait]
impl Service for Proxy {
    async fn register(&self, _service: Arc<dyn Service>) -> RegistryService {
        events::lifecycle_degraded(
            &self.log_trace,
            events::LifecycleStage::ServiceRegistration,
            events::FailureReason::Unavailable,
        );
        RegistryService {
            identifier: "Proxy".to_string(),
            key: self.key.clone(),
            kind: "Proxy".to_string(),
            active: false,
            enabled: false,
            created_at: Default::default(),
            updated_at: Default::default(),
            service: None,
            service_mut: None,
        }
    }

    async fn register_mut(&self, service: Arc<Mutex<dyn Service>>) -> RegistryService {
        RegistryService {
            identifier: "Proxy".to_string(),
            key: self.key.clone(),
            kind: "Proxy".to_string(),
            active: false,
            enabled: false,
            created_at: Default::default(),
            updated_at: Default::default(),
            service: None,
            service_mut: Some(service),
        }
    }

    fn identifier(&self) -> String {
        "Proxy".to_string()
    }

    fn key(&self) -> String {
        self.key.clone()
    }

    fn is_enabled(&self) -> bool {
        self.config.enable
    }

    fn is_active(&self) -> bool {
        // Proxy is active if it's in Started state
        matches!(self.get_state(), ProxyState::Started)
    }

    async fn status(&self) -> Result<(), ()> {
        if matches!(self.get_state(), ProxyState::Started) {
            Ok(())
        } else {
            Err(())
        }
    }

    async fn init_service(&self) -> Result<(), ()> {
        // Initialization is done in new(), so this is a no-op
        Ok(())
    }

    async fn start(&self) -> Result<(), ()> {
        // Proxy requires mutable access to start
        Err(())
    }

    async fn stop(&self) -> Result<(), ()> {
        // Proxy requires mutable access to stop
        Err(())
    }

    async fn restart(&self) -> Result<(), ()> {
        // Proxy requires mutable access to restart
        Err(())
    }

    async fn init_service_mut(&mut self) -> Result<(), ()> {
        // Initialization is done in new(), so this is a no-op
        Ok(())
    }

    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    async fn start_mut(&mut self) -> Result<(), ()> {
        self.run().await.map_err(|_e| {
            events::lifecycle_failed(
                &self.log_trace,
                events::LifecycleStage::ServerStart,
                events::FailureReason::Failed,
            );
        })
    }

    #[cfg(not(all(feature = "rustls_client", feature = "rcgen_ca")))]
    async fn start_mut(&mut self) -> Result<(), ()> {
        events::lifecycle_failed(
            &self.log_trace,
            events::LifecycleStage::ServerStart,
            events::FailureReason::Unavailable,
        );
        Err(())
    }

    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    async fn stop_mut(&mut self) -> Result<(), ()> {
        match self.halt().await {
            Ok(()) => Ok(()),
            Err(_) => Err(()),
        }
    }

    #[cfg(not(all(feature = "rustls_client", feature = "rcgen_ca")))]
    async fn stop_mut(&mut self) -> Result<(), ()> {
        Err(())
    }

    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    async fn restart_mut(&mut self) -> Result<(), ()> {
        match self.rerun().await {
            Ok(()) => Ok(()),
            Err(_) => Err(()),
        }
    }

    #[cfg(not(all(feature = "rustls_client", feature = "rcgen_ca")))]
    async fn restart_mut(&mut self) -> Result<(), ()> {
        Err(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{
        NetworkProxy, NetworkProxyCertificateAuthority, NetworkProxyCertificateAuthorityManaged,
        NetworkProxyCompression, NetworkProxyNetwork, NetworkProxyTunnel, TunnelType,
    };
    use tempfile::TempDir;

    /// Helper function to create a basic test configuration
    fn create_test_config() -> NetworkProxy {
        NetworkProxy {
            enable: true,
            network: NetworkProxyNetwork {
                secure: true,
                host: "127.0.0.1".to_string(),
                port: 0, // Random port will be assigned
                listen_all_interfaces: false,
                allow_insecure: false,
                insecure_port: 0,
            },
            certificate_authority: None, // Tests won't actually start the proxy
            compression: NetworkProxyCompression::None,
            custom_requester: false,
            enable_tunnel: false,
            ..Default::default()
        }
    }

    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    fn create_managed_test_config() -> (NetworkProxy, TempDir) {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut config = create_test_config();
        config.certificate_authority = Some(NetworkProxyCertificateAuthority {
            managed: Some(NetworkProxyCertificateAuthorityManaged {
                enabled: true,
                storage_path: Some(dir.path().display().to_string()),
                ..Default::default()
            }),
            ..Default::default()
        });
        (config, dir)
    }

    #[test]
    fn test_proxy_new_creates_instance() {
        let config = create_test_config();
        let proxy = Proxy::new(config);

        // Verify that proxy was created and has a key
        let key = proxy.key();
        assert!(!key.is_empty());
        assert_eq!(key.len(), 10);
    }

    #[test]
    fn test_proxy_new_assigns_random_port_when_zero() {
        let config = create_test_config();
        let proxy = Proxy::new(config);

        // Port should be assigned a random value between 1025 and 65535
        let port = proxy.get_port();
        assert!(port >= 1025);
        assert_ne!(port, proxy.get_config().network.insecure_port);
    }

    #[test]
    fn test_proxy_new_preserves_explicit_port() {
        let mut config = create_test_config();
        config.network.port = 8080;
        let proxy = Proxy::new(config);

        assert_eq!(proxy.get_port(), 8080);
    }

    #[test]
    fn test_proxy_get_config_returns_reference() {
        let config = create_test_config();
        let proxy = Proxy::new(config);

        let retrieved_config = proxy.get_config();
        assert_eq!(retrieved_config.network.host, "127.0.0.1");
        assert!(retrieved_config.network.secure);
    }

    #[test]
    fn test_proxy_get_state_uninitialized() {
        let config = create_test_config();
        let proxy = Proxy::new(config);

        // Before run() is called, proxy should be uninitialized
        assert_eq!(proxy.get_state(), ProxyState::Uninitialized);
    }

    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    #[test]
    fn test_proxy_set_middleware() {
        let config = create_test_config();
        let mut proxy = Proxy::new(config);

        let middleware = ProxyMiddleware::new(Arc::new(DefaultAsyncMiddleware::new()));
        proxy.set_middleware(Some(middleware));

        // Middleware should be set
        assert!(proxy.test_middleware().is_some());
    }

    #[test]
    fn test_proxy_set_middleware_none() {
        let config = create_test_config();
        let mut proxy = Proxy::new(config);

        proxy.set_middleware(None);

        // Middleware should be None
        assert!(proxy.test_middleware().is_none());
    }

    #[test]
    fn test_proxy_set_vpn_config() {
        let config = create_test_config();
        let mut proxy = Proxy::new(config);

        proxy.set_vpn_config(None);

        // VPN config should be None
        assert!(proxy.test_vpn_config().is_none());
    }

    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    #[tokio::test]
    async fn test_proxy_halt_without_underlying_proxy_returns_error() {
        let config = create_test_config();
        let mut proxy = Proxy::new(config);

        // Calling halt before run should return an error
        let result = proxy.halt().await;
        assert!(result.is_err());
    }

    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    #[tokio::test]
    async fn test_proxy_rerun_without_underlying_proxy_returns_error() {
        let config = create_test_config();
        let mut proxy = Proxy::new(config);

        // Calling rerun before run should return an error
        let result = proxy.rerun().await;
        assert!(result.is_err());
    }

    #[test]
    fn test_proxy_generate_certificate_authority_with_none() {
        let certs = Proxy::generate_certificate_authority(None);

        // Should generate new certificates
        assert!(!certs.certificates.is_empty());
    }

    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    #[test]
    fn test_proxy_middleware_new() {
        let middleware_handler = Arc::new(DefaultAsyncMiddleware::new());
        let _middleware = ProxyMiddleware::new(middleware_handler);
        // Successfully created without panic - the constructor validated the Arc<dyn ...> input
    }

    #[test]
    fn test_proxy_middleware_default() {
        let _middleware = ProxyMiddleware::default();
        // Successfully created default middleware without panic
    }

    #[test]
    fn test_proxy_state_enum_equality() {
        assert_eq!(ProxyState::Uninitialized, ProxyState::Uninitialized);
        assert_eq!(ProxyState::Initialized, ProxyState::Initialized);
        assert_eq!(ProxyState::Started, ProxyState::Started);
        assert_eq!(ProxyState::StopRequested, ProxyState::StopRequested);
        assert_eq!(ProxyState::Stopped, ProxyState::Stopped);

        assert_ne!(ProxyState::Uninitialized, ProxyState::Initialized);
    }

    #[test]
    fn test_proxy_state_enum_clone() {
        let state = ProxyState::Started;
        let cloned = state;
        assert_eq!(state, cloned);
    }

    #[test]
    fn test_proxy_service_trait_identifier() {
        let config = create_test_config();
        let proxy = Proxy::new(config);

        assert_eq!(proxy.identifier(), "Proxy");
    }

    #[test]
    fn test_proxy_service_trait_key() {
        let config = create_test_config();
        let proxy = Proxy::new(config);

        let key = proxy.key();
        assert_eq!(key.len(), 10);
    }

    #[tokio::test]
    async fn test_proxy_service_trait_status_requires_running_proxy() {
        let config = create_test_config();
        let proxy = Proxy::new(config);

        let result = proxy.status().await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_proxy_service_trait_register_mut() {
        let config = create_test_config();
        let proxy = Proxy::new(config);
        let proxy_arc = Arc::new(Mutex::new(proxy));

        let config2 = create_test_config();
        let proxy2 = Proxy::new(config2);

        let registry = proxy2.register_mut(proxy_arc).await;

        assert_eq!(registry.identifier, "Proxy");
        assert_eq!(registry.kind, "Proxy");
        assert!(!registry.active);
        assert!(!registry.enabled);
    }

    #[test]
    fn test_proxy_service_trait_is_enabled_respects_config() {
        let mut config = create_test_config();
        config.enable = false;
        let proxy = Proxy::new(config);
        assert!(!proxy.is_enabled());

        let proxy = Proxy::new(create_test_config());
        assert!(proxy.is_enabled());
    }

    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    #[test]
    fn test_default_async_middleware_new() {
        let _middleware = DefaultAsyncMiddleware::new();
        // Successfully created without panic
    }

    // Test that ProxyState implements Debug
    #[test]
    fn test_proxy_state_debug() {
        let state = ProxyState::Started;
        let debug_str = format!("{state:?}");
        assert!(debug_str.contains("Started"));
    }

    // Test that ProxyState implements PartialEq
    #[test]
    fn test_proxy_state_partial_eq() {
        assert!(ProxyState::Started == ProxyState::Started);
        assert!(ProxyState::Started != ProxyState::Stopped);
    }

    /// Integration test: bind real listener, start proxy, send HTTP request through it to a mock upstream.
    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    #[tokio::test]
    async fn test_proxy_integration_forward_http_request() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;
        use tokio::net::TcpStream;

        let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();

        let certs = Proxy::generate_certificate_authority(None);
        let proxy = mitm::Proxy::https_builder()
            .use_listener(proxy_listener)
            .use_certificate_authority(certs)
            .use_rustls_client()
            .expect("rustls client config")
            .use_http_handler(ProxyMiddleware::default())
            .build()
            .unwrap();
        let proxy = Arc::new(proxy);

        let proxy_clone = proxy.clone();
        tokio::spawn(async move {
            let _ = proxy_clone.start().await;
        });

        tokio::time::sleep(std::time::Duration::from_millis(150)).await;

        let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_port = upstream_listener.local_addr().unwrap().port();

        let upstream_handle = tokio::spawn(async move {
            let (mut stream, _) = upstream_listener.accept().await.unwrap();
            let response = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK";
            let _ = stream.write_all(response).await;
            let _ = stream.flush().await;
        });

        let mut client = TcpStream::connect((std::net::IpAddr::from([127, 0, 0, 1]), proxy_port))
            .await
            .unwrap();
        let request = format!(
            "GET http://127.0.0.1:{upstream_port}/ HTTP/1.1\r\nHost: 127.0.0.1:{upstream_port}\r\n\r\n"
        );
        client.write_all(request.as_bytes()).await.unwrap();
        client.flush().await.unwrap();

        let mut buf = vec![0u8; 1024];
        let n = client.read(&mut buf).await.unwrap();
        let response = String::from_utf8_lossy(&buf[..n]);
        assert!(
            response.contains("200 OK"),
            "expected 200 OK in response, got: {response}"
        );

        let _ = proxy.stop().await;
        let _ = upstream_handle.await;
    }

    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    #[tokio::test]
    async fn test_proxy_run_waits_for_real_startup() {
        let (config, _dir) = create_managed_test_config();
        let mut proxy = Proxy::new(config);

        proxy.run().await.expect("proxy run");
        assert_eq!(proxy.get_state(), ProxyState::Started);
        assert!(proxy.status().await.is_ok());

        wait_for_proxy_ready("127.0.0.1", proxy.get_port())
            .await
            .expect("proxy ready");

        proxy.halt().await.expect("proxy halt");
        assert_eq!(proxy.get_state(), ProxyState::Uninitialized);
    }

    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    #[tokio::test]
    async fn test_proxy_run_surfaces_bind_failure() {
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let (mut config, _dir) = create_managed_test_config();
        config.network.port = port;
        config.network.insecure_port = port + 1;

        let mut proxy = Proxy::new(config);
        let err = proxy.run().await.expect_err("bind should fail");
        assert!(format!("{err}").contains("proxy startup failed"));
        assert_eq!(proxy.get_state(), ProxyState::Uninitialized);
    }

    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    #[tokio::test]
    async fn test_proxy_rerun_performs_real_restart() {
        let (config, _dir) = create_managed_test_config();
        let mut proxy = Proxy::new(config);

        proxy.run().await.expect("first start");
        let port = proxy.get_port();
        proxy.rerun().await.expect("restart");
        assert_eq!(proxy.get_port(), port);
        assert_eq!(proxy.get_state(), ProxyState::Started);
        wait_for_proxy_ready("127.0.0.1", port)
            .await
            .expect("proxy ready after rerun");
        proxy.halt().await.expect("halt after rerun");
    }

    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca", not(feature = "vpn")))]
    #[tokio::test]
    async fn test_proxy_run_rejects_vpn_tunnel_when_feature_disabled() {
        let (mut config, _dir) = create_managed_test_config();
        config.enable_tunnel = true;
        config.tunnel_settings = NetworkProxyTunnel {
            tunnel_type: TunnelType::Vpn,
            ..Default::default()
        };

        let mut proxy = Proxy::new(config);
        let err = proxy
            .run()
            .await
            .expect_err("vpn feature should be required");
        assert!(format!("{err}").contains("'vpn' feature"));
    }

    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca", feature = "vpn"))]
    #[tokio::test]
    async fn test_proxy_run_rejects_missing_vpn_config() {
        let (mut config, _dir) = create_managed_test_config();
        config.enable_tunnel = true;
        config.tunnel_settings = NetworkProxyTunnel {
            tunnel_type: TunnelType::Vpn,
            ..Default::default()
        };

        let mut proxy = Proxy::new(config);
        let err = proxy
            .run()
            .await
            .expect_err("vpn config should be required");
        assert!(format!("{err}").contains("no VPN config"));
    }

    #[cfg(all(feature = "rustls_client", feature = "rcgen_ca"))]
    #[test]
    fn test_load_or_create_managed_certificate_authority_returns_paths() {
        let dir = tempfile::tempdir().expect("temp dir");
        let loaded =
            Proxy::load_or_create_managed_certificate_authority(Some(dir.path().to_path_buf()))
                .expect("managed CA");
        assert!(loaded.cert_path.is_some());
        assert!(loaded.key_path.is_some());
    }
}
