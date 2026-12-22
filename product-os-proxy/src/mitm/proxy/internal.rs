use crate::mitm::{
    certificate_authority::CertificateAuthority, HttpContext, HttpHandler, RequestOrResponse,
    Rewind, WebSocketConnectionContext, WebSocketContext, WebSocketHandler,
};
use futures_util::{Sink, SinkExt, Stream, StreamExt};

use hyper_util::{
    client::legacy::{connect::Connect, Client},
    rt::TokioExecutor,
};

use product_os_http::{
    uri::{Authority, Scheme},
    HeaderValue, Method, Request, Response, StatusCode, Uri, Version,
};
use product_os_http_body::{BodyBytes, BodyExt, Full};
use product_os_request::ProductOSClient;

use hyper::body::Incoming;
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use product_os_http_body::Bytes;
#[cfg(feature = "relay")]
use std::collections::HashSet;
use std::error::Error;
#[cfg(feature = "relay")]
#[cfg(feature = "relay")]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(feature = "relay")]
use std::sync::Mutex;
use std::{net::SocketAddr, sync::Arc};

#[cfg(feature = "relay")]
use super::RelayRuntime;
#[cfg(feature = "relay")]
use crate::relay::{
    AsyncByteStream, OutboundRequest, TokioByteStreamAdapter,
    WebSocketStream as RelayWebSocketStream,
};
#[cfg(feature = "relay")]
use base64::{engine::general_purpose::STANDARD, Engine};
#[cfg(feature = "relay")]
use product_os_relay::protocol::{WebSocketDirection, WebSocketFrame, WebSocketOpcode};

use hyper::service::service_fn;
use hyper_util::server::conn::auto::Builder;
use product_os_utilities::ProductOSError;
#[cfg(feature = "relay")]
use tokio::io::AsyncWriteExt;
use tokio::{io::AsyncReadExt, net::TcpStream};

use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::{
    tungstenite::{self, Message},
    Connector, WebSocketStream,
};

#[cfg(any())]
use tokio::io::{AsyncRead, AsyncWrite};

#[cfg(any())]
use rustls_pki_types::ServerName;

use product_os_log_trace::LogTrace;

#[cfg(any())]
use crate::mitm::rustls;

#[cfg(any())]
use crate::mitm::rustls::RootCertStore;

#[cfg(test)]
fn websocket_diagnostic_fields(connection: &WebSocketConnectionContext) -> (String, String) {
    let destination_host = connection
        .url
        .parse::<Uri>()
        .ok()
        .and_then(|uri| uri.host().map(str::to_ascii_lowercase))
        .unwrap_or_else(|| "unknown".into());
    let browser_window_id = connection
        .browser_id
        .as_deref()
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 64
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
        .unwrap_or("unknown")
        .to_owned();
    (destination_host, browser_window_id)
}

fn normalized_method(method: &str) -> &'static str {
    match method {
        "GET" => "GET",
        "HEAD" => "HEAD",
        "POST" => "POST",
        "PUT" => "PUT",
        "DELETE" => "DELETE",
        "CONNECT" => "CONNECT",
        "OPTIONS" => "OPTIONS",
        "PATCH" => "PATCH",
        _ => "OTHER",
    }
}

fn normalized_protocol(version: Version) -> &'static str {
    match version {
        Version::HTTP_09 => "HTTP_09",
        Version::HTTP_10 => "HTTP_10",
        Version::HTTP_11 => "HTTP_11",
        Version::HTTP_2 => "HTTP_2",
        _ => "OTHER",
    }
}

/// Builds an empty response with the given status code (for error/gateway responses).
#[must_use]
fn empty_response(status: StatusCode) -> Response<BodyBytes> {
    Response::builder()
        .status(status)
        .body(BodyBytes::empty())
        .unwrap_or_else(|_| Response::new(BodyBytes::empty()))
}

#[cfg(feature = "relay")]
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Process-local suffix prevents dispatch-ID collisions between requests arriving in the same
/// clock tick. The timestamp remains useful for operations tracing without being the identifier.
#[cfg(feature = "relay")]
fn relay_dispatch_id(prefix: &str) -> String {
    static NEXT_DISPATCH: AtomicU64 = AtomicU64::new(0);
    format!(
        "{prefix}-{:x}-{:x}",
        now_ms(),
        NEXT_DISPATCH.fetch_add(1, Ordering::Relaxed)
    )
}

/// Reuse the browser proxy's internally generated RequestID for the relay dispatch so a
/// URL-free host/status log can be joined to the browser network trace. Invalid or absent IDs
/// retain the independent opaque relay identifier.
#[cfg(feature = "relay")]
fn relay_dispatch_id_for_request(headers: &hyper::HeaderMap) -> String {
    headers
        .get("RequestID")
        .and_then(|value| value.to_str().ok())
        .filter(|value| {
            !value.is_empty()
                && value.len() <= 64
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
        .map(str::to_owned)
        .unwrap_or_else(|| relay_dispatch_id("proxy"))
}

/// Return only the normalized authority host for opt-in relay diagnostics. Never include a
/// request path, query, fragment, or user information from the URI.
#[cfg(feature = "relay")]
#[cfg(test)]
fn relay_diagnostic_host(uri: &Uri) -> String {
    uri.host()
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| "unknown".into())
}

/// Classifies relay failures for opt-in diagnostics without logging the raw error message.
/// The message can contain transport-specific detail, so only known internal conditions map to
/// a label; all other errors collapse to a stable safe category.
#[cfg(feature = "relay")]
#[cfg(test)]
fn relay_diagnostic_failure_kind(error: &product_os_relay::RelayError) -> &'static str {
    use product_os_relay::RelayErrorCode;

    match &error.code {
        RelayErrorCode::ClientUnavailable
            if error.message.starts_with("no eligible relay client for ") =>
        {
            match [
                (": no live clients are connected (", "no_live_clients"),
                (
                    ": no live client advertises the required capability (",
                    "no_operation_capable_clients",
                ),
                (
                    ": no live client satisfies the route's required capabilities (",
                    "required_capability_mismatch",
                ),
                (
                    ": the requested mobile client is unavailable, draining, or at capacity (",
                    "affinity_client_unavailable_or_at_capacity",
                ),
                (
                    ": all matching clients are draining, at capacity, or already tried (",
                    "matching_clients_draining_or_at_capacity",
                ),
            ]
            .into_iter()
            .find_map(|(reason, category)| error.message.contains(reason).then_some(category))
            {
                Some(category) => category,
                None => "no_eligible_client",
            }
        }
        RelayErrorCode::ClientUnavailable
            if error.message == "selected relay client has no active transport" =>
        {
            "selected_client_transport_missing"
        }
        RelayErrorCode::ClientUnavailable
            if error.message == "relay HTTP target connection failed" =>
        {
            "http_target_connection_failed"
        }
        RelayErrorCode::ClientUnavailable
            if error.message == "phone-relayed destination is unreachable" =>
        {
            "phone_egress_destination_unreachable"
        }
        RelayErrorCode::ClientUnavailable if error.message == "relay HTTP response body failed" => {
            "http_response_body_failed"
        }
        RelayErrorCode::ClientUnavailable
            if error.message == "relay HTTP request transport failed" =>
        {
            "http_request_transport_failed"
        }
        RelayErrorCode::ClientUnavailable if error.message == "relay HTTP client failed" => {
            "http_client_failed"
        }
        RelayErrorCode::ClientUnavailable if error.message == "relay blocking worker ended" => {
            "blocking_worker_failed"
        }
        RelayErrorCode::ClientUnavailable => "client_unavailable_other",
        RelayErrorCode::ClientAtCapacity => "client_at_capacity",
        RelayErrorCode::PolicyDenied => "policy_denied",
        RelayErrorCode::Timeout
            if error.message == "phone-relayed destination connection timed out" =>
        {
            "phone_egress_destination_timeout"
        }
        RelayErrorCode::Timeout => "timeout",
        RelayErrorCode::QuotaExceeded => "quota_exceeded",
        _ => "other_relay_error",
    }
}

/// Bridges an upgraded proxy connection through the relay's byte-stream transport. Every
/// blocking relay operation runs on the blocking pool so the proxy's socket reactor remains
/// responsive. Relay routes never obtain a local `TcpStream` from this path.
#[cfg(feature = "relay")]
async fn relay_copy_byte_stream<I>(
    upgraded: I,
    stream: Box<dyn product_os_relay::proxy::ByteStream>,
    initial: Vec<u8>,
    deadline: std::time::Duration,
) where
    I: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    // WSS streams provide a separate read handle. Keeping it in a distinct adapter means a
    // long-polling target read cannot hold the legacy-stream mutex while the client needs to
    // write more bytes or signal TCP FIN. Older transports retain the safe serialized fallback.
    let read_handle = stream.try_clone().ok();
    let stream = TokioByteStreamAdapter::new(stream);
    let (mut client_read, mut client_write) = tokio::io::split(upgraded);
    let mut write_stream = stream.clone();
    let mut read_stream = read_handle
        .map(TokioByteStreamAdapter::new)
        .unwrap_or_else(|| stream.clone());

    // The CONNECT classifier has already consumed these bytes. Forward them before starting the
    // target read half: legacy synchronous streams serialize their operations behind a mutex,
    // and a target waiting for this prefix must not be starved by a pending read.
    if !initial.is_empty()
        && !matches!(
            tokio::time::timeout(deadline, write_stream.write(&initial)).await,
            Ok(Ok(()))
        )
    {
        let _ = tokio::time::timeout(deadline, write_stream.close()).await;
        return;
    }

    // Keep target reads alive after the proxy client has finished writing. This is required for
    // request/response protocols that signal end-of-request with TCP FIN.
    let client_to_relay = async move {
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let read = match tokio::time::timeout(deadline, client_read.read(&mut buffer)).await {
                Ok(Ok(read)) => read,
                _ => return,
            };
            if read == 0 {
                let _ = tokio::time::timeout(deadline, write_stream.shutdown_write()).await;
                return;
            }
            if !matches!(
                tokio::time::timeout(deadline, write_stream.write(&buffer[..read])).await,
                Ok(Ok(()))
            ) {
                return;
            }
        }
    };
    let relay_to_client = async move {
        loop {
            let bytes = match tokio::time::timeout(deadline, read_stream.read(64 * 1024)).await {
                Ok(Ok(bytes)) if !bytes.is_empty() => bytes,
                _ => return,
            };
            if !matches!(
                tokio::time::timeout(deadline, client_write.write_all(&bytes)).await,
                Ok(Ok(()))
            ) {
                return;
            }
        }
    };
    let mut client_to_relay = tokio::spawn(client_to_relay);
    let mut relay_to_client = tokio::spawn(relay_to_client);
    tokio::select! {
        _ = &mut client_to_relay => {
            // A client FIN is a write half-close, not a full tunnel close. Keep forwarding any
            // final target bytes until target EOF or its deadline.
            let _ = (&mut relay_to_client).await;
        }
        _ = &mut relay_to_client => {
            // Target EOF/error is terminal for the tunnel; stop waiting for more client bytes.
            client_to_relay.abort();
            let _ = client_to_relay.await;
        }
    }
    let mut closing_stream = stream;
    let _ = tokio::time::timeout(deadline, closing_stream.close()).await;
}

