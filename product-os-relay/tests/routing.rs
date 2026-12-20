//! Phase 03 routing and stream acceptance coverage.

use product_os_relay::protocol::RawTcpOperation;
use product_os_relay::protocol::{Capabilities, ClientKind, StreamDirection};
use product_os_relay::registry::{
    ClientEnrollment, ConsentStatus, EgressMetadata, LiveClientRegistry, RelayScope,
};
use product_os_relay::routing::{DispatchRequest, RelayOperation, RelayRouter, StreamLimits};
use product_os_relay::token::{RelayTokenClaims, RelayTokenIssuer};
use product_os_relay::{
    AgentRelayClientBinding, DirectDialRole, IngressAgentBindingRegistry, IngressAgentBindings,
};
use product_os_relay::{RelayError, RelayErrorCode};
use std::sync::Arc;

struct Issuer;
impl RelayTokenIssuer for Issuer {
    fn issue(&self, claims: &RelayTokenClaims) -> Result<String, RelayError> {
        Ok(format!("{}:{}", claims.client_id, claims.attempt))
    }
}
fn scope() -> RelayScope {
    RelayScope::new("tenant", None)
}
fn enroll(registry: &LiveClientRegistry, id: &str, capacity: u32) {
    registry
        .enroll(
            ClientEnrollment {
                scope: scope(),
                client_id: id.into(),
                client_kind: ClientKind::Native,
                capabilities: Capabilities {
                    native_http: true,
                    native_tcp: true,
                    ..Capabilities::default()
                },
                consent: ConsentStatus::Granted,
                capacity,
                egress: EgressMetadata {
                    country: None,
                    region: None,
                    asn: None,
                    network_group: Some(id.into()),
                },
            },
            0,
        )
        .unwrap();
}
fn request() -> DispatchRequest {
    DispatchRequest {
        dispatch_id: "d".into(),
        scope: scope(),
        operation: RelayOperation::Http,
        method: "GET".into(),
        path: "/".into(),
        egress_label: "egress".into(),
        source_application_id: None,
        required_capabilities: Vec::new(),
        affinity_client_id: None,
        avoid_network_group: None,
        at_least_once: true,
        origin: None,
    }
}
fn router(registry: LiveClientRegistry, limits: StreamLimits) -> RelayRouter {
    RelayRouter::new(registry, Arc::new(Issuer), "issuer", "aud", limits)
}

#[test]
fn selects_least_loaded_and_retries_once_on_an_alternate() {
    let registry = LiveClientRegistry::default();
    enroll(&registry, "a", 2);
    enroll(&registry, "b", 1);
    registry.begin_work(&scope(), "a").unwrap();
    let router = router(registry, StreamLimits::default());
    let first = router.dispatch(&request(), 1).unwrap();
    assert_eq!(first.client_id, "b");
    let retry = router.retry(&request(), 2).unwrap();
    assert_eq!(retry.dispatch_id, "d");
    assert_eq!(retry.attempt, 1);
    assert_eq!(retry.client_id, "a");
}

#[test]
fn credits_order_limits_cancellation_and_no_client_fail_closed() {
    let registry = LiveClientRegistry::default();
    let empty = router(registry.clone(), StreamLimits::default());
    assert_eq!(
        empty.dispatch(&request(), 0).unwrap_err().code,
        RelayErrorCode::ClientUnavailable
    );
    enroll(&registry, "a", 1);
    let router = router(
        registry,
        StreamLimits {
            max_queued_chunks: 1,
            max_direction_bytes: 3,
            max_http_request_body_bytes: 64 * 1024 * 1024,
            max_http_response_body_bytes: 64 * 1024 * 1024,
            startup_timeout_ms: 2,
            idle_timeout_ms: 2,
            max_dispatches_per_minute: 5,
        },
    );
    router.dispatch(&request(), 0).unwrap();
    assert!(router
        .push_chunk("d", StreamDirection::Request, 0, vec![1], 0)
        .is_err());
    router
        .grant_credit("d", StreamDirection::Request, 3, 0)
        .unwrap();
    router
        .push_chunk("d", StreamDirection::Request, 0, vec![1, 2], 0)
        .unwrap();
    assert!(router
        .push_chunk("d", StreamDirection::Request, 2, vec![3], 0)
        .is_err());
    assert_eq!(
        router.pop_chunk("d", StreamDirection::Request).unwrap(),
        Some(vec![1, 2])
    );
    router
        .push_chunk("d", StreamDirection::Request, 1, vec![3], 0)
        .unwrap();
    router.cancel("d").unwrap();
    assert!(router
        .push_chunk("d", StreamDirection::Request, 2, vec![], 0)
        .is_err());
}

#[test]
fn unavailable_udp_explains_missing_capability_without_exposing_client_identity() {
    let registry = LiveClientRegistry::default();
    enroll(&registry, "tcp-only-phone", 1);
    let router = router(registry, StreamLimits::default());
    let mut request = request();
    request.operation = RelayOperation::RawUdp;
    request.method = "UDP".into();
    let error = router.dispatch(&request, 0).unwrap_err();
    assert_eq!(error.code, RelayErrorCode::ClientUnavailable);
    assert!(error.message.contains("native UDP"));
    assert!(error.message.contains("required capability"));
    assert!(!error.message.contains("tcp-only-phone"));
}

