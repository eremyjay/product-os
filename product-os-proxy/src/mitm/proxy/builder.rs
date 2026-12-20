//! Builder pattern for constructing a [`Proxy`] instance.
//!
//! The [`ProxyBuilder`] provides a fluent API for configuring all aspects of the
//! proxy server before starting it. This includes:
//!
//! - Network binding (address or listener)
//! - TLS client configuration (rustls)
//! - Certificate authority for MITM interception
//! - HTTP and WebSocket handlers (middleware)
//! - Compression settings
//! - Optional VPN and Tor tunneling
//!
//! # Examples
//!
//! ```ignore
//! let proxy = Proxy::https_builder()
//!     .use_address(addr)
//!     .use_certificate_authority(certificates)
//!     .use_rustls_client()
//!     .use_http_handler(middleware)
//!     .build()?;
//! ```

use crate::{mitm::Proxy, ProxyMiddleware};

#[cfg(feature = "rustls_client")]
use crate::mitm::rustls;

#[cfg(feature = "rustls_client")]
use crate::mitm::rustls::{
    RootCertStore,
};

#[cfg(feature = "rcgen_ca")]
use crate::mitm::certificate_authority::RcgenAuthority;

use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_tungstenite::Connector;

use crate::config::NetworkProxyCompression;
use product_os_http_body::BodyBytes;
use product_os_log_trace::LogTrace;
use product_os_request::ProductOSRequestClient;
use product_os_security::certificates::Certificates;
use product_os_utilities::ProductOSError;

#[cfg(feature = "rustls_client")]
use hyper_rustls::HttpsConnector;
use hyper_util::{
    client::legacy::{connect::HttpConnector, Client},
    rt::TokioExecutor,
};

use std::fmt::Debug;
use std::{net::SocketAddr, sync::Arc, time::Duration};

use super::ProxyState;
#[cfg(feature = "relay")]
use super::RelayRuntime;

/// Internal enum representing either a socket address or a pre-bound listener.
///
/// This allows the proxy to be configured with either:
/// - A socket address to bind to when starting
/// - A pre-bound `TcpListener` for more control over the binding process
#[derive(Debug)]
#[allow(dead_code)]
pub(crate) enum AddrOrListener {
    Addr(SocketAddr),
    Listener(TcpListener),
}

/// Builder for constructing a [`Proxy`] instance with a fluent API.
///
/// All configuration options return `Self`, allowing method chaining.
/// Call [`build()`](ProxyBuilder::build) to finalize the configuration
/// and create a [`Proxy`] instance.
///
/// # Type Parameters
///
/// * `C` - HTTP connector type (e.g., `HttpsConnector<HttpConnector>`)
/// * `CA` - Certificate authority type (e.g., [`RcgenAuthority`])
/// * `H` - HTTP handler type (e.g., [`ProxyMiddleware`])
/// * `W` - WebSocket handler type (e.g., [`ProxyMiddleware`])
pub struct ProxyBuilder<C, CA, H, W> {
    address_or_listener: Result<AddrOrListener, ProductOSError>,
    ca: Result<CA, ProductOSError>,
    client: Result<Client<C, BodyBytes>, ProductOSError>,
    websocket_connector: Option<Connector>,

    http_handler: H,
    websocket_handler: W,

    compression: NetworkProxyCompression,
    certificates: Certificates,
    custom_requester: Option<ProductOSRequestClient>,
    connect_timeout_ms: Option<u64>,
    request_timeout_ms: Option<u64>,
    log_trace: LogTrace,

    #[cfg(feature = "relay")]
    relay: Option<Arc<RelayRuntime>>,

    #[cfg(any())]
    tor_client: Option<arti_client::TorClient<tor_rtcompat::PreferredRuntime>>,
    #[cfg(feature = "vpn")]
    vpn_client: Option<product_os_vpn::ProductOSVPN>,
}

