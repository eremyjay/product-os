//! HTTPS server implementation module
//!
//! This module provides the HTTPS (TLS-secured) server implementation using Hyper,
//! Tokio, and Rustls.
//!
//! # Overview
//!
//! The HTTPS server creates a TLS-secured TCP listener that handles incoming
//! connections with full TLS handshake support. It uses Rustls for modern,
//! safe TLS implementation.
//!
//! # Features
//!
//! - **TLS 1.2/1.3**: Modern TLS protocol support via Rustls
//! - **ALPN**: Application-Layer Protocol Negotiation for HTTP/2 and HTTP/1.1
//! - **Connection Info**: Optional extraction of client connection information
//! - **Certificate Flexibility**: Support for self-signed and CA-signed certificates
//!
//! # ALPN Configuration
//!
//! The server is configured to prefer HTTP/2 over HTTP/1.1 via ALPN negotiation.
//!
//! # Requirements
//!
//! This module requires both `tls` and `executor_tokio` features to be enabled.

#![cfg(all(feature = "tls", feature = "executor_tokio"))]

use std::prelude::v1::*;

#[cfg(feature = "framework_axum")]
use core::error::Error;
use std::sync;

#[cfg(feature = "framework_axum")]
use hyper::service::Service;
#[cfg(feature = "framework_axum")]
use product_os_async_executor::{Executor, TokioExecutor};
#[cfg(feature = "framework_axum")]
use product_os_log_trace::LogTrace;
#[cfg(feature = "framework_axum")]
use product_os_net::SocketAddr;
#[cfg(feature = "framework_axum")]
use product_os_router::backend::{Request, Router, Service as RouterService};
use product_os_security::certificates::{
    CertificateDer, Certificates, CertificatesFormat, PrivateKeyDer, PrivatePkcs8KeyDer,
};
use rustls::pki_types::pem::PemObject;
use rustls::ServerConfig;

/// Creates an HTTPS server bound to the given socket address using the Tokio runtime.
///
/// # Arguments
///
/// * `socket_address` - The address and port to bind to
/// * `certs` - Optional TLS certificates (will generate self-signed if None)
/// * `router` - The axum router to handle requests
/// * `with_connect_info` - Whether to extract connection info for handlers
///
/// # Errors
///
/// Returns an error if TLS configuration fails or the TCP listener cannot bind.
#[cfg(feature = "framework_axum")]
#[allow(dead_code)] // Used by the default ProductOSServer HTTPS configuration.
pub async fn create_https_tokio_service(
    socket_address: SocketAddr,
    certs: Option<Certificates>,
    router: Router,
    with_connect_info: bool,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    create_https_tokio_service_with_alpn(
        socket_address,
        certs,
        router,
        with_connect_info,
        vec![b"h2".to_vec(), b"http/1.1".to_vec()],
    )
    .await
}

/// Creates a Tokio HTTPS service with an explicit TLS ALPN protocol list.
///
/// Browser WebSocket endpoints should normally offer only `http/1.1`: browser WebSocket clients
/// use an HTTP/1.1 `GET` upgrade, while Axum's HTTP/2 WebSocket support expects extended CONNECT.
#[cfg(feature = "framework_axum")]
pub async fn create_https_tokio_service_with_alpn(
    socket_address: SocketAddr,
    certs: Option<Certificates>,
    router: Router,
    with_connect_info: bool,
    alpn_protocols: Vec<Vec<u8>>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    create_https_tokio_service_with_alpn_and_log_trace(
        socket_address,
        certs,
        router,
        with_connect_info,
        alpn_protocols,
        LogTrace::noop(),
    )
    .await
}

/// Creates a Tokio HTTPS service with an explicit event hook.
#[cfg(feature = "framework_axum")]
pub async fn create_https_tokio_service_with_alpn_and_log_trace(
    socket_address: SocketAddr,
    certs: Option<Certificates>,
    router: Router,
    with_connect_info: bool,
    alpn_protocols: Vec<Vec<u8>>,
    log_trace: LogTrace,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    create_https_tokio_service_with_alpn_and_log_trace_with_shutdown(
        socket_address,
        certs,
        router,
        with_connect_info,
        alpn_protocols,
        log_trace,
        None,
    )
    .await
}

