//! Hyper-based HTTP client implementation
//!
//! This module provides the `ProductOSHyperClient` which implements
//! `ProductOSClient` using the hyper library directly for lower-level control.

use alloc::boxed::Box;
#[cfg(test)]
use alloc::format;
use alloc::string::{String, ToString};
use core::str::FromStr;
use core::time::Duration;
use std::sync::Arc;

use bytes::Bytes;

use super::proxy_connector::{RouteConnector, RouteStream};
use crate::client::ProductOSClient;
use crate::error::{ConfigurationError, ProductOSRequestError, ProxyError, RedirectError};
use crate::events;
use crate::method::Method;
use crate::policy::RedirectPolicy;
use crate::protocol::{Protocol, ProxyEndpoint};
use crate::request::ProductOSRequest;
use crate::requester::ProductOSRequester;
use crate::response::ProductOSResponse;

use product_os_http::Request;
use product_os_http_body::{BodyBytes, BodyDataStream, BodyExt};
use product_os_log_trace::LogTrace;

use hyper::body::Incoming;
use hyper::rt::{Read, ReadBufCursor, Write};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::client::legacy::{
    connect::{Connected, Connection, HttpConnector},
    Client,
};
use hyper_util::rt::{TokioExecutor, TokioTimer};

type Deadline = Option<tokio::time::Instant>;

fn response_backend(version: product_os_http::Version) -> &'static str {
    if version == product_os_http::Version::HTTP_3 {
        "http3"
    } else {
        "hyper"
    }
}

struct ObservedStream(hyper_rustls::MaybeHttpsStream<RouteStream>);

impl Connection for ObservedStream {
    fn connected(&self) -> Connected {
        let connected = self.0.connected();
        match crate::TlsInfo::from_stream(&self.0) {
            Some(info) => connected.extra(info),
            None => connected,
        }
    }
}

impl Read for ObservedStream {
    fn poll_read(
        self: core::pin::Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
        buf: ReadBufCursor<'_>,
    ) -> core::task::Poll<std::io::Result<()>> {
        core::pin::Pin::new(&mut self.get_mut().0).poll_read(cx, buf)
    }
}

impl Write for ObservedStream {
    fn poll_write(
        self: core::pin::Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
        buf: &[u8],
    ) -> core::task::Poll<std::io::Result<usize>> {
        core::pin::Pin::new(&mut self.get_mut().0).poll_write(cx, buf)
    }
    fn poll_flush(
        self: core::pin::Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<std::io::Result<()>> {
        core::pin::Pin::new(&mut self.get_mut().0).poll_flush(cx)
    }
    fn poll_shutdown(
        self: core::pin::Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<std::io::Result<()>> {
        core::pin::Pin::new(&mut self.get_mut().0).poll_shutdown(cx)
    }
    fn is_write_vectored(&self) -> bool {
        self.0.is_write_vectored()
    }
    fn poll_write_vectored(
        self: core::pin::Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
        bufs: &[std::io::IoSlice<'_>],
    ) -> core::task::Poll<std::io::Result<usize>> {
        core::pin::Pin::new(&mut self.get_mut().0).poll_write_vectored(cx, bufs)
    }
}

#[derive(Clone)]
struct HyperTransport {
    inner: HttpsConnector<RouteConnector>,
    timeout: Duration,
}

impl tower::Service<product_os_http::Uri> for HyperTransport {
    type Response = ObservedStream;
    type Error = Box<dyn core::error::Error + Send + Sync>;
    type Future = core::pin::Pin<
        Box<dyn core::future::Future<Output = Result<Self::Response, Self::Error>> + Send>,
    >;

    fn poll_ready(
        &mut self,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx).map_err(Into::into)
    }

    fn call(&mut self, uri: product_os_http::Uri) -> Self::Future {
        let connection = self.inner.call(uri);
        let timeout = self.timeout;
        Box::pin(async move {
            tokio::time::timeout(timeout, connection)
                .await
                .map_err(|_| {
                    std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "connection deadline exceeded",
                    )
                })?
                .map(ObservedStream)
                .map_err(Into::into)
        })
    }
}

fn build_transport(
    tls: rustls::ClientConfig,
    proxy_tls: rustls::ClientConfig,
    secure: bool,
    connect_timeout: Duration,
    proxy: Option<&ProxyEndpoint>,
    dns_pin: Option<&(String, core::net::SocketAddr)>,
    max_idle_per_host: usize,
    pool_idle_timeout: Option<Duration>,
) -> Result<Client<HyperTransport, BodyBytes>, &'static str> {
    let mut http = HttpConnector::new();
    http.enforce_http(false);
    http.set_connect_timeout(Some(connect_timeout));
    let route = RouteConnector::new(http, proxy_tls, proxy, dns_pin, connect_timeout)?;
    let connector = HttpsConnectorBuilder::new().with_tls_config(tls);
    let connector = if secure {
        connector.https_only()
    } else {
        connector.https_or_http()
    };
    let connector = connector
        .enable_http1()
        .enable_http2()
        .wrap_connector(route);
    // The outer timeout also covers DNS and the TLS handshake.
    let connector = HyperTransport {
        inner: connector,
        timeout: connect_timeout,
    };
    Ok(Client::builder(TokioExecutor::new())
        .retry_canceled_requests(false)
        .pool_timer(TokioTimer::new())
        .pool_idle_timeout(pool_idle_timeout)
        .pool_max_idle_per_host(max_idle_per_host)
        .build(connector))
}

fn deadline_error() -> ProductOSRequestError {
    ProductOSRequestError::Timeout("total request deadline exceeded".into())
}

fn body_error(error: product_os_http_body::BodyError) -> ProductOSRequestError {
    crate::response_body::read_error(error)
}

pub(super) type ResponseStream = core::pin::Pin<
    Box<dyn futures_util::Stream<Item = Result<Bytes, product_os_http_body::BodyError>> + Send>,
>;

#[cfg(feature = "hyper_compression")]
#[derive(Clone)]
struct HeadResponse;

