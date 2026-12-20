//! HTTP/3 transport, discovery and connection reuse.
//!
//! Connections are scoped to one origin and one immutable requester configuration.
//! No application data is sent as 0-RTT.

use super::hyper_impl::ResponseStream;
use crate::{
    Http3Error, Http3ProxyMode, HttpTransportPolicy, ProductOSRequestError, ProductOSRequester,
    TlsInfo,
};
use bytes::{Buf, Bytes};
use h3::ConnectionState;
use http_body_util::BodyExt;
use product_os_http::{header, HeaderMap, Request, Response};
use product_os_http_body::{BodyBytes, BodyError};
use std::{
    borrow::ToOwned,
    boxed::Box,
    collections::HashMap,
    format,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    string::{String, ToString},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
    vec,
    vec::Vec,
};
use url::Url;

type Sender = h3::client::SendRequest<h3_quinn::OpenStreams, Bytes>;
type Result<T> = std::result::Result<T, ProductOSRequestError>;
const MAX_RETAINED_CONNECTIONS: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Alternative {
    host: String,
    port: u16,
    expires: Instant,
}

pub(crate) struct Connection {
    sender: Sender,
    _endpoint: quinn::Endpoint,
    connection: quinn::Connection,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.connection.close(0u32.into(), b"client released");
    }
}

struct Pooled {
    connection: Arc<Connection>,
    used: Instant,
}

#[derive(Default)]
struct State {
    alternatives: HashMap<String, Alternative>,
    pool: HashMap<String, Pooled>,
    failed: HashMap<String, Instant>,
}

pub(crate) struct Http3Transport {
    tls: rustls::ClientConfig,
    policy: HttpTransportPolicy,
    endpoints: std::collections::BTreeMap<String, SocketAddr>,
    pin: Option<(String, SocketAddr)>,
    proxy: Option<crate::protocol::ProxyEndpoint>,
    proxy_mode: Http3ProxyMode,
    proxy_tls: rustls::ClientConfig,
    connect_timeout: Duration,
    idle_timeout: Option<Duration>,
    pool_limit: usize,
    state: Mutex<State>,
}

impl Http3Transport {
    pub(crate) fn new(
        requester: &ProductOSRequester,
        mut tls: rustls::ClientConfig,
    ) -> Result<Self> {
        let proxy_tls = crate::tls_config::build_proxy_tls_config(requester, &tls)?;
        let proxy = requester
            .proxy
            .as_ref()
            .map(crate::protocol::ProxyEndpoint::parse)
            .transpose()
            .map_err(|_| {
                ProductOSRequestError::Configuration(crate::ConfigurationError::InvalidProxy)
            })?;
        tls.alpn_protocols = vec![b"h3".to_vec()];
        tls.enable_early_data = false;
        // Validate the exact security configuration before accepting the client.
        quinn::crypto::rustls::QuicClientConfig::try_from(tls.clone()).map_err(|_| {
            ProductOSRequestError::Configuration(crate::ConfigurationError::TlsProvider)
        })?;
        Ok(Self {
            tls,
            policy: requester.transport_policy,
            endpoints: requester.http3_endpoints.clone(),
            pin: requester.dns_pin.clone(),
            proxy,
            proxy_mode: requester.http3_proxy_mode.clone(),
            proxy_tls,
            connect_timeout: requester.connect_timeout,
            idle_timeout: requester.pool_idle_timeout,
            pool_limit: requester.max_idle_per_host,
            state: Mutex::new(State::default()),
        })
    }