/// Copies WebSocket frames between an upgraded proxy socket and a relay-owned persistent stream.
/// The relay transport remains the sole target-facing connection for this route: an unavailable
/// stream closes the upgrade rather than causing a direct WebSocket dial.
#[cfg(feature = "relay")]
async fn relay_copy_websocket_stream<S>(
    client_socket: WebSocketStream<S>,
    relay_stream: Box<dyn RelayWebSocketStream>,
    mut handler: impl WebSocketHandler,
    client_to_target: WebSocketContext,
    target_to_client: WebSocketContext,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    // WSS streams can provide a separate receive handle. This prevents a blocking target read
    // from holding the compatibility mutex while the proxy has a client frame to forward.
    let receive_handle = relay_stream.try_clone().ok();
    let relay_stream = Arc::new(Mutex::new(relay_stream));
    let (mut client_sink, mut client_source) = client_socket.split();
    let sender_stream = Arc::clone(&relay_stream);
    let receiver_stream = receive_handle
        .map(|stream| Arc::new(Mutex::new(stream)))
        .unwrap_or_else(|| Arc::clone(&relay_stream));
    let mut sender_handler = handler.clone();

    let client_to_relay = async move {
        let mut sequence = 0_u64;
        while let Some(message) = client_source.next().await {
            let Ok(message) = message else { break };
            let Some(message) = sender_handler
                .handle_message(&client_to_target, message)
                .await
            else {
                continue;
            };
            let Some(frame) = relay_frame_from_message(message, sequence) else {
                continue;
            };
            sequence = sequence.saturating_add(1);
            let sender_stream = Arc::clone(&sender_stream);
            let result = tokio::task::spawn_blocking(move || {
                sender_stream
                    .lock()
                    .map_err(|_| {
                        product_os_relay::RelayError::new(
                            product_os_relay::RelayErrorCode::StreamError,
                            "relay WebSocket lock poisoned",
                        )
                    })?
                    .send(frame)
            })
            .await;
            if !matches!(result, Ok(Ok(()))) {
                break;
            }
        }
    };

    let relay_to_client = async move {
        loop {
            let result = tokio::task::spawn_blocking({
                let receiver_stream = Arc::clone(&receiver_stream);
                move || {
                    receiver_stream
                        .lock()
                        .map_err(|_| {
                            product_os_relay::RelayError::new(
                                product_os_relay::RelayErrorCode::StreamError,
                                "relay WebSocket lock poisoned",
                            )
                        })?
                        .receive()
                }
            })
            .await;
            let Ok(Ok(Some(frame))) = result else { break };
            let Ok(message) = message_from_relay_frame(frame) else {
                break;
            };
            let Some(message) = handler.handle_message(&target_to_client, message).await else {
                continue;
            };
            if client_sink.send(message).await.is_err() {
                break;
            }
        }
    };

    tokio::select! {
        _ = client_to_relay => {},
        _ = relay_to_client => {},
    }
    // A legacy synchronous transport may still have a blocking `receive` in flight. Do not
    // wait on its mutex from the proxy reactor; the close worker will run once that receive
    // returns. Native async transports do not need this compatibility path.
    let close_stream = Arc::clone(&relay_stream);
    tokio::task::spawn_blocking(move || {
        if let Ok(mut stream) = close_stream.lock() {
            let _ = stream.close(Some("proxy WebSocket peer closed".into()));
        }
    });
}

#[cfg(feature = "relay")]
fn relay_frame_from_message(message: Message, sequence: u64) -> Option<WebSocketFrame> {
    let (opcode, payload, close_code, close_reason, terminal) = match message {
        Message::Text(text) => (
            WebSocketOpcode::Text,
            text.as_bytes().to_vec(),
            None,
            None,
            false,
        ),
        Message::Binary(bytes) => (WebSocketOpcode::Binary, bytes.to_vec(), None, None, false),
        Message::Ping(bytes) => (WebSocketOpcode::Ping, bytes.to_vec(), None, None, false),
        Message::Pong(bytes) => (WebSocketOpcode::Pong, bytes.to_vec(), None, None, false),
        Message::Close(frame) => {
            let (code, reason) = frame
                .map(|frame| (u16::from(frame.code), frame.reason.to_string()))
                .map_or((None, None), |(code, reason)| (Some(code), Some(reason)));
            (WebSocketOpcode::Close, Vec::new(), code, reason, true)
        }
        Message::Frame(_) => return None,
    };
    Some(WebSocketFrame {
        dispatch_id: String::new(),
        direction: WebSocketDirection::Request,
        sequence,
        opcode,
        payload_base64: STANDARD.encode(payload),
        close_code,
        close_reason,
        terminal,
    })
}

#[cfg(feature = "relay")]
fn message_from_relay_frame(
    frame: WebSocketFrame,
) -> Result<Message, product_os_relay::RelayError> {
    frame.validate(product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES)?;
    if frame.direction != WebSocketDirection::Response {
        return Err(product_os_relay::RelayError::new(
            product_os_relay::RelayErrorCode::StreamError,
            "relay WebSocket frame has wrong direction",
        ));
    }
    let payload = STANDARD.decode(frame.payload_base64).map_err(|_| {
        product_os_relay::RelayError::new(
            product_os_relay::RelayErrorCode::StreamError,
            "relay WebSocket payload is not base64",
        )
    })?;
    match frame.opcode {
        WebSocketOpcode::Text => String::from_utf8(payload)
            .map(|text| Message::Text(text.into()))
            .map_err(|_| {
                product_os_relay::RelayError::new(
                    product_os_relay::RelayErrorCode::StreamError,
                    "relay text frame is not UTF-8",
                )
            }),
        WebSocketOpcode::Binary => Ok(Message::Binary(payload.into())),
        WebSocketOpcode::Ping => Ok(Message::Ping(payload.into())),
        WebSocketOpcode::Pong => Ok(Message::Pong(payload.into())),
        WebSocketOpcode::Close => Ok(Message::Close(frame.close_code.map(|code| {
            tungstenite::protocol::CloseFrame {
                code: tungstenite::protocol::frame::coding::CloseCode::from(code),
                reason: frame.close_reason.unwrap_or_default().into(),
            }
        }))),
    }
}

#[cfg(feature = "relay")]
fn relay_request_headers(headers: &hyper::HeaderMap, websocket: bool) -> Vec<(String, String)> {
    const HOP_BY_HOP: &[&str] = &[
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
        "host",
        "content-length",
    ];
    let mut excluded: HashSet<String> = HOP_BY_HOP.iter().map(|name| (*name).to_owned()).collect();
    if websocket {
        excluded.extend([
            "sec-websocket-key".to_owned(),
            "sec-websocket-version".to_owned(),
        ]);
    }
    for value in headers.get_all("connection").iter() {
        if let Ok(value) = value.to_str() {
            excluded.extend(
                value
                    .split(',')
                    .map(|name| name.trim().to_ascii_lowercase()),
            );
        }
    }
    headers
        .iter()
        .filter_map(|(name, value)| {
            if excluded.contains(name.as_str()) {
                return None;
            }
            value
                .to_str()
                .ok()
                .map(|value| (name.to_string(), value.to_owned()))
        })
        .collect()
}

#[cfg(feature = "relay")]
fn relay_websocket_target<B>(req: &Request<B>) -> String {
    let uri = req.uri();
    let websocket_scheme = match uri.scheme_str() {
        Some("http") => Some("ws"),
        Some("https") => Some("wss"),
        Some("ws") | Some("wss") => None,
        // An origin-form URI has no authority and is not a valid relay target. Keep it as-is so
        // the relay rejects it closed, rather than guessing an origin from untrusted headers.
        _ => None,
    };
    let Some(websocket_scheme) = websocket_scheme else {
        return uri.to_string();
    };

    let mut parts = uri.clone().into_parts();
    parts.scheme = websocket_scheme.try_into().ok();
    Uri::from_parts(parts).map_or_else(|_| uri.to_string(), |uri| uri.to_string())
}

#[cfg(feature = "relay")]
fn relay_websocket_request(req: &Request<BodyBytes>, egress_label: &str) -> OutboundRequest {
    OutboundRequest {
        method: req.method().to_string(),
        target: relay_websocket_target(req),
        headers: relay_request_headers(req.headers(), true),
        // RFC 6455 and RFC 8441 opening requests carry their state in headers. A request body
        // here is neither a WebSocket frame nor safe to reinterpret as one.
        body: Vec::new(),
        egress_label: egress_label.to_owned(),
        websocket: true,
        origin: req
            .headers()
            .get("origin")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned),
    }
}

/// Returns true when the request should be handled as a WebSocket upgrade rather
/// than forwarded as a plain HTTP request or HTTPS tunnel.
fn is_websocket_request<B>(req: &Request<B>) -> bool {
    if hyper_tungstenite::is_upgrade_request(req) {
        return true;
    }

    if matches!(req.uri().scheme_str(), Some("ws") | Some("wss")) {
        return true;
    }

    if is_local_automation_socket(req) {
        return true;
    }

    is_h2_websocket_connect(req)
}

/// True when middleware rewrote the automation socket to the local WSS server.
fn is_local_automation_socket<B>(req: &Request<B>) -> bool {
    let Some(host) = req.uri().host() else {
        return false;
    };
    if host != "localhost" && host != "127.0.0.1" {
        return false;
    }
    req.uri().path().ends_with("/socket_endpoint")
}

#[cfg(feature = "relay")]
fn should_route_websocket_via_relay<B>(_req: &Request<B>) -> bool {
    // Local-looking WebSockets are not trusted by hostname/path alone. The
    // exact per-browser automation port must also be registered on RelayRuntime.
    true
}

#[cfg(feature = "relay")]
fn is_registered_local_automation_socket<B>(req: &Request<B>, relay: &RelayRuntime) -> bool {
    req.uri()
        .host()
        .is_some_and(|host| host == "localhost" || host == "127.0.0.1")
        && req
            .uri()
            .port_u16()
            .is_some_and(|port| relay.is_local_automation_port(port))
}

fn is_localhost_authority(authority: &Authority) -> bool {
    match authority.host() {
        "localhost" | "127.0.0.1" => true,
        _ => false,
    }
}

#[cfg(feature = "relay")]
fn is_registered_local_automation_authority(
    authority: &Authority,
    registered_port: Option<u16>,
) -> bool {
    is_localhost_authority(authority)
        && authority
            .port_u16()
            .is_some_and(|port| registered_port == Some(port))
}

#[cfg(feature = "http2")]
fn is_h2_websocket_connect<B>(req: &Request<B>) -> bool {
    req.method() == Method::CONNECT
        && req.version() == Version::HTTP_2
        && req
            .extensions()
            .get::<hyper::ext::Protocol>()
            .is_some_and(|p| p.as_str() == "websocket")
}

#[cfg(not(feature = "http2"))]
fn is_h2_websocket_connect<B>(_req: &Request<B>) -> bool {
    false
}

fn normalize_request_for_upstream(request: &mut Request<BodyBytes>) {
    // Browser traffic on the MITM TLS socket may arrive as HTTP/2 streams, but the
    // legacy hyper client forwards upstream over HTTP/1.1 (or its own TLS stack).
    if request.version() == Version::HTTP_2 {
        *request.version_mut() = Version::HTTP_11;
    }

    // HTTP/2-only headers must not be forwarded to upstream HTTP/1 servers.
    request.headers_mut().remove("priority");
    // Internal MITM tracking headers must not reach origin servers.
    request.headers_mut().remove("WindowID");
    request.headers_mut().remove("RequestID");
}

/// Restores the origin from the intercepted CONNECT tunnel for HTTP/1.1 origin-form requests.
/// Browsers omit both scheme and authority after CONNECT; dropping them here turns HTTPS
/// requests into ambiguous or cleartext relay targets.
fn apply_tunnel_origin<B>(
    request: &mut Request<B>,
    scheme: &Scheme,
    authority: &Authority,
) -> bool {
    let mut parts = request.uri().clone().into_parts();
    if parts.scheme.is_none() {
        parts.scheme = Some(scheme.clone());
    }
    if parts.authority.is_none() {
        parts.authority = Some(authority.clone());
    }
    match Uri::from_parts(parts) {
        Ok(uri) => {
            *request.uri_mut() = uri;
            true
        }
        Err(_) => false,
    }
}

/// Normalize headers after the proxy has materialized a response body.
///
/// A buffered `BodyBytes` has a known length, so retaining an upstream `Transfer-Encoding` can
/// conflict with `Content-Length` while Hyper serializes HTTP/1.1. HTTP/2 additionally rejects
/// all connection-specific headers. Either failure closes the browser's control transport.
fn normalize_response_for_downstream(response: &mut Response<BodyBytes>, version: Version) {
    let headers = response.headers_mut();
    headers.remove("transfer-encoding");

    if version != Version::HTTP_2 {
        return;
    }

    for name in ["connection", "keep-alive", "proxy-connection", "upgrade"] {
        headers.remove(name);
    }
}

