//! Versioned JSON relay frames.

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::direct::{
    DirectCandidateKind, DirectDialRole, DirectPathCandidate, DirectPeerEndpoint,
    TurnRestCredentials,
};
use crate::error::{RelayError, RelayErrorCode};

/// The only wire protocol version accepted by this crate.
pub const PROTOCOL_VERSION: u16 = 1;
/// Default maximum encoded JSON frame size (one MiB).
pub const DEFAULT_MAX_FRAME_BYTES: usize = 1024 * 1024;
/// Default buffered HTTP request/response body ceiling; deployments can configure smaller limits.
pub const DEFAULT_MAX_HTTP_BODY_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum payload per chunk when relaying HTTP request bodies.
pub const MAX_HTTP_BODY_CHUNK_BYTES: usize = 64 * 1024;
/// Largest payload that can be represented by one UDP datagram.
///
/// This is deliberately shared by every relay boundary.  A datagram pipe must
/// preserve message boundaries, but it must never accept a payload that the
/// phone's connected UDP socket cannot send.
pub const MAX_UDP_DATAGRAM_BYTES: usize = 65_507;

fn default_direct_dial_role() -> DirectDialRole {
    DirectDialRole::AgentDialsRelay
}

/// The class of relay client that is connected.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientKind {
    /// A native relay client, commonly hosted on a mobile device.
    Native,
    /// A browser-hosted relay client.
    Web,
}

/// Capabilities declared by a client during enrollment.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    /// This client is a gateway ingress agent, not an egress participant.
    ///
    /// Ingress agents are never selected as relay egresses. They may ask the gateway to open
    /// a stream through a separately selected native participant.
    #[serde(default)]
    pub agent_ingress: bool,
    /// Native HTTP support.
    pub native_http: bool,
    /// Native WebSocket support.
    pub native_websocket: bool,
    /// Native TCP support.
    pub native_tcp: bool,
    /// Native UDP/datagram support.
    #[serde(default)]
    pub native_udp: bool,
    /// Browser HTTP support.
    pub web_http: bool,
    /// Browser WebSocket support.
    pub web_websocket: bool,
}

impl Capabilities {
    /// Returns whether this declaration is valid for a client kind.
    pub fn valid_for(&self, kind: ClientKind) -> bool {
        match kind {
            ClientKind::Native => !self.web_http && !self.web_websocket,
            ClientKind::Web => {
                !self.agent_ingress
                    && !self.native_http
                    && !self.native_websocket
                    && !self.native_tcp
                    && !self.native_udp
            }
        }
    }
}

