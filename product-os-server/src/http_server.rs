//! HTTP server implementation module
//!
//! This module provides the HTTP (non-TLS) server implementation using Hyper and Tokio.
//!
//! # Overview
//!
//! The HTTP server creates a TCP listener and handles incoming connections asynchronously.
//! Each connection is spawned as a separate Tokio task for concurrent request handling.
//!
//! # Features
//!
//! - **Connection Info**: Optional extraction of client connection information (IP address, port)
//! - **HTTP/2 Support**: Automatic protocol negotiation via hyper-util
//! - **Graceful Upgrades**: Support for WebSocket and other connection upgrades
//!
//! # Requirements
//!
//! This module requires the `executor_tokio` feature to be enabled.

#![cfg(all(feature = "executor_tokio", feature = "framework-axum"))]

use std::prelude::v1::*;

use core::error::Error;

use hyper::service::Service;
use product_os_async_executor::{Executor, TokioExecutor};
use product_os_log_trace::LogTrace;
use product_os_net::SocketAddr;
use product_os_router::backend::{Request, Router};

/// Creates an HTTP server bound to the given socket address using the Tokio runtime.
///
/// # Arguments
///
/// * `socket_address` - The address and port to bind to
/// * `router` - The axum router to handle requests
/// * `with_connect_info` - Whether to extract connection info for handlers
///
/// # Errors
///
/// Returns an error if the TCP listener cannot bind to the given address.
/// Creates an HTTP server and reports listener/connection events through an explicit hook.
#[cfg(test)]
pub async fn create_http_tokio_service(
    socket_address: SocketAddr,
    router: Router,
    with_connect_info: bool,
    log_trace: LogTrace,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    create_http_tokio_service_with_shutdown(
        socket_address,
        router,
        with_connect_info,
        log_trace,
        None,
    )
    .await
}

/// Serve with an optional owned connection-drain control.
pub async fn create_http_tokio_service_with_shutdown(
    socket_address: SocketAddr,
    router: Router,
    with_connect_info: bool,
    log_trace: LogTrace,
    shutdown: Option<crate::ServerShutdown>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    serve_http_with_policy(
        socket_address,
        router,
        with_connect_info,
        log_trace,
        shutdown,
        None,
    )
    .await
}

pub(crate) async fn serve_http_with_policy(
    socket_address: SocketAddr,
    router: Router,
    with_connect_info: bool,
    log_trace: LogTrace,
    shutdown: Option<crate::ServerShutdown>,
    policy: Option<crate::response_advertisement::Advertisement>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    serve_http_with_policy_readiness(
        socket_address,
        router,
        with_connect_info,
        log_trace,
        shutdown,
        policy,
        None,
    )
    .await
}