fn prepare_websocket_request(
    req: Request<BodyBytes>,
    registered_local_automation: bool,
) -> Result<Request<()>, Response<BodyBytes>> {
    let (mut parts, _) = req.into_parts();

    let uri = {
        let mut uri_parts = parts.uri.into_parts();
        let scheme = if registered_local_automation
            && uri_parts
                .authority
                .as_ref()
                .is_some_and(|authority| is_localhost_authority(authority))
        {
            match "ws".try_into() {
                Ok(s) => s,
                Err(_) => return Err(empty_response(StatusCode::BAD_REQUEST)),
            }
        } else if uri_parts.scheme.unwrap_or(Scheme::HTTP) == Scheme::HTTP {
            match "ws".try_into() {
                Ok(s) => s,
                Err(_) => return Err(empty_response(StatusCode::BAD_REQUEST)),
            }
        } else {
            match "wss".try_into() {
                Ok(s) => s,
                Err(_) => return Err(empty_response(StatusCode::BAD_REQUEST)),
            }
        };
        uri_parts.scheme = Some(scheme);
        match Uri::from_parts(uri_parts) {
            Ok(uri) => uri,
            Err(_) => return Err(empty_response(StatusCode::BAD_REQUEST)),
        }
    };

    parts.uri = uri;
    Ok(Request::from_parts(parts, ()))
}

/// RFC 8441 browser-side requests stay as CONNECT; the local WSS server expects
/// a normal RFC 6455 GET upgrade from the proxy's outbound client connection.
fn prepare_upstream_websocket_client_request(req: Request<()>) -> Request<()> {
    let (mut parts, _) = req.into_parts();
    let is_h2_connect = parts.method == Method::CONNECT;

    if is_h2_connect {
        parts.method = Method::GET;
    }

    // Upstream WSS servers speak HTTP/1.1; H2 CONNECT inherits HTTP/2.0.
    parts.version = Version::HTTP_11;

    let headers = &mut parts.headers;
    headers.remove("priority");

    // H2 CONNECT carries :authority in the URI only; tungstenite requires Host.
    // After alter_request rewrites the URI, Host may still name the page origin.
    if let Some(authority) = parts.uri.authority() {
        headers.remove("host");
        if let Ok(v) = HeaderValue::from_str(authority.as_str()) {
            headers.insert("host", v);
        }
    }

    if is_h2_connect {
        headers.remove("sec-websocket-key");
        headers.remove("sec-websocket-version");
        headers.remove("upgrade");
        headers.remove("connection");

        let key = tungstenite::handshake::client::generate_key();
        if let Ok(v) = HeaderValue::from_str(&key) {
            headers.insert("sec-websocket-key", v);
        }
        headers.insert("sec-websocket-version", HeaderValue::from_static("13"));
        headers.insert("upgrade", HeaderValue::from_static("websocket"));
        headers.insert("connection", HeaderValue::from_static("Upgrade"));
    }

    Request::from_parts(parts, ())
}

/// Sets the `accept-encoding` header on the request based on proxy compression config.
fn set_accept_encoding(
    request: &mut Request<BodyBytes>,
    compression: crate::config::NetworkProxyCompression,
) {
    match compression {
        // Passthrough preserves upstream br/zstd/etc. The middleware only decompresses when
        // it needs to rewrite a body; forcing gzip here breaks dev servers like Vite.
        crate::config::NetworkProxyCompression::None => {}
        crate::config::NetworkProxyCompression::Gzip
        | crate::config::NetworkProxyCompression::Brotli => {
            request.headers_mut().remove("accept-encoding");
            let value = match compression {
                crate::config::NetworkProxyCompression::Gzip => "gzip",
                crate::config::NetworkProxyCompression::Brotli => "br",
                crate::config::NetworkProxyCompression::None => unreachable!(),
            };
            if let Ok(v) = HeaderValue::from_str(value) {
                request.headers_mut().insert("accept-encoding", v);
            }
        }
    }
}

pub struct InternalProxy<C, CA, H, W> {
    pub client_addr: SocketAddr,
    pub ca: Arc<CA>,
    pub client: Client<C, BodyBytes>,
    pub websocket_connector: Option<Connector>,

    pub http_handler: H,
    pub websocket_handler: W,

    pub server: Builder<TokioExecutor>,

    pub custom_requester: Option<product_os_request::ProductOSRequestClient>,
    pub compression: crate::config::NetworkProxyCompression,
    pub request_timeout_ms: Option<u64>,
    pub log_trace: LogTrace,

    #[cfg(feature = "relay")]
    pub relay: Option<Arc<RelayRuntime>>,

    #[cfg(any())]
    pub tor_client: Option<arti_client::TorClient<tor_rtcompat::PreferredRuntime>>,
    #[cfg(feature = "vpn")]
    pub vpn_client: Option<product_os_vpn::ProductOSVPN>,
}

impl<C, CA, H, W> Clone for InternalProxy<C, CA, H, W>
where
    C: Connect + Clone + Send + Sync + 'static,
    CA: CertificateAuthority,
    H: HttpHandler + Clone,
    W: WebSocketHandler + Clone,
{
    fn clone(&self) -> Self {
        InternalProxy {
            client_addr: self.client_addr,
            ca: Arc::clone(&self.ca),
            client: self.client.clone(),
            websocket_connector: self.websocket_connector.clone(),

            http_handler: self.http_handler.clone(),
            websocket_handler: self.websocket_handler.clone(),

            custom_requester: self.custom_requester.clone(),
            compression: self.compression,
            request_timeout_ms: self.request_timeout_ms,
            log_trace: self.log_trace.clone(),

            #[cfg(feature = "relay")]
            relay: self.relay.clone(),

            server: self.server.clone(),

            #[cfg(any())]
            tor_client: self.tor_client.clone(),
            #[cfg(feature = "vpn")]
            vpn_client: self.vpn_client.clone(),
        }
    }
}

