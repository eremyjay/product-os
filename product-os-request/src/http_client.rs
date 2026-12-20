//! Request building and response helpers for the managed Hyper transport.
//!
//! Clients use the Product OS TLS provider and bundled WebPKI roots. They allow
//! HTTP for local services and read system proxy settings only when explicitly enabled.
//! Use `https_only(true)` for endpoints that require HTTPS.

use std::{
    borrow::ToOwned,
    boxed::Box,
    fmt, format,
    pin::Pin,
    string::{String, ToString},
    sync::Arc,
    time::Duration,
    vec::Vec,
};

use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use product_os_http::Request;
use product_os_http_body::BodyBytes;
use serde::{de::DeserializeOwned, Serialize};

use crate::{
    ProductOSClient, ProductOSHyperClient, ProductOSRequestError, ProductOSRequester,
    ProductOSResponse, RedirectPolicy,
};

pub use product_os_http::{header, HeaderMap, HeaderName, HeaderValue};
pub use product_os_http::{Method, StatusCode};
pub use url::Url;

const DEFAULT_MAX_BUFFERED_RESPONSE_BYTES: usize = 10 * 1024 * 1024;

/// An HTTP transport, serialization, or status failure.
#[derive(Debug)]
pub enum HttpError {
    /// The managed transport rejected or could not complete the request.
    Request(ProductOSRequestError),
    /// A request or response could not be serialized or decoded.
    Data,
    /// An invalid URL or header was supplied.
    InvalidRequest,
    /// The server returned a 4xx or 5xx status.
    Status(StatusCode),
    /// Reading a streamed body failed.
    Body(product_os_http_body::BodyError),
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Request(error) => write!(f, "{error}"),
            Self::Data => f.write_str("HTTP data encoding or decoding failed"),
            Self::InvalidRequest => f.write_str("invalid HTTP request"),
            Self::Status(status) => write!(f, "HTTP status {status}"),
            Self::Body(_) => f.write_str("HTTP response body failed"),
        }
    }
}

impl std::error::Error for HttpError {}

impl From<ProductOSRequestError> for HttpError {
    fn from(error: ProductOSRequestError) -> Self {
        Self::Request(error)
    }
}

impl HttpError {
    /// Whether the request configuration was invalid.
    pub fn is_builder(&self) -> bool {
        matches!(
            self,
            Self::InvalidRequest | Self::Request(ProductOSRequestError::Configuration(_))
        )
    }

    /// Whether the request could not be completed.
    pub fn is_request(&self) -> bool {
        matches!(self, Self::Request(_))
    }

    /// Remove transport details before exposing an error to a caller.
    pub fn redacted(self) -> Self {
        match self {
            Self::Request(ProductOSRequestError::InvalidUri(_)) => Self::InvalidRequest,
            Self::Request(ProductOSRequestError::Timeout(_)) => {
                Self::Request(ProductOSRequestError::Timeout("deadline elapsed".into()))
            }
            Self::Request(ProductOSRequestError::Tls(_)) => {
                Self::Request(ProductOSRequestError::Tls("handshake failed".into()))
            }
            Self::Request(ProductOSRequestError::BodyError(_))
            | Self::Request(ProductOSRequestError::Error(_)) => Self::InvalidRequest,
            Self::Body(_) => Self::Data,
            other => other,
        }
    }
    /// Return the HTTP status when this is a status failure.
    pub fn status(&self) -> Option<StatusCode> {
        match self {
            Self::Status(status) => Some(*status),
            _ => None,
        }
    }

    /// Whether a connection or TLS handshake failed.
    pub fn is_connect(&self) -> bool {
        matches!(
            self,
            Self::Request(ProductOSRequestError::Connection | ProductOSRequestError::Tls(_))
        )
    }

    /// Whether a request deadline elapsed.
    pub fn is_timeout(&self) -> bool {
        matches!(self, Self::Request(ProductOSRequestError::Timeout(_)))
    }

    /// Whether response decoding failed.
    pub fn is_decode(&self) -> bool {
        matches!(
            self,
            Self::Data | Self::Request(ProductOSRequestError::Decode(_))
        )
    }

    /// Whether reading a response body failed.
    pub fn is_body(&self) -> bool {
        matches!(
            self,
            Self::Body(_)
                | Self::Request(
                    ProductOSRequestError::BodyError(_)
                        | ProductOSRequestError::BodyRead(_)
                        | ProductOSRequestError::ResponseTooLarge(_)
                )
        )
    }
}

