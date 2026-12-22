#![forbid(unsafe_code)]
#![deny(missing_docs)]

//! Tauri-independent state and protocol core for the native Product OS relay client.
//!
//! Socket and platform hosts own their I/O loops. This crate owns the security-sensitive
//! enrollment credential lifecycle and emits only typed relay protocol frames.

mod gateway_endpoints;
#[cfg(feature = "observability")]
mod observability;
#[cfg(feature = "observability")]
pub use observability::ObservedNativeRequestExecutor;

pub use gateway_endpoints::{GatewayEndpoint, GatewayEndpointSet};

use product_os_relay::direct::{
    DirectDialRole, DirectPathCandidate, DirectPeerEndpoint, TurnRestCredentials,
};
use product_os_relay::protocol::{
    Capabilities, ClientKind, RelayMessage, WebSocketDirection, WebSocketFrame,
    MAX_UDP_DATAGRAM_BYTES,
};
use product_os_relay::token::{RelayTokenClaims, RelayTokenVerifier};
use product_os_relay::{RelayError, RelayErrorCode};
use rustls_pki_types::pem::PemObject;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

// Leave ample room for protocol metadata and base64 expansion inside the one-mebibyte relay
// frame limit. This also bounds the amount of response data held by any one outbound frame.
const MAX_RELAY_STREAM_CHUNK_BYTES: usize = 64 * 1024;
/// Default maximum HTTP response body buffered by a native relay participant (64 MiB).
pub const DEFAULT_MAX_HTTP_RESPONSE_BYTES: usize = 64 * 1024 * 1024;
/// Default maximum HTTP request body accepted by a native relay participant (64 MiB).
pub const DEFAULT_MAX_HTTP_REQUEST_BYTES: usize =
    product_os_relay::protocol::DEFAULT_MAX_HTTP_BODY_BYTES as usize;
const MAX_UNACKNOWLEDGED_HEARTBEATS: u8 = 3;
const MAX_NATIVE_REQUESTS_IN_FLIGHT: usize = 128;

/// Builds a native relay request with the canonical HTTPS origin of its WSS gateway.
///
/// Native WebSocket clients do not synthesize an `Origin` header. Sending an explicit
/// gateway-derived origin lets deployments keep a strict WSS origin allowlist while
/// distinguishing this trusted native client from browser pages.
pub fn native_gateway_origin_request(
    gateway_url: &str,
) -> Result<tokio_tungstenite::tungstenite::http::Request<()>, RelayError> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::http::header::ORIGIN;
    use tokio_tungstenite::tungstenite::http::HeaderValue;

    let mut origin_url = url::Url::parse(gateway_url).map_err(|_| {
        RelayError::new(
            RelayErrorCode::InvalidMessage,
            "relay gateway URL is invalid",
        )
    })?;
    if origin_url.scheme() != "wss"
        || !origin_url.username().is_empty()
        || origin_url.password().is_some()
        || origin_url.host_str().is_none()
    {
        return Err(RelayError::new(
            RelayErrorCode::InvalidMessage,
            "relay gateway URL must be a credential-free WSS endpoint",
        ));
    }
    origin_url.set_scheme("https").map_err(|_| {
        RelayError::new(
            RelayErrorCode::InvalidMessage,
            "relay gateway URL has an invalid origin",
        )
    })?;
    let origin = origin_url.origin().ascii_serialization();
    let mut request = gateway_url.into_client_request().map_err(|_| {
        RelayError::new(
            RelayErrorCode::InvalidMessage,
            "relay gateway URL cannot form a WebSocket request",
        )
    })?;
    request.headers_mut().insert(
        ORIGIN,
        HeaderValue::from_str(&origin).map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidMessage,
                "relay gateway origin is invalid",
            )
        })?,
    );
    Ok(request)
}

/// Records whether the prior heartbeat probe was still awaiting an acknowledgement when the
/// next probe interval arrived. Lifetime telemetry counters deliberately do not participate:
/// a historical dropped acknowledgement must not poison a later healthy WSS session.
fn advance_heartbeat_probe(awaiting_acknowledgement: &mut bool, missed_probes: &mut u8) -> bool {
    if *awaiting_acknowledgement {
        *missed_probes = missed_probes.saturating_add(1);
    }
    *awaiting_acknowledgement = true;
    *missed_probes >= MAX_UNACKNOWLEDGED_HEARTBEATS
}

/// Clears the per-session watchdog once any current heartbeat acknowledgement arrives.
fn acknowledge_heartbeat_probe(awaiting_acknowledgement: &mut bool, missed_probes: &mut u8) {
    *awaiting_acknowledgement = false;
    *missed_probes = 0;
}

/// Completion returned by a blocking native I/O operation to the WSS owner task.
///
/// Only the WSS owner writes protocol frames. Blocking workers report completion here so a slow
/// target operation cannot stall heartbeats, relay control, or other browser traffic.
enum TcpWorkerEvent {
    HttpResponse {
        dispatch_id: String,
        request_byte_count: usize,
        result: Result<NativeResponse, RelayError>,
    },
    WebSocketOpened {
        dispatch_id: String,
        result: Result<Box<dyn NativeWebSocketSession>, RelayError>,
    },
    Opened {
        dispatch_id: String,
        result: Result<NativeTcpBridge, RelayError>,
    },
    Operation {
        dispatch_id: String,
        operation: TcpOperation,
        result: Result<TcpOperationResult, RelayError>,
    },
    Read {
        dispatch_id: String,
        result: Result<Vec<u8>, RelayError>,
    },
    UdpOpened {
        dispatch_id: String,
        result: Result<NativeUdpBridge, RelayError>,
    },
    UdpSent {
        dispatch_id: String,
        byte_count: usize,
        result: Result<(), RelayError>,
    },
    UdpReceived {
        dispatch_id: String,
        result: Result<Vec<u8>, RelayError>,
    },
}

/// One ordered operation for a native raw-TCP bridge.
///
/// Only write-side operations use this queue. Reads use a cloned native TCP handle so TLS writes
/// can continue while the target is waiting to produce its next response.
enum TcpOperation {
    Write { sequence: u64, bytes: Vec<u8> },
    HalfCloseWrite,
    Close,
}

enum TcpOperationResult {
    Written { byte_count: usize },
    Closed,
}

fn start_next_tcp_operation(
    dispatch_id: &str,
    tcp_streams: &mut HashMap<String, NativeTcpBridge>,
    tcp_operations: &mut HashMap<String, VecDeque<TcpOperation>>,
    tcp_inflight: &mut HashSet<String>,
    worker_tx: &tokio::sync::mpsc::UnboundedSender<TcpWorkerEvent>,
) {
    if tcp_inflight.contains(dispatch_id) {
        return;
    }
    let Some(operation) = tcp_operations
        .get_mut(dispatch_id)
        .and_then(VecDeque::pop_front)
    else {
        return;
    };
    let Some(stream) = tcp_streams
        .get(dispatch_id)
        .and_then(|stream| stream.try_clone().ok())
    else {
        // The open operation has not completed yet. Put the work back; its completion starts it.
        tcp_operations
            .entry(dispatch_id.to_owned())
            .or_default()
            .push_front(operation);
        return;
    };
    tcp_inflight.insert(dispatch_id.to_owned());
    let worker_tx = worker_tx.clone();
    let dispatch_id = dispatch_id.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut stream = stream;
        let result = match &operation {
            TcpOperation::Write { bytes, .. } => {
                stream.write(bytes).map(|()| TcpOperationResult::Written {
                    byte_count: bytes.len(),
                })
            }
            TcpOperation::HalfCloseWrite | TcpOperation::Close => {
                stream.close_write().map(|()| TcpOperationResult::Closed)
            }
        };
        let _ = worker_tx.send(TcpWorkerEvent::Operation {
            dispatch_id,
            operation,
            result,
        });
    });
}

/// Starts one blocking receive for a connected UDP association. A receive handle is independent
/// from send handles so target-initiated QUIC packets are forwarded even while the proxy is idle.
fn start_next_udp_receive(
    dispatch_id: &str,
    udp_sockets: &HashMap<String, NativeUdpBridge>,
    udp_receives_inflight: &mut HashSet<String>,
    worker_tx: &tokio::sync::mpsc::UnboundedSender<TcpWorkerEvent>,
) {
    if !udp_receives_inflight.insert(dispatch_id.to_owned()) {
        return;
    }
    let Some(socket) = udp_sockets
        .get(dispatch_id)
        .and_then(|socket| socket.try_clone().ok())
    else {
        udp_receives_inflight.remove(dispatch_id);
        return;
    };
    let dispatch_id = dispatch_id.to_owned();
    let worker_tx = worker_tx.clone();
    tokio::task::spawn_blocking(move || {
        let _ = worker_tx.send(TcpWorkerEvent::UdpReceived {
            dispatch_id,
            result: socket.receive(MAX_UDP_DATAGRAM_BYTES),
        });
    });
}

/// Runs a native WSS session using injected request execution and target-token validation.
///
/// This session intentionally does not persist the short-lived gateway session. Reconnecting
/// always repeats enrollment with the secure-store bearer, allowing gateway-side revocation to
/// take effect immediately.
pub async fn serve_wss_session<S: SecureStorage>(
    client: &mut NativeRelayClient<S>,
    gateway_url: &str,
    validator: &dyn RelayTokenValidator,
    executor: &dyn NativeRequestExecutor,
) -> Result<(), RelayError> {
    let (_sender, mut lifecycle) = tokio::sync::watch::channel(LifecycleEvent::Foreground);
    serve_wss_session_with_lifecycle(client, gateway_url, validator, executor, &mut lifecycle).await
}

/// Runs one native WSS session while accepting host lifecycle transitions.
///
/// This keeps platform lifecycle forwarding outside the transport implementation. Background
/// transitions drain the client, foreground transitions reconnect for a fresh gateway session,
/// and stop transitions revoke the local enrollment and close the session immediately.
pub async fn serve_wss_session_with_lifecycle<S: SecureStorage>(
    client: &mut NativeRelayClient<S>,
    gateway_url: &str,
    validator: &dyn RelayTokenValidator,
    executor: &dyn NativeRequestExecutor,
    lifecycle: &mut tokio::sync::watch::Receiver<LifecycleEvent>,
) -> Result<(), RelayError> {
    let environment_ca = std::env::var_os("PRODUCT_OS_RELAY_CA_CERT")
        .map(std::fs::read)
        .transpose()
        .map_err(|_| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "could not read relay CA certificate",
            )
        })?;
    serve_wss_session_with_lifecycle_with_ca(
        client,
        gateway_url,
        validator,
        executor,
        lifecycle,
        environment_ca.as_deref(),
    )
    .await
}

/// Runs one native WSS session with an optional deployment-provided PEM root certificate.
///
/// Hosts must obtain this certificate only from an authenticated deployment bootstrap response.
pub async fn serve_wss_session_with_lifecycle_with_ca<S: SecureStorage>(
    client: &mut NativeRelayClient<S>,
    gateway_url: &str,
    validator: &dyn RelayTokenValidator,
    executor: &dyn NativeRequestExecutor,
    lifecycle: &mut tokio::sync::watch::Receiver<LifecycleEvent>,
    relay_ca_pem: Option<&[u8]>,
) -> Result<(), RelayError> {
    serve_wss_session_with_lifecycle_with_ca_and_direct_offer(
        client,
        gateway_url,
        validator,
        executor,
        lifecycle,
        relay_ca_pem,
        None,
        None,
    )
    .await
}