/// Decode supported content encodings incrementally. Unknown or stacked encodings pass through.
fn response_stream(
    stream: ResponseStream,
    parts: &mut product_os_http::response::Parts,
) -> ResponseStream {
    #[cfg(feature = "hyper_compression")]
    use futures_util::StreamExt;
    let headers = &mut parts.headers;

    #[cfg(feature = "hyper_compression")]
    let encoding = {
        use product_os_http::header::CONTENT_ENCODING;
        let mut values = headers.get_all(CONTENT_ENCODING).iter();
        let value = values.next().and_then(|v| v.to_str().ok());
        if values.next().is_some()
            || parts.extensions.get::<HeadResponse>().is_some()
            || matches!(parts.status.as_u16(), 204 | 304)
        {
            None
        } else {
            value.and_then(|v| match v.trim() {
                v if v.eq_ignore_ascii_case("gzip") => Some("gzip"),
                v if v.eq_ignore_ascii_case("br") => Some("br"),
                _ => None,
            })
        }
    };

    #[cfg(feature = "hyper_compression")]
    if let Some(encoding) = encoding {
        use async_compression::tokio::bufread::{BrotliDecoder, GzipDecoder};
        use product_os_http::header::{CONTENT_ENCODING, CONTENT_LENGTH};
        use tokio_util::io::{ReaderStream, StreamReader};
        headers.remove(CONTENT_ENCODING);
        headers.remove(CONTENT_LENGTH);
        let reader = StreamReader::new(stream.map(|result| result.map_err(std::io::Error::other)));
        return match encoding {
            "gzip" => {
                let mut decoder = GzipDecoder::new(reader);
                decoder.multiple_members(true);
                Box::pin(
                    ReaderStream::new(decoder)
                        .map(|result| result.map_err(product_os_http_body::BodyError::Io)),
                )
            }
            _ => Box::pin(
                ReaderStream::new(BrotliDecoder::new(reader))
                    .map(|result| result.map_err(product_os_http_body::BodyError::Io)),
            ),
        };
    }
    #[cfg(not(feature = "hyper_compression"))]
    let _ = headers;
    stream
}

fn tcp_response_stream(incoming: Incoming, trailers: crate::ResponseTrailers) -> ResponseStream {
    let stream = futures_util::stream::unfold(
        (incoming, trailers, None),
        |(mut incoming, trailers, mut pending)| async move {
            loop {
                match http_body_util::BodyExt::frame(&mut incoming).await {
                    Some(Ok(frame)) => match frame.into_data() {
                        Ok(data) => return Some((Ok(data), (incoming, trailers, pending))),
                        Err(frame) => {
                            if let Ok(values) = frame.into_trailers() {
                                pending = Some(values);
                            }
                        }
                    },
                    Some(Err(error)) => {
                        let error = if error.is_timeout()
                            || events::io_failure_reason(&error) == Some("timeout")
                        {
                            product_os_http_body::BodyError::Io(std::io::Error::new(
                                std::io::ErrorKind::TimedOut,
                                "response body timed out",
                            ))
                        } else {
                            product_os_http_body::BodyError::Network(
                                "response body read failed".into(),
                            )
                        };
                        return Some((Err(error), (incoming, trailers, pending)));
                    }
                    None => {
                        trailers.complete(pending);
                        return None;
                    }
                }
            }
        },
    );
    Box::pin(stream)
}

/// Configuration for the Hyper client
#[derive(Clone)]
#[allow(dead_code)]
struct ClientConfig {
    #[cfg(feature = "http3")]
    http3: Option<Arc<super::http3::Http3Transport>>,
    /// Default headers to include in all requests
    default_headers: product_os_http::HeaderMap,
    /// Whether to only allow HTTPS connections
    https_only: bool,
    /// Request timeout duration
    timeout: Option<Duration>,
    max_buffered_response_bytes: Option<usize>,
    proxy_configured: bool,
    proxy_forward: bool,
    proxy_authorization: Option<product_os_http::HeaderValue>,
    /// Redirect policy
    redirect_policy: RedirectPolicy,
    /// Consumer-owned event handler for safe request diagnostics.
    log_trace: LogTrace,
    #[cfg(feature = "distributed-tracing")]
    trace_propagation: Option<crate::TracePropagation>,
    /// Cookie jar for managing cookies
    #[cfg(feature = "hyper_cookies")]
    cookie_jar: Arc<crate::cookies::CookieJar>,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            #[cfg(feature = "http3")]
            http3: None,
            default_headers: product_os_http::HeaderMap::new(),
            https_only: true,
            timeout: Some(Duration::from_secs(1)),
            max_buffered_response_bytes: None,
            proxy_configured: false,
            proxy_forward: false,
            proxy_authorization: None,
            redirect_policy: RedirectPolicy::Default,
            log_trace: LogTrace::noop(),
            #[cfg(feature = "distributed-tracing")]
            trace_propagation: Default::default(),
            #[cfg(feature = "hyper_cookies")]
            cookie_jar: Arc::new(crate::cookies::CookieJar::default()),
        }
    }
}

/// Hyper-based HTTP client
///
/// Implements the `ProductOSClient` trait using the hyper library for making HTTP requests.
#[derive(Clone)]
pub struct ProductOSHyperClient {
    client: Client<HyperTransport, BodyBytes>,
    config: Arc<ClientConfig>,
    // A failed rebuild must never leave the previous transport usable.
    configuration_error: Option<ConfigurationError>,
}

