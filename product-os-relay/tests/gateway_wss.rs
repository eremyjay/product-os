#![doc = "Loopback WSS acceptance coverage for post-enrollment session authentication."]
#![cfg(feature = "gateway")]

use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_util::{SinkExt, StreamExt};
use http_body_util::Empty;
use hyper::{body::Bytes, Method, Request, StatusCode};
use hyper_util::rt::{TokioExecutor, TokioIo};
use product_os_relay::gateway::{
    wss, Gateway, GatewayConfig, GatewaySessionClaims, GatewaySessionIssuer, RelayPolicyProvider,
};
use product_os_relay::policy::RelayPolicy;
use product_os_relay::protocol::{
    Capabilities, ClientKind, RelayMessage, WebSocketDirection, WebSocketFrame, WebSocketOpcode,
};
use product_os_relay::proxy::{OutboundRequest, OutboundRoute, RelayOutbound, RelayRouteConfig};
use product_os_relay::registry::{EgressEnricher, EgressMetadata, LiveClientRegistry, RelayScope};
use product_os_relay::routing::{RelayRouter, StreamLimits};
use product_os_relay::token::{
    Audience, EnrollmentClaims, EnrollmentJwtVerifier, JsonWebKey, JwksPublisher, RelayTokenClaims,
    RelayTokenIssuer,
};
use product_os_relay::{RelayError, RelayErrorCode};
use std::future::IntoFuture;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};
use tower::Service;

struct Verifier;
impl EnrollmentJwtVerifier for Verifier {
    fn verify(&self, jwt: &str) -> Result<EnrollmentClaims, RelayError> {
        let client_id = match jwt {
            "verified-enrollment-a" => "client-a",
            "verified-enrollment-b" => "client-b",
            "verified-enrollment-run" => "client-run",
            _ => {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidToken,
                    "bad enrollment",
                ))
            }
        };
        Ok(EnrollmentClaims {
            iss: "product-os".into(),
            aud: Audience::One("product-os-relay".into()),
            exp: 4_000_000_000,
            tenant_id: "tenant".into(),
            test_run_id: (jwt == "verified-enrollment-run").then(|| "run-a".into()),
            client_id: client_id.into(),
            client_kind: ClientKind::Web,
            capabilities: Capabilities {
                web_http: true,
                web_websocket: true,
                ..Capabilities::default()
            },
        })
    }
}

struct Sessions;
impl GatewaySessionIssuer for Sessions {
    fn issue(&self, claims: &GatewaySessionClaims) -> Result<String, RelayError> {
        Ok(format!("session-for-{}", claims.client_id))
    }
}

struct NativeVerifier;
impl EnrollmentJwtVerifier for NativeVerifier {
    fn verify(&self, jwt: &str) -> Result<EnrollmentClaims, RelayError> {
        let client_id = match jwt {
            "native-a" => "client-a",
            "native-b" => "client-b",
            "native-run" => "client-run",
            _ => {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidToken,
                    "bad enrollment",
                ))
            }
        };
        Ok(EnrollmentClaims {
            iss: "product-os".into(),
            aud: Audience::One("product-os-relay".into()),
            exp: 4_000_000_000,
            tenant_id: "tenant".into(),
            test_run_id: (jwt == "native-run").then(|| "run-a".into()),
            client_id: client_id.into(),
            client_kind: ClientKind::Native,
            capabilities: Capabilities {
                native_http: true,
                native_tcp: true,
                native_websocket: true,
                ..Capabilities::default()
            },
        })
    }
}

/// Test-only enrollment claims for the explicit native UDP data-plane coverage.
struct NativeUdpVerifier;
impl EnrollmentJwtVerifier for NativeUdpVerifier {
    fn verify(&self, jwt: &str) -> Result<EnrollmentClaims, RelayError> {
        if jwt == "ingress-agent" {
            return Ok(EnrollmentClaims {
                iss: "product-os".into(),
                aud: Audience::One("product-os-relay".into()),
                exp: 4_000_000_000,
                tenant_id: "tenant".into(),
                test_run_id: None,
                client_id: "ingress-agent".into(),
                client_kind: ClientKind::Native,
                capabilities: Capabilities {
                    agent_ingress: true,
                    ..Capabilities::default()
                },
            });
        }
        let mut claims = NativeVerifier.verify(jwt)?;
        claims.capabilities.native_udp = true;
        Ok(claims)
    }
}

struct Tokens;
impl RelayTokenIssuer for Tokens {
    fn issue(&self, claims: &RelayTokenClaims) -> Result<String, RelayError> {
        Ok(format!("token-{}-{}", claims.client_id, claims.attempt))
    }
}

struct Policies;
impl RelayPolicyProvider for Policies {
    fn policy(&self, scope: &RelayScope) -> Option<RelayPolicy> {
        (scope.tenant_id == "tenant").then(|| {
            let mut policy = RelayPolicy::new("tenant", scope.test_run_id.clone());
            policy.allowed_origins.insert("https://host.example".into());
            policy
        })
    }
}

struct Enricher;
impl EgressEnricher for Enricher {
    fn enrich(&self, _source_ip: std::net::IpAddr) -> EgressMetadata {
        EgressMetadata {
            country: None,
            region: None,
            asn: None,
            network_group: None,
        }
    }
}

async fn send(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    message: RelayMessage,
) {
    socket
        .send(Message::Binary(message.encode().unwrap().into()))
        .await
        .unwrap();
}

