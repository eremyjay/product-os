//! Proxy-facing outbound transport contracts and relay-required route selection.

use crate::error::{RelayError, RelayErrorCode};
use crate::protocol::{RelayMessage, WebSocketFrame};
use crate::registry::RelayScope;
use crate::routing::{DispatchRequest, RelayOperation, RelayRouter};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

/// Sendable future returned by the async relay transport contracts.
pub type RelayFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, RelayError>> + Send + 'a>>;

/// Outbound route mode. Existing direct, VPN, and Tor modes remain explicit defaults.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OutboundRoute {
    /// Use the proxy's normal direct egress.
    Direct,
    /// Use the proxy's configured VPN egress.
    Vpn,
    /// Use the proxy's configured Tor egress.
    Tor,
    /// Dispatch exclusively through the Product OS relay gateway.
    RelayRequired(RelayRouteConfig),
}

/// Tenant-scoped requirements for a relay-only route.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelayRouteConfig {
    /// Exact tenant/test-run scope.
    pub scope: RelayScope,
    /// Required client capabilities, e.g. `web_http` or `native_tcp`.
    pub required_capabilities: Vec<String>,
    /// Egress labels the target route may use; an empty list denies all relay dispatches.
    pub egress_labels: Vec<String>,
    /// Optional exact enrolled mobile participant that must carry this route.
    ///
    /// A browser relay agent uses this to make the user's chosen phone an explicit egress
    /// boundary rather than allowing the gateway to select any eligible participant.
    pub affinity_client_id: Option<String>,
}

/// A fully buffered inspectable HTTP(S) or WebSocket handshake request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutboundRequest {
    /// HTTP method.
    pub method: String,
    /// Absolute target URI or path as configured by the proxy.
    pub target: String,
    /// Headers preserved from middleware processing.
    pub headers: Vec<(String, String)>,
    /// Request bytes.
    pub body: Vec<u8>,
    /// The policy-selected egress label.
    pub egress_label: String,
    /// True for WebSocket handshakes.
    pub websocket: bool,
    /// Browser origin when applicable.
    pub origin: Option<String>,
}

/// A response returned by request-level outbound transport.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutboundResponse {
    /// HTTP status code.
    pub status: u16,
    /// Response headers.
    pub headers: Vec<(String, String)>,
    /// Response bytes.
    pub body: Vec<u8>,
}

/// Request-level transport for inspectable HTTP(S) and WebSocket handshakes.
pub trait RequestOutboundTransport: Send + Sync {
    /// Sends an inspectable request through the selected relay assignment.
    fn dispatch_request(
        &self,
        assignment: &crate::routing::DispatchAssignment,
        request: OutboundRequest,
    ) -> Result<OutboundResponse, RelayError>;
}

/// A bidirectional raw byte stream opened only through an assigned native relay client.
pub trait ByteStream: Send {
    /// Writes bytes to the remote side.
    fn write(&mut self, bytes: &[u8]) -> Result<(), RelayError>;
    /// Reads up to `maximum` bytes, returning empty bytes at EOF.
    fn read(&mut self, maximum: usize) -> Result<Vec<u8>, RelayError>;
    /// Returns an independent handle for the opposite half of a full-duplex stream.
    ///
    /// Legacy transports need not implement this and fail closed to a serialized adapter. WSS
    /// transports should implement it so a pending target read never prevents proxy writes or a
    /// TCP write half-close.
    fn try_clone(&self) -> Result<Box<dyn ByteStream>, RelayError> {
        Err(RelayError::new(
            RelayErrorCode::StreamError,
            "relay byte stream does not provide an independent duplex handle",
        ))
    }
    /// Half-closes the proxy-to-target direction while retaining target reads. Legacy streams
    /// fail closed rather than being treated as supporting a full duplex half-close.
    fn shutdown_write(&mut self) -> Result<(), RelayError> {
        Err(RelayError::new(
            RelayErrorCode::StreamError,
            "relay byte stream does not support write half-close",
        ))
    }
    /// Closes the stream.
    fn close(&mut self) -> Result<(), RelayError>;
}