impl ProductOSHyperClient {
    fn request_backend(&self) -> &'static str {
        #[cfg(feature = "http3")]
        if self.config.http3.is_some() {
            return "http";
        }
        "hyper"
    }

    #[cfg(feature = "http3")]
    fn report_http3_error(&self, error: ProductOSRequestError) -> ProductOSRequestError {
        let reason = match &error {
            ProductOSRequestError::Tls(_) => "tls_failed",
            ProductOSRequestError::Timeout(_) => "timeout",
            ProductOSRequestError::Proxy(_) => "proxy_failed",
            ProductOSRequestError::Connection => "connection_failed",
            ProductOSRequestError::Http3(crate::Http3Error::InvalidRequest) => "invalid_request",
            _ => "transport_error",
        };
        events::emit_operation_failed(&self.config.log_trace, "http3", "request", reason);
        error
    }

    #[cfg(all(feature = "http3", feature = "websocket", feature = "http_client"))]
    pub(crate) fn http3_transport(&self) -> Option<Arc<super::http3::Http3Transport>> {
        self.config.http3.clone()
    }
    /// Select the exact HTTPS origins allowed to receive trace context.
    #[cfg(feature = "distributed-tracing")]
    pub fn set_trace_propagation(&mut self, policy: crate::TracePropagation) {
        Arc::make_mut(&mut self.config).trace_propagation = Some(policy);
    }

    /// Replace the event hook for subsequent requests without rebuilding the connection pool.
    /// Existing clones and response streams retain their previously selected hook.
    pub fn set_log_trace(&mut self, log_trace: LogTrace) {
        Arc::make_mut(&mut self.config).log_trace = log_trace;
    }

    /// Create a new client with default configuration
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(any(feature = "sse", feature = "system_proxy"))]
    pub(crate) fn reconfigure_preserving_state(
        &mut self,
        requester: &ProductOSRequester,
    ) -> Result<(), ProductOSRequestError> {
        let previous = self.config.clone();
        self.try_build(requester)?;
        let config = Arc::make_mut(&mut self.config);
        #[cfg(feature = "hyper_cookies")]
        {
            config.cookie_jar = previous.cookie_jar.clone();
        }
        #[cfg(feature = "distributed-tracing")]
        {
            config.trace_propagation = previous.trace_propagation.clone();
        }
        let _ = (&previous, config);
        Ok(())
    }

    /// Configure the client, returning an error if its security or proxy configuration is invalid.
    /// A failed configuration blocks requests until a successful rebuild.
    pub fn try_build(
        &mut self,
        requester: &ProductOSRequester,
    ) -> Result<(), ProductOSRequestError> {
        // A failed rebuild must block the previously configured transport.
        self.configuration_error = Some(ConfigurationError::TlsProvider);
        match Self::try_from_requester(requester) {
            Ok(client) => {
                *self = client;
                Ok(())
            }
            Err(error) => {
                if let ProductOSRequestError::Configuration(kind) = &error {
                    self.configuration_error = Some(*kind);
                }
                Err(error)
            }
        }
    }

    /// Build a configured client directly, without constructing a default TLS
    /// transport first. Use this when creating a client for a known policy.
    pub fn try_from_requester(
        requester: &ProductOSRequester,
    ) -> Result<Self, ProductOSRequestError> {
        if requester.header_error.is_some() {
            return Err(ProductOSRequestError::Configuration(
                ConfigurationError::InvalidHeader,
            ));
        }
        if !requester.valid_timeouts() {
            return Err(ProductOSRequestError::Configuration(
                ConfigurationError::InvalidTimeout,
            ));
        }

        let tls_config = crate::tls_config::build_tls_config(requester)?;
        let proxy = requester
            .proxy
            .as_ref()
            .map(ProxyEndpoint::parse)
            .transpose()
            .map_err(|_| ProductOSRequestError::Configuration(ConfigurationError::InvalidProxy))?;
        let proxy_tls = crate::tls_config::build_proxy_tls_config(requester, &tls_config)?;
        #[cfg(feature = "http3")]
        let http3 = if requester.transport_policy != crate::HttpTransportPolicy::Tcp {
            Some(Arc::new(super::http3::Http3Transport::new(
                requester,
                tls_config.clone(),
            )?))
        } else {
            None
        };
        let client = build_transport(
            tls_config,
            proxy_tls,
            requester.secure,
            requester.connect_timeout,
            proxy.as_ref(),
            requester.dns_pin.as_ref(),
            requester.max_idle_per_host,
            requester.pool_idle_timeout,
        )
        .map_err(|_| {
            let kind = if requester.dns_pin.is_some() {
                ConfigurationError::InvalidDnsPin
            } else {
                ConfigurationError::InvalidProxy
            };
            ProductOSRequestError::Configuration(kind)
        })?;
        let mut config = ClientConfig {
            #[cfg(feature = "http3")]
            http3,
            https_only: requester.secure,
            timeout: requester.timeout_enabled.then_some(requester.timeout),
            max_buffered_response_bytes: requester.max_buffered_response_bytes,
            proxy_configured: proxy.is_some(),
            proxy_forward: proxy
                .as_ref()
                .is_some_and(|p| p.protocol != Protocol::SOCKS5),
            proxy_authorization: proxy
                .as_ref()
                .map(ProxyEndpoint::http_authorization)
                .transpose()
                .map_err(|_| {
                    ProductOSRequestError::Configuration(ConfigurationError::InvalidProxy)
                })?
                .flatten(),
            redirect_policy: requester.redirect_policy.clone(),
            ..Default::default()
        };
        config.default_headers = requester.headers.clone();
        config.log_trace = requester.log_trace.clone();
        Ok(Self {
            client,
            config: Arc::new(config),
            configuration_error: None,
        })
    }

    fn validate_destination(
        &self,
        uri: &product_os_http::Uri,
    ) -> Result<(), ProductOSRequestError> {
        if let Some(error) = self.configuration_error {
            return Err(ProductOSRequestError::Configuration(error));
        }
        let valid_scheme = matches!(uri.scheme_str(), Some("https") | Some("http"));
        let valid_authority = uri
            .authority()
            .is_some_and(|a| !a.host().is_empty() && !a.as_str().contains('@'));
        if !valid_scheme || !valid_authority || url::Url::parse(&uri.to_string()).is_err() {
            return Err(ProductOSRequestError::InvalidUri(
                "absolute HTTP(S) URL with a host and no user information required".into(),
            ));
        }
        if self.config.https_only && uri.scheme_str() != Some("https") {
            return Err(ProductOSRequestError::HttpsRequired);
        }
        Ok(())
    }

    fn build_request_with_body(
        &self,
        request: ProductOSRequest<BodyBytes>,
    ) -> Result<Request<BodyBytes>, ProductOSRequestError> {
        let request = crate::validation::build(request).map_err(|error| {
            let reason = match &error {
                ProductOSRequestError::InvalidRequest(crate::InvalidRequestError::HeaderValue) => {
                    "invalid_header_value"
                }
                ProductOSRequestError::InvalidRequest(crate::InvalidRequestError::HeaderName) => {
                    "invalid_header_name"
                }
                _ => "invalid_request",
            };
            events::emit_operation_failed(&self.config.log_trace, "hyper", "request_build", reason);
            error
        })?;
        Ok(self.prepare_raw(request))
    }

    /// Apply jar cookies to this hop, unless the caller supplied a Cookie header.
    #[cfg(feature = "hyper_cookies")]
    fn apply_cookies(&self, request: &mut Request<BodyBytes>, url: &url::Url) {
        if request
            .headers()
            .contains_key(product_os_http::header::COOKIE)
        {
            return;
        }
        if let Some(cookies) = self.config.cookie_jar.header(url) {
            if let Ok(mut value) = product_os_http::HeaderValue::from_str(&cookies) {
                value.set_sensitive(true);
                request
                    .headers_mut()
                    .insert(product_os_http::header::COOKIE, value);
            }
        }
    }

    fn prepare_raw(&self, mut request: Request<BodyBytes>) -> Request<BodyBytes> {
        crate::validation::mark_credentials(request.headers_mut());
        for name in self.config.default_headers.keys() {
            if !request.headers().contains_key(name) {
                for value in self.config.default_headers.get_all(name) {
                    request.headers_mut().append(name.clone(), value.clone());
                }
            }
        }
        request
    }

    async fn send_tcp(
        &self,
        request: Request<BodyBytes>,
    ) -> Result<hyper::Response<ResponseStream>, ProductOSRequestError> {
        self.client
            .request(request)
            .await
            .map_err(|error| {
                let proxy_failure = super::proxy_connector::proxy_failure_kind(&error);
                let reason = if proxy_failure.is_some() {
                    "proxy_failed"
                } else if events::io_failure_reason(&error) == Some("timeout") {
                    "timeout"
                } else if events::is_tls_error(&error) {
                    "tls_failed"
                } else {
                    events::io_failure_reason(&error).unwrap_or(if error.is_connect() {
                        "connection_failed"
                    } else {
                        "transport_error"
                    })
                };
                events::emit_operation_failed(&self.config.log_trace, "hyper", "request", reason);
                match reason {
                    _ if proxy_failure.is_some() => {
                        ProductOSRequestError::Proxy(proxy_failure.unwrap())
                    }
                    "tls_failed" => ProductOSRequestError::Tls("TLS connection failed".into()),
                    "timeout" => ProductOSRequestError::Timeout("request deadline exceeded".into()),
                    _ if error.is_connect() => ProductOSRequestError::Connection,
                    _ => ProductOSRequestError::Error("request transport failed".into()),
                }
            })
            .map(|response| {
                let (mut parts, incoming) = response.into_parts();
                let trailers = crate::ResponseTrailers::default();
                parts.extensions.insert(trailers.clone());
                hyper::Response::from_parts(parts, tcp_response_stream(incoming, trailers))
            })
    }

    /// Store cookies from each response against the URL that produced it.
    #[cfg(feature = "hyper_cookies")]
    fn store_cookies(&self, response: &hyper::Response<ResponseStream>, url: &url::Url) {
        let headers = response
            .headers()
            .get_all(product_os_http::header::SET_COOKIE);
        self.config
            .cookie_jar
            .store(headers.iter().filter_map(|value| value.to_str().ok()), url);
    }

    /// Execute redirects under the same deadline later used for the response body.
    async fn execute_with_redirects(
        &self,
        request: Request<BodyBytes>,
        timeout: Option<Duration>,
    ) -> Result<(hyper::Response<ResponseStream>, String, Deadline), ProductOSRequestError> {
        let deadline = match timeout {
            Some(duration) => Some(
                tokio::time::Instant::now()
                    .checked_add(duration)
                    .ok_or_else(|| {
                        ProductOSRequestError::Error("timeout configuration out of range".into())
                    })?,
            ),
            None => None,
        };
        let result = if let Some(deadline) = deadline {
            tokio::time::timeout_at(deadline, self.execute_redirects_internal(request))
                .await
                .map_err(|_| {
                    events::emit_operation_failed(
                        &self.config.log_trace,
                        "hyper",
                        "request",
                        "timeout",
                    );
                    deadline_error()
                })?
        } else {
            self.execute_redirects_internal(request).await
        };
        result.map(|(response, url)| (response, url, deadline))
    }

    async fn execute_redirects_internal(
        &self,
        mut request: Request<BodyBytes>,
    ) -> Result<(hyper::Response<ResponseStream>, String), ProductOSRequestError> {
        use product_os_http::header;
        #[cfg(feature = "hyper_compression")]
        if !request.headers().contains_key(header::ACCEPT_ENCODING) {
            request.headers_mut().insert(
                header::ACCEPT_ENCODING,
                product_os_http::HeaderValue::from_static("gzip, br"),
            );
        }
        let limit = match self.config.redirect_policy {
            RedirectPolicy::None => None,
            RedirectPolicy::Limit(n) => Some(n),
            RedirectPolicy::Default => Some(10),
        };
        let mut followed = 0;

        loop {
            let uri = request.uri().clone();
            self.validate_destination(&uri)?;
            let url = url::Url::parse(&uri.to_string())
                .map_err(|_| ProductOSRequestError::InvalidUri("invalid request URL".into()))?;
            if self.config.proxy_configured {
                // Proxy credentials are scoped to the proxy handshake or forwarding hop.
                request.headers_mut().remove(header::PROXY_AUTHORIZATION);
            }
            // Snapshot caller headers before adding per-hop cookies or trace context.
            let headers = request.headers().clone();
            let method = request.method().clone();
            let version = request.version();
            let extensions = request.extensions().clone();
            let replay = request.body().try_clone();

            if self.config.proxy_forward && uri.scheme_str() == Some("http") {
                if let Some(auth) = &self.config.proxy_authorization {
                    request
                        .headers_mut()
                        .insert(header::PROXY_AUTHORIZATION, auth.clone());
                }
            }

            #[cfg(feature = "hyper_cookies")]
            self.apply_cookies(&mut request, &url);

            #[cfg(feature = "distributed-tracing")]
            crate::TracePropagation::apply(
                self.config.trace_propagation.as_ref(),
                request.headers_mut(),
                url.as_str(),
            );
            #[cfg(feature = "http3")]
            let quic = if let Some(transport) = &self.config.http3 {
                transport
                    .prepare(&url)
                    .await
                    .map_err(|error| self.report_http3_error(error))?
            } else {
                None
            };
            #[cfg(feature = "http3")]
            if request.version() == product_os_http::Version::HTTP_3 && quic.is_none() {
                return Err(ProductOSRequestError::Http3(
                    crate::Http3Error::UnsupportedRoute,
                ));
            }
            #[cfg(feature = "http3")]
            if self.config.http3.is_some()
                && matches!(
                    request.version(),
                    product_os_http::Version::HTTP_10 | product_os_http::Version::HTTP_2
                )
                && quic.is_some()
            {
                return Err(ProductOSRequestError::Http3(
                    crate::Http3Error::InvalidRequest,
                ));
            }
            #[allow(unused_mut)]
            let mut response = {
                #[cfg(feature = "http3")]
                if let Some(connection) = quic {
                    self.config
                        .http3
                        .as_ref()
                        .expect("HTTP/3 transport")
                        .send(connection, request)
                        .await
                        .map_err(|error| self.report_http3_error(error))?
                } else {
                    self.send_tcp(request).await?
                }
                #[cfg(not(feature = "http3"))]
                {
                    self.send_tcp(request).await?
                }
            };
            #[cfg(feature = "http3")]
            if let Some(transport) = &self.config.http3 {
                transport.observe(&url, response.status().as_u16(), response.headers());
            }

            if self.config.proxy_forward
                && uri.scheme_str() == Some("http")
                && response.status() == product_os_http::StatusCode::PROXY_AUTHENTICATION_REQUIRED
            {
                return Err(ProductOSRequestError::Proxy(ProxyError::Authentication));
            }

            #[cfg(feature = "hyper_compression")]
            if method == product_os_http::Method::HEAD {
                response.extensions_mut().insert(HeadResponse);
            }

            #[cfg(feature = "hyper_cookies")]
            self.store_cookies(&response, &url);

            let status = response.status().as_u16();
            let is_redirect = matches!(status, 301 | 302 | 303 | 307 | 308);
            let Some(location) = response.headers().get(header::LOCATION) else {
                return Ok((response, uri.to_string()));
            };
            let Some(limit) = limit.filter(|_| is_redirect) else {
                return Ok((response, uri.to_string()));
            };
            if followed >= limit {
                return Err(ProductOSRequestError::Redirect(
                    RedirectError::LimitExceeded,
                ));
            }
            let location = location
                .to_str()
                .map_err(|_| ProductOSRequestError::Redirect(RedirectError::InvalidLocation))?;
            let destination = url
                .join(location)
                .map_err(|_| ProductOSRequestError::Redirect(RedirectError::InvalidLocation))?;
            if !matches!(destination.scheme(), "http" | "https")
                || destination.host_str().is_none()
                || !destination.username().is_empty()
                || destination.password().is_some()
            {
                return Err(ProductOSRequestError::Redirect(
                    RedirectError::InvalidLocation,
                ));
            }
            let next_uri = product_os_http::Uri::from_str(destination.as_str())
                .map_err(|_| ProductOSRequestError::Redirect(RedirectError::InvalidLocation))?;
            self.validate_destination(&next_uri)?;

            let change_to_get = (matches!(status, 301 | 302)
                && method == product_os_http::Method::POST)
                || status == 303;
            let next_method = if change_to_get && method != product_os_http::Method::HEAD {
                product_os_http::Method::GET
            } else {
                method
            };
            let body = if change_to_get {
                BodyBytes::empty()
            } else {
                replay.ok_or_else(|| {
                    ProductOSRequestError::Redirect(RedirectError::BodyNotReplayable)
                })?
            };

            let cross_origin = url.origin() != destination.origin();
            let mut next = Request::new(body);
            *next.uri_mut() = next_uri;
            *next.method_mut() = next_method;
            *next.version_mut() = version;
            if !cross_origin {
                *next.extensions_mut() = extensions;
            }
            for (name, value) in headers.iter() {
                if name == header::HOST {
                    continue;
                }
                if change_to_get
                    && matches!(
                        name.as_str(),
                        "content-length"
                            | "content-type"
                            | "content-encoding"
                            | "content-language"
                            | "content-location"
                            | "transfer-encoding"
                            | "expect"
                    )
                {
                    continue;
                }
                // On an origin change, retain only well-known representation headers.
                // This also protects application-specific credential headers whose
                // sensitivity metadata may have been lost in the high-level API.
                if cross_origin && !crate::validation::redirect_header_allowed(name, value) {
                    continue;
                }
                next.headers_mut().append(name.clone(), value.clone());
            }
            followed += 1;
            request = next;
        }
    }

    #[cfg(feature = "stream_hyper")]
    pub(crate) async fn request_stream_raw_with_timeout(
        &self,
        request: Request<BodyBytes>,
        timeout: Option<Duration>,
    ) -> Result<ProductOSResponse<BodyBytes>, ProductOSRequestError> {
        let operation = async {
            let started = std::time::Instant::now();
            let mut guard = events::RequestOperationGuard::new(
                &self.config.log_trace,
                self.request_backend(),
                "request_stream_raw",
            );
            let result = async {
                let request = self.prepare_raw(request);
                guard.phase("response_wait");
                let (response, url, deadline) =
                    self.execute_with_redirects(request, timeout).await?;
                Ok(self.stream_response(response, url, deadline, "request_stream_raw", started))
            }
            .await;
            guard.finish();
            result
        };
        events::instrument_request(
            &self.config.log_trace,
            self.request_backend(),
            "request_stream_raw",
            operation,
        )
        .await
    }

    #[cfg(feature = "stream_hyper")]
    fn stream_response(
        &self,
        response: hyper::Response<ResponseStream>,
        url: String,
        deadline: Deadline,
        operation: &'static str,
        started: std::time::Instant,
    ) -> ProductOSResponse<BodyBytes> {
        let (mut parts, incoming) = response.into_parts();
        let status = parts.status.as_u16();
        let backend = response_backend(parts.version);
        let stream =
            self.response_body_stream(incoming, &mut parts, deadline, Some(operation), started);
        events::emit_response_summary(
            &self.config.log_trace,
            backend,
            operation,
            status,
            "headers_received",
            started.elapsed(),
            None,
        );
        ProductOSResponse::from_parts(parts, BodyBytes::new_stream(stream), url)
    }

    fn response_body_stream(
        &self,
        incoming: ResponseStream,
        parts: &mut product_os_http::response::Parts,
        deadline: Deadline,
        operation: Option<&'static str>,
        started: std::time::Instant,
    ) -> crate::response_body::ResponseBodyStream {
        let inner = response_stream(incoming, parts);
        #[cfg(feature = "hyper_compression")]
        parts.extensions.remove::<HeadResponse>();
        crate::response_body::ResponseBodyStream::new(
            inner,
            deadline,
            self.config.log_trace.clone(),
            response_backend(parts.version),
            operation,
            parts.status.as_u16(),
            started,
        )
    }

    /// Convert a Hyper response using the same body pipeline as streaming responses.
    async fn convert_response(
        &self,
        response: hyper::Response<ResponseStream>,
        final_url: String,
        deadline: Deadline,
        operation: &'static str,
        started: std::time::Instant,
    ) -> Result<ProductOSResponse<BodyBytes>, ProductOSRequestError> {
        use futures_util::StreamExt;
        let (mut parts, incoming_body) = response.into_parts();
        let backend = response_backend(parts.version);
        let stream = self
            .response_body_stream(incoming_body, &mut parts, deadline, None, started)
            .map(|result| result.map(product_os_http_body::Frame::data));
        let body = http_body_util::StreamBody::new(stream);
        let body_bytes = crate::response_body::collect(
            body,
            self.config.max_buffered_response_bytes,
            body_error,
        )
        .await
        .map_err(|error| {
            events::emit_operation_failed(
                &self.config.log_trace,
                backend,
                "response_body_read",
                if matches!(error, ProductOSRequestError::Timeout(_)) {
                    "timeout"
                } else {
                    "body_read_failed"
                },
            );
            error
        })?;
        let byte_count = body_bytes.len() as u64;
        events::emit_response_summary(
            &self.config.log_trace,
            backend,
            operation,
            parts.status.as_u16(),
            "body_complete",
            started.elapsed(),
            Some(byte_count),
        );
        Ok(ProductOSResponse::from_parts(
            parts,
            BodyBytes::new(body_bytes),
            final_url,
        ))
    }
}