#[allow(dead_code)]
impl<CA, H, W> ProxyBuilder<HttpConnector, CA, H, W> {
    /// Configures the proxy to use a plain HTTP client (no TLS for outbound connections).
    pub fn use_http_client(self) -> Self {
        let mut http = HttpConnector::new();
        if let Some(ms) = self.connect_timeout_ms {
            http.set_connect_timeout(Some(Duration::from_millis(ms)));
        }

        Self {
            address_or_listener: self.address_or_listener,
            ca: self.ca,
            client: Ok(Client::builder(TokioExecutor::new())
                .http1_title_case_headers(true)
                .http1_preserve_header_case(true)
                .build(http)),
            websocket_connector: self.websocket_connector,
            http_handler: self.http_handler,
            websocket_handler: self.websocket_handler,
            compression: self.compression,
            certificates: self.certificates,
            custom_requester: self.custom_requester,
            connect_timeout_ms: self.connect_timeout_ms,
            request_timeout_ms: self.request_timeout_ms,
            log_trace: self.log_trace.clone(),
            #[cfg(feature = "relay")]
            relay: self.relay,
            #[cfg(any())]
            tor_client: self.tor_client,
            #[cfg(feature = "vpn")]
            vpn_client: self.vpn_client,
        }
    }
}

#[cfg(feature = "rustls_client")]
impl<CA, H, W> ProxyBuilder<HttpsConnector<HttpConnector>, CA, H, W> {
    /// Configures the proxy to use a rustls-based HTTPS client.
    ///
    /// This sets up TLS for outbound connections from the proxy to target servers
    /// and verifies their certificates against the configured public root set.
    ///
    /// # Arguments
    ///
    /// * `provider` - The cryptographic provider to use (e.g., the AWS-LC provider)
    ///
    /// # Feature Flag
    ///
    /// Requires the `rustls_client` feature.
    #[cfg(feature = "rustls_client")]
    pub fn use_rustls_client(self) -> Result<Self, ProductOSError> {
        let provider = Arc::new(product_os_security::quantum_tls_provider());
        match rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
        {
            Ok(config) => {
                let mut root_store = RootCertStore::empty();
                root_store.roots = webpki_roots::TLS_SERVER_ROOTS.to_vec();
                let rustls_config = config
                    .with_root_certificates(root_store)
                    .with_no_client_auth();

                let mut http = HttpConnector::new();
                // Required when using wrap_connector (build() does this automatically).
                // Without it, HttpConnector rejects https:// URIs before rustls can upgrade.
                http.enforce_http(false);
                if let Some(ms) = self.connect_timeout_ms {
                    http.set_connect_timeout(Some(Duration::from_millis(ms)));
                }
                let https = hyper_rustls::HttpsConnectorBuilder::new()
                    .with_tls_config(rustls_config.clone())
                    .https_or_http()
                    .enable_all_versions()
                    .wrap_connector(http);

                Ok(Self {
                    address_or_listener: self.address_or_listener,
                    ca: self.ca,
                    client: Ok(Client::builder(TokioExecutor::new())
                        .http1_title_case_headers(true)
                        .http1_preserve_header_case(true)
                        .build(https)),
                    websocket_connector: Some(Connector::Rustls(Arc::new(rustls_config))),
                    http_handler: self.http_handler,
                    websocket_handler: self.websocket_handler,
                    compression: self.compression,
                    certificates: self.certificates,
                    custom_requester: self.custom_requester,
                    connect_timeout_ms: self.connect_timeout_ms,
                    request_timeout_ms: self.request_timeout_ms,
                    log_trace: self.log_trace.clone(),
                    #[cfg(feature = "relay")]
                    relay: self.relay,
                    #[cfg(any())]
                    tor_client: self.tor_client,
                    #[cfg(feature = "vpn")]
                    vpn_client: self.vpn_client,
                })
            }
            Err(e) => Ok(Self {
                address_or_listener: self.address_or_listener,
                ca: self.ca,
                client: Err(ProductOSError::GenericError(e.to_string())),
                websocket_connector: None,
                http_handler: self.http_handler,
                websocket_handler: self.websocket_handler,
                compression: self.compression,
                certificates: self.certificates,
                custom_requester: self.custom_requester,
                connect_timeout_ms: self.connect_timeout_ms,
                request_timeout_ms: self.request_timeout_ms,
                log_trace: self.log_trace.clone(),
                #[cfg(feature = "relay")]
                relay: self.relay,
                #[cfg(any())]
                tor_client: self.tor_client,
                #[cfg(feature = "vpn")]
                vpn_client: self.vpn_client,
            }),
        }
    }
}