/// Runs one native WSS session with an optional direct-peer offer executor.
///
/// The executor is platform owned because it manages peer-key storage, mutual
/// TLS, QUIC lifecycle, and mobile background policy. The generic relay client
/// only passes authenticated control-plane data and never exposes it to a
/// WebView.
pub async fn serve_wss_session_with_lifecycle_with_ca_and_direct_offer<S: SecureStorage>(
    client: &mut NativeRelayClient<S>,
    gateway_url: &str,
    validator: &dyn RelayTokenValidator,
    executor: &dyn NativeRequestExecutor,
    lifecycle: &mut tokio::sync::watch::Receiver<LifecycleEvent>,
    relay_ca_pem: Option<&[u8]>,
    _direct_offer_executor: Option<&dyn NativeDirectTunnelExecutor>,
    direct_advertisement: Option<&DirectPeerEndpoint>,
) -> Result<(), RelayError> {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::Message;

    let request = native_gateway_origin_request(gateway_url)?;
    let mut roots = rustls::RootCertStore::empty();
    if let Some(certificate) = relay_ca_pem {
        let certificate =
            rustls_pki_types::CertificateDer::from_pem_slice(certificate).map_err(|_| {
                RelayError::new(
                    RelayErrorCode::InvalidToken,
                    "relay CA certificate is not PEM",
                )
            })?;
        roots.add(certificate).map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidToken,
                "relay CA certificate is invalid",
            )
        })?;
    } else {
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    }
    let provider = Arc::new(product_os_security::quantum_tls_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidToken,
                "relay TLS protocol configuration is invalid",
            )
        })?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connection = tokio_tungstenite::connect_async_tls_with_config(
        request,
        None,
        false,
        Some(tokio_tungstenite::Connector::Rustls(Arc::new(config))),
    )
    .await;
    let (mut socket, _) = connection.map_err(native_wss_connect_error)?;
    send_wire(&mut socket, client.hello()?).await?;
    send_wire(&mut socket, client.enrollment_frame()?).await?;
    const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);
    let mut heartbeat = tokio::time::interval(HEARTBEAT_INTERVAL);
    // A successful data-plane flow does not prove that the control channel still reaches the
    // gateway. Track acknowledgements independently so a half-open mobile WebSocket is actively
    // retired and re-enrolled instead of being presented as a healthy relay indefinitely.
    let mut unacknowledged_heartbeats = 0_u8;
    let mut heartbeat_acknowledgement_pending = false;
    let mut tcp_streams = HashMap::<String, NativeTcpBridge>::new();
    let mut tcp_request_sequences = HashMap::<String, u64>::new();
    // The next sequence accepted into the per-stream operation queue. This prevents accepting
    // two concurrent browser writes with the same sequence before either one reaches the socket.
    let mut tcp_queued_request_sequences = HashMap::<String, u64>::new();
    let mut tcp_response_sequences = HashMap::<String, u64>::new();
    let mut tcp_operations = HashMap::<String, VecDeque<TcpOperation>>::new();
    let mut tcp_inflight = HashSet::<String>::new();
    let mut tcp_reads_inflight = HashSet::<String>::new();
    let mut udp_sockets = HashMap::<String, NativeUdpBridge>::new();
    let mut udp_request_sequences = HashMap::<String, u64>::new();
    let mut udp_response_sequences = HashMap::<String, u64>::new();
    let mut udp_receives_inflight = HashSet::<String>::new();
    let (tcp_worker_tx, mut tcp_worker_rx) = tokio::sync::mpsc::unbounded_channel();
    let mut websocket_streams = HashMap::<String, Box<dyn NativeWebSocketSession>>::new();
    let mut websocket_request_sequences = HashMap::<String, u64>::new();
    let mut websocket_response_sequences = HashMap::<String, u64>::new();
    let mut native_requests_inflight = HashSet::<String>::new();
    let mut pending_http_request_bodies = HashMap::<String, (u64, Vec<u8>)>::new();
    heartbeat.tick().await;
    loop {
        let frame = tokio::select! {
            Some(event) = tcp_worker_rx.recv() => {
                match event {
                    TcpWorkerEvent::HttpResponse { dispatch_id, request_byte_count, result } => {
                        native_requests_inflight.remove(&dispatch_id);
                        match result {
                            Ok(response) => {
                                client.record_sent(request_byte_count);
                                client.record_received(response.body.len());
                                let mut frames = vec![RelayMessage::ResponseMetadata {
                                    dispatch_id: dispatch_id.clone(),
                                    status: response.status,
                                    headers: response.headers,
                                }];
                                frames.extend(response_stream_chunks(&dispatch_id, &response.body));
                                frames.push(RelayMessage::Complete {
                                    dispatch_id,
                                    status: Some(response.status),
                                });
                                for frame in frames {
                                    send_active_wire(&mut socket, client, frame).await?;
                                }
                            }
                            Err(error) => send_active_wire(&mut socket, client, RelayMessage::Error {
                                dispatch_id: Some(dispatch_id), code: error.code, message: error.message,
                            }).await?,
                        }
                    }
                    TcpWorkerEvent::WebSocketOpened { dispatch_id, result } => {
                        native_requests_inflight.remove(&dispatch_id);
                        match result {
                            Ok(stream) => {
                                websocket_streams.insert(dispatch_id.clone(), stream);
                                websocket_request_sequences.insert(dispatch_id.clone(), 0);
                                websocket_response_sequences.insert(dispatch_id.clone(), 0);
                                send_active_wire(&mut socket, client, RelayMessage::ResponseMetadata {
                                    dispatch_id,
                                    status: 101,
                                    headers: Vec::new(),
                                }).await?;
                            }
                            Err(error) => send_active_wire(&mut socket, client, RelayMessage::Error {
                                dispatch_id: Some(dispatch_id), code: error.code, message: error.message,
                            }).await?,
                        }
                    }
                    TcpWorkerEvent::Opened { dispatch_id, result } => match result {
                        Ok(stream) => {
                            tcp_streams.insert(dispatch_id.clone(), stream);
                            tcp_request_sequences.insert(dispatch_id.clone(), 0);
                            tcp_queued_request_sequences.insert(dispatch_id.clone(), 0);
                            tcp_response_sequences.insert(dispatch_id.clone(), 0);
                            tcp_operations.entry(dispatch_id.clone()).or_default();
                            send_active_wire(&mut socket, client, RelayMessage::RawTcpOpened { dispatch_id }).await?;
                        }
                        Err(error) => send_active_wire(&mut socket, client, RelayMessage::Error {
                            dispatch_id: Some(dispatch_id), code: error.code, message: error.message,
                        }).await?,
                    },
                    TcpWorkerEvent::Operation { dispatch_id, operation, result } => {
                        tcp_inflight.remove(&dispatch_id);
                        // A gateway cancellation can arrive while a blocking target operation is
                        // in flight. Its result must not recreate that cancelled dispatch.
                        if !tcp_operations.contains_key(&dispatch_id) {
                            continue;
                        }
                        match (operation, result) {
                            (TcpOperation::Write { sequence, .. }, Ok(TcpOperationResult::Written { byte_count })) => {
                                let expected = tcp_request_sequences.get(&dispatch_id).copied().unwrap_or(0);
                                if sequence == expected {
                                    client.record_sent(byte_count);
                                    tcp_request_sequences.insert(dispatch_id.clone(), expected.saturating_add(1));
                                } else {
                                    send_active_wire(&mut socket, client, RelayMessage::Error {
                                        dispatch_id: Some(dispatch_id.clone()), code: RelayErrorCode::StreamError,
                                        message: "raw TCP write sequence is invalid".into(),
                                    }).await?;
                                }
                            }
                            (TcpOperation::HalfCloseWrite, Ok(TcpOperationResult::Closed)) => {}
                            (TcpOperation::Close, Ok(TcpOperationResult::Closed)) => {
                                tcp_streams.remove(&dispatch_id);
                                tcp_operations.remove(&dispatch_id);
                                tcp_request_sequences.remove(&dispatch_id);
                                tcp_queued_request_sequences.remove(&dispatch_id);
                                tcp_response_sequences.remove(&dispatch_id);
                                send_active_wire(&mut socket, client, RelayMessage::Complete {
                                    dispatch_id,
                                    status: None,
                                }).await?;
                                continue;
                            }
                            (_, Err(error)) => send_active_wire(&mut socket, client, RelayMessage::Error {
                                dispatch_id: Some(dispatch_id.clone()), code: error.code, message: error.message,
                            }).await?,
                            _ => send_active_wire(&mut socket, client, RelayMessage::Error {
                                dispatch_id: Some(dispatch_id.clone()), code: RelayErrorCode::StreamError,
                                message: "native TCP worker returned an unexpected result".into(),
                            }).await?,
                        }
                        start_next_tcp_operation(&dispatch_id, &mut tcp_streams, &mut tcp_operations, &mut tcp_inflight, &tcp_worker_tx);
                    }
                    TcpWorkerEvent::Read { dispatch_id, result } => {
                        tcp_reads_inflight.remove(&dispatch_id);
                        if !tcp_operations.contains_key(&dispatch_id) {
                            continue;
                        }
                        match result {
                            Ok(bytes) => {
                                client.record_received(bytes.len());
                                let sequence = tcp_response_sequences.get(&dispatch_id).copied().unwrap_or(0);
                                tcp_response_sequences.insert(dispatch_id.clone(), sequence.saturating_add(1));
                                send_active_wire(&mut socket, client, RelayMessage::StreamChunk {
                                    dispatch_id,
                                    direction: product_os_relay::protocol::StreamDirection::Response,
                                    sequence,
                                    data_base64: base64_encode(&bytes),
                                }).await?;
                            }
                            Err(error) => send_active_wire(&mut socket, client, RelayMessage::Error {
                                dispatch_id: Some(dispatch_id), code: error.code, message: error.message,
                            }).await?,
                        }
                    }
                    TcpWorkerEvent::UdpOpened { dispatch_id, result } => match result {
                        Ok(udp_socket) => {
                            udp_sockets.insert(dispatch_id.clone(), udp_socket);
                            udp_request_sequences.insert(dispatch_id.clone(), 0);
                            udp_response_sequences.insert(dispatch_id.clone(), 0);
                            send_active_wire(&mut socket, client, RelayMessage::UdpOpened { dispatch_id }).await?;
                            let ids = udp_sockets.keys().cloned().collect::<Vec<_>>();
                            for id in ids { start_next_udp_receive(&id, &udp_sockets, &mut udp_receives_inflight, &tcp_worker_tx); }
                        }
                        Err(error) => send_active_wire(&mut socket, client, RelayMessage::Error { dispatch_id: Some(dispatch_id), code: error.code, message: error.message }).await?,
                    },
                    TcpWorkerEvent::UdpSent { dispatch_id, byte_count, result } => match result {
                        Ok(()) => client.record_sent(byte_count),
                        Err(error) => send_active_wire(&mut socket, client, RelayMessage::Error { dispatch_id: Some(dispatch_id), code: error.code, message: error.message }).await?,
                    },
                    TcpWorkerEvent::UdpReceived { dispatch_id, result } => {
                        udp_receives_inflight.remove(&dispatch_id);
                        if !udp_sockets.contains_key(&dispatch_id) { continue; }
                        match result {
                        Ok(bytes) => {
                            client.record_received(bytes.len());
                            let sequence = udp_response_sequences.get(&dispatch_id).copied().unwrap_or(0);
                            udp_response_sequences.insert(dispatch_id.clone(), sequence.saturating_add(1));
                            send_active_wire(&mut socket, client, RelayMessage::UdpDatagram { dispatch_id: dispatch_id.clone(), direction: product_os_relay::protocol::StreamDirection::Response, sequence, data_base64: base64_encode(&bytes) }).await?;
                        }
                        Err(error) if error.code == RelayErrorCode::Timeout => {},
                        Err(error) => send_active_wire(&mut socket, client, RelayMessage::Error { dispatch_id: Some(dispatch_id.clone()), code: error.code, message: error.message }).await?,
                        }
                        start_next_udp_receive(&dispatch_id, &udp_sockets, &mut udp_receives_inflight, &tcp_worker_tx);
                    }
                }
                continue;
            }
            lifecycle_changed = lifecycle.changed() => {
                if lifecycle_changed.is_err() {
                    return Err(RelayError::new(
                        RelayErrorCode::ClientUnavailable,
                        "native relay lifecycle controller closed",
                    ));
                }
                client.handle_lifecycle_event(*lifecycle.borrow_and_update())?;
                if matches!(client.state(), ClientState::Stopped | ClientState::Revoked | ClientState::Offline) {
                    return Ok(());
                }
                continue;
            }
            _ = heartbeat.tick() => {
                if client.gateway_session_expired(now_ms()) {
                    client.prepare_reconnect();
                    return Err(RelayError::new(
                        RelayErrorCode::Timeout,
                        "native relay gateway session expired",
                    ));
                }
                if advance_heartbeat_probe(
                    &mut heartbeat_acknowledgement_pending,
                    &mut unacknowledged_heartbeats,
                ) {
                    client.prepare_reconnect();
                    return Err(RelayError::new(
                        RelayErrorCode::ClientUnavailable,
                        "native relay heartbeat acknowledgements timed out after three probes; the gateway may be unreachable, the network may be filtering WebSockets, or the Packet Tunnel may have been suspended",
                    ));
                }
                send_active_wire(&mut socket, client, RelayMessage::Heartbeat { timestamp_ms: now_ms() }).await?;
                client.record_heartbeat_sent();
                let dispatch_ids = websocket_streams.keys().cloned().collect::<Vec<_>>();
                for dispatch_id in dispatch_ids {
                    let Some(stream) = websocket_streams.remove(&dispatch_id) else {
                        continue;
                    };
                    let (stream, result) = run_native_websocket_worker(stream, |stream| stream.poll()).await?;
                    websocket_streams.insert(dispatch_id.clone(), stream);
                    if let Some(frame) = result? {
                        let message = native_websocket_response(
                            &dispatch_id,
                            &mut websocket_response_sequences,
                            frame,
                        )?;
                        send_active_wire(&mut socket, client, message).await?;
                    }
                }
                continue;
            }
            frame = socket.next() => match frame {
                Some(Ok(frame)) => frame,
                Some(Err(_)) | None => return Err(RelayError::new(RelayErrorCode::ClientUnavailable, "native relay WSS session closed")),
            },
        };
        let bytes = match frame {
            Message::Text(text) => text.as_bytes().to_vec(),
            Message::Binary(bytes) => bytes.to_vec(),
            Message::Close(_) => return Ok(()),
            _ => continue,
        };
        let message =
            RelayMessage::decode(&bytes, product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES)?;
        if client.state() == ClientState::Enrolling
            && matches!(
                message,
                RelayMessage::EnrollmentAccepted { .. }
                    | RelayMessage::Error {
                        dispatch_id: None,
                        ..
                    }
            )
        {
            client.accept_enrollment(message)?;
            if let Some(endpoint) = direct_advertisement {
                let advertisement = client.direct_endpoint_advertisement(endpoint.clone())?;
                send_active_wire(&mut socket, client, advertisement).await?;
            }
            continue;
        }
        match message {
            RelayMessage::HeartbeatAck { acknowledged_at_ms } => {
                client.record_heartbeat_acknowledged(acknowledged_at_ms);
                acknowledge_heartbeat_probe(
                    &mut heartbeat_acknowledgement_pending,
                    &mut unacknowledged_heartbeats,
                );
            }
            RelayMessage::GatewayHeartbeat { nonce, .. } => {
                send_active_wire(
                    &mut socket,
                    client,
                    RelayMessage::GatewayHeartbeatAck {
                        nonce,
                        received_at_ms: now_ms(),
                    },
                )
                .await?;
                client.record_gateway_heartbeat_acknowledged();
            }
            RelayMessage::RequestBodyChunk {
                dispatch_id,
                sequence,
                data_base64,
            } => {
                let result = base64_decode(&data_base64).and_then(|bytes| {
                    let (next_sequence, body) = pending_http_request_bodies
                        .entry(dispatch_id.clone())
                        .or_insert_with(|| (0, Vec::new()));
                    if sequence != *next_sequence
                        || bytes.is_empty()
                        || bytes.len() > product_os_relay::protocol::MAX_HTTP_BODY_CHUNK_BYTES
                        || body.len().saturating_add(bytes.len())
                            > executor.maximum_request_body_bytes()
                    {
                        return Err(RelayError::new(
                            RelayErrorCode::SizeLimitExceeded,
                            "HTTP request body chunks exceed configured limits",
                        ));
                    }
                    *next_sequence = next_sequence.saturating_add(1);
                    body.extend_from_slice(&bytes);
                    Ok(())
                });
                if let Err(error) = result {
                    pending_http_request_bodies.remove(&dispatch_id);
                    send_active_wire(
                        &mut socket,
                        client,
                        RelayMessage::Error {
                            dispatch_id: Some(dispatch_id),
                            code: error.code,
                            message: error.message,
                        },
                    )
                    .await?;
                }
            }
            RelayMessage::ExecuteRequest {
                dispatch_id,
                relay_token,
                method,
                target,
                headers,
                body_base64,
                body_length,
                websocket: true,
                deadline_ms,
            } => {
                let received_at_ms = now_ms();
                if relay_client_diagnostics_enabled() {
                    eprintln!(
                        "[relay-client] execute received operation=websocket dispatch_id={} deadline_lag_ms={} in_flight={}",
                        dispatch_id,
                        received_at_ms.saturating_sub(deadline_ms),
                        native_requests_inflight.len()
                    );
                }
                let admission = if client.state() != ClientState::Active {
                    Err(RelayError::new(
                        RelayErrorCode::CapabilityDenied,
                        "native relay is draining and cannot accept new dispatches",
                    ))
                } else if received_at_ms > deadline_ms {
                    Err(RelayError::new(
                        RelayErrorCode::Timeout,
                        "WebSocket handshake deadline elapsed",
                    ))
                } else {
                    validator.validate(&relay_token, &method, &target)
                };
                match admission {
                    Err(error) => {
                        send_active_wire(
                            &mut socket,
                            client,
                            RelayMessage::Error {
                                dispatch_id: Some(dispatch_id),
                                code: error.code,
                                message: error.message,
                            },
                        )
                        .await?
                    }
                    Ok(()) => {
                        let body = match if body_length.is_none() {
                            base64_decode(&body_base64)
                        } else {
                            Err(RelayError::new(
                                RelayErrorCode::InvalidMessage,
                                "WebSocket handshake cannot use a streamed HTTP body",
                            ))
                        } {
                            Ok(body) => body,
                            Err(error) => {
                                send_active_wire(
                                    &mut socket,
                                    client,
                                    RelayMessage::Error {
                                        dispatch_id: Some(dispatch_id),
                                        code: error.code,
                                        message: error.message,
                                    },
                                )
                                .await?;
                                continue;
                            }
                        };
                        if native_requests_inflight.len() >= MAX_NATIVE_REQUESTS_IN_FLIGHT
                            || !native_requests_inflight.insert(dispatch_id.clone())
                        {
                            send_active_wire(
                                &mut socket,
                                client,
                                RelayMessage::Error {
                                    dispatch_id: Some(dispatch_id),
                                    code: RelayErrorCode::ClientAtCapacity,
                                    message: "native relay request capacity is exhausted".into(),
                                },
                            )
                            .await?;
                            continue;
                        }
                        if let Some(executor) = executor.clone_for_background_work() {
                            let worker_tx = tcp_worker_tx.clone();
                            tokio::task::spawn_blocking(move || {
                                let result =
                                    executor.open_websocket(&method, &target, &headers, &body);
                                let _ = worker_tx.send(TcpWorkerEvent::WebSocketOpened {
                                    dispatch_id,
                                    result,
                                });
                            });
                        } else {
                            let result = executor.open_websocket(&method, &target, &headers, &body);
                            native_requests_inflight.remove(&dispatch_id);
                            match result {
                                Ok(stream) => {
                                    websocket_streams.insert(dispatch_id.clone(), stream);
                                    websocket_request_sequences.insert(dispatch_id.clone(), 0);
                                    websocket_response_sequences.insert(dispatch_id.clone(), 0);
                                    send_active_wire(
                                        &mut socket,
                                        client,
                                        RelayMessage::ResponseMetadata {
                                            dispatch_id,
                                            status: 101,
                                            headers: Vec::new(),
                                        },
                                    )
                                    .await?;
                                }
                                Err(error) => {
                                    send_active_wire(
                                        &mut socket,
                                        client,
                                        RelayMessage::Error {
                                            dispatch_id: Some(dispatch_id),
                                            code: error.code,
                                            message: error.message,
                                        },
                                    )
                                    .await?
                                }
                            }
                        }
                    }
                }
            }
            RelayMessage::ExecuteRequest {
                ref dispatch_id,
                ref relay_token,
                ref method,
                ref target,
                ref headers,
                ref body_base64,
                body_length,
                websocket: false,
                deadline_ms,
                ..
            } => {
                let dispatch_id = dispatch_id.clone();
                let received_at_ms = now_ms();
                if relay_client_diagnostics_enabled() {
                    eprintln!(
                        "[relay-client] execute received operation=http dispatch_id={} deadline_lag_ms={} in_flight={}",
                        dispatch_id,
                        received_at_ms.saturating_sub(deadline_ms),
                        native_requests_inflight.len()
                    );
                }
                let admission = if client.state() != ClientState::Active {
                    Err(RelayError::new(
                        RelayErrorCode::CapabilityDenied,
                        "native relay is draining and cannot accept new dispatches",
                    ))
                } else if received_at_ms > deadline_ms {
                    Err(RelayError::new(
                        RelayErrorCode::Timeout,
                        "HTTP request deadline elapsed",
                    ))
                } else {
                    validator.validate(relay_token, method, target)
                };
                match admission {
                    Err(error) => {
                        send_active_wire(
                            &mut socket,
                            client,
                            RelayMessage::Error {
                                dispatch_id: Some(dispatch_id),
                                code: error.code,
                                message: error.message,
                            },
                        )
                        .await?
                    }
                    Ok(()) => {
                        let body = match body_length {
                            Some(expected_length) => {
                                match pending_http_request_bodies.remove(&dispatch_id) {
                                    Some((_, body))
                                        if body.len() as u64 == expected_length
                                            && body_base64.is_empty() =>
                                    {
                                        body
                                    }
                                    _ => {
                                        send_active_wire(
                                        &mut socket,
                                        client,
                                        RelayMessage::Error {
                                            dispatch_id: Some(dispatch_id),
                                            code: RelayErrorCode::InvalidMessage,
                                            message: "HTTP request body chunks do not match the declared length".into(),
                                        },
                                    )
                                    .await?;
                                        continue;
                                    }
                                }
                            }
                            None => match base64_decode(body_base64) {
                                Ok(body) => body,
                                Err(error) => {
                                    send_active_wire(
                                        &mut socket,
                                        client,
                                        RelayMessage::Error {
                                            dispatch_id: Some(dispatch_id),
                                            code: error.code,
                                            message: error.message,
                                        },
                                    )
                                    .await?;
                                    continue;
                                }
                            },
                        };
                        if native_requests_inflight.len() >= MAX_NATIVE_REQUESTS_IN_FLIGHT
                            || !native_requests_inflight.insert(dispatch_id.clone())
                        {
                            send_active_wire(
                                &mut socket,
                                client,
                                RelayMessage::Error {
                                    dispatch_id: Some(dispatch_id),
                                    code: RelayErrorCode::ClientAtCapacity,
                                    message: "native relay request capacity is exhausted".into(),
                                },
                            )
                            .await?;
                            continue;
                        }
                        if let Some(executor) = executor.clone_for_background_work() {
                            let worker_tx = tcp_worker_tx.clone();
                            let method = method.clone();
                            let target = target.clone();
                            let headers = headers.clone();
                            let request_byte_count = body.len();
                            tokio::task::spawn_blocking(move || {
                                let execution_started = std::time::Instant::now();
                                let result =
                                    executor.execute(&method, &target, &headers, &body, false);
                                if relay_client_diagnostics_enabled() {
                                    let outcome = match &result {
                                        Ok(response) => format!("http_status={}", response.status),
                                        Err(error) => format!("error_code={:?}", error.code),
                                    };
                                    eprintln!(
                                        "[relay-client] execute finished operation=http dispatch_id={} elapsed_ms={} {}",
                                        dispatch_id,
                                        execution_started.elapsed().as_millis(),
                                        outcome
                                    );
                                }
                                let _ = worker_tx.send(TcpWorkerEvent::HttpResponse {
                                    dispatch_id,
                                    request_byte_count,
                                    result,
                                });
                            });
                        } else {
                            native_requests_inflight.remove(&dispatch_id);
                            match client.execute_request(message, validator, executor) {
                                Ok(frames) => {
                                    for frame in frames {
                                        send_active_wire(&mut socket, client, frame).await?;
                                    }
                                }
                                Err(error) => {
                                    send_active_wire(
                                        &mut socket,
                                        client,
                                        RelayMessage::Error {
                                            dispatch_id: Some(dispatch_id),
                                            code: error.code,
                                            message: error.message,
                                        },
                                    )
                                    .await?
                                }
                            }
                        }
                    }
                }
            }
            RelayMessage::WebSocketFrame { frame } => {
                let dispatch_id = frame.dispatch_id.clone();
                let result = if frame.direction != WebSocketDirection::Request {
                    Err(RelayError::new(
                        RelayErrorCode::StreamError,
                        "native client accepts only gateway-to-target WebSocket frames",
                    ))
                } else {
                    frame
                        .validate(product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES)
                        .and_then(|()| {
                            let expected = websocket_request_sequences
                                .get(&dispatch_id)
                                .copied()
                                .unwrap_or(0);
                            if frame.sequence != expected {
                                return Err(RelayError::new(
                                    RelayErrorCode::StreamError,
                                    "native WebSocket request sequence is invalid",
                                ));
                            }
                            let stream =
                                websocket_streams.remove(&dispatch_id).ok_or_else(|| {
                                    RelayError::new(
                                        RelayErrorCode::StreamError,
                                        "WebSocket frame has no open target session",
                                    )
                                })?;
                            Ok((stream, expected))
                        })
                };
                match result {
                    Ok((stream, expected)) => {
                        let (stream, result) =
                            run_native_websocket_worker(stream, move |stream| stream.send(frame))
                                .await?;
                        websocket_streams.insert(dispatch_id.clone(), stream);
                        let frames = result?;
                        websocket_request_sequences
                            .insert(dispatch_id.clone(), expected.saturating_add(1));
                        for frame in frames {
                            let message = native_websocket_response(
                                &dispatch_id,
                                &mut websocket_response_sequences,
                                frame,
                            )?;
                            send_active_wire(&mut socket, client, message).await?;
                        }
                    }
                    Err(error) => {
                        send_active_wire(
                            &mut socket,
                            client,
                            RelayMessage::Error {
                                dispatch_id: Some(dispatch_id),
                                code: error.code,
                                message: error.message,
                            },
                        )
                        .await?
                    }
                }
            }
            RelayMessage::OpenTcp {
                dispatch_id,
                relay_token,
                authority,
                deadline_ms,
            } => {
                if client.state() != ClientState::Active {
                    send_active_wire(
                        &mut socket,
                        client,
                        RelayMessage::Error {
                            dispatch_id: Some(dispatch_id),
                            code: RelayErrorCode::CapabilityDenied,
                            message: "native relay is draining and cannot accept new dispatches"
                                .into(),
                        },
                    )
                    .await?;
                    continue;
                }
                if now_ms() > deadline_ms {
                    send_active_wire(
                        &mut socket,
                        client,
                        RelayMessage::Error {
                            dispatch_id: Some(dispatch_id),
                            code: RelayErrorCode::Timeout,
                            message: "raw TCP open deadline elapsed".into(),
                        },
                    )
                    .await?;
                    continue;
                }
                // Opening a target can wait on DNS or TCP for up to thirty seconds. Return its
                // result through the worker channel rather than pausing this WSS loop, which
                // must remain free to serve other browser connections and heartbeats.
                if let Err(error) = validator.validate(&relay_token, "CONNECT", &authority) {
                    send_active_wire(
                        &mut socket,
                        client,
                        RelayMessage::Error {
                            dispatch_id: Some(dispatch_id),
                            code: error.code,
                            message: error.message,
                        },
                    )
                    .await?;
                    continue;
                }
                let worker_tx = tcp_worker_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let result =
                        NativeTcpBridge::connect_validated(&authority, Duration::from_secs(30));
                    let _ = worker_tx.send(TcpWorkerEvent::Opened {
                        dispatch_id,
                        result,
                    });
                });
            }
            RelayMessage::OpenUdp {
                dispatch_id,
                relay_token,
                authority,
                deadline_ms,
            } => {
                if client.state() != ClientState::Active || now_ms() > deadline_ms {
                    send_active_wire(
                        &mut socket,
                        client,
                        RelayMessage::Error {
                            dispatch_id: Some(dispatch_id),
                            code: if now_ms() > deadline_ms {
                                RelayErrorCode::Timeout
                            } else {
                                RelayErrorCode::CapabilityDenied
                            },
                            message: "UDP open is not available for this relay state".into(),
                        },
                    )
                    .await?;
                    continue;
                }
                if let Err(error) = validator.validate(&relay_token, "UDP", &authority) {
                    send_active_wire(
                        &mut socket,
                        client,
                        RelayMessage::Error {
                            dispatch_id: Some(dispatch_id),
                            code: error.code,
                            message: error.message,
                        },
                    )
                    .await?;
                    continue;
                }
                let worker_tx = tcp_worker_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let result =
                        NativeUdpBridge::connect_validated(&authority, Duration::from_secs(30));
                    let _ = worker_tx.send(TcpWorkerEvent::UdpOpened {
                        dispatch_id,
                        result,
                    });
                });
            }
            RelayMessage::UdpDatagram {
                dispatch_id,
                direction: product_os_relay::protocol::StreamDirection::Request,
                sequence,
                data_base64,
            } => {
                let Some(socket_handle) = udp_sockets
                    .get(&dispatch_id)
                    .and_then(|socket| socket.try_clone().ok())
                else {
                    send_active_wire(
                        &mut socket,
                        client,
                        RelayMessage::Error {
                            dispatch_id: Some(dispatch_id),
                            code: RelayErrorCode::StreamError,
                            message: "UDP datagram has no open association".into(),
                        },
                    )
                    .await?;
                    continue;
                };
                let expected = udp_request_sequences
                    .get(&dispatch_id)
                    .copied()
                    .unwrap_or(0);
                if sequence != expected {
                    send_active_wire(
                        &mut socket,
                        client,
                        RelayMessage::Error {
                            dispatch_id: Some(dispatch_id),
                            code: RelayErrorCode::StreamError,
                            message: "UDP datagram sequence is invalid".into(),
                        },
                    )
                    .await?;
                    continue;
                }
                let bytes = base64_decode(&data_base64)?;
                if bytes.len() > MAX_UDP_DATAGRAM_BYTES {
                    send_active_wire(
                        &mut socket,
                        client,
                        RelayMessage::Error {
                            dispatch_id: Some(dispatch_id),
                            code: RelayErrorCode::FrameTooLarge,
                            message: "UDP datagram exceeds maximum payload".into(),
                        },
                    )
                    .await?;
                    continue;
                }
                udp_request_sequences.insert(dispatch_id.clone(), expected.saturating_add(1));
                let worker_tx = tcp_worker_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let result = socket_handle.send(&bytes);
                    let _ = worker_tx.send(TcpWorkerEvent::UdpSent {
                        dispatch_id,
                        byte_count: bytes.len(),
                        result,
                    });
                });
            }
            RelayMessage::StreamChunk {
                dispatch_id,
                direction: product_os_relay::protocol::StreamDirection::Request,
                sequence,
                data_base64,
                ..
            } => {
                let bytes = base64_decode(&data_base64)?;
                if !tcp_operations.contains_key(&dispatch_id) {
                    send_active_wire(
                        &mut socket,
                        client,
                        RelayMessage::Error {
                            dispatch_id: Some(dispatch_id),
                            code: RelayErrorCode::StreamError,
                            message: "raw TCP write has no open stream".into(),
                        },
                    )
                    .await?;
                    continue;
                }
                let expected = tcp_queued_request_sequences
                    .get(&dispatch_id)
                    .copied()
                    .unwrap_or(0);
                if sequence != expected {
                    send_active_wire(
                        &mut socket,
                        client,
                        RelayMessage::Error {
                            dispatch_id: Some(dispatch_id),
                            code: RelayErrorCode::StreamError,
                            message: "raw TCP write sequence is invalid".into(),
                        },
                    )
                    .await?;
                    continue;
                }
                tcp_queued_request_sequences
                    .insert(dispatch_id.clone(), expected.saturating_add(1));
                tcp_operations
                    .entry(dispatch_id.clone())
                    .or_default()
                    .push_back(TcpOperation::Write { sequence, bytes });
                start_next_tcp_operation(
                    &dispatch_id,
                    &mut tcp_streams,
                    &mut tcp_operations,
                    &mut tcp_inflight,
                    &tcp_worker_tx,
                );
            }
            RelayMessage::RawTcp {
                dispatch_id,
                operation: product_os_relay::protocol::RawTcpOperation::Read,
            } => {
                if !tcp_operations.contains_key(&dispatch_id) {
                    send_active_wire(
                        &mut socket,
                        client,
                        RelayMessage::Error {
                            dispatch_id: Some(dispatch_id),
                            code: RelayErrorCode::StreamError,
                            message: "raw TCP read has no open stream".into(),
                        },
                    )
                    .await?;
                } else {
                    if !tcp_reads_inflight.insert(dispatch_id.clone()) {
                        send_active_wire(
                            &mut socket,
                            client,
                            RelayMessage::Error {
                                dispatch_id: Some(dispatch_id),
                                code: RelayErrorCode::StreamError,
                                message: "raw TCP dispatch already has a pending read".into(),
                            },
                        )
                        .await?;
                        continue;
                    }
                    let Some(mut stream) = tcp_streams
                        .get(&dispatch_id)
                        .and_then(|stream| stream.try_clone().ok())
                    else {
                        tcp_reads_inflight.remove(&dispatch_id);
                        send_active_wire(
                            &mut socket,
                            client,
                            RelayMessage::Error {
                                dispatch_id: Some(dispatch_id),
                                code: RelayErrorCode::StreamError,
                                message: "raw TCP read has no open stream".into(),
                            },
                        )
                        .await?;
                        continue;
                    };
                    let worker_tx = tcp_worker_tx.clone();
                    tokio::task::spawn_blocking(move || {
                        let result = stream.read(64 * 1024);
                        let _ = worker_tx.send(TcpWorkerEvent::Read {
                            dispatch_id,
                            result,
                        });
                    });
                }
            }
            RelayMessage::RawTcp {
                dispatch_id,
                operation: product_os_relay::protocol::RawTcpOperation::HalfCloseWrite,
            } => {
                if !tcp_operations.contains_key(&dispatch_id) {
                    send_active_wire(
                        &mut socket,
                        client,
                        RelayMessage::Error {
                            dispatch_id: Some(dispatch_id),
                            code: RelayErrorCode::StreamError,
                            message: "raw TCP half-close has no open stream".into(),
                        },
                    )
                    .await?;
                } else {
                    tcp_operations
                        .entry(dispatch_id.clone())
                        .or_default()
                        .push_back(TcpOperation::HalfCloseWrite);
                    start_next_tcp_operation(
                        &dispatch_id,
                        &mut tcp_streams,
                        &mut tcp_operations,
                        &mut tcp_inflight,
                        &tcp_worker_tx,
                    );
                }
            }
            RelayMessage::RawTcp {
                dispatch_id,
                operation: product_os_relay::protocol::RawTcpOperation::Close,
            } => {
                if tcp_operations.contains_key(&dispatch_id) {
                    tcp_operations
                        .entry(dispatch_id.clone())
                        .or_default()
                        .push_back(TcpOperation::Close);
                    start_next_tcp_operation(
                        &dispatch_id,
                        &mut tcp_streams,
                        &mut tcp_operations,
                        &mut tcp_inflight,
                        &tcp_worker_tx,
                    );
                } else {
                    send_active_wire(
                        &mut socket,
                        client,
                        RelayMessage::Complete {
                            dispatch_id,
                            status: None,
                        },
                    )
                    .await?;
                }
            }
            RelayMessage::Cancel { dispatch_id, .. } => {
                // A read may be in a blocking worker, so remove the dispatch ownership first.
                // Its worker completion is then discarded above rather than reintroducing it.
                tcp_streams.remove(&dispatch_id);
                tcp_operations.remove(&dispatch_id);
                tcp_request_sequences.remove(&dispatch_id);
                tcp_queued_request_sequences.remove(&dispatch_id);
                tcp_response_sequences.remove(&dispatch_id);
                udp_sockets.remove(&dispatch_id);
                udp_request_sequences.remove(&dispatch_id);
                udp_response_sequences.remove(&dispatch_id);
                udp_receives_inflight.remove(&dispatch_id);
                if let Some(stream) = websocket_streams.remove(&dispatch_id) {
                    let _ = run_native_websocket_worker(stream, |stream| stream.close()).await;
                }
                websocket_request_sequences.remove(&dispatch_id);
                websocket_response_sequences.remove(&dispatch_id);
                send_active_wire(
                    &mut socket,
                    client,
                    RelayMessage::Complete {
                        dispatch_id,
                        status: None,
                    },
                )
                .await?;
            }
            _ => {}
        }
    }
}

