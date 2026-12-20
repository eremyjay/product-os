//! Phase 04 proxy transport and fail-closed coverage.

use std::sync::{Arc, Mutex};

use product_os_relay::protocol::{
    Capabilities, ClientKind, WebSocketDirection, WebSocketFrame, WebSocketOpcode,
};
use product_os_relay::proxy::{
    ByteStream, ByteStreamOutboundTransport, OutboundRequest, OutboundResponse, OutboundRoute,
    RelayOutbound, RelayRouteConfig, RequestOutboundTransport, WebSocketOutboundTransport,
    WebSocketStream,
};
use product_os_relay::registry::{
    ClientEnrollment, ConsentStatus, EgressMetadata, LiveClientRegistry, RelayScope,
};
use product_os_relay::routing::{RelayRouter, StreamLimits};
use product_os_relay::token::{RelayTokenClaims, RelayTokenIssuer};
use product_os_relay::{RelayError, RelayErrorCode};

struct Issuer;
impl RelayTokenIssuer for Issuer {
    fn issue(&self, claims: &RelayTokenClaims) -> Result<String, RelayError> {
        Ok(claims.dispatch_id.clone())
    }
}
struct Requests(Mutex<Vec<OutboundRequest>>);
impl RequestOutboundTransport for Requests {
    fn dispatch_request(
        &self,
        _assignment: &product_os_relay::routing::DispatchAssignment,
        request: OutboundRequest,
    ) -> Result<OutboundResponse, RelayError> {
        self.0.lock().unwrap().push(request);
        Ok(OutboundResponse {
            status: 204,
            headers: vec![],
            body: vec![],
        })
    }
}
struct Stream(Vec<u8>);
impl ByteStream for Stream {
    fn write(&mut self, bytes: &[u8]) -> Result<(), RelayError> {
        self.0.extend_from_slice(bytes);
        Ok(())
    }
    fn read(&mut self, _maximum: usize) -> Result<Vec<u8>, RelayError> {
        Ok(std::mem::take(&mut self.0))
    }
    fn close(&mut self) -> Result<(), RelayError> {
        Ok(())
    }
}
struct Streams;
impl ByteStreamOutboundTransport for Streams {
    fn open_stream(
        &self,
        _assignment: &product_os_relay::routing::DispatchAssignment,
        _authority: &str,
    ) -> Result<Box<dyn ByteStream>, RelayError> {
        Ok(Box::new(Stream(Vec::new())))
    }
}
struct WebSockets;
struct Socket;
impl WebSocketStream for Socket {
    fn send(&mut self, frame: WebSocketFrame) -> Result<(), RelayError> {
        frame.validate(1024)
    }
    fn receive(&mut self) -> Result<Option<WebSocketFrame>, RelayError> {
        Ok(None)
    }
    fn close(&mut self, _reason: Option<String>) -> Result<(), RelayError> {
        Ok(())
    }
}
impl WebSocketOutboundTransport for WebSockets {
    fn open_websocket(
        &self,
        _assignment: &product_os_relay::routing::DispatchAssignment,
        _request: OutboundRequest,
    ) -> Result<Box<dyn WebSocketStream>, RelayError> {
        Ok(Box::new(Socket))
    }
}

fn scope() -> RelayScope {
    RelayScope::new("tenant", Some("run".into()))
}
fn setup() -> (RelayRouter, Requests, Streams, OutboundRoute) {
    let registry = LiveClientRegistry::default();
    registry
        .enroll(
            ClientEnrollment {
                scope: scope(),
                client_id: "native".into(),
                client_kind: ClientKind::Native,
                capabilities: Capabilities {
                    native_http: true,
                    native_tcp: true,
                    native_websocket: true,
                    ..Capabilities::default()
                },
                consent: ConsentStatus::Granted,
                capacity: 3,
                egress: EgressMetadata {
                    country: None,
                    region: None,
                    asn: None,
                    network_group: None,
                },
            },
            0,
        )
        .unwrap();
    let router = RelayRouter::new(
        registry,
        Arc::new(Issuer),
        "issuer",
        "aud",
        StreamLimits::default(),
    );
    let route = OutboundRoute::RelayRequired(RelayRouteConfig {
        scope: scope(),
        required_capabilities: vec!["native_http".into()],
        egress_labels: vec!["controlled".into()],
        affinity_client_id: None,
    });
    (router, Requests(Mutex::new(Vec::new())), Streams, route)
}