#[cfg(feature = "rcgen_ca")]
impl<C, H, W> ProxyBuilder<C, RcgenAuthority, H, W> {
    /// Configures the proxy to use the given certificates as a certificate authority.
    ///
    /// The certificates are used to sign dynamically-generated TLS certificates
    /// for intercepted HTTPS connections.
    ///
    /// # Arguments
    ///
    /// * `certificates` - A [`Certificates`] instance containing the CA cert and private key
    ///
    /// # Errors
    ///
    /// If the certificates cannot be parsed, the error is deferred and will be
    /// returned when [`build()`](ProxyBuilder::build) is called.
    #[allow(clippy::needless_pass_by_value)]
    pub fn use_certificate_authority(self, certificates: Certificates) -> Self {
        let ca_result = (|| -> Result<RcgenAuthority, ProductOSError> {
            use product_os_security::certificates::CertificatesFormat;
            use rustls_pki_types::{pem::PemObject, CertificateDer, PrivatePkcs8KeyDer};

            let first_cert = certificates.certificates.first().ok_or_else(|| {
                ProductOSError::GenericError("No certificates provided".into())
            })?;
            let (private, cert) = if matches!(certificates.format, CertificatesFormat::Pem) {
                let private = PrivatePkcs8KeyDer::from_pem_slice(&certificates.private)
                    .map_err(|_| ProductOSError::GenericError("Invalid CA private key PEM".into()))?;
                let cert = CertificateDer::from_pem_slice(first_cert)
                    .map_err(|_| ProductOSError::GenericError("Invalid CA certificate PEM".into()))?;
                (private, cert)
            } else {
                (
                    PrivatePkcs8KeyDer::from(certificates.private.clone()),
                    CertificateDer::from(first_cert.clone()),
                )
            };
            let key_pair =
                rcgen::KeyPair::from_pkcs8_der_and_sign_algo(&private, &rcgen::PKCS_ML_DSA_65)
                    .map_err(|_| ProductOSError::GenericError("CA key must be ML-DSA-65 PKCS#8".into()))?;

            Ok(RcgenAuthority::new_with_ca_der(
                key_pair,
                cert,
                1_000,
                self.log_trace.clone(),
            ))
        })();

        Self {
            address_or_listener: self.address_or_listener,
            ca: ca_result,
            client: self.client,
            websocket_connector: self.websocket_connector,
            http_handler: self.http_handler,
            websocket_handler: self.websocket_handler,
            compression: self.compression,
            certificates: self.certificates,
            custom_requester: self.custom_requester,
            connect_timeout_ms: self.connect_timeout_ms,
            request_timeout_ms: self.request_timeout_ms,
            log_trace: self.log_trace.clone(),
            #[cfg(feature = "relay")]
            relay: self.relay,
            #[cfg(any())]
            tor_client: self.tor_client,
            #[cfg(feature = "vpn")]
            vpn_client: self.vpn_client,
        }
    }
}

impl<C, CA> ProxyBuilder<C, CA, ProxyMiddleware, ProxyMiddleware> {
    /// Sets the HTTP handler (middleware) for request/response processing.
    ///
    /// # Arguments
    ///
    /// * `http_handler` - The middleware to use for HTTP traffic
    pub fn use_http_handler(self, http_handler: ProxyMiddleware) -> Self {
        Self {
            address_or_listener: self.address_or_listener,
            ca: self.ca,
            client: self.client,
            websocket_connector: self.websocket_connector,
            http_handler,
            websocket_handler: self.websocket_handler,
            compression: self.compression,
            certificates: self.certificates,
            custom_requester: self.custom_requester,
            connect_timeout_ms: self.connect_timeout_ms,
            request_timeout_ms: self.request_timeout_ms,
            log_trace: self.log_trace.clone(),
            #[cfg(feature = "relay")]
            relay: self.relay,
            #[cfg(any())]
            tor_client: self.tor_client,
            #[cfg(feature = "vpn")]
            vpn_client: self.vpn_client,
        }
    }

