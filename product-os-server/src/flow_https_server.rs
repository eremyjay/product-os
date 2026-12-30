//! Flow-compatible HTTPS server implementation
//!
//! Serves the Flow router over TLS using rustls and hyper, without
//! going through `axum::Router`.

#![cfg(all(all(), feature = "tls", all()))]

extern crate std as real_std;
use core::error::Error;
use real_std::prelude::v1::*;
use real_std::{format, vec};

use product_os_async_executor::{Executor, TokioExecutor};
use product_os_flow::Router;
use product_os_log_trace::LogTrace;
use product_os_security::certificates::Certificates;
use real_std::net::SocketAddr;

#[cfg(any(
    feature = "pathway-service-tls-nodelay",
    feature = "tower-service-tls-nodelay"
))]
fn configure_flow_tcp_socket(connection: &tokio::net::TcpStream) -> std::io::Result<()> {
    connection.set_nodelay(true)
}

/// Creates an HTTPS server that serves a `ProductOSRouter` over TLS.
///
/// When `with_connect_info` is `true`, the peer `SocketAddr` is injected into
/// the request's extensions so handlers can extract the client address.
#[allow(dead_code)]
pub async fn create_flow_https_service<S>(
    socket_address: SocketAddr,
    certs: Option<Certificates>,
    router: Router<S>,
    with_connect_info: bool,
    log_trace: LogTrace,
) -> Result<(), Box<dyn Error + Send + Sync>>
where
    S: Clone + Send + Sync + 'static,
{
    create_flow_https_service_with_shutdown(
        socket_address,
        certs,
        router,
        with_connect_info,
        log_trace,
        None,
    )
    .await
}

/// Serve with an optional owned connection-drain control.
pub async fn create_flow_https_service_with_shutdown<S>(
    socket_address: SocketAddr,
    certs: Option<Certificates>,
    router: Router<S>,
    with_connect_info: bool,
    log_trace: LogTrace,
    shutdown: Option<crate::server_core::ServerShutdown>,
) -> Result<(), Box<dyn Error + Send + Sync>>
where
    S: Clone + Send + Sync + 'static,
{
    create_flow_https_with_mode(
        socket_address,
        certs,
        router,
        with_connect_info,
        log_trace,
        shutdown,
        crate::server_core::TlsMode::Quantum,
        None,
        vec![b"h2".to_vec(), b"http/1.1".to_vec()],
    )
    .await
}

/// Create a Flow HTTPS listener with the requested TLS mode and response policy.
pub async fn create_flow_https_with_mode<S>(
    socket_address: SocketAddr,
    certs: Option<Certificates>,
    router: Router<S>,
    with_connect_info: bool,
    log_trace: LogTrace,
    shutdown: Option<crate::server_core::ServerShutdown>,
    mode: crate::server_core::TlsMode,
    policy: Option<crate::server_core::response_advertisement::Advertisement>,
    alpn_protocols: Vec<Vec<u8>>,
) -> Result<(), Box<dyn Error + Send + Sync>>
where
    S: Clone + Send + Sync + 'static,
{
    create_flow_https_with_mode_readiness(
        socket_address,
        certs,
        router,
        with_connect_info,
        log_trace,
        shutdown,
        mode,
        policy,
        alpn_protocols,
        None,
    )
    .await
}