async fn receive(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> RelayMessage {
    let frame = socket.next().await.unwrap().unwrap();
    let bytes = match frame {
        Message::Binary(bytes) => bytes,
        Message::Text(text) => text.as_str().as_bytes().to_vec().into(),
        other => panic!("unexpected frame: {other:?}"),
    };
    RelayMessage::decode(&bytes, product_os_relay::protocol::DEFAULT_MAX_FRAME_BYTES).unwrap()
}

async fn get(address: std::net::SocketAddr, path: &str) -> String {
    let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
    socket
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    let mut response = String::new();
    socket.read_to_string(&mut response).await.unwrap();
    response
}

#[tokio::test]
async fn gateway_host_mounts_jwks_and_prometheus_endpoints() {
    let gateway = Gateway::new(
        GatewayConfig::default(),
        Arc::new(Verifier),
        Arc::new(Sessions),
        Arc::new(Policies),
        Arc::new(Enricher),
        LiveClientRegistry::default(),
    );
    let publisher = Arc::new(JwksPublisher::new(JsonWebKey {
        kid: "active-key".into(),
        kty: "ML-DSA".into(),
        alg: "ML-DSA-65".into(),
        use_: "sig".into(),
        public: serde_json::Map::new(),
    }));
    let metrics = Arc::new(product_os_relay::metrics::RelayMetrics::default());
    metrics.set_clients(2, 1);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(
        axum::serve(
            listener,
            product_os_relay::gateway::host_router(gateway, publisher, metrics)
                .into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .into_future(),
    );

    let jwks = get(address, product_os_relay::gateway::GATEWAY_JWKS_PATH).await;
    assert!(jwks.starts_with("HTTP/1.1 200"));
    assert!(jwks.contains("\"kid\":\"active-key\""));
    let prometheus = get(address, product_os_relay::gateway::GATEWAY_METRICS_PATH).await;
    assert!(prometheus.starts_with("HTTP/1.1 200"));
    assert!(prometheus.contains("text/plain; version=0.0.4"));
    assert!(prometheus.contains("product_os_relay_online_clients 2"));

    server.abort();
}

#[tokio::test]
async fn wss_accepts_rfc8441_http2_extended_connect() {
    let gateway = Gateway::new(
        GatewayConfig::default(),
        Arc::new(Verifier),
        Arc::new(Sessions),
        Arc::new(Policies),
        Arc::new(Enricher),
        LiveClientRegistry::default(),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, peer) = listener.accept().await.unwrap();
        let mut make_service =
            wss::router(gateway).into_make_service_with_connect_info::<std::net::SocketAddr>();
        let service = make_service.call(peer).await.unwrap();
        let service = hyper::service::service_fn(move |request| service.clone().call(request));
        let mut builder = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new());
        builder.http2().enable_connect_protocol();
        builder
            .serve_connection_with_upgrades(TokioIo::new(stream), service)
            .await
            .unwrap();
    });

    let stream = TokioIo::new(tokio::net::TcpStream::connect(address).await.unwrap());
    let (mut sender, connection) = hyper::client::conn::http2::Builder::new(TokioExecutor::new())
        .handshake(stream)
        .await
        .unwrap();
    // The connection future drives the HTTP/2 SETTINGS exchange. Polling it only after this
    // assertion made the RFC 8441 check scheduler-dependent.
    let mut connection = Box::pin(connection);
    for _ in 0..32 {
        tokio::select! {
            result = connection.as_mut() => panic!("HTTP/2 connection ended before SETTINGS: {result:?}"),
            _ = tokio::task::yield_now() => {}
        }
        if connection.is_extended_connect_protocol_enabled() {
            break;
        }
    }
    assert!(connection.is_extended_connect_protocol_enabled());
    tokio::spawn(async move { connection.await.unwrap() });

    let request = Request::builder()
        .method(Method::CONNECT)
        .uri("/v1/relay")
        .header("origin", "https://host.example")
        .header("sec-websocket-version", "13")
        .extension(hyper::ext::Protocol::from_static("websocket"))
        .body(Empty::<Bytes>::new())
        .unwrap();
    let mut response = sender.send_request(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let upgraded = hyper::upgrade::on(&mut response).await.unwrap();
    drop(upgraded);
    server.abort();
}

