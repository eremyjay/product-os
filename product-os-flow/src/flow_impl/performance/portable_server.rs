//! Portable multi-backend server via `product-os-io-uring`.
//!
//! Uses [`product_os_io_uring::BackendPreference::Portable`] (per-worker tokio
//! `current_thread` + `SO_REUSEPORT` where available). Works on Linux, macOS,
//! and Windows. Connections are served through hyper.

use std::prelude::v1::*;

extern crate std as real_std;

use product_os_log_trace::LogTrace;
use real_std::net::SocketAddr;
use real_std::sync::Arc;

/// Cross-platform server backed by `product-os-io-uring`'s portable backend.
pub struct PortableServer {
    num_workers: usize,
    log_trace: LogTrace,
}

impl PortableServer {
    pub fn new() -> Self {
        Self {
            num_workers: num_cpus::get(),
            log_trace: LogTrace::noop(),
        }
    }

    pub fn with_workers(n: usize) -> Self {
        Self {
            num_workers: n,
            log_trace: LogTrace::noop(),
        }
    }

    /// Sets the consumer-owned hook for server lifecycle and failure events.
    pub fn with_log_trace(mut self, log_trace: LogTrace) -> Self {
        self.log_trace = log_trace;
        self
    }

    pub fn num_workers(&self) -> usize {
        self.num_workers
    }

    /// Start the server via [`product_os_io_uring::AcceptServer`] (portable backend).
    ///
    /// Blocks the calling thread until workers exit (normally never).
    pub fn run<S>(
        &self,
        addr: SocketAddr,
        router: crate::flow_impl::Router<S>,
    ) -> Result<(), Box<dyn real_std::error::Error + Send + Sync>>
    where
        S: Clone + Send + Sync + 'static,
    {
        use product_os_io_uring::{
            into_tokio_tcp_stream, AcceptServer, BackendPreference, FnHandler, RuntimeConfig,
        };

        let config = RuntimeConfig::builder()
            .workers(self.num_workers)
            .backend(BackendPreference::Portable)
            .log_trace(self.log_trace.clone())
            .thread_name_prefix("flow-portable-worker")
            .build();

        let server = match AcceptServer::new(config) {
            Ok(server) => server,
            Err(error) => {
                crate::events::emit_runtime_failed(
                    &self.log_trace,
                    "portable",
                    "backend_initialize",
                    &error,
                );
                return Err(Box::new(error));
            }
        };
        crate::events::emit_server_started(&self.log_trace, "portable", self.num_workers);

        let router = Arc::new(router);
        let log_trace = self.log_trace.clone();

        server
            .run(
                addr,
                FnHandler::new(move |stream, _peer| {
                    let router = Arc::clone(&router);
                    let log_trace = log_trace.clone();
                    // The portable worker invokes the handler within Tokio.
                    // Consume the backend-specific stream before creating the
                    // Send future, since an io_uring stream is thread-local.
                    let tokio_stream = into_tokio_tcp_stream(stream);
                    async move {
                        let tokio_stream = match tokio_stream {
                            Ok(s) => s,
                            Err(err) => {
                                crate::events::emit_runtime_failed(
                                    &log_trace,
                                    "portable",
                                    "connection_bridge",
                                    &err,
                                );
                                return;
                            }
                        };
                        let io = hyper_util::rt::TokioIo::new(tokio_stream);
                        serve_connection(io, (*router).clone(), log_trace).await;
                    }
                }),
            )
            .map_err(|err| -> Box<dyn real_std::error::Error + Send + Sync> {
                crate::events::emit_runtime_failed(
                    &self.log_trace,
                    "portable",
                    "backend_run",
                    &err,
                );
                Box::new(err)
            })
    }
}

impl Default for PortableServer {
    fn default() -> Self {
        Self::new()
    }
}