/// Typed relay wire messages.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RelayMessage {
    /// Initial protocol and capability declaration.
    Hello {
        /// Connected client kind.
        client_kind: ClientKind,
        /// Client capabilities.
        capabilities: Capabilities,
    },
    /// Enrollment JWT presented by the client.
    Enroll {
        /// Signed enrollment JWT.
        enrollment_jwt: String,
    },
    /// Gateway confirmation after a successful enrollment handshake.
    EnrollmentAccepted {
        /// Short-lived gateway session token.
        gateway_session: String,
        /// Session expiry in Unix milliseconds.
        expires_at_ms: u64,
    },
    /// Authenticates one client-to-gateway message after enrollment.
    ///
    /// The nested message is intentionally versioned in full so it cannot be confused with an
    /// enrollment frame. Gateways must bind this token to the WSS session before processing it.
    Session {
        /// Short-lived session token issued by the gateway at enrollment.
        gateway_session: String,
        /// Monotonic client-to-gateway sequence, starting at zero for each enrollment.
        sequence: u64,
        /// The authenticated operational message.
        message: Box<RelayMessage>,
    },
    /// Liveness signal.
    Heartbeat {
        /// Client timestamp in Unix milliseconds.
        timestamp_ms: u64,
    },
    /// Gateway acknowledgement for an authenticated heartbeat.
    HeartbeatAck {
        /// Gateway timestamp in Unix milliseconds when the heartbeat was accepted.
        acknowledged_at_ms: u64,
    },
    /// Gateway-initiated liveness probe for an authenticated relay session.
    GatewayHeartbeat {
        /// Opaque probe nonce, unique for the gateway session.
        nonce: u64,
        /// Gateway timestamp in Unix milliseconds when the probe was sent.
        sent_at_ms: u64,
    },
    /// Client acknowledgement for a gateway-initiated liveness probe.
    GatewayHeartbeatAck {
        /// Probe nonce supplied by the gateway.
        nonce: u64,
        /// Client timestamp in Unix milliseconds when the probe was received.
        received_at_ms: u64,
    },
    /// Client visibility state.
    Visibility {
        /// Whether the browser/client is currently visible.
        visible: bool,
    },
    /// Gateway-to-agent request for one allowlisted browser-control operation.
    /// The authenticated WSS connection identifies the assigned agent; request_id
    /// correlates the response and session_id/lease_id are revalidated by the worker.
    BrowserControlRequest {
        /// Opaque correlation identifier unique for this request.
        request_id: String,
        /// Browser session identifier owned by the authenticated caller.
        session_id: String,
        /// Active worker-issued tab lease identifier.
        lease_id: String,
        /// Allowlisted operation name.
        operation: String,
        /// Worker API bearer for an active lease; absent for privileged local service operations.
        authorization: Option<String>,
        /// Bounded JSON operation payload.
        payload_json: String,
    },
    /// Agent-to-gateway result for a browser-control request.
    BrowserControlResponse {
        /// Correlation identifier copied from the request.
        request_id: String,
        /// Bounded JSON operation result.
        result_json: String,
        /// Sanitized error, if the operation failed.
        error: Option<String>,
    },
    /// Starts a bounded screenshot subscription for one leased browser tab.
    BrowserViewSubscribe {
        /// Unique stream identifier for cancellation and frame correlation.
        stream_id: String,
        /// Browser session identifier owned by the authenticated caller.
        session_id: String,
        /// Active worker-issued tab lease identifier.
        lease_id: String,
        /// Selected tab identifier bound to the lease.
        selected_tab_id: String,
        /// Worker API bearer for the active lease.
        authorization: String,
        /// Requested polling interval, constrained to 500–2000 milliseconds.
        interval_ms: u64,
        /// Maximum encoded frame payload accepted by the subscriber.
        max_frame_bytes: u32,
    },
    /// Cancels an active browser screenshot subscription.
    BrowserViewCancel {
        /// Stream identifier supplied in the subscription.
        stream_id: String,
        /// Optional bounded, non-sensitive cancellation reason.
        reason: Option<String>,
    },
    /// One bounded encoded screenshot frame from an active subscription.
    BrowserViewFrame {
        /// Stream identifier supplied in the subscription.
        stream_id: String,
        /// Monotonically increasing sequence for this stream, beginning at one.
        sequence: u64,
        /// Browser session identifier.
        session_id: String,
        /// Selected tab identifier.
        selected_tab_id: String,
        /// Active lease identifier.
        lease_id: String,
        /// Page generation represented by this frame.
        page_generation: u64,
        /// Frame capture time in Unix milliseconds.
        captured_at_ms: u64,
        /// Encoded image width in pixels.
        width: u32,
        /// Encoded image height in pixels.
        height: u32,
        /// Encoded image MIME type.
        encoding: String,
        /// Base64 image data, bounded to 448 KiB.
        data_base64: String,
    },
    /// Lifecycle or error status for an active browser screenshot subscription.
    BrowserViewStatus {
        /// Stream identifier supplied in the subscription.
        stream_id: String,
        /// Stable status: starting, reconnecting, rate_limited, lease_ended, or error.
        state: String,
        /// Whether a client may retry without creating a new lease.
        retryable: bool,
        /// Bounded sanitized status text.
        message: String,
        /// Last successfully delivered frame sequence.
        last_frame_sequence: u64,
    },
    /// A request to execute a relay operation.
    Dispatch {
        /// Stable dispatch identifier.
        dispatch_id: String,
        /// Monotonic retry attempt.
        attempt: u32,
        /// HTTP method.
        method: String,
        /// Request path.
        path: String,
        /// Egress policy label.
        egress_label: String,
        /// Platform-provided identity of the application that originated this flow.
        ///
        /// This is supplied by a trusted transparent capture provider, not inferred from an
        /// untrusted HTTP header. It is optional for legacy SOCKS ingress during migration.
        source_application_id: Option<String>,
        /// Optional exact egress participant requested by an authenticated ingress agent.
        affinity_client_id: Option<String>,
    },
    /// Authenticated ingress-agent request for a direct relay tunnel assignment.
    ///
    /// This is control-plane metadata only. Once granted, TCP and UDP payloads
    /// travel directly between the agent and selected relay over QUIC.
    RequestDirectAssignment {
        /// Stable dispatch identifier.
        dispatch_id: String,
        /// HTTP method, `CONNECT`, or `UDP`.
        method: String,
        /// Exact path or TCP/UDP authority.
        path: String,
        /// Egress policy label.
        egress_label: String,
        /// OS-asserted source application identity, when available.
        source_application_id: Option<String>,
        /// Optional selected-relay affinity, subject to binding policy.
        affinity_client_id: Option<String>,
    },
    /// Authenticated relay advertisement of its currently reachable direct
    /// QUIC listener. This is control-plane metadata only; the gateway binds
    /// it to the enrolled relay identity before an agent may receive it.
    AdvertiseDirectEndpoint {
        /// Reachable host or server-reflexive UDP endpoint for this relay.
        endpoint: DirectPeerEndpoint,
    },
    /// Gateway assignment of a dispatch to an eligible client.
    DispatchAssigned {
        /// Stable dispatch identifier.
        dispatch_id: String,
        /// Selected client identifier.
        client_id: String,
        /// Retry attempt.
        attempt: u32,
        /// Per-dispatch relay token.
        relay_token: String,
        /// Whether a retry is explicitly at-least-once.
        at_least_once: bool,
    },
    /// Gateway control-plane delivery of a direct tunnel grant to the ingress agent.
    DirectAssignment {
        /// Stable dispatch identifier.
        dispatch_id: String,
        /// Selected relay participant identifier.
        client_id: String,
        /// Gateway-signed compact direct-session grant.
        encoded_grant: String,
        /// Signed policy for which peer initiates direct QUIC.
        dial_role: DirectDialRole,
        /// Gateway-approved QUIC hostname/address for the relay listener.
        relay_endpoint_host: String,
        /// Gateway-approved QUIC UDP port for the relay listener.
        relay_endpoint_port: u16,
        /// Gateway-authorized paths, ordered by policy priority.
        candidates: Vec<DirectPathCandidate>,
        /// Assignment-scoped TURN credentials, if a TURN candidate is present.
        turn_credentials: Option<TurnRestCredentials>,
    },
    /// The requested direct assignment is retained for an exact, leased
    /// participant while the gateway requests its wake-up. No tunnel grant or
    /// traffic is available until a later [`Self::DirectAssignment`] arrives.
    DirectAssignmentQueued {
        /// Stable identifier of the deferred request.
        dispatch_id: String,
        /// Exact participant being awaited.
        client_id: String,
        /// Unix millisecond deadline after which the request is discarded.
        expires_at_ms: u64,
    },
    /// Agent has allocated a TURN relay for this direct assignment.
    ///
    /// The gateway forwards the endpoint only to the assignment's selected
    /// relay and never carries tunnel packets itself.
    DirectTurnRelayReady {
        /// Stable direct dispatch identifier.
        dispatch_id: String,
        /// Public relay address allocated for the agent's QUIC endpoint.
        relay_endpoint: DirectPeerEndpoint,
    },
    /// Agent report that the selected direct QUIC peer tunnel is established.
    ///
    /// No traffic accounting or payload travels in this control message.
    DirectTunnelOpened {
        /// Stable direct dispatch identifier.
        dispatch_id: String,
        /// Candidate kind nominated by the dialing agent. Optional so older
        /// clients remain wire-compatible during a staged rollout.
        path: Option<DirectCandidateKind>,
    },
    /// Agent report that its direct peer tunnel has ended.
    DirectTunnelClosed {
        /// Stable direct dispatch identifier.
        dispatch_id: String,
        /// Sanitized local connection reason, if one is available.
        reason: Option<String>,
    },
    /// Gateway-to-client command to execute an inspectable HTTP(S) or WebSocket handshake.
    ExecuteRequest {
        /// Stable dispatch identifier used to correlate every response frame.
        dispatch_id: String,
        /// Per-dispatch target authorization token.
        relay_token: String,
        /// HTTP method after proxy middleware processing.
        method: String,
        /// Absolute target URI.
        target: String,
        /// Preserved request headers.
        headers: Vec<(String, String)>,
        /// Base64-encoded request body.
        body_base64: String,
        /// Total size of a body delivered in preceding `request_body_chunk` messages.
        body_length: Option<u64>,
        /// Whether this is a WebSocket handshake.
        websocket: bool,
        /// Gateway deadline in Unix milliseconds.
        deadline_ms: u64,
    },
    /// Gateway-to-client chunk for a request body too large for an inline control frame.
    RequestBodyChunk {
        /// Stable dispatch identifier used to correlate the request.
        dispatch_id: String,
        /// Zero-based body chunk sequence.
        sequence: u64,
        /// Base64-encoded body bytes.
        data_base64: String,
    },
    /// Client-to-gateway response metadata for an inspectable request.
    ResponseMetadata {
        /// Dispatch being answered.
        dispatch_id: String,
        /// Upstream HTTP status.
        status: u16,
        /// Response headers.
        headers: Vec<(String, String)>,
    },
    /// Gateway-to-native-client command to open a token-authorized raw TCP stream.
    OpenTcp {
        /// Dispatch identifier for the new stream.
        dispatch_id: String,
        /// Per-dispatch target authorization token.
        relay_token: String,
        /// Target authority in host:port form.
        authority: String,
        /// Gateway deadline in Unix milliseconds.
        deadline_ms: u64,
    },
    /// Gateway-to-native-client command to open a token-authorized connected UDP socket.
    OpenUdp {
        /// Dispatch identifier for the new datagram association.
        dispatch_id: String,
        /// Per-dispatch target authorization token.
        relay_token: String,
        /// Target authority in host:port form.
        authority: String,
        /// Gateway deadline in Unix milliseconds.
        deadline_ms: u64,
    },
    /// Native raw-TCP lifecycle command.
    RawTcp {
        /// Dispatch identifier.
        dispatch_id: String,
        /// Lifecycle operation.
        operation: RawTcpOperation,
    },
    /// Client acknowledgement that a raw TCP stream is open.
    RawTcpOpened {
        /// Dispatch whose native TCP connection is ready.
        dispatch_id: String,
    },
    /// Client acknowledgement that a connected UDP socket is ready.
    UdpOpened {
        /// Dispatch whose native UDP socket is ready.
        dispatch_id: String,
    },
    /// Exactly one UDP datagram. Datagram boundaries are preserved end-to-end.
    UdpDatagram {
        /// Dispatch identifier.
        dispatch_id: String,
        /// Datagram direction (`request` or `response`).
        direction: StreamDirection,
        /// Per-direction datagram sequence number.
        sequence: u64,
        /// Base64 payload, limited to one valid UDP datagram.
        data_base64: String,
    },
    /// Base64 stream data for one direction.
    StreamChunk {
        /// Dispatch identifier.
        dispatch_id: String,
        /// Byte direction (`request` or `response`).
        direction: StreamDirection,
        /// Sequence number.
        sequence: u64,
        /// Base64 payload.
        data_base64: String,
    },
    /// One ordered WebSocket data or control frame for a persistent WebSocket dispatch.
    WebSocketFrame {
        /// Full frame metadata and base64 payload.
        frame: WebSocketFrame,
    },
    /// Additional byte credit granted to a stream.
    StreamCredit {
        /// Dispatch identifier.
        dispatch_id: String,
        /// Direction granted credit.
        direction: StreamDirection,
        /// Credit in bytes.
        bytes: u64,
    },
    /// Terminal successful operation state.
    Complete {
        /// Dispatch identifier.
        dispatch_id: String,
        /// HTTP status when applicable.
        status: Option<u16>,
    },
    /// Terminal cancelled operation state.
    Cancel {
        /// Dispatch identifier.
        dispatch_id: String,
        /// Cancellation reason.
        reason: Option<String>,
    },
    /// Terminal typed failure.
    Error {
        /// Dispatch identifier, if known.
        dispatch_id: Option<String>,
        /// Typed error code.
        code: RelayErrorCode,
        /// Safe error message.
        message: String,
    },
}

/// Direction of a streamed body.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamDirection {
    /// Client-to-target body.
    Request,
    /// Target-to-client body.
    Response,
}

/// Direction of a WebSocket frame relative to the selected relay client.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WebSocketDirection {
    /// Gateway/proxy to the target WebSocket through the relay client.
    Request,
    /// Target WebSocket to the gateway/proxy through the relay client.
    Response,
}