/// Converts a failed WebSocket/TLS setup into a stable, safe diagnostic. Never
/// forward the underlying library error: it can contain transport details that
/// are not useful in the phone UI and may vary by platform.
fn native_wss_connect_error(error: tokio_tungstenite::tungstenite::Error) -> RelayError {
    use tokio_tungstenite::tungstenite::Error as WebSocketError;

    fn safe_io_category(error: &io::Error) -> String {
        let by_kind = match error.kind() {
            io::ErrorKind::ConnectionRefused => "connection refused",
            io::ErrorKind::ConnectionReset => "connection reset",
            io::ErrorKind::ConnectionAborted => "connection aborted",
            io::ErrorKind::NotConnected => "socket not connected",
            io::ErrorKind::AddrNotAvailable => "gateway address unavailable",
            io::ErrorKind::TimedOut => "connection timed out",
            io::ErrorKind::PermissionDenied => "network permission denied",
            io::ErrorKind::NetworkDown => "network is down",
            io::ErrorKind::NetworkUnreachable => "network unreachable",
            io::ErrorKind::HostUnreachable => "gateway host unreachable",
            _ => "",
        };
        if !by_kind.is_empty() {
            return by_kind.to_owned();
        }

        // Apple platforms often report POSIX socket failures as ErrorKind::Other.
        // Map only well-known errno values to fixed labels; never expose the OS
        // error text because it can vary and may include endpoint details.
        #[cfg(target_vendor = "apple")]
        if let Some(category) = match error.raw_os_error() {
            Some(1 | 13) => Some("network permission denied"), // EPERM / EACCES
            Some(32) => Some("connection closed while writing"), // EPIPE
            Some(49) => Some("gateway address unavailable"),   // EADDRNOTAVAIL
            Some(50) => Some("network is down"),               // ENETDOWN
            Some(51) => Some("network unreachable"),           // ENETUNREACH
            Some(52) => Some("network connection reset"),      // ENETRESET
            Some(53) => Some("connection aborted"),            // ECONNABORTED
            Some(54) => Some("connection reset"),              // ECONNRESET
            Some(57) => Some("socket not connected"),          // ENOTCONN
            Some(60) => Some("connection timed out"),          // ETIMEDOUT
            Some(61) => Some("connection refused"),            // ECONNREFUSED
            Some(65) => Some("gateway host unreachable"),      // EHOSTUNREACH
            _ => None,
        } {
            return category.to_owned();
        }

        // Some Apple networking errors arrive without a POSIX errno. Match a
        // small allowlist of generic phrases and still return only a fixed label.
        let description = error.to_string().to_ascii_lowercase();
        if description.contains("timed out") || description.contains("timeout") {
            return "connection timed out".to_owned();
        }
        if description.contains("connection refused")
            || description.contains("cannot connect to host")
        {
            return "connection refused".to_owned();
        }
        if description.contains("connection reset") || description.contains("connection lost") {
            return "connection reset".to_owned();
        }
        if description.contains("network is unreachable")
            || description.contains("no route to host")
        {
            return "network unreachable".to_owned();
        }
        if description.contains("host is unreachable") {
            return "gateway host unreachable".to_owned();
        }
        if description.contains("network is down") {
            return "network is down".to_owned();
        }
        if description.contains("permission denied") {
            return "network permission denied".to_owned();
        }
        if description.contains("no such host")
            || description.contains("name or service not known")
            || description.contains("nodename nor servname")
            || description.contains("failed to lookup address")
            || description.contains("getaddrinfo")
            || description.contains("host not found")
        {
            return "gateway DNS lookup failed".to_owned();
        }
        if description.contains("kcferrordomaincfnetwork error -1003") {
            return "gateway DNS lookup failed".to_owned();
        }
        if description.contains("kcferrordomaincfnetwork error -1001") {
            return "connection timed out".to_owned();
        }
        if description.contains("kcferrordomaincfnetwork error -1004") {
            return "connection refused".to_owned();
        }
        if description.contains("kcferrordomaincfnetwork error -1005") {
            return "connection reset".to_owned();
        }
        let detail = error
            .to_string()
            .chars()
            .filter(|character| !character.is_control())
            .take(160)
            .collect::<String>();
        let os_code = error.raw_os_error().map_or_else(
            || "no OS error code".to_owned(),
            |code| format!("OS code {code}"),
        );
        format!("unclassified network I/O error ({os_code}; detail: {detail})")
    }

    match error {
        WebSocketError::Http(response) => {
            let status = response.status().as_u16();
            let code = if status == 401 || status == 403 {
                RelayErrorCode::Unauthorized
            } else {
                RelayErrorCode::ClientUnavailable
            };
            RelayError::new(
                code,
                format!("gateway rejected native relay WebSocket upgrade with HTTP {status}"),
            )
        }
        WebSocketError::Tls(_) => RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "gateway TLS verification failed for the native relay WebSocket",
        ),
        WebSocketError::Io(error) => RelayError::new(
            RelayErrorCode::ClientUnavailable,
            format!(
                "gateway WebSocket transport failed: {}",
                safe_io_category(&error)
            ),
        ),
        WebSocketError::Url(_) => RelayError::new(
            RelayErrorCode::InvalidMessage,
            "native relay WebSocket endpoint is invalid",
        ),
        _ => RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "gateway native relay WebSocket upgrade failed",
        ),
    }
}

/// Reconnect policy for a long-lived native client session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReconnectPolicy {
    /// Initial delay after a disconnected session.
    pub initial_delay: Duration,
    /// Maximum exponential-backoff delay.
    pub maximum_delay: Duration,
    /// A successfully connected session lasting at least this long is healthy
    /// enough to reset exponential backoff before its next reconnect.
    pub reset_after: Duration,
}

/// Monotonic wall-clock boundary used by lifecycle-aware hosts and tests.
///
/// The core never asks a UI host for system services directly. Hosts can supply a deterministic
/// clock when they need to test session expiry or platform lifecycle behaviour.
pub trait Clock: Send + Sync {
    /// Returns the current Unix timestamp in milliseconds.
    fn now_ms(&self) -> u64;
}

/// The platform clock used by the convenience WSS runner.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        now_ms()
    }
}

/// Platform lifecycle changes that affect whether a participant can accept new work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LifecycleEvent {
    /// The host entered the foreground and may reconnect.
    Foreground,
    /// The host left the foreground and must drain existing work.
    Background,
    /// The participant explicitly stopped relay participation.
    Stop,
}

/// Platform lifecycle source kept outside the transport core.
pub trait LifecycleAdapter: Send + Sync {
    /// Registers a callback that forwards platform lifecycle changes to the core.
    fn set_listener(&self, listener: Arc<dyn Fn(LifecycleEvent) + Send + Sync>);
}

/// Sanitized state that a host may render or emit to its UI.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeClientStatus {
    /// The current lifecycle state.
    pub state: ClientState,
    /// Whether the participant has granted consent for relay participation.
    pub consent_granted: bool,
    /// Whether the current gateway session is short-lived and active.
    pub session_active: bool,
    /// Bytes sent from this client to a gateway-authorized target.
    pub bytes_sent: u64,
    /// Bytes received by this client from a gateway-authorized target.
    pub bytes_received: u64,
    /// Number of authenticated heartbeats sent during the current session.
    pub heartbeats_sent: u64,
    /// Number of heartbeat acknowledgements received from the gateway during the current session.
    pub heartbeats_acknowledged: u64,
    /// Gateway time of the most recent acknowledged heartbeat, or zero before the first acknowledgement.
    pub last_heartbeat_ack_ms: u64,
    /// Gateway heartbeat probes received during the current session.
    pub gateway_heartbeats_received: u64,
    /// Gateway-heartbeat acknowledgements sent during the current session.
    pub gateway_heartbeats_acknowledged: u64,
}

/// UI event sink kept separate from transport and credential handling.
pub trait UiEventSink: Send + Sync {
    /// Publishes a sanitized client status. Credentials and relay tokens are never included.
    fn status_changed(&self, status: NativeClientStatus);
}

impl Default for ReconnectPolicy {
    fn default() -> Self {
        Self {
            initial_delay: Duration::from_secs(1),
            maximum_delay: Duration::from_secs(30),
            reset_after: Duration::from_secs(10),
        }
    }
}

/// Maintains a native WSS session until local stop/revocation, using bounded exponential backoff.
pub async fn maintain_wss_session<S: SecureStorage>(
    client: &mut NativeRelayClient<S>,
    gateway_url: &str,
    validator: &dyn RelayTokenValidator,
    executor: &dyn NativeRequestExecutor,
    policy: ReconnectPolicy,
) -> Result<(), RelayError> {
    let (_sender, mut lifecycle) = tokio::sync::watch::channel(LifecycleEvent::Foreground);
    maintain_wss_session_with_lifecycle(
        client,
        gateway_url,
        validator,
        executor,
        policy,
        &mut lifecycle,
    )
    .await
}

/// Maintains native WSS connectivity while applying host lifecycle events promptly.
pub async fn maintain_wss_session_with_lifecycle<S: SecureStorage>(
    client: &mut NativeRelayClient<S>,
    gateway_url: &str,
    validator: &dyn RelayTokenValidator,
    executor: &dyn NativeRequestExecutor,
    policy: ReconnectPolicy,
    lifecycle: &mut tokio::sync::watch::Receiver<LifecycleEvent>,
) -> Result<(), RelayError> {
    maintain_wss_session_with_lifecycle_with_ca(
        client,
        gateway_url,
        validator,
        executor,
        policy,
        lifecycle,
        None,
    )
    .await
}

/// Maintains a native WSS session using an optional private relay CA.
pub async fn maintain_wss_session_with_lifecycle_with_ca<S: SecureStorage>(
    client: &mut NativeRelayClient<S>,
    gateway_url: &str,
    validator: &dyn RelayTokenValidator,
    executor: &dyn NativeRequestExecutor,
    policy: ReconnectPolicy,
    lifecycle: &mut tokio::sync::watch::Receiver<LifecycleEvent>,
    relay_ca_pem: Option<&[u8]>,
) -> Result<(), RelayError> {
    maintain_wss_session_with_lifecycle_with_ca_and_direct_offer(
        client,
        gateway_url,
        validator,
        executor,
        policy,
        lifecycle,
        relay_ca_pem,
        None,
    )
    .await
}

/// Maintains a native WSS control session and hands direct peer offers to a
/// platform-owned executor. The executor receives no gateway fallback data;
/// it either establishes the approved direct tunnel or reports failure.
pub async fn maintain_wss_session_with_lifecycle_with_ca_and_direct_offer<S: SecureStorage>(
    client: &mut NativeRelayClient<S>,
    gateway_url: &str,
    validator: &dyn RelayTokenValidator,
    executor: &dyn NativeRequestExecutor,
    policy: ReconnectPolicy,
    lifecycle: &mut tokio::sync::watch::Receiver<LifecycleEvent>,
    relay_ca_pem: Option<&[u8]>,
    direct_offer_executor: Option<&dyn NativeDirectTunnelExecutor>,
) -> Result<(), RelayError> {
    maintain_wss_session_with_lifecycle_with_ca_and_direct_offer_observed(
        client,
        gateway_url,
        validator,
        executor,
        policy,
        lifecycle,
        relay_ca_pem,
        direct_offer_executor,
        |_| {},
    )
    .await
}

/// Maintains WSS connectivity and reports each retryable session error to a
/// caller-owned observer. Error messages use the relay protocol's safe,
/// credential-free diagnostics.
pub async fn maintain_wss_session_with_lifecycle_with_ca_and_direct_offer_observed<
    S: SecureStorage,
>(
    client: &mut NativeRelayClient<S>,
    gateway_url: &str,
    validator: &dyn RelayTokenValidator,
    executor: &dyn NativeRequestExecutor,
    policy: ReconnectPolicy,
    lifecycle: &mut tokio::sync::watch::Receiver<LifecycleEvent>,
    relay_ca_pem: Option<&[u8]>,
    direct_offer_executor: Option<&dyn NativeDirectTunnelExecutor>,
    mut retry_observer: impl FnMut(&RelayError),
) -> Result<(), RelayError> {
    let mut delay = policy.initial_delay;
    loop {
        let started = tokio::time::Instant::now();
        match serve_wss_session_with_lifecycle_with_ca_and_direct_offer(
            client,
            gateway_url,
            validator,
            executor,
            lifecycle,
            relay_ca_pem,
            direct_offer_executor,
            None,
        )
        .await
        {
            Err(error) if matches!(client.state(), ClientState::Stopped | ClientState::Revoked) => {
                return Err(error)
            }
            Ok(()) if matches!(client.state(), ClientState::Stopped | ClientState::Revoked) => {
                return Ok(())
            }
            Err(error) => {
                retry_observer(&error);
                client.prepare_reconnect();
                if started.elapsed() >= policy.reset_after {
                    delay = policy.initial_delay;
                }
                tokio::time::sleep(delay).await;
                delay = delay.saturating_mul(2).min(policy.maximum_delay);
            }
            Ok(()) => {
                client.prepare_reconnect();
                if started.elapsed() >= policy.reset_after {
                    delay = policy.initial_delay;
                }
                tokio::time::sleep(delay).await;
                delay = delay.saturating_mul(2).min(policy.maximum_delay);
            }
        }
    }
}

/// Maintains a relay session and re-advertises its authenticated direct
/// listener endpoint after every WSS enrollment/reconnect.
pub async fn maintain_wss_session_with_lifecycle_with_ca_and_direct_offer_and_advertisement<
    S: SecureStorage,
>(
    client: &mut NativeRelayClient<S>,
    gateway_url: &str,
    validator: &dyn RelayTokenValidator,
    executor: &dyn NativeRequestExecutor,
    policy: ReconnectPolicy,
    lifecycle: &mut tokio::sync::watch::Receiver<LifecycleEvent>,
    relay_ca_pem: Option<&[u8]>,
    direct_offer_executor: Option<&dyn NativeDirectTunnelExecutor>,
    direct_advertisement: DirectPeerEndpoint,
) -> Result<(), RelayError> {
    maintain_wss_session_with_lifecycle_with_ca_and_direct_offer_and_advertisement_observed(
        client,
        gateway_url,
        validator,
        executor,
        policy,
        lifecycle,
        relay_ca_pem,
        direct_offer_executor,
        direct_advertisement,
        |_| {},
    )
    .await
}

/// Maintains WSS connectivity with direct advertisement and reports each
/// retryable session error to a caller-owned observer.
pub async fn maintain_wss_session_with_lifecycle_with_ca_and_direct_offer_and_advertisement_observed<
    S: SecureStorage,
>(
    client: &mut NativeRelayClient<S>,
    gateway_url: &str,
    validator: &dyn RelayTokenValidator,
    executor: &dyn NativeRequestExecutor,
    policy: ReconnectPolicy,
    lifecycle: &mut tokio::sync::watch::Receiver<LifecycleEvent>,
    relay_ca_pem: Option<&[u8]>,
    direct_offer_executor: Option<&dyn NativeDirectTunnelExecutor>,
    direct_advertisement: DirectPeerEndpoint,
    mut retry_observer: impl FnMut(&RelayError),
) -> Result<(), RelayError> {
    let mut delay = policy.initial_delay;
    loop {
        let started = tokio::time::Instant::now();
        match serve_wss_session_with_lifecycle_with_ca_and_direct_offer(
            client,
            gateway_url,
            validator,
            executor,
            lifecycle,
            relay_ca_pem,
            direct_offer_executor,
            Some(&direct_advertisement),
        )
        .await
        {
            Err(error) if matches!(client.state(), ClientState::Stopped | ClientState::Revoked) => {
                return Err(error)
            }
            Ok(()) if matches!(client.state(), ClientState::Stopped | ClientState::Revoked) => {
                return Ok(())
            }
            Err(error) => {
                retry_observer(&error);
                client.prepare_reconnect();
                if started.elapsed() >= policy.reset_after {
                    delay = policy.initial_delay;
                }
                tokio::time::sleep(delay).await;
                delay = delay.saturating_mul(2).min(policy.maximum_delay);
            }
            Ok(()) => {
                client.prepare_reconnect();
                if started.elapsed() >= policy.reset_after {
                    delay = policy.initial_delay;
                }
                tokio::time::sleep(delay).await;
                delay = delay.saturating_mul(2).min(policy.maximum_delay);
            }
        }
    }
}

/// Maintains a native relay participant over one or more known authenticated
/// gateway endpoints.
///
/// Every terminal/non-terminal WSS attempt rotates to the next endpoint. A
/// participant therefore keeps advertising/reconnecting after a gateway
/// outage without treating a changed gateway as permission to change relay
/// policy or data-plane peers. Stop and revoke remain terminal lifecycle
/// transitions and never reconnect.
pub async fn maintain_wss_session_with_gateway_set<S: SecureStorage>(
    client: &mut NativeRelayClient<S>,
    gateways: &mut GatewayEndpointSet,
    validator: &dyn RelayTokenValidator,
    executor: &dyn NativeRequestExecutor,
    policy: ReconnectPolicy,
    lifecycle: &mut tokio::sync::watch::Receiver<LifecycleEvent>,
    relay_ca_pem: Option<&[u8]>,
    direct_offer_executor: Option<&dyn NativeDirectTunnelExecutor>,
) -> Result<(), RelayError> {
    let mut delay = policy.initial_delay;
    loop {
        let endpoint = gateways.next();
        let started = tokio::time::Instant::now();
        match serve_wss_session_with_lifecycle_with_ca_and_direct_offer(
            client,
            endpoint.as_str(),
            validator,
            executor,
            lifecycle,
            relay_ca_pem,
            direct_offer_executor,
            None,
        )
        .await
        {
            Err(error) if matches!(client.state(), ClientState::Stopped | ClientState::Revoked) => {
                return Err(error)
            }
            Ok(()) if matches!(client.state(), ClientState::Stopped | ClientState::Revoked) => {
                return Ok(())
            }
            Ok(()) | Err(_) => {
                client.prepare_reconnect();
                if started.elapsed() >= policy.reset_after {
                    delay = policy.initial_delay;
                }
                tokio::time::sleep(delay).await;
                delay = delay.saturating_mul(2).min(policy.maximum_delay);
            }
        }
    }
}

/// Maintains an embedded ingress-agent SDK session over an ordered gateway set.
///
/// The host supplies local flow requests through `requests` and owns direct
/// peer establishment through `assignment_executor`. The SDK rotates gateways
/// after every recovered session, while Stop and Revoke remain terminal.
pub async fn maintain_agent_wss_session_with_gateway_set<S: SecureStorage>(
    client: &mut NativeRelayClient<S>,
    gateways: &mut GatewayEndpointSet,
    policy: ReconnectPolicy,
    lifecycle: &mut tokio::sync::watch::Receiver<LifecycleEvent>,
    relay_ca_pem: Option<&[u8]>,
    requests: &mut tokio::sync::mpsc::UnboundedReceiver<NativeAgentDirectRequest>,
    assignment_executor: &dyn NativeAgentDirectAssignmentExecutor,
) -> Result<(), RelayError> {
    let mut delay = policy.initial_delay;
    loop {
        let endpoint = gateways.next();
        let started = tokio::time::Instant::now();
        match serve_agent_wss_session_with_lifecycle_with_ca(
            client,
            endpoint.as_str(),
            lifecycle,
            relay_ca_pem,
            requests,
            assignment_executor,
        )
        .await
        {
            Err(error) if matches!(client.state(), ClientState::Stopped | ClientState::Revoked) => {
                return Err(error)
            }
            Ok(()) if matches!(client.state(), ClientState::Stopped | ClientState::Revoked) => {
                return Ok(())
            }
            Ok(()) | Err(_) => {
                client.prepare_reconnect();
                if started.elapsed() >= policy.reset_after {
                    delay = policy.initial_delay;
                }
                tokio::time::sleep(delay).await;
                delay = delay.saturating_mul(2).min(policy.maximum_delay);
            }
        }
    }
}

