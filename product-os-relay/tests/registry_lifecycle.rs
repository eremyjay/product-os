//! Integration coverage for tenant-isolated live-client lifecycle behavior.

use product_os_relay::gateway::{
    EnrollmentRequest, Gateway, GatewayConfig, GatewaySessionClaims, GatewaySessionIssuer,
    RelayPolicyProvider,
};
use product_os_relay::policy::RelayPolicy;
use product_os_relay::protocol::{Capabilities, ClientKind};
use product_os_relay::registry::{
    Capability, ClientEnrollment, ConsentStatus, EgressEnricher, EgressMetadata,
    LiveClientRegistry, RelayScope,
};
use product_os_relay::token::{Audience, EnrollmentClaims, EnrollmentJwtVerifier};
use product_os_relay::RelayError;
use std::sync::Arc;

fn enrollment(scope: RelayScope, client_id: &str) -> ClientEnrollment {
    ClientEnrollment {
        scope,
        client_id: client_id.into(),
        client_kind: ClientKind::Web,
        capabilities: Capabilities {
            web_http: true,
            ..Capabilities::default()
        },
        consent: ConsentStatus::Granted,
        capacity: 1,
        egress: EgressMetadata {
            country: Some("SG".into()),
            region: Some("Singapore".into()),
            asn: Some(1),
            network_group: Some("trusted".into()),
        },
    }
}

#[test]
fn lifecycle_and_tenants_are_isolated() {
    let registry = LiveClientRegistry::default();
    let a = RelayScope::new("tenant-a", None);
    let b = RelayScope::new("tenant-b", None);
    registry
        .enroll(enrollment(a.clone(), "client"), 10)
        .unwrap();
    registry
        .enroll(enrollment(a.clone(), "client"), 20)
        .unwrap();
    registry
        .enroll(enrollment(b.clone(), "client"), 20)
        .unwrap();
    assert_eq!(registry.list(&a).len(), 1);
    assert!(registry.select(&a, Capability::WebHttp).is_some());
    registry.set_visibility(&a, "client", false, 30).unwrap();
    assert!(registry.select(&a, Capability::WebHttp).is_none());
    assert_eq!(registry.expire_heartbeats(100, 50).len(), 2);
    registry
        .enroll(enrollment(a.clone(), "client"), 110)
        .unwrap();
    registry.revoke(&b, "client", 120).unwrap();
    assert_eq!(registry.list(&a).len(), 1);
    assert!(registry.enroll(enrollment(b, "client"), 130).is_err());
    registry.disconnect(&a, "client", 140).unwrap();
    assert!(registry.list(&a).is_empty());
}

#[test]
fn closing_one_transport_keeps_the_other_transport_live() {
    let registry = LiveClientRegistry::default();
    let scope = RelayScope::new("tenant-a", None);
    registry
        .enroll_connection(enrollment(scope.clone(), "client"), 10, 100)
        .unwrap();
    registry
        .enroll_connection(enrollment(scope.clone(), "client"), 11, 101)
        .unwrap();

    assert!(!registry
        .disconnect_connection(&scope, "client", 100, 12)
        .unwrap());
    assert!(registry.select(&scope, Capability::WebHttp).is_some());
    assert!(registry
        .disconnect_connection(&scope, "client", 101, 13)
        .unwrap());
    assert!(registry.list(&scope).is_empty());
}

struct Verifier;
impl EnrollmentJwtVerifier for Verifier {
    fn verify(&self, _: &str) -> Result<EnrollmentClaims, RelayError> {
        Ok(EnrollmentClaims {
            iss: "issuer".into(),
            aud: Audience::One("audience".into()),
            exp: 100,
            tenant_id: "tenant".into(),
            test_run_id: None,
            client_id: "client".into(),
            client_kind: ClientKind::Web,
            capabilities: Capabilities {
                web_http: true,
                ..Capabilities::default()
            },
        })
    }
}
struct Issuer;
impl GatewaySessionIssuer for Issuer {
    fn issue(&self, _: &GatewaySessionClaims) -> Result<String, RelayError> {
        Ok("session".into())
    }
}
struct Policies(RelayPolicy);
impl RelayPolicyProvider for Policies {
    fn policy(&self, _: &RelayScope) -> Option<RelayPolicy> {
        Some(self.0.clone())
    }
}
struct Enricher;
impl EgressEnricher for Enricher {
    fn enrich(&self, _: std::net::IpAddr) -> EgressMetadata {
        EgressMetadata {
            country: Some("SG".into()),
            region: None,
            asn: None,
            network_group: None,
        }
    }
}

#[test]
fn gateway_enrollment_issues_session_without_returning_source_ip() {
    let mut policy = RelayPolicy::new("tenant", None);
    policy
        .allowed_origins
        .insert("https://relay.example".into());
    let gateway = Gateway::new(
        GatewayConfig {
            enrollment_issuer: "issuer".into(),
            enrollment_audience: "audience".into(),
            ..GatewayConfig::default()
        },
        Arc::new(Verifier),
        Arc::new(Issuer),
        Arc::new(Policies(policy)),
        Arc::new(Enricher),
        LiveClientRegistry::default(),
    );
    let hello = gateway
        .begin_handshake(product_os_relay::protocol::RelayMessage::Hello {
            client_kind: ClientKind::Web,
            capabilities: Capabilities {
                web_http: true,
                ..Capabilities::default()
            },
        })
        .unwrap();
    let accepted = gateway
        .enroll(
            &hello,
            EnrollmentRequest {
                enrollment_jwt: "signed",
                origin: "https://relay.example",
                source_ip: "192.0.2.1".parse().unwrap(),
                consent: ConsentStatus::Granted,
                capacity: 1,
                now_ms: 1_000,
            },
        )
        .unwrap();
    assert_eq!(accepted.gateway_session, "session");
    assert_eq!(
        gateway.list_clients(&RelayScope::new("tenant", None)).len(),
        1
    );
}