/// WebSocket opcode carried by a relay frame.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WebSocketOpcode {
    /// UTF-8 text data.
    Text,
    /// Binary data.
    Binary,
    /// WebSocket ping control frame.
    Ping,
    /// WebSocket pong control frame.
    Pong,
    /// WebSocket close control frame.
    Close,
}

/// A single ordered, bounded, base64-encoded WebSocket frame.
///
/// `close_code`, `close_reason`, and `terminal` are valid only for close frames. A terminal
/// close is the final frame for its dispatch in this direction.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WebSocketFrame {
    /// Persistent WebSocket dispatch identifier.
    pub dispatch_id: String,
    /// Direction through the relay.
    pub direction: WebSocketDirection,
    /// Monotonic sequence number for this direction.
    pub sequence: u64,
    /// WebSocket opcode.
    pub opcode: WebSocketOpcode,
    /// Base64-encoded payload. Close frames may use an empty payload.
    pub payload_base64: String,
    /// Optional close status code.
    pub close_code: Option<u16>,
    /// Optional close reason.
    pub close_reason: Option<String>,
    /// Whether this is the terminal close frame.
    pub terminal: bool,
}

impl WebSocketFrame {
    /// Validates frame structure and its decoded payload limit.
    pub fn validate(&self, maximum_payload_bytes: usize) -> Result<(), RelayError> {
        let payload = STANDARD.decode(&self.payload_base64).map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidMessage,
                "WebSocket payload is not base64",
            )
        })?;
        if payload.len() > maximum_payload_bytes {
            return Err(RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "WebSocket payload exceeds configured maximum",
            ));
        }
        let close_fields =
            self.close_code.is_some() || self.close_reason.is_some() || self.terminal;
        if self.opcode == WebSocketOpcode::Close {
            if self
                .close_reason
                .as_ref()
                .is_some_and(|reason| reason.len() > 123)
            {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "WebSocket close reason exceeds 123 bytes",
                ));
            }
        } else if close_fields {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "only WebSocket close frames may contain terminal state",
            ));
        }
        Ok(())
    }
}
/// Native raw-TCP lifecycle operation.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RawTcpOperation {
    /// Open the connection.
    Open,
    /// Read from it.
    Read,
    /// Write to it.
    Write,
    /// Half-close the proxy-to-target write direction while retaining target reads.
    HalfCloseWrite,
    /// Close it.
    Close,
}

/// A bounded opaque IP packet carried by the future packet-tunnel data plane.
///
/// The packet is deliberately opaque to relay policy and UI layers. Its
/// address family is derived by the receiving Packet Tunnel from the IP
/// version nibble; `sequence` supplies ordering diagnostics without exposing
/// destinations or payloads in status telemetry.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PacketTunnelFrame {
    /// Relay-scoped tunnel identifier, allocated by the gateway.
    pub tunnel_id: String,
    /// Monotonic frame sequence within this tunnel direction.
    pub sequence: u64,
    /// Base64-encoded complete IPv4 or IPv6 packet.
    pub packet_base64: String,
}

impl PacketTunnelFrame {
    /// Validates only transport-safe framing invariants. IP parsing belongs to
    /// the signed Packet Tunnel endpoint that owns the virtual interface.
    pub fn validate(&self, maximum_packet_bytes: usize) -> Result<(), RelayError> {
        if self.tunnel_id.is_empty() || self.tunnel_id.len() > 255 {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "packet tunnel identifier is invalid",
            ));
        }
        let packet = STANDARD.decode(&self.packet_base64).map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidMessage,
                "packet tunnel frame is not base64",
            )
        })?;
        if packet.is_empty()
            || packet.len() > maximum_packet_bytes
            || !matches!(packet[0] >> 4, 4 | 6)
        {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "packet tunnel frame is not a bounded IPv4 or IPv6 packet",
            ));
        }
        Ok(())
    }
}

impl RelayMessage {
    /// Wraps an operational client-to-gateway message in the enrolled gateway session.
    pub fn authenticated(self, gateway_session: impl Into<String>, sequence: u64) -> Self {
        Self::Session {
            gateway_session: gateway_session.into(),
            sequence,
            message: Box::new(self),
        }
    }