/// Runs one embedded ingress-agent session without exposing desktop SOCKS or
/// target-execution APIs to the mobile host.
async fn serve_agent_wss_session_with_lifecycle_with_ca<S: SecureStorage>(
    client: &mut NativeRelayClient<S>,
    gateway_url: &str,
    lifecycle: &mut tokio::sync::watch::Receiver<LifecycleEvent>,
    relay_ca_pem: Option<&[u8]>,
    requests: &mut tokio::sync::mpsc::UnboundedReceiver<NativeAgentDirectRequest>,
    assignment_executor: &dyn NativeAgentDirectAssignmentExecutor,
) -> Result<(), RelayError> {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::Message;

    let request = native_gateway_origin_request(gateway_url)?;
    let mut roots = rustls::RootCertStore::empty();
    if let Some(certificate) = relay_ca_pem {
        let certificate =
            rustls_pki_types::CertificateDer::from_pem_slice(certificate).map_err(|_| {
                RelayError::new(
                    RelayErrorCode::InvalidToken,
                    "relay CA certificate is not PEM",
                )
            })?;
        roots.add(certificate).map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidToken,
                "relay CA certificate is invalid",
            )
        })?;
    } else {
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    }
    let provider = Arc::new(product_os_security::quantum_tls_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidToken,
                "relay TLS protocol configuration is invalid",
            )
        })?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connection = tokio_tungstenite::connect_async_tls_with_config(
        request,
        None,
        false,
        Some(tokio_tungstenite::Connector::Rustls(Arc::new(config))),
    )
    .await;
    let (mut socket, _) = connection.map_err(|_| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "could not connect native ingress-agent WSS session",
        )
    })?;
    send_wire(&mut socket, client.hello_as_ingress_agent()?).await?;
    send_wire(&mut socket, client.enrollment_frame()?).await?;
    let mut heartbeat = tokio::time::interval(Duration::from_secs(15));
    let mut unacknowledged_heartbeats = 0_u8;
    let mut heartbeat_acknowledgement_pending = false;
    heartbeat.tick().await;
    loop {
        let frame = tokio::select! {
            lifecycle_changed = lifecycle.changed() => {
                if lifecycle_changed.is_err() {
                    return Err(RelayError::new(RelayErrorCode::ClientUnavailable, "native agent lifecycle controller closed"));
                }
                client.handle_lifecycle_event(*lifecycle.borrow_and_update())?;
                if matches!(client.state(), ClientState::Stopped | ClientState::Revoked | ClientState::Offline) {
                    return Ok(());
                }
                continue;
            }
            request = requests.recv(), if client.state() == ClientState::Active => {
                let Some(request) = request else { return Ok(()); };
                let message = client.direct_assignment_request(&request)?;
                send_active_wire(&mut socket, client, message).await?;
                continue;
            }
            _ = heartbeat.tick() => {
                if client.gateway_session_expired(now_ms()) {
                    client.prepare_reconnect();
                    return Err(RelayError::new(RelayErrorCode::Timeout, "native ingress-agent gateway session expired"));
                }
                if advance_heartbeat_probe(&mut heartbeat_acknowledgement_pending, &mut unacknowledged_heartbeats) {
                    client.prepare_reconnect();
                    return Err(RelayError::new(RelayErrorCode::ClientUnavailable, "native ingress-agent heartbeat acknowledgements timed out"));
                }
                send_active_wire(&mut socket, client, RelayMessage::Heartbeat { timestamp_ms: now_ms() }).await?;
                client.record_heartbeat_sent();
                continue;
            }
            frame = socket.next() => match frame {
                Some(Ok(frame)) => frame,
                Some(Err(_)) | None => return Err(RelayError::new(RelayErrorCode::ClientUnavailable, "native ingress-agent WSS session closed")),
            },
        };
        let bytes = match frame {
            Message::Text(text) => text.as_bytes().to_vec(),
            Message::Binary(bytes) => bytes.to_vec(),
            Message::Close(_) => return Ok(()),
            _ => continue,
        };
        let message =
            RelayMessage::decode(&bytes, product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES)?;
        if client.state() == ClientState::Enrolling
            && matches!(
                message,
                RelayMessage::EnrollmentAccepted { .. }
                    | RelayMessage::Error {
                        dispatch_id: None,
                        ..
                    }
            )
        {
            client.accept_enrollment(message)?;
            continue;
        }
        match message {
            RelayMessage::HeartbeatAck { acknowledged_at_ms } => {
                client.record_heartbeat_acknowledged(acknowledged_at_ms);
                acknowledge_heartbeat_probe(
                    &mut heartbeat_acknowledgement_pending,
                    &mut unacknowledged_heartbeats,
                );
            }
            RelayMessage::GatewayHeartbeat { nonce, .. } => {
                send_active_wire(
                    &mut socket,
                    client,
                    RelayMessage::GatewayHeartbeatAck {
                        nonce,
                        received_at_ms: now_ms(),
                    },
                )
                .await?;
                client.record_gateway_heartbeat_acknowledged();
            }
            assignment @ RelayMessage::DirectAssignment { .. } => {
                let dispatch_id = match native_agent_direct_assignment(assignment) {
                    Ok(assignment) => {
                        let dispatch_id = assignment.dispatch_id.clone();
                        // A direct-path failure (NAT, TLS, or a temporary
                        // listener restart) is not a failure of the
                        // authenticated control channel. Keep the agent
                        // enrolled and report the bounded failure to the
                        // gateway so it can retry or select a fallback.
                        if let Err(error) = assignment_executor.accept_assignment(assignment) {
                            send_active_wire(
                                &mut socket,
                                client,
                                RelayMessage::Error {
                                    dispatch_id: Some(dispatch_id),
                                    code: error.code,
                                    message: error.message,
                                },
                            )
                            .await?;
                            continue;
                        }
                        dispatch_id
                    }
                    Err(error) => {
                        send_active_wire(
                            &mut socket,
                            client,
                            RelayMessage::Error {
                                dispatch_id: None,
                                code: error.code,
                                message: error.message,
                            },
                        )
                        .await?;
                        continue;
                    }
                };
                send_active_wire(
                    &mut socket,
                    client,
                    RelayMessage::DirectTunnelOpened {
                        dispatch_id,
                        path: None,
                    },
                )
                .await?;
            }
            // A queued assignment is intentionally not an error: the gateway
            // will send the normal DirectAssignment only after the exact
            // wakeable participant has re-enrolled.  Existing TCP flows are
            // never moved to a different participant while waiting.
            RelayMessage::DirectAssignmentQueued { .. } => {}
            RelayMessage::Error { code, message, .. } => {
                return Err(RelayError::new(code, message));
            }
            _ => {
                return Err(RelayError::new(
                    RelayErrorCode::CapabilityDenied,
                    "gateway sent an unsupported message to native ingress agent",
                ))
            }
        }
    }
}

fn relay_client_diagnostics_enabled() -> bool {
    std::env::var("PRODUCT_OS_RELAY_CLIENT_DIAGNOSTICS")
        .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
        })
}

async fn send_wire<S>(
    socket: &mut tokio_tungstenite::WebSocketStream<S>,
    message: RelayMessage,
) -> Result<(), RelayError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;
    socket
        .send(Message::Binary(message.encode()?.into()))
        .await
        .map_err(|_| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "could not send native relay WSS frame",
            )
        })
}

/// Sends an authenticated operational frame after the gateway has accepted enrollment.
async fn send_active_wire<S, Store>(
    socket: &mut tokio_tungstenite::WebSocketStream<S>,
    client: &NativeRelayClient<Store>,
    message: RelayMessage,
) -> Result<(), RelayError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    Store: SecureStorage,
{
    let gateway_session = client.gateway_session.as_ref().ok_or_else(|| {
        RelayError::new(
            RelayErrorCode::InvalidToken,
            "native relay session has not been enrolled",
        )
    })?;
    send_wire(
        socket,
        message.authenticated(gateway_session.clone(), client.next_session_sequence()),
    )
    .await
}

/// Secure persistence boundary for the revocable enrollment bearer.
pub trait SecureStorage: Send + Sync {
    /// Loads the enrollment bearer, if one has been granted by the host application.
    fn load_enrollment_bearer(&self) -> Result<Option<String>, RelayError>;
    /// Stores the enrollment bearer without exposing it to logging or proxy payloads.
    fn save_enrollment_bearer(&self, bearer: &str) -> Result<(), RelayError>;
    /// Removes the bearer after local stop or revocation.
    fn clear_enrollment_bearer(&self) -> Result<(), RelayError>;
}

/// Validates the gateway-issued target authorization before any target connection is opened.
pub trait RelayTokenValidator: Send + Sync {
    /// Rejects expired, malformed, or target-mismatched relay tokens.
    fn validate(&self, relay_token: &str, method: &str, target: &str) -> Result<(), RelayError>;
}

/// Immutable relay-token values that a native host must bind before target access.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelayTokenValidation {
    /// Expected gateway issuer.
    pub issuer: String,
    /// Expected relay-token audience.
    pub audience: String,
    /// Tenant assigned to this native client.
    pub tenant_id: String,
    /// Optional test-run assigned to this native client.
    pub test_run_id: Option<String>,
    /// Exact native client identity assigned by enrollment.
    pub client_id: String,
}

/// Validates signed relay-token claims after a host-provided signature verifier succeeds.
///
/// This wrapper keeps cryptographic key acquisition outside the Tauri-independent core while
/// ensuring every verifier result is still bound to the enrolled participant and exact target.
pub struct ClaimBoundRelayTokenValidator<V> {
    verifier: V,
    expected: RelayTokenValidation,
    clock: Arc<dyn Clock>,
}

impl<V> ClaimBoundRelayTokenValidator<V> {
    /// Creates a claim-binding validator using the system clock.
    #[must_use]
    pub fn new(verifier: V, expected: RelayTokenValidation) -> Self {
        Self::with_clock(verifier, expected, Arc::new(SystemClock))
    }

    /// Creates a claim-binding validator with an injected clock for deterministic hosts and tests.
    #[must_use]
    pub fn with_clock(verifier: V, expected: RelayTokenValidation, clock: Arc<dyn Clock>) -> Self {
        Self {
            verifier,
            expected,
            clock,
        }
    }
}

impl<V: RelayTokenVerifier> RelayTokenValidator for ClaimBoundRelayTokenValidator<V> {
    fn validate(&self, relay_token: &str, method: &str, target: &str) -> Result<(), RelayError> {
        let claims = self.verifier.verify(relay_token)?;
        validate_relay_token_claims(&claims, &self.expected, self.clock.now_ms(), method, target)
    }
}

fn validate_relay_token_claims(
    claims: &RelayTokenClaims,
    expected: &RelayTokenValidation,
    now_ms: u64,
    method: &str,
    target: &str,
) -> Result<(), RelayError> {
    let now_seconds = i64::try_from(now_ms / 1_000).unwrap_or(i64::MAX);
    if claims.iss != expected.issuer
        || !claims.aud.contains(&expected.audience)
        || claims.exp <= now_seconds
        || claims.tenant_id != expected.tenant_id
        || claims.test_run_id != expected.test_run_id
        || claims.client_id != expected.client_id
        || claims.method != method.to_ascii_uppercase()
        || claims.path != target
    {
        return Err(RelayError::new(
            RelayErrorCode::InvalidToken,
            "relay token does not match the enrolled client or target",
        ));
    }
    Ok(())
}

/// Network execution boundary implemented by the native socket host.
pub trait NativeRequestExecutor: Send + Sync {
    /// Returns an owned executor for moving blocking request work off the relay WSS task.
    ///
    /// Executors that return `None` retain the legacy inline behavior. Native executors should
    /// return an owned clone so one slow destination cannot block relay heartbeats or concurrent
    /// browser requests.
    fn clone_for_background_work(&self) -> Option<Box<dyn NativeRequestExecutor>> {
        None
    }

    /// Returns the configured request-body ceiling for this participant.
    fn maximum_request_body_bytes(&self) -> usize {
        DEFAULT_MAX_HTTP_REQUEST_BYTES
    }

    /// Executes a validated inspectable request on the participant's network connection.
    fn execute(
        &self,
        method: &str,
        target: &str,
        headers: &[(String, String)],
        body: &[u8],
        websocket: bool,
    ) -> Result<NativeResponse, RelayError>;

    /// Opens a persistent, target-owned WebSocket after the relay token has been validated.
    ///
    /// Implementations must not use this callback for an HTTP fallback. The default fails closed
    /// so existing HTTP-only hosts cannot accidentally claim WebSocket capability.
    fn open_websocket(
        &self,
        _method: &str,
        _target: &str,
        _headers: &[(String, String)],
        _body: &[u8],
    ) -> Result<Box<dyn NativeWebSocketSession>, RelayError> {
        Err(RelayError::new(
            RelayErrorCode::CapabilityDenied,
            "native host does not implement persistent WebSocket execution",
        ))
    }
}

/// Platform boundary for accepting a gateway-authorized direct peer offer.
///
/// Implementations must verify the signed grant against the device's registered
/// peer identity before opening any target socket. They must use the supplied
/// endpoint only for the mutually authenticated direct tunnel and may not
/// route a failed offer through legacy WSS or direct Internet egress.
pub trait NativeDirectTunnelExecutor: Send + Sync {
    /// Starts or reuses the selected agent/device direct tunnel.
    fn accept_offer(
        &self,
        dispatch_id: &str,
        encoded_grant: &str,
        agent_endpoint_host: &str,
        agent_endpoint_port: u16,
        candidates: &[DirectPathCandidate],
        turn_credentials: Option<&TurnRestCredentials>,
        agent_turn_relay_endpoint: Option<&DirectPeerEndpoint>,
    ) -> Result<(), RelayError>;
}

/// A local ingress flow requesting a gateway-authorized direct peer assignment.
///
/// Android and iOS embeddings obtain this from an app-owned proxy, VPN, or
/// other deliberately scoped ingress adapter. It is not a request to select
/// an arbitrary relay participant: the gateway applies the enrolled agent's
/// binding and policy before returning an assignment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeAgentDirectRequest {
    /// Stable, locally generated identifier for this requested flow.
    pub dispatch_id: String,
    /// `CONNECT` for TCP or `UDP` for a datagram association.
    pub method: String,
    /// Exact host:port authority requested by the local ingress adapter.
    pub authority: String,
    /// Gateway policy label for this flow.
    pub egress_label: String,
    /// OS-asserted source application identity, if the platform provides it.
    pub source_application_id: Option<String>,
    /// Optional approved affinity hint. The gateway rejects an unbound value.
    pub affinity_client_id: Option<String>,
}

impl NativeAgentDirectRequest {
    /// Validates bounded, payload-free direct-assignment metadata before it
    /// enters the authenticated control plane.
    pub fn validate(&self) -> Result<(), RelayError> {
        if self.dispatch_id.is_empty()
            || self.dispatch_id.len() > 255
            || self.authority.is_empty()
            || self.authority.len() > 255
            || self.egress_label.is_empty()
            || self.egress_label.len() > 255
            || !matches!(self.method.as_str(), "CONNECT" | "UDP")
        {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "native agent direct assignment request is invalid",
            ));
        }
        Ok(())
    }
}

/// Gateway-authorized direct assignment delivered to an embedded ingress agent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeAgentDirectAssignment {
    /// Stable identifier matching the originating local ingress request.
    pub dispatch_id: String,
    /// Gateway-selected, authorized relay participant identity.
    pub client_id: String,
    /// Signed, short-lived peer- and flow-bound direct-session grant.
    pub encoded_grant: String,
    /// Signed policy for which peer establishes the QUIC transport.
    pub dial_role: DirectDialRole,
    /// Gateway-approved relay listener hostname or address.
    pub relay_endpoint_host: String,
    /// Gateway-approved QUIC UDP port.
    pub relay_endpoint_port: u16,
    /// Authorized direct/STUN/TURN candidates in policy order.
    pub candidates: Vec<DirectPathCandidate>,
    /// Assignment-scoped TURN REST credentials when TURN is authorized.
    pub turn_credentials: Option<TurnRestCredentials>,
}

/// Native platform hook which establishes an assigned direct peer tunnel.
///
/// A successful return means the host completed mutually authenticated tunnel
/// establishment and has taken responsibility for the app-owned local flow.
/// The callback must never route a failed direct assignment through arbitrary
/// Internet egress or legacy WSS transport.
pub trait NativeAgentDirectAssignmentExecutor: Send + Sync {
    /// Establishes or reuses the direct peer tunnel for one approved assignment.
    fn accept_assignment(&self, assignment: NativeAgentDirectAssignment) -> Result<(), RelayError>;
}

/// Converts a gateway message into the bounded agent-SDK assignment form.
///
/// Any other control message is rejected rather than being confused with an
/// authorization for a local mobile-app flow.
pub fn native_agent_direct_assignment(
    message: RelayMessage,
) -> Result<NativeAgentDirectAssignment, RelayError> {
    match message {
        RelayMessage::DirectAssignment {
            dispatch_id,
            client_id,
            encoded_grant,
            dial_role,
            relay_endpoint_host,
            relay_endpoint_port,
            candidates,
            turn_credentials,
        } if !dispatch_id.is_empty()
            && !client_id.is_empty()
            && !encoded_grant.is_empty()
            && !relay_endpoint_host.is_empty()
            && relay_endpoint_port != 0 =>
        {
            Ok(NativeAgentDirectAssignment {
                dispatch_id,
                client_id,
                encoded_grant,
                dial_role,
                relay_endpoint_host,
                relay_endpoint_port,
                candidates,
                turn_credentials,
            })
        }
        _ => Err(RelayError::new(
            RelayErrorCode::InvalidMessage,
            "gateway did not return a valid direct assignment",
        )),
    }
}

/// A worker-owned persistent target WebSocket used by the native runtime.
///
/// `poll` must return promptly; socket hosts should keep blocking target reads on their own
/// worker and expose buffered frames here so gateway heartbeats stay responsive.
pub trait NativeWebSocketSession: Send {
    /// Forwards one validated gateway-to-target frame and returns any immediately available
    /// target-to-gateway frames.
    fn send(&mut self, frame: WebSocketFrame) -> Result<Vec<WebSocketFrame>, RelayError>;
    /// Returns one buffered target-to-gateway frame without blocking, if available.
    fn poll(&mut self) -> Result<Option<WebSocketFrame>, RelayError>;
    /// Closes the target socket and releases the worker-owned resource.
    fn close(&mut self) -> Result<(), RelayError>;
}

fn native_websocket_response(
    dispatch_id: &str,
    sequences: &mut HashMap<String, u64>,
    mut frame: WebSocketFrame,
) -> Result<RelayMessage, RelayError> {
    frame.validate(product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES)?;
    let sequence = sequences.get(dispatch_id).copied().unwrap_or(0);
    frame.dispatch_id = dispatch_id.into();
    frame.direction = WebSocketDirection::Response;
    frame.sequence = sequence;
    sequences.insert(dispatch_id.into(), sequence.saturating_add(1));
    Ok(RelayMessage::WebSocketFrame { frame })
}

/// Fully collected response returned by a native network host.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeResponse {
    /// HTTP response status.
    pub status: u16,
    /// Response headers safe to return to the gateway.
    pub headers: Vec<(String, String)>,
    /// Response body bytes.
    pub body: Vec<u8>,
}

/// Concrete, bounded native HTTP(S) executor.
///
/// It deliberately supports only absolute `http` and `https` targets, does not follow
/// redirects, and always sends `Connection: close`.  Those restrictions keep every target
/// connection and every request visible to the relay policy boundary instead of silently
/// turning a redirect into a second, unauthorised target access.
#[derive(Clone, Debug)]
pub struct NativeHttpExecutor {
    timeout: Duration,
    maximum_response_bytes: usize,
}

/// Concrete persistent native WebSocket executor.
///
/// Each target socket is owned by a dedicated Tokio worker.  The relay WSS task only exchanges
/// bounded commands and frames with that worker, so a slow target read cannot starve enrollment,
/// heartbeat, or cancellation processing.  Both `ws` and WebPKI-verified `wss` targets are
/// supported by the same `tokio-tungstenite` transport used for the gateway connection.
#[derive(Clone, Debug)]
pub struct NativeWebSocketExecutor {
    timeout: Duration,
}

/// Concrete native executor that advertises and services both HTTP(S) and WebSocket work.
///
/// It composes the bounded HTTP executor and worker-owned WebSocket executor so an application
/// host has one fail-closed transport implementation for the native capabilities advertised in
/// the enrollment hello frame.
#[derive(Clone, Debug)]
pub struct NativeTransportExecutor {
    http: NativeHttpExecutor,
    websocket: NativeWebSocketExecutor,
    maximum_request_body_bytes: usize,
}

impl NativeTransportExecutor {
    /// Creates a composite executor with bounded target I/O.
    #[must_use]
    pub fn new(timeout: Duration, maximum_response_bytes: usize) -> Self {
        Self::with_limits(
            timeout,
            DEFAULT_MAX_HTTP_REQUEST_BYTES,
            maximum_response_bytes,
        )
    }

    /// Creates an executor with configured request and response body ceilings.
    #[must_use]
    pub fn with_limits(
        timeout: Duration,
        maximum_request_body_bytes: usize,
        maximum_response_bytes: usize,
    ) -> Self {
        Self {
            http: NativeHttpExecutor::new(timeout, maximum_response_bytes),
            websocket: NativeWebSocketExecutor::new(timeout),
            maximum_request_body_bytes: maximum_request_body_bytes
                .min(DEFAULT_MAX_HTTP_REQUEST_BYTES),
        }
    }
}

impl Default for NativeTransportExecutor {
    fn default() -> Self {
        Self::new(Duration::from_secs(30), DEFAULT_MAX_HTTP_RESPONSE_BYTES)
    }
}

impl NativeRequestExecutor for NativeTransportExecutor {
    fn clone_for_background_work(&self) -> Option<Box<dyn NativeRequestExecutor>> {
        Some(Box::new(self.clone()))
    }

    fn maximum_request_body_bytes(&self) -> usize {
        self.maximum_request_body_bytes
    }

    fn execute(
        &self,
        method: &str,
        target: &str,
        headers: &[(String, String)],
        body: &[u8],
        websocket: bool,
    ) -> Result<NativeResponse, RelayError> {
        self.http.execute(method, target, headers, body, websocket)
    }

    fn open_websocket(
        &self,
        method: &str,
        target: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<Box<dyn NativeWebSocketSession>, RelayError> {
        self.websocket.open_websocket(method, target, headers, body)
    }
}

impl NativeWebSocketExecutor {
    /// Creates an executor with a bounded target handshake time.
    #[must_use]
    pub fn new(timeout: Duration) -> Self {
        Self { timeout }
    }
}

impl Default for NativeWebSocketExecutor {
    fn default() -> Self {
        Self::new(Duration::from_secs(30))
    }
}

enum TargetWebSocketCommand {
    Send(WebSocketFrame),
    Close,
}

struct WorkerTargetWebSocket {
    commands: tokio::sync::mpsc::Sender<TargetWebSocketCommand>,
    frames: std::sync::mpsc::Receiver<Result<WebSocketFrame, RelayError>>,
}

impl NativeRequestExecutor for NativeWebSocketExecutor {
    fn clone_for_background_work(&self) -> Option<Box<dyn NativeRequestExecutor>> {
        Some(Box::new(self.clone()))
    }

    fn execute(
        &self,
        _method: &str,
        _target: &str,
        _headers: &[(String, String)],
        _body: &[u8],
        _websocket: bool,
    ) -> Result<NativeResponse, RelayError> {
        Err(RelayError::new(
            RelayErrorCode::CapabilityDenied,
            "native WebSocket executor only opens persistent WebSocket targets",
        ))
    }

