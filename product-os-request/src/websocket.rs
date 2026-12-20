//! Optional WebSocket client. Connections use the requester's transport
//! policies and Product OS TLS providers. Redirects are returned as errors.

use crate::client::proxy_connector::{proxy_failure_kind, RouteConnector};
use crate::protocol::ProxyEndpoint;
use crate::{ConfigurationError, ProductOSRequestError, ProductOSRequester, ProxyError};
use futures_util::{SinkExt, StreamExt};
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::{client::legacy::connect::HttpConnector, rt::TokioIo};
use product_os_http::{HeaderMap, HeaderValue, Uri};
use std::{borrow::ToOwned, boxed::Box, fmt, string::String, time::Duration, vec::Vec};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::{
    tungstenite::{
        client::IntoClientRequest, error::Error as ProtocolError, protocol::WebSocketConfig,
    },
    WebSocketStream,
};
use tower::ServiceExt;
use url::Url;

pub use tokio_tungstenite::tungstenite::protocol::{frame::CloseFrame, Message};

trait SocketIo: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> SocketIo for T {}
type Socket = WebSocketStream<Box<dyn SocketIo>>;

/// Failures are categorized without including URLs, credentials or header values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebSocketError {
    /// The URL must be an absolute ws or wss URL without credentials or fragments.
    InvalidUrl,
    /// The requester requires WSS.
    SecureRequired,
    /// Invalid client configuration.
    Configuration(ConfigurationError),
    /// Invalid options or subprotocol offers.
    InvalidOptions,
    /// A reserved or invalid handshake header was supplied.
    InvalidHeader,
    /// DNS or transport connection failed.
    Connect,
    /// The TLS handshake or certificate verification failed.
    Tls,
    /// The configured proxy failed.
    Proxy(ProxyError),
    /// The required transport or extended CONNECT is unavailable.
    UnsupportedTransport,
    /// The connection deadline expired.
    ConnectTimeout,
    /// The upgrade deadline expired.
    HandshakeTimeout,
    /// The server returned a non-upgrade HTTP status, including redirects.
    HandshakeStatus(u16),
    /// The server selected an invalid or unrequested subprotocol.
    Subprotocol,
    /// The peer violated the WebSocket protocol or the upgrade was invalid.
    Protocol,
    /// A frame, message or write buffer exceeded its configured limit.
    Capacity,
    /// The underlying stream failed.
    Io,
    /// The connection is closed.
    Closed,
    /// The peer did not complete the close handshake in time.
    CloseTimeout,
}

impl fmt::Display for WebSocketError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WebSocket error: {self:?}")
    }
}

impl std::error::Error for WebSocketError {}

/// Options for one connection. No cookies or trace headers are added by default.
#[derive(Clone)]
pub struct WebSocketOptions {
    /// Additional request headers, such as Authorization or Cookie.
    /// Upgrade headers are reserved for the protocol implementation.
    pub headers: HeaderMap,
    /// Optional Origin header.
    pub origin: Option<String>,
    /// Subprotocols offered in preference order.
    pub subprotocols: Vec<String>,
    /// Maximum incoming message size in bytes.
    pub max_message_size: usize,
    /// Maximum incoming frame payload size in bytes.
    pub max_frame_size: usize,
    /// Target write buffer size in bytes.
    pub write_buffer_size: usize,
    /// Maximum write buffer size in bytes.
    pub max_write_buffer_size: usize,
    /// Deadline for the HTTP upgrade after connecting.
    pub handshake_timeout: Duration,
    /// Deadline for completing a close handshake.
    pub close_timeout: Duration,
    /// Send a ping during an idle receive after this interval.
    /// Heartbeats run only while `recv` is being polled.
    pub heartbeat: Option<Duration>,
    /// Optional exact HTTPS origin allowlist for active trace context.
    #[cfg(feature = "distributed-tracing")]
    pub trace_propagation: Option<crate::TracePropagation>,
}