impl<C, CA, H, W> InternalProxy<C, CA, H, W>
where
    C: Connect + Clone + Send + Sync + 'static,
    CA: CertificateAuthority,
    H: HttpHandler + Clone,
    W: WebSocketHandler + Clone,
{
    fn context(&self) -> HttpContext {
        HttpContext {
            client_addr: self.client_addr,
        }
    }

    /// Main proxy handler that processes incoming HTTP requests
    ///
    /// Steps:
    /// 1. Applies middleware transformations to the request
    /// 2. Determines the request type (WebSocket, CONNECT, or standard HTTP)
    /// 3. Routes the request appropriately (tunnel, upgrade, or forward)
    /// 4. Applies middleware transformations to the response
    #[allow(clippy::too_many_lines)]
    pub async fn proxy(
        mut self,
        req: Request<Incoming>,
    ) -> Result<Response<BodyBytes>, hyper::Error> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new("product_os.proxy.forward", product_os_log_trace::spans::SpanKind::Internal, &[]);
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            // Create context with client address for logging and filtering
            let ctx = HttpContext {
                client_addr: self.client_addr,
            };

            let downstream_version = req.version();
            let request_started_at = std::time::Instant::now();
            let request_method = normalized_method(req.method().as_str());
            let request_protocol = normalized_protocol(req.version());

            // Apply request middleware - may return early with a response
            let phase = crate::events::phase_start(&self.log_trace);
            let middleware_result = self
                .http_handler
                .handle_request(&ctx, req.map(BodyBytes::from))
                .await;
            crate::events::phase_returned(&self.log_trace, "request_middleware", phase);
            let req = match middleware_result {
                RequestOrResponse::Request(req) => req,
                // Middleware returned early response, skip normal processing
                RequestOrResponse::Response(mut res) => {
                    normalize_response_for_downstream(&mut res, downstream_version);
                    crate::events::request_completed(
                        &self.log_trace,
                        request_method,
                        request_protocol,
                        res.status().as_u16(),
                        request_started_at
                            .elapsed()
                            .as_millis()
                            .min(u64::MAX as u128) as u64,
                    );
                    return Ok(res);
                }
            };

            // Check if this is a WebSocket upgrade request (HTTP/1 Upgrade or HTTP/2 CONNECT)
            if is_websocket_request(&req) {
                let log_trace = self.log_trace.clone();
                let mut res = if hyper_tungstenite::is_upgrade_request(&req) {
                    self.upgrade_websocket(req)
                } else if is_h2_websocket_connect(&req) {
                    self.upgrade_websocket_h2(req)
                } else {
                    self.upgrade_websocket(req)
                };
                normalize_response_for_downstream(&mut res, downstream_version);
                crate::events::request_completed(
                    &log_trace,
                    request_method,
                    request_protocol,
                    res.status().as_u16(),
                    request_started_at
                        .elapsed()
                        .as_millis()
                        .min(u64::MAX as u128) as u64,
                );
                Ok(res)
            }
            // Check if this is an HTTP CONNECT request (for HTTPS tunneling)
            else if req.method() == Method::CONNECT {
                // Extract the authority (hostname:port) from the request
                match req.uri().authority().cloned() {
                    Some(authority) => {
                        // Spawn async task to handle the tunnel connection
                        let log_trace = self.log_trace.clone();
                        self.process_connect(req, authority);
                        // Return empty response immediately as connection upgrade happens separately
                        let response = Response::new(BodyBytes::empty());
                        crate::events::request_completed(
                            &log_trace,
                            request_method,
                            request_protocol,
                            response.status().as_u16(),
                            request_started_at
                                .elapsed()
                                .as_millis()
                                .min(u64::MAX as u128) as u64,
                        );
                        Ok(response)
                    }
                    None => {
                        let response = empty_response(StatusCode::BAD_REQUEST);
                        crate::events::request_completed(
                            &self.log_trace,
                            request_method,
                            request_protocol,
                            response.status().as_u16(),
                            request_started_at
                                .elapsed()
                                .as_millis()
                                .min(u64::MAX as u128) as u64,
                        );
                        Ok(response)
                    }
                }
            }
            // Standard HTTP request - forward to destination
            else {
                // Collect the request body into bytes for processing (Bytes supports cheap clone)
                let (parts, body) = req.into_parts();
                let body_bytes: Bytes = match body.map_frame(|b| b).collect().await {
                    Ok(collected) => collected.to_bytes(),
                    Err(_e) => {
                        crate::events::operation_failed(
                            &self.log_trace,
                            crate::events::OperationStage::RequestBody,
                            crate::events::FailureReason::Failed,
                        );
                        let response = empty_response(StatusCode::BAD_GATEWAY);
                        crate::events::request_completed(
                            &self.log_trace,
                            request_method,
                            request_protocol,
                            response.status().as_u16(),
                            request_started_at
                                .elapsed()
                                .as_millis()
                                .min(u64::MAX as u128) as u64,
                        );
                        return Ok(response);
                    }
                };

                // Two requests: one for middleware (original), one for forwarding. Bytes::clone() is cheap (Arc).
                let request_original = Request::from_parts(
                    parts.clone(),
                    BodyBytes::from(Full::new(body_bytes.clone())),
                );
                let mut request = Request::from_parts(parts, BodyBytes::from(Full::new(body_bytes)));

                // Relay-required mode is checked after request middleware has completed, so the
                // selected client receives exactly the transformed request.  Do this before any
                // local connector, VPN requester, or Tor branch is considered.
                #[cfg(feature = "relay")]
                if let Some(relay) = self.relay.as_ref() {
                    let headers = relay_request_headers(request.headers(), false);
                    let outbound = product_os_relay::proxy::OutboundRequest {
                        method: request.method().as_str().to_owned(),
                        target: request.uri().to_string(),
                        headers,
                        body: request_original
                            .body()
                            .try_clone()
                            .expect("the middleware request body is buffered and replayable")
                            .collect()
                            .await
                            .map_or_else(|_| Vec::new(), |body| body.to_bytes().to_vec()),
                        egress_label: relay.default_egress_label().unwrap_or_default().to_owned(),
                        websocket: false,
                        origin: request
                            .headers()
                            .get("origin")
                            .and_then(|value| value.to_str().ok())
                            .map(str::to_owned),
                    };
                    let dispatch_id = relay_dispatch_id_for_request(request.headers());
                    let relay_runtime = Arc::clone(relay);
                    let phase = crate::events::phase_start(&self.log_trace);
                    let relay_result = tokio::task::spawn_blocking(move || {
                        let blocking_started_at = std::time::Instant::now();
                        let result = relay_runtime.request(dispatch_id, outbound, now_ms());
                        (blocking_started_at, result)
                    })
                    .await;
                    crate::events::phase_returned(&self.log_trace, "upstream_forward", phase);
                    let relay_response = match relay_result {
                        Ok((blocking_started_at, Ok(response))) => {
                            crate::events::operation_completed(
                                &self.log_trace,
                                crate::events::OperationStage::RelayDispatch,
                                blocking_started_at
                                    .elapsed()
                                    .as_millis()
                                    .min(u64::MAX as u128) as u64,
                            );
                            response
                        }
                        Ok((_blocking_started_at, Err(_error))) => {
                            crate::events::operation_degraded(
                                &self.log_trace,
                                crate::events::OperationStage::RelayDispatch,
                                crate::events::FailureReason::Failed,
                            );
                            return Ok(empty_response(StatusCode::BAD_GATEWAY));
                        }
                        Err(_) => {
                            crate::events::operation_failed(
                                &self.log_trace,
                                crate::events::OperationStage::RelayDispatch,
                                crate::events::FailureReason::Failed,
                            );
                            return Ok(empty_response(StatusCode::BAD_GATEWAY));
                        }
                    };
                    let mut response = Response::builder().status(relay_response.status);
                    for (name, value) in relay_response.headers {
                        response = response.header(name, value);
                    }
                    let response = response
                        .body(BodyBytes::from(Full::new(Bytes::from(relay_response.body))))
                        .unwrap_or_else(|_| empty_response(StatusCode::BAD_GATEWAY));
                    let phase = crate::events::phase_start(&self.log_trace);
                    let response = self
                        .http_handler
                        .handle_response(&ctx, request_original, response)
                        .await;
                    crate::events::phase_returned(&self.log_trace, "response_middleware", phase);
                    crate::events::request_completed(
                        &self.log_trace,
                        request_method,
                        request_protocol,
                        response.status().as_u16(),
                        request_started_at
                            .elapsed()
                            .as_millis()
                            .min(u64::MAX as u128) as u64,
                    );
                    return Ok(response);
                }

                normalize_request_for_upstream(&mut request);
                set_accept_encoding(&mut request, self.compression);

                let phase = crate::events::phase_start(&self.log_trace);
                let res;

                // Standard HTTP client (non-Tor) path
                        {
                    match self.custom_requester {
                        // Use standard hyper client
                        None => {
                            let req_fut = self.client.request(request);
                            res = match self.request_timeout_ms {
                                Some(ms) => match tokio::time::timeout(
                                    std::time::Duration::from_millis(ms),
                                    req_fut,
                                )
                                .await
                                {
                                    Ok(Ok(response)) => {
                                        let (parts, body) = response.into_parts();
                                        let body_bytes: Bytes =
                                            match body.map_frame(|b| b).collect().await {
                                                Ok(collected) => collected.to_bytes(),
                                                Err(_e) => {
                                                    crate::events::operation_failed(
                                                        &self.log_trace,
                                                        crate::events::OperationStage::ResponseRead,
                                                        crate::events::FailureReason::Failed,
                                                    );
                                                    return Ok(empty_response(StatusCode::BAD_GATEWAY));
                                                }
                                            };
                                        Response::from_parts(
                                            parts,
                                            BodyBytes::from(Full::new(body_bytes)),
                                        )
                                    }
                                    Ok(Err(_e)) => {
                                        crate::events::operation_failed(
                                            &self.log_trace,
                                            crate::events::OperationStage::HttpForward,
                                            crate::events::FailureReason::Failed,
                                        );
                                        empty_response(StatusCode::BAD_GATEWAY)
                                    }
                                    Err(_) => {
                                        crate::events::operation_degraded(
                                            &self.log_trace,
                                            crate::events::OperationStage::HttpForward,
                                            crate::events::FailureReason::TimedOut,
                                        );
                                        empty_response(StatusCode::GATEWAY_TIMEOUT)
                                    }
                                },
                                None => match req_fut.await {
                                    Ok(response) => {
                                        let (parts, body) = response.into_parts();
                                        let body_bytes: Bytes =
                                            match body.map_frame(|b| b).collect().await {
                                                Ok(collected) => collected.to_bytes(),
                                                Err(_e) => {
                                                    crate::events::operation_failed(
                                                        &self.log_trace,
                                                        crate::events::OperationStage::ResponseRead,
                                                        crate::events::FailureReason::Failed,
                                                    );
                                                    return Ok(empty_response(StatusCode::BAD_GATEWAY));
                                                }
                                            };
                                        Response::from_parts(
                                            parts,
                                            BodyBytes::from(Full::new(body_bytes)),
                                        )
                                    }
                                    Err(_e) => {
                                        crate::events::operation_failed(
                                            &self.log_trace,
                                            crate::events::OperationStage::HttpForward,
                                            crate::events::FailureReason::Failed,
                                        );
                                        empty_response(StatusCode::BAD_GATEWAY)
                                    }
                                },
                            };
                        }
                        // Use custom requester (e.g., for VPN routing)
                        Some(custom_requester) => {
                            let build_response_fut = async {
                                match custom_requester.request_raw(request).await {
                                    Ok(res) => {
                                        let status = res
                                            .try_status()
                                            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
                                        let headers = res.try_get_headers().unwrap_or_default();
                                        match custom_requester.bytes(res).await {
                                            Ok(bytes) => {
                                                let mut response = Response::builder().status(status);
                                                for (key, value) in headers {
                                                    response = response.header(key, value);
                                                }
                                                match response.body(BodyBytes::from(Full::new(bytes))) {
                                                    Ok(r) => r,
                                                    Err(_e) => {
                                                        crate::events::operation_failed(
                                                            &self.log_trace,
                                                            crate::events::OperationStage::HttpForward,
                                                            crate::events::FailureReason::Failed,
                                                        );
                                                        empty_response(
                                                            StatusCode::INTERNAL_SERVER_ERROR,
                                                        )
                                                    }
                                                }
                                            }
                                            Err(_e) => {
                                                crate::events::operation_failed(
                                                    &self.log_trace,
                                                    crate::events::OperationStage::ResponseRead,
                                                    crate::events::FailureReason::Failed,
                                                );
                                                empty_response(StatusCode::INTERNAL_SERVER_ERROR)
                                            }
                                        }
                                    }
                                    Err(_e) => {
                                        crate::events::operation_failed(
                                            &self.log_trace,
                                            crate::events::OperationStage::HttpForward,
                                            crate::events::FailureReason::Failed,
                                        );
                                        empty_response(StatusCode::INTERNAL_SERVER_ERROR)
                                    }
                                }
                            };
                            res = if let Some(ms) = self.request_timeout_ms {
                                if let Ok(response) = tokio::time::timeout(
                                    std::time::Duration::from_millis(ms),
                                    build_response_fut,
                                )
                                .await
                                {
                                    response
                                } else {
                                    crate::events::operation_degraded(
                                        &self.log_trace,
                                        crate::events::OperationStage::HttpForward,
                                        crate::events::FailureReason::TimedOut,
                                    );
                                    empty_response(StatusCode::GATEWAY_TIMEOUT)
                                }
                            } else {
                                build_response_fut.await
                            };
                        }
                    }
                }
                #[cfg(any())]
                {
                    res = if let Some(tor_client) = self.tor_client {
                        let uri = request.uri();
                        let host = match uri.host() {
                            None => "unknown",
                            Some(host) => host,
                        };

                        let port: u16 = uri.port_u16().unwrap_or_else(|| match uri.scheme_str() {
                            Some("https" | "HTTPS") => 443,
                            _ => 80,
                        });

                        match tor_client.connect((host, port)).await {
                            Ok(stream) => {
                                if port == 443 {
                                    let provider = Arc::new(
                                        product_os_security::quantum_tls_provider(),
                                    );
                                    let tls_connector_builder =
                                        rustls::ClientConfig::builder_with_provider(provider)
                                            .with_protocol_versions(&[&rustls::version::TLS13])
                                            .expect("TLS 1.3 is available in the restricted provider");
                                    let mut root_store = RootCertStore::empty();
                                    root_store.roots = webpki_roots::TLS_SERVER_ROOTS.to_vec();
                                    let tls_connector_config = tls_connector_builder
                                        .with_root_certificates(root_store)
                                        .with_no_client_auth();
                                    let tls_connector = tokio_rustls::TlsConnector::from(Arc::new(
                                        tls_connector_config,
                                    ));

                                    let server_name = match ServerName::try_from(host.to_owned()) {
                                        Ok(sn) => sn,
                                        Err(_e) => {
                                            crate::events::operation_failed(
                                                &self.log_trace,
                                                crate::events::OperationStage::HttpForward,
                                                crate::events::FailureReason::Failed,
                                            );
                                            return Ok(empty_response(StatusCode::BAD_GATEWAY));
                                        }
                                    };
                                    match tls_connector.connect(server_name, stream).await {
                                        Ok(stream) => {
                                            make_stream_request_h2(
                                                request,
                                                stream,
                                                self.log_trace.clone(),
                                            )
                                            .await
                                        }
                                        Err(_e) => {
                                            crate::events::operation_failed(
                                                &self.log_trace,
                                                crate::events::OperationStage::TorDispatch,
                                                crate::events::FailureReason::Failed,
                                            );
                                            empty_response(StatusCode::BAD_GATEWAY)
                                        }
                                    }
                                } else {
                                    make_stream_request_h1(request, stream, self.log_trace.clone())
                                        .await
                                }
                            }
                            Err(_e) => {
                                crate::events::operation_failed(
                                    &self.log_trace,
                                    crate::events::OperationStage::TorDispatch,
                                    crate::events::FailureReason::Failed,
                                );
                                empty_response(StatusCode::BAD_GATEWAY)
                            }
                        }
                    } else {
                        match self.custom_requester {
                            None => {
                                let req_fut = self.client.request(request);
                                match self.request_timeout_ms {
                                    Some(ms) => match tokio::time::timeout(
                                        std::time::Duration::from_millis(ms),
                                        req_fut,
                                    )
                                    .await
                                    {
                                        Ok(Ok(res)) => {
                                            let (parts, body) = res.into_parts();
                                            match body.collect().await {
                                                Ok(collected) => {
                                                    let bytes = collected.to_bytes();
                                                    Response::from_parts(parts, BodyBytes::new(bytes))
                                                }
                                                Err(_e) => {
                                                    crate::events::operation_failed(
                                                        &self.log_trace,
                                                        crate::events::OperationStage::ResponseRead,
                                                        crate::events::FailureReason::Failed,
                                                    );
                                                    empty_response(StatusCode::BAD_GATEWAY)
                                                }
                                            }
                                        }
                                        Ok(Err(_e)) => {
                                            crate::events::operation_failed(
                                                &self.log_trace,
                                                crate::events::OperationStage::HttpForward,
                                                crate::events::FailureReason::Failed,
                                            );
                                            empty_response(StatusCode::BAD_GATEWAY)
                                        }
                                        Err(_) => {
                                            crate::events::operation_degraded(
                                                &self.log_trace,
                                                crate::events::OperationStage::HttpForward,
                                                crate::events::FailureReason::TimedOut,
                                            );
                                            empty_response(StatusCode::GATEWAY_TIMEOUT)
                                        }
                                    },
                                    None => match req_fut.await {
                                        Ok(res) => {
                                            let (parts, body) = res.into_parts();
                                            match body.collect().await {
                                                Ok(collected) => {
                                                    let bytes = collected.to_bytes();
                                                    Response::from_parts(parts, BodyBytes::new(bytes))
                                                }
                                                Err(_e) => {
                                                    crate::events::operation_failed(
                                                        &self.log_trace,
                                                        crate::events::OperationStage::ResponseRead,
                                                        crate::events::FailureReason::Failed,
                                                    );
                                                    empty_response(StatusCode::BAD_GATEWAY)
                                                }
                                            }
                                        }
                                        Err(_e) => {
                                            crate::events::operation_failed(
                                                &self.log_trace,
                                                crate::events::OperationStage::HttpForward,
                                                crate::events::FailureReason::Failed,
                                            );
                                            empty_response(StatusCode::BAD_GATEWAY)
                                        }
                                    },
                                }
                            }
                            Some(custom_requester) => {
                                let build_response_fut = async {
                                    match custom_requester.request_raw(request).await {
                                        Ok(res) => {
                                            let status = res
                                                .try_status()
                                                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
                                            let headers = res.try_get_headers().unwrap_or_default();
                                            match custom_requester.bytes(res).await {
                                                Ok(bytes) => {
                                                    let mut response =
                                                        Response::builder().status(status);
                                                    for (key, value) in headers {
                                                        response = response.header(key, value);
                                                    }
                                                    match response
                                                        .body(BodyBytes::from(Full::new(bytes)))
                                                    {
                                                        Ok(r) => r,
                                                        Err(_e) => {
                                                            crate::events::operation_failed(&self.log_trace, crate::events::OperationStage::HttpForward, crate::events::FailureReason::Failed);
                                                            empty_response(
                                                                StatusCode::INTERNAL_SERVER_ERROR,
                                                            )
                                                        }
                                                    }
                                                }
                                                Err(_e) => {
                                                    crate::events::operation_failed(
                                                        &self.log_trace,
                                                        crate::events::OperationStage::ResponseRead,
                                                        crate::events::FailureReason::Failed,
                                                    );
                                                    empty_response(StatusCode::INTERNAL_SERVER_ERROR)
                                                }
                                            }
                                        }
                                        Err(_e) => {
                                            crate::events::operation_failed(
                                                &self.log_trace,
                                                crate::events::OperationStage::HttpForward,
                                                crate::events::FailureReason::Failed,
                                            );
                                            empty_response(StatusCode::INTERNAL_SERVER_ERROR)
                                        }
                                    }
                                };
                                if let Some(ms) = self.request_timeout_ms {
                                    if let Ok(response) = tokio::time::timeout(
                                        std::time::Duration::from_millis(ms),
                                        build_response_fut,
                                    )
                                    .await
                                    {
                                        response
                                    } else {
                                        crate::events::operation_degraded(
                                            &self.log_trace,
                                            crate::events::OperationStage::HttpForward,
                                            crate::events::FailureReason::TimedOut,
                                        );
                                        empty_response(StatusCode::GATEWAY_TIMEOUT)
                                    }
                                } else {
                                    build_response_fut.await
                                }
                            }
                        }
                    };
                }

                crate::events::phase_returned(&self.log_trace, "upstream_forward", phase);
                let downstream_version = request_original.version().clone();
                let phase = crate::events::phase_start(&self.log_trace);
                let mut response = self
                    .http_handler
                    .handle_response(&ctx, request_original, res)
                    .await;
                crate::events::phase_returned(&self.log_trace, "response_middleware", phase);
                normalize_response_for_downstream(&mut response, downstream_version);
                crate::events::request_completed(
                    &self.log_trace,
                    request_method,
                    request_protocol,
                    response.status().as_u16(),
                    request_started_at
                        .elapsed()
                        .as_millis()
                        .min(u64::MAX as u128) as u64,
                );
                Ok(response)
            }
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    async fn upgrade_connect(
        &self,
        req: &mut Request<BodyBytes>,
    ) -> Result<(Rewind<TokioIo<Upgraded>>, [u8; 1024], usize, [u8; 4]), ProductOSError> {
        match hyper::upgrade::on(req).await {
            Ok(upgraded) => {
                let mut upgraded = TokioIo::new(upgraded);
                let mut buffer = [0; 1024];

                let bytes_read = match upgraded.read(&mut buffer).await {
                    Ok(bytes_read) => bytes_read,
                    Err(e) => {
                        return Err(ProductOSError::GenericError(e.to_string()));
                    }
                };

                let mut first_bytes = [0u8; 4];
                let copy_len = bytes_read.min(4);
                first_bytes[..copy_len].copy_from_slice(&buffer[..copy_len]);

                let upgraded = Rewind::new(
                    upgraded,
                    Bytes::copy_from_slice(buffer[..bytes_read].as_ref()),
                );

                Ok((upgraded, buffer, bytes_read, first_bytes))
            }
            Err(e) => Err(ProductOSError::GenericError(e.to_string())),
        }
    }

    fn process_connect(mut self, mut req: Request<BodyBytes>, authority: Authority) {
        let log_trace = self.log_trace.clone();
        let fut = async move {
            match self.upgrade_connect(&mut req).await {
                Ok((mut upgraded, _buffer, data_len, first_bytes)) => {
                    if data_len == 0 {
                        crate::events::operation_degraded(
                            &log_trace,
                            crate::events::OperationStage::ConnectTunnel,
                            crate::events::FailureReason::Unavailable,
                        );
                        return;
                    }

                    #[cfg(feature = "relay")]
                    let local_automation_connect = self.relay.as_ref().is_some_and(|relay| {
                        authority.port_u16().is_some_and(|port| {
                            let registered_port =
                                relay.is_local_automation_port(port).then_some(port);
                            is_registered_local_automation_authority(&authority, registered_port)
                        })
                    });
                    #[cfg(not(feature = "relay"))]
                    let local_automation_connect = false;
                    let intercept = self
                        .http_handler
                        .should_intercept(&self.context(), &req)
                        .await;
                    if (intercept || local_automation_connect)
                        && (!is_localhost_authority(&authority) || local_automation_connect)
                    {
                        if data_len >= 4 && first_bytes[..4] == *b"GET " {
                            match self
                                .serve_stream(TokioIo::new(upgraded), Scheme::HTTP, authority)
                                .await
                            {
                                Ok(()) => {}
                                Err(_e) => {
                                    crate::events::operation_failed(
                                        &log_trace,
                                        crate::events::OperationStage::WebSocketUpgrade,
                                        crate::events::FailureReason::Failed,
                                    );
                                }
                            }

                            return;
                        }
                        if data_len >= 2 && first_bytes[..2] == *b"\x16\x03" {
                            let server_config = match self.ca.gen_server_config(&authority).await {
                                Ok(cfg) => cfg,
                                Err(_e) => {
                                    crate::events::operation_failed(
                                        &log_trace,
                                        crate::events::OperationStage::Certificate,
                                        crate::events::FailureReason::Failed,
                                    );
                                    return;
                                }
                            };

                            let stream =
                                match TlsAcceptor::from(server_config).accept(upgraded).await {
                                    Ok(stream) => TokioIo::new(stream),
                                    Err(_e) => {
                                        crate::events::operation_failed(
                                            &log_trace,
                                            crate::events::OperationStage::TlsHandshake,
                                            crate::events::FailureReason::Failed,
                                        );
                                        return;
                                    }
                                };

                            if let Err(e) =
                                self.serve_stream(stream, Scheme::HTTPS, authority).await
                            {
                                if !is_expected_peer_disconnect(e.as_ref())
                                    && !e.to_string().starts_with("error shutting down connection")
                                {
                                    crate::events::operation_failed(
                                        &log_trace,
                                        crate::events::OperationStage::ConnectTunnel,
                                        crate::events::FailureReason::Failed,
                                    );
                                }
                            }

                            return;
                        }
                        if data_len >= 1
                            && (first_bytes[0] == 0x81
                                || first_bytes[0] == 0x82
                                || first_bytes[0] == 0x88)
                        {
                            // Websocket data
                            crate::events::operation_degraded(
                                &log_trace,
                                crate::events::OperationStage::WebSocketUpgrade,
                                crate::events::FailureReason::Unavailable,
                            );

                            return;
                        }
                        crate::events::operation_degraded(
                            &log_trace,
                            crate::events::OperationStage::ConnectTunnel,
                            crate::events::FailureReason::Unavailable,
                        );
                    }

                    #[cfg(feature = "relay")]
                    if let Some(relay) = self.relay.as_ref().filter(|_| !local_automation_connect) {
                        let Some(egress_label) = relay.default_egress_label() else {
                            crate::events::operation_failed(
                                &log_trace,
                                crate::events::OperationStage::RelayDispatch,
                                crate::events::FailureReason::Unavailable,
                            );
                            return;
                        };
                        // Opening is deliberately attempted before any local socket is considered.
                        // The byte-stream bridge is owned by the relay transport; a transport
                        // failure closes this CONNECT rather than escaping through direct TCP.
                        let dispatch_id = relay_dispatch_id("proxy-connect");
                        match relay.stream(dispatch_id, authority.as_str(), egress_label, now_ms())
                        {
                            Ok(stream) => {
                                relay_copy_byte_stream(
                                    upgraded,
                                    stream,
                                    _buffer[..data_len].to_vec(),
                                    std::time::Duration::from_millis(
                                        self.request_timeout_ms.unwrap_or(30_000),
                                    ),
                                )
                                .await;
                            }
                            Err(_error) => {
                                crate::events::operation_degraded(
                                    &log_trace,
                                    crate::events::OperationStage::RelayDispatch,
                                    crate::events::FailureReason::Failed,
                                );
                            }
                        }
                        return;
                    }

                    let mut server = match TcpStream::connect(authority.as_ref()).await {
                        Ok(server) => server,
                        Err(_e) => {
                            crate::events::operation_failed(
                                &log_trace,
                                crate::events::OperationStage::ConnectTunnel,
                                crate::events::FailureReason::Failed,
                            );
                            return;
                        }
                    };

                    if tokio::io::copy_bidirectional(&mut upgraded, &mut server)
                        .await
                        .is_err()
                    {
                        crate::events::operation_failed(
                            &log_trace,
                            crate::events::OperationStage::ConnectTunnel,
                            crate::events::FailureReason::Failed,
                        );
                    }
                }
                Err(_e) => {
                    crate::events::operation_failed(
                        &log_trace,
                        crate::events::OperationStage::ConnectUpgrade,
                        crate::events::FailureReason::Failed,
                    );
                }
            }
        };
        tokio::spawn(fut);
    }

    fn upgrade_websocket(self, req: Request<BodyBytes>) -> Response<BodyBytes> {
        let log_trace = self.log_trace.clone();
        #[cfg(feature = "relay")]
        let local_automation = self
            .relay
            .as_ref()
            .is_some_and(|relay| is_registered_local_automation_socket(&req, relay));
        #[cfg(not(feature = "relay"))]
        let local_automation = false;
        #[cfg(feature = "relay")]
        let relay_stream = if !local_automation && should_route_websocket_via_relay(&req) {
            if let Some(relay) = self.relay.as_ref() {
                let Some(egress_label) = relay.default_egress_label() else {
                    crate::events::operation_degraded(
                        &log_trace,
                        crate::events::OperationStage::RelayDispatch,
                        crate::events::FailureReason::Unavailable,
                    );
                    return empty_response(StatusCode::BAD_GATEWAY);
                };
                match relay.websocket(
                    relay_dispatch_id("proxy-websocket"),
                    relay_websocket_request(&req, egress_label),
                    now_ms(),
                ) {
                    Ok(stream) => Some(stream),
                    Err(_error) => {
                        crate::events::operation_degraded(
                            &log_trace,
                            crate::events::OperationStage::RelayDispatch,
                            crate::events::FailureReason::Unavailable,
                        );
                        return empty_response(StatusCode::BAD_GATEWAY);
                    }
                }
            } else {
                None
            }
        } else {
            None
        };
        let req = match prepare_websocket_request(req, local_automation) {
            Ok(req) => req,
            Err(res) => return res,
        };

        let mut upgrade_req = req.clone();
        match hyper_tungstenite::upgrade(&mut upgrade_req, None) {
            Ok((res, websocket)) => {
                let fut = async move {
                    match websocket.await {
                        Ok(ws) => {
                            #[cfg(feature = "relay")]
                            if let Some(relay_stream) = relay_stream {
                                self.handle_relay_websocket(ws, req, relay_stream).await;
                            } else if let Err(_e) = self.handle_websocket(ws, req).await {
                                crate::events::operation_failed(
                                    &log_trace,
                                    crate::events::OperationStage::WebSocketForward,
                                    crate::events::FailureReason::Failed,
                                );
                            }
                            #[cfg(not(feature = "relay"))]
                            if let Err(_e) = self.handle_websocket(ws, req).await {
                                crate::events::operation_failed(
                                    &log_trace,
                                    crate::events::OperationStage::WebSocketForward,
                                    crate::events::FailureReason::Failed,
                                );
                            }
                        }
                        Err(_e) => {
                            crate::events::operation_failed(
                                &log_trace,
                                crate::events::OperationStage::WebSocketUpgrade,
                                crate::events::FailureReason::Failed,
                            );
                        }
                    }
                };

                tokio::spawn(fut);
                let (parts, body) = res.into_parts();
                Response::from_parts(parts, BodyBytes::from(body))
            }
            Err(_e) => {
                crate::events::operation_failed(
                    &log_trace,
                    crate::events::OperationStage::WebSocketUpgrade,
                    crate::events::FailureReason::Failed,
                );
                empty_response(StatusCode::BAD_REQUEST)
            }
        }
    }

    fn upgrade_websocket_h2(self, req: Request<BodyBytes>) -> Response<BodyBytes> {
        let log_trace = self.log_trace.clone();
        #[cfg(feature = "relay")]
        let local_automation = self
            .relay
            .as_ref()
            .is_some_and(|relay| is_registered_local_automation_socket(&req, relay));
        #[cfg(not(feature = "relay"))]
        let local_automation = false;
        #[cfg(feature = "relay")]
        let relay_stream = if !local_automation && should_route_websocket_via_relay(&req) {
            if let Some(relay) = self.relay.as_ref() {
                let Some(egress_label) = relay.default_egress_label() else {
                    crate::events::operation_degraded(
                        &log_trace,
                        crate::events::OperationStage::RelayDispatch,
                        crate::events::FailureReason::Unavailable,
                    );
                    return empty_response(StatusCode::BAD_GATEWAY);
                };
                match relay.websocket(
                    relay_dispatch_id("proxy-websocket-h2"),
                    relay_websocket_request(&req, egress_label),
                    now_ms(),
                ) {
                    Ok(stream) => Some(stream),
                    Err(_error) => {
                        crate::events::operation_degraded(
                            &log_trace,
                            crate::events::OperationStage::RelayDispatch,
                            crate::events::FailureReason::Unavailable,
                        );
                        return empty_response(StatusCode::BAD_GATEWAY);
                    }
                }
            } else {
                None
            }
        } else {
            None
        };
        // RFC 8441: HTTP/2 WebSocket uses CONNECT + :protocol=websocket. The opening
        // handshake does not use Sec-WebSocket-Key / Sec-WebSocket-Accept; after 200
        // the stream carries WebSocket frames directly (state OPEN).
        if req
            .headers()
            .get("sec-websocket-version")
            .map(|v| v.as_bytes())
            != Some(b"13")
            && req
                .headers()
                .get("Sec-WebSocket-Version")
                .map(|v| v.as_bytes())
                != Some(b"13")
        {
            crate::events::operation_failed(
                &log_trace,
                crate::events::OperationStage::ConnectUpgrade,
                crate::events::FailureReason::Failed,
            );
            return empty_response(StatusCode::BAD_REQUEST);
        }

        let mut req = match prepare_websocket_request(req, local_automation) {
            Ok(req) => req,
            Err(res) => return res,
        };

        let on_upgrade = hyper::upgrade::on(&mut req);

        let response = match Response::builder()
            .status(StatusCode::OK)
            .body(BodyBytes::empty())
        {
            Ok(res) => res,
            Err(_e) => {
                crate::events::operation_failed(
                    &log_trace,
                    crate::events::OperationStage::WebSocketUpgrade,
                    crate::events::FailureReason::Failed,
                );
                return empty_response(StatusCode::INTERNAL_SERVER_ERROR);
            }
        };

        let fut = async move {
            match on_upgrade.await {
                Ok(upgraded) => {
                    let ws = WebSocketStream::from_raw_socket(
                        TokioIo::new(upgraded),
                        tungstenite::protocol::Role::Server,
                        None,
                    )
                    .await;

                    #[cfg(feature = "relay")]
                    if let Some(relay_stream) = relay_stream {
                        self.handle_relay_websocket(ws, req, relay_stream).await;
                    } else if let Err(_e) = self.handle_websocket(ws, req).await {
                        crate::events::operation_failed(
                            &log_trace,
                            crate::events::OperationStage::WebSocketUpgrade,
                            crate::events::FailureReason::Failed,
                        );
                    }
                    #[cfg(not(feature = "relay"))]
                    if let Err(_e) = self.handle_websocket(ws, req).await {
                        crate::events::operation_failed(
                            &log_trace,
                            crate::events::OperationStage::WebSocketUpgrade,
                            crate::events::FailureReason::Failed,
                        );
                    }
                }
                Err(_e) => {
                    crate::events::operation_failed(
                        &log_trace,
                        crate::events::OperationStage::WebSocketUpgrade,
                        crate::events::FailureReason::Failed,
                    );
                }
            }
        };

        tokio::spawn(fut);
        response
    }

    async fn handle_websocket(
        self,
        client_socket: WebSocketStream<TokioIo<Upgraded>>,
        req: Request<()>,
    ) -> Result<(), tungstenite::Error> {
        let log_trace = self.log_trace.clone();
        let uri = req.uri().clone();
        let browser_id = req
            .headers()
            .get("WindowID")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let internal = is_local_automation_socket(&req)
            || uri.host().is_some_and(|host| {
                matches!(
                    host,
                    "localhost" | "127.0.0.1" | "bootstrap.local" | "login.local" | "collect.local"
                )
            });
        let connection = Arc::new(WebSocketConnectionContext {
            url: uri.to_string(),
            browser_id,
            internal,
        });
        let upstream_req = prepare_upstream_websocket_client_request(req);

        #[cfg(feature = "rustls_client")]
        let connect_result = tokio_tungstenite::connect_async_tls_with_config(
            upstream_req,
            None,
            false,
            self.websocket_connector,
        )
        .await;

        #[cfg(not(feature = "rustls_client"))]
        let connect_result: Result<
            (
                WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
                tungstenite::handshake::client::Response,
            ),
            tungstenite::Error,
        > = Err(tungstenite::Error::Io(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "quantum Rustls client support is required for outbound WebSockets",
        )));

        let (server_socket, _) = match connect_result {
            Ok(connection) => connection,
            Err(error) => {
                if internal {
                    crate::events::operation_failed(
                        &log_trace,
                        crate::events::OperationStage::ConnectUpgrade,
                        crate::events::FailureReason::Failed,
                    );
                }
                return Err(error);
            }
        };

        let (server_sink, server_stream) = server_socket.split();
        let (client_sink, client_stream) = client_socket.split();
        let InternalProxy {
            websocket_handler, ..
        } = self;

        spawn_message_forwarder(
            server_stream,
            client_sink,
            websocket_handler.clone(),
            log_trace.clone(),
            WebSocketContext::ServerToClient {
                src: uri.clone(),
                dst: self.client_addr,
                connection: connection.clone(),
            },
        );

        spawn_message_forwarder(
            client_stream,
            server_sink,
            websocket_handler,
            log_trace,
            WebSocketContext::ClientToServer {
                src: self.client_addr,
                dst: uri,
                connection,
            },
        );

        Ok(())
    }

    /// Handles an upgraded socket through the relay-owned persistent WebSocket transport.
    #[cfg(feature = "relay")]
    async fn handle_relay_websocket(
        self,
        client_socket: WebSocketStream<TokioIo<Upgraded>>,
        req: Request<()>,
        relay_stream: Box<dyn RelayWebSocketStream>,
    ) {
        let uri = req.uri().clone();
        let browser_id = req
            .headers()
            .get("WindowID")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let internal = is_local_automation_socket(&req)
            || uri.host().is_some_and(|host| {
                matches!(
                    host,
                    "localhost" | "127.0.0.1" | "bootstrap.local" | "login.local" | "collect.local"
                )
            });
        let connection = Arc::new(WebSocketConnectionContext {
            url: uri.to_string(),
            browser_id,
            internal,
        });
        let client_addr = self.client_addr;
        relay_copy_websocket_stream(
            client_socket,
            relay_stream,
            self.websocket_handler,
            WebSocketContext::ClientToServer {
                src: client_addr,
                dst: uri.clone(),
                connection: Arc::clone(&connection),
            },
            WebSocketContext::ServerToClient {
                src: uri,
                dst: client_addr,
                connection,
            },
        )
        .await;
    }

    async fn serve_stream<I>(
        self,
        stream: I,
        scheme: Scheme,
        authority: Authority,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>>
    where
        I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
    {
        let proxy_template = self.clone();
        let service = service_fn(move |mut req| {
            let scheme = scheme.clone();
            let authority = authority.clone();
            let proxy = proxy_template.clone();
            async move {
                if !apply_tunnel_origin(&mut req, &scheme, &authority) {
                    return Ok(empty_response(StatusCode::BAD_REQUEST));
                }
                proxy.proxy(req).await
            }
        });

        self.server
            .serve_connection_with_upgrades(stream, service)
            .await
    }
}

