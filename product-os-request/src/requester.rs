//! HTTP request configuration and management
//!
//! This module provides the `ProductOSRequester` type for managing HTTP client configuration.

use alloc::collections::BTreeMap;
use alloc::string::String;
#[allow(unused_imports)]
use alloc::string::ToString;
use alloc::vec;
use alloc::vec::Vec;
use core::time::Duration;

pub(crate) const DEFAULT_MAX_IDLE_PER_HOST: usize = 32;
pub(crate) const DEFAULT_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(90);

/// Select the transport used for HTTPS requests.
#[cfg(feature = "http3")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HttpTransportPolicy {
    /// Use the existing TCP transport.
    #[default]
    Tcp,
    /// Use HTTP/3 when an endpoint is configured or advertised, with safe TCP fallback.
    Http3Preferred,
    /// Require HTTP/3 for every request. No TCP fallback is permitted.
    Http3Required,
}

/// Explicit UDP tunneling support for the configured proxy.
#[cfg(feature = "http3")]
#[derive(Clone, Debug, Default)]
pub enum Http3ProxyMode {
    /// Use TCP proxy fallback or reject required HTTP/3.
    #[default]
    Disabled,
    /// Use SOCKS5 UDP ASSOCIATE with the configured SOCKS5 proxy.
    Socks5Udp,
    /// Use CONNECT-UDP over an HTTPS HTTP/2 proxy. The URI template must contain
    /// `{target_host}` and `{target_port}` and share the proxy's origin.
    ConnectUdp {
        /// HTTPS URI template on the configured proxy origin.
        uri_template: String,
    },
}

/// TLS authentication policies supported by the managed client.
#[cfg(feature = "std_hyper")]
#[derive(Clone, Copy, Debug, Default)]
pub enum TlsProfile {
    /// Hybrid key exchange and ML-DSA-65 authentication.
    #[default]
    Quantum,
    /// Hybrid key exchange with public CA signature algorithms.
    PublicCa,
    /// Classical key exchange and authentication, explicitly opted into.
    #[cfg(feature = "classical_tls")]
    Classical,
    /// Hybrid key exchange with P-256 authentication for the mailbox ACME endpoint.
    #[cfg(feature = "mailbox_public_acme_tls")]
    MailboxPublicAcme,
}

#[cfg(any(feature = "request", feature = "request_std"))]
use crate::protocol::{Protocol, Proxy};

#[cfg(any(feature = "request", feature = "request_std"))]
use crate::policy::RedirectPolicy;

#[cfg(any(feature = "request", feature = "request_std"))]
use crate::method::Method;

#[cfg(any(feature = "request", feature = "request_std"))]
use crate::error::ProductOSRequestError;

#[cfg(any(feature = "request", feature = "request_std"))]
use crate::request::ProductOSRequest;

#[cfg(any(feature = "request", feature = "request_std"))]
use crate::response::ProductOSResponse;

#[cfg(any(feature = "request", feature = "request_std"))]
use crate::client::ProductOSClient;

#[cfg(any(feature = "request", feature = "request_std"))]
pub use product_os_http::Request;

/// HTTP client configuration manager
///
/// Provides configuration for HTTP clients including headers, timeouts,
/// certificates, and proxy settings.
#[cfg(any(feature = "request", feature = "request_std"))]
#[derive(Clone)]
pub struct ProductOSRequester {
    #[cfg(feature = "http3")]
    pub(crate) transport_policy: HttpTransportPolicy,
    #[cfg(feature = "http3")]
    pub(crate) http3_endpoints: BTreeMap<String, core::net::SocketAddr>,
    #[cfg(feature = "http3")]
    pub(crate) http3_proxy_mode: Http3ProxyMode,
    pub(crate) headers: product_os_http::header::HeaderMap,
    pub(crate) header_error: Option<&'static str>,
    pub(crate) secure: bool,
    pub(crate) timeout: Duration,
    pub(crate) timeout_enabled: bool,
    pub(crate) max_buffered_response_bytes: Option<usize>,
    pub(crate) connect_timeout: Duration,
    pub(crate) max_idle_per_host: usize,
    pub(crate) pool_idle_timeout: Option<Duration>,
    pub(crate) certificates: Vec<Vec<u8>>,
    #[cfg(feature = "std_hyper")]
    pub(crate) tls_profile: TlsProfile,
    #[cfg(feature = "std_hyper")]
    pub(crate) proxy_tls_profile: Option<TlsProfile>,
    #[cfg(feature = "std_hyper")]
    pub(crate) dns_pin: Option<(String, core::net::SocketAddr)>,
    #[cfg(feature = "webpki_roots")]
    pub(crate) webpki_roots_only: bool,
    #[cfg(feature = "webpki_roots")]
    pub(crate) custom_roots_only: bool,
    pub(crate) proxy: Option<Proxy>,
    pub(crate) redirect_policy: RedirectPolicy,
    pub(crate) log_trace: product_os_log_trace::LogTrace,
}