impl ProductOSClient<product_os_http_body::BodyBytes, product_os_http_body::BodyBytes>
    for ProductOSHyperClient
{
    fn build(&mut self, requester: &ProductOSRequester) {
        if self.try_build(requester).is_err() {
            events::emit_configuration_failed(
                &requester.log_trace,
                self.request_backend(),
                "client_build",
                match self.configuration_error {
                    Some(ConfigurationError::InvalidProxy) => "proxy_configuration_failed",
                    Some(ConfigurationError::InvalidHeader) => "invalid_request",
                    _ => "tls_configuration_failed",
                },
            );
        }
    }

    fn new_request(
        &self,
        method: Method,
        url: &str,
    ) -> ProductOSRequest<product_os_http_body::BodyBytes> {
        ProductOSRequest::new(method, url)
    }

    async fn request(
        &self,
        r: ProductOSRequest<product_os_http_body::BodyBytes>,
    ) -> Result<ProductOSResponse<product_os_http_body::BodyBytes>, ProductOSRequestError> {
        let operation = async {
            let started = std::time::Instant::now();
            let mut operation = events::RequestOperationGuard::new(
                &self.config.log_trace,
                self.request_backend(),
                "request",
            );
            let result = async {
                let request = self.build_request_with_body(r)?;
                operation.phase("response_wait");
                let (response, url, deadline) = self
                    .execute_with_redirects(request, self.config.timeout)
                    .await?;
                operation.phase("response_body");
                self.convert_response(response, url, deadline, "request", started)
                    .await
            }
            .await;
            operation.finish();
            result
        };
        events::instrument_request(
            &self.config.log_trace,
            self.request_backend(),
            "request",
            operation,
        )
        .await
    }

    #[cfg(feature = "stream_hyper")]
    async fn request_stream(
        &self,
        r: ProductOSRequest<product_os_http_body::BodyBytes>,
    ) -> Result<ProductOSResponse<product_os_http_body::BodyBytes>, ProductOSRequestError> {
        let operation = async {
            let started = std::time::Instant::now();
            let mut guard = events::RequestOperationGuard::new(
                &self.config.log_trace,
                self.request_backend(),
                "request_stream",
            );
            let result = async {
                let request = self.build_request_with_body(r)?;
                guard.phase("response_wait");
                let (response, url, deadline) = self
                    .execute_with_redirects(request, self.config.timeout)
                    .await?;
                Ok(self.stream_response(response, url, deadline, "request_stream", started))
            }
            .await;
            guard.finish();
            result
        };
        events::instrument_request(
            &self.config.log_trace,
            self.request_backend(),
            "request_stream",
            operation,
        )
        .await
    }

    #[cfg(feature = "stream_hyper")]
    async fn request_stream_raw(
        &self,
        r: Request<BodyBytes>,
    ) -> Result<ProductOSResponse<BodyBytes>, ProductOSRequestError> {
        self.request_stream_raw_with_timeout(r, self.config.timeout)
            .await
    }

    async fn request_simple(
        &self,
        method: Method,
        url: &str,
    ) -> Result<ProductOSResponse<product_os_http_body::BodyBytes>, ProductOSRequestError> {
        let r = ProductOSRequest::<product_os_http_body::BodyBytes>::new(method, url);
        self.request(r).await
    }

    async fn request_raw(
        &self,
        r: Request<product_os_http_body::BodyBytes>,
    ) -> Result<ProductOSResponse<product_os_http_body::BodyBytes>, ProductOSRequestError> {
        let operation = async {
            let started = std::time::Instant::now();
            let mut guard = events::RequestOperationGuard::new(
                &self.config.log_trace,
                self.request_backend(),
                "request_raw",
            );
            let result = async {
                let request = self.prepare_raw(r);
                guard.phase("response_wait");
                let (response, url, deadline) = self
                    .execute_with_redirects(request, self.config.timeout)
                    .await?;
                guard.phase("response_body");
                self.convert_response(response, url, deadline, "request_raw", started)
                    .await
            }
            .await;
            guard.finish();
            result
        };
        events::instrument_request(
            &self.config.log_trace,
            self.request_backend(),
            "request_raw",
            operation,
        )
        .await
    }

    #[cfg(feature = "json")]
    async fn set_body_json(
        &self,
        r: &mut ProductOSRequest<product_os_http_body::BodyBytes>,
        json: serde_json::Value,
    ) {
        let json_string = json.to_string();
        let body = product_os_http_body::BodyBytes::new(bytes::Bytes::from(json_string));
        r.body = Some(body);
        r.add_header("content-type", "application/json", false);
    }

    #[cfg(feature = "form")]
    async fn set_body_form(
        &self,
        r: &mut ProductOSRequest<product_os_http_body::BodyBytes>,
        form: &str,
    ) {
        r.set_form_encoded(form);
    }

    async fn text(
        &self,
        r: ProductOSResponse<product_os_http_body::BodyBytes>,
    ) -> Result<String, ProductOSRequestError> {
        let bytes = self.bytes(r).await?;
        String::from_utf8(bytes.to_vec())
            .map_err(|_| ProductOSRequestError::Decode(crate::DecodeError::Text))
    }

    #[cfg(feature = "json")]
    async fn json(
        &self,
        r: ProductOSResponse<product_os_http_body::BodyBytes>,
    ) -> Result<serde_json::Value, ProductOSRequestError> {
        let bytes = self.bytes(r).await?;
        serde_json::from_slice(&bytes)
            .map_err(|_| ProductOSRequestError::Decode(crate::DecodeError::Json))
    }

    async fn bytes(
        &self,
        r: ProductOSResponse<product_os_http_body::BodyBytes>,
    ) -> Result<bytes::Bytes, ProductOSRequestError> {
        match r.response_async {
            Some(res) => {
                crate::response_body::collect(
                    res.into_body(),
                    self.config.max_buffered_response_bytes,
                    body_error,
                )
                .await
            }
            None => Err(ProductOSRequestError::Error(String::from(
                "No response found",
            ))),
        }
    }

    async fn next_bytes(
        &self,
        r: &mut ProductOSResponse<product_os_http_body::BodyBytes>,
    ) -> Result<Option<bytes::Bytes>, ProductOSRequestError> {
        match r.response_async {
            Some(ref mut res) => {
                // loop to ignore unrecognized frames
                loop {
                    if let Some(res) = res.body_mut().frame().await {
                        let frame = match res {
                            Ok(frame) => frame,
                            Err(e) => return Err(body_error(e)),
                        };
                        if let Ok(buf) = frame.into_data() {
                            return Ok(Some(buf));
                        }
                        // else continue
                    } else {
                        return Ok(None);
                    }
                }
            }
            None => Err(ProductOSRequestError::Error(String::from(
                "No response found",
            ))),
        }
    }

    fn to_stream(
        &self,
        r: ProductOSResponse<product_os_http_body::BodyBytes>,
    ) -> Result<BodyDataStream<BodyBytes>, ProductOSRequestError> {
        match r.response_async {
            Some(res) => Ok(BodyDataStream::new(res.into_body())),
            None => Err(ProductOSRequestError::Error(String::from(
                "No response found",
            ))),
        }
    }
}