    /// Learn only from authenticated HTTPS responses. The origin remains the TLS identity.
    pub(crate) fn observe(&self, url: &Url, status: u16, headers: &HeaderMap) {
        if self.policy != HttpTransportPolicy::Http3Preferred || url.scheme() != "https" {
            return;
        }
        let origin = url.origin().ascii_serialization();
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if status == 421 {
            state.alternatives.remove(&origin);
            return;
        }
        let age = headers
            .get(header::AGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        for value in headers.get_all("alt-svc") {
            let Ok(value) = value.to_str() else { continue };
            if value.trim().eq_ignore_ascii_case("clear") {
                state.alternatives.remove(&origin);
                return;
            }
            for item in split_quoted(value, ',') {
                if let Some((host, port, max_age)) = parse_alt_svc(item, url) {
                    if max_age <= age {
                        state.alternatives.remove(&origin);
                        return;
                    }
                    let Some(expires) = Instant::now()
                        .checked_add(Duration::from_secs((max_age - age).min(86_400)))
                    else {
                        continue;
                    };
                    if state.alternatives.len() >= 256 && !state.alternatives.contains_key(&origin)
                    {
                        if let Some(old) = state.alternatives.keys().next().cloned() {
                            state.alternatives.remove(&old);
                        }
                    }
                    state.alternatives.insert(
                        origin,
                        Alternative {
                            host,
                            port,
                            expires,
                        },
                    );
                    return;
                }
            }
        }
    }

    fn mark_failed(&self, origin: &str) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.failed.len() >= 256 && !state.failed.contains_key(origin) {
            if let Some(old) = state.failed.keys().next().cloned() {
                state.failed.remove(&old);
            }
        }
        if let Some(until) = Instant::now().checked_add(Duration::from_secs(30)) {
            state.failed.insert(origin.to_owned(), until);
        }
    }