#[cfg(any(feature = "request", feature = "request_std"))]
impl ProductOSRequester {
    /// Opt in to a UDP tunnel through the explicitly configured proxy.
    #[cfg(feature = "http3")]
    pub fn set_http3_proxy_mode(&mut self, mode: Http3ProxyMode) {
        self.http3_proxy_mode = mode;
    }
    /// Select HTTP transport policy. TCP remains the default.
    #[cfg(feature = "http3")]
    pub fn set_transport_policy(&mut self, policy: HttpTransportPolicy) {
        self.transport_policy = policy;
    }

    /// Configure a QUIC address for an HTTPS origin. TLS still verifies the origin.
    #[cfg(feature = "http3")]
    pub fn set_http3_endpoint(
        &mut self,
        origin: &str,
        address: core::net::SocketAddr,
    ) -> Result<(), ProductOSRequestError> {
        let url = url::Url::parse(origin)
            .map_err(|_| ProductOSRequestError::InvalidUri("invalid HTTP/3 origin".into()))?;
        if url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || address.port() == 0
        {
            return Err(ProductOSRequestError::InvalidUri(
                "HTTPS origin and nonzero port required".into(),
            ));
        }
        self.http3_endpoints
            .insert(url.origin().ascii_serialization(), address);
        Ok(())
    }
    /// Create a new requester with default settings
    ///
    /// Default settings:
    /// - HTTPS only (secure: true)
    /// - 1 second timeout
    /// - 1 second connect timeout
    /// - No custom certificates
    /// - Do not trust invalid certificates
    /// - Default redirect policy (follow up to 10 redirects)
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a header that will be sent with every request
    ///
    /// # Arguments
    ///
    /// * `name` - Header name
    /// * `value` - Header value
    /// * `is_sensitive` - Whether the header contains sensitive data
    pub fn add_header(&mut self, name: &str, value: &str, is_sensitive: bool) {
        if self.try_add_header(name, value, is_sensitive).is_err() {
            self.header_error = Some("invalid default request header");
            crate::events::emit_configuration_failed(
                &self.log_trace,
                "shared",
                "add_header",
                "invalid_request",
            );
        }
    }

    /// Append a validated default header. A failure leaves the headers unchanged.
    pub fn try_add_header(
        &mut self,
        name: &str,
        value: &str,
        is_sensitive: bool,
    ) -> Result<(), ProductOSRequestError> {
        let name = product_os_http::HeaderName::from_bytes(name.as_bytes()).map_err(|_| {
            ProductOSRequestError::Configuration(crate::ConfigurationError::InvalidHeader)
        })?;
        let value = product_os_http::HeaderValue::from_bytes(value.as_bytes()).map_err(|_| {
            ProductOSRequestError::Configuration(crate::ConfigurationError::InvalidHeader)
        })?;
        #[cfg(feature = "request_std")]
        let value = {
            let mut value = value;
            value.set_sensitive(
                is_sensitive
                    || matches!(
                        name.as_str(),
                        "authorization" | "proxy-authorization" | "cookie" | "set-cookie"
                    ),
            );
            value
        };
        #[cfg(not(feature = "request_std"))]
        let _ = is_sensitive;
        self.headers.append(name, value);
        Ok(())
    }

    /// Replace all default headers. Invalid input blocks client configuration.
    pub fn set_headers(&mut self, headers: BTreeMap<String, String>) {
        if self.try_set_headers(headers).is_err() {
            self.header_error = Some("invalid default request header");
            crate::events::emit_configuration_failed(
                &self.log_trace,
                "shared",
                "set_headers",
                "invalid_request",
            );
        }
    }

    /// Replace default headers atomically after validation.
    pub fn try_set_headers(
        &mut self,
        headers: BTreeMap<String, String>,
    ) -> Result<(), ProductOSRequestError> {
        let mut replacement = Self::default();
        for (name, value) in headers {
            replacement.try_add_header(&name, &value, false)?;
        }
        self.headers = replacement.headers;
        self.header_error = None;
        Ok(())
    }