#[cfg(feature = "framework_axum")]
/// Serve with an optional owned connection-drain control.
pub async fn create_https_tokio_service_with_alpn_and_log_trace_with_shutdown(
    socket_address: SocketAddr,
    certs: Option<Certificates>,
    router: Router,
    with_connect_info: bool,
    alpn_protocols: Vec<Vec<u8>>,
    log_trace: LogTrace,
    shutdown: Option<crate::ServerShutdown>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    create_https_with_mode(
        socket_address,
        certs,
        router,
        with_connect_info,
        alpn_protocols,
        log_trace,
        shutdown,
        crate::TlsMode::Quantum,
        None,
    )
    .await
}

#[cfg(feature = "framework_axum")]
pub(crate) async fn create_https_with_mode(
    socket_address: SocketAddr,
    certs: Option<Certificates>,
    router: Router,
    with_connect_info: bool,
    alpn_protocols: Vec<Vec<u8>>,
    log_trace: LogTrace,
    shutdown: Option<crate::ServerShutdown>,
    mode: crate::TlsMode,
    policy: Option<crate::response_advertisement::Advertisement>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    create_https_with_mode_readiness(
        socket_address,
        certs,
        router,
        with_connect_info,
        alpn_protocols,
        log_trace,
        shutdown,
        mode,
        policy,
        None,
    )
    .await
}

#[cfg(feature = "framework_axum")]
pub(crate) async fn create_https_with_mode_readiness(
    socket_address: SocketAddr,
    certs: Option<Certificates>,
    router: Router,
    with_connect_info: bool,
    alpn_protocols: Vec<Vec<u8>>,
    log_trace: LogTrace,
    shutdown: Option<crate::ServerShutdown>,
    mode: crate::TlsMode,
    policy: Option<crate::response_advertisement::Advertisement>,
    readiness: Option<tokio::sync::oneshot::Sender<Result<(), std::io::Error>>>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let tls_config = match create_rustls_config_with_mode(certs, alpn_protocols, mode) {
        Ok(tls_config) => tls_config,
        Err(error) => {
            crate::events::emit_connection_failed(
                &log_trace,
                "https",
                "tls_config",
                "configuration_error",
            );
            if let Some(readiness) = readiness {
                let _ = readiness.send(Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("HTTPS TLS configuration failed: {error}"),
                )));
            }
            return Err(error);
        }
    };
    let listener = match tokio::net::TcpListener::bind(socket_address).await {
        Ok(listener) => listener,
        Err(error) => {
            crate::events::emit_connection_io_failed(&log_trace, "https", "bind", &error);
            if let Some(readiness) = readiness {
                let _ = readiness.send(Err(std::io::Error::new(
                    error.kind(),
                    format!("HTTPS listener bind failed: {error}"),
                )));
            }
            return Err(Box::new(error));
        }
    };
    if let Some(readiness) = readiness {
        let _ = readiness.send(Ok(()));
    }
    serve_https_on_listener(
        listener,
        socket_address,
        tls_config,
        router,
        with_connect_info,
        log_trace,
        shutdown,
        policy,
    )
    .await
}