#[tokio::test]
async fn wss_host_rate_limits_new_connections_per_source_address() {
    use product_os_log_trace::{EmitError, Event, EventHook, LogTrace};
    use std::sync::Mutex;
    #[derive(Default)]
    struct Capture(Mutex<Vec<String>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields: Vec<_> = event.fields.iter()
                .map(|field| format!("{}={:?}", field.key, field.value)).collect();
            self.0.lock().unwrap().push(format!("{} {fields:?}", event.descriptor.code.as_str()));
            Ok(())
        }
    }
    let capture = Arc::new(Capture::default());
    let gateway = Gateway::new(
        GatewayConfig {
            max_wss_connections_per_source: 1,
            ..GatewayConfig::default()
        },
        Arc::new(Verifier),
        Arc::new(Sessions),
        Arc::new(Policies),
        Arc::new(Enricher),
        LiveClientRegistry::default(),
    ).with_log_trace(LogTrace::from_arc(capture.clone()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(
        axum::serve(
            listener,
            wss::router(gateway).into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .into_future(),
    );

    let mut request = format!("ws://{address}/v1/relay")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("origin", "https://host.example".parse().unwrap());
    let (mut first, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    send(
        &mut first,
        RelayMessage::Hello {
            client_kind: ClientKind::Web,
            capabilities: Capabilities {
                web_http: true,
                web_websocket: true,
                ..Capabilities::default()
            },
        },
    )
    .await;
    send(
        &mut first,
        RelayMessage::Enroll {
            enrollment_jwt: "verified-enrollment-a".into(),
        },
    )
    .await;
    assert!(matches!(
        receive(&mut first).await,
        RelayMessage::EnrollmentAccepted { .. }
    ));

    let mut request = format!("ws://{address}/v1/relay")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("origin", "https://host.example".parse().unwrap());
    let (mut second, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    assert!(matches!(
        receive(&mut second).await,
        RelayMessage::Error {
            code: RelayErrorCode::QuotaExceeded,
            ..
        }
    ));

    let records = capture.0.lock().unwrap().join("\n");
    assert!(records.contains("enrollment"));
    assert!(records.contains("quota_exceeded"));
    assert!(records.contains("connection_id"));
    assert!(!records.contains("verified-enrollment-a"));
    assert!(!records.contains("client-a"));
    assert!(!records.contains("127.0.0.1"));
    assert!(!records.contains("host.example"));

    first.close(None).await.unwrap();
    server.abort();
}

#[tokio::test]
async fn wss_rejects_replayed_post_enrollment_session_frame() {
    let gateway = Gateway::new(
        GatewayConfig::default(),
        Arc::new(Verifier),
        Arc::new(Sessions),
        Arc::new(Policies),
        Arc::new(Enricher),
        LiveClientRegistry::default(),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(
        axum::serve(
            listener,
            wss::router(gateway).into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .into_future(),
    );

    let mut request = format!("ws://{address}/v1/relay")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("origin", "https://host.example".parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    send(
        &mut socket,
        RelayMessage::Hello {
            client_kind: ClientKind::Web,
            capabilities: Capabilities {
                web_http: true,
                web_websocket: true,
                ..Capabilities::default()
            },
        },
    )
    .await;
    send(
        &mut socket,
        RelayMessage::Enroll {
            enrollment_jwt: "verified-enrollment-a".into(),
        },
    )
    .await;
    let enrolled = receive(&mut socket).await;
    let RelayMessage::EnrollmentAccepted {
        gateway_session, ..
    } = enrolled
    else {
        panic!("gateway did not enroll client")
    };

    let heartbeat = RelayMessage::Heartbeat { timestamp_ms: 1 }.authenticated(gateway_session, 0);
    send(&mut socket, heartbeat.clone()).await;
    send(&mut socket, heartbeat).await;
    let acknowledgement = receive(&mut socket).await;
    assert!(matches!(acknowledgement, RelayMessage::HeartbeatAck { .. }));
    let replay = receive(&mut socket).await;
    assert!(matches!(
        replay,
        RelayMessage::Error {
            code: RelayErrorCode::InvalidMessage,
            ..
        }
    ));

    socket.close(None).await.unwrap();
    server.abort();
}

#[tokio::test]
async fn gateway_heartbeat_ack_refreshes_live_client_liveness() {
    let registry = LiveClientRegistry::default();
    let gateway = Gateway::new(
        GatewayConfig::default(),
        Arc::new(NativeUdpVerifier),
        Arc::new(Sessions),
        Arc::new(Policies),
        Arc::new(Enricher),
        registry.clone(),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(
        axum::serve(
            listener,
            wss::router(gateway).into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .into_future(),
    );

    let mut request = format!("ws://{address}/v1/relay")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("origin", "https://host.example".parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    send(
        &mut socket,
        RelayMessage::Hello {
            client_kind: ClientKind::Native,
            capabilities: Capabilities {
                agent_ingress: true,
                ..Capabilities::default()
            },
        },
    )
    .await;
    send(
        &mut socket,
        RelayMessage::Enroll {
            enrollment_jwt: "ingress-agent".into(),
        },
    )
    .await;
    let enrolled = receive(&mut socket).await;
    let RelayMessage::EnrollmentAccepted {
        gateway_session, ..
    } = enrolled
    else {
        panic!("gateway did not enroll agent");
    };
    let scope = RelayScope::new("tenant", None);
    let before = registry
        .list(&scope)
        .into_iter()
        .find(|status| status.client_id == "ingress-agent")
        .expect("enrolled agent is registered");

    let probe = tokio::time::timeout(Duration::from_secs(25), receive(&mut socket))
        .await
        .expect("gateway heartbeat probe arrives");
    let RelayMessage::GatewayHeartbeat { nonce, .. } = probe else {
        panic!("gateway sends a heartbeat probe");
    };
    send(
        &mut socket,
        RelayMessage::GatewayHeartbeatAck {
            nonce,
            received_at_ms: before.last_heartbeat_ms.saturating_add(1),
        }
        .authenticated(gateway_session, 0),
    )
    .await;

    tokio::time::sleep(Duration::from_millis(25)).await;
    let after = registry
        .list(&scope)
        .into_iter()
        .find(|status| status.client_id == "ingress-agent")
        .expect("agent remains registered after probe acknowledgement");
    assert!(after.last_heartbeat_ms > before.last_heartbeat_ms);

    socket.close(None).await.unwrap();
    server.abort();
}

#[tokio::test]
async fn wss_rejects_a_session_envelope_from_another_enrolled_client() {
    let gateway = Gateway::new(
        GatewayConfig::default(),
        Arc::new(Verifier),
        Arc::new(Sessions),
        Arc::new(Policies),
        Arc::new(Enricher),
        LiveClientRegistry::default(),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(
        axum::serve(
            listener,
            wss::router(gateway).into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .into_future(),
    );

    async fn enroll(
        address: std::net::SocketAddr,
        jwt: &str,
    ) -> (
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        String,
    ) {
        let mut request = format!("ws://{address}/v1/relay")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("origin", "https://host.example".parse().unwrap());
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        send(
            &mut socket,
            RelayMessage::Hello {
                client_kind: ClientKind::Web,
                capabilities: Capabilities {
                    web_http: true,
                    web_websocket: true,
                    ..Capabilities::default()
                },
            },
        )
        .await;
        send(
            &mut socket,
            RelayMessage::Enroll {
                enrollment_jwt: jwt.into(),
            },
        )
        .await;
        let RelayMessage::EnrollmentAccepted {
            gateway_session, ..
        } = receive(&mut socket).await
        else {
            panic!("gateway did not enroll client")
        };
        (socket, gateway_session)
    }

    let (_client_a, session_a) = enroll(address, "verified-enrollment-a").await;
    let (mut client_b, _session_b) = enroll(address, "verified-enrollment-b").await;
    send(
        &mut client_b,
        RelayMessage::Heartbeat { timestamp_ms: 1 }.authenticated(session_a, 0),
    )
    .await;
    let rejection = receive(&mut client_b).await;
    assert!(matches!(
        rejection,
        RelayMessage::Error {
            code: RelayErrorCode::InvalidToken,
            ..
        }
    ));

    client_b.close(None).await.unwrap();
    server.abort();
}

/// A WSS disconnect must remove the client from the scoped registry rather than leaving an
/// apparently eligible endpoint behind for a subsequent gateway dispatch.
#[tokio::test]
async fn wss_disconnect_unregisters_the_scoped_client() {
    let gateway = Gateway::new(
        GatewayConfig::default(),
        Arc::new(Verifier),
        Arc::new(Sessions),
        Arc::new(Policies),
        Arc::new(Enricher),
        LiveClientRegistry::default(),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(
        axum::serve(
            listener,
            wss::router(gateway.clone())
                .into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .into_future(),
    );

    let mut request = format!("ws://{address}/v1/relay")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("origin", "https://host.example".parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    send(
        &mut socket,
        RelayMessage::Hello {
            client_kind: ClientKind::Web,
            capabilities: Capabilities {
                web_http: true,
                web_websocket: true,
                ..Capabilities::default()
            },
        },
    )
    .await;
    send(
        &mut socket,
        RelayMessage::Enroll {
            enrollment_jwt: "verified-enrollment-a".into(),
        },
    )
    .await;
    assert!(matches!(
        receive(&mut socket).await,
        RelayMessage::EnrollmentAccepted { .. }
    ));
    let scope = RelayScope::new("tenant", None);
    assert_eq!(gateway.list_clients(&scope).len(), 1);

    socket.close(None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while !gateway.list_clients(&scope).is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("gateway must unregister a closed WSS client promptly");
    server.abort();
}

/// Host-side revocation and heartbeat expiry remove an active WSS client using the exact
/// tenant/test-run scope, even before the socket itself notices the control-plane decision.
#[tokio::test]
async fn wss_host_lifecycle_removes_revoked_and_expired_clients() {
    let gateway = Gateway::new(
        GatewayConfig {
            heartbeat_ttl_ms: 1,
            ..GatewayConfig::default()
        },
        Arc::new(Verifier),
        Arc::new(Sessions),
        Arc::new(Policies),
        Arc::new(Enricher),
        LiveClientRegistry::default(),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(
        axum::serve(
            listener,
            wss::router(gateway.clone())
                .into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .into_future(),
    );

    async fn enroll_and_keep_open(
        address: std::net::SocketAddr,
        jwt: &str,
    ) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>
    {
        let mut request = format!("ws://{address}/v1/relay")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("origin", "https://host.example".parse().unwrap());
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        send(
            &mut socket,
            RelayMessage::Hello {
                client_kind: ClientKind::Web,
                capabilities: Capabilities {
                    web_http: true,
                    web_websocket: true,
                    ..Capabilities::default()
                },
            },
        )
        .await;
        send(
            &mut socket,
            RelayMessage::Enroll {
                enrollment_jwt: jwt.into(),
            },
        )
        .await;
        assert!(matches!(
            receive(&mut socket).await,
            RelayMessage::EnrollmentAccepted { .. }
        ));
        socket
    }

    let scope = RelayScope::new("tenant", None);
    let first = enroll_and_keep_open(address, "verified-enrollment-a").await;
    gateway.revoke_client(&scope, "client-a", u64::MAX).unwrap();
    assert!(gateway.list_clients(&scope).is_empty());
    drop(first);

    let second = enroll_and_keep_open(address, "verified-enrollment-b").await;
    assert_eq!(
        gateway.expire_heartbeats(u64::MAX),
        vec![(scope.clone(), "client-b".into())]
    );
    assert!(gateway.list_clients(&scope).is_empty());
    drop(second);
    server.abort();
}

#[tokio::test]
async fn wss_two_clients_retry_http_before_any_response_bytes() {
    async fn serve_client(
        address: std::net::SocketAddr,
        jwt: &str,
        fail: bool,
        ready: tokio::sync::oneshot::Sender<()>,
    ) {
        let mut request = format!("ws://{address}/v1/relay")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("origin", "https://host.example".parse().unwrap());
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        send(
            &mut socket,
            RelayMessage::Hello {
                client_kind: ClientKind::Native,
                capabilities: Capabilities {
                    native_http: true,
                    native_tcp: true,
                    native_websocket: true,
                    ..Capabilities::default()
                },
            },
        )
        .await;
        send(
            &mut socket,
            RelayMessage::Enroll {
                enrollment_jwt: jwt.into(),
            },
        )
        .await;
        let RelayMessage::EnrollmentAccepted {
            gateway_session, ..
        } = receive(&mut socket).await
        else {
            panic!("native client was not enrolled")
        };
        ready.send(()).unwrap();
        let mut request_body = Vec::new();
        let mut expected_body_sequence = 0;
        let command = loop {
            match receive(&mut socket).await {
                RelayMessage::RequestBodyChunk {
                    dispatch_id: chunk_dispatch,
                    sequence,
                    data_base64,
                } => {
                    assert_eq!(sequence, expected_body_sequence);
                    assert!(!chunk_dispatch.is_empty());
                    expected_body_sequence += 1;
                    request_body.extend_from_slice(&STANDARD.decode(data_base64).unwrap());
                }
                command @ RelayMessage::ExecuteRequest { .. } => break command,
                other => panic!("expected HTTP request body or command, got {other:?}"),
            }
        };
        let RelayMessage::ExecuteRequest {
            dispatch_id,
            body_length,
            body_base64,
            ..
        } = command
        else {
            unreachable!()
        };
        if !fail {
            assert_eq!(body_length, Some(1_500_000));
            assert!(body_base64.is_empty());
            assert_eq!(request_body, vec![b'r'; 1_500_000]);
        }
        if fail {
            send(
                &mut socket,
                RelayMessage::Error {
                    dispatch_id: Some(dispatch_id),
                    code: RelayErrorCode::ClientUnavailable,
                    message: "simulated client failure".into(),
                }
                .authenticated(gateway_session, 0),
            )
            .await;
            return;
        }
        send(
            &mut socket,
            RelayMessage::ResponseMetadata {
                dispatch_id: dispatch_id.clone(),
                status: 200,
                headers: vec![("x-relay-client".into(), "client-b".into())],
            }
            .authenticated(gateway_session.clone(), 0),
        )
        .await;
        let body = vec![b'x'; 1_500_000];
        for (sequence, chunk) in body
            .chunks(product_os_relay::protocol::MAX_HTTP_BODY_CHUNK_BYTES)
            .enumerate()
        {
            send(
                &mut socket,
                RelayMessage::StreamChunk {
                    dispatch_id: dispatch_id.clone(),
                    direction: product_os_relay::protocol::StreamDirection::Response,
                    sequence: sequence as u64,
                    data_base64: STANDARD.encode(chunk),
                }
                .authenticated(gateway_session.clone(), sequence as u64 + 1),
            )
            .await;
        }
        let final_sequence = body
            .chunks(product_os_relay::protocol::MAX_HTTP_BODY_CHUNK_BYTES)
            .len() as u64
            + 1;
        send(
            &mut socket,
            RelayMessage::Complete {
                dispatch_id,
                status: Some(200),
            }
            .authenticated(gateway_session, final_sequence),
        )
        .await;
    }

    let registry = LiveClientRegistry::default();
    let router = Arc::new(RelayRouter::new(
        registry.clone(),
        Arc::new(Tokens),
        "issuer",
        "aud",
        StreamLimits::default(),
    ));
    let gateway = Gateway::new(
        GatewayConfig::default(),
        Arc::new(NativeVerifier),
        Arc::new(Sessions),
        Arc::new(Policies),
        Arc::new(Enricher),
        registry,
    )
    .with_router(router.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(
        axum::serve(
            listener,
            wss::router(gateway.clone())
                .into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .into_future(),
    );
    let (a_ready, a_wait) = tokio::sync::oneshot::channel();
    let (b_ready, b_wait) = tokio::sync::oneshot::channel();
    let client_a = tokio::spawn(serve_client(address, "native-a", true, a_ready));
    let client_b = tokio::spawn(serve_client(address, "native-b", false, b_ready));
    a_wait.await.unwrap();
    b_wait.await.unwrap();

    let plane = gateway.data_plane().clone();
    let result = tokio::task::spawn_blocking(move || {
        RelayOutbound::new(&router, plane.as_ref(), plane.as_ref()).request(
            &OutboundRoute::RelayRequired(RelayRouteConfig {
                scope: RelayScope::new("tenant", None),
                required_capabilities: vec!["native_http".into()],
                egress_labels: vec!["controlled".into()],
                affinity_client_id: None,
            }),
            "stable-dispatch".into(),
            OutboundRequest {
                method: "GET".into(),
                target: "https://target.example/data".into(),
                headers: vec![],
                body: vec![b'r'; 1_500_000],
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
    assert_eq!(result.status, 200);
    assert_eq!(result.body, vec![b'x'; 1_500_000]);
    assert_eq!(
        result.headers,
        vec![("x-relay-client".into(), "client-b".into())]
    );
    client_a.await.unwrap();
    client_b.await.unwrap();
    server.abort();
}

/// A connected client may receive work only from its exact tenant/test-run scope.  In
/// particular, the tenant-wide client must not become an alternate for a run-scoped dispatch.
#[tokio::test]
async fn wss_dispatch_keeps_tenant_and_test_run_clients_isolated() {
    async fn serve_client(
        address: std::net::SocketAddr,
        jwt: &'static str,
        marker: &'static str,
        ready: tokio::sync::oneshot::Sender<()>,
    ) {
        let mut request = format!("ws://{address}/v1/relay")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("origin", "https://host.example".parse().unwrap());
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        send(
            &mut socket,
            RelayMessage::Hello {
                client_kind: ClientKind::Native,
                capabilities: Capabilities {
                    native_http: true,
                    native_tcp: true,
                    native_websocket: true,
                    ..Capabilities::default()
                },
            },
        )
        .await;
        send(
            &mut socket,
            RelayMessage::Enroll {
                enrollment_jwt: jwt.into(),
            },
        )
        .await;
        let RelayMessage::EnrollmentAccepted {
            gateway_session, ..
        } = receive(&mut socket).await
        else {
            panic!("native client was not enrolled")
        };
        ready.send(()).unwrap();
        let RelayMessage::ExecuteRequest { dispatch_id, .. } = receive(&mut socket).await else {
            panic!("gateway dispatched work outside the client transport")
        };
        send(
            &mut socket,
            RelayMessage::ResponseMetadata {
                dispatch_id: dispatch_id.clone(),
                status: 200,
                headers: vec![("x-relay-client".into(), marker.into())],
            }
            .authenticated(gateway_session.clone(), 0),
        )
        .await;
        send(
            &mut socket,
            RelayMessage::Complete {
                dispatch_id,
                status: Some(200),
            }
            .authenticated(gateway_session, 1),
        )
        .await;
    }

    let registry = LiveClientRegistry::default();
    let router = Arc::new(RelayRouter::new(
        registry.clone(),
        Arc::new(Tokens),
        "issuer",
        "aud",
        StreamLimits::default(),
    ));
    let gateway = Gateway::new(
        GatewayConfig::default(),
        Arc::new(NativeVerifier),
        Arc::new(Sessions),
        Arc::new(Policies),
        Arc::new(Enricher),
        registry,
    )
    .with_router(router.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(
        axum::serve(
            listener,
            wss::router(gateway.clone())
                .into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .into_future(),
    );
    let (tenant_ready_sender, tenant_ready) = tokio::sync::oneshot::channel();
    let (run_ready_sender, run_ready) = tokio::sync::oneshot::channel();
    let tenant_client = tokio::spawn(serve_client(
        address,
        "native-a",
        "tenant-client",
        tenant_ready_sender,
    ));
    let run_client = tokio::spawn(serve_client(
        address,
        "native-run",
        "run-client",
        run_ready_sender,
    ));
    tenant_ready.await.unwrap();
    run_ready.await.unwrap();

    let request = |scope: RelayScope, dispatch_id: &str| {
        let plane = gateway.data_plane().clone();
        let router = Arc::clone(&router);
        let dispatch_id = dispatch_id.to_owned();
        tokio::task::spawn_blocking(move || {
            RelayOutbound::new(&router, plane.as_ref(), plane.as_ref()).request(
                &OutboundRoute::RelayRequired(RelayRouteConfig {
                    scope,
                    required_capabilities: vec!["native_http".into()],
                    egress_labels: vec!["controlled".into()],
                    affinity_client_id: None,
                }),
                dispatch_id,
                OutboundRequest {
                    method: "GET".into(),
                    target: "https://target.example/data".into(),
                    headers: vec![],
                    body: vec![],
                    egress_label: "controlled".into(),
                    websocket: false,
                    origin: None,
                },
                1,
            )
        })
    };
    let tenant_result = request(RelayScope::new("tenant", None), "tenant-dispatch")
        .await
        .unwrap()
        .unwrap();
    let run_result = request(
        RelayScope::new("tenant", Some("run-a".into())),
        "run-dispatch",
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        tenant_result.headers,
        vec![("x-relay-client".into(), "tenant-client".into())]
    );
    assert_eq!(
        run_result.headers,
        vec![("x-relay-client".into(), "run-client".into())]
    );
    tenant_client.await.unwrap();
    run_client.await.unwrap();
    server.abort();
}

#[tokio::test]
async fn wss_client_bridges_persistent_websocket_frames() {
    let registry = LiveClientRegistry::default();
    let router = Arc::new(RelayRouter::new(
        registry.clone(),
        Arc::new(Tokens),
        "issuer",
        "aud",
        StreamLimits::default(),
    ));
    let gateway = Gateway::new(
        GatewayConfig::default(),
        Arc::new(NativeVerifier),
        Arc::new(Sessions),
        Arc::new(Policies),
        Arc::new(Enricher),
        registry,
    )
    .with_router(router.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(
        axum::serve(
            listener,
            wss::router(gateway.clone())
                .into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .into_future(),
    );
    let (ready_sender, ready) = tokio::sync::oneshot::channel();
    let client = tokio::spawn(async move {
        let mut request = format!("ws://{address}/v1/relay")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("origin", "https://host.example".parse().unwrap());
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        send(
            &mut socket,
            RelayMessage::Hello {
                client_kind: ClientKind::Native,
                capabilities: Capabilities {
                    native_http: true,
                    native_tcp: true,
                    native_websocket: true,
                    ..Capabilities::default()
                },
            },
        )
        .await;
        send(
            &mut socket,
            RelayMessage::Enroll {
                enrollment_jwt: "native-a".into(),
            },
        )
        .await;
        let RelayMessage::EnrollmentAccepted {
            gateway_session, ..
        } = receive(&mut socket).await
        else {
            panic!("native client was not enrolled")
        };
        ready_sender.send(()).unwrap();
        let RelayMessage::ExecuteRequest { dispatch_id, .. } = receive(&mut socket).await else {
            panic!("gateway did not dispatch WebSocket work")
        };
        send(
            &mut socket,
            RelayMessage::ResponseMetadata {
                dispatch_id: dispatch_id.clone(),
                status: 101,
                headers: vec![],
            }
            .authenticated(gateway_session.clone(), 0),
        )
        .await;
        let RelayMessage::WebSocketFrame { mut frame } = receive(&mut socket).await else {
            panic!("gateway did not forward a WebSocket frame")
        };
        frame.direction = WebSocketDirection::Response;
        send(
            &mut socket,
            RelayMessage::WebSocketFrame { frame }.authenticated(gateway_session, 1),
        )
        .await;
    });
    ready.await.unwrap();
    let plane = gateway.data_plane().clone();
    let result = tokio::task::spawn_blocking(move || {
        let mut socket = RelayOutbound::new(&router, plane.as_ref(), plane.as_ref())
            .with_websocket_transport(plane.as_ref())
            .websocket(
                &OutboundRoute::RelayRequired(RelayRouteConfig {
                    scope: RelayScope::new("tenant", None),
                    required_capabilities: vec!["native_websocket".into()],
                    egress_labels: vec!["controlled".into()],
                    affinity_client_id: None,
                }),
                "websocket-dispatch".into(),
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
            )?;
        socket.send(WebSocketFrame {
            dispatch_id: "ignored".into(),
            direction: WebSocketDirection::Request,
            sequence: 0,
            opcode: WebSocketOpcode::Text,
            payload_base64: "aGVsbG8=".into(),
            close_code: None,
            close_reason: None,
            terminal: false,
        })?;
        socket.receive()
    })
    .await
    .unwrap()
    .unwrap()
    .unwrap();
    assert_eq!(result.direction, WebSocketDirection::Response);
    assert_eq!(result.opcode, WebSocketOpcode::Text);
    assert_eq!(result.payload_base64, "aGVsbG8=");
    client.await.unwrap();
    server.abort();
}

#[tokio::test]
async fn wss_client_bridges_raw_tcp_and_write_half_close() {
    let registry = LiveClientRegistry::default();
    let router = Arc::new(RelayRouter::new(
        registry.clone(),
        Arc::new(Tokens),
        "issuer",
        "aud",
        StreamLimits::default(),
    ));
    let gateway = Gateway::new(
        GatewayConfig::default(),
        Arc::new(NativeVerifier),
        Arc::new(Sessions),
        Arc::new(Policies),
        Arc::new(Enricher),
        registry,
    )
    .with_router(router.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(
        axum::serve(
            listener,
            wss::router(gateway.clone())
                .into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .into_future(),
    );
    let (ready_sender, ready) = tokio::sync::oneshot::channel();
    let client = tokio::spawn(async move {
        let mut request = format!("ws://{address}/v1/relay")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("origin", "https://host.example".parse().unwrap());
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        send(
            &mut socket,
            RelayMessage::Hello {
                client_kind: ClientKind::Native,
                capabilities: Capabilities {
                    native_http: true,
                    native_tcp: true,
                    native_websocket: true,
                    ..Capabilities::default()
                },
            },
        )
        .await;
        send(
            &mut socket,
            RelayMessage::Enroll {
                enrollment_jwt: "native-a".into(),
            },
        )
        .await;
        let RelayMessage::EnrollmentAccepted {
            gateway_session, ..
        } = receive(&mut socket).await
        else {
            panic!("native client was not enrolled")
        };
        ready_sender.send(()).unwrap();
        let RelayMessage::OpenTcp {
            dispatch_id,
            authority,
            ..
        } = receive(&mut socket).await
        else {
            panic!("gateway did not open TCP")
        };
        assert_eq!(authority, "target.example:443");
        send(
            &mut socket,
            RelayMessage::RawTcpOpened {
                dispatch_id: dispatch_id.clone(),
            }
            .authenticated(gateway_session.clone(), 0),
        )
        .await;
        let RelayMessage::StreamChunk {
            data_base64,
            direction: product_os_relay::protocol::StreamDirection::Request,
            ..
        } = receive(&mut socket).await
        else {
            panic!("gateway did not forward TCP bytes")
        };
        assert_eq!(data_base64, "cmVxdWVzdA==");
        let RelayMessage::RawTcp {
            operation: product_os_relay::protocol::RawTcpOperation::HalfCloseWrite,
            ..
        } = receive(&mut socket).await
        else {
            panic!("gateway did not half-close TCP writes")
        };
        let RelayMessage::RawTcp {
            operation: product_os_relay::protocol::RawTcpOperation::Read,
            ..
        } = receive(&mut socket).await
        else {
            panic!("gateway did not request TCP read")
        };
        send(
            &mut socket,
            RelayMessage::StreamChunk {
                dispatch_id: dispatch_id.clone(),
                direction: product_os_relay::protocol::StreamDirection::Response,
                sequence: 0,
                data_base64: "cmVzcG9uc2U=".into(),
            }
            .authenticated(gateway_session.clone(), 1),
        )
        .await;
        let RelayMessage::RawTcp {
            operation: product_os_relay::protocol::RawTcpOperation::Close,
            ..
        } = receive(&mut socket).await
        else {
            panic!("gateway did not close TCP")
        };
    });
    ready.await.unwrap();
    let plane = gateway.data_plane().clone();
    let reply = tokio::task::spawn_blocking(move || {
        let mut stream = RelayOutbound::new(&router, plane.as_ref(), plane.as_ref()).stream(
            &OutboundRoute::RelayRequired(RelayRouteConfig {
                scope: RelayScope::new("tenant", None),
                required_capabilities: vec!["native_tcp".into()],
                egress_labels: vec!["controlled".into()],
                affinity_client_id: None,
            }),
            "tcp-dispatch".into(),
            "target.example:443",
            "controlled",
            1,
        )?;
        stream.write(b"request")?;
        stream.shutdown_write()?;
        let reply = stream.read(64)?;
        stream.close()?;
        Ok::<_, RelayError>(reply)
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(reply, b"response");
    client.await.unwrap();
    server.abort();
}

/// Proves the production-shaped UDP pipe rather than only the mobile client's local socket:
/// gateway route assignment -> authenticated WSS -> selected native participant -> WSS response.
/// This is the same association used by SOCKS5 UDP ASSOCIATE and therefore browser QUIC traffic.
#[tokio::test]
async fn wss_client_bridges_raw_udp_datagrams() {
    let registry = LiveClientRegistry::default();
    let router = Arc::new(RelayRouter::new(
        registry.clone(),
        Arc::new(Tokens),
        "issuer",
        "aud",
        StreamLimits::default(),
    ));
    let gateway = Gateway::new(
        GatewayConfig::default(),
        Arc::new(NativeUdpVerifier),
        Arc::new(Sessions),
        Arc::new(Policies),
        Arc::new(Enricher),
        registry,
    )
    .with_router(router.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(
        axum::serve(
            listener,
            wss::router(gateway.clone())
                .into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .into_future(),
    );
    let (ready_sender, ready) = tokio::sync::oneshot::channel();
    let client = tokio::spawn(async move {
        let mut request = format!("ws://{address}/v1/relay")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("origin", "https://host.example".parse().unwrap());
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        send(
            &mut socket,
            RelayMessage::Hello {
                client_kind: ClientKind::Native,
                capabilities: Capabilities {
                    native_http: true,
                    native_tcp: true,
                    native_udp: true,
                    native_websocket: true,
                    ..Capabilities::default()
                },
            },
        )
        .await;
        send(
            &mut socket,
            RelayMessage::Enroll {
                enrollment_jwt: "native-a".into(),
            },
        )
        .await;
        let RelayMessage::EnrollmentAccepted {
            gateway_session, ..
        } = receive(&mut socket).await
        else {
            panic!("native UDP client was not enrolled")
        };
        ready_sender.send(()).unwrap();
        let RelayMessage::OpenUdp {
            dispatch_id,
            authority,
            ..
        } = receive(&mut socket).await
        else {
            panic!("gateway did not open UDP")
        };
        assert_eq!(authority, "quic-target.example:443");
        send(
            &mut socket,
            RelayMessage::UdpOpened {
                dispatch_id: dispatch_id.clone(),
            }
            .authenticated(gateway_session.clone(), 0),
        )
        .await;
        let RelayMessage::UdpDatagram {
            dispatch_id: received,
            direction: product_os_relay::protocol::StreamDirection::Request,
            sequence,
            data_base64,
        } = receive(&mut socket).await
        else {
            panic!("gateway did not forward UDP datagram")
        };
        assert_eq!(received, dispatch_id);
        assert_eq!(sequence, 0);
        assert_eq!(data_base64, "cXVpYy1mbGlnaHQ=");
        send(
            &mut socket,
            RelayMessage::UdpDatagram {
                dispatch_id,
                direction: product_os_relay::protocol::StreamDirection::Response,
                sequence: 0,
                data_base64: "cmV0dXJuLWZsaWdodA==".into(),
            }
            .authenticated(gateway_session, 1),
        )
        .await;
        let RelayMessage::Cancel {
            dispatch_id: cancelled,
            ..
        } = receive(&mut socket).await
        else {
            panic!("gateway did not close UDP association")
        };
        assert_eq!(cancelled, received);
    });
    ready.await.unwrap();
    let plane = gateway.data_plane().clone();
    let reply = tokio::task::spawn_blocking(move || {
        let mut datagram = RelayOutbound::new(&router, plane.as_ref(), plane.as_ref())
            .with_datagram_transport(plane.as_ref())
            .datagram(
                &OutboundRoute::RelayRequired(RelayRouteConfig {
                    scope: RelayScope::new("tenant", None),
                    required_capabilities: vec!["native_udp".into()],
                    egress_labels: vec!["controlled".into()],
                    affinity_client_id: None,
                }),
                "udp-dispatch".into(),
                "quic-target.example:443",
                "controlled",
                1,
            )?;
        datagram.send(b"quic-flight")?;
        let reply = datagram.receive(512)?;
        datagram.close()?;
        Ok::<_, RelayError>(reply)
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(reply, b"return-flight");
    client.await.unwrap();
    server.abort();
}

/// A UDP target may send independently of the local application's next packet. This proves the
/// production ingress-agent path forwards that target-initiated datagram through the gateway
/// after the association has opened, rather than modelling UDP as DNS-style request/response.
#[tokio::test]
async fn ingress_udp_forwards_target_initiated_datagrams_while_idle() {
    let registry = LiveClientRegistry::default();
    let router = Arc::new(RelayRouter::new(
        registry.clone(),
        Arc::new(Tokens),
        "issuer",
        "aud",
        StreamLimits::default(),
    ));
    let gateway = Gateway::new(
        GatewayConfig::default(),
        Arc::new(NativeUdpVerifier),
        Arc::new(Sessions),
        Arc::new(Policies),
        Arc::new(Enricher),
        registry,
    )
    .with_router(router);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(
        axum::serve(
            listener,
            wss::router(gateway).into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .into_future(),
    );

    let (native_ready_tx, native_ready) = tokio::sync::oneshot::channel();
    let (native_release_tx, native_release) = tokio::sync::oneshot::channel();
    let native = tokio::spawn(async move {
        let mut request = format!("ws://{address}/v1/relay")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("origin", "https://host.example".parse().unwrap());
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        send(
            &mut socket,
            RelayMessage::Hello {
                client_kind: ClientKind::Native,
                capabilities: Capabilities {
                    native_http: true,
                    native_tcp: true,
                    native_udp: true,
                    native_websocket: true,
                    ..Capabilities::default()
                },
            },
        )
        .await;
        send(
            &mut socket,
            RelayMessage::Enroll {
                enrollment_jwt: "native-a".into(),
            },
        )
        .await;
        let RelayMessage::EnrollmentAccepted {
            gateway_session, ..
        } = receive(&mut socket).await
        else {
            panic!("native UDP participant was not enrolled")
        };
        native_ready_tx.send(()).unwrap();
        let RelayMessage::OpenUdp { dispatch_id, .. } = receive(&mut socket).await else {
            panic!("gateway did not request the native UDP target")
        };
        send(
            &mut socket,
            RelayMessage::UdpOpened {
                dispatch_id: dispatch_id.clone(),
            }
            .authenticated(gateway_session.clone(), 0),
        )
        .await;
        // Deliberately send this before seeing any `UdpDatagram::Request` from the ingress.
        send(
            &mut socket,
            RelayMessage::UdpDatagram {
                dispatch_id,
                direction: product_os_relay::protocol::StreamDirection::Response,
                sequence: 0,
                data_base64: "c2VydmVyLWZpcnN0".into(),
            }
            .authenticated(gateway_session, 1),
        )
        .await;
        // Keep the sender half alive until the ingress observes the queued
        // datagram. Dropping it immediately can race the server's split WSS
        // reader and turn this into a transport-close test instead.
        let _ = native_release.await;
    });
    native_ready.await.unwrap();

    let mut request = format!("ws://{address}/v1/relay")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("origin", "https://host.example".parse().unwrap());
    let (mut ingress, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    send(
        &mut ingress,
        RelayMessage::Hello {
            client_kind: ClientKind::Native,
            capabilities: Capabilities {
                agent_ingress: true,
                ..Capabilities::default()
            },
        },
    )
    .await;
    send(
        &mut ingress,
        RelayMessage::Enroll {
            enrollment_jwt: "ingress-agent".into(),
        },
    )
    .await;
    let RelayMessage::EnrollmentAccepted {
        gateway_session, ..
    } = receive(&mut ingress).await
    else {
        panic!("ingress agent was not enrolled")
    };
    let dispatch_id = "idle-udp".to_string();
    send(
        &mut ingress,
        RelayMessage::Dispatch {
            dispatch_id: dispatch_id.clone(),
            attempt: 0,
            method: "UDP".into(),
            path: "target.example:443".into(),
            egress_label: "controlled".into(),
            source_application_id: None,
            affinity_client_id: Some("client-a".into()),
        }
        .authenticated(gateway_session.clone(), 0),
    )
    .await;
    let RelayMessage::DispatchAssigned { relay_token, .. } = receive(&mut ingress).await else {
        panic!("gateway did not assign the native participant")
    };
    send(
        &mut ingress,
        RelayMessage::OpenUdp {
            dispatch_id: dispatch_id.clone(),
            relay_token,
            authority: "target.example:443".into(),
            deadline_ms: 30_000,
        }
        .authenticated(gateway_session, 1),
    )
    .await;
    let RelayMessage::UdpOpened {
        dispatch_id: opened,
    } = receive(&mut ingress).await
    else {
        panic!("gateway did not confirm UDP association open")
    };
    assert_eq!(opened, dispatch_id);
    let target_datagram = tokio::time::timeout(Duration::from_secs(2), receive(&mut ingress))
        .await
        .expect("target-initiated UDP datagram did not arrive at idle ingress");
    let RelayMessage::UdpDatagram {
        dispatch_id: received,
        direction,
        sequence,
        data_base64,
    } = target_datagram
    else {
        panic!("gateway did not forward a target UDP datagram")
    };
    assert_eq!(received, dispatch_id);
    assert_eq!(
        direction,
        product_os_relay::protocol::StreamDirection::Response
    );
    assert_eq!(sequence, 0);
    assert_eq!(data_base64, "c2VydmVyLWZpcnN0");
    let _ = native_release_tx.send(());
    native.await.unwrap();
    server.abort();
}
