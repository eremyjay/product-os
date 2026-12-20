//! Cross-crate relay acceptance coverage for the proxy runtime.

use super::RelayRuntime;
use product_os_relay::gateway::{
    wss, Gateway, GatewayConfig, GatewaySessionClaims, GatewaySessionIssuer, RelayPolicyProvider,
};
use product_os_relay::policy::RelayPolicy;
use product_os_relay::proxy::{OutboundRequest, RelayRouteConfig};
use product_os_relay::registry::{EgressEnricher, EgressMetadata, LiveClientRegistry, RelayScope};
use product_os_relay::routing::{RelayRouter, StreamLimits};
use product_os_relay::token::{
    Audience, EnrollmentClaims, EnrollmentJwtVerifier, RelayTokenClaims, RelayTokenIssuer,
};
use product_os_relay::{RelayError, RelayErrorCode};
use product_os_relay_client::{
    serve_wss_session_with_lifecycle_with_ca, LifecycleEvent, NativeRelayClient,
    NativeRequestExecutor, NativeResponse, RelayTokenValidator, SecureStorage,
};
use std::future::IntoFuture;
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct EnrollmentVerifier;
impl EnrollmentJwtVerifier for EnrollmentVerifier {
    fn verify(&self, jwt: &str) -> Result<EnrollmentClaims, RelayError> {
        if jwt != "native-enrollment" {
            return Err(RelayError::new(
                RelayErrorCode::InvalidToken,
                "unexpected enrollment",
            ));
        }
        Ok(EnrollmentClaims {
            iss: "product-os".into(),
            aud: Audience::One("product-os-relay".into()),
            exp: 4_000_000_000,
            tenant_id: "acceptance".into(),
            test_run_id: Some("proxy-native".into()),
            client_id: "native".into(),
            client_kind: product_os_relay::protocol::ClientKind::Native,
            capabilities: product_os_relay::protocol::Capabilities {
                native_http: true,
                native_tcp: true,
                native_websocket: true,
                native_udp: true,
                ..Default::default()
            },
        })
    }
}
struct Sessions;
impl GatewaySessionIssuer for Sessions {
    fn issue(&self, claims: &GatewaySessionClaims) -> Result<String, RelayError> {
        Ok(format!("session-{}", claims.client_id))
    }
}
struct Policies(String);
impl RelayPolicyProvider for Policies {
    fn policy(&self, scope: &RelayScope) -> Option<RelayPolicy> {
        if scope.tenant_id != "acceptance" {
            return None;
        }
        let mut policy = RelayPolicy::new("acceptance", scope.test_run_id.clone());
        policy.allowed_origins.insert(self.0.clone());
        Some(policy)
    }
}

struct TlsListener {
    listener: tokio::net::TcpListener,
    acceptor: tokio_rustls::TlsAcceptor,
}

impl axum::serve::Listener for TlsListener {
    type Io = tokio_rustls::server::TlsStream<tokio::net::TcpStream>;
    type Addr = std::net::SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            if let Ok((stream, peer)) = self.listener.accept().await {
                if let Ok(stream) = self.acceptor.accept(stream).await {
                    return (stream, peer);
                }
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.listener.local_addr()
    }
}
struct Enricher;
impl EgressEnricher for Enricher {
    fn enrich(&self, _: std::net::IpAddr) -> EgressMetadata {
        EgressMetadata {
            country: None,
            region: None,
            asn: None,
            network_group: None,
        }
    }
}
struct Tokens;
impl RelayTokenIssuer for Tokens {
    fn issue(&self, _: &RelayTokenClaims) -> Result<String, RelayError> {
        Ok("accepted-token".into())
    }
}
struct Store(Mutex<Option<String>>);
impl SecureStorage for Store {
    fn load_enrollment_bearer(&self) -> Result<Option<String>, RelayError> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn save_enrollment_bearer(&self, value: &str) -> Result<(), RelayError> {
        *self.0.lock().unwrap() = Some(value.into());
        Ok(())
    }
    fn clear_enrollment_bearer(&self) -> Result<(), RelayError> {
        *self.0.lock().unwrap() = None;
        Ok(())
    }
}
struct Validator;
impl RelayTokenValidator for Validator {
    fn validate(&self, token: &str, _: &str, _: &str) -> Result<(), RelayError> {
        (token == "accepted-token")
            .then_some(())
            .ok_or_else(|| RelayError::new(RelayErrorCode::InvalidToken, "bad relay token"))
    }
}
struct Executor;
impl NativeRequestExecutor for Executor {
    fn execute(
        &self,
        method: &str,
        target: &str,
        headers: &[(String, String)],
        body: &[u8],
        websocket: bool,
    ) -> Result<NativeResponse, RelayError> {
        if method != "PATCH"
            || target != "https://target.example/relay"
            || headers != [("x-middleware".into(), "kept".into())]
            || body != b"transformed"
            || websocket
        {
            return Err(RelayError::new(
                RelayErrorCode::PolicyDenied,
                "proxy request was not preserved",
            ));
        }
        Ok(NativeResponse {
            status: 201,
            headers: vec![("x-relayed".into(), "yes".into())],
            body: b"native-response".to_vec(),
        })
    }
}

