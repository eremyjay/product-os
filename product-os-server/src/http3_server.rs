//! Coordinated QUIC listener and streaming HTTP/3 transport adapter.

use std::{
    boxed::Box,
    future::Future,
    io,
    net::SocketAddr,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
    vec,
    vec::Vec,
};

use h3::server::RequestStream;
use hyper::body::{Body, Bytes, Frame, SizeHint};
use hyper::{Request, Response, StatusCode};
use product_os_log_trace::LogTrace;
use tokio::{sync::Semaphore, task::JoinSet};

use crate::{config::Http3Config, ConnectionId, ServerShutdown};

type ReceiveStream = RequestStream<crate::http3_transport::Recv, Bytes>;
type SendStream = RequestStream<crate::http3_transport::SendHalf, Bytes>;

/// Send informational responses, such as 103 Early Hints, before the final response.
/// Available as a request extension on HTTP/3 requests.
#[derive(Clone)]
pub struct Http3InformationalResponses {
    sender: tokio::sync::mpsc::Sender<(Response<()>, tokio::sync::oneshot::Sender<bool>)>,
}

impl Http3InformationalResponses {
    /// Send an informational response and wait for it to be written to the stream.
    pub async fn send(&self, response: Response<()>) -> Result<(), &'static str> {
        if !response.status().is_informational()
            || response.status() == StatusCode::SWITCHING_PROTOCOLS
        {
            return Err("invalid HTTP/3 informational status");
        }
        let (ack, received) = tokio::sync::oneshot::channel();
        self.sender
            .send((response, ack))
            .await
            .map_err(|_| "HTTP/3 response ended")?;
        match received.await {
            Ok(true) => Ok(()),
            _ => Err("HTTP/3 informational response failed"),
        }
    }
}

/// A backpressured request body. The mutex permits Sync for Flow's boxed bodies.
pub(crate) struct Incoming {
    stream: Mutex<Option<ReceiveStream>>,
    trailers: bool,
    done: bool,
    remaining: Option<u64>,
}

impl Incoming {
    fn new(stream: ReceiveStream, length: Option<u64>) -> Self {
        Self {
            stream: Mutex::new(Some(stream)),
            trailers: false,
            done: false,
            remaining: length,
        }
    }

    #[cfg(feature = "ws")]
    fn empty() -> Self {
        Self {
            stream: Mutex::new(None),
            trailers: false,
            done: true,
            remaining: Some(0),
        }
    }
}

impl Body for Incoming {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        use hyper::body::Buf;
        if self.done {
            return Poll::Ready(None);
        }
        if !self.trailers {
            let result = {
                let mut guard = self.stream.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .as_mut()
                    .expect("active receive stream")
                    .poll_recv_data(cx)
                    .map(|result| {
                        result.map(|data| data.map(|mut data| data.copy_to_bytes(data.remaining())))
                    })
            };
            match result {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Err(_)) => {
                    self.done = true;
                    return Poll::Ready(Some(Err(io::Error::other("HTTP/3 receive failed"))));
                }
                Poll::Ready(Ok(Some(bytes))) => {
                    if let Some(remaining) = self.remaining {
                        let Some(next) = remaining.checked_sub(bytes.len() as u64) else {
                            self.done = true;
                            return Poll::Ready(Some(Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "content length exceeded",
                            ))));
                        };
                        self.remaining = Some(next);
                    }
                    return Poll::Ready(Some(Ok(Frame::data(bytes))));
                }
                Poll::Ready(Ok(None)) => {
                    self.trailers = true;
                    if self.remaining.is_some_and(|n| n != 0) {
                        self.done = true;
                        return Poll::Ready(Some(Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "content length incomplete",
                        ))));
                    }
                }
            }
        }
        let result = self
            .stream
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
            .expect("active receive stream")
            .poll_recv_trailers(cx);
        match result {
            Poll::Pending => Poll::Pending,
            Poll::Ready(result) => {
                self.done = true;
                Poll::Ready(match result {
                    Ok(Some(trailers)) if valid_trailers(&trailers) => {
                        Some(Ok(Frame::trailers(trailers)))
                    }
                    Ok(Some(_)) => Some(Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid HTTP/3 trailers",
                    ))),
                    Ok(None) => None,
                    Err(_) => Some(Err(io::Error::other("HTTP/3 trailers failed"))),
                })
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        self.done
    }

    fn size_hint(&self) -> SizeHint {
        let mut hint = SizeHint::new();
        if let Some(length) = self.remaining {
            hint.set_exact(length);
        }
        hint
    }
}