    /// Sets the WebSocket handler for message processing.
    ///
    /// # Arguments
    ///
    /// * `websocket_handler` - The middleware to use for WebSocket traffic
    #[allow(dead_code)]
    pub fn use_websocket_handler(self, websocket_handler: ProxyMiddleware) -> Self {
        Self {
            address_or_listener: self.address_or_listener,
            ca: self.ca,
            client: self.client,
            websocket_connector: self.websocket_connector,
            http_handler: self.http_handler,
            websocket_handler,
            compression: self.compression,
            certificates: self.certificates,
            custom_requester: self.custom_requester,
            connect_timeout_ms: self.connect_timeout_ms,
            request_timeout_ms: self.request_timeout_ms,
            log_trace: self.log_trace.clone(),
            #[cfg(feature = "relay")]
            relay: self.relay,
            #[cfg(any())]
            tor_client: self.tor_client,
            #[cfg(feature = "vpn")]
            vpn_client: self.vpn_client,
        }
    }

    /// Creates a new default builder.
    ///
    /// All fields start in an unconfigured state. You must configure at least
    /// an address, certificate authority, and client before calling [`build()`](ProxyBuilder::build).
    pub fn new() -> Self {
        ProxyBuilder::default()
    }
}

impl<C, CA, H, W> ProxyBuilder<C, CA, H, W> {
    /// Supplies the consuming application's event hook to the proxy runtime.
    #[must_use]
    pub fn with_log_trace(mut self, log_trace: LogTrace) -> Self {
        self.log_trace = log_trace;
        self
    }

    /// Sets the socket address for the proxy to bind to.
    ///
    /// # Arguments
    ///
    /// * `address` - The socket address (IP + port) to listen on
    pub fn use_address(self, address: SocketAddr) -> Self {
        Self {
            address_or_listener: Ok(AddrOrListener::Addr(address)),
            ca: self.ca,
            client: self.client,
            websocket_connector: self.websocket_connector,
            http_handler: self.http_handler,
            websocket_handler: self.websocket_handler,
            compression: self.compression,
            certificates: self.certificates,
            custom_requester: self.custom_requester,
            connect_timeout_ms: self.connect_timeout_ms,
            request_timeout_ms: self.request_timeout_ms,
            log_trace: self.log_trace.clone(),
            #[cfg(feature = "relay")]
            relay: self.relay,
            #[cfg(any())]
            tor_client: self.tor_client,
            #[cfg(feature = "vpn")]
            vpn_client: self.vpn_client,
        }
    }

    /// Sets a pre-bound TCP listener for the proxy.
    ///
    /// Use this when you need control over the binding process (e.g., for
    /// testing or when the listener is obtained from another source).
    ///
    /// # Arguments
    ///
    /// * `listener` - A pre-bound `TcpListener`
    #[allow(dead_code)]
    pub fn use_listener(self, listener: TcpListener) -> Self {
        Self {
            address_or_listener: Ok(AddrOrListener::Listener(listener)),
            ca: self.ca,
            client: self.client,
            websocket_connector: self.websocket_connector,
            http_handler: self.http_handler,
            websocket_handler: self.websocket_handler,
            compression: self.compression,
            certificates: self.certificates,
            custom_requester: self.custom_requester,
            connect_timeout_ms: self.connect_timeout_ms,
            request_timeout_ms: self.request_timeout_ms,
            log_trace: self.log_trace.clone(),
            #[cfg(feature = "relay")]
            relay: self.relay,
            #[cfg(any())]
            tor_client: self.tor_client,
            #[cfg(feature = "vpn")]
            vpn_client: self.vpn_client,
        }
    }