/// Async duplex byte stream for proxy-facing relay bridges.
///
/// Unlike [`ByteStream`], implementations must permit the proxy to await I/O without blocking a
/// socket reactor. Implementations retain half-close and cancellation state until `close`.
pub trait AsyncByteStream: Send {
    /// Writes bytes respecting the stream's credit and write deadline.
    fn write<'a>(&'a mut self, bytes: &'a [u8]) -> RelayFuture<'a, ()>;
    /// Reads up to `maximum` bytes; an empty result is EOF after a peer half-close.
    fn read<'a>(&'a mut self, maximum: usize) -> RelayFuture<'a, Vec<u8>>;
    /// Half-closes the proxy-to-target direction while retaining target reads.
    fn shutdown_write<'a>(&'a mut self) -> RelayFuture<'a, ()>;
    /// Cancels or cleanly closes the stream and releases its resources.
    fn close<'a>(&'a mut self) -> RelayFuture<'a, ()>;
}

/// Byte-stream transport for CONNECT and non-inspectable native TCP.
pub trait ByteStreamOutboundTransport: Send + Sync {
    /// Opens a stream through the selected assignment. Implementations must not dial directly.
    fn open_stream(
        &self,
        assignment: &crate::routing::DispatchAssignment,
        authority: &str,
    ) -> Result<Box<dyn ByteStream>, RelayError>;
}

/// A connected UDP association. Each `send` and `receive` preserves one datagram boundary.
pub trait DatagramSocket: Send {
    /// Sends one datagram to the token-authorized remote authority.
    fn send(&mut self, bytes: &[u8]) -> Result<(), RelayError>;
    /// Receives one datagram, bounded by `maximum`.
    fn receive(&mut self, maximum: usize) -> Result<Vec<u8>, RelayError>;
    /// Duplicates the association for an independent sender or receiver.
    ///
    /// Implementations that do not support concurrent UDP operations fail closed.
    fn try_clone(&self) -> Result<Box<dyn DatagramSocket>, RelayError> {
        Err(RelayError::new(
            RelayErrorCode::StreamError,
            "relay UDP association does not provide an independent handle",
        ))
    }
    /// Closes the association.
    fn close(&mut self) -> Result<(), RelayError>;
}

/// Datagram transport for SOCKS5 UDP ASSOCIATE and other relay-required UDP consumers.
pub trait DatagramOutboundTransport: Send + Sync {
    /// Opens a connected UDP association through the assigned native relay client.
    fn open_datagram(
        &self,
        assignment: &crate::routing::DispatchAssignment,
        authority: &str,
    ) -> Result<Box<dyn DatagramSocket>, RelayError>;
}

/// A persistent framed WebSocket stream. It is deliberately distinct from [`ByteStream`]:
/// WebSocket control frames, frame ordering, and close semantics must never be collapsed into a
/// raw TCP tunnel or a completed HTTP response.
pub trait WebSocketStream: Send {
    /// Sends one gateway-to-target frame. Implementations enforce credits, ordering, and deadline.
    fn send(&mut self, frame: WebSocketFrame) -> Result<(), RelayError>;
    /// Receives the next target-to-gateway frame, or `None` after a terminal close.
    fn receive(&mut self) -> Result<Option<WebSocketFrame>, RelayError>;
    /// Returns an independent handle for the opposite direction of this persistent stream.
    ///
    /// Legacy transports can leave the default in place and will be serialized by compatibility
    /// adapters. WSS transports should return a handle so a blocked receive never delays sends.
    fn try_clone(&self) -> Result<Box<dyn WebSocketStream>, RelayError> {
        Err(RelayError::new(
            RelayErrorCode::StreamError,
            "relay WebSocket stream does not provide an independent duplex handle",
        ))
    }
    /// Cancels the dispatch and closes the target WebSocket.
    fn close(&mut self, reason: Option<String>) -> Result<(), RelayError>;
}

/// Async persistent WebSocket stream for proxy frame bridges.
pub trait AsyncWebSocketStream: Send {
    /// Sends one ordered proxy-to-target frame.
    fn send<'a>(&'a mut self, frame: WebSocketFrame) -> RelayFuture<'a, ()>;
    /// Receives the next ordered target-to-proxy frame, or `None` after terminal close.
    fn receive<'a>(&'a mut self) -> RelayFuture<'a, Option<WebSocketFrame>>;
    /// Cancels and closes the target WebSocket.
    fn close<'a>(&'a mut self, reason: Option<String>) -> RelayFuture<'a, ()>;
}