    fn open_websocket(
        &self,
        _method: &str,
        target: &str,
        headers: &[(String, String)],
        _body: &[u8],
    ) -> Result<Box<dyn NativeWebSocketSession>, RelayError> {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;

        if !(target.starts_with("ws://") || target.starts_with("wss://")) {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "native WebSocket executor accepts only ws(s) targets",
            ));
        }
        let mut request = target.into_client_request().map_err(|_| {
            RelayError::new(RelayErrorCode::InvalidMessage, "invalid WebSocket target")
        })?;
        for (name, value) in headers {
            if name.is_empty()
                || name.contains(['\r', '\n', ':'])
                || value.contains(['\r', '\n'])
                || matches!(
                    name.to_ascii_lowercase().as_str(),
                    "host"
                        | "connection"
                        | "upgrade"
                        | "sec-websocket-key"
                        | "sec-websocket-version"
                )
            {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "native WebSocket handshake contains a forbidden header",
                ));
            }
            let header_name =
                tokio_tungstenite::tungstenite::http::header::HeaderName::try_from(name.as_str())
                    .map_err(|_| {
                    RelayError::new(RelayErrorCode::InvalidMessage, "invalid WebSocket header")
                })?;
            let header_value =
                tokio_tungstenite::tungstenite::http::HeaderValue::try_from(value.as_str())
                    .map_err(|_| {
                        RelayError::new(RelayErrorCode::InvalidMessage, "invalid WebSocket header")
                    })?;
            request.headers_mut().append(header_name, header_value);
        }
        let (commands, mut command_receiver) = tokio::sync::mpsc::channel(32);
        let (frames, frame_receiver) = std::sync::mpsc::channel();
        let (ready, ready_receiver) = std::sync::mpsc::sync_channel(1);
        let timeout = self.timeout;
        std::thread::spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(_) => {
                    let _ = ready.send(Err(RelayError::new(
                        RelayErrorCode::ClientUnavailable,
                        "could not start native WebSocket worker",
                    )));
                    return;
                }
            };
            runtime.block_on(async move {
                use futures_util::{SinkExt, StreamExt};
                let connected = tokio::time::timeout(timeout, tokio_tungstenite::connect_async(request)).await;
                let mut socket = match connected {
                    Ok(Ok((socket, _))) => socket,
                    Ok(Err(_)) => {
                        let _ = ready.send(Err(RelayError::new(RelayErrorCode::ClientUnavailable, "native WebSocket target connection failed")));
                        return;
                    }
                    Err(_) => {
                        let _ = ready.send(Err(RelayError::new(RelayErrorCode::Timeout, "native WebSocket target handshake timed out")));
                        return;
                    }
                };
                if ready.send(Ok(())).is_err() { return; }
                loop {
                    tokio::select! {
                        command = command_receiver.recv() => match command {
                            Some(TargetWebSocketCommand::Send(frame)) => {
                                let message = match target_websocket_message(frame) {
                                    Ok(message) => message,
                                    Err(error) => { let _ = frames.send(Err(error)); continue; }
                                };
                                if socket.send(message).await.is_err() {
                                    let _ = frames.send(Err(RelayError::new(RelayErrorCode::StreamError, "native WebSocket target write failed")));
                                    return;
                                }
                            }
                            Some(TargetWebSocketCommand::Close) | None => {
                                let _ = socket.close(None).await;
                                return;
                            }
                        },
                        incoming = socket.next() => match incoming {
                            Some(Ok(message)) => if let Some(frame) = target_websocket_frame(message) {
                                let terminal = frame.terminal;
                                if frames.send(Ok(frame)).is_err() { return; }
                                if terminal { return; }
                            },
                            Some(Err(_)) => { let _ = frames.send(Err(RelayError::new(RelayErrorCode::StreamError, "native WebSocket target read failed"))); return; }
                            None => { let _ = frames.send(Ok(WebSocketFrame { dispatch_id: String::new(), direction: WebSocketDirection::Response, sequence: 0, opcode: product_os_relay::protocol::WebSocketOpcode::Close, payload_base64: String::new(), close_code: None, close_reason: None, terminal: true })); return; }
                        },
                    }
                }
            });
        });
        match ready_receiver.recv_timeout(self.timeout) {
            Ok(Ok(())) => Ok(Box::new(WorkerTargetWebSocket {
                commands,
                frames: frame_receiver,
            })),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(RelayError::new(
                RelayErrorCode::Timeout,
                "native WebSocket worker did not become ready",
            )),
        }
    }
}

impl NativeWebSocketSession for WorkerTargetWebSocket {
    fn send(&mut self, frame: WebSocketFrame) -> Result<Vec<WebSocketFrame>, RelayError> {
        self.commands
            .blocking_send(TargetWebSocketCommand::Send(frame))
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "native WebSocket target worker closed",
                )
            })?;
        Ok(Vec::new())
    }

    fn poll(&mut self) -> Result<Option<WebSocketFrame>, RelayError> {
        match self.frames.try_recv() {
            Ok(frame) => frame.map(Some),
            Err(std::sync::mpsc::TryRecvError::Empty) => Ok(None),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Ok(None),
        }
    }

    fn close(&mut self) -> Result<(), RelayError> {
        let _ = self.commands.blocking_send(TargetWebSocketCommand::Close);
        Ok(())
    }
}

fn target_websocket_message(
    frame: WebSocketFrame,
) -> Result<tokio_tungstenite::tungstenite::Message, RelayError> {
    use product_os_relay::protocol::WebSocketOpcode;
    use tokio_tungstenite::tungstenite::{
        protocol::{frame::coding::CloseCode, CloseFrame},
        Message, Utf8Bytes,
    };
    let bytes = base64_decode(&frame.payload_base64)?;
    match frame.opcode {
        WebSocketOpcode::Text => String::from_utf8(bytes)
            .map(|text| Message::Text(text.into()))
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "native WebSocket text frame is not UTF-8",
                )
            }),
        WebSocketOpcode::Binary => Ok(Message::Binary(bytes.into())),
        WebSocketOpcode::Ping => Ok(Message::Ping(bytes.into())),
        WebSocketOpcode::Pong => Ok(Message::Pong(bytes.into())),
        WebSocketOpcode::Close => Ok(Message::Close(Some(CloseFrame {
            code: CloseCode::from(frame.close_code.unwrap_or(1000)),
            reason: Utf8Bytes::from(frame.close_reason.unwrap_or_default()),
        }))),
    }
}

fn target_websocket_frame(
    message: tokio_tungstenite::tungstenite::Message,
) -> Option<WebSocketFrame> {
    use product_os_relay::protocol::WebSocketOpcode;
    use tokio_tungstenite::tungstenite::Message;
    let base = |opcode, payload: &[u8]| WebSocketFrame {
        dispatch_id: String::new(),
        direction: WebSocketDirection::Response,
        sequence: 0,
        opcode,
        payload_base64: base64_encode(payload),
        close_code: None,
        close_reason: None,
        terminal: false,
    };
    match message {
        Message::Text(text) => Some(base(WebSocketOpcode::Text, text.as_bytes())),
        Message::Binary(bytes) => Some(base(WebSocketOpcode::Binary, &bytes)),
        Message::Ping(bytes) => Some(base(WebSocketOpcode::Ping, &bytes)),
        Message::Pong(bytes) => Some(base(WebSocketOpcode::Pong, &bytes)),
        Message::Close(frame) => Some(WebSocketFrame {
            dispatch_id: String::new(),
            direction: WebSocketDirection::Response,
            sequence: 0,
            opcode: WebSocketOpcode::Close,
            payload_base64: String::new(),
            close_code: frame.as_ref().map(|frame| u16::from(frame.code)),
            close_reason: frame.map(|frame| frame.reason.to_string()),
            terminal: true,
        }),
        Message::Frame(_) => None,
    }
}

impl NativeHttpExecutor {
    /// Creates an executor with bounded connect/read/write time and response size.
    #[must_use]
    pub fn new(timeout: Duration, maximum_response_bytes: usize) -> Self {
        Self {
            timeout,
            maximum_response_bytes,
        }
    }

    fn execute_http(
        &self,
        method: &str,
        target: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<NativeResponse, RelayError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.relay_client.execute_http", product_os_log_trace::spans::SpanKind::Client, &[]);
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        #[allow(unused_mut)]
        let mut operation = || {
            let target = HttpTarget::parse(target)?;
            let mut connection = HttpConnection::connect(&target, self.timeout)?;
            let mut request = format!(
                "{method} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: {}\r\n",
                target.path,
                target.host_header,
                body.len()
            );
            for (name, value) in headers {
                // Header names and values are protocol data received from the gateway. Rejecting
                // line breaks prevents a relay client from becoming a request-smuggling primitive.
                if name.is_empty()
                    || name.contains(['\r', '\n', ':'])
                    || value.contains(['\r', '\n'])
                    || name.eq_ignore_ascii_case("host")
                    || name.eq_ignore_ascii_case("content-length")
                    || name.eq_ignore_ascii_case("connection")
                {
                    return Err(RelayError::new(
                        RelayErrorCode::InvalidMessage,
                        "native HTTP request contains a forbidden header",
                    ));
                }
                request.push_str(name);
                request.push_str(": ");
                request.push_str(value);
                request.push_str("\r\n");
            }
            request.push_str("\r\n");
            connection
                .write_all(request.as_bytes())
                .and_then(|()| connection.write_all(body))
                .map_err(|_| {
                    RelayError::new(
                        RelayErrorCode::StreamError,
                        "native HTTP target write failed",
                    )
                })?;
            connection.flush().map_err(|_| {
                RelayError::new(
                    RelayErrorCode::StreamError,
                    "native HTTP target flush failed",
                )
            })?;
            let mut response_reader = HttpResponseDeadlineReader {
                connection: &mut connection,
                deadline: std::time::Instant::now() + self.timeout,
            };
            parse_http_response(&mut response_reader, self.maximum_response_bytes)
        };
        #[cfg(feature = "distributed-tracing")]
        let result = span.in_scope(operation);
        #[cfg(not(feature = "distributed-tracing"))]
        let result = operation();
        #[cfg(feature = "distributed-tracing")]
        span.end(if result.is_ok() {
            product_os_log_trace::spans::SpanOutcome::Completed
        } else {
            product_os_log_trace::spans::SpanOutcome::Failed
        });
        result
    }
}

impl Default for NativeHttpExecutor {
    fn default() -> Self {
        Self::new(
            Duration::from_secs(30),
            product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES,
        )
    }
}

impl NativeRequestExecutor for NativeHttpExecutor {
    fn clone_for_background_work(&self) -> Option<Box<dyn NativeRequestExecutor>> {
        Some(Box::new(self.clone()))
    }

    fn execute(
        &self,
        method: &str,
        target: &str,
        headers: &[(String, String)],
        body: &[u8],
        websocket: bool,
    ) -> Result<NativeResponse, RelayError> {
        if websocket {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "use the persistent WebSocket executor for WebSocket targets",
            ));
        }
        self.execute_http(method, target, headers, body)
    }
}

#[derive(Debug)]
struct HttpTarget {
    secure: bool,
    host: String,
    host_header: String,
    authority: String,
    path: String,
}

impl HttpTarget {
    fn parse(target: &str) -> Result<Self, RelayError> {
        let (secure, rest) = if let Some(rest) = target.strip_prefix("http://") {
            (false, rest)
        } else if let Some(rest) = target.strip_prefix("https://") {
            (true, rest)
        } else {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "native executor accepts only absolute HTTP(S) targets",
            ));
        };
        let (authority, path) = match rest.split_once('/') {
            Some((authority, path)) => (authority, format!("/{path}")),
            None => (rest, "/".to_owned()),
        };
        if authority.is_empty() || authority.contains('@') || authority.contains(['?', '#']) {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "invalid HTTP target authority",
            ));
        }
        let default_port = if secure { 443 } else { 80 };
        let (host, port, ipv6) = if let Some(stripped) = authority.strip_prefix('[') {
            let (host, port) = stripped.split_once(']').ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "invalid IPv6 HTTP authority",
                )
            })?;
            let port = port.strip_prefix(':').map_or(Ok(default_port), |port| {
                port.parse::<u16>().map_err(|_| {
                    RelayError::new(RelayErrorCode::InvalidMessage, "invalid HTTP target port")
                })
            })?;
            (host.to_owned(), port, true)
        } else if let Some((host, port)) = authority.rsplit_once(':') {
            if host.contains(':') {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "IPv6 HTTP target must use brackets",
                ));
            }
            (
                host.to_owned(),
                port.parse::<u16>().map_err(|_| {
                    RelayError::new(RelayErrorCode::InvalidMessage, "invalid HTTP target port")
                })?,
                false,
            )
        } else {
            (authority.to_owned(), default_port, false)
        };
        if host.is_empty() {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "invalid HTTP target host",
            ));
        }
        let host_header = authority.to_owned();
        let socket_authority = if ipv6 {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        Ok(Self {
            secure,
            host,
            host_header,
            authority: socket_authority,
            path,
        })
    }
}

enum HttpConnection {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

/// Applies one total response-read deadline, rather than resetting the full timeout after every
/// small read from a slow streaming target.
struct HttpResponseDeadlineReader<'a> {
    connection: &'a mut HttpConnection,
    deadline: std::time::Instant,
}

impl Read for HttpResponseDeadlineReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let remaining = self
            .deadline
            .checked_duration_since(std::time::Instant::now())
            .filter(|duration| !duration.is_zero())
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::TimedOut))?;
        self.connection.set_read_timeout(Some(remaining))?;
        self.connection.read(buffer)
    }
}

impl HttpConnection {
    fn set_read_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        match self {
            Self::Plain(stream) => stream.set_read_timeout(timeout),
            Self::Tls(stream) => stream.sock.set_read_timeout(timeout),
        }
    }

    fn connect(target: &HttpTarget, timeout: Duration) -> Result<Self, RelayError> {
        let addresses = target
            .authority
            .to_socket_addrs()
            .map_err(|_| RelayError::new(RelayErrorCode::InvalidMessage, "invalid HTTP target"))?
            .collect::<Vec<_>>();
        if addresses.is_empty() {
            return Err(RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "HTTP target resolved to no addresses",
            ));
        }
        // Hostnames such as `localhost` may resolve to both IPv6 and IPv4 addresses while a
        // local fixture or service listens on only one family. Try each resolved address rather
        // than treating the first DNS result as the only usable route.
        let mut stream = None;
        for address in addresses {
            if let Ok(connected) = TcpStream::connect_timeout(&address, timeout) {
                stream = Some(connected);
                break;
            }
        }
        let stream = stream.ok_or_else(|| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "native HTTP connection failed",
            )
        })?;
        stream
            .set_read_timeout(Some(timeout))
            .and_then(|()| stream.set_write_timeout(Some(timeout)))
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "could not configure native HTTP timeouts",
                )
            })?;
        if !target.secure {
            return Ok(Self::Plain(stream));
        }
        let roots =
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let provider = Arc::new(product_os_security::quantum_tls_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::InvalidToken,
                    "relay TLS protocol configuration is invalid",
                )
            })?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let server_name =
            rustls_pki_types::ServerName::try_from(target.host.clone()).map_err(|_| {
                RelayError::new(RelayErrorCode::InvalidMessage, "invalid HTTPS server name")
            })?;
        let connection =
            rustls::ClientConnection::new(Arc::new(config), server_name).map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "could not initialize HTTPS connection",
                )
            })?;
        Ok(Self::Tls(Box::new(rustls::StreamOwned::new(
            connection, stream,
        ))))
    }
}

impl Read for HttpConnection {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(stream) => stream.read(buffer),
            Self::Tls(stream) => stream.read(buffer),
        }
    }
}
impl Write for HttpConnection {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(stream) => stream.write(buffer),
            Self::Tls(stream) => stream.write(buffer),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Plain(stream) => stream.flush(),
            Self::Tls(stream) => stream.flush(),
        }
    }
}

fn parse_http_response(
    connection: &mut impl Read,
    maximum: usize,
) -> Result<NativeResponse, RelayError> {
    const MAX_HEADER_BYTES: usize = 32 * 1024;
    const MAX_INFORMATIONAL_RESPONSES: usize = 8;
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 4096];
    let mut informational_responses = 0;
    let (status, mut headers, headers_end) = loop {
        let headers_end = read_http_headers(connection, &mut bytes, &mut buffer, MAX_HEADER_BYTES)?;
        let head = std::str::from_utf8(&bytes[..headers_end]).map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidMessage,
                "native HTTP response headers are not UTF-8",
            )
        })?;
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|status| status.parse::<u16>().ok())
            .ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "native HTTP response status is invalid",
                )
            })?;
        let headers = lines
            .filter_map(|line| {
                line.split_once(':')
                    .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
            })
            .collect::<Vec<_>>();
        if (100..200).contains(&status) && status != 101 {
            informational_responses += 1;
            if informational_responses > MAX_INFORMATIONAL_RESPONSES {
                return Err(RelayError::new(
                    RelayErrorCode::SizeLimitExceeded,
                    "too many informational HTTP responses",
                ));
            }
            bytes.drain(..headers_end);
            continue;
        }
        break (status, headers, headers_end);
    };

    let bodyless = (100..200).contains(&status) || status == 204 || status == 304;
    let body_start = headers_end;
    let body = if bodyless {
        Vec::new()
    } else if header_has_token(&headers, "transfer-encoding", "chunked") {
        let decoded = loop {
            if let Some(decoded) = try_decode_chunked(&bytes[body_start..], maximum)? {
                break decoded;
            }
            if bytes.len().saturating_sub(body_start) > maximum.saturating_add(64 * 1024) {
                return Err(RelayError::new(
                    RelayErrorCode::SizeLimitExceeded,
                    "native HTTP response exceeds configured limit",
                ));
            }
            let read = read_http_more(connection, &mut bytes, &mut buffer, false)?;
            if read == 0 {
                return Err(RelayError::new(
                    RelayErrorCode::StreamError,
                    "native HTTP target closed before complete chunked body",
                ));
            }
        };
        headers.retain(|(name, _)| !name.eq_ignore_ascii_case("transfer-encoding"));
        headers.retain(|(name, _)| !name.eq_ignore_ascii_case("content-length"));
        headers.push(("Content-Length".into(), decoded.len().to_string()));
        decoded
    } else if let Some(length) = header_value(&headers, "content-length") {
        let length = length.parse::<usize>().map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidMessage,
                "native HTTP response content length is invalid",
            )
        })?;
        if length > maximum {
            return Err(RelayError::new(
                RelayErrorCode::SizeLimitExceeded,
                "native HTTP response exceeds configured limit",
            ));
        }
        let body_end = body_start.saturating_add(length);
        while bytes.len() < body_end {
            if read_http_more(connection, &mut bytes, &mut buffer, false)? == 0 {
                return Err(RelayError::new(
                    RelayErrorCode::StreamError,
                    "native HTTP target closed before complete body",
                ));
            }
        }
        bytes[body_start..body_end].to_vec()
    } else {
        // RFC 9112 permits close-delimited responses. A TLS peer that closes TCP without sending
        // close_notify is common; rustls reports that as UnexpectedEof, which is the delimiter in
        // this framing mode rather than a truncated Content-Length body.
        loop {
            match read_http_more(connection, &mut bytes, &mut buffer, true)? {
                0 => break,
                _ if bytes.len().saturating_sub(body_start) > maximum => {
                    return Err(RelayError::new(
                        RelayErrorCode::SizeLimitExceeded,
                        "native HTTP response exceeds configured limit",
                    ));
                }
                _ => {}
            }
        }
        bytes[body_start..].to_vec()
    };
    Ok(NativeResponse {
        status,
        headers,
        body,
    })
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(header, _)| header.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

fn header_has_token(headers: &[(String, String)], name: &str, token: &str) -> bool {
    header_value(headers, name).is_some_and(|value| {
        value
            .split(',')
            .any(|candidate| candidate.trim().eq_ignore_ascii_case(token))
    })
}

fn read_http_headers(
    connection: &mut impl Read,
    bytes: &mut Vec<u8>,
    buffer: &mut [u8],
    maximum_header_bytes: usize,
) -> Result<usize, RelayError> {
    loop {
        if let Some(index) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            return Ok(index + 4);
        }
        if bytes.len() >= maximum_header_bytes {
            return Err(RelayError::new(
                RelayErrorCode::SizeLimitExceeded,
                "native HTTP response headers exceed configured limit",
            ));
        }
        if read_http_more(connection, bytes, buffer, false)? == 0 {
            return Err(RelayError::new(
                RelayErrorCode::StreamError,
                "native HTTP target closed before response headers",
            ));
        }
    }
}

fn read_http_more(
    connection: &mut impl Read,
    bytes: &mut Vec<u8>,
    buffer: &mut [u8],
    allow_unexpected_eof: bool,
) -> Result<usize, RelayError> {
    match connection.read(buffer) {
        Ok(0) => Ok(0),
        Ok(read) => {
            bytes.extend_from_slice(&buffer[..read]);
            Ok(read)
        }
        Err(error) if allow_unexpected_eof && error.kind() == std::io::ErrorKind::UnexpectedEof => {
            Ok(0)
        }
        Err(error) => Err(RelayError::new(
            if matches!(
                error.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ) {
                RelayErrorCode::Timeout
            } else {
                RelayErrorCode::StreamError
            },
            format!(
                "native HTTP target read failed ({})",
                native_http_io_error_kind(error.kind())
            ),
        )),
    }
}

/// Returns decoded body bytes and the number of encoded bytes consumed once a full chunk stream
/// has arrived. `None` means more bytes are needed; malformed framing fails closed.
fn try_decode_chunked(
    encoded: &[u8],
    maximum_body_bytes: usize,
) -> Result<Option<Vec<u8>>, RelayError> {
    let invalid = || {
        RelayError::new(
            RelayErrorCode::InvalidMessage,
            "native HTTP chunked response is malformed",
        )
    };
    let mut cursor = 0;
    let mut decoded = Vec::new();
    loop {
        let Some(line_end) = encoded[cursor..]
            .windows(2)
            .position(|window| window == b"\r\n")
        else {
            return Ok(None);
        };
        let line_end = cursor + line_end;
        let line = std::str::from_utf8(&encoded[cursor..line_end]).map_err(|_| invalid())?;
        let size = usize::from_str_radix(line.split(';').next().ok_or_else(invalid)?.trim(), 16)
            .map_err(|_| invalid())?;
        cursor = line_end + 2;
        if size == 0 {
            loop {
                let Some(trailer_end) = encoded[cursor..]
                    .windows(2)
                    .position(|window| window == b"\r\n")
                else {
                    return Ok(None);
                };
                let trailer_end = cursor + trailer_end;
                if trailer_end == cursor {
                    return Ok(Some(decoded));
                }
                let trailer =
                    std::str::from_utf8(&encoded[cursor..trailer_end]).map_err(|_| invalid())?;
                if !trailer.contains(':') {
                    return Err(invalid());
                }
                cursor = trailer_end + 2;
            }
        }
        if size > maximum_body_bytes.saturating_sub(decoded.len()) {
            return Err(RelayError::new(
                RelayErrorCode::SizeLimitExceeded,
                "native HTTP response exceeds configured limit",
            ));
        }
        let chunk_end = cursor.checked_add(size).ok_or_else(invalid)?;
        let framed_end = chunk_end.checked_add(2).ok_or_else(invalid)?;
        if encoded.len() < framed_end {
            return Ok(None);
        }
        if &encoded[chunk_end..framed_end] != b"\r\n" {
            return Err(invalid());
        }
        decoded.extend_from_slice(&encoded[cursor..chunk_end]);
        cursor = framed_end;
    }
}

fn native_http_io_error_kind(kind: std::io::ErrorKind) -> &'static str {
    match kind {
        std::io::ErrorKind::TimedOut => "timed_out",
        std::io::ErrorKind::WouldBlock => "would_block",
        std::io::ErrorKind::ConnectionReset => "connection_reset",
        std::io::ErrorKind::ConnectionAborted => "connection_aborted",
        std::io::ErrorKind::UnexpectedEof => "unexpected_eof",
        std::io::ErrorKind::BrokenPipe => "broken_pipe",
        _ => "other_io_error",
    }
}

/// Test-only helper for asserting that a TCP bridge retains ownership across blocking work.
#[cfg(test)]
async fn run_native_tcp_worker<T: Send + 'static>(
    mut stream: NativeTcpBridge,
    operation: impl FnOnce(&mut NativeTcpBridge) -> Result<T, RelayError> + Send + 'static,
) -> Result<(NativeTcpBridge, Result<T, RelayError>), RelayError> {
    tokio::task::spawn_blocking(move || {
        let result = operation(&mut stream);
        (stream, result)
    })
    .await
    .map_err(|_| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "native TCP worker stopped unexpectedly",
        )
    })
}