/// A reusable client with a managed connection pool.
#[derive(Clone)]
pub struct HttpClient {
    inner: ProductOSHyperClient,
    config: Arc<ProductOSRequester>,
    #[cfg(feature = "system_proxy")]
    system_proxy: Option<Arc<SystemProxy>>,
}

#[cfg(feature = "system_proxy")]
struct SystemProxy {
    matcher: hyper_util::client::proxy::matcher::Matcher,
    clients: std::sync::Mutex<std::collections::HashMap<String, HttpClient>>,
}

#[cfg(feature = "system_proxy")]
impl HttpClient {
    /// Connect a WebSocket using this client's TLS, routing and HTTP/3 discovery state.
    #[cfg(feature = "websocket")]
    pub async fn connect_websocket(
        &self,
        destination: &str,
        options: crate::websocket::WebSocketOptions,
    ) -> Result<
        (
            crate::websocket::WebSocket,
            crate::websocket::HandshakeMetadata,
        ),
        crate::websocket::WebSocketError,
    > {
        #[cfg(feature = "system_proxy")]
        let client = {
            let mut url = Url::parse(destination)
                .map_err(|_| crate::websocket::WebSocketError::InvalidUrl)?;
            let scheme = match url.scheme() {
                "wss" => "https",
                "ws" => "http",
                _ => return Err(crate::websocket::WebSocketError::InvalidUrl),
            };
            url.set_scheme(scheme)
                .map_err(|_| crate::websocket::WebSocketError::InvalidUrl)?;
            self.for_destination(&url).map_err(|_| {
                crate::websocket::WebSocketError::Proxy(crate::ProxyError::Negotiation)
            })?
        };
        #[cfg(not(feature = "system_proxy"))]
        let client = self;
        crate::websocket::connect_websocket_with_transport(
            destination,
            &client.config,
            options,
            #[cfg(feature = "http3")]
            client.inner.http3_transport(),
        )
        .await
    }
    fn for_destination(&self, url: &Url) -> Result<Self, HttpError> {
        use base64::Engine;
        let Some(system) = &self.system_proxy else {
            return Ok(self.clone());
        };
        let uri = url
            .as_str()
            .parse()
            .map_err(|_| HttpError::InvalidRequest)?;
        let Some(proxy) = system.matcher.intercept(&uri) else {
            let mut client = self.clone();
            client.system_proxy = None;
            return Ok(client);
        };
        let mut address: Url = proxy
            .uri()
            .to_string()
            .parse()
            .map_err(|_| HttpError::InvalidRequest)?;
        let protocol = match address.scheme() {
            "http" => crate::Protocol::HTTP,
            "https" => crate::Protocol::HTTPS,
            "socks5" | "socks5h" => crate::Protocol::SOCKS5,
            _ => return Err(HttpError::InvalidRequest),
        };
        let credentials = if let Some((user, password)) = proxy.raw_auth() {
            Some((user.to_owned(), password.to_owned()))
        } else if let Some(auth) = proxy.basic_auth() {
            let encoded = auth
                .to_str()
                .map_err(|_| HttpError::InvalidRequest)?
                .strip_prefix("Basic ")
                .ok_or(HttpError::InvalidRequest)?;
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|_| HttpError::InvalidRequest)?;
            let decoded = String::from_utf8(decoded).map_err(|_| HttpError::InvalidRequest)?;
            let (user, password) = decoded.split_once(':').ok_or(HttpError::InvalidRequest)?;
            Some((user.to_owned(), password.to_owned()))
        } else {
            None
        };
        if let Some((user, password)) = credentials {
            address
                .set_username(&user)
                .map_err(|_| HttpError::InvalidRequest)?;
            address
                .set_password(Some(&password))
                .map_err(|_| HttpError::InvalidRequest)?;
        }
        let key: String = address.into();
        let mut clients = system
            .clients
            .lock()
            .map_err(|_| HttpError::InvalidRequest)?;
        if let Some(client) = clients.get(&key) {
            return Ok(client.clone());
        }
        let mut config = (*self.config).clone();
        config.set_proxy(Some((protocol, key.clone())));
        let mut inner = self.inner.clone();
        inner.reconfigure_preserving_state(&config)?;
        let client = Self {
            inner,
            config: Arc::new(config),
            system_proxy: None,
        };
        if clients.len() >= 32 {
            clients.clear();
        }
        clients.insert(key, client.clone());
        Ok(client)
    }
}