/// Bind before starting either listener. The TLS configuration is cloned so the
/// certificate identity remains identical to the TCP listener's identity.
pub(crate) fn bind(
    address: SocketAddr,
    tls: &rustls::ServerConfig,
    settings: &Http3Config,
) -> Result<quinn::Endpoint, Box<dyn std::error::Error + Send + Sync>> {
    settings.validate()?;
    let mut tls = tls.clone();
    tls.alpn_protocols = vec![b"h3".to_vec()];
    let crypto = quinn::crypto::rustls::QuicServerConfig::try_from(tls)?;
    let mut config = quinn::ServerConfig::with_crypto(Arc::new(crypto));
    let mut transport = quinn::TransportConfig::default();
    transport.max_concurrent_bidi_streams(settings.max_streams.into());
    // HTTP/3 needs control and QPACK unidirectional streams.
    transport.max_concurrent_uni_streams(16u32.into());
    transport.stream_receive_window(quinn::VarInt::from_u64(settings.quic_stream_window_bytes)?);
    transport.receive_window(quinn::VarInt::from_u64(
        settings.quic_connection_window_bytes,
    )?);
    transport.send_window(settings.quic_send_window_bytes);
    transport.max_idle_timeout(Some(
        Duration::from_secs(settings.idle_timeout_secs).try_into()?,
    ));
    config.transport_config(Arc::new(transport));
    Ok(quinn::Endpoint::server(config, address)?)
}

fn decimal_length(value: &hyper::header::HeaderValue) -> Result<u64, ()> {
    let bytes = value.as_bytes();
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(());
    }
    value.to_str().map_err(|_| ())?.parse().map_err(|_| ())
}

fn valid_trailers(headers: &hyper::HeaderMap) -> bool {
    [
        "connection",
        "keep-alive",
        "proxy-connection",
        "transfer-encoding",
        "upgrade",
        "te",
        "content-length",
        "host",
        "trailer",
        "authorization",
        "proxy-authorization",
        "cookie",
        "set-cookie",
        "www-authenticate",
        "proxy-authenticate",
        "content-encoding",
        "content-type",
        "content-range",
        "cache-control",
        "max-forwards",
        "range",
        "expect",
    ]
    .iter()
    .all(|name| !headers.contains_key(*name))
}

fn validate_headers(request: &Request<()>) -> Result<Option<u64>, ()> {
    let headers = request.headers();
    for name in [
        "connection",
        "keep-alive",
        "proxy-connection",
        "transfer-encoding",
        "upgrade",
    ] {
        if headers.contains_key(name) {
            return Err(());
        }
    }
    if headers
        .get_all("te")
        .iter()
        .any(|v| !v.as_bytes().eq_ignore_ascii_case(b"trailers"))
    {
        return Err(());
    }
    let mut length = None;
    for value in headers.get_all("content-length") {
        let parsed = decimal_length(value)?;
        if length.is_some_and(|old| old != parsed) {
            return Err(());
        }
        length = Some(parsed);
    }
    Ok(length)
}

// Remove both the standard connection fields and fields named by Connection.
fn sanitize_headers(headers: &mut hyper::HeaderMap) -> Result<(), ()> {
    let mut nominated = Vec::new();
    for value in headers.get_all("connection") {
        for token in value.as_bytes().split(|byte| *byte == b',') {
            let token = token.trim_ascii();
            nominated.push(hyper::header::HeaderName::from_bytes(token).map_err(|_| ())?);
        }
    }
    for name in nominated {
        headers.remove(name);
    }
    for name in [
        "connection",
        "keep-alive",
        "proxy-connection",
        "transfer-encoding",
        "upgrade",
        "te",
    ] {
        headers.remove(name);
    }
    Ok(())
}