impl Default for WebSocketOptions {
    fn default() -> Self {
        Self {
            headers: HeaderMap::new(),
            origin: None,
            subprotocols: Vec::new(),
            max_message_size: 64 << 20,
            max_frame_size: 16 << 20,
            write_buffer_size: 128 << 10,
            max_write_buffer_size: 128 << 20,
            handshake_timeout: Duration::from_secs(10),
            close_timeout: Duration::from_secs(5),
            heartbeat: None,
            #[cfg(feature = "distributed-tracing")]
            trace_propagation: None,
        }
    }
}

/// Successful upgrade metadata. Headers may contain sensitive values.
pub struct HandshakeMetadata {
    /// Negotiated HTTP version used to establish the socket.
    pub http_version: product_os_http::Version,
    /// The server's response headers.
    pub headers: HeaderMap,
    /// The subprotocol selected by the server, if any.
    pub subprotocol: Option<String>,
    /// Negotiated destination TLS parameters for WSS.
    pub tls_info: Option<crate::TlsInfo>,
}

/// A single owner of the duplex connection. Operations require mutable access.
/// Dropping it closes the transport immediately. Use `close` for a graceful
/// handshake. Reconnection and replay are caller policy.
pub struct WebSocket {
    socket: Option<Socket>,
    heartbeat: Option<Duration>,
    close_timeout: Duration,
    max_message_size: usize,
}

fn protocol_error(error: ProtocolError) -> WebSocketError {
    match error {
        ProtocolError::Protocol(
            tokio_tungstenite::tungstenite::error::ProtocolError::SecWebSocketSubProtocolError(_),
        ) => WebSocketError::Subprotocol,
        ProtocolError::ConnectionClosed | ProtocolError::AlreadyClosed => WebSocketError::Closed,
        ProtocolError::Io(_) => WebSocketError::Io,
        ProtocolError::Tls(_) => WebSocketError::Tls,
        ProtocolError::Capacity(_) | ProtocolError::WriteBufferFull(_) => WebSocketError::Capacity,
        ProtocolError::Http(response) => {
            WebSocketError::HandshakeStatus(response.status().as_u16())
        }
        _ => WebSocketError::Protocol,
    }
}

fn valid_duration(value: Duration) -> bool {
    !value.is_zero() && std::time::Instant::now().checked_add(value).is_some()
}

/// Connect using the requester's secure-only, TLS, DNS, proxy and connect
/// timeout settings. HTTP/3 is opt-in through the requester's transport policy.
/// Redirects are never
/// followed, so credentials and trace context cannot cross an origin boundary.
/// Cookies must be supplied explicitly in the handshake headers.
pub async fn connect_websocket(
    destination: &str,
    requester: &ProductOSRequester,
    options: WebSocketOptions,
) -> Result<(WebSocket, HandshakeMetadata), WebSocketError> {
    connect_websocket_with_transport(
        destination,
        requester,
        options,
        #[cfg(feature = "http3")]
        None,
    )
    .await
}