impl fmt::Debug for HttpClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpClient").finish_non_exhaustive()
    }
}

impl HttpClient {
    /// Create a client with a 60-second total deadline.
    pub fn new() -> Self {
        Self::builder()
            .build()
            .expect("default HTTP client configuration")
    }

    /// Configure the client.
    pub fn builder() -> HttpClientBuilder {
        HttpClientBuilder::default()
    }

    /// Begin a request with the supplied method and URL.
    pub fn request(&self, method: Method, url: impl AsRef<str>) -> HttpRequestBuilder {
        HttpRequestBuilder {
            client: self.clone(),
            method,
            url: url.as_ref().to_owned(),
            headers: HeaderMap::new(),
            body: None,
            error: None,
            timeout: None,
            auto_content_type: false,
        }
    }

    #[cfg(feature = "sse")]
    pub(crate) fn sse_client(&self) -> Result<Self, HttpError> {
        let mut config = (*self.config).clone();
        config.disable_timeout();
        config.set_redirect_policy(RedirectPolicy::None);
        let mut inner = self.inner.clone();
        inner.reconfigure_preserving_state(&config)?;
        #[cfg(feature = "system_proxy")]
        let system_proxy = self.system_proxy.as_ref().map(|_| {
            Arc::new(SystemProxy {
                matcher: hyper_util::client::proxy::matcher::Matcher::from_system(),
                clients: std::sync::Mutex::new(std::collections::HashMap::new()),
            })
        });
        Ok(Self {
            inner,
            config: Arc::new(config),
            #[cfg(feature = "system_proxy")]
            system_proxy,
        })
    }

    /// Begin a GET request.
    pub fn get(&self, url: impl AsRef<str>) -> HttpRequestBuilder {
        self.request(Method::GET, url)
    }

    /// Begin a POST request.
    pub fn post(&self, url: impl AsRef<str>) -> HttpRequestBuilder {
        self.request(Method::POST, url)
    }

    /// Begin a PUT request.
    pub fn put(&self, url: impl AsRef<str>) -> HttpRequestBuilder {
        self.request(Method::PUT, url)
    }

    /// Begin a PATCH request.
    pub fn patch(&self, url: impl AsRef<str>) -> HttpRequestBuilder {
        self.request(Method::PATCH, url)
    }

    /// Begin a DELETE request.
    pub fn delete(&self, url: impl AsRef<str>) -> HttpRequestBuilder {
        self.request(Method::DELETE, url)
    }
}

impl Default for HttpClient {
    fn default() -> Self {
        Self::new()
    }
}

/// Settings for a managed HTTP client.
pub struct HttpClientBuilder {
    config: ProductOSRequester,
    error: Option<HttpError>,
    #[cfg(feature = "system_proxy")]
    system_proxy: bool,
}

impl Default for HttpClientBuilder {
    fn default() -> Self {
        let mut config = ProductOSRequester::new();
        config.force_secure(false);
        config.use_webpki_roots(true);
        config.set_timeout(60_000);
        config.set_connect_timeout(10_000);
        config.set_max_buffered_response_bytes(Some(DEFAULT_MAX_BUFFERED_RESPONSE_BYTES));
        Self {
            config,
            error: None,
            #[cfg(feature = "system_proxy")]
            system_proxy: false,
        }
    }
}

impl HttpClientBuilder {
    /// Opt in to UDP tunneling through the configured proxy.
    #[cfg(feature = "http3")]
    pub fn http3_proxy_mode(mut self, mode: crate::Http3ProxyMode) -> Self {
        self.config.set_http3_proxy_mode(mode);
        self
    }
    /// Select HTTP/3 discovery or require HTTP/3. TCP is the default.
    #[cfg(feature = "http3")]
    pub fn transport_policy(mut self, policy: crate::HttpTransportPolicy) -> Self {
        self.config.set_transport_policy(policy);
        self
    }