async fn serve_connection<S, I>(io: I, router: crate::flow_impl::Router<S>, log_trace: LogTrace)
where
    S: Clone + Send + Sync + 'static,
    I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
{
    use crate::flow_impl::core::body::Body;

    let mut observation =
        super::connection_observation::ConnectionObservation::new(log_trace, "portable");

    let hyper_svc =
        hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
            let router = router.clone();
            async move {
                let (parts, body) = req.into_parts();
                #[cfg(any())]
                let body = Body::new(body);
                let body = Body::from(body);
                let req = hyper::Request::from_parts(parts, body);
                super::dispatch(router, req).await
            }
        });

    let mut builder =
        hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new());
    builder.http2().enable_connect_protocol();
    observation.finish(builder.serve_connection_with_upgrades(io, hyper_svc).await);
}

#[cfg(test)]
mod diagnostic_connection_tests {
    use super::super::connection_observation::test_support::Capture;
    use super::*;
    use product_os_log_trace::tracing::EventLevel;
    use real_std::{
        future::Future,
        task::{Context, Waker},
        time::Duration,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[cfg(feature = "perf-portable")]
    #[tokio::test]
    async fn native_connection_propagates_and_completes_request_scope() {
        use crate::Body;
        use product_os_pathway::{service_fn_with_context, RequestContext};
        use real_std::{
            convert::Infallible,
            sync::{Arc, Mutex},
        };

        let seen = Arc::new(Mutex::new(None));
        let mut router = crate::flow_impl::Router::<()>::new();
        router.add_pathway_service(
            "/native",
            service_fn_with_context({
                let seen = seen.clone();
                move |_: crate::Request<Body>, context: RequestContext| {
                    *seen.lock().unwrap() = context.cancellation().cloned();
                    async { Ok::<_, Infallible>(crate::Response::new(Body::from("native"))) }
                }
            }),
            |_: &crate::Request<Body>| panic!("transport context expected"),
        );
        let (server, mut client) = tokio::io::duplex(4096);
        client
            .write_all(b"GET /native HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let server = serve_connection(
            hyper_util::rt::TokioIo::new(server),
            router,
            LogTrace::noop(),
        );
        let client = async move {
            let mut response = Vec::new();
            client.read_to_end(&mut response).await.unwrap();
            response
        };
        let (_, response) = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(server, client)
        })
        .await
        .unwrap();
        let response = String::from_utf8(response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200"));
        assert!(response.ends_with("native"));
        assert!(seen.lock().unwrap().as_ref().unwrap().is_cancelled());
    }

    #[tokio::test]
    async fn diagnostic_actual_http_connections_report_normal_malformed_and_truncated_results() {
        for (request, suffix, reason, level) in [
            (b"GET /PRIVATE_PATH HTTP/1.1\r\nHost: PRIVATE_HOST\r\nConnection: close\r\n\r\n".as_slice(), "closed", "driver_returned", EventLevel::Debug),
            (b"GET /PRIVATE_PATH HTTP/1.1\r\nHost: PRIVATE_HOST\r\nContent-Length: PRIVATE_INVALID_LENGTH\r\n\r\n".as_slice(), "degraded", "http_parse_failed", EventLevel::Warn),
            (b"GET /PRIVATE_PATH HTTP/1.1\r\nHost: PRIVATE_INCOMPLETE".as_slice(), "degraded", "http_message_incomplete", EventLevel::Warn),
        ] {
            let capture = Box::leak(Box::new(Capture::default()));
            let (server, mut client) = tokio::io::duplex(4096);
            client.write_all(request).await.unwrap();
            if reason == "http_message_incomplete" {
                client.shutdown().await.unwrap();
            }
            let server = serve_connection(hyper_util::rt::TokioIo::new(server), crate::flow_impl::Router::<()>::new(), LogTrace::from_static(capture));
            let client = async move { let mut body = Vec::new(); client.read_to_end(&mut body).await.unwrap(); body };
            let (_, response) = tokio::time::timeout(Duration::from_secs(2), async { tokio::join!(server, client) }).await.unwrap();
            if suffix == "closed" { assert!(String::from_utf8_lossy(&response).contains("404")); }
            let rows = capture.0.lock().unwrap();
            assert_eq!(rows.len(), 1, "{rows:?}");
            assert_eq!(rows[0].0, format!("product_os.router.connection.{suffix}"));
            assert_eq!(rows[0].1, level);
            assert!(rows[0].2.contains(&("reason".into(), reason.into())), "{rows:?}");
            assert!(!format!("{rows:?}").contains("PRIVATE_"));
        }
    }