    /// Establish a connection before consuming the request. None permits TCP fallback.
    pub(crate) async fn prepare(&self, url: &Url) -> Result<Option<Arc<Connection>>> {
        if self.policy == HttpTransportPolicy::Tcp {
            return Ok(None);
        }
        let required = self.policy == HttpTransportPolicy::Http3Required;
        let proxy_supported = match (&self.proxy, &self.proxy_mode) {
            (None, _) => true,
            (Some(p), Http3ProxyMode::Socks5Udp) => p.protocol == crate::Protocol::SOCKS5,
            (Some(p), Http3ProxyMode::ConnectUdp { .. }) => p.protocol == crate::Protocol::HTTPS,
            _ => false,
        };
        if url.scheme() != "https" || !proxy_supported {
            return if required {
                Err(ProductOSRequestError::Http3(Http3Error::UnsupportedRoute))
            } else {
                Ok(None)
            };
        }
        let origin = url.origin().ascii_serialization();
        let origin_host = match url.host() {
            Some(url::Host::Domain(host)) => host.to_owned(),
            Some(url::Host::Ipv4(host)) => host.to_string(),
            Some(url::Host::Ipv6(host)) => host.to_string(),
            None => return Err(ProductOSRequestError::Http3(Http3Error::InvalidRequest)),
        };
        let origin_port = url
            .port_or_known_default()
            .ok_or(ProductOSRequestError::Http3(Http3Error::InvalidRequest))?;
        let now = Instant::now();
        if !required
            && self
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .failed
                .get(&origin)
                .is_some_and(|until| *until > now)
        {
            return Ok(None);
        }
        let configured = self.endpoints.get(&origin).copied();
        let alternative = if configured.is_none() && !required {
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .alternatives
                .get(&origin)
                .filter(|a| a.expires > now)
                .cloned()
        } else {
            None
        };
        if !required && configured.is_none() && alternative.is_none() {
            return Ok(None);
        }
        let (host, port) = if let Some(addr) = configured {
            (addr.ip().to_string(), addr.port())
        } else if let Some(alt) = alternative {
            (alt.host, alt.port)
        } else {
            (origin_host.clone(), origin_port)
        };
        if let Some((pin_host, pin_addr)) = &self.pin {
            // A pin applies to the origin and exact address. Advertisements cannot bypass it.
            if !pin_host.eq_ignore_ascii_case(&origin_host)
                || pin_addr.port() != origin_port
                || (configured.is_some() && configured != Some(*pin_addr))
                || (configured.is_none()
                    && (!host.eq_ignore_ascii_case(&origin_host) || port != origin_port))
            {
                return Err(ProductOSRequestError::Configuration(
                    crate::ConfigurationError::InvalidDnsPin,
                ));
            }
        }
        let cache_key = format!("{origin}|{host}|{port}");
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.pool.retain(|_, entry| {
                entry.connection.connection.close_reason().is_none()
                    && !entry.connection.sender.is_closing()
                    && self
                        .idle_timeout
                        .is_none_or(|limit| now.duration_since(entry.used) < limit)
            });
            if let Some(entry) = state.pool.get_mut(&cache_key) {
                entry.used = now;
                return Ok(Some(entry.connection.clone()));
            }
        }
        let pin = self.pin.as_ref().map(|(_, addr)| *addr);
        let result = tokio::time::timeout(
            self.connect_timeout,
            self.connect(&host, port, &origin_host, pin),
        )
        .await;
        let connection = match result {
            Ok(Ok(connection)) => Arc::new(connection),
            Ok(Err((error, fallback))) => {
                if !required && fallback {
                    self.mark_failed(&origin);
                    return Ok(None);
                }
                return Err(error);
            }
            Err(_) if !required => {
                self.mark_failed(&origin);
                return Ok(None);
            }
            Err(_) => {
                return Err(ProductOSRequestError::Timeout(
                    "HTTP/3 connection deadline exceeded".into(),
                ))
            }
        };
        if self.pool_limit > 0 {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !state.pool.contains_key(&cache_key) {
                let origin_prefix = format!("{origin}|");
                let origin_count = state
                    .pool
                    .iter()
                    .filter(|(key, _)| key.starts_with(&origin_prefix))
                    .count();
                if origin_count >= self.pool_limit {
                    if let Some(old) = state
                        .pool
                        .iter()
                        .filter(|(key, _)| key.starts_with(&origin_prefix))
                        .min_by_key(|(_, p)| p.used)
                        .map(|(key, _)| key.clone())
                    {
                        state.pool.remove(&old);
                    }
                }
                // Keep a fixed global ceiling as well as the configured per-origin limit.
                if state.pool.len() >= MAX_RETAINED_CONNECTIONS {
                    if let Some(old) = state
                        .pool
                        .iter()
                        .min_by_key(|(_, p)| p.used)
                        .map(|(key, _)| key.clone())
                    {
                        state.pool.remove(&old);
                    }
                }
            }
            state.pool.insert(
                cache_key,
                Pooled {
                    connection: connection.clone(),
                    used: Instant::now(),
                },
            );
        }
        Ok(Some(connection))
    }

    async fn connect(
        &self,
        host: &str,
        port: u16,
        server_name: &str,
        pin: Option<SocketAddr>,
    ) -> std::result::Result<Connection, (ProductOSRequestError, bool)> {
        if let Some(proxy) = &self.proxy {
            let (endpoint, addr) = super::http3_proxy::tunnel(
                proxy,
                &self.proxy_mode,
                self.proxy_tls.clone(),
                host,
                port,
            )
            .await
            .map_err(|error| {
                let fallback = matches!(
                    error,
                    ProductOSRequestError::Proxy(
                        crate::ProxyError::Connection | crate::ProxyError::Negotiation
                    )
                );
                (error, fallback)
            })?;
            return self.establish(endpoint, addr, server_name).await;
        }
        let addresses: Vec<_> = match pin {
            Some(addr) => vec![addr],
            None => tokio::net::lookup_host((host, port))
                .await
                .map_err(|_| (ProductOSRequestError::Connection, true))?
                .collect(),
        };
        use futures_util::{stream::FuturesUnordered, StreamExt};
        let mut attempts = FuturesUnordered::new();
        for (index, addr) in addresses.into_iter().take(8).enumerate() {
            attempts.push(async move {
                if index != 0 {
                    tokio::time::sleep(Duration::from_millis(50 * index as u64)).await;
                }
                let bind = match addr.ip() {
                    IpAddr::V4(_) => SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
                    IpAddr::V6(_) => SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0),
                };
                let endpoint = quinn::Endpoint::client(bind)
                    .map_err(|_| (ProductOSRequestError::Connection, true))?;
                self.establish(endpoint, addr, server_name).await
            });
        }
        while let Some(result) = attempts.next().await {
            match result {
                Ok(connection) => return Ok(connection),
                Err((error, false)) => return Err((error, false)),
                Err((_, true)) => {}
            }
        }
        Err((ProductOSRequestError::Connection, true))
    }

    async fn establish(
        &self,
        mut endpoint: quinn::Endpoint,
        addr: SocketAddr,
        server_name: &str,
    ) -> std::result::Result<Connection, (ProductOSRequestError, bool)> {
        let crypto = Arc::new(
            quinn::crypto::rustls::QuicClientConfig::try_from(self.tls.clone()).map_err(|_| {
                (
                    ProductOSRequestError::Configuration(crate::ConfigurationError::TlsProvider),
                    false,
                )
            })?,
        );
        let mut config = quinn::ClientConfig::new(crypto.clone());
        let mut transport = quinn::TransportConfig::default();
        transport.max_concurrent_bidi_streams(128u32.into());
        transport.max_concurrent_uni_streams(16u32.into());
        config.transport_config(Arc::new(transport));
        endpoint.set_default_client_config(config);
        let connecting = endpoint
            .connect(addr, server_name)
            .map_err(|_| (ProductOSRequestError::Connection, true))?;
        let connection = match connecting.await {
            Ok(connection) => connection,
            Err(error) => {
                let code = match &error {
                    quinn::ConnectionError::TransportError(e) => Some(u64::from(e.code)),
                    quinn::ConnectionError::ConnectionClosed(e) => Some(u64::from(e.error_code)),
                    _ => None,
                };
                if let Some(code) = code {
                    if (0x100..=0x1ff).contains(&code) && code != 0x178 {
                        return Err((
                            ProductOSRequestError::Tls("HTTP/3 TLS handshake failed".into()),
                            false,
                        ));
                    }
                }
                return Err((ProductOSRequestError::Connection, true));
            }
        };
        let protocol = connection
            .handshake_data()
            .and_then(|d| d.downcast::<quinn::crypto::rustls::HandshakeData>().ok())
            .and_then(|d| d.protocol);
        if protocol.as_deref() != Some(b"h3") {
            return Err((
                ProductOSRequestError::Tls("HTTP/3 ALPN negotiation failed".into()),
                false,
            ));
        }
        let mut builder = h3::client::builder();
        builder
            .max_field_section_size(64 * 1024)
            .enable_extended_connect(true);
        let (mut driver, sender) = builder
            .build(h3_quinn::Connection::new(connection.clone()))
            .await
            .map_err(|_| (ProductOSRequestError::Http3(Http3Error::Protocol), false))?;
        tokio::spawn(async move {
            let _ = driver.wait_idle().await;
        });
        Ok(Connection {
            sender,
            _endpoint: endpoint,
            connection,
        })
    }

    /// Once headers are sent, errors are returned to the caller without transport retry.
    pub(crate) async fn send(
        &self,
        connection: Arc<Connection>,
        request: Request<BodyBytes>,
    ) -> Result<Response<ResponseStream>> {
        let (parts, mut body) = request.into_parts();
        for name in [
            "connection",
            "proxy-connection",
            "keep-alive",
            "transfer-encoding",
            "upgrade",
        ] {
            if parts.headers.contains_key(name) {
                return Err(ProductOSRequestError::Http3(Http3Error::InvalidRequest));
            }
        }
        if parts
            .headers
            .get_all(header::TE)
            .iter()
            .any(|v| !v.as_bytes().eq_ignore_ascii_case(b"trailers"))
        {
            return Err(ProductOSRequestError::Http3(Http3Error::InvalidRequest));
        }
        let expected = content_length(&parts.headers)?;
        let head = parts.method == product_os_http::Method::HEAD;
        let request = Request::from_parts(parts, ());
        let mut sender = connection.sender.clone();
        let stream = sender
            .send_request(request)
            .await
            .map_err(|_| ProductOSRequestError::Http3(Http3Error::Protocol))?;
        let (send, mut recv) = stream.split();
        let upload = tokio::spawn(async move {
            let mut send = SendGuard {
                stream: send,
                finished: false,
            };
            let mut count = 0u64;
            while let Some(frame) = body.frame().await {
                let frame = frame.map_err(|_| ())?;
                match frame.into_data() {
                    Ok(data) => {
                        count = count.checked_add(data.len() as u64).ok_or(())?;
                        if expected.is_some_and(|n| count > n) {
                            return Err(());
                        }
                        send.stream.send_data(data).await.map_err(|_| ())?;
                    }
                    Err(frame) => {
                        if let Ok(trailers) = frame.into_trailers() {
                            send.stream.send_trailers(trailers).await.map_err(|_| ())?;
                        }
                    }
                }
            }
            if expected.is_some_and(|n| count != n) {
                return Err(());
            }
            send.stream.finish().await.map_err(|_| ())?;
            send.finished = true;
            Ok(())
        });
        let mut upload = AbortUpload(upload);
        let mut upload_completed = false;
        let response = loop {
            let response = tokio::select! {
                biased;
                response = recv.recv_response() => response
                    .map_err(|_| ProductOSRequestError::Http3(Http3Error::Protocol))?,
                result = &mut upload.0, if !upload_completed => {
                    if !matches!(result, Ok(Ok(()))) {
                        return Err(ProductOSRequestError::Http3(Http3Error::Protocol));
                    }
                    upload_completed = true;
                    continue;
                }
            };
            if response.status().as_u16() == 101 {
                return Err(ProductOSRequestError::Http3(Http3Error::Protocol));
            }
            if !response.status().is_informational() {
                break response;
            }
        };
        let no_body = head || matches!(response.status().as_u16(), 204 | 304);
        let response_length = if no_body {
            Some(0)
        } else {
            content_length(response.headers())?
        };
        let (mut parts, _) = response.into_parts();
        parts.extensions.insert(TlsInfo {
            version: rustls::ProtocolVersion::TLSv1_3,
            key_exchange_group: None,
        });
        let trailers = crate::ResponseTrailers::default();
        parts.extensions.insert(trailers.clone());
        let state = ReadState {
            recv,
            _connection: connection,
            upload,
            done: false,
            upload_completed,
            expected: response_length,
            received: 0,
            trailers,
        };
        let stream = futures_util::stream::unfold(state, |mut state| async move {
            if state.done {
                return None;
            }
            let item = tokio::select! {
                biased;
                result = &mut state.upload.0, if !state.upload_completed => {
                    match result {
                        Ok(Ok(())) => state.upload_completed = true,
                        _ => {
                            state.done = true;
                            return Some((Err(BodyError::Network("HTTP/3 upload failed".into())), state));
                        }
                    }
                    state.recv.recv_data().await
                }
                result = state.recv.recv_data() => result,
            };
            match item {
                Ok(Some(mut data)) => {
                    let len = data.remaining();
                    state.received = state.received.saturating_add(len as u64);
                    if state.expected.is_some_and(|n| state.received > n) {
                        state.done = true;
                        return Some((
                            Err(BodyError::Network("HTTP/3 response length mismatch".into())),
                            state,
                        ));
                    }
                    Some((Ok(data.copy_to_bytes(len)), state))
                }
                Ok(None) => {
                    state.done = true;
                    if state.expected.is_some_and(|n| state.received != n) {
                        return Some((
                            Err(BodyError::Network("HTTP/3 response length mismatch".into())),
                            state,
                        ));
                    }
                    match state.recv.recv_trailers().await {
                        Ok(trailers) => {
                            state.trailers.complete(trailers);
                            None
                        }
                        Err(_) => Some((
                            Err(BodyError::Network("HTTP/3 trailers failed".into())),
                            state,
                        )),
                    }
                }
                Err(_) => {
                    state.done = true;
                    Some((
                        Err(BodyError::Network("HTTP/3 response read failed".into())),
                        state,
                    ))
                }
            }
        });
        Ok(Response::from_parts(
            parts,
            Box::pin(stream) as ResponseStream,
        ))
    }
}