    /// Configure a QUIC address for an HTTPS origin while retaining origin TLS identity.
    #[cfg(feature = "http3")]
    pub fn http3_endpoint(mut self, origin: &str, address: std::net::SocketAddr) -> Self {
        if let Err(error) = self.config.set_http3_endpoint(origin, address) {
            self.error = Some(error.into());
        }
        self
    }
    /// Resolve system and environment proxy rules for each destination.
    /// Redirects are returned to the caller for explicit routing decisions.
    #[cfg(feature = "system_proxy")]
    pub fn system_proxy(mut self) -> Self {
        self.system_proxy = true;
        self
    }
    /// Limit idle connections retained per host.
    pub fn max_idle_per_host(mut self, limit: usize) -> Self {
        self.config.set_max_idle_per_host(limit);
        self
    }
    /// Limit decoded bytes buffered by `bytes`, `text`, and `json` responses.
    /// The default is 10 MiB. Pass `None` to disable the limit.
    pub fn max_buffered_response_bytes(mut self, limit: Option<usize>) -> Self {
        self.config.set_max_buffered_response_bytes(limit);
        self
    }
    /// Route all requests through an explicit proxy. Credentials are redacted
    /// from diagnostics. Invalid proxy configuration fails client construction.
    pub fn proxy(mut self, protocol: crate::Protocol, address: String) -> Self {
        self.config.set_proxy(Some((protocol, address)));
        self
    }
    /// Require HTTPS for every destination.
    pub fn https_only(mut self, enabled: bool) -> Self {
        self.config.force_secure(enabled);
        self
    }

    /// Select a Product OS TLS authentication policy.
    pub fn tls_profile(mut self, profile: crate::TlsProfile) -> Self {
        self.config.set_tls_profile(profile);
        self
    }

    /// Select the HTTPS proxy's TLS policy. By default it follows the destination.
    pub fn proxy_tls_profile(mut self, profile: crate::TlsProfile) -> Self {
        self.config.set_proxy_tls_profile(Some(profile));
        self
    }

    /// Connect only to this address for the named host and its specified port.
    /// TLS verification and the Host header continue to use the URL hostname.
    pub fn pin_dns(mut self, hostname: String, destination: std::net::SocketAddr) -> Self {
        self.config.set_dns_pin(hostname, destination);
        self
    }

    /// Set the total request and response-body deadline.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.config.timeout = timeout;
        self.config.timeout_enabled = true;
        self
    }

    /// Allow long-lived responses without a total deadline. Connection deadlines still apply.
    pub fn no_timeout(mut self) -> Self {
        self.config.disable_timeout();
        self
    }

    /// Set the connection and TLS handshake deadline.
    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.config.connect_timeout = timeout;
        self
    }

    /// Configure redirect handling.
    pub fn redirect(mut self, policy: RedirectPolicy) -> Self {
        self.config.set_redirect_policy(policy);
        self
    }

    /// Add a default user agent.
    pub fn user_agent(mut self, value: &str) -> Self {
        if self
            .config
            .try_add_header("user-agent", value, false)
            .is_err()
        {
            self.error = Some(HttpError::InvalidRequest);
        }
        self
    }

    /// Add a DER-encoded trusted root alongside the bundled roots.
    pub fn add_root_certificate(mut self, certificate: Vec<u8>) -> Self {
        self.config.add_trusted_certificate_der(certificate);
        self
    }

    /// Trust only certificates added with `add_root_certificate`.
    pub fn custom_roots_only(mut self) -> Self {
        self.config.use_custom_roots_only();
        self
    }

    /// Use operating system roots instead of bundled WebPKI roots.
    pub fn native_roots(mut self) -> Self {
        self.config.use_webpki_roots(false);
        self
    }

    /// Construct the client, validating its TLS and transport configuration.
    #[allow(unused_mut)]
    pub fn build(mut self) -> Result<HttpClient, HttpError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        #[cfg(feature = "system_proxy")]
        if self.system_proxy {
            if self.config.proxy.is_some() || self.config.dns_pin.is_some() {
                return Err(HttpError::InvalidRequest);
            }
            self.config.set_redirect_policy(RedirectPolicy::None);
        }
        let mut inner = ProductOSHyperClient::new();
        inner.try_build(&self.config)?;
        Ok(HttpClient {
            inner,
            config: Arc::new(self.config),
            #[cfg(feature = "system_proxy")]
            system_proxy: self.system_proxy.then(|| {
                Arc::new(SystemProxy {
                    matcher: hyper_util::client::proxy::matcher::Matcher::from_system(),
                    clients: std::sync::Mutex::new(std::collections::HashMap::new()),
                })
            }),
        })
    }
}

/// A request under construction.
pub struct HttpRequestBuilder {
    client: HttpClient,
    method: Method,
    url: String,
    headers: HeaderMap,
    body: Option<Bytes>,
    error: Option<HttpError>,
    timeout: Option<Option<Duration>>,
    auto_content_type: bool,
}