pub(crate) async fn connect_websocket_with_transport(
    destination: &str,
    requester: &ProductOSRequester,
    options: WebSocketOptions,
    #[cfg(feature = "http3")] shared: Option<std::sync::Arc<crate::client::http3::Http3Transport>>,
) -> Result<(WebSocket, HandshakeMetadata), WebSocketError> {
    let url = Url::parse(destination).map_err(|_| WebSocketError::InvalidUrl)?;
    if !matches!(url.scheme(), "ws" | "wss")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(WebSocketError::InvalidUrl);
    }
    if requester.secure && url.scheme() != "wss" {
        return Err(WebSocketError::SecureRequired);
    }
    if requester.header_error.is_some() {
        return Err(WebSocketError::Configuration(
            ConfigurationError::InvalidHeader,
        ));
    }
    if !requester.valid_timeouts() || !valid_duration(requester.connect_timeout) {
        return Err(WebSocketError::Configuration(
            ConfigurationError::InvalidTimeout,
        ));
    }
    if options.max_message_size == 0
        || options.max_frame_size == 0
        || options.max_write_buffer_size <= options.write_buffer_size
        || !valid_duration(options.handshake_timeout)
        || !valid_duration(options.close_timeout)
        || options
            .heartbeat
            .is_some_and(|value| !valid_duration(value))
    {
        return Err(WebSocketError::InvalidOptions);
    }
    let mut request = url
        .as_str()
        .into_client_request()
        .map_err(|_| WebSocketError::InvalidUrl)?;
    let headers = request.headers_mut();
    for (name, value) in requester.headers.iter().chain(options.headers.iter()) {
        let name_str = name.as_str();
        if matches!(
            name_str,
            "host"
                | "connection"
                | "upgrade"
                | "proxy-authorization"
                | "content-length"
                | "transfer-encoding"
        ) || name_str.starts_with("sec-websocket-")
        {
            return Err(WebSocketError::InvalidHeader);
        }
        headers.append(name.clone(), value.clone());
    }
    if let Some(origin) = &options.origin {
        if headers.contains_key("origin") {
            return Err(WebSocketError::InvalidHeader);
        }
        headers.insert(
            "origin",
            HeaderValue::from_str(origin).map_err(|_| WebSocketError::InvalidHeader)?,
        );
    }
    if !options.subprotocols.is_empty() {
        let mut seen = std::collections::HashSet::new();
        if options.subprotocols.iter().any(|value| {
            product_os_http::HeaderName::from_bytes(value.as_bytes()).is_err()
                || !seen.insert(value.as_str())
        }) {
            return Err(WebSocketError::InvalidOptions);
        }
        let value = HeaderValue::from_str(&options.subprotocols.join(", "))
            .map_err(|_| WebSocketError::InvalidOptions)?;
        headers.insert("sec-websocket-protocol", value);
    }
    // Trace context is always removed unless explicitly allowed for this WSS origin.
    for name in ["traceparent", "tracestate", "baggage"] {
        headers.remove(name);
    }
    #[cfg(feature = "distributed-tracing")]
    if url.scheme() == "wss" {
        let mut trace_url = url.clone();
        trace_url
            .set_scheme("https")
            .map_err(|_| WebSocketError::InvalidUrl)?;
        crate::TracePropagation::apply(
            options.trace_propagation.as_ref(),
            headers,
            trace_url.as_str(),
        );
    }

    let tls = crate::tls_config::build_tls_config(requester).map_err(|error| match error {
        ProductOSRequestError::Configuration(kind) => WebSocketError::Configuration(kind),
        _ => WebSocketError::Configuration(ConfigurationError::TlsProvider),
    })?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(options.max_message_size))
        .max_frame_size(Some(options.max_frame_size))
        .write_buffer_size(options.write_buffer_size)
        .max_write_buffer_size(options.max_write_buffer_size);
    #[cfg(feature = "http3")]
    if requester.transport_policy != crate::HttpTransportPolicy::Tcp {
        let mut origin = url.clone();
        origin
            .set_scheme(if url.scheme() == "wss" {
                "https"
            } else {
                "http"
            })
            .map_err(|_| WebSocketError::InvalidUrl)?;
        let transport = match shared {
            Some(transport) => transport,
            None => std::sync::Arc::new(
                crate::client::http3::Http3Transport::new(requester, tls.clone())
                    .map_err(|_| WebSocketError::Configuration(ConfigurationError::TlsProvider))?,
            ),
        };
        let connection = transport
            .prepare(&origin)
            .await
            .map_err(|error| match error {
                ProductOSRequestError::Tls(_) => WebSocketError::Tls,
                ProductOSRequestError::Timeout(_) => WebSocketError::ConnectTimeout,
                ProductOSRequestError::Configuration(kind) => WebSocketError::Configuration(kind),
                ProductOSRequestError::Http3(crate::Http3Error::UnsupportedRoute) => {
                    WebSocketError::UnsupportedTransport
                }
                _ => WebSocketError::Connect,
            })?;
        if let Some(connection) = connection {
            let mut connect = product_os_http::Request::builder()
                .method("CONNECT")
                .uri(origin.as_str())
                .body(())
                .map_err(|_| WebSocketError::InvalidUrl)?;
            *connect.headers_mut() = request.headers().clone();
            for name in ["host", "connection", "upgrade", "sec-websocket-key"] {
                connect.headers_mut().remove(name);
            }
            if let Some((io, response)) = transport
                .websocket(connection, connect, options.handshake_timeout)
                .await?
            {
                let subprotocol = selected_subprotocol(response.headers(), &options)?;
                let metadata = HandshakeMetadata {
                    http_version: product_os_http::Version::HTTP_3,
                    headers: response.into_parts().0.headers,
                    subprotocol,
                    tls_info: Some(crate::TlsInfo {
                        version: rustls::ProtocolVersion::TLSv1_3,
                        key_exchange_group: None,
                    }),
                };
                let socket = WebSocketStream::from_raw_socket(
                    Box::new(io) as Box<dyn SocketIo>,
                    tokio_tungstenite::tungstenite::protocol::Role::Client,
                    Some(config),
                )
                .await;
                return Ok((
                    WebSocket {
                        socket: Some(socket),
                        heartbeat: options.heartbeat,
                        close_timeout: options.close_timeout,
                        max_message_size: options.max_message_size,
                    },
                    metadata,
                ));
            }
        }
    }
    let proxy_tls = crate::tls_config::build_proxy_tls_config(requester, &tls).map_err(
        |error| match error {
            ProductOSRequestError::Configuration(kind) => WebSocketError::Configuration(kind),
            _ => WebSocketError::Configuration(ConfigurationError::TlsProvider),
        },
    )?;
    let proxy = requester
        .proxy
        .as_ref()
        .map(ProxyEndpoint::parse)
        .transpose()
        .map_err(|_| WebSocketError::Configuration(ConfigurationError::InvalidProxy))?;
    let mut http = HttpConnector::new();
    http.enforce_http(false);
    http.set_connect_timeout(Some(requester.connect_timeout));
    let route = RouteConnector::new(
        http,
        proxy_tls,
        proxy.as_ref(),
        requester.dns_pin.as_ref(),
        requester.connect_timeout,
    )
    .map_err(|_| {
        WebSocketError::Configuration(if requester.dns_pin.is_some() {
            ConfigurationError::InvalidDnsPin
        } else {
            ConfigurationError::InvalidProxy
        })
    })?;
    let route = route.tunnel_all();
    let connector = HttpsConnectorBuilder::new()
        .with_tls_config(tls)
        .https_or_http()
        .enable_http1()
        .wrap_connector(route);
    let mut transport_url = url.clone();
    transport_url
        .set_scheme(if url.scheme() == "wss" {
            "https"
        } else {
            "http"
        })
        .map_err(|_| WebSocketError::InvalidUrl)?;
    let uri: Uri = transport_url
        .as_str()
        .parse()
        .map_err(|_| WebSocketError::InvalidUrl)?;
    let stream = timeout(requester.connect_timeout, connector.oneshot(uri))
        .await
        .map_err(|_| WebSocketError::ConnectTimeout)?
        .map_err(|error| {
            if let Some(kind) = proxy_failure_kind(error.as_ref()) {
                WebSocketError::Proxy(kind)
            } else if crate::events::is_tls_error(error.as_ref()) {
                WebSocketError::Tls
            } else {
                WebSocketError::Connect
            }
        })?;
    let tls_info = crate::TlsInfo::from_stream(&stream);
    let (socket, response) = timeout(
        options.handshake_timeout,
        tokio_tungstenite::client_async_with_config(
            request,
            Box::new(TokioIo::new(stream)) as Box<dyn SocketIo>,
            Some(config),
        ),
    )
    .await
    .map_err(|_| WebSocketError::HandshakeTimeout)?
    .map_err(protocol_error)?;
    if response.headers().contains_key("sec-websocket-extensions")
        || response
            .headers()
            .get_all("sec-websocket-accept")
            .iter()
            .count()
            != 1
    {
        return Err(WebSocketError::Protocol);
    }
    let subprotocol = selected_subprotocol(response.headers(), &options)?;
    let metadata = HandshakeMetadata {
        http_version: product_os_http::Version::HTTP_11,
        headers: response.into_parts().0.headers,
        subprotocol,
        tls_info,
    };
    Ok((
        WebSocket {
            socket: Some(socket),
            heartbeat: options.heartbeat,
            close_timeout: options.close_timeout,
            max_message_size: options.max_message_size,
        },
        metadata,
    ))
}