struct AbortUpload(tokio::task::JoinHandle<std::result::Result<(), ()>>);
impl Drop for AbortUpload {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct SendGuard {
    stream: h3::client::RequestStream<h3_quinn::SendStream<Bytes>, Bytes>,
    finished: bool,
}

impl Drop for SendGuard {
    fn drop(&mut self) {
        if !self.finished {
            self.stream
                .stop_stream(h3::error::Code::H3_REQUEST_CANCELLED);
        }
    }
}

struct ReadState {
    recv: h3::client::RequestStream<h3_quinn::RecvStream, Bytes>,
    _connection: Arc<Connection>,
    upload: AbortUpload,
    done: bool,
    upload_completed: bool,
    expected: Option<u64>,
    received: u64,
    trailers: crate::ResponseTrailers,
}

impl Drop for ReadState {
    fn drop(&mut self) {
        if !self.done {
            self.recv
                .stop_sending(h3::error::Code::H3_REQUEST_CANCELLED);
        }
    }
}

fn content_length(headers: &HeaderMap) -> Result<Option<u64>> {
    let mut length = None;
    for value in headers.get_all(header::CONTENT_LENGTH) {
        let n = value
            .to_str()
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or(ProductOSRequestError::Http3(Http3Error::InvalidRequest))?;
        if length.is_some_and(|old| old != n) {
            return Err(ProductOSRequestError::Http3(Http3Error::InvalidRequest));
        }
        length = Some(n);
    }
    Ok(length)
}

fn split_quoted(value: &str, separator: char) -> Vec<&str> {
    let mut quoted = false;
    let mut escaped = false;
    let mut start = 0;
    let mut parts = Vec::new();
    for (index, ch) in value.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if quoted && ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            quoted = !quoted;
        }
        if ch == separator && !quoted {
            parts.push(value[start..index].trim());
            start = index + ch.len_utf8();
        }
    }
    if !quoted && !escaped {
        parts.push(value[start..].trim());
    }
    parts
}