    #[cfg(any())]
    #[tokio::test]
    async fn diagnostic_actual_body_failure_retains_nested_io_cause() {
        async fn broken_body(
            _: crate::Request<crate::flow_impl::core::body::Body>,
        ) -> crate::flow_impl::core::body::Response {
            let stream = futures::stream::once(async {
                Err::<product_os_http_body::Bytes, _>(real_std::io::Error::new(
                    real_std::io::ErrorKind::PermissionDenied,
                    "PRIVATE_BODY_ERROR",
                ))
            });
            product_os_http::Response::new(crate::flow_impl::core::body::Body::from_stream(stream))
        }
        let capture = Box::leak(Box::new(Capture::default()));
        let mut router = crate::flow_impl::Router::<()>::new();
        router.add_get("/PRIVATE_PATH", broken_body);
        let (server, mut client) = tokio::io::duplex(4096);
        client
            .write_all(
                b"GET /PRIVATE_PATH HTTP/1.1\r\nHost: PRIVATE_HOST\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
        let server = serve_connection(
            hyper_util::rt::TokioIo::new(server),
            router,
            LogTrace::from_static(capture),
        );
        let client = async move {
            let mut bytes = Vec::new();
            let _ = client.read_to_end(&mut bytes).await;
        };
        tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(server, client)
        })
        .await
        .unwrap();
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].0, "product_os.router.connection.failed");
        assert!(
            rows[0]
                .2
                .contains(&("reason".into(), "http_application_error".into())),
            "{rows:?}"
        );
        assert!(
            rows[0]
                .2
                .contains(&("cause_reason".into(), "permission_denied".into())),
            "{rows:?}"
        );
        assert!(rows[0]
            .2
            .contains(&("cause_truncated".into(), "false".into())));
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }

    #[tokio::test]
    async fn diagnostic_actual_connection_drop_and_handler_panic_are_observed() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let (server, _client) = tokio::io::duplex(4096);
        drop(serve_connection(
            hyper_util::rt::TokioIo::new(server),
            crate::flow_impl::Router::<()>::new(),
            trace.clone(),
        ));
        assert!(capture.0.lock().unwrap().is_empty());
        let (server, _client) = tokio::io::duplex(4096);
        let mut future = Box::pin(serve_connection(
            hyper_util::rt::TokioIo::new(server),
            crate::flow_impl::Router::<()>::new(),
            trace.clone(),
        ));
        assert!(future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending());
        drop(future);
        async fn panic_handler(
            _: crate::Request<crate::flow_impl::core::body::Body>,
        ) -> &'static str {
            panic!("PRIVATE_HANDLER_PANIC")
        }
        let mut router = crate::flow_impl::Router::<()>::new();
        router.add_get("/PRIVATE_PATH", panic_handler);
        let (server, mut client) = tokio::io::duplex(4096);
        client
            .write_all(b"GET /PRIVATE_PATH HTTP/1.1\r\nHost: PRIVATE_HOST\r\n\r\n")
            .await
            .unwrap();
        let handle = tokio::spawn(serve_connection(
            hyper_util::rt::TokioIo::new(server),
            router,
            trace,
        ));
        assert!(tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .unwrap()
            .unwrap_err()
            .is_panic());
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, "product_os.router.connection.interrupted");
        assert_eq!(rows[0].1, EventLevel::Info);
        assert_eq!(rows[1].0, "product_os.router.connection.panicked");
        assert_eq!(rows[1].1, EventLevel::Error);
        for (_, _, fields) in rows.iter() {
            assert!(fields.contains(&("outcome".into(), "unconfirmed".into())));
            assert!(!fields.iter().any(|(key, _)| key == "cause_depth"));
        }
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }
}