async fn write_response<B>(
    mut stream: SendStream,
    response: Response<B>,
    is_head: bool,
    is_connect: bool,
) -> Result<(), &'static str>
where
    B: Body<Data = Bytes> + Send + 'static,
    B::Error: Send,
{
    use std::future::poll_fn;
    let (mut parts, body) = response.into_parts();
    let status = parts.status;
    let suppress = is_head
        || status == StatusCode::NO_CONTENT
        || status == StatusCode::NOT_MODIFIED
        || status == StatusCode::RESET_CONTENT;
    // A final response cannot be informational. Validate length without buffering.
    if status.is_informational() {
        stream.stop_stream(h3::error::Code::H3_MESSAGE_ERROR);
        return Err("invalid_response");
    }
    if sanitize_headers(&mut parts.headers).is_err() {
        stream.stop_stream(h3::error::Code::H3_MESSAGE_ERROR);
        return Err("invalid_response");
    }
    if status == StatusCode::NO_CONTENT || (is_connect && status.is_success()) {
        parts.headers.remove("content-length");
    }
    let mut remaining = None;
    for value in parts.headers.get_all("content-length") {
        let Ok(length) = decimal_length(value) else {
            stream.stop_stream(h3::error::Code::H3_MESSAGE_ERROR);
            return Err("invalid_response");
        };
        if remaining.is_some_and(|old| old != length) {
            stream.stop_stream(h3::error::Code::H3_MESSAGE_ERROR);
            return Err("invalid_response");
        }
        remaining = Some(length);
    }
    if let Some(length) = remaining {
        parts
            .headers
            .insert("content-length", hyper::header::HeaderValue::from(length));
    }
    if suppress || (is_connect && status.is_success()) {
        remaining = None;
    }
    if stream
        .send_response(Response::from_parts(parts, ()))
        .await
        .is_err()
    {
        return Err("headers_send");
    }
    if !suppress {
        let mut body = Box::pin(body);
        loop {
            match poll_fn(|cx| body.as_mut().poll_frame(cx)).await {
                Some(Ok(frame)) => match frame.into_data() {
                    Ok(data) => {
                        if let Some(length) = remaining {
                            let Some(next) = length.checked_sub(data.len() as u64) else {
                                stream.stop_stream(h3::error::Code::H3_MESSAGE_ERROR);
                                return Err("invalid_response");
                            };
                            remaining = Some(next);
                        }
                        if stream.send_data(data).await.is_err() {
                            return Err("data_send");
                        }
                    }
                    Err(frame) => {
                        if let Ok(mut trailers) = frame.into_trailers() {
                            if sanitize_headers(&mut trailers).is_err()
                                || !valid_trailers(&trailers)
                            {
                                stream.stop_stream(h3::error::Code::H3_MESSAGE_ERROR);
                                return Err("invalid_response");
                            }
                            if remaining.is_some_and(|length| length != 0) {
                                stream.stop_stream(h3::error::Code::H3_MESSAGE_ERROR);
                                return Err("invalid_response");
                            }
                            if stream.send_trailers(trailers).await.is_err() {
                                return Err("trailers_send");
                            }
                        }
                    }
                },
                Some(Err(_)) => {
                    stream.stop_stream(h3::error::Code::H3_INTERNAL_ERROR);
                    return Err("body_failed");
                }
                None => break,
            }
        }
    }
    if remaining.is_some_and(|length| length != 0) {
        stream.stop_stream(h3::error::Code::H3_MESSAGE_ERROR);
        return Err("invalid_response");
    }
    stream.finish().await.map_err(|_| "finish_failed")
}