    /// Sets a custom HTTP requester for outbound requests.
    ///
    /// When set, the proxy will use this requester instead of the default
    /// hyper client for making HTTP requests.
    ///
    /// # Arguments
    ///
    /// * `requester` - The custom HTTP requester to use
    pub fn use_custom_requester(self, requester: ProductOSRequestClient) -> Self {
        Self {
            address_or_listener: self.address_or_listener,
            ca: self.ca,
            client: self.client,
            websocket_connector: self.websocket_connector,
            http_handler: self.http_handler,
            websocket_handler: self.websocket_handler,
            compression: self.compression,
            certificates: self.certificates,
            custom_requester: Some(requester),
            connect_timeout_ms: self.connect_timeout_ms,
            request_timeout_ms: self.request_timeout_ms,
            log_trace: self.log_trace.clone(),
            #[cfg(feature = "relay")]
            relay: self.relay,
            #[cfg(any())]
            tor_client: self.tor_client,
            #[cfg(feature = "vpn")]
            vpn_client: self.vpn_client,
        }
    }

    /// Sets the compression mode for outbound requests.
    ///
    /// This controls the `Accept-Encoding` header sent with proxied requests.
    ///
    /// # Arguments
    ///
    /// * `compression` - The compression mode (None, Gzip, or Brotli)
    pub fn use_compression(self, compression: NetworkProxyCompression) -> Self {
        Self {
            address_or_listener: self.address_or_listener,
            ca: self.ca,
            client: self.client,
            websocket_connector: self.websocket_connector,
            http_handler: self.http_handler,
            websocket_handler: self.websocket_handler,
            compression,
            certificates: self.certificates,
            custom_requester: self.custom_requester,
            connect_timeout_ms: self.connect_timeout_ms,
            request_timeout_ms: self.request_timeout_ms,
            log_trace: self.log_trace.clone(),
            #[cfg(feature = "relay")]
            relay: self.relay,
            #[cfg(any())]
            tor_client: self.tor_client,
            #[cfg(feature = "vpn")]
            vpn_client: self.vpn_client,
        }
    }

    /// Sets the connection timeout for outbound requests (milliseconds).
    ///
    /// When set, the HTTP connector will fail if the TCP connection is not
    /// established within this duration.
    pub fn use_connect_timeout(self, ms: u64) -> Self {
        Self {
            address_or_listener: self.address_or_listener,
            ca: self.ca,
            client: self.client,
            websocket_connector: self.websocket_connector,
            http_handler: self.http_handler,
            websocket_handler: self.websocket_handler,
            compression: self.compression,
            certificates: self.certificates,
            custom_requester: self.custom_requester,
            connect_timeout_ms: Some(ms),
            request_timeout_ms: self.request_timeout_ms,
            log_trace: self.log_trace.clone(),
            #[cfg(feature = "relay")]
            relay: self.relay,
            #[cfg(any())]
            tor_client: self.tor_client,
            #[cfg(feature = "vpn")]
            vpn_client: self.vpn_client,
        }
    }

    /// Sets the request timeout for outbound requests (milliseconds).
    ///
    /// When set, each request will be cancelled if the full response is not
    /// received within this duration.
    pub fn use_request_timeout(self, ms: u64) -> Self {
        Self {
            address_or_listener: self.address_or_listener,
            ca: self.ca,
            client: self.client,
            websocket_connector: self.websocket_connector,
            http_handler: self.http_handler,
            websocket_handler: self.websocket_handler,
            compression: self.compression,
            certificates: self.certificates,
            custom_requester: self.custom_requester,
            connect_timeout_ms: self.connect_timeout_ms,
            request_timeout_ms: Some(ms),
            log_trace: self.log_trace.clone(),
            #[cfg(feature = "relay")]
            relay: self.relay,
            #[cfg(any())]
            tor_client: self.tor_client,
            #[cfg(feature = "vpn")]
            vpn_client: self.vpn_client,
        }
    }

    /// Routes all outbound traffic through the supplied Product OS Relay runtime.
    ///
    /// A relay runtime contains no local fallback transport, so gateway or client failure remains
    /// a visible failure instead of silently changing the egress path.
    #[cfg(feature = "relay")]
    pub fn use_relay_runtime(mut self, relay: Arc<RelayRuntime>) -> Self {
        self.relay = Some(relay);
        self
    }