/// Serve an already-bound HTTPS listener with a prepared TLS configuration.
#[cfg(feature = "framework_axum")]
pub(crate) async fn serve_https_on_listener(
    listener: tokio::net::TcpListener,
    socket_address: SocketAddr,
    tls_config: sync::Arc<ServerConfig>,
    router: Router,
    with_connect_info: bool,
    log_trace: LogTrace,
    shutdown: Option<crate::ServerShutdown>,
    advertisement: Option<crate::response_advertisement::Advertisement>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let tls_acceptor = tokio_rustls::TlsAcceptor::from(tls_config);
    crate::events::emit_bound_listener(
        &log_trace,
        "https",
        socket_address.port(),
        with_connect_info,
        &listener,
    );
    let tcp_shutdown = shutdown.clone();
    let tcp_io = crate::tcp_io_registry::TcpIoRegistry::default();
    let mut listener_observation =
        crate::listener_task_observation::ListenerObservation::with_shutdown(
            log_trace.clone(),
            "https",
            shutdown,
        );

    match with_connect_info {
        true => {
            let router_service = router
                .clone()
                .into_make_service_with_connect_info::<SocketAddr>();
            let make_service = hyper_util::service::TowerToHyperService::new(router_service);

            loop {
                let Some((cnx, addr)) = listener_observation.accept(&listener).await else {
                    break;
                };
                let tls_acceptor = tls_acceptor.clone();
                let advertisement = advertisement.clone();
                let connection_permit = match advertisement
                    .as_ref()
                    .map(|a| a.connection_permit())
                    .transpose()
                {
                    Ok(permit) => permit,
                    Err(()) => continue,
                };
                let cnx = tcp_io.track(cnx, connection_permit);
                let make_service = make_service.clone();
                let connection_log_trace = log_trace.clone();

                let connection_id = crate::ConnectionId::next();
                let shutdown = listener_observation.shutdown_handle();
                let _ = listener_observation.spawn(connection_id, async move {
                    // Bind ConnectInfo to this accepted peer, never to the listener address.
                    let tower_service = match make_service.call(addr).await {
                        Ok(service) => service,
                        Err(_) => {
                            crate::events::emit_connection_failed_for_connection(
                                &connection_log_trace,
                                connection_id.map(crate::ConnectionId::identifier),
                                "https",
                                "service",
                                "service_error",
                            );
                            return;
                        }
                    };
                    let handshake = tls_acceptor.accept(cnx);
                    let handshake = async {
                        if let Some(policy) = &advertisement {
                            tokio::time::timeout(
                                std::time::Duration::from_secs(
                                    policy.settings().handshake_timeout_secs,
                                ),
                                handshake,
                            )
                            .await
                            .map_err(|_| {
                                std::io::Error::new(
                                    std::io::ErrorKind::TimedOut,
                                    "TLS handshake timed out",
                                )
                            })?
                        } else {
                            handshake.await
                        }
                    }
                    .await;
                    let stream = match handshake {
                        Ok(s) => s,
                        Err(error) => {
                            crate::events::emit_tls_handshake_failed(
                                &connection_log_trace,
                                connection_id.map(crate::ConnectionId::identifier),
                                "https",
                                &error,
                            );
                            return;
                        }
                    };

                    let stream = hyper_util::rt::TokioIo::new(stream);

                    let service_log_trace = connection_log_trace.clone();
                    let connection_policy = advertisement.clone();
                    let hyper_service = hyper::service::service_fn(
                        move |request: Request<hyper::body::Incoming>| {
                            let advertisement = advertisement.clone();
                            let context =
                                crate::response_body_observation::HttpContext::from_request(
                                    &request,
                                )
                                .with_connection(connection_id)
                                .with_limits(advertisement.as_ref().map(|p| p.settings()));
                            let trace = service_log_trace.clone();
                            let mut request = request.map(|body| {
                                crate::request_body_observation::observe_body(
                                    body,
                                    trace.clone(),
                                    context.clone(),
                                )
                            });
                            context.mark_request(&mut request);
                            request.extensions_mut().insert(context.correlation);
                            if let Some(id) = connection_id {
                                request.extensions_mut().insert(id);
                            }
                            let allowed = advertisement
                                .as_ref()
                                .map_or(true, |a| a.headers_allowed(&request));
                            let too_large = advertisement
                                .as_ref()
                                .is_some_and(|p| p.request_too_large(&request));
                            let permit = advertisement
                                .as_ref()
                                .map(|a| a.request_permit())
                                .transpose();
                            let response = (allowed && !too_large && permit.is_ok()).then(|| {
                                crate::request_service_observation::observe_service(
                                    || tower_service.clone().call(request),
                                    trace.clone(),
                                    context.clone(),
                                )
                            });
                            async move {
                                let response = match response {
                                    Some(response) => response.await,
                                    None => Ok(hyper::Response::builder()
                                        .status(if too_large {
                                            413
                                        } else if allowed {
                                            503
                                        } else {
                                            431
                                        })
                                        .body(axum::body::Body::empty())
                                        .unwrap()),
                                };
                                let permit = permit.ok().flatten();
                                response.map(|mut response| {
                                    if let Some(advertisement) = advertisement {
                                        advertisement.apply(&mut response);
                                    }
                                    crate::response_body_observation::observe_response(
                                        response,
                                        trace,
                                        context.clone(),
                                    )
                                    .map(|body| body.with_permit(permit))
                                })
                            }
                        },
                    );

                    match TokioExecutor::context_sync() {
                        Ok(executor) => {
                            let mut builder =
                                hyper_util::server::conn::auto::Builder::new(executor);
                            builder.http2().enable_connect_protocol();
                            if let Some(advertisement) = &connection_policy {
                                advertisement.configure(&mut builder);
                            }
                            let activity =
                                crate::listener_task_observation::ConnectionActivity::new();
                            let idle_timeout = connection_policy.as_ref().map(|p| {
                                std::time::Duration::from_secs(p.settings().idle_timeout_secs)
                            });
                            let result = crate::listener_task_observation::serve_with_idle(
                                shutdown,
                                builder.serve_connection_with_upgrades(stream, {
                                    crate::listener_task_observation::ActivityService::new(
                                        hyper_service,
                                        activity.clone(),
                                    )
                                }),
                                activity,
                                idle_timeout,
                            )
                            .await;
                            if let Err(error) = result {
                                crate::events::emit_connection_serve_failed(
                                    &connection_log_trace,
                                    connection_id.map(crate::ConnectionId::identifier),
                                    "https",
                                    error.as_ref(),
                                );
                            }
                        }
                        Err(_) => crate::events::emit_connection_failed_for_connection(
                            &connection_log_trace,
                            connection_id.map(crate::ConnectionId::identifier),
                            "https",
                            "executor",
                            "runtime_unavailable",
                        ),
                    }
                });
            }
        }
        false => {
            let tower_service = router;

            loop {
                let Some((cnx, _)) = listener_observation.accept(&listener).await else {
                    break;
                };
                let tls_acceptor = tls_acceptor.clone();
                let advertisement = advertisement.clone();
                let connection_permit = match advertisement
                    .as_ref()
                    .map(|a| a.connection_permit())
                    .transpose()
                {
                    Ok(permit) => permit,
                    Err(()) => continue,
                };
                let cnx = tcp_io.track(cnx, connection_permit);
                let tower_service = tower_service.clone();
                let connection_log_trace = log_trace.clone();

                let connection_id = crate::ConnectionId::next();
                let shutdown = listener_observation.shutdown_handle();
                let _ = listener_observation.spawn(connection_id, async move {
                    let handshake = tls_acceptor.accept(cnx);
                    let handshake = async {
                        if let Some(policy) = &advertisement {
                            tokio::time::timeout(
                                std::time::Duration::from_secs(
                                    policy.settings().handshake_timeout_secs,
                                ),
                                handshake,
                            )
                            .await
                            .map_err(|_| {
                                std::io::Error::new(
                                    std::io::ErrorKind::TimedOut,
                                    "TLS handshake timed out",
                                )
                            })?
                        } else {
                            handshake.await
                        }
                    }
                    .await;
                    let stream = match handshake {
                        Ok(stream) => stream,
                        Err(error) => {
                            crate::events::emit_tls_handshake_failed(
                                &connection_log_trace,
                                connection_id.map(crate::ConnectionId::identifier),
                                "https",
                                &error,
                            );
                            return;
                        }
                    };

                    let stream = hyper_util::rt::TokioIo::new(stream);

                    let service_log_trace = connection_log_trace.clone();
                    let connection_policy = advertisement.clone();
                    let hyper_service = hyper::service::service_fn(
                        move |request: Request<hyper::body::Incoming>| {
                            let advertisement = advertisement.clone();
                            let context =
                                crate::response_body_observation::HttpContext::from_request(
                                    &request,
                                )
                                .with_connection(connection_id)
                                .with_limits(advertisement.as_ref().map(|p| p.settings()));
                            let trace = service_log_trace.clone();
                            let mut request = request.map(|body| {
                                crate::request_body_observation::observe_body(
                                    body,
                                    trace.clone(),
                                    context.clone(),
                                )
                            });
                            context.mark_request(&mut request);
                            request.extensions_mut().insert(context.correlation);
                            if let Some(id) = connection_id {
                                request.extensions_mut().insert(id);
                            }
                            let allowed = advertisement
                                .as_ref()
                                .map_or(true, |a| a.headers_allowed(&request));
                            let too_large = advertisement
                                .as_ref()
                                .is_some_and(|p| p.request_too_large(&request));
                            let permit = advertisement
                                .as_ref()
                                .map(|a| a.request_permit())
                                .transpose();
                            let response = (allowed && !too_large && permit.is_ok()).then(|| {
                                crate::request_service_observation::observe_service(
                                    || tower_service.clone().call(request),
                                    trace.clone(),
                                    context.clone(),
                                )
                            });
                            async move {
                                let response = match response {
                                    Some(response) => response.await,
                                    None => Ok(hyper::Response::builder()
                                        .status(if too_large {
                                            413
                                        } else if allowed {
                                            503
                                        } else {
                                            431
                                        })
                                        .body(axum::body::Body::empty())
                                        .unwrap()),
                                };
                                let permit = permit.ok().flatten();
                                response.map(|mut response| {
                                    if let Some(advertisement) = advertisement {
                                        advertisement.apply(&mut response);
                                    }
                                    crate::response_body_observation::observe_response(
                                        response,
                                        trace,
                                        context.clone(),
                                    )
                                    .map(|body| body.with_permit(permit))
                                })
                            }
                        },
                    );

                    match TokioExecutor::context_sync() {
                        Ok(executor) => {
                            let mut builder =
                                hyper_util::server::conn::auto::Builder::new(executor);
                            builder.http2().enable_connect_protocol();
                            if let Some(advertisement) = &connection_policy {
                                advertisement.configure(&mut builder);
                            }
                            let activity =
                                crate::listener_task_observation::ConnectionActivity::new();
                            let idle_timeout = connection_policy.as_ref().map(|p| {
                                std::time::Duration::from_secs(p.settings().idle_timeout_secs)
                            });
                            let result = crate::listener_task_observation::serve_with_idle(
                                shutdown,
                                builder.serve_connection_with_upgrades(stream, {
                                    crate::listener_task_observation::ActivityService::new(
                                        hyper_service,
                                        activity.clone(),
                                    )
                                }),
                                activity,
                                idle_timeout,
                            )
                            .await;
                            if let Err(error) = result {
                                crate::events::emit_connection_serve_failed(
                                    &connection_log_trace,
                                    connection_id.map(crate::ConnectionId::identifier),
                                    "https",
                                    error.as_ref(),
                                );
                            }
                        }
                        Err(_) => crate::events::emit_connection_failed_for_connection(
                            &connection_log_trace,
                            connection_id.map(crate::ConnectionId::identifier),
                            "https",
                            "executor",
                            "runtime_unavailable",
                        ),
                    }
                });
            }
        }
    }
    drop(listener);
    let (result, transport_result) = tokio::join!(
        listener_observation.drain(),
        tcp_io.drain(tcp_shutdown.as_ref())
    );
    crate::tcp_io_registry::finish_drain(result, transport_result, &log_trace)?;
    Ok(())
}