fn parse_alt_svc(value: &str, origin: &Url) -> Option<(String, u16, u64)> {
    let parts = split_quoted(value, ';');
    let (protocol, authority) = parts.first()?.split_once('=')?;
    if protocol.trim() != "h3" {
        return None;
    }
    let authority = authority.trim().strip_prefix('"')?.strip_suffix('"')?;
    if authority.contains(['/', '@', '?', '#', '\\']) {
        return None;
    }
    let authority = if authority.starts_with(':') {
        let host = origin.host_str()?;
        format!("{host}{authority}")
    } else {
        authority.to_owned()
    };
    let alt = Url::parse(&format!("https://{authority}/")).ok()?;
    let port = alt.port().or_else(|| {
        // URL normalizes the default HTTPS port away.
        authority
            .rsplit_once(':')
            .and_then(|(_, port)| port.parse().ok())
    })?;
    if port == 0 {
        return None;
    }
    let host = match alt.host()? {
        url::Host::Domain(h) => h.to_owned(),
        url::Host::Ipv4(h) => h.to_string(),
        url::Host::Ipv6(h) => h.to_string(),
    };
    let mut age = 86_400;
    for parameter in parts.iter().skip(1) {
        if let Some((name, val)) = parameter.split_once('=') {
            if name.trim().eq_ignore_ascii_case("ma") {
                age = val.trim().trim_matches('"').parse().ok()?;
            }
        }
    }
    Some((host, port, age))
}