fn is_expected_peer_disconnect(error: &(dyn Error + 'static)) -> bool {
    let mut source = Some(error);
    while let Some(error) = source {
        if let Some(io_error) = error.downcast_ref::<std::io::Error>() {
            return matches!(
                io_error.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::UnexpectedEof
            );
        }
        source = error.source();
    }
    false
}

fn is_expected_websocket_peer_close(error: &tungstenite::Error) -> bool {
    match error {
        tungstenite::Error::ConnectionClosed => true,
        tungstenite::Error::Io(error) => matches!(
            error.kind(),
            std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::BrokenPipe
                | std::io::ErrorKind::UnexpectedEof
        ),
        tungstenite::Error::Protocol(
            tungstenite::error::ProtocolError::ResetWithoutClosingHandshake,
        ) => true,
        _ => false,
    }
}

fn spawn_message_forwarder(
    mut stream: impl Stream<Item = Result<Message, tungstenite::Error>> + Unpin + Send + 'static,
    mut sink: impl Sink<Message, Error = tungstenite::Error> + Unpin + Send + 'static,
    mut handler: impl WebSocketHandler,
    log_trace: LogTrace,
    ctx: WebSocketContext,
) {
    let (direction, internal) = match &ctx {
        WebSocketContext::ClientToServer { connection, .. } => {
            ("client_to_upstream", connection.internal)
        }
        WebSocketContext::ServerToClient { connection, .. } => {
            ("upstream_to_client", connection.internal)
        }
    };
    let fut = async move {
        while let Some(message) = stream.next().await {
            match message {
                Ok(message) => {
                    let Some(message) = handler.handle_message(&ctx, message).await else {
                        continue;
                    };

                    match sink.send(message).await {
                        Err(tungstenite::Error::ConnectionClosed) | Ok(()) => (),
                        Err(e) if is_expected_websocket_peer_close(&e) => (),
                        Err(_e) => {
                            crate::events::websocket_forward_failed(
                                &log_trace, direction, internal,
                            );
                        }
                    }
                }
                Err(e) => {
                    let expected_disconnect = is_expected_websocket_peer_close(&e);
                    if !expected_disconnect {
                        crate::events::websocket_forward_failed(&log_trace, direction, internal);
                        match sink.send(Message::Close(None)).await {
                            Err(tungstenite::Error::ConnectionClosed) | Ok(()) => (),
                            Err(_e) => crate::events::websocket_forward_failed(
                                &log_trace, direction, internal,
                            ),
                        }
                    }
                    break;
                }
            }
        }
    };

    tokio::spawn(fut);
}

#[cfg(any())]
async fn make_stream_request_h2(
    request: Request<BodyBytes>,
    stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    log_trace: LogTrace,
) -> Response<BodyBytes> {
    let handshake_result =
        hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(stream)).await;
    let (mut request_sender, connection) = match handshake_result {
        Ok(val) => val,
        Err(_e) => {
            crate::events::operation_failed(
                &log_trace,
                crate::events::OperationStage::TorDispatch,
                crate::events::FailureReason::Failed,
            );
            return empty_response(StatusCode::BAD_GATEWAY);
        }
    };

    let connection_log_trace = log_trace.clone();
    tokio::spawn(async move {
        if connection.await.is_err() {
            crate::events::operation_failed(
                &connection_log_trace,
                crate::events::OperationStage::TorDispatch,
                crate::events::FailureReason::Failed,
            );
        }
    });

    match request_sender.send_request(request).await {
        Ok(response) => collect_tor_response(response, log_trace).await,
        Err(_e) => {
            crate::events::operation_failed(
                &log_trace,
                crate::events::OperationStage::TorDispatch,
                crate::events::FailureReason::Failed,
            );
            empty_response(StatusCode::BAD_GATEWAY)
        }
    }
}