    /// Sets a custom hyper client for outbound connections.
    ///
    /// # Arguments
    ///
    /// * `client` - The hyper client to use
    #[allow(dead_code)]
    pub fn use_custom_client(self, client: Client<C, BodyBytes>) -> Self {
        Self {
            address_or_listener: self.address_or_listener,
            ca: self.ca,
            client: Ok(client),
            websocket_connector: self.websocket_connector,
            http_handler: self.http_handler,
            websocket_handler: self.websocket_handler,
            compression: self.compression,
            certificates: self.certificates,
            custom_requester: self.custom_requester,
            connect_timeout_ms: self.connect_timeout_ms,
            request_timeout_ms: self.request_timeout_ms,
            log_trace: self.log_trace.clone(),
            #[cfg(feature = "relay")]
            relay: self.relay,
            #[cfg(any())]
            tor_client: self.tor_client,
            #[cfg(feature = "vpn")]
            vpn_client: self.vpn_client,
        }
    }

    /// Configures a Tor client for routing traffic through the Tor network.
    ///
    /// This creates and bootstraps a Tor client that will be used for all
    /// outbound connections when the `tor` feature is enabled.
    ///
    /// # Returns
    ///
    /// * `Ok(Self)` - Tor client was successfully created
    /// * `Err(ProductOSError)` - Tor client failed to bootstrap
    ///
    /// # Feature Flag
    ///
    /// Requires the `tor` feature.
    #[cfg(any())]
    pub async fn use_tor_client(self) -> Result<Self, ProductOSError> {
        let config = arti_client::TorClientConfig::default();

        match arti_client::TorClient::builder()
            .config(config)
            .bootstrap_behavior(arti_client::BootstrapBehavior::OnDemand)
            .create_bootstrapped()
            .await
        {
            Ok(client) => Ok(Self {
                address_or_listener: self.address_or_listener,
                ca: self.ca,
                client: self.client,
                websocket_connector: self.websocket_connector,
                http_handler: self.http_handler,
                websocket_handler: self.websocket_handler,
                compression: self.compression,
                certificates: self.certificates,
                custom_requester: self.custom_requester,
                connect_timeout_ms: self.connect_timeout_ms,
                request_timeout_ms: self.request_timeout_ms,
                log_trace: self.log_trace.clone(),
                #[cfg(feature = "relay")]
                relay: self.relay,
                #[cfg(any())]
                tor_client: Some(client),
                #[cfg(feature = "vpn")]
                vpn_client: self.vpn_client,
            }),
            Err(e) => Err(ProductOSError::GenericError(e.to_string())),
        }
    }

    /// Configures a VPN client for routing traffic through a VPN connection.
    ///
    /// # Arguments
    ///
    /// * `vpn_conf` - VPN configuration to connect with
    ///
    /// # Feature Flag
    ///
    /// Requires the `vpn` feature.
    #[cfg(feature = "vpn")]
    pub fn use_vpn_client(self, vpn_conf: product_os_vpn::VPNConfig) -> Self {
        let mut vpn_client = product_os_vpn::ProductOSVPN::new(vpn_conf);

        #[allow(deprecated)]
        let vpn_result = match vpn_client.connect_sync() {
            product_os_vpn::Status::CONNECTED => Some(vpn_client),
            product_os_vpn::Status::CONNECTING => {
                crate::events::lifecycle_degraded(
                    &self.log_trace,
                    crate::events::LifecycleStage::VpnInit,
                    crate::events::FailureReason::Unavailable,
                );
                Some(vpn_client)
            }
            product_os_vpn::Status::FAILED => {
                crate::events::lifecycle_failed(
                    &self.log_trace,
                    crate::events::LifecycleStage::VpnInit,
                    crate::events::FailureReason::Failed,
                );
                None
            }
            product_os_vpn::Status::ERROR(_e) => {
                crate::events::lifecycle_failed(
                    &self.log_trace,
                    crate::events::LifecycleStage::VpnInit,
                    crate::events::FailureReason::Failed,
                );
                None
            }
            product_os_vpn::Status::DISCONNECTED => {
                crate::events::lifecycle_degraded(
                    &self.log_trace,
                    crate::events::LifecycleStage::VpnInit,
                    crate::events::FailureReason::Unavailable,
                );
                None
            }
        };

        Self {
            address_or_listener: self.address_or_listener,
            ca: self.ca,
            client: self.client,
            websocket_connector: self.websocket_connector,
            http_handler: self.http_handler,
            websocket_handler: self.websocket_handler,
            compression: self.compression,
            certificates: self.certificates,
            custom_requester: self.custom_requester,
            connect_timeout_ms: self.connect_timeout_ms,
            request_timeout_ms: self.request_timeout_ms,
            log_trace: self.log_trace.clone(),
            #[cfg(feature = "relay")]
            relay: self.relay,
            #[cfg(any())]
            tor_client: self.tor_client,
            #[cfg(feature = "vpn")]
            vpn_client: vpn_result,
        }
    }