impl HttpRequestBuilder {
    /// Override the total deadline for this request and its response body.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(Some(timeout));
        self
    }

    /// Disable the total deadline for this request and its response body.
    pub fn no_timeout(mut self) -> Self {
        self.timeout = Some(None);
        self
    }

    /// Add a header. Invalid names and values fail when the request is sent.
    pub fn header(mut self, name: impl AsRef<str>, value: impl AsRef<[u8]>) -> Self {
        match (
            HeaderName::from_bytes(name.as_ref().as_bytes()),
            HeaderValue::from_bytes(value.as_ref()),
        ) {
            (Ok(name), Ok(mut value)) => {
                if matches!(
                    name,
                    header::AUTHORIZATION | header::PROXY_AUTHORIZATION | header::COOKIE
                ) {
                    value.set_sensitive(true);
                }
                if name == header::CONTENT_TYPE && self.auto_content_type {
                    self.headers.remove(header::CONTENT_TYPE);
                    self.auto_content_type = false;
                }
                self.headers.append(name, value);
            }
            _ => self.error = Some(HttpError::InvalidRequest),
        }
        self
    }

    /// Add a set of headers, preserving repeated values.
    pub fn headers(mut self, headers: HeaderMap) -> Self {
        if headers.contains_key(header::CONTENT_TYPE) {
            if self.auto_content_type {
                self.headers.remove(header::CONTENT_TYPE);
            }
            self.auto_content_type = false;
        }
        self.headers.extend(headers);
        self
    }

    /// Set bearer authentication.
    pub fn bearer_auth(self, token: impl fmt::Display) -> Self {
        self.set_authorization(format!("Bearer {token}"))
    }

    /// Set HTTP Basic authentication.
    pub fn basic_auth(self, user: impl fmt::Display, password: Option<impl fmt::Display>) -> Self {
        use base64::Engine;
        let credentials = format!(
            "{user}:{}",
            password.map(|p| p.to_string()).unwrap_or_default()
        );
        let encoded = base64::engine::general_purpose::STANDARD.encode(credentials);
        self.set_authorization(format!("Basic {encoded}"))
    }

    fn set_authorization(mut self, value: String) -> Self {
        match HeaderValue::from_bytes(value.as_bytes()) {
            Ok(mut value) => {
                value.set_sensitive(true);
                self.headers.insert(header::AUTHORIZATION, value);
            }
            Err(_) => self.error = Some(HttpError::InvalidRequest),
        }
        self
    }

    fn set_body_content_type(&mut self, value: &'static str) {
        if self.auto_content_type {
            self.headers.remove(header::CONTENT_TYPE);
        }
        if self.headers.contains_key(header::CONTENT_TYPE) {
            self.auto_content_type = false;
        } else {
            self.headers
                .insert(header::CONTENT_TYPE, HeaderValue::from_static(value));
            self.auto_content_type = true;
        }
    }

    /// Append URL-encoded query parameters.
    pub fn query<T: Serialize + ?Sized>(mut self, query: &T) -> Self {
        match serde_urlencoded::to_string(query) {
            Ok(query) => {
                if !query.is_empty() {
                    match Url::parse(&self.url) {
                        Ok(mut url) => {
                            url.query_pairs_mut()
                                .extend_pairs(url::form_urlencoded::parse(query.as_bytes()));
                            self.url = url.into();
                        }
                        Err(_) => self.error = Some(HttpError::InvalidRequest),
                    }
                }
            }
            Err(_) => self.error = Some(HttpError::Data),
        }
        self
    }

    /// Set a JSON request body.
    pub fn json<T: Serialize + ?Sized>(mut self, value: &T) -> Self {
        match serde_json::to_vec(value) {
            Ok(body) => {
                self.body = Some(body.into());
                self.set_body_content_type("application/json");
            }
            Err(_) => self.error = Some(HttpError::Data),
        }
        self
    }

    /// Set a URL-encoded form body.
    pub fn form<T: Serialize + ?Sized>(mut self, value: &T) -> Self {
        match serde_urlencoded::to_string(value) {
            Ok(body) => {
                self.body = Some(body.into());
                self.set_body_content_type("application/x-www-form-urlencoded");
            }
            Err(_) => self.error = Some(HttpError::Data),
        }
        self
    }

    /// Set an owned copy of the request body.
    pub fn body(mut self, body: impl AsRef<[u8]>) -> Self {
        if self.auto_content_type {
            self.headers.remove(header::CONTENT_TYPE);
            self.auto_content_type = false;
        }
        self.body = Some(Bytes::copy_from_slice(body.as_ref()));
        self
    }

    /// Send the request and return when response headers arrive.
    pub async fn send(self) -> Result<HttpResponse, HttpError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        let url = Url::parse(&self.url).map_err(|_| HttpError::InvalidRequest)?;
        #[cfg(feature = "system_proxy")]
        let client = self.client.for_destination(&url)?;
        #[cfg(not(feature = "system_proxy"))]
        let client = self.client;
        let timeout = self.timeout.unwrap_or_else(|| {
            client
                .config
                .timeout_enabled
                .then_some(client.config.timeout)
        });
        if timeout.is_some_and(|timeout| {
            timeout.as_millis() > i64::MAX as u128
                || std::time::Instant::now().checked_add(timeout).is_none()
        }) {
            return Err(ProductOSRequestError::Configuration(
                crate::ConfigurationError::InvalidTimeout,
            )
            .into());
        }
        let mut request = Request::builder()
            .method(self.method)
            .uri(url.as_str())
            .body(BodyBytes::new(self.body.unwrap_or_default()))
            .map_err(|_| HttpError::InvalidRequest)?;
        *request.headers_mut() = self.headers;
        let response = client
            .inner
            .request_stream_raw_with_timeout(request, timeout)
            .await?;
        Ok(HttpResponse {
            client,
            response,
        })
    }
}

