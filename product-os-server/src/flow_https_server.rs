//! Flow-compatible HTTPS server implementation
//!
//! Serves the Flow router over TLS using rustls and hyper, without
//! going through `axum::Router`.

#![cfg(all(
    feature = "framework_flow",
    feature = "tls",
    feature = "executor_tokio"
))]

use core::error::Error;
use std::prelude::v1::*;

use product_os_async_executor::{Executor, TokioExecutor};
use product_os_log_trace::LogTrace;
use product_os_net::SocketAddr;
use product_os_router::backend::ProductOSRouter;
use product_os_security::certificates::Certificates;

/// Creates an HTTPS server that serves a `ProductOSRouter` over TLS.
///
/// When `with_connect_info` is `true`, the peer `SocketAddr` is injected into
/// the request's extensions so handlers can extract the client address.
#[allow(dead_code)]
pub async fn create_flow_https_service<S>(
    socket_address: SocketAddr,
    certs: Option<Certificates>,
    router: ProductOSRouter<S>,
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
    router: ProductOSRouter<S>,
    with_connect_info: bool,
    log_trace: LogTrace,
    shutdown: Option<crate::ServerShutdown>,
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
        crate::TlsMode::Quantum,
        None,
        vec![b"h2".to_vec(), b"http/1.1".to_vec()],
    )
    .await
}