/// Runs one blocking target WebSocket operation while retaining session ownership on ordinary
/// target errors. A worker failure is terminal because Tokio cannot recover the moved session.
async fn run_native_websocket_worker<T: Send + 'static>(
    mut stream: Box<dyn NativeWebSocketSession>,
    operation: impl FnOnce(&mut dyn NativeWebSocketSession) -> Result<T, RelayError> + Send + 'static,
) -> Result<(Box<dyn NativeWebSocketSession>, Result<T, RelayError>), RelayError> {
    tokio::task::spawn_blocking(move || {
        let result = operation(stream.as_mut());
        (stream, result)
    })
    .await
    .map_err(|_| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "native WebSocket worker stopped unexpectedly",
        )
    })
}

/// Synchronous native raw-TCP bridge opened only after relay-token validation.
pub struct NativeTcpBridge {
    stream: TcpStream,
}

/// Connected native UDP socket opened only after relay-token validation.
pub struct NativeUdpBridge {
    socket: UdpSocket,
}

impl NativeUdpBridge {
    /// Validates a UDP relay token and opens a connected UDP socket.
    pub fn connect(
        authority: &str,
        relay_token: &str,
        validator: &dyn RelayTokenValidator,
        timeout: Duration,
    ) -> Result<Self, RelayError> {
        validator.validate(relay_token, "UDP", authority)?;
        Self::connect_validated(authority, timeout)
    }

    /// Opens a connected socket only after validation has completed before DNS resolution.
    fn connect_validated(authority: &str, timeout: Duration) -> Result<Self, RelayError> {
        let address = authority
            .to_socket_addrs()
            .map_err(|_| RelayError::new(RelayErrorCode::InvalidMessage, "invalid UDP authority"))?
            .next()
            .ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "UDP authority resolved to no addresses",
                )
            })?;
        let bind = if address.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        let socket = UdpSocket::bind(bind).map_err(|_| {
            RelayError::new(RelayErrorCode::ClientUnavailable, "native UDP bind failed")
        })?;
        socket.connect(address).map_err(|_| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "native UDP connection failed",
            )
        })?;
        // A bounded receive timeout lets the WSS owner re-check lifecycle state while retaining
        // a continuous receiver for server-initiated UDP/QUIC datagrams.
        socket
            .set_read_timeout(Some(timeout.min(Duration::from_secs(2))))
            .and_then(|()| socket.set_write_timeout(Some(timeout)))
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "could not configure native UDP timeouts",
                )
            })?;
        Ok(Self { socket })
    }

    fn try_clone(&self) -> Result<Self, RelayError> {
        self.socket
            .try_clone()
            .map(|socket| Self { socket })
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "could not clone native UDP socket",
                )
            })
    }

    fn send(&self, bytes: &[u8]) -> Result<(), RelayError> {
        self.socket
            .send(bytes)
            .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "native UDP send failed"))?;
        Ok(())
    }

    fn receive(&self, maximum: usize) -> Result<Vec<u8>, RelayError> {
        let mut buffer = vec![0_u8; maximum.min(MAX_UDP_DATAGRAM_BYTES)];
        let length = self.socket.recv(&mut buffer).map_err(|_| {
            RelayError::new(
                RelayErrorCode::Timeout,
                "native UDP receive failed or timed out",
            )
        })?;
        buffer.truncate(length);
        Ok(buffer)
    }
}

impl NativeTcpBridge {
    /// Validates the gateway token, resolves `authority`, and opens a bounded native TCP stream.
    pub fn connect(
        authority: &str,
        relay_token: &str,
        validator: &dyn RelayTokenValidator,
        timeout: Duration,
    ) -> Result<Self, RelayError> {
        validator.validate(relay_token, "CONNECT", authority)?;
        Self::connect_validated(authority, timeout)
    }

    /// Opens a bounded native TCP stream after the caller has already validated the relay token.
    ///
    /// This is private so all public target access retains the validation-before-DNS invariant.
    fn connect_validated(authority: &str, timeout: Duration) -> Result<Self, RelayError> {
        let addresses = authority
            .to_socket_addrs()
            .map_err(|_| RelayError::new(RelayErrorCode::InvalidMessage, "invalid TCP authority"))?
            .collect::<Vec<_>>();
        if addresses.is_empty() {
            return Err(RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "TCP authority resolved to no addresses",
            ));
        }
        // Retain the caller's total connection budget when several A/AAAA
        // records are returned. Without this split, a 30-second request can
        // silently turn into N sequential 30-second requests.
        let per_address_timeout =
            std::cmp::max(timeout / addresses.len() as u32, Duration::from_millis(1));
        let mut stream = None;
        // `getaddrinfo` commonly returns IPv6 before IPv4. A relay participant
        // may have only one family available (especially after a Wi-Fi/cellular
        // transition), so treating the first result as authoritative makes a
        // valid authority spuriously fail. Try every resolver result while
        // retaining the caller's overall bounded connection budget.
        for address in addresses {
            if let Ok(candidate) = TcpStream::connect_timeout(&address, per_address_timeout) {
                stream = Some(candidate);
                break;
            }
        }
        let stream = stream.ok_or_else(|| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "native TCP connection failed for every resolved address",
            )
        })?;
        stream
            .set_read_timeout(Some(timeout))
            .and_then(|()| stream.set_write_timeout(Some(timeout)))
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "could not configure native TCP timeouts",
                )
            })?;
        Ok(Self { stream })
    }

    /// Writes bytes to the native target connection.
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), RelayError> {
        self.stream
            .write_all(bytes)
            .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "native TCP write failed"))
    }

    /// Duplicates the underlying socket so a blocking read and ordered write-side operations can
    /// progress independently on the same full-duplex TCP connection.
    fn try_clone(&self) -> Result<Self, RelayError> {
        self.stream
            .try_clone()
            .map(|stream| Self { stream })
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "could not clone native TCP connection",
                )
            })
    }

    /// Reads at most `maximum` target bytes. An empty vector represents EOF.
    pub fn read(&mut self, maximum: usize) -> Result<Vec<u8>, RelayError> {
        let mut buffer = vec![0_u8; maximum];
        let read = self
            .stream
            .read(&mut buffer)
            .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "native TCP read failed"))?;
        buffer.truncate(read);
        Ok(buffer)
    }

    /// Half-closes the native write direction while preserving reads.
    pub fn close_write(&self) -> Result<(), RelayError> {
        match self.stream.shutdown(std::net::Shutdown::Write) {
            Ok(()) => Ok(()),
            // A remote peer can send EOF before the SOCKS upload side reaches its own EOF. The
            // desired write-half state is already achieved in that case, so shutdown is
            // deliberately idempotent rather than turning a completed relay into an error.
            Err(error) if error.kind() == std::io::ErrorKind::NotConnected => Ok(()),
            Err(_) => Err(RelayError::new(
                RelayErrorCode::StreamError,
                "native TCP close failed",
            )),
        }
    }
}

/// Public lifecycle state, safe to expose to a UI.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClientState {
    /// No enrollment bearer is available.
    Stopped,
    /// A bearer exists and the client is waiting to connect.
    Offline,
    /// The WSS enrollment exchange is in progress.
    Enrolling,
    /// The client can accept gateway work.
    Active,
    /// The client will finish existing work but accepts no new work.
    Draining,
    /// The gateway rejected the enrollment or session.
    Revoked,
}

/// Records whether the participant has granted relay consent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConsentState {
    /// No enrollment bearer may be saved or used.
    Required,
    /// The participant has granted consent for the current local enrollment.
    Granted,
    /// Consent has been withdrawn locally or by gateway revocation.
    Withdrawn,
}

/// Evidence classification for traffic executed by this client.
///
/// Native TCP is opaque at this boundary. Only HTTP(S) requests executed through the inspectable
/// request executor may be offered to a parseable evidence pipeline.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTrafficClassification {
    /// Parsed HTTP(S) request/response traffic.
    InspectableHttp,
    /// Opaque TCP bytes with no plaintext capture claim.
    OpaqueTcp,
    /// Persistent WebSocket frames whose payload should be handled as stream evidence.
    WebSocket,
}

/// Tauri-independent native relay client state machine.
pub struct NativeRelayClient<S> {
    storage: S,
    state: ClientState,
    gateway_session: Option<String>,
    gateway_session_expires_at_ms: Option<u64>,
    outbound_session_sequence: AtomicU64,
    consent: ConsentState,
    bytes_sent: AtomicU64,
    bytes_received: AtomicU64,
    heartbeats_sent: AtomicU64,
    heartbeats_acknowledged: AtomicU64,
    last_heartbeat_ack_ms: AtomicU64,
    gateway_heartbeats_received: AtomicU64,
    gateway_heartbeats_acknowledged: AtomicU64,
    ui_events: Option<Arc<dyn UiEventSink>>,
}

impl<S: SecureStorage> NativeRelayClient<S> {
    /// Creates a client and restores only the presence of its secure enrollment bearer.
    pub fn restore(storage: S) -> Result<Self, RelayError> {
        let state = if storage.load_enrollment_bearer()?.is_some() {
            ClientState::Offline
        } else {
            ClientState::Stopped
        };
        Ok(Self {
            storage,
            state,
            gateway_session: None,
            gateway_session_expires_at_ms: None,
            outbound_session_sequence: AtomicU64::new(0),
            consent: if state == ClientState::Stopped {
                ConsentState::Required
            } else {
                ConsentState::Granted
            },
            bytes_sent: AtomicU64::new(0),
            bytes_received: AtomicU64::new(0),
            heartbeats_sent: AtomicU64::new(0),
            heartbeats_acknowledged: AtomicU64::new(0),
            last_heartbeat_ack_ms: AtomicU64::new(0),
            gateway_heartbeats_received: AtomicU64::new(0),
            gateway_heartbeats_acknowledged: AtomicU64::new(0),
            ui_events: None,
        })
    }

    /// Attaches a sanitized status sink owned by a platform host.
    ///
    /// The sink receives lifecycle and byte-counter updates only; it never receives enrollment
    /// credentials, gateway sessions, relay tokens, or target URLs.
    #[must_use]
    pub fn with_ui_event_sink(mut self, sink: Arc<dyn UiEventSink>) -> Self {
        self.ui_events = Some(sink);
        self.publish_status();
        self
    }

    fn publish_status(&self) {
        if let Some(sink) = &self.ui_events {
            sink.status_changed(self.status());
        }
    }

    /// Returns state suitable for consent and status UI.
    #[must_use]
    pub fn state(&self) -> ClientState {
        self.state
    }

    /// Returns sanitized state for UI and diagnostics.
    #[must_use]
    pub fn status(&self) -> NativeClientStatus {
        NativeClientStatus {
            state: self.state,
            consent_granted: self.consent == ConsentState::Granted,
            session_active: self.gateway_session.is_some(),
            bytes_sent: self.bytes_sent.load(Ordering::Relaxed),
            bytes_received: self.bytes_received.load(Ordering::Relaxed),
            heartbeats_sent: self.heartbeats_sent.load(Ordering::Relaxed),
            heartbeats_acknowledged: self.heartbeats_acknowledged.load(Ordering::Relaxed),
            last_heartbeat_ack_ms: self.last_heartbeat_ack_ms.load(Ordering::Relaxed),
            gateway_heartbeats_received: self.gateway_heartbeats_received.load(Ordering::Relaxed),
            gateway_heartbeats_acknowledged: self
                .gateway_heartbeats_acknowledged
                .load(Ordering::Relaxed),
        }
    }

    /// Returns whether the current short-lived gateway session has expired.
    #[must_use]
    pub fn gateway_session_expired(&self, now_ms: u64) -> bool {
        self.gateway_session_expires_at_ms
            .is_some_and(|expires_at_ms| now_ms >= expires_at_ms)
    }

    /// Returns the current consent state without exposing stored credentials.
    #[must_use]
    pub fn consent_state(&self) -> ConsentState {
        self.consent
    }

    /// Classifies target traffic for a host evidence pipeline.
    #[must_use]
    pub fn classify_traffic(websocket: bool) -> NativeTrafficClassification {
        if websocket {
            NativeTrafficClassification::WebSocket
        } else {
            NativeTrafficClassification::InspectableHttp
        }
    }

    /// Classifies a raw TCP stream as opaque.
    #[must_use]
    pub fn classify_raw_tcp() -> NativeTrafficClassification {
        NativeTrafficClassification::OpaqueTcp
    }

    /// Returns the next authenticated message sequence for the current WSS enrollment.
    fn next_session_sequence(&self) -> u64 {
        self.outbound_session_sequence
            .fetch_add(1, Ordering::Relaxed)
    }

    fn record_sent(&self, count: usize) {
        self.bytes_sent
            .fetch_add(u64::try_from(count).unwrap_or(u64::MAX), Ordering::Relaxed);
        self.publish_status();
    }

    fn record_received(&self, count: usize) {
        self.bytes_received
            .fetch_add(u64::try_from(count).unwrap_or(u64::MAX), Ordering::Relaxed);
        self.publish_status();
    }

    fn record_heartbeat_sent(&self) {
        self.heartbeats_sent.fetch_add(1, Ordering::Relaxed);
        self.publish_status();
    }

    fn record_heartbeat_acknowledged(&self, acknowledged_at_ms: u64) {
        self.heartbeats_acknowledged.fetch_add(1, Ordering::Relaxed);
        self.last_heartbeat_ack_ms
            .store(acknowledged_at_ms, Ordering::Relaxed);
        self.publish_status();
    }

    fn record_gateway_heartbeat_acknowledged(&self) {
        self.gateway_heartbeats_received
            .fetch_add(1, Ordering::Relaxed);
        self.gateway_heartbeats_acknowledged
            .fetch_add(1, Ordering::Relaxed);
        self.publish_status();
    }

    /// Stores a newly granted enrollment bearer and starts the connection lifecycle.
    pub fn enroll(&mut self, bearer: &str) -> Result<(), RelayError> {
        if bearer.is_empty() {
            return Err(RelayError::new(
                RelayErrorCode::InvalidToken,
                "enrollment bearer is empty",
            ));
        }
        self.storage.save_enrollment_bearer(bearer)?;
        self.consent = ConsentState::Granted;
        self.state = ClientState::Offline;
        self.publish_status();
        Ok(())
    }

    /// Emits the first WSS protocol frame for this native client.
    pub fn hello(&mut self) -> Result<RelayMessage, RelayError> {
        self.hello_with_capabilities(Capabilities {
            native_http: true,
            native_websocket: true,
            native_tcp: true,
            native_udp: true,
            ..Capabilities::default()
        })
    }

    /// Emits the first WSS frame for an embedded ingress-agent SDK session.
    ///
    /// Such a session is intentionally not an egress participant: it asks the
    /// gateway for assignments through separately authorized relay devices.
    pub fn hello_as_ingress_agent(&mut self) -> Result<RelayMessage, RelayError> {
        self.hello_with_capabilities(Capabilities {
            agent_ingress: true,
            ..Capabilities::default()
        })
    }

    fn hello_with_capabilities(
        &mut self,
        capabilities: Capabilities,
    ) -> Result<RelayMessage, RelayError> {
        if self.state != ClientState::Offline {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "client is not ready to connect",
            ));
        }
        self.state = ClientState::Enrolling;
        self.publish_status();
        Ok(RelayMessage::Hello {
            client_kind: ClientKind::Native,
            capabilities,
        })
    }

    /// Emits the enrollment frame after a successful hello exchange.
    pub fn enrollment_frame(&self) -> Result<RelayMessage, RelayError> {
        let bearer = self.storage.load_enrollment_bearer()?.ok_or_else(|| {
            RelayError::new(
                RelayErrorCode::InvalidToken,
                "no enrollment bearer is stored",
            )
        })?;
        Ok(RelayMessage::Enroll {
            enrollment_jwt: bearer,
        })
    }

    /// Builds one authenticated-ingress direct assignment request.
    ///
    /// The returned inner message must be passed to the existing session-frame
    /// writer, which supplies the short-lived gateway session and monotonic
    /// sequence. Keeping that authentication state in this client prevents an
    /// Android/iOS embedding from manufacturing control-plane frames itself.
    pub fn direct_assignment_request(
        &self,
        request: &NativeAgentDirectRequest,
    ) -> Result<RelayMessage, RelayError> {
        if self.state != ClientState::Active {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "native ingress agent is not enrolled",
            ));
        }
        request.validate()?;
        Ok(RelayMessage::RequestDirectAssignment {
            dispatch_id: request.dispatch_id.clone(),
            method: request.method.clone(),
            path: request.authority.clone(),
            egress_label: request.egress_label.clone(),
            source_application_id: request.source_application_id.clone(),
            affinity_client_id: request.affinity_client_id.clone(),
        })
    }

    /// Builds an authenticated relay listener advertisement. The caller gets
    /// the endpoint from its native UDP/STUN runtime; this client only permits
    /// the existing gateway-session writer to carry bounded metadata.
    pub fn direct_endpoint_advertisement(
        &self,
        endpoint: product_os_relay::direct::DirectPeerEndpoint,
    ) -> Result<RelayMessage, RelayError> {
        if self.state != ClientState::Active {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "native relay is not enrolled",
            ));
        }
        endpoint.validate()?;
        Ok(RelayMessage::AdvertiseDirectEndpoint { endpoint })
    }

    /// Accepts the gateway's short-lived session confirmation.
    pub fn accept_enrollment(&mut self, message: RelayMessage) -> Result<(), RelayError> {
        match message {
            RelayMessage::EnrollmentAccepted {
                gateway_session,
                expires_at_ms,
            } => {
                self.gateway_session = Some(gateway_session);
                self.gateway_session_expires_at_ms = Some(expires_at_ms);
                self.outbound_session_sequence.store(0, Ordering::Relaxed);
                self.state = ClientState::Active;
                self.publish_status();
                Ok(())
            }
            RelayMessage::Error { code, message, .. } => {
                self.storage.clear_enrollment_bearer()?;
                self.gateway_session = None;
                self.gateway_session_expires_at_ms = None;
                self.outbound_session_sequence.store(0, Ordering::Relaxed);
                self.state = ClientState::Revoked;
                self.consent = ConsentState::Withdrawn;
                self.publish_status();
                Err(RelayError::new(code, message))
            }
            _ => Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "expected enrollment confirmation",
            )),
        }
    }

    /// Moves the client to draining state without discarding its enrollment.
    pub fn drain(&mut self) {
        if self.state == ClientState::Active {
            self.state = ClientState::Draining;
            self.publish_status();
        }
    }

    /// Forwards a host lifecycle event without granting the host a policy-bypass path.
    pub fn handle_lifecycle_event(&mut self, event: LifecycleEvent) -> Result<(), RelayError> {
        match event {
            LifecycleEvent::Foreground => {
                if self.state == ClientState::Draining {
                    self.prepare_reconnect();
                }
                Ok(())
            }
            LifecycleEvent::Background => {
                self.drain();
                Ok(())
            }
            LifecycleEvent::Stop => self.stop_and_revoke(),
        }
    }

    fn prepare_reconnect(&mut self) {
        if !matches!(self.state, ClientState::Stopped | ClientState::Revoked) {
            self.gateway_session = None;
            self.gateway_session_expires_at_ms = None;
            self.outbound_session_sequence.store(0, Ordering::Relaxed);
            self.state = ClientState::Offline;
            self.publish_status();
        }
    }

    /// Clears all locally held credentials after an explicit stop or revocation.
    pub fn stop_and_revoke(&mut self) -> Result<(), RelayError> {
        self.storage.clear_enrollment_bearer()?;
        self.gateway_session = None;
        self.gateway_session_expires_at_ms = None;
        self.outbound_session_sequence.store(0, Ordering::Relaxed);
        self.state = ClientState::Stopped;
        self.consent = ConsentState::Withdrawn;
        self.publish_status();
        Ok(())
    }

    /// Executes one gateway command after validating its target token.
    ///
    /// The returned frames are correlated by the original dispatch ID and are deliberately
    /// ordered as metadata, response body, then terminal completion.
    pub fn execute_request(
        &self,
        message: RelayMessage,
        validator: &dyn RelayTokenValidator,
        executor: &dyn NativeRequestExecutor,
    ) -> Result<Vec<RelayMessage>, RelayError> {
        if self.state != ClientState::Active {
            return Err(RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "native client is not active",
            ));
        }
        let RelayMessage::ExecuteRequest {
            dispatch_id,
            relay_token,
            method,
            target,
            headers,
            body_base64,
            body_length,
            websocket,
            ..
        } = message
        else {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "expected execute_request command",
            ));
        };
        if body_length.is_some() {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "streamed HTTP request bodies require a WSS session",
            ));
        }
        validator.validate(&relay_token, &method, &target)?;
        let body = base64_decode(&body_base64)?;
        if body.len() > executor.maximum_request_body_bytes() {
            return Err(RelayError::new(
                RelayErrorCode::SizeLimitExceeded,
                "HTTP request body exceeds configured relay limit",
            ));
        }
        let response = executor.execute(&method, &target, &headers, &body, websocket)?;
        self.record_sent(body.len());
        self.record_received(response.body.len());
        let mut frames = vec![RelayMessage::ResponseMetadata {
            dispatch_id: dispatch_id.clone(),
            status: response.status,
            headers: response.headers,
        }];
        frames.extend(response_stream_chunks(&dispatch_id, &response.body));
        frames.push(RelayMessage::Complete {
            dispatch_id,
            status: Some(response.status),
        });
        Ok(frames)
    }
}

fn response_stream_chunks(dispatch_id: &str, body: &[u8]) -> Vec<RelayMessage> {
    if body.is_empty() {
        return vec![RelayMessage::StreamChunk {
            dispatch_id: dispatch_id.into(),
            direction: product_os_relay::protocol::StreamDirection::Response,
            sequence: 0,
            data_base64: String::new(),
        }];
    }
    body.chunks(MAX_RELAY_STREAM_CHUNK_BYTES)
        .enumerate()
        .map(|(sequence, chunk)| RelayMessage::StreamChunk {
            dispatch_id: dispatch_id.into(),
            direction: product_os_relay::protocol::StreamDirection::Response,
            sequence: u64::try_from(sequence).unwrap_or(u64::MAX),
            data_base64: base64_encode(chunk),
        })
        .collect()
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::new();
    for chunk in bytes.chunks(3) {
        let value = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        output.push(char::from(TABLE[((value >> 18) & 63) as usize]));
        output.push(char::from(TABLE[((value >> 12) & 63) as usize]));
        output.push(if chunk.len() > 1 {
            char::from(TABLE[((value >> 6) & 63) as usize])
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            char::from(TABLE[(value & 63) as usize])
        } else {
            '='
        });
    }
    output
}