    /// Builds the [`Proxy`] from the accumulated configuration.
    ///
    /// This validates that all required fields have been configured and
    /// constructs the final `Proxy` instance.
    ///
    /// # Returns
    ///
    /// * `Ok(Proxy)` - All configuration was valid
    /// * `Err(ProductOSError)` - A required field was missing or invalid
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - No address or listener was configured
    /// - No certificate authority was configured
    /// - No HTTP client was configured
    pub fn build(self) -> Result<Proxy<C, CA, H, W>, ProductOSError> {
        let address_or_listener = self.address_or_listener?;
        let client = self.client?;
        let certificate_authority = self.ca?;

        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        Ok(Proxy {
            address_or_listener: std::sync::Mutex::new(Some(address_or_listener)),
            ca: Arc::new(certificate_authority),
            client,
            websocket_connector: self.websocket_connector,
            http_handler: self.http_handler,
            websocket_handler: self.websocket_handler,
            certificates: self.certificates,
            custom_requester: self.custom_requester,
            compression: self.compression,
            request_timeout_ms: self.request_timeout_ms,
            log_trace: self.log_trace,
            #[cfg(feature = "relay")]
            relay: self.relay,
            server: None,
            shutdown_tx,
            shutdown_rx,
            state: Arc::new(std::sync::atomic::AtomicU8::new(
                ProxyState::Initialized.to_u8(),
            )),
            stopped_notify: Arc::new(tokio::sync::Notify::new()),
            #[cfg(any())]
            tor_client: self.tor_client,
            #[cfg(feature = "vpn")]
            vpn_client: self.vpn_client,
        })
    }
}

impl<C, CA> Default for ProxyBuilder<C, CA, ProxyMiddleware, ProxyMiddleware> {
    fn default() -> Self {
        Self {
            address_or_listener: Err(ProductOSError::GenericError(String::from(
                "No address or listener defined yet",
            ))),
            ca: Err(ProductOSError::GenericError(String::from(
                "No certificate authority defined yet",
            ))),
            client: Err(ProductOSError::GenericError(String::from(
                "No client defined yet",
            ))),
            websocket_connector: None,

            http_handler: ProxyMiddleware::default(),
            websocket_handler: ProxyMiddleware::default(),

            certificates: Certificates {
                certificates: Vec::new(),
                private: Vec::new(),
                format: product_os_security::certificates::CertificatesFormat::Pem,
            },
            custom_requester: None,
            compression: NetworkProxyCompression::None,
            connect_timeout_ms: None,
            request_timeout_ms: None,
            log_trace: LogTrace::noop(),
            #[cfg(feature = "relay")]
            relay: None,

            #[cfg(any())]
            tor_client: None,
            #[cfg(feature = "vpn")]
            vpn_client: None,
        }
    }
}

#[cfg(all(test, feature = "rustls_client", feature = "rcgen_ca"))]
mod tests {
    use super::*;
    use crate::mitm::certificate_authority::RcgenAuthority;