#[cfg(any())]
async fn make_stream_request_h1(
    request: Request<BodyBytes>,
    stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    log_trace: LogTrace,
) -> Response<BodyBytes> {
    let handshake_result = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await;
    let (mut request_sender, connection) = match handshake_result {
        Ok(val) => val,
        Err(_e) => {
            crate::events::operation_failed(
                &log_trace,
                crate::events::OperationStage::TorDispatch,
                crate::events::FailureReason::Failed,
            );
            return empty_response(StatusCode::BAD_GATEWAY);
        }
    };

    let connection_log_trace = log_trace.clone();
    tokio::spawn(async move {
        if connection.await.is_err() {
            crate::events::operation_failed(
                &connection_log_trace,
                crate::events::OperationStage::TorDispatch,
                crate::events::FailureReason::Failed,
            );
        }
    });

    match request_sender.send_request(request).await {
        Ok(response) => collect_tor_response(response, log_trace).await,
        Err(_e) => {
            crate::events::operation_failed(
                &log_trace,
                crate::events::OperationStage::TorDispatch,
                crate::events::FailureReason::Failed,
            );
            empty_response(StatusCode::BAD_GATEWAY)
        }
    }
}

#[cfg(any())]
async fn collect_tor_response(
    response: Response<hyper::body::Incoming>,
    log_trace: LogTrace,
) -> Response<BodyBytes> {
    let (parts, mut response_body) = response.into_parts();

    let mut full_bytes = vec![];

    while let Some(frame) = response_body.frame().await {
        let bytes = match frame {
            Ok(frame) => frame.into_data().unwrap_or_else(|_e| {
                crate::events::operation_degraded(
                    &log_trace,
                    crate::events::OperationStage::ResponseRead,
                    crate::events::FailureReason::Unavailable,
                );
                Bytes::new()
            }),
            Err(_e) => {
                crate::events::operation_failed(
                    &log_trace,
                    crate::events::OperationStage::ResponseRead,
                    crate::events::FailureReason::Failed,
                );
                Bytes::new()
            }
        };
        full_bytes.append(&mut bytes.to_vec());
    }

    Response::from_parts(parts, BodyBytes::new(Bytes::from(full_bytes)))
}