#[tokio::test]
async fn proxy_runtime_dispatches_only_through_a_live_wss_native_client() {
    use product_os_security::certificates::{Certificates, CertificatesFormat};
    use tokio_rustls::rustls::{
        pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer},
        ServerConfig,
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let material = Certificates::new_self_signed(
        Vec::new(),
        Some(vec!["127.0.0.1".into()]),
        None,
        None,
        Some(1),
        Some(CertificatesFormat::Pem),
    );
    let ca = material.certificates[0].clone();
    let cert = CertificateDer::from_pem_slice(&ca).unwrap();
    let key = PrivateKeyDer::from_pem_slice(&material.private).unwrap();
    let provider = Arc::new(product_os_security::quantum_tls_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&tokio_rustls::rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .unwrap();
    let listener = TlsListener {
        listener,
        acceptor: tokio_rustls::TlsAcceptor::from(Arc::new(config)),
    };
    let scope = RelayScope::new("acceptance", Some("proxy-native".into()));
    let registry = LiveClientRegistry::default();
    let router = Arc::new(RelayRouter::new(
        registry.clone(),
        Arc::new(Tokens),
        "issuer",
        "audience",
        StreamLimits::default(),
    ));
    let gateway = Gateway::new(
        GatewayConfig::default(),
        Arc::new(EnrollmentVerifier),
        Arc::new(Sessions),
        Arc::new(Policies(format!("https://{address}"))),
        Arc::new(Enricher),
        registry,
    )
    .with_router(Arc::clone(&router));
    let data_plane = Arc::clone(gateway.data_plane());
    let server = tokio::spawn(
        axum::serve(
            listener,
            wss::router(gateway.clone()).layer(axum::Extension(axum::extract::ConnectInfo(address))),
        )
        .into_future(),
    );

    let mut client = NativeRelayClient::restore(Store(Mutex::new(None))).unwrap();
    client.enroll("native-enrollment").unwrap();
    let native = tokio::spawn(async move {
        let (_sender, mut lifecycle) = tokio::sync::watch::channel(LifecycleEvent::Foreground);
        serve_wss_session_with_lifecycle_with_ca(
            &mut client,
            &format!("wss://{address}/v1/relay"),
            &Validator,
            &Executor,
            &mut lifecycle,
            Some(&ca),
        )
        .await
    });
    for _ in 0..50 {
        if gateway
            .list_clients(&scope)
            .iter()
            .any(|client| client.client_id == "native")
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(gateway
        .list_clients(&scope)
        .iter()
        .any(|client| client.client_id == "native"));

    let runtime = RelayRuntime::new(
        RelayRouteConfig {
            scope,
            required_capabilities: vec!["native_http".into()],
            egress_labels: vec!["controlled".into()],
            affinity_client_id: Some("native".into()),
        },
        router,
        data_plane.clone(),
        data_plane,
    );
    let response = tokio::task::spawn_blocking(move || {
        runtime.request(
            "proxy-dispatch".into(),
            OutboundRequest {
                method: "PATCH".into(),
                target: "https://target.example/relay".into(),
                headers: vec![("x-middleware".into(), "kept".into())],
                body: b"transformed".to_vec(),
                egress_label: "controlled".into(),
                websocket: false,
                origin: None,
            },
            1,
        )
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(response.status, 201);
    assert_eq!(response.body, b"native-response");
    assert_eq!(response.headers, vec![("x-relayed".into(), "yes".into())]);

    native.abort();
    server.abort();
}