impl Default for ProductOSHyperClient {
    fn default() -> Self {
        // Build a default HTTPS connector
        let mut roots = rustls::RootCertStore::empty();

        let native_cert_result = rustls_native_certs::load_native_certs();
        for cert in native_cert_result.certs {
            let _ = roots.add(cert);
        }

        let tls_config = product_os_security::tls_policy::client_config(
            product_os_security::tls_policy::ClientTlsPolicy::Quantum,
            roots,
        )
        .expect("TLS 1.3 is available in the quantum provider");

        let client = build_transport(
            tls_config.clone(),
            tls_config,
            true,
            Duration::from_secs(1),
            None,
            None,
            crate::requester::DEFAULT_MAX_IDLE_PER_HOST,
            Some(crate::requester::DEFAULT_POOL_IDLE_TIMEOUT),
        )
        .expect("direct connector configuration is valid");

        Self {
            client,
            config: Arc::new(ClientConfig::default()),
            configuration_error: None,
        }
    }
}

#[cfg(test)]
mod raw_request_tests {
    use super::*;

    #[test]
    fn direct_configuration_and_failed_rebuild_are_fail_closed() {
        let requester = ProductOSRequester::new();
        let mut client = ProductOSHyperClient::try_from_requester(&requester).unwrap();
        let http = "http://example.com/".parse().unwrap();
        assert!(matches!(
            client.validate_destination(&http),
            Err(ProductOSRequestError::HttpsRequired)
        ));

        let mut invalid = ProductOSRequester::new();
        invalid.add_header("invalid\nheader", "value", false);
        assert!(ProductOSHyperClient::try_from_requester(&invalid).is_err());
        assert!(client.try_build(&invalid).is_err());
        let https = "https://example.com/".parse().unwrap();
        assert!(matches!(
            client.validate_destination(&https),
            Err(ProductOSRequestError::Configuration(
                ConfigurationError::InvalidHeader
            ))
        ));
    }