#[test]
fn response_bytes_block_retry_and_timeouts_teardown() {
    let registry = LiveClientRegistry::default();
    enroll(&registry, "a", 1);
    enroll(&registry, "b", 1);
    let router = router(
        registry,
        StreamLimits {
            max_queued_chunks: 2,
            max_direction_bytes: 10,
            max_http_request_body_bytes: 64 * 1024 * 1024,
            max_http_response_body_bytes: 64 * 1024 * 1024,
            startup_timeout_ms: 2,
            idle_timeout_ms: 2,
            max_dispatches_per_minute: 5,
        },
    );
    router.dispatch(&request(), 0).unwrap();
    router
        .grant_credit("d", StreamDirection::Response, 1, 0)
        .unwrap();
    router
        .push_chunk("d", StreamDirection::Response, 0, vec![1], 0)
        .unwrap();
    assert!(router.retry(&request(), 1).is_err());
    let mut second = request();
    second.dispatch_id = "timeout".into();
    router.dispatch(&second, 0).unwrap();
    assert_eq!(router.expire_timeouts(3), vec!["timeout".to_string()]);
}

#[test]
fn raw_tcp_requires_open_before_read_or_write() {
    let registry = LiveClientRegistry::default();
    enroll(&registry, "a", 1);
    let router = router(registry, StreamLimits::default());
    let mut request = request();
    request.operation = RelayOperation::RawTcp;
    router.dispatch(&request, 0).unwrap();
    assert!(router.raw_tcp("d", RawTcpOperation::Read).is_err());
    router.raw_tcp("d", RawTcpOperation::Open).unwrap();
    router.raw_tcp("d", RawTcpOperation::Write).unwrap();
    router.raw_tcp("d", RawTcpOperation::Close).unwrap();
    assert!(router.raw_tcp("d", RawTcpOperation::Read).is_err());
}

#[test]
fn raw_tcp_write_half_close_keeps_target_reads_open() {
    let registry = LiveClientRegistry::default();
    enroll(&registry, "a", 1);
    let router = router(registry, StreamLimits::default());
    let mut request = request();
    request.operation = RelayOperation::RawTcp;
    router.dispatch(&request, 0).unwrap();
    router.raw_tcp("d", RawTcpOperation::Open).unwrap();
    router
        .raw_tcp("d", RawTcpOperation::HalfCloseWrite)
        .unwrap();
    router.raw_tcp("d", RawTcpOperation::Read).unwrap();
    assert!(router.raw_tcp("d", RawTcpOperation::Write).is_err());
    router.raw_tcp("d", RawTcpOperation::Close).unwrap();
}

#[test]
fn direct_tunnel_lifecycle_prevents_wss_startup_expiry_then_releases_capacity() {
    let registry = LiveClientRegistry::default();
    enroll(&registry, "device", 1);
    let router = router(
        registry.clone(),
        StreamLimits {
            max_queued_chunks: 2,
            max_direction_bytes: 10,
            max_http_request_body_bytes: 64 * 1024 * 1024,
            max_http_response_body_bytes: 64 * 1024 * 1024,
            startup_timeout_ms: 2,
            idle_timeout_ms: 2,
            max_dispatches_per_minute: 5,
        },
    );
    let mut request = request();
    request.operation = RelayOperation::RawTcp;
    request.method = "CONNECT".into();
    router.dispatch(&request, 0).unwrap();
    router.direct_tunnel_opened("d").unwrap();
    assert!(router.expire_timeouts(3).is_empty());
    assert_eq!(registry.list(&scope())[0].in_flight, 1);
    router.direct_tunnel_closed("d").unwrap();
    assert_eq!(registry.list(&scope())[0].in_flight, 0);
}

#[test]
fn ingress_agent_can_select_only_its_bound_participants() {
    let registry = LiveClientRegistry::default();
    enroll(&registry, "device-a", 1);
    enroll(&registry, "device-b", 1);
    let bindings = Arc::new(IngressAgentBindingRegistry::default());
    bindings
        .install(IngressAgentBindings {
            scope: scope(),
            agent_id: "agent-1".into(),
            revision: 1,
            dial_role: DirectDialRole::AgentDialsRelay,
            clients: vec![AgentRelayClientBinding {
                client_id: "device-b".into(),
                egress_labels: vec!["egress".into()],
                capabilities: vec!["native_tcp".into()],
                priority: 100,
                enabled: true,
            }],
        })
        .unwrap();
    let router = router(registry, StreamLimits::default()).with_agent_bindings(bindings);
    let mut request = request();
    request.operation = RelayOperation::RawTcp;
    request.method = "CONNECT".into();
    assert_eq!(
        router
            .dispatch_for_agent("agent-1", &request, 0)
            .unwrap()
            .client_id,
        "device-b"
    );

    let mut unbound_preference = request;
    unbound_preference.dispatch_id = "other".into();
    unbound_preference.affinity_client_id = Some("device-a".into());
    assert_eq!(
        router
            .dispatch_for_agent("agent-1", &unbound_preference, 0)
            .unwrap_err()
            .code,
        RelayErrorCode::Unauthorized
    );
}