#[cfg(test)]
mod accept_encoding_tests {
    use super::*;

    #[test]
    fn websocket_diagnostics_keep_only_host_and_safe_window_id() {
        let connection = WebSocketConnectionContext {
            url: "wss://bootstrap.local/secret/path?token=hidden".into(),
            browser_id: Some("Window_123-abc".into()),
            internal: true,
        };
        assert_eq!(
            websocket_diagnostic_fields(&connection),
            ("bootstrap.local".into(), "Window_123-abc".into())
        );

        let connection = WebSocketConnectionContext {
            url: "wss://bootstrap.local/private?data=hidden".into(),
            browser_id: Some("invalid/window".into()),
            internal: true,
        };
        assert_eq!(
            websocket_diagnostic_fields(&connection),
            ("bootstrap.local".into(), "unknown".into())
        );
    }

    #[test]
    fn intercepted_origin_form_request_keeps_the_connect_scheme_and_authority() {
        let scheme: Scheme = "https".parse().unwrap();
        let authority: Authority = "example.com:443".parse().unwrap();
        let mut request = Request::builder().uri("/v1/path?x=1").body(()).unwrap();

        assert!(apply_tunnel_origin(&mut request, &scheme, &authority));
        assert_eq!(
            request.uri().to_string(),
            "https://example.com:443/v1/path?x=1"
        );
    }

    #[test]
    fn intercepted_absolute_request_preserves_its_origin() {
        let scheme: Scheme = "https".parse().unwrap();
        let authority: Authority = "tunnel.example:443".parse().unwrap();
        let mut request = Request::builder()
            .uri("https://coalesced.example/v1")
            .body(())
            .unwrap();

        assert!(apply_tunnel_origin(&mut request, &scheme, &authority));
        assert_eq!(request.uri().to_string(), "https://coalesced.example/v1");
    }

    #[cfg(feature = "relay")]
    #[test]
    fn relay_diagnostics_include_only_a_normalized_destination_host() {
        let uri: Uri = "https://ChatGPT.com/account/login?email=user%40example.com#form"
            .parse()
            .unwrap();
        assert_eq!(relay_diagnostic_host(&uri), "chatgpt.com");

        let relative: Uri = "/health?token=secret".parse().unwrap();
        assert_eq!(relay_diagnostic_host(&relative), "unknown");
    }

    #[cfg(feature = "relay")]
    #[test]
    fn relay_failure_diagnostics_classify_transport_state_without_logging_error_text() {
        use product_os_relay::{RelayError, RelayErrorCode};

        assert_eq!(
            relay_diagnostic_failure_kind(&RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "selected relay client has no active transport",
            )),
            "selected_client_transport_missing"
        );
        assert_eq!(
            relay_diagnostic_failure_kind(&RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "no eligible relay client for HTTP: all matching clients unavailable",
            )),
            "no_eligible_client"
        );
        for (reason, expected) in [
            ("no live clients are connected", "no_live_clients"),
            (
                "no live client advertises the required capability",
                "no_operation_capable_clients",
            ),
            (
                "no live client satisfies the route's required capabilities",
                "required_capability_mismatch",
            ),
            (
                "the requested mobile client is unavailable, draining, or at capacity",
                "affinity_client_unavailable_or_at_capacity",
            ),
            (
                "all matching clients are draining, at capacity, or already tried",
                "matching_clients_draining_or_at_capacity",
            ),
        ] {
            let error = RelayError::new(
                RelayErrorCode::ClientUnavailable,
                format!("no eligible relay client for HTTP: {reason} (1 live, 1 capable, 1 matching); direct fallback is disabled"),
            );
            assert_eq!(relay_diagnostic_failure_kind(&error), expected);
        }

        let untrusted_detail = RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "private path /account/login?token=must-not-appear",
        );
        let diagnostic = relay_diagnostic_failure_kind(&untrusted_detail);
        assert_eq!(diagnostic, "client_unavailable_other");
        assert!(!diagnostic.contains("private"));
        assert!(!diagnostic.contains("token"));
    }

    #[cfg(feature = "relay")]
    #[test]
    fn relay_dispatch_reuses_only_a_bounded_safe_browser_request_id() {
        let mut headers = hyper::HeaderMap::new();
        headers.insert("RequestID", "Abc_123-xYz".parse().unwrap());
        assert_eq!(relay_dispatch_id_for_request(&headers), "Abc_123-xYz");

        headers.insert("RequestID", "invalid/request-id".parse().unwrap());
        let generated = relay_dispatch_id_for_request(&headers);
        assert!(generated.starts_with("proxy-"));
        assert!(!generated.contains('/'));

        headers.insert("RequestID", "x".repeat(65).parse().unwrap());
        assert!(relay_dispatch_id_for_request(&headers).starts_with("proxy-"));
    }

    #[cfg(feature = "relay")]
    #[test]
    fn relay_requests_remove_hop_by_hop_and_connection_nominated_headers() {
        let mut headers = hyper::HeaderMap::new();
        headers.insert("connection", "close, x-hop".parse().unwrap());
        headers.insert("host", "example.com".parse().unwrap());
        headers.insert("content-length", "17".parse().unwrap());
        headers.insert("x-hop", "remove-me".parse().unwrap());
        headers.insert("authorization", "Bearer test".parse().unwrap());
        let forwarded = relay_request_headers(&headers, false);
        assert_eq!(
            forwarded,
            vec![("authorization".into(), "Bearer test".into())]
        );
    }

    #[cfg(feature = "relay")]
    #[test]
    fn relay_websocket_requests_leave_generated_handshake_headers_to_the_client() {
        let mut headers = hyper::HeaderMap::new();
        headers.insert("connection", "Upgrade".parse().unwrap());
        headers.insert("upgrade", "websocket".parse().unwrap());
        headers.insert("sec-websocket-key", "client-generated".parse().unwrap());
        headers.insert("sec-websocket-version", "13".parse().unwrap());
        headers.insert("sec-websocket-protocol", "chat".parse().unwrap());
        let forwarded = relay_request_headers(&headers, true);
        assert_eq!(
            forwarded,
            vec![("sec-websocket-protocol".into(), "chat".into())]
        );
    }

    #[cfg(feature = "relay")]
    #[test]
    fn relay_websocket_target_uses_websocket_scheme_for_tls_and_cleartext_origins() {
        let https = Request::builder()
            .uri("https://example.com/socket?channel=1")
            .body(())
            .unwrap();
        let http = Request::builder()
            .uri("http://example.com/socket")
            .body(())
            .unwrap();
        let websocket = Request::builder()
            .uri("wss://example.com/socket")
            .body(())
            .unwrap();

        assert_eq!(
            relay_websocket_target(&https),
            "wss://example.com/socket?channel=1"
        );
        assert_eq!(relay_websocket_target(&http), "ws://example.com/socket");
        assert_eq!(
            relay_websocket_target(&websocket),
            "wss://example.com/socket"
        );
    }

    #[cfg(feature = "relay")]
    #[test]
    fn local_automation_looking_websocket_is_not_trusted_without_port_registration() {
        let local = Request::builder()
            .uri("wss://localhost:9595/socket_endpoint")
            .body(())
            .unwrap();
        let remote = Request::builder()
            .uri("wss://example.com/socket")
            .body(())
            .unwrap();
        assert!(should_route_websocket_via_relay(&local));
        assert!(should_route_websocket_via_relay(&remote));
    }

    #[cfg(feature = "relay")]
    #[test]
    fn only_registered_local_automation_ports_force_connect_interception() {
        let local: Authority = "localhost:9595".parse().unwrap();
        let loopback_ip: Authority = "127.0.0.1:9595".parse().unwrap();
        let unrelated_local: Authority = "localhost:9999".parse().unwrap();
        let remote: Authority = "example.com:443".parse().unwrap();

        assert!(is_registered_local_automation_authority(&local, Some(9595)));
        assert!(is_registered_local_automation_authority(
            &loopback_ip,
            Some(9595)
        ));
        assert!(!is_registered_local_automation_authority(&local, None));
        assert!(!is_registered_local_automation_authority(
            &unrelated_local,
            Some(9595)
        ));
        assert!(!is_registered_local_automation_authority(
            &remote,
            Some(9595)
        ));
    }

    #[test]
    fn only_registered_loopback_automation_websocket_uses_plain_upstream() {
        let local = Request::builder()
            .uri("https://localhost:9595/private-route")
            .body(BodyBytes::empty())
            .unwrap();
        let local = prepare_websocket_request(local, true).unwrap();
        assert_eq!(local.uri().scheme_str(), Some("ws"));
        assert_eq!(local.uri().host(), Some("localhost"));
        assert_eq!(local.uri().port_u16(), Some(9595));

        let unregistered = Request::builder()
            .uri("https://localhost:9595/private-route")
            .body(BodyBytes::empty())
            .unwrap();
        let unregistered = prepare_websocket_request(unregistered, false).unwrap();
        assert_eq!(unregistered.uri().scheme_str(), Some("wss"));

        let website = Request::builder()
            .uri("https://chat.example/socket")
            .body(BodyBytes::empty())
            .unwrap();
        let website = prepare_websocket_request(website, true).unwrap();
        assert_eq!(website.uri().scheme_str(), Some("wss"));
    }

    #[test]
    fn strips_hop_by_hop_headers_from_http2_responses() {
        let mut response = Response::new(BodyBytes::empty());
        let headers = response.headers_mut();
        headers.insert("connection", "close".parse().unwrap());
        headers.insert("keep-alive", "timeout=5".parse().unwrap());
        headers.insert("proxy-connection", "keep-alive".parse().unwrap());
        headers.insert("transfer-encoding", "chunked".parse().unwrap());
        headers.insert("upgrade", "websocket".parse().unwrap());
        headers.insert("content-type", "image/png".parse().unwrap());

        normalize_response_for_downstream(&mut response, Version::HTTP_2);

        for name in [
            "connection",
            "keep-alive",
            "proxy-connection",
            "transfer-encoding",
            "upgrade",
        ] {
            assert!(
                response.headers().get(name).is_none(),
                "{name} was retained"
            );
        }
        assert_eq!(response.headers().get("content-type").unwrap(), "image/png");
    }

    #[test]
    fn strips_transfer_encoding_from_buffered_http1_responses() {
        let mut response = Response::new(BodyBytes::empty());
        response
            .headers_mut()
            .insert("transfer-encoding", "chunked".parse().unwrap());
        response
            .headers_mut()
            .insert("content-length", "0".parse().unwrap());

        normalize_response_for_downstream(&mut response, Version::HTTP_11);

        assert!(response.headers().get("transfer-encoding").is_none());
        assert_eq!(response.headers().get("content-length").unwrap(), "0");
    }

    #[test]
    fn none_compression_preserves_client_accept_encoding() {
        let mut request = Request::builder()
            .uri("http://127.0.0.1:5173/")
            .header("accept-encoding", "br, zstd")
            .body(BodyBytes::empty())
            .unwrap();

        set_accept_encoding(&mut request, crate::config::NetworkProxyCompression::None);

        assert_eq!(
            request
                .headers()
                .get("accept-encoding")
                .and_then(|v| v.to_str().ok()),
            Some("br, zstd")
        );
    }

    #[test]
    fn gzip_compression_replaces_client_accept_encoding() {
        let mut request = Request::builder()
            .uri("http://example.com/")
            .header("accept-encoding", "br, zstd")
            .body(BodyBytes::empty())
            .unwrap();

        set_accept_encoding(&mut request, crate::config::NetworkProxyCompression::Gzip);

        assert_eq!(
            request
                .headers()
                .get("accept-encoding")
                .and_then(|v| v.to_str().ok()),
            Some("gzip")
        );
    }
}