    #[test]
    fn preparation_preserves_extensions_and_explicit_headers() {
        let mut config = ProductOSRequester::new();
        config.add_header("x-default", "default", false);
        let mut client = ProductOSHyperClient::new();
        client.try_build(&config).unwrap();
        let mut request = Request::builder()
            .method("PROPFIND")
            .uri("https://example.com/?x=1&x=2")
            .version(product_os_http::Version::HTTP_10)
            .header("x-default", "explicit")
            .header("x-multi", "one")
            .header("x-multi", "two")
            .body(BodyBytes::empty())
            .unwrap();
        request.extensions_mut().insert(42_u64);
        let request = client.prepare_raw(request);
        assert_eq!(request.extensions().get::<u64>(), Some(&42));
        assert_eq!(request.method().as_str(), "PROPFIND");
        assert_eq!(request.version(), product_os_http::Version::HTTP_10);
        assert_eq!(request.headers()["x-default"], "explicit");
        assert_eq!(request.headers().get_all("x-multi").iter().count(), 2);
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use alloc::vec;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[tokio::test]
    #[ignore = "requires permission to bind a loopback TCP listener"]
    async fn timeout_and_tls_failures_keep_typed_causes() {
        let mut client = ProductOSHyperClient::default();
        let mut requester = ProductOSRequester::new();
        requester.force_secure(false);
        client.try_build(&requester).unwrap();
        Arc::make_mut(&mut client.config).timeout = Some(Duration::from_millis(50));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            let (_socket, _) = listener.accept().unwrap();
            std::thread::sleep(Duration::from_millis(250));
        });
        let result = client
            .request_simple(Method::GET, &format!("http://{address}/"))
            .await;
        worker.join().unwrap();
        assert!(matches!(result, Err(ProductOSRequestError::Timeout(_))));