#[cfg(feature = "websocket")]
impl Http3Transport {
    /// Open an extended CONNECT stream. A missing setting permits fallback only
    /// before the CONNECT request is sent.
    pub(crate) async fn websocket(
        &self,
        connection: Arc<Connection>,
        mut request: Request<()>,
        handshake_timeout: Duration,
    ) -> std::result::Result<Option<(WebSocketIo, Response<()>)>, crate::websocket::WebSocketError>
    {
        use crate::websocket::WebSocketError as Error;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let mut sender = connection.sender.clone();
        // The h3 0.0.9 API exposes the setting value but has no readiness
        // notification. A false value is safe to treat as unavailable at timeout.
        let supported = tokio::time::timeout(handshake_timeout, async {
            loop {
                if sender.is_closing() {
                    return false;
                }
                if sender.settings().enable_extended_connect() {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or(false);
        if !supported {
            return if self.policy == HttpTransportPolicy::Http3Preferred {
                Ok(None)
            } else {
                Err(Error::UnsupportedTransport)
            };
        }
        request
            .extensions_mut()
            .insert(h3::ext::Protocol::WEBSOCKET);
        let mut stream = tokio::time::timeout(handshake_timeout, sender.send_request(request))
            .await
            .map_err(|_| Error::HandshakeTimeout)?
            .map_err(|_| Error::Protocol)?;
        let response = tokio::time::timeout(handshake_timeout, async {
            loop {
                let response = stream.recv_response().await.map_err(|_| Error::Protocol)?;
                if response.status().as_u16() == 101 {
                    return Err(Error::Protocol);
                }
                if !response.status().is_informational() {
                    return Ok(response);
                }
            }
        })
        .await
        .map_err(|_| Error::HandshakeTimeout)??;
        if !response.status().is_success() {
            return Err(Error::HandshakeStatus(response.status().as_u16()));
        }
        let (mut send, mut recv) = stream.split();
        // Bounded duplex buffer provides backpressure to both WebSocket framing
        // and QUIC flow control. The bridge owns the connection until it stops.
        let (io, bridge) = tokio::io::duplex(64 * 1024);
        let task = tokio::spawn(async move {
            let _connection = connection;
            let (mut reader, mut writer) = tokio::io::split(bridge);
            let upload = async {
                let mut buf = vec![0; 16 * 1024];
                loop {
                    let n = reader.read(&mut buf).await.map_err(|_| ())?;
                    if n == 0 {
                        break;
                    }
                    send.send_data(Bytes::copy_from_slice(&buf[..n]))
                        .await
                        .map_err(|_| ())?;
                }
                send.finish().await.map_err(|_| ())
            };
            let download = async {
                while let Some(mut data) = recv.recv_data().await.map_err(|_| ())? {
                    while data.has_remaining() {
                        let chunk = data.chunk();
                        let len = chunk.len();
                        writer.write_all(chunk).await.map_err(|_| ())?;
                        data.advance(len);
                    }
                }
                writer.shutdown().await.map_err(|_| ())
            };
            tokio::pin!(upload, download);
            tokio::select! {
                _ = &mut download => {},
                result = &mut upload => {
                    if result.is_ok() { let _ = download.await; }
                }
            }
        });
        Ok(Some((WebSocketIo { io, task }, response)))
    }
}

#[cfg(feature = "websocket")]
pub(crate) struct WebSocketIo {
    io: tokio::io::DuplexStream,
    task: tokio::task::JoinHandle<()>,
}

#[cfg(feature = "websocket")]
impl Drop for WebSocketIo {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[cfg(feature = "websocket")]
impl tokio::io::AsyncRead for WebSocketIo {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().io).poll_read(cx, buf)
    }
}

#[cfg(feature = "websocket")]
impl tokio::io::AsyncWrite for WebSocketIo {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::pin::Pin::new(&mut self.get_mut().io).poll_write(cx, buf)
    }
    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().io).poll_flush(cx)
    }
    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().io).poll_shutdown(cx)
    }
}