/// Transport for a persistent WebSocket after its relay handshake has started.
pub trait WebSocketOutboundTransport: Send + Sync {
    /// Opens a WebSocket only through the selected eligible relay client.
    fn open_websocket(
        &self,
        assignment: &crate::routing::DispatchAssignment,
        request: OutboundRequest,
    ) -> Result<Box<dyn WebSocketStream>, RelayError>;
}

/// Concrete relay-client endpoint registered by a gateway data plane.
///
/// Production WSS clients implement this boundary by forwarding protocol frames to their
/// connected client; in-process deployments and tests can implement it directly.
pub trait RelayClientTransport: Send + Sync {
    /// Delivers a control-plane message to the enrolled client without opening
    /// a target connection or carrying relay payload bytes. Implementations
    /// that do not support direct peer rendezvous fail closed.
    fn control(&self, _message: RelayMessage) -> Result<(), RelayError> {
        Err(RelayError::new(
            RelayErrorCode::CapabilityDenied,
            "selected relay client does not implement direct control delivery",
        ))
    }
    /// Sends one correlated browser-control request and returns its pending response receiver.
    fn request_control(
        &self,
        _message: RelayMessage,
    ) -> Result<std::sync::mpsc::Receiver<RelayMessage>, RelayError> {
        Err(RelayError::new(
            RelayErrorCode::CapabilityDenied,
            "relay client does not implement request-response control",
        ))
    }
    /// Opens one bounded screenshot subscription on an authenticated agent connection.
    fn subscribe_browser_view(
        &self,
        _message: RelayMessage,
    ) -> Result<std::sync::mpsc::Receiver<RelayMessage>, RelayError> {
        Err(RelayError::new(
            RelayErrorCode::CapabilityDenied,
            "relay client does not implement browser view subscriptions",
        ))
    }
    /// Cancels a bounded screenshot subscription and releases its receiver.
    fn cancel_browser_view(&self, _stream_id: &str) -> Result<(), RelayError> {
        Err(RelayError::new(
            RelayErrorCode::CapabilityDenied,
            "relay client does not implement browser view cancellation",
        ))
    }
    /// Routes one frame or status message to an active browser view subscriber.
    fn browser_view_event(&self, _message: RelayMessage) -> Result<(), RelayError> {
        Err(RelayError::new(
            RelayErrorCode::CapabilityDenied,
            "relay client does not implement browser view subscriptions",
        ))
    }
    /// Executes an inspectable request on the selected client.
    fn request(
        &self,
        assignment: &crate::routing::DispatchAssignment,
        request: OutboundRequest,
    ) -> Result<OutboundResponse, RelayError>;
    /// Opens a native byte stream on the selected client.
    fn stream(
        &self,
        assignment: &crate::routing::DispatchAssignment,
        authority: &str,
    ) -> Result<Box<dyn ByteStream>, RelayError>;
    /// Opens a native UDP association on the selected client.
    fn datagram(
        &self,
        _assignment: &crate::routing::DispatchAssignment,
        _authority: &str,
    ) -> Result<Box<dyn DatagramSocket>, RelayError> {
        Err(RelayError::new(
            RelayErrorCode::CapabilityDenied,
            "selected relay client does not implement UDP transport",
        ))
    }
    /// Opens a persistent WebSocket on the selected client. The default fails closed so legacy
    /// client implementations cannot accidentally treat an upgrade as an HTTP response.
    fn websocket(
        &self,
        _assignment: &crate::routing::DispatchAssignment,
        _request: OutboundRequest,
    ) -> Result<Box<dyn WebSocketStream>, RelayError> {
        Err(RelayError::new(
            RelayErrorCode::CapabilityDenied,
            "selected relay client does not implement WebSocket transport",
        ))
    }
}