/// Creates a Rustls `ServerConfig` from optional certificates.
///
/// If no certificates are provided, generates a self-signed certificate for "localhost".
///
/// # Errors
///
/// Returns an error if the certificate or key is invalid.
#[allow(dead_code)] // Used by Flow and dual-server configurations that are feature-exclusive.
pub fn create_rustls_config(
    certs: Option<Certificates>,
) -> Result<sync::Arc<ServerConfig>, Box<dyn std::error::Error + Send + Sync>> {
    create_rustls_config_with_alpn(certs, vec![b"h2".to_vec(), b"http/1.1".to_vec()])
}

/// Creates a Rustls configuration with an explicit ALPN protocol list.
pub fn create_rustls_config_with_alpn(
    certs: Option<Certificates>,
    alpn_protocols: Vec<Vec<u8>>,
) -> Result<sync::Arc<ServerConfig>, Box<dyn std::error::Error + Send + Sync>> {
    create_rustls_config_with_mode(certs, alpn_protocols, crate::config::TlsMode::Quantum)
}

/// Build a TLS configuration using the explicitly selected security policy.
pub(crate) fn create_rustls_config_with_mode(
    certs: Option<Certificates>,
    alpn_protocols: Vec<Vec<u8>>,
    mode: crate::config::TlsMode,
) -> Result<sync::Arc<ServerConfig>, Box<dyn std::error::Error + Send + Sync>> {
    let cert_data = certs.unwrap_or_else(|| {
        Certificates::new_self_signed(
            vec![],
            Some(vec![String::from("localhost"), String::from("127.0.0.1")]),
            None,
            None,
            None,
            None,
        )
    });

    let private_key = load_private_key(&cert_data)?;
    let certificates = load_certificates(&cert_data)?;

    let provider = sync::Arc::new(match mode {
        crate::config::TlsMode::Quantum => product_os_security::quantum_tls_provider(),
        crate::config::TlsMode::Classical => {
            product_os_security::classical_tls::classical_tls_provider()
        }
    });
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) })?
        .with_no_client_auth()
        .with_single_cert(certificates, private_key)
        .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) })?;

    config.alpn_protocols = alpn_protocols;
    // Keep replayable TLS early data disabled for TCP and the cloned QUIC config.
    config.max_early_data_size = 0;

    Ok(sync::Arc::new(config))
}