#[cfg(feature = "ws")]
async fn bridge_websocket<B>(
    mut send: SendStream,
    mut incoming: Incoming,
    io: tokio::io::DuplexStream,
    response: Response<B>,
    upgrade: crate::http3_websocket::Upgrade,
) -> Result<(), &'static str>
where
    B: Body<Data = Bytes>,
{
    use std::future::poll_fn;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (mut parts, _) = response.into_parts();
    if sanitize_headers(&mut parts.headers).is_err() {
        upgrade.reject();
        send.stop_stream(h3::error::Code::H3_MESSAGE_ERROR);
        return Err("invalid_response");
    }
    parts.headers.remove("content-length");
    if send
        .send_response(Response::from_parts(parts, ()))
        .await
        .is_err()
    {
        upgrade.reject();
        return Err("headers_send");
    }
    let Some(_task) = upgrade.start() else {
        return Err("upgrade_start");
    };
    let (mut read, mut write) = tokio::io::split(io);
    let receive = async {
        while let Some(frame) = poll_fn(|cx| Pin::new(&mut incoming).poll_frame(cx)).await {
            let frame = frame?;
            if let Ok(data) = frame.into_data() {
                write.write_all(&data).await?;
            }
        }
        write.shutdown().await
    };
    let transmit = async {
        let mut buffer = [0u8; 16 * 1024];
        loop {
            let count = read.read(&mut buffer).await?;
            if count == 0 {
                break;
            }
            send.send_data(Bytes::copy_from_slice(&buffer[..count]))
                .await
                .map_err(|_| io::Error::other("HTTP/3 send failed"))?;
        }
        send.finish()
            .await
            .map_err(|_| io::Error::other("HTTP/3 finish failed"))
    };
    tokio::pin!(receive, transmit);
    let result = tokio::select! {
        result = &mut receive => match result {
            Ok(()) => transmit.await,
            Err(error) => Err(error),
        },
        result = &mut transmit => result,
    };
    result.map_err(|_| "websocket_bridge")
}