fn selected_subprotocol(
    headers: &HeaderMap,
    options: &WebSocketOptions,
) -> Result<Option<String>, WebSocketError> {
    if headers.contains_key("sec-websocket-extensions") {
        return Err(WebSocketError::Protocol);
    }
    let mut selected = headers.get_all("sec-websocket-protocol").iter();
    let subprotocol = selected
        .next()
        .map(|value| value.to_str().map(str::to_owned))
        .transpose()
        .map_err(|_| WebSocketError::Subprotocol)?;
    if selected.next().is_some()
        || subprotocol
            .as_ref()
            .is_some_and(|value| !options.subprotocols.contains(value))
    {
        return Err(WebSocketError::Subprotocol);
    }
    Ok(subprotocol)
}

impl WebSocket {
    /// Send a message and wait for the underlying sink to flush.
    /// Cancelling an in-progress send may leave the message partially written.
    pub async fn send(&mut self, message: Message) -> Result<(), WebSocketError> {
        if let Message::Close(frame) = message {
            return self.close(frame).await;
        }
        if message.len() > self.max_message_size {
            return Err(WebSocketError::Capacity);
        }
        if matches!(message, Message::Frame(_))
            || matches!(&message, Message::Ping(data) | Message::Pong(data) if data.len() > 125)
        {
            return Err(WebSocketError::Protocol);
        }
        self.socket
            .as_mut()
            .ok_or(WebSocketError::Closed)?
            .send(message)
            .await
            .map_err(protocol_error)
    }

