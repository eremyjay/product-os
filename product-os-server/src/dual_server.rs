//! TLS-only listener retained for the historical dual-server API.
//!
//! The listener uses the same HTTP/1.1 and HTTP/2 lifecycle as HTTPS.
//! Serve cleartext HTTP on a separate port.

#![cfg(feature = "dual_server")]

use core::error::Error;
use product_os_log_trace::LogTrace;
use product_os_net::SocketAddr;
use product_os_router::backend::{Protocol, Request, Router, UpgradeHttpLayer};
use product_os_security::certificates::Certificates;
use std::prelude::v1::*;

/// Serve TLS with an optional connection-drain control.
pub async fn create_dual_tokio_service_with_shutdown(
    socket_address: SocketAddr,
    certs: Option<Certificates>,
    router: Router,
    with_connect_info: bool,
    log_trace: LogTrace,
    shutdown: Option<crate::ServerShutdown>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    create_dual_tokio_service_with_options(
        socket_address,
        certs,
        router,
        with_connect_info,
        log_trace,
        shutdown,
        crate::TlsMode::Quantum,
        None,
    )
    .await
}

pub(crate) async fn create_dual_tokio_service_with_options(
    socket_address: SocketAddr,
    certs: Option<Certificates>,
    router: Router,
    with_connect_info: bool,
    log_trace: LogTrace,
    shutdown: Option<crate::ServerShutdown>,
    mode: crate::TlsMode,
    settings: Option<crate::Http3Config>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    create_dual_tokio_service_with_readiness(
        certs,
        socket_address,
        router,
        with_connect_info,
        log_trace,
        shutdown,
        mode,
        settings,
        None,
    )
    .await
}

pub(crate) async fn create_dual_tokio_service_with_readiness(
    certs: Option<Certificates>,
    socket_address: SocketAddr,
    router: Router,
    with_connect_info: bool,
    log_trace: LogTrace,
    shutdown: Option<crate::ServerShutdown>,
    mode: crate::TlsMode,
    settings: Option<crate::Http3Config>,
    readiness: Option<tokio::sync::oneshot::Sender<Result<(), std::io::Error>>>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let tls = match crate::server_core::tls::create_rustls_config_with_mode(
        certs,
        vec![b"h2".to_vec(), b"http/1.1".to_vec()],
        mode,
    ) {
        Ok(tls) => tls,
        Err(error) => {
            if let Some(readiness) = readiness {
                let _ = readiness.send(Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("Dual listener TLS configuration failed: {error}"),
                )));
            }
            return Err(error);
        }
    };
    let listener = match tokio::net::TcpListener::bind(socket_address).await {
        Ok(listener) => listener,
        Err(error) => {
            crate::events::emit_connection_io_failed(&log_trace, "dual", "bind", &error);
            if let Some(readiness) = readiness {
                let _ = readiness.send(Err(std::io::Error::new(
                    error.kind(),
                    format!("Dual listener bind failed: {error}"),
                )));
            }
            return Err(Box::new(error));
        }
    };
    if let Some(readiness) = readiness {
        let _ = readiness.send(Ok(()));
    }
    let router = router
        .layer(UpgradeHttpLayer {})
        .layer(tower::util::MapRequestLayer::new(
            |mut request: Request<product_os_router::backend::Body>| {
                request.extensions_mut().insert(Protocol::Tls);
                request
            },
        ));
    let policy = settings.map(crate::response_advertisement::Advertisement::limits_only);
    crate::https_server::serve_https_on_listener(
        listener,
        socket_address,
        tls,
        router,
        with_connect_info,
        log_trace,
        shutdown,
        policy,
    )
    .await
}