fn load_private_key(
    cert_data: &Certificates,
) -> Result<PrivateKeyDer<'static>, Box<dyn std::error::Error + Send + Sync>> {
    match cert_data.format {
        CertificatesFormat::Pem => PrivateKeyDer::from_pem_slice(&cert_data.private)
            .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) }),
        CertificatesFormat::Pkcs8 | CertificatesFormat::Der | CertificatesFormat::Raw => Ok(
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert_data.private.clone())),
        ),
    }
}

fn load_certificates(
    cert_data: &Certificates,
) -> Result<Vec<CertificateDer<'static>>, Box<dyn std::error::Error + Send + Sync>> {
    match cert_data.format {
        CertificatesFormat::Pem => cert_data
            .certificates
            .iter()
            .flat_map(|cert| CertificateDer::pem_slice_iter(cert))
            .map(|certificate| {
                certificate
                    .map(CertificateDer::into_owned)
                    .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) })
            })
            .collect(),
        CertificatesFormat::Pkcs8 | CertificatesFormat::Der | CertificatesFormat::Raw => {
            Ok(cert_data
                .certificates
                .iter()
                .cloned()
                .map(CertificateDer::from)
                .collect())
        }
    }
}

#[cfg(test)]
mod certificate_chain_tests {
    use super::*;