    /// Force HTTPS-only connections
    ///
    /// # Arguments
    ///
    /// * `sec` - Whether to enforce HTTPS
    pub fn force_secure(&mut self, sec: bool) {
        self.secure = sec;
    }

    /// Set the total request deadline in milliseconds, including redirects and body reads.
    ///
    /// # Arguments
    ///
    /// * `time` - Timeout in milliseconds
    pub fn set_timeout(&mut self, time: u64) {
        self.timeout = Duration::from_millis(time);
        self.timeout_enabled = true;
    }

    /// Disable the total deadline for long-lived streams. Connection deadlines remain active.
    pub fn disable_timeout(&mut self) {
        self.timeout_enabled = false;
    }

    /// Limit decoded bytes collected by buffered requests. The default is
    /// unlimited. Streaming requests remain controlled by the caller.
    pub fn set_max_buffered_response_bytes(&mut self, limit: Option<usize>) {
        self.max_buffered_response_bytes = limit;
    }

    /// Set the connection deadline in milliseconds, including DNS, TCP and TLS setup.
    ///
    /// # Arguments
    ///
    /// * `time` - Connect timeout in milliseconds
    pub fn set_connect_timeout(&mut self, time: u64) {
        self.connect_timeout = Duration::from_millis(time);
    }

    /// Set the maximum number of idle connections retained per host.
    /// A value of zero disables retaining idle connections.
    pub fn set_max_idle_per_host(&mut self, limit: usize) {
        self.max_idle_per_host = limit;
    }

    /// Set the idle connection timeout. Use None to retain connections until closed.
    pub fn set_pool_idle_timeout(&mut self, timeout: Option<Duration>) {
        self.pool_idle_timeout = timeout;
    }

    #[cfg(feature = "std_hyper")]
    pub(crate) fn valid_timeouts(&self) -> bool {
        let now = std::time::Instant::now();
        [
            Some(self.timeout),
            Some(self.connect_timeout),
            self.pool_idle_timeout,
        ]
        .into_iter()
        .flatten()
        .all(|duration| {
            duration.as_millis() <= i64::MAX as u128 && now.checked_add(duration).is_some()
        })
    }

    /// Add a trusted root certificate in DER format
    ///
    /// # Arguments
    ///
    /// * `certificate` - Certificate bytes in DER format
    pub fn add_trusted_certificate_der(&mut self, certificate: Vec<u8>) {
        self.certificates.push(certificate);
    }

    /// Select a TLS authentication policy. The default requires ML-DSA-65.
    #[cfg(feature = "std_hyper")]
    pub fn set_tls_profile(&mut self, profile: TlsProfile) {
        self.tls_profile = profile;
    }

    /// Select the HTTPS proxy's TLS policy independently of the destination.
    /// `None` uses the destination policy. Both connections share trust roots.
    #[cfg(feature = "std_hyper")]
    pub fn set_proxy_tls_profile(&mut self, profile: Option<TlsProfile>) {
        self.proxy_tls_profile = profile;
    }

    /// Pin a destination to a resolved address while retaining the URL hostname
    /// for TLS verification and the HTTP Host header. Other hosts and ports
    /// are rejected, including on redirects. Pinned connections cannot use a proxy.
    #[cfg(feature = "std_hyper")]
    pub fn set_dns_pin(&mut self, hostname: String, destination: core::net::SocketAddr) {
        self.dns_pin = Some((hostname, destination));
    }

    /// Use bundled WebPKI roots instead of the operating system root store.
    /// Explicitly added certificates remain trusted.
    #[cfg(feature = "webpki_roots")]
    pub fn use_webpki_roots(&mut self, enabled: bool) {
        self.webpki_roots_only = enabled;
        self.custom_roots_only = false;
    }

    /// Trust only explicitly supplied certificates, without native or bundled roots.
    #[cfg(feature = "webpki_roots")]
    pub fn use_custom_roots_only(&mut self) {
        self.webpki_roots_only = false;
        self.custom_roots_only = true;
    }

    /// Get all trusted certificates as a slice
    ///
    /// Returns a slice of the certificate bytes.
    pub fn trusted_certificates(&self) -> &[Vec<u8>] {
        &self.certificates
    }

    /// Set the redirect policy
    ///
    /// # Arguments
    ///
    /// * `policy` - The redirect policy to use
    pub fn set_redirect_policy(&mut self, policy: RedirectPolicy) {
        self.redirect_policy = policy;
    }