fn base64_decode(input: &str) -> Result<Vec<u8>, RelayError> {
    fn value(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    if input.len() % 4 != 0 {
        return Err(RelayError::new(
            RelayErrorCode::InvalidMessage,
            "request body is not base64",
        ));
    }
    let mut bytes = Vec::new();
    for chunk in input.as_bytes().chunks(4) {
        let padding = chunk.iter().rev().take_while(|byte| **byte == b'=').count();
        if padding > 2 || (padding > 0 && chunk[..4 - padding].contains(&b'=')) {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "request body is not base64",
            ));
        }
        let mut value24 = 0_u32;
        for (index, byte) in chunk.iter().enumerate() {
            value24 |= u32::from(if *byte == b'=' {
                0
            } else {
                value(*byte).ok_or_else(|| {
                    RelayError::new(RelayErrorCode::InvalidMessage, "request body is not base64")
                })?
            }) << (18 - index * 6);
        }
        bytes.push((value24 >> 16) as u8);
        if padding < 2 {
            bytes.push((value24 >> 8) as u8);
        }
        if padding == 0 {
            bytes.push(value24 as u8);
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn test_gateway(
        listener: &tokio::net::TcpListener,
    ) -> (String, Vec<u8>, tokio_rustls::TlsAcceptor) {
        use product_os_security::certificates::{Certificates, CertificatesFormat};
        use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};

        let material = Certificates::new_self_signed(
            Vec::new(),
            Some(vec!["127.0.0.1".into()]),
            None,
            None,
            Some(1),
            Some(CertificatesFormat::Pem),
        );
        let ca = material.certificates[0].clone();
        let certificate = CertificateDer::from_pem_slice(&ca).unwrap();
        let key = PrivateKeyDer::from_pem_slice(&material.private).unwrap();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(
            product_os_security::quantum_tls_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .unwrap();
        (
            format!("wss://{}/v1/relay/native", listener.local_addr().unwrap()),
            ca,
            tokio_rustls::TlsAcceptor::from(Arc::new(config)),
        )
    }

    #[test]
    fn native_gateway_request_sends_the_canonical_https_origin() {
        use tokio_tungstenite::tungstenite::http::header::ORIGIN;

        let request = native_gateway_origin_request("wss://relay.example:9443/v1/relay")
            .expect("canonical WSS gateway should produce a request");
        assert_eq!(
            request.headers().get(ORIGIN).unwrap(),
            "https://relay.example:9443"
        );
        assert_eq!(request.uri().path(), "/v1/relay");
    }

    #[test]
    fn native_gateway_request_rejects_non_wss_or_credentialed_urls() {
        assert!(native_gateway_origin_request("ws://relay.example/v1/relay").is_err());
        assert!(native_gateway_origin_request("wss://user:secret@relay.example/v1/relay").is_err());
    }

    #[test]
    fn websocket_transport_diagnostic_reports_safe_io_category() {
        let error = native_wss_connect_error(tokio_tungstenite::tungstenite::Error::Io(
            io::Error::new(io::ErrorKind::TimedOut, "opaque-enrollment-secret"),
        ));
        let diagnostic = error.to_string();
        assert!(diagnostic.contains("connection timed out"));
        assert!(!diagnostic.contains("opaque-enrollment-secret"));
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn websocket_transport_diagnostic_classifies_darwin_socket_errno() {
        let error = native_wss_connect_error(tokio_tungstenite::tungstenite::Error::Io(
            io::Error::from_raw_os_error(60), // ETIMEDOUT
        ));
        assert!(error.to_string().contains("connection timed out"));
    }

    #[test]
    fn websocket_transport_diagnostic_preserves_unknown_os_error_details() {
        let error = native_wss_connect_error(tokio_tungstenite::tungstenite::Error::Io(
            io::Error::from_raw_os_error(9_999),
        ));
        let diagnostic = error.to_string();
        assert!(diagnostic.contains("OS code 9999"));
        assert!(diagnostic.contains("detail: Unknown error: 9999"));
    }

    struct Store(Mutex<Option<String>>);
    impl SecureStorage for Store {
        fn load_enrollment_bearer(&self) -> Result<Option<String>, RelayError> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn save_enrollment_bearer(&self, bearer: &str) -> Result<(), RelayError> {
            *self.0.lock().unwrap() = Some(bearer.into());
            Ok(())
        }
        fn clear_enrollment_bearer(&self) -> Result<(), RelayError> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }
    struct StatusCollector(Mutex<Vec<NativeClientStatus>>);
    impl UiEventSink for StatusCollector {
        fn status_changed(&self, status: NativeClientStatus) {
            self.0.lock().unwrap().push(status);
        }
    }
    struct FailingStore;
    impl SecureStorage for FailingStore {
        fn load_enrollment_bearer(&self) -> Result<Option<String>, RelayError> {
            Ok(None)
        }
        fn save_enrollment_bearer(&self, _bearer: &str) -> Result<(), RelayError> {
            Err(RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "secure storage failed",
            ))
        }
        fn clear_enrollment_bearer(&self) -> Result<(), RelayError> {
            Ok(())
        }
    }
    struct Validator;
    impl RelayTokenValidator for Validator {
        fn validate(&self, token: &str, _method: &str, _target: &str) -> Result<(), RelayError> {
            if token == "valid" {
                Ok(())
            } else {
                Err(RelayError::new(RelayErrorCode::InvalidToken, "bad token"))
            }
        }
    }
    struct RejectingValidator;
    impl RelayTokenValidator for RejectingValidator {
        fn validate(&self, _token: &str, _method: &str, _target: &str) -> Result<(), RelayError> {
            Err(RelayError::new(RelayErrorCode::InvalidToken, "bad token"))
        }
    }
    struct FixedClock(u64);
    impl Clock for FixedClock {
        fn now_ms(&self) -> u64 {
            self.0
        }
    }
    struct ClaimsVerifier(RelayTokenClaims);
    impl RelayTokenVerifier for ClaimsVerifier {
        fn verify(&self, _token: &str) -> Result<RelayTokenClaims, RelayError> {
            Ok(self.0.clone())
        }
    }
    struct Executor;
    impl NativeRequestExecutor for Executor {
        fn execute(
            &self,
            _method: &str,
            _target: &str,
            _headers: &[(String, String)],
            body: &[u8],
            _websocket: bool,
        ) -> Result<NativeResponse, RelayError> {
            Ok(NativeResponse {
                status: 201,
                headers: Vec::new(),
                body: body.to_vec(),
            })
        }
    }
    struct WorkerWebSocket {
        pending: Option<WebSocketFrame>,
    }
    impl NativeWebSocketSession for WorkerWebSocket {
        fn send(&mut self, frame: WebSocketFrame) -> Result<Vec<WebSocketFrame>, RelayError> {
            Ok(vec![frame])
        }
        fn poll(&mut self) -> Result<Option<WebSocketFrame>, RelayError> {
            Ok(self.pending.take())
        }
        fn close(&mut self) -> Result<(), RelayError> {
            Ok(())
        }
    }
    #[test]
    fn enrollment_lifecycle_never_exposes_bearer_in_protocol_payloads() {
        let mut client = NativeRelayClient::restore(Store(Mutex::new(None))).unwrap();
        client.enroll("secret").unwrap();
        assert!(matches!(
            client.hello().unwrap(),
            RelayMessage::Hello { .. }
        ));
        assert!(matches!(
            client.enrollment_frame().unwrap(),
            RelayMessage::Enroll { .. }
        ));
        client.stop_and_revoke().unwrap();
        assert_eq!(client.state(), ClientState::Stopped);
    }

    #[tokio::test]
    async fn live_wss_session_applies_stop_without_waiting_for_the_gateway() {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (gateway, ca, acceptor) = test_gateway(&listener);
        let (accepted_sender, accepted) = tokio::sync::oneshot::channel();
        let (finish_sender, finish) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(acceptor.accept(stream).await.unwrap()).await.unwrap();
            for _ in 0..2 {
                let Some(Ok(Message::Binary(bytes))) = socket.next().await else {
                    panic!("native client did not complete the WSS enrollment handshake");
                };
                RelayMessage::decode(&bytes, product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES)
                    .unwrap();
            }
            socket
                .send(Message::Binary(
                    RelayMessage::EnrollmentAccepted {
                        gateway_session: "short-lived".into(),
                        expires_at_ms: now_ms().saturating_add(60_000),
                    }
                    .encode()
                    .unwrap()
                    .into(),
                ))
                .await
                .unwrap();
            accepted_sender.send(()).unwrap();
            let _ = finish.await;
        });

        let (lifecycle_sender, mut lifecycle) =
            tokio::sync::watch::channel(LifecycleEvent::Foreground);
        let task = tokio::spawn(async move {
            let mut client =
                NativeRelayClient::restore(Store(Mutex::new(Some("enrollment".into())))).unwrap();
            let result = serve_wss_session_with_lifecycle_with_ca(
                &mut client,
                &gateway,
                &Validator,
                &Executor,
                &mut lifecycle,
                Some(&ca),
            )
            .await;
            (client, result)
        });
        accepted.await.unwrap();
        lifecycle_sender.send(LifecycleEvent::Stop).unwrap();
        let (client, result) = task.await.unwrap();
        finish_sender.send(()).unwrap();
        result.unwrap();
        assert_eq!(client.state(), ClientState::Stopped);
        assert!(client.enrollment_frame().is_err());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn reconnect_observer_receives_safe_wss_failure_and_stop_still_completes() {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (gateway, ca, acceptor) = test_gateway(&listener);
        let server = tokio::spawn(async move {
            // The first connection deliberately fails its WebSocket handshake.
            let (first, _) = listener.accept().await.unwrap();
            drop(first);

            // The retry succeeds so the queued Stop lifecycle event can be
            // observed by the live session loop.
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(acceptor.accept(stream).await.unwrap()).await.unwrap();
            for _ in 0..2 {
                let Some(Ok(Message::Binary(bytes))) = socket.next().await else {
                    panic!("native client did not send its retry enrollment frames");
                };
                RelayMessage::decode(&bytes, product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES)
                    .unwrap();
            }
            socket
                .send(Message::Binary(
                    RelayMessage::EnrollmentAccepted {
                        gateway_session: "retry-observer-test".into(),
                        expires_at_ms: now_ms().saturating_add(60_000),
                    }
                    .encode()
                    .unwrap()
                    .into(),
                ))
                .await
                .unwrap();
            let _ = socket.next().await;
        });

        let (lifecycle_sender, mut lifecycle) =
            tokio::sync::watch::channel(LifecycleEvent::Foreground);
        let observed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let observed_from_callback = Arc::clone(&observed);
        let mut client =
            NativeRelayClient::restore(Store(Mutex::new(Some("opaque-enrollment".into()))))
                .unwrap();
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            maintain_wss_session_with_lifecycle_with_ca_and_direct_offer_observed(
                &mut client,
                &gateway,
                &Validator,
                &Executor,
                ReconnectPolicy {
                    initial_delay: Duration::from_millis(1),
                    maximum_delay: Duration::from_millis(1),
                    reset_after: Duration::from_secs(10),
                },
                &mut lifecycle,
                Some(&ca),
                None,
                move |error| {
                    observed_from_callback
                        .lock()
                        .unwrap()
                        .push(error.to_string());
                    let _ = lifecycle_sender.send(LifecycleEvent::Stop);
                },
            ),
        )
        .await
        .expect("retry loop should observe Stop promptly");

        assert!(result.is_ok());
        assert_eq!(client.state(), ClientState::Stopped);
        let errors = observed.lock().unwrap();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].starts_with("ClientUnavailable: gateway "));
        assert!(!errors[0].contains("opaque-enrollment"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn slow_http_target_does_not_block_gateway_heartbeats() {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;

        #[derive(Clone)]
        struct SlowExecutor {
            started: Arc<Mutex<Option<tokio::sync::oneshot::Sender<()>>>>,
        }
        impl NativeRequestExecutor for SlowExecutor {
            fn clone_for_background_work(&self) -> Option<Box<dyn NativeRequestExecutor>> {
                Some(Box::new(self.clone()))
            }

            fn execute(
                &self,
                _method: &str,
                _target: &str,
                _headers: &[(String, String)],
                _body: &[u8],
                _websocket: bool,
            ) -> Result<NativeResponse, RelayError> {
                if let Some(started) = self.started.lock().unwrap().take() {
                    let _ = started.send(());
                }
                std::thread::sleep(Duration::from_millis(300));
                Ok(NativeResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: b"ok".to_vec(),
                })
            }
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (gateway, ca, acceptor) = test_gateway(&listener);
        let (accepted_sender, accepted) = tokio::sync::oneshot::channel();
        let (responses_done_sender, responses_done) = tokio::sync::oneshot::channel();
        let (finish_sender, finish) = tokio::sync::oneshot::channel();
        let (request_started_sender, request_started) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(acceptor.accept(stream).await.unwrap()).await.unwrap();
            for _ in 0..2 {
                let Some(Ok(Message::Binary(bytes))) = socket.next().await else {
                    panic!("native client did not complete the WSS enrollment handshake");
                };
                RelayMessage::decode(&bytes, product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES)
                    .unwrap();
            }
            socket
                .send(Message::Binary(
                    RelayMessage::EnrollmentAccepted {
                        gateway_session: "short-lived".into(),
                        expires_at_ms: now_ms().saturating_add(60_000),
                    }
                    .encode()
                    .unwrap()
                    .into(),
                ))
                .await
                .unwrap();
            accepted_sender.send(()).unwrap();

            let request = RelayMessage::ExecuteRequest {
                dispatch_id: "slow-http".into(),
                relay_token: "valid".into(),
                method: "GET".into(),
                target: "http://fixture.invalid/".into(),
                headers: Vec::new(),
                body_base64: String::new(),
                body_length: None,
                websocket: false,
                deadline_ms: now_ms().saturating_add(10_000),
            };
            socket
                .send(Message::Binary(request.encode().unwrap().into()))
                .await
                .unwrap();
            request_started.await.unwrap();

            socket
                .send(Message::Binary(
                    RelayMessage::GatewayHeartbeat {
                        nonce: 42,
                        sent_at_ms: now_ms(),
                    }
                    .encode()
                    .unwrap()
                    .into(),
                ))
                .await
                .unwrap();
            let heartbeat = tokio::time::timeout(Duration::from_millis(150), async {
                loop {
                    let Some(Ok(Message::Binary(bytes))) = socket.next().await else {
                        panic!("native client disconnected before heartbeat response");
                    };
                    let message = RelayMessage::decode(
                        &bytes,
                        product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES,
                    )
                    .unwrap();
                    let RelayMessage::Session { message, .. } = message else {
                        continue;
                    };
                    if matches!(*message, RelayMessage::GatewayHeartbeatAck { .. }) {
                        break *message;
                    }
                }
            })
            .await
            .expect("heartbeat must not wait for the blocking HTTP target");
            assert!(matches!(
                heartbeat,
                RelayMessage::GatewayHeartbeatAck { .. }
            ));

            let mut response_frames = Vec::new();
            while response_frames.len() < 3 {
                let Some(Ok(Message::Binary(bytes))) = socket.next().await else {
                    panic!("native client disconnected before HTTP response");
                };
                let message = RelayMessage::decode(
                    &bytes,
                    product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES,
                )
                .unwrap();
                let RelayMessage::Session { message, .. } = message else {
                    continue;
                };
                response_frames.push(*message);
            }
            assert!(matches!(
                response_frames.as_slice(),
                [
                    RelayMessage::ResponseMetadata { dispatch_id, status: 200, .. },
                    RelayMessage::StreamChunk { dispatch_id: chunk_id, .. },
                    RelayMessage::Complete { dispatch_id: complete_id, status: Some(200) }
                ] if dispatch_id == "slow-http" && chunk_id == dispatch_id && complete_id == dispatch_id
            ));
            responses_done_sender.send(()).unwrap();
            let _ = finish.await;
        });

        let (lifecycle_sender, mut lifecycle) =
            tokio::sync::watch::channel(LifecycleEvent::Foreground);
        let executor = SlowExecutor {
            started: Arc::new(Mutex::new(Some(request_started_sender))),
        };
        let task = tokio::spawn(async move {
            let mut client =
                NativeRelayClient::restore(Store(Mutex::new(Some("enrollment".into())))).unwrap();
            let result = serve_wss_session_with_lifecycle_with_ca(
                &mut client,
                &gateway,
                &Validator,
                &executor,
                &mut lifecycle,
                Some(&ca),
            )
            .await;
            result
        });
        accepted.await.unwrap();
        responses_done.await.unwrap();
        lifecycle_sender.send(LifecycleEvent::Stop).unwrap();
        task.await.unwrap().unwrap();
        finish_sender.send(()).unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn embedded_ingress_agent_requests_and_accepts_a_direct_assignment() {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;

        struct AssignmentCollector(Mutex<Vec<NativeAgentDirectAssignment>>);
        impl NativeAgentDirectAssignmentExecutor for AssignmentCollector {
            fn accept_assignment(
                &self,
                assignment: NativeAgentDirectAssignment,
            ) -> Result<(), RelayError> {
                self.0.lock().unwrap().push(assignment);
                Ok(())
            }
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (gateway, ca, acceptor) = test_gateway(&listener);
        let (opened_sender, opened) = tokio::sync::oneshot::channel();
        let (finish_sender, finish) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(acceptor.accept(stream).await.unwrap()).await.unwrap();
            let Some(Ok(Message::Binary(hello))) = socket.next().await else {
                panic!("missing hello")
            };
            let RelayMessage::Hello { capabilities, .. } =
                RelayMessage::decode(&hello, product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES)
                    .unwrap()
            else {
                panic!("expected hello")
            };
            assert!(capabilities.agent_ingress);
            assert!(!capabilities.native_tcp);
            let Some(Ok(Message::Binary(enroll))) = socket.next().await else {
                panic!("missing enrollment")
            };
            assert!(matches!(
                RelayMessage::decode(&enroll, product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES)
                    .unwrap(),
                RelayMessage::Enroll { .. }
            ));
            socket
                .send(Message::Binary(
                    RelayMessage::EnrollmentAccepted {
                        gateway_session: "short-lived".into(),
                        expires_at_ms: now_ms().saturating_add(60_000),
                    }
                    .encode()
                    .unwrap()
                    .into(),
                ))
                .await
                .unwrap();
            let Some(Ok(Message::Binary(request))) = socket.next().await else {
                panic!("missing assignment request")
            };
            let RelayMessage::Session { message, .. } = RelayMessage::decode(
                &request,
                product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES,
            )
            .unwrap() else {
                panic!("expected authenticated request")
            };
            assert!(
                matches!(*message, RelayMessage::RequestDirectAssignment { ref dispatch_id, .. } if dispatch_id == "mobile-flow")
            );
            socket
                .send(Message::Binary(
                    RelayMessage::DirectAssignment {
                        dispatch_id: "mobile-flow".into(),
                        client_id: "relay-a".into(),
                        encoded_grant: "grant".into(),
                        dial_role: DirectDialRole::AgentDialsRelay,
                        relay_endpoint_host: "relay.example".into(),
                        relay_endpoint_port: 4433,
                        candidates: Vec::new(),
                        turn_credentials: None,
                    }
                    .encode()
                    .unwrap()
                    .into(),
                ))
                .await
                .unwrap();
            let Some(Ok(Message::Binary(opened_message))) = socket.next().await else {
                panic!("missing opened report")
            };
            let RelayMessage::Session { message, .. } = RelayMessage::decode(
                &opened_message,
                product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES,
            )
            .unwrap() else {
                panic!("expected authenticated opened report")
            };
            assert!(
                matches!(*message, RelayMessage::DirectTunnelOpened { ref dispatch_id, .. } if dispatch_id == "mobile-flow")
            );
            opened_sender.send(()).unwrap();
            let _ = finish.await;
        });

        let (lifecycle_sender, mut lifecycle) =
            tokio::sync::watch::channel(LifecycleEvent::Foreground);
        let (request_sender, mut requests) = tokio::sync::mpsc::unbounded_channel();
        request_sender
            .send(NativeAgentDirectRequest {
                dispatch_id: "mobile-flow".into(),
                method: "CONNECT".into(),
                authority: "example.test:443".into(),
                egress_label: "approved".into(),
                source_application_id: Some("com.example.app".into()),
                affinity_client_id: None,
            })
            .unwrap();
        let collector = Arc::new(AssignmentCollector(Mutex::new(Vec::new())));
        let task_collector = collector.clone();
        let task = tokio::spawn(async move {
            let mut client =
                NativeRelayClient::restore(Store(Mutex::new(Some("enrollment".into())))).unwrap();
            let result = serve_agent_wss_session_with_lifecycle_with_ca(
                &mut client,
                &gateway,
                &mut lifecycle,
                Some(&ca),
                &mut requests,
                task_collector.as_ref(),
            )
            .await;
            (client, result)
        });
        opened.await.unwrap();
        lifecycle_sender.send(LifecycleEvent::Stop).unwrap();
        let (client, result) = task.await.unwrap();
        finish_sender.send(()).unwrap();
        result.unwrap();
        assert_eq!(client.state(), ClientState::Stopped);
        assert_eq!(collector.0.lock().unwrap().len(), 1);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn live_wss_session_relays_bidirectional_udp_datagrams() {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;

        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let authority = udp.local_addr().unwrap().to_string();
        let udp_target = std::thread::spawn(move || {
            let mut bytes = [0_u8; 512];
            let (length, peer) = udp.recv_from(&mut bytes).unwrap();
            assert_eq!(&bytes[..length], b"initial-quic-packet");
            udp.send_to(b"target-flight-one", peer).unwrap();
            udp.send_to(b"target-flight-two", peer).unwrap();
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (gateway, ca, acceptor) = test_gateway(&listener);
        let (ready_sender, ready) = tokio::sync::oneshot::channel();
        let (finish_sender, finish) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(acceptor.accept(stream).await.unwrap()).await.unwrap();
            for _ in 0..2 {
                let Some(Ok(Message::Binary(bytes))) = socket.next().await else {
                    panic!("native client did not enroll");
                };
                RelayMessage::decode(&bytes, product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES)
                    .unwrap();
            }
            socket
                .send(Message::Binary(
                    RelayMessage::EnrollmentAccepted {
                        gateway_session: "short-lived".into(),
                        expires_at_ms: now_ms().saturating_add(60_000),
                    }
                    .encode()
                    .unwrap()
                    .into(),
                ))
                .await
                .unwrap();
            socket
                .send(Message::Binary(
                    RelayMessage::OpenUdp {
                        dispatch_id: "udp-live".into(),
                        relay_token: "valid".into(),
                        authority,
                        deadline_ms: now_ms().saturating_add(30_000),
                    }
                    .encode()
                    .unwrap()
                    .into(),
                ))
                .await
                .unwrap();
            let mut opened = false;
            let mut responses = Vec::new();
            while responses.len() < 2 {
                let Some(Ok(Message::Binary(bytes))) = socket.next().await else {
                    panic!("native client disconnected before UDP response");
                };
                let message = RelayMessage::decode(
                    &bytes,
                    product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES,
                )
                .unwrap();
                let RelayMessage::Session { message, .. } = message else {
                    continue;
                };
                match *message {
                    RelayMessage::UdpOpened { dispatch_id } => {
                        assert_eq!(dispatch_id, "udp-live");
                        opened = true;
                        socket
                            .send(Message::Binary(
                                RelayMessage::UdpDatagram {
                                    dispatch_id: "udp-live".into(),
                                    direction: product_os_relay::protocol::StreamDirection::Request,
                                    sequence: 0,
                                    data_base64: base64_encode(b"initial-quic-packet"),
                                }
                                .encode()
                                .unwrap()
                                .into(),
                            ))
                            .await
                            .unwrap();
                    }
                    RelayMessage::UdpDatagram {
                        dispatch_id,
                        direction: product_os_relay::protocol::StreamDirection::Response,
                        data_base64,
                        ..
                    } => {
                        assert!(opened);
                        assert_eq!(dispatch_id, "udp-live");
                        responses.push(base64_decode(&data_base64).unwrap());
                    }
                    _ => {}
                }
            }
            assert_eq!(
                responses,
                vec![b"target-flight-one".to_vec(), b"target-flight-two".to_vec()]
            );
            ready_sender.send(()).unwrap();
            let _ = finish.await;
        });
        let (lifecycle_sender, mut lifecycle) =
            tokio::sync::watch::channel(LifecycleEvent::Foreground);
        let task = tokio::spawn(async move {
            let mut client =
                NativeRelayClient::restore(Store(Mutex::new(Some("enrollment".into())))).unwrap();
            let result = serve_wss_session_with_lifecycle_with_ca(
                &mut client,
                &gateway,
                &Validator,
                &Executor,
                &mut lifecycle,
                Some(&ca),
            )
            .await;
            (client, result)
        });
        tokio::time::timeout(Duration::from_secs(10), ready)
            .await
            .unwrap()
            .unwrap();
        lifecycle_sender.send(LifecycleEvent::Stop).unwrap();
        let (client, result) = task.await.unwrap();
        finish_sender.send(()).unwrap();
        result.unwrap();
        assert_eq!(client.state(), ClientState::Stopped);
        server.await.unwrap();
        udp_target.join().unwrap();
    }

    #[test]
    fn consent_lifecycle_status_and_storage_failure_are_safe_for_hosts() {
        let mut client = NativeRelayClient::restore(Store(Mutex::new(None))).unwrap();
        assert_eq!(client.consent_state(), ConsentState::Required);
        assert_eq!(client.status().state, ClientState::Stopped);
        assert!(!client.status().consent_granted);
        client.enroll("secret").unwrap();
        assert_eq!(client.consent_state(), ConsentState::Granted);
        assert_eq!(client.status().state, ClientState::Offline);
        client
            .handle_lifecycle_event(LifecycleEvent::Background)
            .unwrap();
        assert_eq!(client.state(), ClientState::Offline);
        client.handle_lifecycle_event(LifecycleEvent::Stop).unwrap();
        assert_eq!(client.consent_state(), ConsentState::Withdrawn);
        assert!(!client.status().session_active);
        let mut failing = NativeRelayClient::restore(FailingStore).unwrap();
        assert_eq!(
            failing.enroll("secret").unwrap_err().code,
            RelayErrorCode::ClientUnavailable
        );
        assert_eq!(failing.state(), ClientState::Stopped);
    }

    #[test]
    fn ui_event_adapter_receives_only_sanitized_lifecycle_status() {
        let events = Arc::new(StatusCollector(Mutex::new(Vec::new())));
        let mut client = NativeRelayClient::restore(Store(Mutex::new(None)))
            .unwrap()
            .with_ui_event_sink(events.clone());
        client.enroll("enrollment-secret").unwrap();
        client.hello().unwrap();
        client.stop_and_revoke().unwrap();
        let events = events.0.lock().unwrap();
        assert_eq!(events.first().unwrap().state, ClientState::Stopped);
        assert!(events
            .iter()
            .any(|event| event.state == ClientState::Offline));
        assert!(events
            .iter()
            .any(|event| event.state == ClientState::Enrolling));
        assert_eq!(events.last().unwrap().state, ClientState::Stopped);
        assert!(events
            .iter()
            .all(|event| !event.consent_granted || !event.session_active));
    }

    #[test]
    fn remote_revocation_clears_the_bearer_and_traffic_classification_is_explicit() {
        let storage = Store(Mutex::new(Some("bearer".into())));
        let mut client = NativeRelayClient::restore(storage).unwrap();
        client.hello().unwrap();
        let error = client
            .accept_enrollment(RelayMessage::Error {
                dispatch_id: None,
                code: RelayErrorCode::InvalidToken,
                message: "revoked".into(),
            })
            .unwrap_err();
        assert_eq!(error.code, RelayErrorCode::InvalidToken);
        assert_eq!(client.state(), ClientState::Revoked);
        assert_eq!(client.consent_state(), ConsentState::Withdrawn);
        assert!(client.enrollment_frame().is_err());
        assert_eq!(
            NativeRelayClient::<Store>::classify_traffic(false),
            NativeTrafficClassification::InspectableHttp
        );
        assert_eq!(
            NativeRelayClient::<Store>::classify_traffic(true),
            NativeTrafficClassification::WebSocket
        );
        assert_eq!(
            NativeRelayClient::<Store>::classify_raw_tcp(),
            NativeTrafficClassification::OpaqueTcp
        );
    }

    #[test]
    fn claim_bound_validator_rejects_a_token_for_another_target_before_access() {
        let claims = RelayTokenClaims {
            iss: "gateway".into(),
            aud: product_os_relay::token::Audience::One("relay".into()),
            exp: 11,
            tenant_id: "tenant".into(),
            test_run_id: Some("run".into()),
            client_id: "native".into(),
            dispatch_id: "dispatch".into(),
            attempt: 0,
            method: "GET".into(),
            path: "https://target.example/allowed".into(),
        };
        let validator = ClaimBoundRelayTokenValidator::with_clock(
            ClaimsVerifier(claims),
            RelayTokenValidation {
                issuer: "gateway".into(),
                audience: "relay".into(),
                tenant_id: "tenant".into(),
                test_run_id: Some("run".into()),
                client_id: "native".into(),
            },
            Arc::new(FixedClock(10_000)),
        );
        validator
            .validate("signed", "GET", "https://target.example/allowed")
            .unwrap();
        assert_eq!(
            validator
                .validate("signed", "GET", "https://target.example/other")
                .unwrap_err()
                .code,
            RelayErrorCode::InvalidToken
        );
    }
    #[test]
    fn validates_target_token_before_native_request_execution() {
        let mut client =
            NativeRelayClient::restore(Store(Mutex::new(Some("bearer".into())))).unwrap();
        client.hello().unwrap();
        client
            .accept_enrollment(RelayMessage::EnrollmentAccepted {
                gateway_session: "session".into(),
                expires_at_ms: 1,
            })
            .unwrap();
        let command = RelayMessage::ExecuteRequest {
            dispatch_id: "d".into(),
            relay_token: "valid".into(),
            method: "POST".into(),
            target: "https://target.example".into(),
            headers: Vec::new(),
            body_base64: "aGVsbG8=".into(),
            body_length: None,
            websocket: false,
            deadline_ms: 10,
        };
        let frames = client
            .execute_request(command, &Validator, &Executor)
            .unwrap();
        assert!(matches!(
            frames[0],
            RelayMessage::ResponseMetadata { status: 201, .. }
        ));
        assert!(matches!(
            frames[2],
            RelayMessage::Complete {
                status: Some(201),
                ..
            }
        ));
        assert_eq!(client.status().bytes_sent, 5);
        assert_eq!(client.status().bytes_received, 5);
    }

    #[test]
    fn response_bodies_are_emitted_as_bounded_ordered_relay_chunks() {
        // Exercise response bodies larger than the former 1 MiB browser-relay ceiling while
        // preserving per-frame chunk bounds and exact byte reconstruction.
        let body = vec![b'x'; 2 * 1024 * 1024 + 7];
        let chunks = response_stream_chunks("dispatch", &body);
        assert_eq!(chunks.len(), 33);
        let mut reconstructed = Vec::new();
        for (sequence, chunk) in chunks.iter().enumerate() {
            assert!(
                chunk.encode().unwrap().len() < product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES
            );
            let RelayMessage::StreamChunk {
                dispatch_id,
                direction,
                sequence: actual_sequence,
                data_base64,
            } = chunk
            else {
                panic!("expected a response stream chunk");
            };
            assert_eq!(dispatch_id, "dispatch");
            assert_eq!(
                *direction,
                product_os_relay::protocol::StreamDirection::Response
            );
            assert_eq!(*actual_sequence, u64::try_from(sequence).unwrap());
            reconstructed.extend(base64_decode(data_base64).unwrap());
        }
        assert_eq!(reconstructed, body);
    }

    #[test]
    fn tcp_token_rejection_happens_before_dns_or_a_socket_open() {
        let error = NativeTcpBridge::connect(
            "does-not-resolve.invalid:443",
            "bad",
            &RejectingValidator,
            Duration::from_millis(1),
        )
        .err()
        .expect("invalid token must reject before a TCP connection is attempted");
        assert_eq!(error.code, RelayErrorCode::InvalidToken);
    }
    #[test]
    fn tcp_loopback_echo_survives_a_write_half_close() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let authority = listener.local_addr().unwrap().to_string();
        let server = std::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            peer.read_to_end(&mut request).unwrap();
            assert_eq!(request, b"request");
            peer.write_all(b"response").unwrap();
        });
        let mut bridge =
            NativeTcpBridge::connect(&authority, "valid", &Validator, Duration::from_secs(1))
                .unwrap();
        bridge.write(b"request").unwrap();
        bridge.close_write().unwrap();
        assert_eq!(bridge.read(64).unwrap(), b"response");
        assert_eq!(bridge.read(64).unwrap(), b"");
        server.join().unwrap();
    }
    #[tokio::test]
    async fn tcp_worker_keeps_loopback_stream_owned_across_half_close() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let authority = listener.local_addr().unwrap().to_string();
        let server = std::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            peer.read_to_end(&mut request).unwrap();
            assert_eq!(request, b"worker request");
            peer.write_all(b"worker response").unwrap();
        });
        let bridge =
            NativeTcpBridge::connect(&authority, "valid", &Validator, Duration::from_secs(1))
                .unwrap();
        let (bridge, write) =
            run_native_tcp_worker(bridge, |stream| stream.write(b"worker request"))
                .await
                .unwrap();
        write.unwrap();
        let (bridge, close) = run_native_tcp_worker(bridge, |stream| stream.close_write())
            .await
            .unwrap();
        close.unwrap();
        let (_bridge, response) = run_native_tcp_worker(bridge, |stream| stream.read(64))
            .await
            .unwrap();
        assert_eq!(response.unwrap(), b"worker response");
        server.join().unwrap();
    }

    #[tokio::test]
    async fn concrete_websocket_executor_bridges_a_loopback_target() {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = format!("ws://{}/socket", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            let Some(Ok(Message::Text(message))) = socket.next().await else {
                panic!("loopback target did not receive a text frame");
            };
            socket.send(Message::Text(message)).await.unwrap();
            socket.close(None).await.unwrap();
        });
        let mut socket = tokio::task::spawn_blocking(move || {
            NativeTransportExecutor::new(Duration::from_secs(1), 1024).open_websocket(
                "GET",
                &target,
                &[],
                &[],
            )
        })
        .await
        .unwrap()
        .unwrap();
        let request = WebSocketFrame {
            dispatch_id: "dispatch".into(),
            direction: WebSocketDirection::Request,
            sequence: 0,
            opcode: product_os_relay::protocol::WebSocketOpcode::Text,
            payload_base64: base64_encode(b"loopback"),
            close_code: None,
            close_reason: None,
            terminal: false,
        };
        let (returned_socket, send_result) = tokio::task::spawn_blocking(move || {
            let result = socket.send(request);
            (socket, result)
        })
        .await
        .unwrap();
        send_result.unwrap();
        socket = returned_socket;
        let response = tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                if let Some(frame) = socket.poll().unwrap() {
                    break frame;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("loopback WebSocket response timed out");
        assert_eq!(
            response.opcode,
            product_os_relay::protocol::WebSocketOpcode::Text
        );
        assert_eq!(
            base64_decode(&response.payload_base64).unwrap(),
            b"loopback"
        );
        tokio::task::spawn_blocking(move || socket.close())
            .await
            .unwrap()
            .unwrap();
        server.await.unwrap();
    }
    #[tokio::test]
    async fn websocket_worker_preserves_send_poll_and_close_operations() {
        let frame = WebSocketFrame {
            dispatch_id: "dispatch".into(),
            direction: WebSocketDirection::Request,
            sequence: 0,
            opcode: product_os_relay::protocol::WebSocketOpcode::Text,
            payload_base64: "aGVsbG8=".into(),
            close_code: None,
            close_reason: None,
            terminal: false,
        };
        let stream: Box<dyn NativeWebSocketSession> = Box::new(WorkerWebSocket {
            pending: Some(frame.clone()),
        });
        let (stream, sent) = run_native_websocket_worker(stream, move |stream| stream.send(frame))
            .await
            .unwrap();
        assert_eq!(sent.unwrap().len(), 1);
        let (stream, polled) = run_native_websocket_worker(stream, |stream| stream.poll())
            .await
            .unwrap();
        assert_eq!(polled.unwrap().unwrap().dispatch_id, "dispatch");
        let (_stream, closed) = run_native_websocket_worker(stream, |stream| stream.close())
            .await
            .unwrap();
        closed.unwrap();
    }
    #[test]
    fn reconnect_discards_only_short_lived_session_state() {
        let mut client =
            NativeRelayClient::restore(Store(Mutex::new(Some("bearer".into())))).unwrap();
        client.hello().unwrap();
        client
            .accept_enrollment(RelayMessage::EnrollmentAccepted {
                gateway_session: "session".into(),
                expires_at_ms: 1,
            })
            .unwrap();
        assert!(!client.gateway_session_expired(0));
        assert!(client.gateway_session_expired(1));
        client.prepare_reconnect();
        assert_eq!(client.state(), ClientState::Offline);
        assert!(matches!(
            client.enrollment_frame().unwrap(),
            RelayMessage::Enroll { .. }
        ));
    }

    #[test]
    fn relay_endpoint_advertisement_requires_an_active_session() {
        let client = NativeRelayClient::restore(Store(Mutex::new(Some("bearer".into())))).unwrap();
        let error = client
            .direct_endpoint_advertisement(product_os_relay::direct::DirectPeerEndpoint {
                host: "198.51.100.42".into(),
                port: 40100,
            })
            .unwrap_err();
        assert_eq!(error.code, RelayErrorCode::CapabilityDenied);
    }

    #[test]
    fn websocket_responses_are_bound_to_the_original_dispatch_and_sequence() {
        let frame = WebSocketFrame {
            dispatch_id: "target-side-id".into(),
            direction: WebSocketDirection::Request,
            sequence: 99,
            opcode: product_os_relay::protocol::WebSocketOpcode::Text,
            payload_base64: "aGVsbG8=".into(),
            close_code: None,
            close_reason: None,
            terminal: false,
        };
        let mut sequences = HashMap::new();
        let RelayMessage::WebSocketFrame { frame } =
            native_websocket_response("relay-dispatch", &mut sequences, frame).unwrap()
        else {
            panic!("expected WebSocket frame");
        };
        assert_eq!(frame.dispatch_id, "relay-dispatch");
        assert_eq!(frame.direction, WebSocketDirection::Response);
        assert_eq!(frame.sequence, 0);
        assert_eq!(sequences.get("relay-dispatch"), Some(&1));
    }

    #[test]
    fn native_http_response_decodes_chunked_body_and_trailers() {
        let response = parse_http_response(
            &mut std::io::Cursor::new(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nX-Test: kept\r\n\r\n4;ext=yes\r\nWiki\r\n5\r\npedia\r\n0\r\nX-Trailer: ignored\r\n\r\n"
                    .to_vec(),
            ),
            64,
        )
        .unwrap();

        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"Wikipedia");
        assert!(response
            .headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("content-length") && value == "9"));
        assert!(!response
            .headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("transfer-encoding")));
        assert!(!response
            .headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("x-trailer")));
    }

    #[test]
    fn native_http_response_accepts_tls_unexpected_eof_for_close_delimited_body() {
        struct UnexpectedEofReader(std::io::Cursor<Vec<u8>>);
        impl Read for UnexpectedEofReader {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                let read = self.0.read(buffer)?;
                if read == 0 {
                    Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof))
                } else {
                    Ok(read)
                }
            }
        }

        let mut response = UnexpectedEofReader(std::io::Cursor::new(
            b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nclose-delimited body".to_vec(),
        ));
        let parsed = parse_http_response(&mut response, 64).unwrap();

        assert_eq!(parsed.status, 200);
        assert_eq!(parsed.body, b"close-delimited body");
    }

    #[test]
    fn native_http_response_rejects_truncated_content_length_body() {
        let error = parse_http_response(
            &mut std::io::Cursor::new(
                b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nshort".to_vec(),
            ),
            64,
        )
        .unwrap_err();
        assert_eq!(error.code, RelayErrorCode::StreamError);
    }

    #[test]
    fn concrete_http_executor_uses_loopback_target_and_preserves_request_data() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let target = format!("http://{address}/relay?fixture=1");
        let server = std::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut bytes = [0_u8; 2048];
            while !request.ends_with(b"payload") {
                let read = peer.read(&mut bytes).unwrap();
                assert_ne!(read, 0, "client closed before sending request body");
                request.extend_from_slice(&bytes[..read]);
            }
            let request = std::str::from_utf8(&request).unwrap();
            assert!(request.starts_with("POST /relay?fixture=1 HTTP/1.1\r\n"));
            assert!(request.contains("X-Relay-Test: kept\r\n"));
            assert!(request.ends_with("payload"));
            peer.write_all(
                b"HTTP/1.1 201 Created\r\nContent-Length: 5\r\nX-Target: loopback\r\n\r\nreply",
            )
            .unwrap();
        });
        let response = NativeTransportExecutor::new(Duration::from_secs(1), 1024)
            .execute(
                "POST",
                &target,
                &[("X-Relay-Test".into(), "kept".into())],
                b"payload",
                false,
            )
            .unwrap();
        assert_eq!(response.status, 201);
        assert_eq!(response.body, b"reply");
        assert!(response
            .headers
            .contains(&("X-Target".into(), "loopback".into())));
        server.join().unwrap();
    }

    #[test]
    fn concrete_http_executor_resolves_localhost_targets() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let port = address.port();
        let server = std::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            let _ = peer.read(&mut request).unwrap();
            peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .unwrap();
        });
        let response = NativeTransportExecutor::new(Duration::from_secs(1), 1024)
            .execute("GET", &format!("http://localhost:{port}/"), &[], &[], false)
            .unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"ok");
        server.join().unwrap();
    }

    #[test]
    fn concrete_http_executor_enforces_read_deadline_and_response_limit() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let slow = std::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            let _ = peer.read(&mut request);
            std::thread::sleep(Duration::from_millis(100));
        });
        let error = NativeHttpExecutor::new(Duration::from_millis(10), 3)
            .execute("GET", &format!("http://{address}/"), &[], &[], false)
            .unwrap_err();
        assert_eq!(error.code, RelayErrorCode::Timeout);
        slow.join().unwrap();

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let oversized = std::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            let _ = peer.read(&mut request);
            peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ntoo-big")
                .unwrap();
        });
        let error = NativeHttpExecutor::new(Duration::from_secs(1), 3)
            .execute("GET", &format!("http://{address}/"), &[], &[], false)
            .unwrap_err();
        assert_eq!(error.code, RelayErrorCode::SizeLimitExceeded);
        oversized.join().unwrap();
    }

    #[test]
    fn concrete_http_executor_uses_one_deadline_for_slow_chunked_responses() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let slow_chunks = std::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0_u8; 1024];
            while !request.ends_with(b"\r\n\r\n") {
                let count = peer.read(&mut buffer).unwrap();
                request.extend_from_slice(&buffer[..count]);
            }
            let _ = peer.write_all(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
            );
            for _ in 0..10 {
                if peer.write_all(b"1\r\na\r\n").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        });

        let started = std::time::Instant::now();
        let error = NativeHttpExecutor::new(Duration::from_millis(50), 1024)
            .execute("GET", &format!("http://{address}/"), &[], &[], false)
            .unwrap_err();
        let elapsed = started.elapsed();
        assert_eq!(error.code, RelayErrorCode::Timeout);
        assert!(
            elapsed < Duration::from_millis(250),
            "read took {elapsed:?}"
        );
        slow_chunks.join().unwrap();
    }

    #[test]
    fn udp_bridge_preserves_one_datagram_round_trip() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let authority = server.local_addr().unwrap().to_string();
        let echo = std::thread::spawn(move || {
            let mut buffer = [0_u8; 512];
            let (length, peer) = server.recv_from(&mut buffer).unwrap();
            server.send_to(&buffer[..length], peer).unwrap();
        });
        let bridge =
            NativeUdpBridge::connect_validated(&authority, Duration::from_secs(1)).unwrap();
        bridge.send(b"quic-datagram").unwrap();
        assert_eq!(bridge.receive(512).unwrap(), b"quic-datagram");
        echo.join().unwrap();
    }

    #[test]
    fn udp_bridge_receives_multiple_target_initiated_datagrams() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let authority = server.local_addr().unwrap().to_string();
        let sender = std::thread::spawn(move || {
            let mut buffer = [0_u8; 512];
            let (_, peer) = server.recv_from(&mut buffer).unwrap();
            server.send_to(b"first", peer).unwrap();
            server.send_to(b"second", peer).unwrap();
        });
        let bridge =
            NativeUdpBridge::connect_validated(&authority, Duration::from_secs(1)).unwrap();
        bridge.send(b"initial").unwrap();
        assert_eq!(bridge.receive(512).unwrap(), b"first");
        assert_eq!(bridge.receive(512).unwrap(), b"second");
        sender.join().unwrap();
    }

    #[test]
    fn heartbeat_watchdog_uses_current_probe_state_not_lifetime_totals() {
        let mut awaiting = false;
        let mut missed = 0;
        assert!(!advance_heartbeat_probe(&mut awaiting, &mut missed));
        assert!(awaiting);
        assert_eq!(missed, 0);
        acknowledge_heartbeat_probe(&mut awaiting, &mut missed);
        // A historical counter mismatch is irrelevant once the current probe was acknowledged.
        assert!(!advance_heartbeat_probe(&mut awaiting, &mut missed));
        assert_eq!(missed, 0);
    }

    #[test]
    fn heartbeat_watchdog_reconnects_after_three_unacknowledged_intervals() {
        let mut awaiting = true;
        let mut missed = 0;
        assert!(!advance_heartbeat_probe(&mut awaiting, &mut missed));
        assert!(!advance_heartbeat_probe(&mut awaiting, &mut missed));
        assert!(advance_heartbeat_probe(&mut awaiting, &mut missed));
    }

    #[test]
    fn ingress_agent_hello_and_assignment_metadata_are_bounded() {
        let mut client =
            NativeRelayClient::restore(Store(Mutex::new(Some("bearer".into())))).unwrap();
        let RelayMessage::Hello { capabilities, .. } = client.hello_as_ingress_agent().unwrap()
        else {
            panic!("expected hello");
        };
        assert!(capabilities.agent_ingress);
        assert!(!capabilities.native_tcp);
        client
            .accept_enrollment(RelayMessage::EnrollmentAccepted {
                gateway_session: "session".into(),
                expires_at_ms: u64::MAX,
            })
            .unwrap();
        let request = NativeAgentDirectRequest {
            dispatch_id: "local-flow-1".into(),
            method: "CONNECT".into(),
            authority: "example.test:443".into(),
            egress_label: "approved".into(),
            source_application_id: Some("com.example.app".into()),
            affinity_client_id: None,
        };
        assert!(matches!(
            client.direct_assignment_request(&request).unwrap(),
            RelayMessage::RequestDirectAssignment { .. }
        ));
        assert!(matches!(
            client
                .direct_endpoint_advertisement(product_os_relay::direct::DirectPeerEndpoint {
                    host: "198.51.100.42".into(),
                    port: 40100,
                })
                .unwrap(),
            RelayMessage::AdvertiseDirectEndpoint { .. }
        ));
        let assignment = native_agent_direct_assignment(RelayMessage::DirectAssignment {
            dispatch_id: "local-flow-1".into(),
            client_id: "relay-device-a".into(),
            encoded_grant: "signed-grant".into(),
            dial_role: DirectDialRole::AgentDialsRelay,
            relay_endpoint_host: "relay.example".into(),
            relay_endpoint_port: 4433,
            candidates: Vec::new(),
            turn_credentials: None,
        })
        .unwrap();
        assert_eq!(assignment.client_id, "relay-device-a");
        assert!(
            native_agent_direct_assignment(RelayMessage::Heartbeat { timestamp_ms: 1 }).is_err()
        );
    }
}