pub(crate) async fn create_flow_https_with_mode<S>(
    socket_address: SocketAddr,
    certs: Option<Certificates>,
    router: ProductOSRouter<S>,
    with_connect_info: bool,
    log_trace: LogTrace,
    shutdown: Option<crate::ServerShutdown>,
    mode: crate::TlsMode,
    policy: Option<crate::response_advertisement::Advertisement>,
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

pub(crate) async fn create_flow_https_with_mode_readiness<S>(
    socket_address: SocketAddr,
    certs: Option<Certificates>,
    router: ProductOSRouter<S>,
    with_connect_info: bool,
    log_trace: LogTrace,
    shutdown: Option<crate::ServerShutdown>,
    mode: crate::TlsMode,
    policy: Option<crate::response_advertisement::Advertisement>,
    alpn_protocols: Vec<Vec<u8>>,
    readiness: Option<tokio::sync::oneshot::Sender<Result<(), std::io::Error>>>,
) -> Result<(), Box<dyn Error + Send + Sync>>
where
    S: Clone + Send + Sync + 'static,
{
    let tls_config =
        match crate::https_server::create_rustls_config_with_mode(certs, alpn_protocols, mode) {
            Ok(tls_config) => tls_config,
            Err(error) => {
                crate::events::emit_connection_failed(
                    &log_trace,
                    "flow_https",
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
            crate::events::emit_connection_io_failed(&log_trace, "flow_https", "bind", &error);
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
pub(crate) async fn serve_flow_https_on_listener<S>(
    listener: tokio::net::TcpListener,
    socket_address: SocketAddr,
    tls_config: std::sync::Arc<rustls::ServerConfig>,
    router: ProductOSRouter<S>,
    with_connect_info: bool,
    log_trace: LogTrace,
    shutdown: Option<crate::ServerShutdown>,
    advertisement: Option<crate::response_advertisement::Advertisement>,
) -> Result<(), Box<dyn Error + Send + Sync>>
where
    S: Clone + Send + Sync + 'static,
{
    let tls_acceptor = tokio_rustls::TlsAcceptor::from(tls_config);
    crate::events::emit_bound_listener(
        &log_trace,
        "flow_https",
        socket_address.port(),
        with_connect_info,
        &listener,
    );
    #[cfg(all(feature = "ws", not(feature = "flow_axum_compat")))]
    let upgrade_tasks = crate::listener_task_observation::UpgradeTasks::default();
    #[cfg(all(feature = "ws", not(feature = "flow_axum_compat")))]
    let upgrade_shutdown = shutdown.clone();
    let tcp_shutdown = shutdown.clone();
    let tcp_io = crate::tcp_io_registry::TcpIoRegistry::default();
    let mut listener_observation =
        crate::listener_task_observation::ListenerObservation::with_shutdown(
            log_trace.clone(),
            "flow_https",
            shutdown,
        );

    loop {
        let Some((cnx, addr)) = listener_observation.accept(&listener).await else {
            break;
        };

        #[cfg(feature = "flow_tls_nodelay")]
        if let Err(error) = cnx.set_nodelay(true) {
            crate::events::emit_connection_io_failed(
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
        #[cfg(all(feature = "ws", not(feature = "flow_axum_compat")))]
        let upgrades = upgrade_tasks.clone();
        let router = router.clone();
        let connection_log_trace = log_trace.clone();

        let connection_id = crate::ConnectionId::next();
        let shutdown = listener_observation.shutdown_handle();
        let _ = listener_observation.spawn(connection_id, async move {
            let handshake = tls_acceptor.accept(cnx);
            let handshake = async {
                if let Some(policy) = &advertisement {
                    tokio::time::timeout(
                        std::time::Duration::from_secs(policy.settings().handshake_timeout_secs),
                        handshake,
                    )
                    .await
                    .map_err(|_| {
                        std::io::Error::new(std::io::ErrorKind::TimedOut, "TLS handshake timed out")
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
                    #[cfg(all(feature = "ws", not(feature = "flow_axum_compat")))]
                    let upgrades = upgrades.clone();
                    #[allow(unused_mut)]
                    let advertisement = advertisement.clone();
                    let mut req = req;
                    req.extensions_mut().insert(product_os_router::backend::Protocol::Tls);
                    let mut router = router.clone();
                    let peer_addr = addr;
                    let request_log_trace = service_log_trace.clone();
                    let response_context =
                        crate::response_body_observation::HttpContext::from_request(&req)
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
                                .body(product_os_router::backend::Body::empty())
                                .unwrap();
                            return Ok(crate::response_body_observation::observe_response(
                                response,
                                request_log_trace,
                                response_context,
                            ));
                        }
                        #[allow(unused_mut)]
                        let mut permit = permit.ok().flatten();
                        #[cfg(all(feature = "ws", not(feature = "flow_axum_compat")))]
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
                                        .body(product_os_router::backend::Body::empty())
                                        .unwrap();
                                    return Ok(crate::response_body_observation::observe_response(
                                        response,
                                        request_log_trace,
                                        response_context,
                                    ));
                                }
                            }
                        } else {
                            None
                        };

                        use product_os_router::backend::Service;
                        #[cfg(feature = "flow_axum_compat")]
                        let req = req.map(|body| {
                            crate::request_body_observation::observe_body(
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
                        #[cfg(not(feature = "flow_axum_compat"))]
                        let body = crate::request_body_observation::observe_flow_body(
                            body,
                            request_log_trace.clone(),
                            response_context.clone(),
                        );
                        #[cfg(feature = "flow_axum_compat")]
                        let body = product_os_router::backend::Body::new(body);
                        if with_connect_info {
                            parts.extensions.insert(
                                product_os_router::backend::flow_impl::extractors::context::ConnectInfo(
                                    peer_addr,
                                ),
                            );
                            parts.extensions.insert(
                                product_os_router::shared::ConnectInfo(peer_addr),
                            );
                            #[cfg(feature = "flow_axum_compat")]
                            parts
                                .extensions
                                .insert(axum::extract::ConnectInfo(peer_addr));
                        }
                        let req = hyper::Request::from_parts(parts, body);
                        crate::request_service_observation::observe_service(
                            || router.call(req),
                            request_log_trace.clone(),
                            response_context.clone(),
                        )
                        .await
                        .map(|mut response| {
                            #[cfg(all(feature = "ws", not(feature = "flow_axum_compat")))]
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
                                        .body(product_os_router::backend::Body::empty())
                                        .unwrap();
                                }
                            }
                            if let Some(advertisement) = advertisement {
                                advertisement.apply(&mut response);
                            }
                            crate::response_body_observation::observe_response(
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
                    let activity = crate::listener_task_observation::ConnectionActivity::new();
                    let idle_timeout = connection_policy
                        .as_ref()
                        .map(|p| std::time::Duration::from_secs(p.settings().idle_timeout_secs));
                    let service = crate::listener_task_observation::ActivityService::new(
                        hyper_svc,
                        activity.clone(),
                    );
                    let result = crate::listener_task_observation::serve_with_idle(
                        shutdown,
                        builder.serve_connection_with_upgrades(stream, service),
                        activity,
                        idle_timeout,
                    )
                    .await;
                    if let Err(error) = result {
                        crate::events::emit_connection_serve_failed(
                            &connection_log_trace,
                            connection_id.map(crate::ConnectionId::identifier),
                            "flow_https",
                            error.as_ref(),
                        );
                    }
                }
                Err(_) => crate::events::emit_connection_failed_for_connection(
                    &connection_log_trace,
                    connection_id.map(crate::ConnectionId::identifier),
                    "flow_https",
                    "executor",
                    "runtime_unavailable",
                ),
            }
        });
    }
    drop(listener);
    let upgrade_drain = async {
        #[cfg(all(feature = "ws", not(feature = "flow_axum_compat")))]
        upgrade_tasks
            .drain(upgrade_shutdown.as_ref(), &log_trace)
            .await;
    };
    let (result, transport_result, ()) = tokio::join!(
        listener_observation.drain(),
        tcp_io.drain(tcp_shutdown.as_ref()),
        upgrade_drain
    );
    crate::tcp_io_registry::finish_drain(result, transport_result, &log_trace)?;
    Ok(())
}