#[cfg(all(test, feature = "relay"))]
mod relay_connect_tests {
    use super::*;
    use product_os_relay::protocol::{WebSocketDirection, WebSocketFrame, WebSocketOpcode};
    use product_os_relay::proxy::{ByteStream, WebSocketStream as RelayWebSocketStream};
    use product_os_relay::{RelayError, RelayErrorCode};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Duration;
    use tokio::io::AsyncReadExt;
    use tokio_tungstenite::{accept_async, client_async};

    #[derive(Default)]
    struct StreamState {
        writes: Vec<Vec<u8>>,
        response: Option<Vec<u8>>,
        closed: bool,
    }

    struct ScriptedStream(Arc<Mutex<StreamState>>);

    impl ByteStream for ScriptedStream {
        fn write(&mut self, bytes: &[u8]) -> Result<(), RelayError> {
            self.0
                .lock()
                .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "test lock poisoned"))?
                .writes
                .push(bytes.to_vec());
            Ok(())
        }

        fn read(&mut self, _maximum: usize) -> Result<Vec<u8>, RelayError> {
            Ok(self
                .0
                .lock()
                .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "test lock poisoned"))?
                .response
                .take()
                .unwrap_or_default())
        }

        fn close(&mut self) -> Result<(), RelayError> {
            self.0
                .lock()
                .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "test lock poisoned"))?
                .closed = true;
            Ok(())
        }
    }

    #[tokio::test]
    async fn relay_connect_forwards_classifier_prefix_and_target_reply() {
        let state = Arc::new(Mutex::new(StreamState {
            response: Some(b"target reply".to_vec()),
            ..StreamState::default()
        }));
        let (bridge, mut client) = tokio::io::duplex(1024);
        let bridge_task = tokio::spawn(relay_copy_byte_stream(
            bridge,
            Box::new(ScriptedStream(Arc::clone(&state))),
            b"classified prefix".to_vec(),
            Duration::from_millis(100),
        ));

        let mut reply = vec![0; b"target reply".len()];
        client.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply, b"target reply");
        tokio::time::timeout(Duration::from_secs(1), bridge_task)
            .await
            .expect("bridge should close after target EOF")
            .unwrap();

        let state = state.lock().unwrap();
        assert_eq!(state.writes, vec![b"classified prefix".to_vec()]);
        assert!(state.closed);
    }

    #[derive(Default)]
    struct HalfCloseState {
        writes: Vec<Vec<u8>>,
        write_closed: bool,
        response_sent: bool,
        closed: bool,
    }

    struct HalfCloseStream(Arc<(Mutex<HalfCloseState>, Condvar)>);

    impl ByteStream for HalfCloseStream {
        fn write(&mut self, bytes: &[u8]) -> Result<(), RelayError> {
            let (state, _) = &*self.0;
            state
                .lock()
                .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "test lock poisoned"))?
                .writes
                .push(bytes.to_vec());
            Ok(())
        }

        fn read(&mut self, _maximum: usize) -> Result<Vec<u8>, RelayError> {
            let (state, ready) = &*self.0;
            let mut state = state
                .lock()
                .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "test lock poisoned"))?;
            while !state.write_closed && !state.closed {
                state = ready.wait(state).map_err(|_| {
                    RelayError::new(RelayErrorCode::StreamError, "test lock poisoned")
                })?;
            }
            if state.response_sent || state.closed {
                return Ok(Vec::new());
            }
            state.response_sent = true;
            Ok(b"final target reply".to_vec())
        }

        fn try_clone(&self) -> Result<Box<dyn ByteStream>, RelayError> {
            Ok(Box::new(Self(Arc::clone(&self.0))))
        }

        fn shutdown_write(&mut self) -> Result<(), RelayError> {
            let (state, ready) = &*self.0;
            state
                .lock()
                .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "test lock poisoned"))?
                .write_closed = true;
            ready.notify_all();
            Ok(())
        }

        fn close(&mut self) -> Result<(), RelayError> {
            let (state, ready) = &*self.0;
            state
                .lock()
                .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "test lock poisoned"))?
                .closed = true;
            ready.notify_all();
            Ok(())
        }
    }

    #[tokio::test]
    async fn relay_connect_keeps_target_reads_open_after_client_write_half_close() {
        let state = Arc::new((Mutex::new(HalfCloseState::default()), Condvar::new()));
        let (bridge, mut client) = tokio::io::duplex(1024);
        let bridge_task = tokio::spawn(relay_copy_byte_stream(
            bridge,
            Box::new(HalfCloseStream(Arc::clone(&state))),
            Vec::new(),
            Duration::from_millis(100),
        ));

        client.write_all(b"request body").await.unwrap();
        client.shutdown().await.unwrap();
        let mut reply = vec![0; b"final target reply".len()];
        client.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply, b"final target reply");
        tokio::time::timeout(Duration::from_secs(1), bridge_task)
            .await
            .expect("bridge should finish after target EOF")
            .unwrap();

        let state = state.0.lock().unwrap();
        assert_eq!(state.writes, vec![b"request body".to_vec()]);
        assert!(state.write_closed);
        assert!(state.closed);
    }

    #[derive(Default)]
    struct WebSocketState {
        sent: Vec<WebSocketFrame>,
        response_sent: bool,
        closed: bool,
    }

    struct ScriptedWebSocket {
        state: Arc<(Mutex<WebSocketState>, Condvar)>,
    }

    impl RelayWebSocketStream for ScriptedWebSocket {
        fn send(&mut self, frame: WebSocketFrame) -> Result<(), RelayError> {
            let (state, ready) = &*self.state;
            state
                .lock()
                .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "test lock poisoned"))?
                .sent
                .push(frame);
            ready.notify_all();
            Ok(())
        }

        fn receive(&mut self) -> Result<Option<WebSocketFrame>, RelayError> {
            let (state, ready) = &*self.state;
            let mut state = state
                .lock()
                .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "test lock poisoned"))?;
            while state.sent.is_empty() && !state.closed {
                state = ready.wait(state).map_err(|_| {
                    RelayError::new(RelayErrorCode::StreamError, "test lock poisoned")
                })?;
            }
            if state.response_sent || state.closed {
                return Ok(None);
            }
            state.response_sent = true;
            Ok(Some(WebSocketFrame {
                dispatch_id: "relay-dispatch".into(),
                direction: WebSocketDirection::Response,
                sequence: 0,
                opcode: WebSocketOpcode::Binary,
                payload_base64: STANDARD.encode(b"target-frame"),
                close_code: None,
                close_reason: None,
                terminal: false,
            }))
        }

        fn try_clone(&self) -> Result<Box<dyn RelayWebSocketStream>, RelayError> {
            Ok(Box::new(Self {
                state: Arc::clone(&self.state),
            }))
        }

        fn close(&mut self, _reason: Option<String>) -> Result<(), RelayError> {
            let (state, ready) = &*self.state;
            state
                .lock()
                .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "test lock poisoned"))?
                .closed = true;
            ready.notify_all();
            Ok(())
        }
    }

    #[derive(Clone)]
    struct Passthrough;
    impl WebSocketHandler for Passthrough {}

    #[tokio::test]
    async fn relay_websocket_bridge_forwards_binary_frames_without_direct_target_access() {
        let (client_io, proxy_io) = tokio::io::duplex(4096);
        let (client_result, proxy_result) = tokio::join!(
            client_async("ws://relay.test/socket", client_io),
            accept_async(proxy_io),
        );
        let (mut client, _) = client_result.unwrap();
        let proxy_socket = proxy_result.unwrap();
        let state = Arc::new((Mutex::new(WebSocketState::default()), Condvar::new()));
        let connection = Arc::new(WebSocketConnectionContext {
            url: "wss://target.example/socket".into(),
            browser_id: None,
            internal: false,
        });
        let client_addr = "127.0.0.1:40123".parse().unwrap();
        let bridge = tokio::spawn(relay_copy_websocket_stream(
            proxy_socket,
            Box::new(ScriptedWebSocket {
                state: Arc::clone(&state),
            }),
            Passthrough,
            WebSocketContext::ClientToServer {
                src: client_addr,
                dst: "wss://target.example/socket".parse().unwrap(),
                connection: Arc::clone(&connection),
            },
            WebSocketContext::ServerToClient {
                src: "wss://target.example/socket".parse().unwrap(),
                dst: client_addr,
                connection,
            },
        ));

        client
            .send(Message::Binary(b"client-frame".to_vec().into()))
            .await
            .unwrap();
        let response = client.next().await.unwrap().unwrap();
        assert_eq!(response, Message::Binary(b"target-frame".to_vec().into()));
        tokio::time::timeout(Duration::from_secs(1), bridge)
            .await
            .expect("relay WebSocket bridge should finish after target EOF")
            .unwrap();

        let state = state.0.lock().unwrap();
        assert_eq!(state.sent.len(), 1);
        assert_eq!(state.sent[0].direction, WebSocketDirection::Request);
        assert_eq!(state.sent[0].sequence, 0);
        assert_eq!(state.sent[0].opcode, WebSocketOpcode::Binary);
        assert_eq!(
            state.sent[0].payload_base64,
            STANDARD.encode(b"client-frame")
        );
    }
}