/// Response metadata and a body read on demand.
pub struct HttpResponse {
    client: HttpClient,
    response: ProductOSResponse<BodyBytes>,
}

impl fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status())
            .finish_non_exhaustive()
    }
}

impl HttpResponse {
    /// Get a handle to trailers populated when the response body reaches EOF.
    pub fn trailers(&self) -> Option<crate::ResponseTrailers> {
        self.response
            .try_extensions()?
            .get::<crate::ResponseTrailers>()
            .cloned()
    }
    /// Return the negotiated HTTP version.
    pub fn version(&self) -> Option<product_os_http::Version> {
        self.response.try_version()
    }
    /// Negotiated destination TLS parameters, if the response used TLS.
    pub fn tls_info(&self) -> Option<crate::TlsInfo> {
        self.response
            .try_extensions()?
            .get::<crate::TlsInfo>()
            .copied()
    }

    /// Return the response status.
    pub fn status(&self) -> StatusCode {
        self.response.try_status().expect("response has status")
    }

    /// Borrow the complete response headers.
    pub fn headers(&self) -> &HeaderMap {
        self.response.try_headers().expect("response has headers")
    }

    /// Return the advertised content length, if present.
    pub fn content_length(&self) -> Option<u64> {
        self.headers()
            .get(header::CONTENT_LENGTH)?
            .to_str()
            .ok()?
            .parse()
            .ok()
    }

    /// Reject 4xx and 5xx responses.
    pub fn error_for_status(self) -> Result<Self, HttpError> {
        if self.status().is_client_error() || self.status().is_server_error() {
            Err(HttpError::Status(self.status()))
        } else {
            Ok(self)
        }
    }

    /// Read the next body chunk.
    pub async fn chunk(&mut self) -> Result<Option<Bytes>, HttpError> {
        Ok(self.client.inner.next_bytes(&mut self.response).await?)
    }

    /// Collect the response body, failing if it exceeds the configured decoded-byte limit.
    pub async fn bytes(self) -> Result<Bytes, HttpError> {
        Ok(self.client.inner.bytes(self.response).await?)
    }

    /// Decode a UTF-8 response body.
    pub async fn text(self) -> Result<String, HttpError> {
        Ok(self.client.inner.text(self.response).await?)
    }

    /// Decode a JSON response body.
    pub async fn json<T: DeserializeOwned>(self) -> Result<T, HttpError> {
        let bytes = self.bytes().await?;
        serde_json::from_slice(&bytes).map_err(|_| HttpError::Data)
    }

    /// Stream response chunks without collecting the body.
    pub fn bytes_stream(self) -> Pin<Box<dyn Stream<Item = Result<Bytes, HttpError>> + Send>> {
        match self.client.inner.to_stream(self.response) {
            Ok(stream) => Box::pin(stream.map(|result| result.map_err(HttpError::Body))),
            Err(error) => Box::pin(futures_util::stream::once(async move { Err(error.into()) })),
        }
    }
}