    /// Encodes this message as a versioned JSON frame.
    pub fn encode(&self) -> Result<Vec<u8>, RelayError> {
        if let Self::Session {
            gateway_session,
            sequence,
            message,
        } = self
        {
            if matches!(message.as_ref(), Self::Session { .. }) {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "nested gateway session frames are not allowed",
                ));
            }
            let nested: Value = serde_json::from_slice(&message.encode()?).map_err(|_| {
                RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "could not encode session message",
                )
            })?;
            return serde_json::to_vec(&json!({
                "version": PROTOCOL_VERSION,
                "type": "session",
                "payload": {"gateway_session": gateway_session, "sequence": sequence, "message": nested}
            }))
            .map_err(|error| RelayError::new(RelayErrorCode::InvalidMessage, error.to_string()));
        }
        let (kind, payload) = match self {
            Self::Hello {
                client_kind,
                capabilities,
            } => (
                "hello",
                json!({"client_kind": client_kind, "capabilities": capabilities}),
            ),
            Self::Enroll { enrollment_jwt } => {
                ("enroll", json!({"enrollment_jwt": enrollment_jwt}))
            }
            Self::EnrollmentAccepted {
                gateway_session,
                expires_at_ms,
            } => (
                "enrollment_accepted",
                json!({"gateway_session": gateway_session, "expires_at_ms": expires_at_ms}),
            ),
            Self::Session { .. } => unreachable!("handled before wire-frame selection"),
            Self::Heartbeat { timestamp_ms } => {
                ("heartbeat", json!({"timestamp_ms": timestamp_ms}))
            }
            Self::HeartbeatAck { acknowledged_at_ms } => (
                "heartbeat_ack",
                json!({"acknowledged_at_ms": acknowledged_at_ms}),
            ),
            Self::GatewayHeartbeat { nonce, sent_at_ms } => (
                "gateway_heartbeat",
                json!({"nonce": nonce, "sent_at_ms": sent_at_ms}),
            ),
            Self::GatewayHeartbeatAck {
                nonce,
                received_at_ms,
            } => (
                "gateway_heartbeat_ack",
                json!({"nonce": nonce, "received_at_ms": received_at_ms}),
            ),
            Self::Visibility { visible } => ("visibility", json!({"visible": visible})),
            Self::BrowserControlRequest {
                request_id,
                session_id,
                lease_id,
                operation,
                authorization,
                payload_json,
            } => (
                "browser_control_request",
                json!({"request_id": request_id, "session_id": session_id, "lease_id": lease_id, "operation": operation, "authorization": authorization, "payload_json": payload_json}),
            ),
            Self::BrowserControlResponse {
                request_id,
                result_json,
                error,
            } => (
                "browser_control_response",
                json!({"request_id": request_id, "result_json": result_json, "error": error}),
            ),
            Self::BrowserViewSubscribe {
                stream_id,
                session_id,
                lease_id,
                selected_tab_id,
                authorization,
                interval_ms,
                max_frame_bytes,
            } => (
                "browser_view_subscribe",
                json!({"stream_id": stream_id, "session_id": session_id, "lease_id": lease_id, "selected_tab_id": selected_tab_id, "authorization": authorization, "interval_ms": interval_ms, "max_frame_bytes": max_frame_bytes}),
            ),
            Self::BrowserViewCancel { stream_id, reason } => (
                "browser_view_cancel",
                json!({"stream_id": stream_id, "reason": reason}),
            ),
            Self::BrowserViewFrame {
                stream_id,
                sequence,
                session_id,
                selected_tab_id,
                lease_id,
                page_generation,
                captured_at_ms,
                width,
                height,
                encoding,
                data_base64,
            } => (
                "browser_view_frame",
                json!({"stream_id": stream_id, "sequence": sequence, "session_id": session_id, "selected_tab_id": selected_tab_id, "lease_id": lease_id, "page_generation": page_generation, "captured_at_ms": captured_at_ms, "width": width, "height": height, "encoding": encoding, "data_base64": data_base64}),
            ),
            Self::BrowserViewStatus {
                stream_id,
                state,
                retryable,
                message,
                last_frame_sequence,
            } => (
                "browser_view_status",
                json!({"stream_id": stream_id, "state": state, "retryable": retryable, "message": message, "last_frame_sequence": last_frame_sequence}),
            ),
            Self::Dispatch {
                dispatch_id,
                attempt,
                method,
                path,
                egress_label,
                source_application_id,
                affinity_client_id,
            } => (
                "dispatch",
                json!({"dispatch_id": dispatch_id, "attempt": attempt, "method": method, "path": path, "egress_label": egress_label, "source_application_id": source_application_id, "affinity_client_id": affinity_client_id}),
            ),
            Self::RequestDirectAssignment {
                dispatch_id,
                method,
                path,
                egress_label,
                source_application_id,
                affinity_client_id,
            } => (
                "request_direct_assignment",
                json!({"dispatch_id": dispatch_id, "method": method, "path": path, "egress_label": egress_label, "source_application_id": source_application_id, "affinity_client_id": affinity_client_id}),
            ),
            Self::AdvertiseDirectEndpoint { endpoint } => {
                ("advertise_direct_endpoint", json!({"endpoint": endpoint}))
            }
            Self::DispatchAssigned {
                dispatch_id,
                client_id,
                attempt,
                relay_token,
                at_least_once,
            } => (
                "dispatch_assigned",
                json!({"dispatch_id":dispatch_id,"client_id":client_id,"attempt":attempt,"relay_token":relay_token,"at_least_once":at_least_once}),
            ),
            Self::DirectAssignment {
                dispatch_id,
                client_id,
                encoded_grant,
                dial_role,
                relay_endpoint_host,
                relay_endpoint_port,
                candidates,
                turn_credentials,
            } => (
                "direct_assignment",
                json!({"dispatch_id":dispatch_id,"client_id":client_id,"encoded_grant":encoded_grant,"dial_role":dial_role,"relay_endpoint_host":relay_endpoint_host,"relay_endpoint_port":relay_endpoint_port,"candidates":candidates,"turn_credentials":turn_credentials}),
            ),
            Self::DirectAssignmentQueued {
                dispatch_id,
                client_id,
                expires_at_ms,
            } => (
                "direct_assignment_queued",
                json!({"dispatch_id":dispatch_id,"client_id":client_id,"expires_at_ms":expires_at_ms}),
            ),
            Self::DirectTurnRelayReady {
                dispatch_id,
                relay_endpoint,
            } => (
                "direct_turn_relay_ready",
                json!({"dispatch_id":dispatch_id,"relay_endpoint":relay_endpoint}),
            ),
            Self::DirectTunnelOpened { dispatch_id, path } => (
                "direct_tunnel_opened",
                json!({"dispatch_id": dispatch_id, "path": path}),
            ),
            Self::DirectTunnelClosed {
                dispatch_id,
                reason,
            } => (
                "direct_tunnel_closed",
                json!({"dispatch_id": dispatch_id, "reason": reason}),
            ),
            Self::ExecuteRequest {
                dispatch_id,
                relay_token,
                method,
                target,
                headers,
                body_base64,
                body_length,
                websocket,
                deadline_ms,
            } => (
                "execute_request",
                json!({"dispatch_id":dispatch_id,"relay_token":relay_token,"method":method,"target":target,"headers":headers,"body_base64":body_base64,"body_length":body_length,"websocket":websocket,"deadline_ms":deadline_ms}),
            ),
            Self::RequestBodyChunk {
                dispatch_id,
                sequence,
                data_base64,
            } => (
                "request_body_chunk",
                json!({"dispatch_id":dispatch_id,"sequence":sequence,"data_base64":data_base64}),
            ),
            Self::ResponseMetadata {
                dispatch_id,
                status,
                headers,
            } => (
                "response_metadata",
                json!({"dispatch_id":dispatch_id,"status":status,"headers":headers}),
            ),
            Self::OpenTcp {
                dispatch_id,
                relay_token,
                authority,
                deadline_ms,
            } => (
                "open_tcp",
                json!({"dispatch_id":dispatch_id,"relay_token":relay_token,"authority":authority,"deadline_ms":deadline_ms}),
            ),
            Self::OpenUdp {
                dispatch_id,
                relay_token,
                authority,
                deadline_ms,
            } => (
                "open_udp",
                json!({"dispatch_id":dispatch_id,"relay_token":relay_token,"authority":authority,"deadline_ms":deadline_ms}),
            ),
            Self::RawTcp {
                dispatch_id,
                operation,
            } => (
                "raw_tcp",
                json!({"dispatch_id":dispatch_id,"operation":operation}),
            ),
            Self::RawTcpOpened { dispatch_id } => {
                ("raw_tcp_opened", json!({"dispatch_id":dispatch_id}))
            }
            Self::UdpOpened { dispatch_id } => ("udp_opened", json!({"dispatch_id":dispatch_id})),
            Self::UdpDatagram {
                dispatch_id,
                direction,
                sequence,
                data_base64,
            } => (
                "udp_datagram",
                json!({"dispatch_id":dispatch_id,"direction":direction,"sequence":sequence,"data_base64":data_base64}),
            ),
            Self::StreamChunk {
                dispatch_id,
                direction,
                sequence,
                data_base64,
            } => (
                "stream_chunk",
                json!({"dispatch_id": dispatch_id, "direction": direction, "sequence": sequence, "data_base64": data_base64}),
            ),
            Self::WebSocketFrame { frame } => ("websocket_frame", json!(frame)),
            Self::StreamCredit {
                dispatch_id,
                direction,
                bytes,
            } => (
                "stream_credit",
                json!({"dispatch_id": dispatch_id, "direction": direction, "bytes": bytes}),
            ),
            Self::Complete {
                dispatch_id,
                status,
            } => (
                "complete",
                json!({"dispatch_id": dispatch_id, "status": status}),
            ),
            Self::Cancel {
                dispatch_id,
                reason,
            } => (
                "cancel",
                json!({"dispatch_id": dispatch_id, "reason": reason}),
            ),
            Self::Error {
                dispatch_id,
                code,
                message,
            } => (
                "error",
                json!({"dispatch_id": dispatch_id, "code": code, "message": message}),
            ),
        };
        serde_json::to_vec(&json!({"version": PROTOCOL_VERSION, "type": kind, "payload": payload}))
            .map_err(|e| RelayError::new(RelayErrorCode::InvalidMessage, e.to_string()))
    }

    /// Decodes an exact version-one JSON frame, enforcing a byte limit.
    pub fn decode(bytes: &[u8], max_frame_bytes: usize) -> Result<Self, RelayError> {
        if bytes.len() > max_frame_bytes {
            return Err(RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "frame exceeds configured maximum",
            ));
        }
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|_| RelayError::new(RelayErrorCode::MalformedFrame, "invalid JSON frame"))?;
        let object = value.as_object().ok_or_else(|| {
            RelayError::new(
                RelayErrorCode::MalformedFrame,
                "frame must be a JSON object",
            )
        })?;
        if object.len() != 3
            || !object.contains_key("version")
            || !object.contains_key("type")
            || !object.contains_key("payload")
        {
            return Err(RelayError::new(
                RelayErrorCode::MalformedFrame,
                "frame fields must be version, type, and payload",
            ));
        }
        let version = object["version"].as_u64().ok_or_else(|| {
            RelayError::new(RelayErrorCode::MalformedFrame, "version must be an integer")
        })?;
        if version != u64::from(PROTOCOL_VERSION) {
            return Err(RelayError::new(
                RelayErrorCode::UnsupportedVersion,
                format!("unsupported protocol version {version}"),
            ));
        }
        let kind = object["type"].as_str().ok_or_else(|| {
            RelayError::new(RelayErrorCode::MalformedFrame, "type must be a string")
        })?;
        let payload = object["payload"].clone();
        fn decode_payload<T: for<'de> Deserialize<'de>>(v: Value) -> Result<T, RelayError> {
            serde_json::from_value(v).map_err(|_| {
                RelayError::new(RelayErrorCode::InvalidMessage, "invalid message payload")
            })
        }
        match kind {
            "session" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    gateway_session: String,
                    sequence: u64,
                    message: Value,
                }
                let p: P = decode_payload(payload)?;
                if p.gateway_session.is_empty() {
                    return Err(RelayError::new(
                        RelayErrorCode::InvalidToken,
                        "gateway session is empty",
                    ));
                }
                let nested = serde_json::to_vec(&p.message).map_err(|_| {
                    RelayError::new(RelayErrorCode::InvalidMessage, "invalid session message")
                })?;
                let message = Self::decode(&nested, max_frame_bytes)?;
                if matches!(message, Self::Session { .. }) {
                    return Err(RelayError::new(
                        RelayErrorCode::InvalidMessage,
                        "nested gateway session frames are not allowed",
                    ));
                }
                Ok(Self::Session {
                    gateway_session: p.gateway_session,
                    sequence: p.sequence,
                    message: Box::new(message),
                })
            }
            "hello" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    client_kind: ClientKind,
                    capabilities: Capabilities,
                }
                let p: P = decode_payload(payload)?;
                if !p.capabilities.valid_for(p.client_kind) {
                    return Err(RelayError::new(
                        RelayErrorCode::CapabilityDenied,
                        "capabilities do not match client kind",
                    ));
                }
                Ok(Self::Hello {
                    client_kind: p.client_kind,
                    capabilities: p.capabilities,
                })
            }
            "enroll" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    enrollment_jwt: String,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::Enroll {
                    enrollment_jwt: p.enrollment_jwt,
                })
            }
            "enrollment_accepted" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    gateway_session: String,
                    expires_at_ms: u64,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::EnrollmentAccepted {
                    gateway_session: p.gateway_session,
                    expires_at_ms: p.expires_at_ms,
                })
            }
            "heartbeat" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    timestamp_ms: u64,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::Heartbeat {
                    timestamp_ms: p.timestamp_ms,
                })
            }
            "heartbeat_ack" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    acknowledged_at_ms: u64,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::HeartbeatAck {
                    acknowledged_at_ms: p.acknowledged_at_ms,
                })
            }
            "gateway_heartbeat" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    nonce: u64,
                    sent_at_ms: u64,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::GatewayHeartbeat {
                    nonce: p.nonce,
                    sent_at_ms: p.sent_at_ms,
                })
            }
            "gateway_heartbeat_ack" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    nonce: u64,
                    received_at_ms: u64,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::GatewayHeartbeatAck {
                    nonce: p.nonce,
                    received_at_ms: p.received_at_ms,
                })
            }
            "visibility" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    visible: bool,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::Visibility { visible: p.visible })
            }
            "browser_control_request" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    request_id: String,
                    session_id: String,
                    lease_id: String,
                    operation: String,
                    #[serde(default)]
                    authorization: Option<String>,
                    payload_json: String,
                }
                let p: P = decode_payload(payload)?;
                let valid_operation = matches!(
                    p.operation.as_str(),
                    "start"
                        | "create_session"
                        | "screenshot"
                        | "observe"
                        | "view"
                        | "windows"
                        | "navigate"
                        | "renew"
                        | "act"
                        | "end"
                        | "release"
                        | "close"
                        | "revoke"
                );
                let payload_valid = p.payload_json.len() <= 256 * 1024
                    && serde_json::from_str::<Value>(&p.payload_json).is_ok();
                if p.request_id.is_empty()
                    || p.request_id.len() > 128
                    || p.session_id.len() > 128
                    || (p.lease_id.is_empty()
                        && !matches!(
                            p.operation.as_str(),
                            "start"
                                | "create_session"
                                | "windows"
                                | "navigate"
                                | "close"
                                | "revoke"
                        ))
                    || p.lease_id.len() > 128
                    || !valid_operation
                    || p.authorization
                        .as_ref()
                        .is_some_and(|token| token.len() > 8192)
                    || !payload_valid
                    || (p.session_id.is_empty() && p.operation != "create_session")
                {
                    return Err(RelayError::new(
                        RelayErrorCode::InvalidMessage,
                        "browser control request fields are invalid",
                    ));
                }
                Ok(Self::BrowserControlRequest {
                    request_id: p.request_id,
                    session_id: p.session_id,
                    lease_id: p.lease_id,
                    operation: p.operation,
                    authorization: p.authorization,
                    payload_json: p.payload_json,
                })
            }
            "browser_control_response" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    request_id: String,
                    result_json: String,
                    #[serde(default)]
                    error: Option<String>,
                }
                let p: P = decode_payload(payload)?;
                if p.request_id.is_empty()
                    || p.request_id.len() > 128
                    || p.result_json.len() > 512 * 1024
                    || serde_json::from_str::<Value>(&p.result_json).is_err()
                    || p.error.as_ref().is_some_and(|error| error.len() > 1024)
                {
                    return Err(RelayError::new(
                        RelayErrorCode::InvalidMessage,
                        "browser control response fields are invalid",
                    ));
                }
                Ok(Self::BrowserControlResponse {
                    request_id: p.request_id,
                    result_json: p.result_json,
                    error: p.error,
                })
            }
            "browser_view_subscribe" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    stream_id: String,
                    session_id: String,
                    lease_id: String,
                    selected_tab_id: String,
                    authorization: String,
                    interval_ms: u64,
                    max_frame_bytes: u32,
                }
                let p: P = decode_payload(payload)?;
                if !valid_stream_id(&p.stream_id) {
                    return Err(invalid_browser_view_field("stream identifier"));
                }
                if p.session_id.is_empty() || p.session_id.len() > 128 {
                    return Err(invalid_browser_view_field("session identifier"));
                }
                if p.lease_id.is_empty() || p.lease_id.len() > 128 {
                    return Err(invalid_browser_view_field("lease identifier"));
                }
                if p.selected_tab_id.is_empty() {
                    return Err(invalid_browser_view_field(
                        "subscription selected tab identifier is missing",
                    ));
                }
                if p.selected_tab_id.len() > 256 {
                    return Err(invalid_browser_view_field(
                        "subscription selected tab identifier is too long",
                    ));
                }
                if p.authorization.is_empty() || p.authorization.len() > 8192 {
                    return Err(invalid_browser_view_field("authorization"));
                }
                if !(500..=2000).contains(&p.interval_ms) {
                    return Err(invalid_browser_view_field("interval"));
                }
                if !(1..=448 * 1024).contains(&p.max_frame_bytes) {
                    return Err(invalid_browser_view_field("maximum frame size"));
                }
                Ok(Self::BrowserViewSubscribe {
                    stream_id: p.stream_id,
                    session_id: p.session_id,
                    lease_id: p.lease_id,
                    selected_tab_id: p.selected_tab_id,
                    authorization: p.authorization,
                    interval_ms: p.interval_ms,
                    max_frame_bytes: p.max_frame_bytes,
                })
            }
            "browser_view_cancel" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    stream_id: String,
                    #[serde(default)]
                    reason: Option<String>,
                }
                let p: P = decode_payload(payload)?;
                if !valid_stream_id(&p.stream_id) {
                    return Err(invalid_browser_view_field("stream identifier"));
                }
                if p.reason.as_ref().is_some_and(|reason| reason.len() > 256) {
                    return Err(invalid_browser_view_field("cancellation reason"));
                }
                Ok(Self::BrowserViewCancel {
                    stream_id: p.stream_id,
                    reason: p.reason,
                })
            }
            "browser_view_frame" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    stream_id: String,
                    sequence: u64,
                    session_id: String,
                    selected_tab_id: String,
                    lease_id: String,
                    page_generation: u64,
                    captured_at_ms: u64,
                    width: u32,
                    height: u32,
                    encoding: String,
                    data_base64: String,
                }
                let p: P = decode_payload(payload)?;
                if !valid_stream_id(&p.stream_id) {
                    return Err(invalid_browser_view_field("stream identifier"));
                }
                if p.sequence == 0 {
                    return Err(invalid_browser_view_field("frame sequence"));
                }
                if p.session_id.is_empty() || p.session_id.len() > 128 {
                    return Err(invalid_browser_view_field("session identifier"));
                }
                if p.selected_tab_id.is_empty() || p.selected_tab_id.len() > 256 {
                    return Err(invalid_browser_view_field("frame selected tab identifier"));
                }
                if p.lease_id.is_empty() || p.lease_id.len() > 128 {
                    return Err(invalid_browser_view_field("lease identifier"));
                }
                if p.page_generation == 0 {
                    return Err(invalid_browser_view_field("page generation"));
                }
                if !(1..=8192).contains(&p.width) || !(1..=8192).contains(&p.height) {
                    return Err(invalid_browser_view_field("dimensions"));
                }
                if !matches!(
                    p.encoding.as_str(),
                    "image/png" | "image/jpeg" | "image/webp"
                ) {
                    return Err(invalid_browser_view_field("image encoding"));
                }
                if p.data_base64.is_empty()
                    || p.data_base64.len() > 448 * 1024
                    || STANDARD.decode(&p.data_base64).is_err()
                {
                    return Err(invalid_browser_view_field("image payload"));
                }
                Ok(Self::BrowserViewFrame {
                    stream_id: p.stream_id,
                    sequence: p.sequence,
                    session_id: p.session_id,
                    selected_tab_id: p.selected_tab_id,
                    lease_id: p.lease_id,
                    page_generation: p.page_generation,
                    captured_at_ms: p.captured_at_ms,
                    width: p.width,
                    height: p.height,
                    encoding: p.encoding,
                    data_base64: p.data_base64,
                })
            }
            "browser_view_status" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    stream_id: String,
                    state: String,
                    retryable: bool,
                    message: String,
                    last_frame_sequence: u64,
                }
                let p: P = decode_payload(payload)?;
                if !valid_stream_id(&p.stream_id) {
                    return Err(invalid_browser_view_field("stream identifier"));
                }
                if !matches!(
                    p.state.as_str(),
                    "starting" | "reconnecting" | "rate_limited" | "lease_ended" | "error"
                ) {
                    return Err(invalid_browser_view_field("status"));
                }
                if p.message.len() > 256 {
                    return Err(invalid_browser_view_field("status message"));
                }
                Ok(Self::BrowserViewStatus {
                    stream_id: p.stream_id,
                    state: p.state,
                    retryable: p.retryable,
                    message: p.message,
                    last_frame_sequence: p.last_frame_sequence,
                })
            }
            "dispatch" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    attempt: u32,
                    method: String,
                    path: String,
                    egress_label: String,
                    #[serde(default)]
                    source_application_id: Option<String>,
                    #[serde(default)]
                    affinity_client_id: Option<String>,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::Dispatch {
                    dispatch_id: p.dispatch_id,
                    attempt: p.attempt,
                    method: p.method,
                    path: p.path,
                    egress_label: p.egress_label,
                    source_application_id: p.source_application_id,
                    affinity_client_id: p.affinity_client_id,
                })
            }
            "dispatch_assigned" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    client_id: String,
                    attempt: u32,
                    relay_token: String,
                    at_least_once: bool,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::DispatchAssigned {
                    dispatch_id: p.dispatch_id,
                    client_id: p.client_id,
                    attempt: p.attempt,
                    relay_token: p.relay_token,
                    at_least_once: p.at_least_once,
                })
            }
            "request_direct_assignment" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    method: String,
                    path: String,
                    egress_label: String,
                    #[serde(default)]
                    source_application_id: Option<String>,
                    #[serde(default)]
                    affinity_client_id: Option<String>,
                }
                let p: P = decode_payload(payload)?;
                if p.dispatch_id.is_empty()
                    || p.method.is_empty()
                    || p.path.is_empty()
                    || p.egress_label.is_empty()
                {
                    return Err(RelayError::new(
                        RelayErrorCode::InvalidMessage,
                        "direct assignment request fields are required",
                    ));
                }
                Ok(Self::RequestDirectAssignment {
                    dispatch_id: p.dispatch_id,
                    method: p.method,
                    path: p.path,
                    egress_label: p.egress_label,
                    source_application_id: p.source_application_id,
                    affinity_client_id: p.affinity_client_id,
                })
            }
            "advertise_direct_endpoint" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    endpoint: DirectPeerEndpoint,
                }
                let p: P = decode_payload(payload)?;
                p.endpoint.validate()?;
                Ok(Self::AdvertiseDirectEndpoint {
                    endpoint: p.endpoint,
                })
            }
            "direct_assignment" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    client_id: String,
                    encoded_grant: String,
                    #[serde(default = "default_direct_dial_role")]
                    dial_role: DirectDialRole,
                    relay_endpoint_host: String,
                    relay_endpoint_port: u16,
                    #[serde(default)]
                    candidates: Vec<DirectPathCandidate>,
                    #[serde(default)]
                    turn_credentials: Option<TurnRestCredentials>,
                }
                let p: P = decode_payload(payload)?;
                validate_direct_endpoint(&p.relay_endpoint_host, p.relay_endpoint_port)?;
                if p.candidates.len() > 32
                    || p.candidates
                        .iter()
                        .any(|candidate| candidate.validate().is_err())
                {
                    return Err(RelayError::new(
                        RelayErrorCode::InvalidMessage,
                        "direct assignment candidates are invalid",
                    ));
                }
                if let Some(credentials) = &p.turn_credentials {
                    credentials.validate(0)?;
                }
                if p.dispatch_id.is_empty() || p.client_id.is_empty() || p.encoded_grant.is_empty()
                {
                    return Err(RelayError::new(
                        RelayErrorCode::InvalidMessage,
                        "direct assignment fields are required",
                    ));
                }
                Ok(Self::DirectAssignment {
                    dispatch_id: p.dispatch_id,
                    client_id: p.client_id,
                    encoded_grant: p.encoded_grant,
                    dial_role: p.dial_role,
                    relay_endpoint_host: p.relay_endpoint_host,
                    relay_endpoint_port: p.relay_endpoint_port,
                    candidates: p.candidates,
                    turn_credentials: p.turn_credentials,
                })
            }
            "direct_assignment_queued" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    client_id: String,
                    expires_at_ms: u64,
                }
                let p: P = decode_payload(payload)?;
                if p.dispatch_id.is_empty() || p.client_id.is_empty() || p.expires_at_ms == 0 {
                    return Err(RelayError::new(
                        RelayErrorCode::InvalidMessage,
                        "queued direct assignment fields are required",
                    ));
                }
                Ok(Self::DirectAssignmentQueued {
                    dispatch_id: p.dispatch_id,
                    client_id: p.client_id,
                    expires_at_ms: p.expires_at_ms,
                })
            }
            "direct_turn_relay_ready" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    relay_endpoint: DirectPeerEndpoint,
                }
                let p: P = decode_payload(payload)?;
                if p.dispatch_id.is_empty() {
                    return Err(RelayError::new(
                        RelayErrorCode::InvalidMessage,
                        "direct TURN relay dispatch identifier is required",
                    ));
                }
                p.relay_endpoint.validate()?;
                Ok(Self::DirectTurnRelayReady {
                    dispatch_id: p.dispatch_id,
                    relay_endpoint: p.relay_endpoint,
                })
            }
            "direct_tunnel_opened" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    #[serde(default)]
                    path: Option<DirectCandidateKind>,
                }
                let p: P = decode_payload(payload)?;
                if p.dispatch_id.is_empty() {
                    return Err(RelayError::new(
                        RelayErrorCode::InvalidMessage,
                        "direct tunnel dispatch identifier is required",
                    ));
                }
                Ok(Self::DirectTunnelOpened {
                    dispatch_id: p.dispatch_id,
                    path: p.path,
                })
            }
            "direct_tunnel_closed" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    #[serde(default)]
                    reason: Option<String>,
                }
                let p: P = decode_payload(payload)?;
                if p.dispatch_id.is_empty()
                    || p.reason.as_ref().is_some_and(|reason| reason.len() > 256)
                {
                    return Err(RelayError::new(
                        RelayErrorCode::InvalidMessage,
                        "direct tunnel close fields are invalid",
                    ));
                }
                Ok(Self::DirectTunnelClosed {
                    dispatch_id: p.dispatch_id,
                    reason: p.reason,
                })
            }
            "execute_request" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    relay_token: String,
                    method: String,
                    target: String,
                    headers: Vec<(String, String)>,
                    body_base64: String,
                    #[serde(default)]
                    body_length: Option<u64>,
                    websocket: bool,
                    deadline_ms: u64,
                }
                let p: P = decode_payload(payload)?;
                STANDARD.decode(&p.body_base64).map_err(|_| {
                    RelayError::new(RelayErrorCode::InvalidMessage, "request body is not base64")
                })?;
                Ok(Self::ExecuteRequest {
                    dispatch_id: p.dispatch_id,
                    relay_token: p.relay_token,
                    method: p.method,
                    target: p.target,
                    headers: p.headers,
                    body_base64: p.body_base64,
                    body_length: p.body_length,
                    websocket: p.websocket,
                    deadline_ms: p.deadline_ms,
                })
            }
            "request_body_chunk" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    sequence: u64,
                    data_base64: String,
                }
                let p: P = decode_payload(payload)?;
                let bytes = STANDARD.decode(&p.data_base64).map_err(|_| {
                    RelayError::new(
                        RelayErrorCode::InvalidMessage,
                        "request body chunk is not base64",
                    )
                })?;
                if p.dispatch_id.is_empty()
                    || bytes.is_empty()
                    || bytes.len() > MAX_HTTP_BODY_CHUNK_BYTES
                {
                    return Err(RelayError::new(
                        RelayErrorCode::InvalidMessage,
                        "request body chunk fields are invalid",
                    ));
                }
                Ok(Self::RequestBodyChunk {
                    dispatch_id: p.dispatch_id,
                    sequence: p.sequence,
                    data_base64: p.data_base64,
                })
            }
            "response_metadata" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    status: u16,
                    headers: Vec<(String, String)>,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::ResponseMetadata {
                    dispatch_id: p.dispatch_id,
                    status: p.status,
                    headers: p.headers,
                })
            }
            "open_tcp" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    relay_token: String,
                    authority: String,
                    deadline_ms: u64,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::OpenTcp {
                    dispatch_id: p.dispatch_id,
                    relay_token: p.relay_token,
                    authority: p.authority,
                    deadline_ms: p.deadline_ms,
                })
            }
            "open_udp" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    relay_token: String,
                    authority: String,
                    deadline_ms: u64,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::OpenUdp {
                    dispatch_id: p.dispatch_id,
                    relay_token: p.relay_token,
                    authority: p.authority,
                    deadline_ms: p.deadline_ms,
                })
            }
            "raw_tcp" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    operation: RawTcpOperation,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::RawTcp {
                    dispatch_id: p.dispatch_id,
                    operation: p.operation,
                })
            }
            "raw_tcp_opened" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::RawTcpOpened {
                    dispatch_id: p.dispatch_id,
                })
            }
            "udp_opened" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::UdpOpened {
                    dispatch_id: p.dispatch_id,
                })
            }
            "udp_datagram" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    direction: StreamDirection,
                    sequence: u64,
                    data_base64: String,
                }
                let p: P = decode_payload(payload)?;
                let bytes = STANDARD.decode(&p.data_base64).map_err(|_| {
                    RelayError::new(RelayErrorCode::InvalidMessage, "UDP datagram is not base64")
                })?;
                if bytes.len() > MAX_UDP_DATAGRAM_BYTES {
                    return Err(RelayError::new(
                        RelayErrorCode::FrameTooLarge,
                        "UDP datagram exceeds maximum payload",
                    ));
                }
                Ok(Self::UdpDatagram {
                    dispatch_id: p.dispatch_id,
                    direction: p.direction,
                    sequence: p.sequence,
                    data_base64: p.data_base64,
                })
            }
            "stream_chunk" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    direction: StreamDirection,
                    sequence: u64,
                    data_base64: String,
                }
                let p: P = decode_payload(payload)?;
                STANDARD.decode(&p.data_base64).map_err(|_| {
                    RelayError::new(RelayErrorCode::InvalidMessage, "stream chunk is not base64")
                })?;
                Ok(Self::StreamChunk {
                    dispatch_id: p.dispatch_id,
                    direction: p.direction,
                    sequence: p.sequence,
                    data_base64: p.data_base64,
                })
            }
            "stream_credit" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    direction: StreamDirection,
                    bytes: u64,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::StreamCredit {
                    dispatch_id: p.dispatch_id,
                    direction: p.direction,
                    bytes: p.bytes,
                })
            }
            "websocket_frame" => {
                let frame: WebSocketFrame = decode_payload(payload)?;
                // The enclosing wire frame limit bounds this payload too, while retaining a
                // separate decoded-byte check for callers that choose a smaller cap.
                frame.validate(max_frame_bytes)?;
                Ok(Self::WebSocketFrame { frame })
            }
            "complete" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    status: Option<u16>,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::Complete {
                    dispatch_id: p.dispatch_id,
                    status: p.status,
                })
            }
            "cancel" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: String,
                    reason: Option<String>,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::Cancel {
                    dispatch_id: p.dispatch_id,
                    reason: p.reason,
                })
            }
            "error" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct P {
                    dispatch_id: Option<String>,
                    code: RelayErrorCode,
                    message: String,
                }
                let p: P = decode_payload(payload)?;
                Ok(Self::Error {
                    dispatch_id: p.dispatch_id,
                    code: p.code,
                    message: p.message,
                })
            }
            _ => Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "unknown message type",
            )),
        }
    }
}