/// Serve connections until shutdown, then drain within the configured grace period.
pub(crate) async fn serve<D, F, B>(
    endpoint: quinn::Endpoint,
    settings: Http3Config,
    shutdown: ServerShutdown,
    log_trace: LogTrace,
    requests: Arc<Semaphore>,
    dispatch: D,
) where
    D: Fn(Request<Incoming>, SocketAddr, Option<ConnectionId>) -> F + Clone + Send + Sync + 'static,
    F: Future<Output = Response<B>> + Send + 'static,
    B: Body<Data = Bytes> + Send + 'static,
    B::Error: Send,
{
    if let Ok(address) = endpoint.local_addr() {
        crate::events::emit_http3_bound(&log_trace, address.port());
    }
    let connections = Arc::new(Semaphore::new(settings.max_connections));
    let header_slots = Arc::new(Semaphore::new(settings.max_requests));
    let mut tasks = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = crate::listener_task_observation::wait_for_shutdown(Some(&shutdown)) => break,
            _ = tasks.join_next(), if !tasks.is_empty() => {},
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else { break };
                let Ok(permit) = connections.clone().try_acquire_owned() else {
                    incoming.refuse();
                    continue;
                };
                let settings = settings.clone();
                let shutdown = shutdown.clone();
                let trace = log_trace.clone();
                let requests = requests.clone();
                let header_slots = header_slots.clone();
                let dispatch = dispatch.clone();
                tasks.spawn(async move {
                    let _permit = permit;
                    let id = ConnectionId::next();
                    let connection = match tokio::time::timeout(Duration::from_secs(settings.handshake_timeout_secs), incoming).await {
                        Ok(Ok(connection)) => connection,
                        _ => {
                            crate::events::emit_connection_failed_for_connection(&trace, id.map(ConnectionId::identifier), "http3", "handshake", "handshake_error");
                            return;
                        }
                    };
                    let mut builder = h3::server::builder();
                    builder.enable_extended_connect(cfg!(feature = "ws")).max_field_section_size(settings.max_header_bytes as u64);
                    let (transport, cancellations) = crate::http3_transport::Connection::new(connection.clone());
                    let initialized = tokio::select! {
                        biased;
                        _ = crate::listener_task_observation::wait_for_shutdown(Some(&shutdown)) => return,
                        result = tokio::time::timeout(Duration::from_secs(settings.handshake_timeout_secs), builder.build(transport)) => result,
                    };
                    let mut h3 = match initialized {
                        Ok(Ok(h3)) => h3,
                        _ => {
                            connection.close(0x102u32.into(), b"HTTP/3 initialization failed");
                            crate::events::emit_connection_failed_for_connection(&trace, id.map(ConnectionId::identifier), "http3", "protocol", "protocol_error");
                            return;
                        }
                    };
                    let mut streams = JoinSet::new();
                    loop {
                        tokio::select! {
                            biased;
                            _ = crate::listener_task_observation::wait_for_shutdown(Some(&shutdown)) => {
                                let _ = h3.shutdown(0).await;
                                break;
                            }
                            _ = streams.join_next(), if !streams.is_empty() => {},
                            accepted = h3.accept() => {
                                let resolver = match accepted {
                                    Ok(Some(resolver)) => resolver,
                                    Ok(None) => break,
                                    Err(_) => {
                                        crate::events::emit_connection_failed_for_connection(&trace, id.map(ConnectionId::identifier), "http3", "accept", "protocol_error");
                                        break;
                                    }
                                };
                                // Bound incomplete header blocks across connections as well as
                                // the number of requests already admitted to the router.
                                let Ok(header_permit) = header_slots.clone().try_acquire_owned() else {
                                    drop(resolver);
                                    continue;
                                };
                                let dispatch = dispatch.clone();
                                let trace = trace.clone();
                                let requests = requests.clone();
                                let cancellations = cancellations.clone();
                                let header_timeout = Duration::from_secs(settings.header_timeout_secs);
                                let body_limits = crate::response_body_observation::BodyLimits::from(&settings);
                                let request_connection = connection.clone();
                                streams.spawn(async move {
                                    let Ok(Ok((mut request, stream))) = tokio::time::timeout(header_timeout, resolver.resolve_request()).await else { return };
                                    let Some(stopped) = cancellations.take(stream.id()) else {
                                        crate::events::emit_http3_stream_failed(&trace, id.map(ConnectionId::identifier), "cancellation_registration");
                                        return;
                                    };
                                    let process = async {
                                        let peer = request_connection.remote_address();
                                        request.extensions_mut().insert(body_limits);
                                        let (send, recv) = stream.split();
                                        let permit = requests.try_acquire_owned();
                                        let length = validate_headers(&request);
                                        let too_large = length.as_ref().ok().and_then(|length| *length)
                                            .zip(body_limits.request).is_some_and(|(length, limit)| length > limit);
                                        if permit.is_err() || length.is_err() || too_large {
                                            let status = if too_large { StatusCode::PAYLOAD_TOO_LARGE } else if permit.is_err() { StatusCode::SERVICE_UNAVAILABLE } else { StatusCode::BAD_REQUEST };
                                            let _ = tokio::time::timeout(header_timeout, async move {
                                                let mut send = send;
                                                if send.send_response(Response::builder().status(status).body(()).unwrap()).await.is_ok() {
                                                    let _ = send.finish().await;
                                                }
                                            }).await;
                                            return;
                                        }
                                        drop(header_permit);
                                        let _permit = permit.unwrap();
                                        if let Some(length) = length.as_ref().ok().copied().flatten() {
                                            request.headers_mut().insert("content-length", hyper::header::HeaderValue::from(length));
                                        }
                                        let is_head = request.method() == hyper::Method::HEAD;
                                        if let Some(protocol) = request.extensions().get::<h3::ext::Protocol>() {
                                            #[cfg(feature = "ws")]
                                            if *protocol == h3::ext::Protocol::WEBSOCKET {
                                                if request.method() != hyper::Method::CONNECT
                                                    || request.uri().scheme().is_none()
                                                    || request.uri().authority().is_none()
                                                    || request.uri().path_and_query().is_none()
                                                {
                                                    let mut send = send;
                                                    let _ = send.send_response(Response::builder().status(StatusCode::BAD_REQUEST).body(()).unwrap()).await;
                                                    let _ = send.finish().await;
                                                    return;
                                                }
                                                let (handler_io, bridge_io) = tokio::io::duplex(64 * 1024);
                                                let mut request = request.map(|_| Incoming::empty());
                                                let upgrade = match crate::http3_websocket::Upgrade::attach(&mut request, handler_io) {
                                                    Ok(upgrade) => upgrade,
                                                    Err(()) => {
                                                        let mut send = send;
                                                        let _ = send.send_response(Response::builder().status(StatusCode::BAD_REQUEST).body(()).unwrap()).await;
                                                        let _ = send.finish().await;
                                                        return;
                                                    }
                                                };
                                                let response = dispatch(request, peer, id).await;
                                                if upgrade.matches_response(&response) {
                                                    if let Err(stage) = bridge_websocket(send, Incoming::new(recv, None), bridge_io, response, upgrade).await {
                                                        crate::events::emit_http3_stream_failed(&trace, id.map(ConnectionId::identifier), stage);
                                                    }
                                                } else {
                                                    upgrade.reject();
                                                    if response.status().is_success() {
                                                        let mut send = send;
                                                        let _ = send.send_response(Response::builder().status(StatusCode::FORBIDDEN).body(()).unwrap()).await;
                                                        let _ = send.finish().await;
                                                        return;
                                                    }
                                                    if let Err(stage) = write_response(send, response, false, true).await {
                                                        crate::events::emit_http3_stream_failed(&trace, id.map(ConnectionId::identifier), stage);
                                                    }
                                                }
                                                return;
                                            }
                                            let _ = protocol;
                                            let mut send = send;
                                            let _ = send.send_response(Response::builder().status(StatusCode::NOT_IMPLEMENTED).body(()).unwrap()).await;
                                            let _ = send.finish().await;
                                            return;
                                        }
                                        let is_connect = request.method() == hyper::Method::CONNECT;
                                        let mut request = request.map(|_| Incoming::new(recv, length.unwrap()));
                                        let (sender, mut hints) = tokio::sync::mpsc::channel(4);
                                        request.extensions_mut().insert(Http3InformationalResponses { sender });
                                        let response = dispatch(request, peer, id);
                                        tokio::pin!(response);
                                        let mut send = send;
                                        let mut hints_open = true;
                                        let response = loop {
                                            tokio::select! {
                                                biased;
                                                hint = hints.recv(), if hints_open => {
                                                    if let Some((mut hint, ack)) = hint {
                                                        let result = sanitize_headers(hint.headers_mut()).is_ok() && send.send_response(hint).await.is_ok();
                                                        let _ = ack.send(result);
                                                        if !result { return; }
                                                    } else { hints_open = false; }
                                                }
                                                response = &mut response => break response,
                                            }
                                        };
                                        if let Err(stage) = write_response(send, response, is_head, is_connect).await {
                                            crate::events::emit_http3_stream_failed(&trace, id.map(ConnectionId::identifier), stage);
                                        }
                                    };
                                    tokio::select! {
                                        biased;
                                        _ = stopped => {},
                                        _ = process => {},
                                    }
                                });
                            }
                        }
                    }
                    let grace = shutdown.grace_period();
                    if tokio::time::timeout(grace, async {
                        while streams.join_next().await.is_some() {}
                    }).await.is_err() {
                        streams.abort_all();
                        while streams.join_next().await.is_some() {}
                    }
                    // Allow queued QUIC data to be acknowledged before dropping the endpoint.
                    if connection.close_reason().is_some() { return; }
                    let _ = tokio::time::timeout(grace, connection.closed()).await;
                });
            }
        }
    }
    // Stop accepting without closing active connections before their streams drain.
    endpoint.set_server_config(None);
    let grace = shutdown.grace_period();
    if tokio::time::timeout(grace, async { while tasks.join_next().await.is_some() {} })
        .await
        .is_err()
    {
        endpoint.close(0u32.into(), b"shutdown deadline");
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }
    endpoint.close(0u32.into(), b"shutdown");
    endpoint.wait_idle().await;
}