    #[test]
    fn invalid_private_key_is_reported() {
        let mut certs = Certificates::new_self_signed(
            vec![],
            Some(vec![String::from("localhost")]),
            None,
            None,
            None,
            Some(CertificatesFormat::Pem),
        );
        certs.private = b"invalid private key".to_vec();
        assert!(create_rustls_config_with_mode(
            Some(certs),
            vec![b"h3".to_vec()],
            crate::TlsMode::Quantum,
        )
        .is_err());
    }

    #[test]
    fn product_os_pq_certificate_authenticates_with_strict_provider() {
        let certs = Certificates::new_self_signed(
            vec![],
            Some(vec![String::from("localhost")]),
            None,
            None,
            None,
            Some(CertificatesFormat::Der),
        );
        let mut roots = rustls::RootCertStore::empty();
        roots
            .add(CertificateDer::from(certs.certificates[0].clone()))
            .unwrap();
        let server_config = create_rustls_config(Some(certs)).unwrap();
        let client_config = rustls::ClientConfig::builder_with_provider(sync::Arc::new(
            product_os_security::quantum_tls_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
        let mut client = rustls::ClientConnection::new(
            sync::Arc::new(client_config),
            rustls::pki_types::ServerName::try_from("localhost").unwrap(),
        )
        .unwrap();
        let mut server = rustls::ServerConnection::new(server_config).unwrap();
        for _ in 0..10 {
            let mut bytes = Vec::new();
            client.write_tls(&mut bytes).unwrap();
            let mut input = std::io::Cursor::new(bytes);
            while (input.position() as usize) < input.get_ref().len() {
                assert!(server.read_tls(&mut input).unwrap() > 0);
                server.process_new_packets().unwrap();
            }
            let mut bytes = Vec::new();
            server.write_tls(&mut bytes).unwrap();
            let mut input = std::io::Cursor::new(bytes);
            while (input.position() as usize) < input.get_ref().len() {
                assert!(client.read_tls(&mut input).unwrap() > 0);
                client.process_new_packets().unwrap();
            }
            if !client.is_handshaking() && !server.is_handshaking() {
                break;
            }
        }
        assert!(!client.is_handshaking() && !server.is_handshaking());
        assert_eq!(
            client.negotiated_key_exchange_group().unwrap().name(),
            rustls::NamedGroup::X25519MLKEM768
        );
    }

    #[test]
    fn pem_certificate_bundle_loads_every_certificate_in_chain_order() {
        let pem_bundle = b"-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n-----BEGIN CERTIFICATE-----\nBAUG\n-----END CERTIFICATE-----\n".to_vec();
        let certificate_data = Certificates {
            certificates: vec![pem_bundle],
            private: Vec::new(),
            format: CertificatesFormat::Pem,
        };

        let chain = load_certificates(&certificate_data).expect("PEM chain should load");

        assert_eq!(chain.len(), 2);
        assert_eq!(chain[0].as_ref(), &[1, 2, 3]);
        assert_eq!(chain[1].as_ref(), &[4, 5, 6]);
    }
}