        Arc::make_mut(&mut client.config).timeout = Some(Duration::from_secs(2));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut header = [0; 5];
            socket.read_exact(&mut header).unwrap();
            let mut hello = vec![0; u16::from_be_bytes([header[3], header[4]]) as usize];
            socket.read_exact(&mut hello).unwrap();
            socket
                .write_all(b"\x16\x03\x03\x00\x05\xff\x00\x00\x01\x00")
                .unwrap();
            std::thread::sleep(Duration::from_millis(100));
        });
        let result = client
            .request_simple(Method::GET, &format!("https://{address}/"))
            .await;
        worker.join().unwrap();
        assert!(matches!(result, Err(ProductOSRequestError::Tls(_))));
    }
}

#[cfg(all(test, feature = "stream_hyper"))]
mod stream_tests {
    use super::*;
    use alloc::vec::Vec;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{mpsc, Mutex};

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    let value = match field.value {
                        FieldValue::Code(value) => value.to_string(),
                        FieldValue::Count(value) | FieldValue::DurationMs(value) => {
                            value.to_string()
                        }
                        FieldValue::StatusCode(value) => value.to_string(),
                        FieldValue::Explanation(value) => value.as_str().to_string(),
                        FieldValue::CodeLocation(value) => {
                            format!("{}:{}:{}", value.component(), value.path(), value.line())
                        }
                        _ => panic!("unexpected stream field"),
                    };
                    (field.key.to_string(), value)
                })
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().to_string(), fields));
            Ok(())
        }
    }

    #[tokio::test]
    #[ignore = "requires permission to bind a loopback TCP listener"]
    async fn hyper_stream_returns_at_headers_and_reports_completion_drop_and_failure() {
        let capture = Box::leak(Box::new(Capture::default()));
        let mut client = ProductOSHyperClient::default();
        let mut requester = ProductOSRequester::new();
        requester.force_secure(false);
        client.try_build(&requester).unwrap();
        client.set_log_trace(LogTrace::from_static(capture));
        for outcome in ["completed", "closed", "failed"] {
            capture.0.lock().unwrap().clear();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let (release, wait) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = [0; 4096];
                assert!(socket.read(&mut request).unwrap() > 0);
                socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nx",
                    )
                    .unwrap();
                if wait.recv_timeout(Duration::from_secs(3)).is_ok() && outcome != "failed" {
                    let _ = socket.write_all(b"yz");
                }
            });
            let url = format!("http://{address}/?token=PRIVATE_SECRET");
            let response = client
                .request_stream(ProductOSRequest::new(Method::GET, &url))
                .await
                .unwrap();
            assert_eq!(
                capture.0.lock().unwrap().len(),
                1,
                "headers must return before the body completes"
            );
            if outcome == "closed" {
                drop(response);
                let _ = release.send(());
            } else {
                release.send(()).unwrap();
                let body = client.bytes(response).await;
                if outcome == "completed" {
                    assert_eq!(body.unwrap(), Bytes::from_static(b"xyz"));
                } else {
                    assert!(body.is_err());
                }
            }
            worker.join().unwrap();
            let records = capture.0.lock().unwrap();
            assert_eq!(records.len(), 2);
            assert_eq!(records[1].0, format!("product_os.request.stream.{outcome}"));
            assert!(!format!("{records:?}").contains("PRIVATE_SECRET"));
        }
    }
}