/// Gateway-side registry that routes proxy work only to enrolled relay-client transports.
#[derive(Default)]
pub struct GatewayDataPlane {
    clients: Mutex<HashMap<(RelayScope, String), HashMap<u64, Arc<dyn RelayClientTransport>>>>,
}
impl GatewayDataPlane {
    /// Returns whether an authenticated control transport is currently
    /// registered for this participant.
    pub fn has_client(&self, scope: &RelayScope, client_id: &str) -> bool {
        self.clients
            .lock()
            .ok()
            .and_then(|clients| {
                clients
                    .get(&(scope.clone(), client_id.into()))
                    .map(|transports| !transports.is_empty())
            })
            .unwrap_or(false)
    }
    /// Registers one active transport. If a newer transport closes, the next
    /// newest healthy transport remains available.
    pub fn register(
        &self,
        scope: RelayScope,
        client_id: impl Into<String>,
        connection_id: u64,
        transport: Arc<dyn RelayClientTransport>,
    ) -> Result<(), RelayError> {
        self.clients
            .lock()
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "gateway data-plane lock poisoned",
                )
            })?
            .entry((scope, client_id.into()))
            .or_default()
            .insert(connection_id, transport);
        Ok(())
    }
    /// Removes one WSS transport after it disconnects.
    pub fn unregister_connection(&self, scope: &RelayScope, client_id: &str, connection_id: u64) {
        if let Ok(mut clients) = self.clients.lock() {
            let key = (scope.clone(), client_id.into());
            if let Some(transports) = clients.get_mut(&key) {
                transports.remove(&connection_id);
                if transports.is_empty() {
                    clients.remove(&key);
                }
            }
        }
    }
    /// Removes every endpoint after explicit stop or revocation.
    pub fn unregister(&self, scope: &RelayScope, client_id: &str) {
        if let Ok(mut clients) = self.clients.lock() {
            clients.remove(&(scope.clone(), client_id.into()));
        }
    }
    fn client(
        &self,
        assignment: &crate::routing::DispatchAssignment,
    ) -> Result<Arc<dyn RelayClientTransport>, RelayError> {
        self.clients
            .lock()
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "gateway data-plane lock poisoned",
                )
            })?
            .get(&(assignment.scope.clone(), assignment.client_id.clone()))
            .and_then(|transports| {
                transports
                    .iter()
                    .max_by_key(|(id, _)| *id)
                    .map(|(_, transport)| Arc::clone(transport))
            })
            .ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "selected relay client has no active transport",
                )
            })
    }
    /// Delivers a direct-rendezvous control message to the selected client.
    pub fn control(
        &self,
        assignment: &crate::routing::DispatchAssignment,
        message: RelayMessage,
    ) -> Result<(), RelayError> {
        self.client(assignment)?.control(message)
    }
    /// Delivers a control-plane message to one authenticated participant.
    /// Unlike `control`, this is used for ingress-agent notifications and does
    /// not imply that the participant was selected as an egress.
    pub fn control_client(
        &self,
        scope: &RelayScope,
        client_id: &str,
        message: RelayMessage,
    ) -> Result<(), RelayError> {
        self.clients
            .lock()
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "gateway data-plane lock poisoned",
                )
            })?
            .get(&(scope.clone(), client_id.into()))
            .and_then(|transports| {
                transports
                    .iter()
                    .max_by_key(|(id, _)| *id)
                    .map(|(_, transport)| Arc::clone(transport))
            })
            .ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "client has no active transport",
                )
            })?
            .control(message)
    }
    /// Sends a correlated control request to one authenticated participant.
    pub fn request_control_client(
        &self,
        scope: &RelayScope,
        client_id: &str,
        message: RelayMessage,
    ) -> Result<std::sync::mpsc::Receiver<RelayMessage>, RelayError> {
        self.clients
            .lock()
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "gateway data-plane lock poisoned",
                )
            })?
            .get(&(scope.clone(), client_id.into()))
            .and_then(|transports| {
                transports
                    .iter()
                    .max_by_key(|(id, _)| *id)
                    .map(|(_, transport)| Arc::clone(transport))
            })
            .ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "client has no active transport",
                )
            })?
            .request_control(message)
    }
    /// Opens a bounded browser view subscription to one authenticated relay agent.
    pub fn subscribe_browser_view(
        &self,
        scope: &RelayScope,
        client_id: &str,
        message: RelayMessage,
    ) -> Result<std::sync::mpsc::Receiver<RelayMessage>, RelayError> {
        self.clients
            .lock()
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "gateway data-plane lock poisoned",
                )
            })?
            .get(&(scope.clone(), client_id.into()))
            .and_then(|transports| {
                transports
                    .iter()
                    .max_by_key(|(id, _)| *id)
                    .map(|(_, transport)| Arc::clone(transport))
            })
            .ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "client has no active transport",
                )
            })?
            .subscribe_browser_view(message)
    }
    /// Delivers one agent-originated frame or status to its active browser view subscriber.
    pub fn browser_view_event(
        &self,
        scope: &RelayScope,
        client_id: &str,
        message: RelayMessage,
    ) -> Result<(), RelayError> {
        self.clients
            .lock()
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "gateway data-plane lock poisoned",
                )
            })?
            .get(&(scope.clone(), client_id.into()))
            .and_then(|transports| {
                transports
                    .iter()
                    .max_by_key(|(id, _)| *id)
                    .map(|(_, transport)| Arc::clone(transport))
            })
            .ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "client has no active transport",
                )
            })?
            .browser_view_event(message)
    }
    /// Cancels one active browser view subscription on an authenticated relay agent.
    pub fn cancel_browser_view(
        &self,
        scope: &RelayScope,
        client_id: &str,
        stream_id: &str,
    ) -> Result<(), RelayError> {
        self.clients
            .lock()
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "gateway data-plane lock poisoned",
                )
            })?
            .get(&(scope.clone(), client_id.into()))
            .and_then(|transports| {
                transports
                    .iter()
                    .max_by_key(|(id, _)| *id)
                    .map(|(_, transport)| Arc::clone(transport))
            })
            .ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "client has no active transport",
                )
            })?
            .cancel_browser_view(stream_id)
    }
}
impl RequestOutboundTransport for GatewayDataPlane {
    fn dispatch_request(
        &self,
        assignment: &crate::routing::DispatchAssignment,
        request: OutboundRequest,
    ) -> Result<OutboundResponse, RelayError> {
        self.client(assignment)?.request(assignment, request)
    }
}
impl ByteStreamOutboundTransport for GatewayDataPlane {
    fn open_stream(
        &self,
        assignment: &crate::routing::DispatchAssignment,
        authority: &str,
    ) -> Result<Box<dyn ByteStream>, RelayError> {
        self.client(assignment)?.stream(assignment, authority)
    }
}
impl DatagramOutboundTransport for GatewayDataPlane {
    fn open_datagram(
        &self,
        assignment: &crate::routing::DispatchAssignment,
        authority: &str,
    ) -> Result<Box<dyn DatagramSocket>, RelayError> {
        self.client(assignment)?.datagram(assignment, authority)
    }
}
impl WebSocketOutboundTransport for GatewayDataPlane {
    fn open_websocket(
        &self,
        assignment: &crate::routing::DispatchAssignment,
        request: OutboundRequest,
    ) -> Result<Box<dyn WebSocketStream>, RelayError> {
        self.client(assignment)?.websocket(assignment, request)
    }
}