/// Both sockets and the TLS identity are prepared before either listener starts.
pub(crate) struct Prepared {
    pub(crate) tcp: tokio::net::TcpListener,
    pub(crate) address: SocketAddr,
    pub(crate) tls: Arc<rustls::ServerConfig>,
    endpoint: quinn::Endpoint,
    settings: Http3Config,
    advertisement: crate::response_advertisement::Advertisement,
    requests: Arc<Semaphore>,
}

pub(crate) async fn prepare(
    address: SocketAddr,
    certificates: product_os_security::certificates::Certificates,
    mode: crate::TlsMode,
    settings: Http3Config,
) -> Result<Prepared, Box<dyn std::error::Error + Send + Sync>> {
    settings.validate()?;
    let tls = crate::server_core::tls::create_rustls_config_with_mode(
        Some(certificates),
        vec![b"h2".to_vec(), b"http/1.1".to_vec()],
        mode,
    )?;
    let tcp = tokio::net::TcpListener::bind(address).await?;
    let address = tcp.local_addr()?;
    let mut udp_address = address;
    if let Some(ip) = settings.bind_ip {
        udp_address.set_ip(ip);
    }
    if let Some(port) = settings.bind_port {
        udp_address.set_port(port);
    }
    let endpoint = bind(udp_address, &tls, &settings)?;
    let port = settings
        .advertised_port
        .unwrap_or(endpoint.local_addr()?.port());
    let requests = Arc::new(Semaphore::new(settings.max_requests));
    let advertisement =
        crate::response_advertisement::Advertisement::new(port, settings.clone(), requests.clone());
    Ok(Prepared {
        tcp,
        address,
        tls,
        endpoint,
        settings,
        advertisement,
        requests,
    })
}