/// Create a Flow HTTPS listener and report listener readiness through the supplied channel.
pub async fn create_flow_https_with_mode_readiness<S>(
    socket_address: SocketAddr,
    certs: Option<Certificates>,
    router: Router<S>,
    with_connect_info: bool,
    log_trace: LogTrace,
    shutdown: Option<crate::server_core::ServerShutdown>,
    mode: crate::server_core::TlsMode,
    policy: Option<crate::server_core::response_advertisement::Advertisement>,
    alpn_protocols: Vec<Vec<u8>>,
    readiness: Option<tokio::sync::oneshot::Sender<Result<(), real_std::io::Error>>>,
) -> Result<(), Box<dyn Error + Send + Sync>>
where
    S: Clone + Send + Sync + 'static,
{
    let tls_config = match crate::server_core::tls::create_rustls_config_with_mode(
        certs,
        alpn_protocols,
        mode,
    ) {
        Ok(tls_config) => tls_config,
        Err(error) => {
            crate::server_core::events::emit_connection_failed(
                &log_trace,
                "flow_https",
                "tls_config",
                "configuration_error",
            );
            if let Some(readiness) = readiness {
                let _ = readiness.send(Err(real_std::io::Error::new(
                    real_std::io::ErrorKind::InvalidData,
                    format!("HTTPS TLS configuration failed: {error}"),
                )));
            }
            return Err(error);
        }
    };
    let listener = match tokio::net::TcpListener::bind(socket_address).await {
        Ok(listener) => listener,
        Err(error) => {
            crate::server_core::events::emit_connection_io_failed(
                &log_trace,
                "flow_https",
                "bind",
                &error,
            );
            if let Some(readiness) = readiness {
                let _ = readiness.send(Err(real_std::io::Error::new(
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
    serve_flow_https_on_listener(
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

/// Serve an already-bound Flow HTTPS listener.
pub async fn serve_flow_https_on_listener<S>(
    listener: tokio::net::TcpListener,
    socket_address: SocketAddr,
    tls_config: real_std::sync::Arc<tokio_rustls::rustls::ServerConfig>,
    router: Router<S>,
    with_connect_info: bool,
    log_trace: LogTrace,
    shutdown: Option<crate::server_core::ServerShutdown>,
    advertisement: Option<crate::server_core::response_advertisement::Advertisement>,
) -> Result<(), Box<dyn Error + Send + Sync>>
where
    S: Clone + Send + Sync + 'static,
{
    let tls_acceptor = tokio_rustls::TlsAcceptor::from(tls_config);
    crate::server_core::events::emit_bound_listener(
        &log_trace,
        "flow_https",
        socket_address.port(),
        with_connect_info,
        &listener,
    );
    #[cfg(all(feature = "ws", not(any())))]
    let upgrade_tasks = crate::server_core::listener_task_observation::UpgradeTasks::default();
    #[cfg(all(feature = "ws", not(any())))]
    let upgrade_shutdown = shutdown.clone();
    let tcp_shutdown = shutdown.clone();
    let tcp_io = crate::server_core::tcp_io_registry::TcpIoRegistry::default();
    let mut listener_observation =
        crate::server_core::listener_task_observation::ListenerObservation::with_shutdown(
            log_trace.clone(),
            "flow_https",
            shutdown,
        );

    loop {
        let Some((cnx, addr)) = listener_observation.accept(&listener).await else {
            break;
        };

        #[cfg(any(
            feature = "pathway-service-tls-nodelay",
            feature = "tower-service-tls-nodelay"
        ))]
        if let Err(error) = configure_flow_tcp_socket(&cnx) {
            crate::server_core::events::emit_connection_io_failed(
                &log_trace,
                "flow_https",
                "tcp_nodelay",
                &error,
            );
        }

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
        #[cfg(all(feature = "ws", not(any())))]
        let upgrades = upgrade_tasks.clone();
        let router = router.clone();
        let connection_log_trace = log_trace.clone();

        let connection_id = crate::server_core::ConnectionId::next();
        let shutdown = listener_observation.shutdown_handle();
        let _ = listener_observation.spawn(connection_id, async move {
            let handshake = tls_acceptor.accept(cnx);
            let handshake = async {
                if let Some(policy) = &advertisement {
                    tokio::time::timeout(
                        real_std::time::Duration::from_secs(policy.settings().handshake_timeout_secs),
                        handshake,
                    )
                    .await
                    .map_err(|_| {
                        real_std::io::Error::new(real_std::io::ErrorKind::TimedOut, "TLS handshake timed out")
                    })?
                } else {
                    handshake.await
                }
            }
            .await;
            let stream = match handshake {
                Ok(s) => s,
                Err(error) => {
                    crate::server_core::events::emit_tls_handshake_failed(
                        &connection_log_trace,
                        connection_id.map(crate::server_core::ConnectionId::identifier),
                        "flow_https",
                        &error,
                    );
                    return;
                }
            };

            let stream = hyper_util::rt::TokioIo::new(stream);
            let service_log_trace = connection_log_trace.clone();

            let connection_policy = advertisement.clone();
            let hyper_svc =
                hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
                    #[cfg(all(feature = "ws", not(any())))]
                    let upgrades = upgrades.clone();
                    #[allow(unused_mut)]
                    let advertisement = advertisement.clone();
                    let mut req = req;
                    req.extensions_mut().insert(product_os_flow::Protocol::Tls);
                    #[allow(unused_mut)]
                    let mut router = router.clone();
                    let peer_addr = addr;
                    let request_log_trace = service_log_trace.clone();
                    let response_context =
                        crate::server_core::response_body_observation::HttpContext::from_request(&req)
                            .with_connection(connection_id)
                            .with_limits(advertisement.as_ref().map(|p| p.settings()));
                    response_context.mark_request(&mut req);
                    let allowed = advertisement
                        .as_ref()
                        .map_or(true, |a| a.headers_allowed(&req));
                    let too_large = advertisement
                        .as_ref()
                        .is_some_and(|p| p.request_too_large(&req));
                    let permit = advertisement
                        .as_ref()
                        .map(|a| a.request_permit())
                        .transpose();
                    let advertisement = advertisement.clone();
                    async move {
                        if !allowed || too_large || permit.is_err() {
                            let response = hyper::Response::builder()
                                .status(if too_large {
                                    413
                                } else if allowed {
                                    503
                                } else {
                                    431
                                })
                                .body(product_os_flow::Body::empty())
                                .unwrap();
                            return Ok(crate::server_core::response_body_observation::observe_response(
                                response,
                                request_log_trace,
                                response_context,
                            ));
                        }
                        #[allow(unused_mut)]
                        let mut permit = permit.ok().flatten();
                        #[cfg(all(feature = "ws", not(any())))]
                        let upgrade = if req.method() == hyper::Method::GET
                            && hyper_tungstenite::is_upgrade_request(&req)
                        {
                            match crate::flow_websocket_upgrade::TcpUpgrade::prepare(&mut req) {
                                Ok((upgrade, adapter)) => {
                                    req.extensions_mut().insert(adapter);
                                    Some(upgrade)
                                }
                                Err(()) => {
                                    let response = hyper::Response::builder()
                                        .status(400)
                                        .body(product_os_flow::Body::empty())
                                        .unwrap();
                                    return Ok(crate::server_core::response_body_observation::observe_response(
                                        response,
                                        request_log_trace,
                                        response_context,
                                    ));
                                }
                            }
                        } else {
                            None
                        };

                        #[cfg(any())]
                        let req = req.map(|body| {
                            crate::server_core::request_body_observation::observe_body(
                                body,
                                request_log_trace.clone(),
                                response_context.clone(),
                            )
                        });
                        let (mut parts, body) = req.into_parts();
                        parts.extensions.insert(response_context.correlation);
                        if let Some(id) = connection_id {
                            parts.extensions.insert(id);
                        }
                                                let body = crate::server_core::request_body_observation::observe_flow_body(
                            body,
                            request_log_trace.clone(),
                            response_context.clone(),
                        );
                        #[cfg(any())]
                        let body = product_os_flow::Body::new(body);
                        if with_connect_info {
                            parts
                                .extensions
                                .insert(product_os_flow::ConnectInfo(peer_addr));
                        }
                        let req = hyper::Request::from_parts(parts, body);
                        #[cfg(feature = "pathway")]
                        let scope = crate::pathway_request_scope::RequestScope::new();
                        #[cfg(feature = "pathway")]
                        let observed = crate::server_core::request_service_observation::observe_service(
                            || product_os_router::pathway::Service::execute(&router, req, scope.context()),
                            request_log_trace.clone(),
                            response_context.clone(),
                        );
                        #[cfg(not(feature = "pathway"))]
                        let observed = crate::server_core::request_service_observation::observe_service(
                            || crate::tower_dispatch::dispatch(router, req),
                            request_log_trace.clone(),
                            response_context.clone(),
                        );
                        observed
                        .await
                        .map(|mut response| {
                            #[cfg(all(feature = "ws", not(any())))]
                            if let Some(upgrade) = upgrade {
                                let valid = upgrade.finish(
                                    &response,
                                    &upgrades,
                                    &mut permit,
                                    request_log_trace.clone(),
                                    response_context.clone(),
                                    "flow_https",
                                );
                                if !valid
                                    && response.status() == hyper::StatusCode::SWITCHING_PROTOCOLS
                                {
                                    response = hyper::Response::builder()
                                        .status(403)
                                        .body(product_os_flow::Body::empty())
                                        .unwrap();
                                }
                            }
                            if let Some(advertisement) = advertisement {
                                advertisement.apply(&mut response);
                            }
                            crate::server_core::response_body_observation::observe_response(
                                response,
                                request_log_trace,
                                response_context.clone(),
                            )
                            .map(|body| body.with_permit(permit))
                        })
                    }
                });

            match TokioExecutor::context_sync() {
                Ok(executor) => {
                    let mut builder = hyper_util::server::conn::auto::Builder::new(executor);
                    builder.http2().enable_connect_protocol();
                    if let Some(advertisement) = &connection_policy {
                        advertisement.configure(&mut builder);
                    }
                    let activity = crate::server_core::listener_task_observation::ConnectionActivity::new();
                    let idle_timeout = connection_policy
                        .as_ref()
                        .map(|p| real_std::time::Duration::from_secs(p.settings().idle_timeout_secs));
                    let service = crate::server_core::listener_task_observation::ActivityService::new(
                        hyper_svc,
                        activity.clone(),
                    );
                    let result = crate::server_core::listener_task_observation::serve_with_idle(
                        shutdown,
                        builder.serve_connection_with_upgrades(stream, service),
                        activity,
                        idle_timeout,
                    )
                    .await;
                    if let Err(error) = result {
                        crate::server_core::events::emit_connection_serve_failed(
                            &connection_log_trace,
                            connection_id.map(crate::server_core::ConnectionId::identifier),
                            "flow_https",
                            error.as_ref(),
                        );
                    }
                }
                Err(_) => crate::server_core::events::emit_connection_failed_for_connection(
                    &connection_log_trace,
                    connection_id.map(crate::server_core::ConnectionId::identifier),
                    "flow_https",
                    "executor",
                    "runtime_unavailable",
                ),
            }
        });
    }
    drop(listener);
    let upgrade_drain = async {
        #[cfg(all(feature = "ws", not(any())))]
        upgrade_tasks
            .drain(upgrade_shutdown.as_ref(), &log_trace)
            .await;
    };
    let (result, transport_result, ()) = tokio::join!(
        listener_observation.drain(),
        tcp_io.drain(tcp_shutdown.as_ref()),
        upgrade_drain
    );
    crate::server_core::tcp_io_registry::finish_drain(result, transport_result, &log_trace)?;
    Ok(())
}

#[cfg(all(
    test,
    any(
        feature = "pathway-service-tls-nodelay",
        feature = "tower-service-tls-nodelay"
    )
))]
mod nodelay_tests {
    #[tokio::test]
    async fn accepted_connection_is_configured() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = tokio::net::TcpStream::connect(listener.local_addr().unwrap());
        let (client, accepted) = tokio::join!(client, listener.accept());
        let _client = client.unwrap();
        let (connection, _) = accepted.unwrap();
        connection.set_nodelay(false).unwrap();
        super::configure_flow_tcp_socket(&connection).unwrap();
        assert!(connection.nodelay().unwrap());
    }
}