    #[test]
    fn managed_and_der_ca_material_is_loaded_as_ml_dsa() {
        use product_os_security::certificates::{CaProfile, CertificatesFormat};

        for format in [CertificatesFormat::Pem, CertificatesFormat::Pkcs8] {
            let mut certificates = Certificates::new_ca_with_profile(
                &CaProfile::development(),
                Some(format),
            );
            let builder = ProxyBuilder::<
                HttpsConnector<HttpConnector>, RcgenAuthority, ProxyMiddleware, ProxyMiddleware,
            >::new();
            assert!(builder
                .use_certificate_authority(certificates.clone())
                .ca
                .is_ok());
            certificates.private = b"invalid private key".to_vec();
            let builder = ProxyBuilder::<
                HttpsConnector<HttpConnector>, RcgenAuthority, ProxyMiddleware, ProxyMiddleware,
            >::new();
            assert!(builder.use_certificate_authority(certificates).ca.is_err());
        }
    }

    #[test]
    fn test_proxy_builder_build_fails_without_address() {
        let builder = ProxyBuilder::<
            HttpsConnector<HttpConnector>,
            RcgenAuthority,
            ProxyMiddleware,
            ProxyMiddleware,
        >::new();
        // Only set up client and CA, not address
        // build() should fail because no address was configured
        let result = builder.build();
        match result {
            Err(err) => assert!(
                format!("{err}").contains("address"),
                "Error should mention address, got: {err}"
            ),
            Ok(_) => panic!("Expected build to fail without address"),
        }
    }

    #[test]
    fn test_proxy_builder_build_fails_without_ca() {
        let addr: SocketAddr = "127.0.0.1:8080".parse().unwrap();
        let builder = ProxyBuilder::<
            HttpsConnector<HttpConnector>,
            RcgenAuthority,
            ProxyMiddleware,
            ProxyMiddleware,
        >::new()
        .use_address(addr);
        // No CA or client configured
        let result = builder.build();
        assert!(result.is_err());
    }

    #[test]
    fn test_proxy_builder_build_fails_without_client() {
        let addr: SocketAddr = "127.0.0.1:8080".parse().unwrap();
        let certs = Certificates::new_ca(
            vec![],
            Some(vec!["test-ca".to_string()]),
            None,
            None,
            None,
            None,
        );
        let builder = ProxyBuilder::<
            HttpsConnector<HttpConnector>,
            RcgenAuthority,
            ProxyMiddleware,
            ProxyMiddleware,
        >::new()
        .use_address(addr)
        .use_certificate_authority(certs);
        // No client configured
        let result = builder.build();
        match result {
            Err(err) => assert!(
                format!("{err}").contains("client"),
                "Error should mention client, got: {err}"
            ),
            Ok(_) => panic!("Expected build to fail without client"),
        }
    }

    #[test]
    fn test_proxy_builder_use_address() {
        let addr: SocketAddr = "127.0.0.1:9090".parse().unwrap();
        let builder = ProxyBuilder::<
            HttpsConnector<HttpConnector>,
            RcgenAuthority,
            ProxyMiddleware,
            ProxyMiddleware,
        >::new()
        .use_address(addr);
        assert!(builder.address_or_listener.is_ok());
    }

    #[test]
    fn test_proxy_builder_use_compression() {
        let builder = ProxyBuilder::<
            HttpsConnector<HttpConnector>,
            RcgenAuthority,
            ProxyMiddleware,
            ProxyMiddleware,
        >::new()
        .use_compression(NetworkProxyCompression::Gzip);
        assert!(matches!(builder.compression, NetworkProxyCompression::Gzip));
    }

    #[tokio::test]
    async fn test_proxy_builder_use_listener() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let builder = ProxyBuilder::<
            HttpsConnector<HttpConnector>,
            RcgenAuthority,
            ProxyMiddleware,
            ProxyMiddleware,
        >::new()
        .use_listener(listener);
        assert!(builder.address_or_listener.is_ok());
    }

    #[test]
    fn test_proxy_builder_default() {
        let builder = ProxyBuilder::<
            HttpsConnector<HttpConnector>,
            RcgenAuthority,
            ProxyMiddleware,
            ProxyMiddleware,
        >::default();
        assert!(builder.address_or_listener.is_err());
        assert!(builder.ca.is_err());
        assert!(builder.client.is_err());
        assert!(builder.websocket_connector.is_none());
        assert!(builder.custom_requester.is_none());
        assert!(matches!(builder.compression, NetworkProxyCompression::None));
    }
}