    /// Receive the next message. Protocol-generated pong and close replies are
    /// flushed before returning. A heartbeat is sent when an idle receive expires.
    /// If cancelled while flushing a protocol reply, discard the connection.
    pub async fn recv(&mut self) -> Result<Option<Message>, WebSocketError> {
        let Some(socket) = self.socket.as_mut() else {
            return Ok(None);
        };
        let next = loop {
            if let Some(interval) = self.heartbeat {
                tokio::select! {
                    message = socket.next() => break message,
                    _ = sleep(interval) => {
                        socket.send(Message::Ping(Vec::new().into())).await.map_err(protocol_error)?;
                    }
                }
            } else {
                break socket.next().await;
            }
        };
        match next {
            Some(Ok(message)) => {
                if matches!(message, Message::Close(_)) {
                    let flushed = timeout(self.close_timeout, socket.flush()).await;
                    self.socket.take();
                    match flushed {
                        Ok(Ok(()))
                        | Ok(Err(ProtocolError::ConnectionClosed | ProtocolError::AlreadyClosed)) =>
                            {}
                        Ok(Err(error)) => return Err(protocol_error(error)),
                        Err(_) => return Err(WebSocketError::CloseTimeout),
                    }
                } else if matches!(message, Message::Ping(_)) {
                    socket.flush().await.map_err(protocol_error)?;
                }
                Ok(Some(message))
            }
            Some(Err(ProtocolError::ConnectionClosed | ProtocolError::AlreadyClosed)) | None => {
                self.socket.take();
                Ok(None)
            }
            Some(Err(error)) => {
                self.socket.take();
                Err(protocol_error(error))
            }
        }
    }

    /// Send a close frame and wait for the peer's close reply. The transport
    /// is dropped on completion, timeout or cancellation.
    pub async fn close(&mut self, frame: Option<CloseFrame>) -> Result<(), WebSocketError> {
        let Some(mut socket) = self.socket.take() else {
            return Ok(());
        };
        timeout(self.close_timeout, async {
            socket.send(Message::Close(frame)).await.map_err(protocol_error)?;
            loop {
                match socket.next().await {
                    Some(Ok(Message::Close(_))) => {
                        return match socket.flush().await {
                            Ok(()) | Err(ProtocolError::ConnectionClosed | ProtocolError::AlreadyClosed) => Ok(()),
                            Err(error) => Err(protocol_error(error)),
                        };
                    }
                    Some(Err(ProtocolError::ConnectionClosed | ProtocolError::AlreadyClosed)) | None => return Ok(()),
                    Some(Ok(_)) => {}
                    Some(Err(error)) => return Err(protocol_error(error)),
                }
            }
        }).await.map_err(|_| WebSocketError::CloseTimeout)?
    }
}