    /// Injects the consuming application's structured request event handler.
    pub fn set_log_trace(&mut self, log_trace: product_os_log_trace::LogTrace) {
        self.log_trace = log_trace;
    }

    /// Returns this requester configured with the consuming application's event handler.
    pub fn with_log_trace(mut self, log_trace: product_os_log_trace::LogTrace) -> Self {
        self.set_log_trace(log_trace);
        self
    }

    /// Set an explicit proxy for all destinations. `None` connects directly.
    /// Environment proxy variables are ignored by the standard client builders.
    /// Addresses accept `host:port` or a matching proxy URL with optional credentials.
    /// HTTP proxy credentials use Basic authentication and are visible on a plain HTTP proxy connection.
    ///
    /// # Arguments
    ///
    /// * `proxy` - Optional tuple of (protocol, address) or `None` to disable proxying
    pub fn set_proxy(&mut self, proxy: Option<(Protocol, String)>) {
        match proxy {
            None => self.proxy = None,
            Some((protocol, address)) => {
                let proxy = Proxy { protocol, address };

                self.proxy = Some(proxy);
            }
        }
    }

    /// Build a client with this configuration
    ///
    /// # Arguments
    ///
    /// * `client` - The client to configure
    pub fn build<DReq: product_os_http_body::Body, DRes: product_os_http_body::Body>(
        &self,
        client: &mut impl ProductOSClient<DReq, DRes>,
    ) {
        client.build(self)
    }

    // Internal methods for making requests through clients
    #[allow(dead_code)]
    pub(crate) fn new_request<
        DReq: product_os_http_body::Body,
        DRes: product_os_http_body::Body,
    >(
        &self,
        method: Method,
        url: &str,
        client: &mut impl ProductOSClient<DReq, DRes>,
    ) -> ProductOSRequest<DReq> {
        client.new_request(method, url)
    }

    #[allow(dead_code)]
    pub(crate) async fn request<
        DReq: product_os_http_body::Body,
        DRes: product_os_http_body::Body,
    >(
        &self,
        r: ProductOSRequest<DReq>,
        client: &mut impl ProductOSClient<DReq, DRes>,
    ) -> Result<ProductOSResponse<DRes>, ProductOSRequestError> {
        client.request(r).await
    }

    #[allow(dead_code)]
    pub(crate) async fn request_simple<
        DReq: product_os_http_body::Body,
        DRes: product_os_http_body::Body,
    >(
        &self,
        method: Method,
        url: &str,
        client: &mut impl ProductOSClient<DReq, DRes>,
    ) -> Result<ProductOSResponse<DRes>, ProductOSRequestError> {
        client.request_simple(method, url).await
    }

    #[allow(dead_code)]
    pub(crate) async fn request_raw<
        DReq: product_os_http_body::Body,
        DRes: product_os_http_body::Body,
    >(
        &self,
        r: Request<DReq>,
        client: &mut impl ProductOSClient<DReq, DRes>,
    ) -> Result<ProductOSResponse<DRes>, ProductOSRequestError> {
        client.request_raw(r).await
    }
}

#[cfg(any(feature = "request", feature = "request_std"))]
impl Default for ProductOSRequester {
    fn default() -> Self {
        Self {
            #[cfg(feature = "http3")]
            transport_policy: HttpTransportPolicy::Tcp,
            #[cfg(feature = "http3")]
            http3_endpoints: BTreeMap::new(),
            #[cfg(feature = "http3")]
            http3_proxy_mode: Http3ProxyMode::Disabled,
            headers: product_os_http::header::HeaderMap::new(),
            header_error: None,
            secure: true,
            timeout: Duration::from_millis(1000),
            timeout_enabled: true,
            max_buffered_response_bytes: None,
            connect_timeout: Duration::from_millis(1000),
            max_idle_per_host: DEFAULT_MAX_IDLE_PER_HOST,
            pool_idle_timeout: Some(DEFAULT_POOL_IDLE_TIMEOUT),
            certificates: vec![],
            #[cfg(feature = "std_hyper")]
            tls_profile: TlsProfile::Quantum,
            #[cfg(feature = "std_hyper")]
            proxy_tls_profile: None,
            #[cfg(feature = "std_hyper")]
            dns_pin: None,
            #[cfg(feature = "webpki_roots")]
            webpki_roots_only: false,
            #[cfg(feature = "webpki_roots")]
            custom_roots_only: false,
            proxy: None,
            redirect_policy: RedirectPolicy::Default,
            log_trace: product_os_log_trace::LogTrace::noop(),
        }
    }
}