/// Gateway-backed transport selector. Relay-required requests fail closed; it has no direct fallback.
pub struct RelayOutbound<'a> {
    router: &'a RelayRouter,
    request_transport: &'a dyn RequestOutboundTransport,
    stream_transport: &'a dyn ByteStreamOutboundTransport,
    websocket_transport: Option<&'a dyn WebSocketOutboundTransport>,
    datagram_transport: Option<&'a dyn DatagramOutboundTransport>,
}
impl<'a> RelayOutbound<'a> {
    /// Creates a selector backed by the gateway routing engine.
    pub fn new(
        router: &'a RelayRouter,
        request_transport: &'a dyn RequestOutboundTransport,
        stream_transport: &'a dyn ByteStreamOutboundTransport,
    ) -> Self {
        Self {
            router,
            request_transport,
            stream_transport,
            websocket_transport: None,
            datagram_transport: None,
        }
    }
    /// Adds the explicit persistent WebSocket transport used for relay WebSocket routes.
    pub fn with_websocket_transport(
        mut self,
        websocket_transport: &'a dyn WebSocketOutboundTransport,
    ) -> Self {
        self.websocket_transport = Some(websocket_transport);
        self
    }
    /// Adds the explicit UDP transport for SOCKS5 UDP ASSOCIATE and datagram relay routes.
    pub fn with_datagram_transport(
        mut self,
        datagram_transport: &'a dyn DatagramOutboundTransport,
    ) -> Self {
        self.datagram_transport = Some(datagram_transport);
        self
    }
    /// Dispatches HTTP(S) and WebSocket requests, preserving the post-middleware request.
    pub fn request(
        &self,
        route: &OutboundRoute,
        dispatch_id: String,
        request: OutboundRequest,
        now_ms: u64,
    ) -> Result<OutboundResponse, RelayError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.relay.request", product_os_log_trace::spans::SpanKind::Client, &[]);
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        #[allow(unused_mut)]
        let mut operation = || {
            let OutboundRoute::RelayRequired(config) = route else {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "route is not relay-required",
                ));
            };
            self.validate(config, &request.egress_label)?;
            if request.websocket {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "use websocket() for a persistent relay WebSocket",
                ));
            }
            let assignment = self.router.dispatch(
                &DispatchRequest {
                    dispatch_id,
                    scope: config.scope.clone(),
                    operation: if request.websocket {
                        RelayOperation::WebSocket
                    } else {
                        RelayOperation::Http
                    },
                    method: request.method.clone(),
                    path: request.target.clone(),
                    egress_label: request.egress_label.clone(),
                    source_application_id: None,
                    required_capabilities: config.required_capabilities.clone(),
                    affinity_client_id: config.affinity_client_id.clone(),
                    avoid_network_group: None,
                    at_least_once: false,
                    origin: request.origin.clone(),
                },
                now_ms,
            )?;
            match self
                .request_transport
                .dispatch_request(&assignment, request.clone())
            {
                Ok(response) => Ok(response),
                Err(_) => {
                    let retry = self.router.retry(
                        &DispatchRequest {
                            dispatch_id: assignment.dispatch_id.clone(),
                            scope: config.scope.clone(),
                            operation: if request.websocket {
                                RelayOperation::WebSocket
                            } else {
                                RelayOperation::Http
                            },
                            method: request.method.clone(),
                            path: request.target.clone(),
                            egress_label: request.egress_label.clone(),
                            source_application_id: None,
                            required_capabilities: config.required_capabilities.clone(),
                            affinity_client_id: config.affinity_client_id.clone(),
                            avoid_network_group: None,
                            at_least_once: false,
                            origin: request.origin.clone(),
                        },
                        now_ms,
                    )?;
                    self.request_transport.dispatch_request(&retry, request)
                }
            }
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
    /// Opens a persistent relay WebSocket. It never falls back to a buffered request, raw TCP,
    /// direct, VPN, or Tor transport.
    pub fn websocket(
        &self,
        route: &OutboundRoute,
        dispatch_id: String,
        request: OutboundRequest,
        now_ms: u64,
    ) -> Result<Box<dyn WebSocketStream>, RelayError> {
        let OutboundRoute::RelayRequired(config) = route else {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "route is not relay-required",
            ));
        };
        self.validate(config, &request.egress_label)?;
        if !request.websocket {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "WebSocket transport requires a WebSocket handshake request",
            ));
        }
        if !config
            .required_capabilities
            .iter()
            .any(|capability| capability == "native_websocket" || capability == "web_websocket")
        {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "WebSocket relay routes require native_websocket or web_websocket",
            ));
        }
        let transport = self.websocket_transport.ok_or_else(|| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "relay WebSocket transport is not configured",
            )
        })?;
        let assignment = self.router.dispatch(
            &DispatchRequest {
                dispatch_id,
                scope: config.scope.clone(),
                operation: RelayOperation::WebSocket,
                method: request.method.clone(),
                path: request.target.clone(),
                egress_label: request.egress_label.clone(),
                source_application_id: None,
                required_capabilities: config.required_capabilities.clone(),
                affinity_client_id: config.affinity_client_id.clone(),
                avoid_network_group: None,
                at_least_once: false,
                origin: request.origin.clone(),
            },
            now_ms,
        )?;
        // A retry is only safe before the handshake stream exists. `open_websocket` returns the
        // stream after it has started, so any later error is intentionally surfaced to the proxy.
        match transport.open_websocket(&assignment, request.clone()) {
            Ok(stream) => Ok(stream),
            Err(_) => {
                let retry = self.router.retry(
                    &DispatchRequest {
                        dispatch_id: assignment.dispatch_id.clone(),
                        scope: config.scope.clone(),
                        operation: RelayOperation::WebSocket,
                        method: request.method.clone(),
                        path: request.target.clone(),
                        egress_label: request.egress_label.clone(),
                        source_application_id: None,
                        required_capabilities: config.required_capabilities.clone(),
                        affinity_client_id: config.affinity_client_id.clone(),
                        avoid_network_group: None,
                        at_least_once: false,
                        origin: request.origin.clone(),
                    },
                    now_ms,
                )?;
                transport.open_websocket(&retry, request)
            }
        }
    }
    /// Opens raw CONNECT/TCP via the byte-stream transport and never via direct egress.
    pub fn stream(
        &self,
        route: &OutboundRoute,
        dispatch_id: String,
        authority: &str,
        egress_label: &str,
        now_ms: u64,
    ) -> Result<Box<dyn ByteStream>, RelayError> {
        let OutboundRoute::RelayRequired(config) = route else {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "route is not relay-required",
            ));
        };
        self.validate(config, egress_label)?;
        if !config
            .required_capabilities
            .iter()
            .any(|capability| capability == "native_tcp")
        {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "raw TCP relay routes require the native_tcp capability",
            ));
        }
        let assignment = self.router.dispatch(
            &DispatchRequest {
                dispatch_id,
                scope: config.scope.clone(),
                operation: RelayOperation::RawTcp,
                method: "CONNECT".into(),
                path: authority.into(),
                egress_label: egress_label.into(),
                source_application_id: None,
                required_capabilities: config.required_capabilities.clone(),
                affinity_client_id: config.affinity_client_id.clone(),
                avoid_network_group: None,
                at_least_once: false,
                origin: None,
            },
            now_ms,
        )?;
        match self.stream_transport.open_stream(&assignment, authority) {
            Ok(stream) => Ok(stream),
            Err(_) => {
                let retry = self.router.retry(
                    &DispatchRequest {
                        dispatch_id: assignment.dispatch_id.clone(),
                        scope: config.scope.clone(),
                        operation: RelayOperation::RawTcp,
                        method: "CONNECT".into(),
                        path: authority.into(),
                        egress_label: egress_label.into(),
                        source_application_id: None,
                        required_capabilities: config.required_capabilities.clone(),
                        affinity_client_id: config.affinity_client_id.clone(),
                        avoid_network_group: None,
                        at_least_once: false,
                        origin: None,
                    },
                    now_ms,
                )?;
                self.stream_transport.open_stream(&retry, authority)
            }
        }
    }
    /// Opens a connected UDP association solely through an eligible native relay client.
    pub fn datagram(
        &self,
        route: &OutboundRoute,
        dispatch_id: String,
        authority: &str,
        egress_label: &str,
        now_ms: u64,
    ) -> Result<Box<dyn DatagramSocket>, RelayError> {
        let OutboundRoute::RelayRequired(config) = route else {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "route is not relay-required",
            ));
        };
        self.validate(config, egress_label)?;
        if !config
            .required_capabilities
            .iter()
            .any(|capability| capability == "native_udp")
        {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "UDP relay routes require the native_udp capability",
            ));
        }
        let transport = self.datagram_transport.ok_or_else(|| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "relay UDP transport is not configured",
            )
        })?;
        let request = DispatchRequest {
            dispatch_id,
            scope: config.scope.clone(),
            operation: RelayOperation::RawUdp,
            method: "UDP".into(),
            path: authority.into(),
            egress_label: egress_label.into(),
            source_application_id: None,
            required_capabilities: config.required_capabilities.clone(),
            affinity_client_id: config.affinity_client_id.clone(),
            avoid_network_group: None,
            at_least_once: false,
            origin: None,
        };
        let assignment = self.router.dispatch(&request, now_ms)?;
        match transport.open_datagram(&assignment, authority) {
            Ok(socket) => Ok(socket),
            Err(_) => {
                let retry = self.router.retry(
                    &DispatchRequest {
                        dispatch_id: assignment.dispatch_id.clone(),
                        ..request
                    },
                    now_ms,
                )?;
                transport.open_datagram(&retry, authority)
            }
        }
    }
    fn validate(&self, config: &RelayRouteConfig, label: &str) -> Result<(), RelayError> {
        if !config
            .egress_labels
            .iter()
            .any(|candidate| candidate == label)
        {
            return Err(RelayError::new(
                RelayErrorCode::PolicyDenied,
                "egress label is not configured for relay route",
            ));
        }
        Ok(())
    }
}