#[test]
fn request_and_connect_use_only_gateway_transports_and_preserve_middleware_output() {
    let (router, requests, streams, route) = setup();
    let outbound = RelayOutbound::new(&router, &requests, &streams);
    let response = outbound
        .request(
            &route,
            "http".into(),
            OutboundRequest {
                method: "PATCH".into(),
                target: "https://target.example/api".into(),
                headers: vec![("x-middleware".into(), "kept".into())],
                body: b"changed".to_vec(),
                egress_label: "controlled".into(),
                websocket: false,
                origin: None,
            },
            1,
        )
        .unwrap();
    assert_eq!(response.status, 204);
    assert_eq!(requests.0.lock().unwrap()[0].headers[0].1, "kept");
    let stream = outbound
        .stream(&route, "tcp".into(), "target.example:443", "controlled", 2)
        .err()
        .expect("HTTP-only route should deny raw TCP");
    // The HTTP-only capability requirement prevents an accidental CONNECT fallback.
    assert_eq!(stream.code, RelayErrorCode::CapabilityDenied);
    let tcp_route = OutboundRoute::RelayRequired(RelayRouteConfig {
        scope: scope(),
        required_capabilities: vec!["native_tcp".into()],
        egress_labels: vec!["controlled".into()],
        affinity_client_id: None,
    });
    let mut tcp = outbound
        .stream(
            &tcp_route,
            "tcp-ok".into(),
            "target.example:443",
            "controlled",
            3,
        )
        .unwrap();
    tcp.write(b"bytes").unwrap();
    assert_eq!(tcp.read(32).unwrap(), b"bytes");
}

#[test]
fn relay_required_never_falls_back_to_direct_egress() {
    let (router, requests, streams, route) = setup();
    let outbound = RelayOutbound::new(&router, &requests, &streams);
    let err = outbound
        .request(
            &route,
            "denied".into(),
            OutboundRequest {
                method: "GET".into(),
                target: "https://target.example".into(),
                headers: vec![],
                body: vec![],
                egress_label: "other".into(),
                websocket: false,
                origin: None,
            },
            1,
        )
        .unwrap_err();
    assert_eq!(err.code, RelayErrorCode::PolicyDenied);
}

#[test]
fn websocket_requires_its_own_capability_and_persistent_transport() {
    let (router, requests, streams, _) = setup();
    let route = OutboundRoute::RelayRequired(RelayRouteConfig {
        scope: scope(),
        required_capabilities: vec!["native_websocket".into()],
        egress_labels: vec!["controlled".into()],
        affinity_client_id: None,
    });
    let outbound =
        RelayOutbound::new(&router, &requests, &streams).with_websocket_transport(&WebSockets);
    let mut socket = outbound
        .websocket(
            &route,
            "ws".into(),
            OutboundRequest {
                method: "GET".into(),
                target: "wss://target.example/socket".into(),
                headers: vec![],
                body: vec![],
                egress_label: "controlled".into(),
                websocket: true,
                origin: None,
            },
            1,
        )
        .unwrap();
    socket
        .send(WebSocketFrame {
            dispatch_id: "ignored-by-stream".into(),
            direction: WebSocketDirection::Request,
            sequence: 0,
            opcode: WebSocketOpcode::Text,
            payload_base64: "aGVsbG8=".into(),
            close_code: None,
            close_reason: None,
            terminal: false,
        })
        .unwrap();
    assert!(socket.receive().unwrap().is_none());
}