pub(crate) async fn serve_http_with_policy_readiness(
    socket_address: SocketAddr,
    router: Router,
    with_connect_info: bool,
    log_trace: LogTrace,
    shutdown: Option<crate::ServerShutdown>,
    policy: Option<crate::response_advertisement::Advertisement>,
    readiness: Option<tokio::sync::oneshot::Sender<Result<(), std::io::Error>>>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let listener = match tokio::net::TcpListener::bind(socket_address).await {
        Ok(listener) => listener,
        Err(error) => {
            crate::events::emit_connection_io_failed(&log_trace, "http", "bind", &error);
            if let Some(readiness) = readiness {
                let _ = readiness.send(Err(std::io::Error::new(
                    error.kind(),
                    format!("HTTP listener bind failed: {error}"),
                )));
            }
            return Err(Box::new(error));
        }
    };
    if let Some(readiness) = readiness {
        let _ = readiness.send(Ok(()));
    }
    crate::events::emit_bound_listener(
        &log_trace,
        "http",
        socket_address.port(),
        with_connect_info,
        &listener,
    );
    let tcp_shutdown = shutdown.clone();
    let tcp_io = crate::tcp_io_registry::TcpIoRegistry::default();
    let mut listener_observation =
        crate::listener_task_observation::ListenerObservation::with_shutdown(
            log_trace.clone(),
            "http",
            shutdown,
        );

    loop {
        let Some((cnx, addr)) = listener_observation.accept(&listener).await else {
            break;
        };
        let connection_permit = match policy.as_ref().map(|p| p.connection_permit()).transpose() {
            Ok(permit) => permit,
            Err(()) => continue,
        };
        let cnx = tcp_io.track(cnx, connection_permit);
        let policy = policy.clone();

        match with_connect_info {
            true => {
                let make_service = hyper_util::service::TowerToHyperService::new(
                    router
                        .clone()
                        .into_make_service_with_connect_info::<SocketAddr>(),
                );

                let connection_log_trace = log_trace.clone();
                let connection_id = crate::ConnectionId::next();
                let shutdown = listener_observation.shutdown_handle();
                let _ = listener_observation.spawn(connection_id, async move {
                    let connection_policy = policy.clone();
                    // Create the per-connection service with the accepted peer address. Using
                    // the listening address here would make ConnectInfo report the server as
                    // every client, breaking IP-aware policy and telemetry consumers.
                    let tower_service = match make_service.call(addr).await {
                        Ok(svc) => svc,
                        Err(_) => {
                            crate::events::emit_connection_failed_for_connection(
                                &connection_log_trace,
                                connection_id.map(crate::ConnectionId::identifier),
                                "http",
                                "service",
                                "service_error",
                            );
                            return;
                        }
                    };
                    let stream = hyper_util::rt::TokioIo::new(cnx);

                    let service_log_trace = connection_log_trace.clone();
                    let hyper_service = hyper::service::service_fn(
                        move |request: Request<hyper::body::Incoming>| {
                            let policy = policy.clone();
                            let allowed = policy
                                .as_ref()
                                .map_or(true, |p| p.headers_allowed(&request));
                            let too_large = policy
                                .as_ref()
                                .is_some_and(|p| p.request_too_large(&request));
                            let permit = policy.as_ref().map(|p| p.request_permit()).transpose();
                            let context =
                                crate::response_body_observation::HttpContext::from_request(
                                    &request,
                                )
                                .with_connection(connection_id)
                                .with_limits(policy.as_ref().map(|p| p.settings()));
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
                            let response = (allowed && !too_large && permit.is_ok()).then(|| {
                                crate::request_service_observation::observe_service(
                                    || {
                                        crate::tower_dispatch::dispatch(
                                            tower_service.clone(),
                                            request,
                                        )
                                    },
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
                                response.map(|response| {
                                    crate::response_body_observation::observe_response(
                                        response,
                                        trace,
                                        context.clone(),
                                    )
                                    .map(|body| body.with_permit(permit.ok().flatten()))
                                })
                            }
                        },
                    );

                    match TokioExecutor::context_sync() {
                        Ok(executor) => {
                            let mut builder =
                                hyper_util::server::conn::auto::Builder::new(executor);
                            builder.http2().enable_connect_protocol();
                            if let Some(policy) = &connection_policy {
                                policy.configure(&mut builder);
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
                                    "http",
                                    error.as_ref(),
                                );
                            }
                        }
                        Err(_) => crate::events::emit_connection_failed_for_connection(
                            &connection_log_trace,
                            connection_id.map(crate::ConnectionId::identifier),
                            "http",
                            "executor",
                            "runtime_unavailable",
                        ),
                    }
                });
            }
            false => {
                let tower_service = router.clone();

                let connection_log_trace = log_trace.clone();
                let connection_id = crate::ConnectionId::next();
                let shutdown = listener_observation.shutdown_handle();
                let _ = listener_observation.spawn(connection_id, async move {
                    let connection_policy = policy.clone();
                    let stream = hyper_util::rt::TokioIo::new(cnx);

                    let service_log_trace = connection_log_trace.clone();
                    let hyper_service = hyper::service::service_fn(
                        move |request: Request<hyper::body::Incoming>| {
                            let policy = policy.clone();
                            let allowed = policy
                                .as_ref()
                                .map_or(true, |p| p.headers_allowed(&request));
                            let too_large = policy
                                .as_ref()
                                .is_some_and(|p| p.request_too_large(&request));
                            let permit = policy.as_ref().map(|p| p.request_permit()).transpose();
                            let context =
                                crate::response_body_observation::HttpContext::from_request(
                                    &request,
                                )
                                .with_connection(connection_id)
                                .with_limits(policy.as_ref().map(|p| p.settings()));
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
                            let response = (allowed && !too_large && permit.is_ok()).then(|| {
                                crate::request_service_observation::observe_service(
                                    || {
                                        crate::tower_dispatch::dispatch(
                                            tower_service.clone(),
                                            request,
                                        )
                                    },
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
                                response.map(|response| {
                                    crate::response_body_observation::observe_response(
                                        response,
                                        trace,
                                        context.clone(),
                                    )
                                    .map(|body| body.with_permit(permit.ok().flatten()))
                                })
                            }
                        },
                    );

                    match TokioExecutor::context_sync() {
                        Ok(executor) => {
                            let mut builder =
                                hyper_util::server::conn::auto::Builder::new(executor);
                            builder.http2().enable_connect_protocol();
                            if let Some(policy) = &connection_policy {
                                policy.configure(&mut builder);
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
                                    "http",
                                    error.as_ref(),
                                );
                            }
                        }
                        Err(_) => crate::events::emit_connection_failed_for_connection(
                            &connection_log_trace,
                            connection_id.map(crate::ConnectionId::identifier),
                            "http",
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