pub(crate) async fn coordinated<T, TF, D, F, B>(
    prepared: Prepared,
    shutdown: ServerShutdown,
    trace: LogTrace,
    tcp_service: T,
    dispatch: D,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>>
where
    T: FnOnce(
        tokio::net::TcpListener,
        SocketAddr,
        Arc<rustls::ServerConfig>,
        crate::response_advertisement::Advertisement,
        ServerShutdown,
    ) -> TF,
    TF: Future<Output = Result<(), Box<dyn std::error::Error + Send + Sync>>>,
    D: Fn(Request<Incoming>, SocketAddr, Option<ConnectionId>) -> F + Clone + Send + Sync + 'static,
    F: Future<Output = Response<B>> + Send + 'static,
    B: Body<Data = Bytes> + Send + 'static,
    B::Error: Send,
{
    let Prepared {
        tcp,
        address,
        tls,
        endpoint,
        settings,
        advertisement,
        requests,
    } = prepared;
    let tcp = tcp_service(tcp, address, tls, advertisement.clone(), shutdown.clone());
    let quic_advertisement = advertisement.clone();
    let dispatch = move |request, peer, id| {
        let response = dispatch(request, peer, id);
        let advertisement = quic_advertisement.clone();
        async move {
            let mut response = response.await;
            advertisement.apply(&mut response);
            response
        }
    };
    let quic = serve(
        endpoint,
        settings,
        shutdown.clone(),
        trace,
        requests,
        dispatch,
    );
    tokio::pin!(tcp, quic);
    tokio::select! {
        result = &mut tcp => {
            advertisement.disable();
            shutdown.request();
            quic.await;
            result
        }
        _ = &mut quic => {
            advertisement.disable();
            tcp.await
        }
    }
}