fn validate_direct_endpoint(host: &str, port: u16) -> Result<(), RelayError> {
    if port == 0 || host.is_empty() || host.len() > 253 || host == "localhost" {
        return Err(RelayError::new(
            RelayErrorCode::InvalidMessage,
            "direct endpoint is invalid",
        ));
    }
    if let Ok(address) = host.parse::<std::net::IpAddr>() {
        if address.is_unspecified() || address.is_loopback() || address.is_multicast() {
            return Err(RelayError::new(
                RelayErrorCode::PolicyDenied,
                "direct endpoint address is not routable",
            ));
        }
        return Ok(());
    }
    if host
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.'))
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains("..")
    {
        Ok(())
    } else {
        Err(RelayError::new(
            RelayErrorCode::InvalidMessage,
            "direct endpoint hostname is invalid",
        ))
    }
}

fn valid_stream_id(stream_id: &str) -> bool {
    !stream_id.is_empty()
        && stream_id.len() <= 128
        && stream_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn invalid_browser_view_field(field: &'static str) -> RelayError {
    RelayError::new(
        RelayErrorCode::InvalidMessage,
        format!("browser view stream {field} is invalid"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_message_json_round_trips() {
        let messages = [
            RelayMessage::Hello {
                client_kind: ClientKind::Web,
                capabilities: Capabilities {
                    web_http: true,
                    ..Capabilities::default()
                },
            },
            RelayMessage::Enroll {
                enrollment_jwt: "header.payload.signature".into(),
            },
            RelayMessage::EnrollmentAccepted {
                gateway_session: "opaque-session".into(),
                expires_at_ms: 1000,
            },
            RelayMessage::Heartbeat { timestamp_ms: 42 }.authenticated("opaque-session", 0),
            RelayMessage::Heartbeat { timestamp_ms: 42 },
            RelayMessage::Visibility { visible: true },
            RelayMessage::BrowserControlRequest {
                request_id: "req-1".into(),
                session_id: "session-1".into(),
                lease_id: "lease-1".into(),
                operation: "observe".into(),
                authorization: Some("lease-capability".into()),
                payload_json: "{}".into(),
            },
            RelayMessage::BrowserControlRequest {
                request_id: "req-view".into(),
                session_id: "session-1".into(),
                lease_id: "lease-1".into(),
                operation: "view".into(),
                authorization: Some("lease-capability".into()),
                payload_json: "{}".into(),
            },
            RelayMessage::BrowserControlRequest {
                request_id: "req-create".into(),
                session_id: String::new(),
                lease_id: String::new(),
                operation: "create_session".into(),
                authorization: None,
                payload_json: "{}".into(),
            },
            RelayMessage::BrowserControlRequest {
                request_id: "req-windows".into(),
                session_id: "session-1".into(),
                lease_id: String::new(),
                operation: "windows".into(),
                authorization: None,
                payload_json: "{}".into(),
            },
            RelayMessage::BrowserControlResponse {
                request_id: "req-1".into(),
                result_json: "{\"ok\":true}".into(),
                error: None,
            },
            RelayMessage::BrowserViewSubscribe {
                stream_id: "stream-1".into(),
                session_id: "session-1".into(),
                lease_id: "lease-1".into(),
                selected_tab_id: "tab-1".into(),
                authorization: "lease-capability".into(),
                interval_ms: 1000,
                max_frame_bytes: 448 * 1024,
            },
            RelayMessage::BrowserViewCancel {
                stream_id: "stream-1".into(),
                reason: Some("viewer disconnected".into()),
            },
            RelayMessage::BrowserViewFrame {
                stream_id: "stream-1".into(),
                sequence: 1,
                session_id: "session-1".into(),
                selected_tab_id: "tab-1".into(),
                lease_id: "lease-1".into(),
                page_generation: 2,
                captured_at_ms: 42,
                width: 1,
                height: 1,
                encoding: "image/png".into(),
                data_base64: "AQ==".into(),
            },
            RelayMessage::BrowserViewStatus {
                stream_id: "stream-1".into(),
                state: "reconnecting".into(),
                retryable: true,
                message: "frame unavailable".into(),
                last_frame_sequence: 1,
            },
            RelayMessage::Dispatch {
                dispatch_id: "d".into(),
                attempt: 1,
                method: "GET".into(),
                path: "/items".into(),
                egress_label: "api".into(),
                source_application_id: Some("com.google.Chrome".into()),
                affinity_client_id: None,
            },
            RelayMessage::RequestDirectAssignment {
                dispatch_id: "direct-d".into(),
                method: "CONNECT".into(),
                path: "example.com:443".into(),
                egress_label: "mobile".into(),
                source_application_id: Some("com.google.Chrome".into()),
                affinity_client_id: Some("device-1".into()),
            },
            RelayMessage::DirectAssignment {
                dispatch_id: "d".into(),
                client_id: "device-1".into(),
                encoded_grant: "signed-grant".into(),
                dial_role: DirectDialRole::AgentDialsRelay,
                relay_endpoint_host: "relay.example.test".into(),
                relay_endpoint_port: 4433,
                candidates: Vec::new(),
                turn_credentials: None,
            },
            RelayMessage::DirectAssignmentQueued {
                dispatch_id: "d".into(),
                client_id: "device-1".into(),
                expires_at_ms: 1_000,
            },
            RelayMessage::DirectTurnRelayReady {
                dispatch_id: "d".into(),
                relay_endpoint: DirectPeerEndpoint {
                    host: "192.0.2.1".into(),
                    port: 49999,
                },
            },
            RelayMessage::DirectTunnelOpened {
                dispatch_id: "d".into(),
                path: None,
            },
            RelayMessage::DirectTunnelClosed {
                dispatch_id: "d".into(),
                reason: Some("peer_connection_lost".into()),
            },
            RelayMessage::ExecuteRequest {
                dispatch_id: "d".into(),
                relay_token: "token".into(),
                method: "POST".into(),
                target: "https://target.example/items".into(),
                headers: vec![("x-test".into(), "one".into())],
                body_base64: "aGVsbG8=".into(),
                body_length: None,
                websocket: false,
                deadline_ms: 1000,
            },
            RelayMessage::ResponseMetadata {
                dispatch_id: "d".into(),
                status: 201,
                headers: vec![("content-type".into(), "text/plain".into())],
            },
            RelayMessage::OpenTcp {
                dispatch_id: "tcp".into(),
                relay_token: "token".into(),
                authority: "target.example:443".into(),
                deadline_ms: 1000,
            },
            RelayMessage::OpenUdp {
                dispatch_id: "udp".into(),
                relay_token: "token".into(),
                authority: "target.example:443".into(),
                deadline_ms: 1000,
            },
            RelayMessage::RawTcpOpened {
                dispatch_id: "tcp".into(),
            },
            RelayMessage::UdpOpened {
                dispatch_id: "udp".into(),
            },
            RelayMessage::UdpDatagram {
                dispatch_id: "udp".into(),
                direction: StreamDirection::Request,
                sequence: 0,
                data_base64: "aGVsbG8=".into(),
            },
            RelayMessage::StreamChunk {
                dispatch_id: "d".into(),
                direction: StreamDirection::Request,
                sequence: 0,
                data_base64: "aGVsbG8=".into(),
            },
            RelayMessage::StreamCredit {
                dispatch_id: "d".into(),
                direction: StreamDirection::Response,
                bytes: 1024,
            },
            RelayMessage::WebSocketFrame {
                frame: WebSocketFrame {
                    dispatch_id: "ws".into(),
                    direction: WebSocketDirection::Response,
                    sequence: 0,
                    opcode: WebSocketOpcode::Binary,
                    payload_base64: "aGVsbG8=".into(),
                    close_code: None,
                    close_reason: None,
                    terminal: false,
                },
            },
            RelayMessage::Complete {
                dispatch_id: "d".into(),
                status: Some(200),
            },
            RelayMessage::Cancel {
                dispatch_id: "d".into(),
                reason: Some("caller left".into()),
            },
            RelayMessage::Error {
                dispatch_id: Some("d".into()),
                code: RelayErrorCode::PolicyDenied,
                message: "method is not allowed".into(),
            },
        ];
        for message in messages {
            assert_eq!(
                RelayMessage::decode(&message.encode().unwrap(), DEFAULT_MAX_FRAME_BYTES).unwrap(),
                message
            );
        }
    }

    #[test]
    fn browser_view_messages_reject_invalid_bounds_and_payloads() {
        let invalid_subscribe = serde_json::json!({
            "version": PROTOCOL_VERSION,
            "type": "browser_view_subscribe",
            "payload": {
                "stream_id": "stream-1",
                "session_id": "session-1",
                "lease_id": "lease-1",
                "selected_tab_id": "tab-1",
                "authorization": "capability",
                "interval_ms": 100,
                "max_frame_bytes": 448 * 1024
            }
        });
        assert!(
            RelayMessage::decode(&serde_json::to_vec(&invalid_subscribe).unwrap(), 1024).is_err()
        );

        let invalid_frame = serde_json::json!({
            "version": PROTOCOL_VERSION,
            "type": "browser_view_frame",
            "payload": {
                "stream_id": "stream-1",
                "sequence": 1,
                "session_id": "session-1",
                "selected_tab_id": "tab-1",
                "lease_id": "lease-1",
                "page_generation": 1,
                "captured_at_ms": 42,
                "width": 1,
                "height": 1,
                "encoding": "image/png",
                "data_base64": "not base64!"
            }
        });
        assert!(RelayMessage::decode(&serde_json::to_vec(&invalid_frame).unwrap(), 1024).is_err());
    }
    #[test]
    fn rejects_bad_versions_and_frames() {
        assert_eq!(
            RelayMessage::decode(
                br#"{"version":2,"type":"heartbeat","payload":{"timestamp_ms":1}}"#,
                100
            )
            .unwrap_err()
            .code,
            RelayErrorCode::UnsupportedVersion
        );
        assert_eq!(
            RelayMessage::decode(b"nope", 100).unwrap_err().code,
            RelayErrorCode::MalformedFrame
        );
        assert_eq!(
            RelayMessage::decode(&[0; 3], 2).unwrap_err().code,
            RelayErrorCode::FrameTooLarge
        );
        assert_eq!(
            RelayMessage::decode(
                br#"{"version":1,"type":"stream_chunk","payload":{"dispatch_id":"d","direction":"request","sequence":0,"data_base64":"not base64"}}"#,
                DEFAULT_MAX_FRAME_BYTES,
            )
            .unwrap_err()
            .code,
            RelayErrorCode::InvalidMessage,
        );
    }

    #[test]
    fn rejects_udp_datagrams_larger_than_the_shared_datagram_limit() {
        let payload = STANDARD.encode(vec![0_u8; MAX_UDP_DATAGRAM_BYTES + 1]);
        let frame = json!({
            "version": PROTOCOL_VERSION,
            "type": "udp_datagram",
            "payload": {
                "dispatch_id": "udp",
                "direction": "request",
                "sequence": 0,
                "data_base64": payload,
            }
        });
        let error = RelayMessage::decode(
            serde_json::to_vec(&frame).unwrap().as_slice(),
            DEFAULT_MAX_FRAME_BYTES,
        )
        .unwrap_err();
        assert_eq!(error.code, RelayErrorCode::FrameTooLarge);
    }

    #[test]
    fn packet_tunnel_frames_accept_only_bounded_ip_packets() {
        let ipv4 = PacketTunnelFrame {
            tunnel_id: "tunnel-a".into(),
            sequence: 7,
            packet_base64: STANDARD.encode([0x45, 0, 0, 20]),
        };
        let ipv6 = PacketTunnelFrame {
            tunnel_id: "tunnel-b".into(),
            sequence: 8,
            packet_base64: STANDARD.encode([0x60, 0, 0, 0]),
        };
        assert!(ipv4.validate(1_280).is_ok());
        assert!(ipv6.validate(1_280).is_ok());

        let malformed = PacketTunnelFrame {
            tunnel_id: "tunnel-c".into(),
            sequence: 9,
            packet_base64: STANDARD.encode([0x20, 0, 0, 0]),
        };
        assert_eq!(
            malformed.validate(1_280).unwrap_err().code,
            RelayErrorCode::InvalidMessage
        );

        let oversized = PacketTunnelFrame {
            tunnel_id: "tunnel-d".into(),
            sequence: 10,
            packet_base64: STANDARD.encode(vec![0x45; 1_281]),
        };
        assert_eq!(
            oversized.validate(1_280).unwrap_err().code,
            RelayErrorCode::InvalidMessage
        );
    }

    #[test]
    fn session_frames_require_one_non_session_message() {
        let nested = RelayMessage::Heartbeat { timestamp_ms: 42 }
            .authenticated("session-a", 0)
            .authenticated("session-b", 1);
        let error = nested
            .encode()
            .expect_err("nested sessions must be rejected");
        assert_eq!(error.code, RelayErrorCode::InvalidMessage);
        let error = RelayMessage::decode(
            br#"{"version":1,"type":"session","payload":{"gateway_session":"","sequence":0,"message":{"version":1,"type":"heartbeat","payload":{"timestamp_ms":42}}}}"#,
            DEFAULT_MAX_FRAME_BYTES,
        )
        .expect_err("empty sessions must be rejected");
        assert_eq!(error.code, RelayErrorCode::InvalidToken);
    }
}
