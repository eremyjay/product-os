//! Accept server backed by `product-os-io-uring`.
//!
//! On Linux with `flow_perf_native`, workers use the io_uring backend (per-core
//! `SO_REUSEPORT`). Connections are bridged to tokio and served through hyper.

use std::prelude::v1::*;

extern crate std as real_std;

use product_os_log_trace::LogTrace;
use real_std::net::SocketAddr;
#[cfg(target_os = "linux")]
use real_std::sync::Arc;

/// io_uring / multi-backend server with per-core worker threads.
pub struct IoUringServer {
    num_workers: usize,
    log_trace: LogTrace,
}

impl IoUringServer {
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
}

impl Default for IoUringServer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(target_os = "linux")]
impl IoUringServer {
    /// Start the server via [`product_os_io_uring::AcceptServer`].
    ///
    /// Spawns `num_workers` OS threads (pinned when possible). Each connection is
    /// bridged to tokio and served with hyper.
    pub fn run<S>(
        &self,
        addr: SocketAddr,
        router: crate::flow_impl::Router<S>,
    ) -> Result<(), Box<dyn real_std::error::Error + Send + Sync>>
    where
        S: Clone + Send + Sync + 'static,
    {
        use product_os_io_uring::{AcceptServer, BackendPreference, FnHandler, RuntimeConfig};

        let config = RuntimeConfig::builder()
            .workers(self.num_workers)
            .backend(BackendPreference::IoUring)
            .log_trace(self.log_trace.clone())
            .thread_name_prefix("io-uring-worker")
            .build();

        let server = match AcceptServer::new(config) {
            Ok(server) => server,
            Err(error) => {
                crate::events::emit_runtime_failed(
                    &self.log_trace,
                    "io_uring",
                    "backend_initialize",
                    &error,
                );
                return Err(Box::new(error));
            }
        };
        // The HTTP bridge uses Tokio sockets and its reactor. The io_uring
        // workers own their streams locally, so convert before handing the
        // connection to this separately driven Tokio runtime.
        let http_runtime = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(self.num_workers.max(1))
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(error) => {
                crate::events::emit_server_io_failed(
                    &self.log_trace,
                    "io_uring",
                    "http_runtime_initialize",
                    &error,
                );
                return Err(Box::new(error));
            }
        };
        let http_handle = http_runtime.handle().clone();
        crate::events::emit_server_started(&self.log_trace, "io_uring", self.num_workers);
        let router = Arc::new(router);
        let log_trace = self.log_trace.clone();

        server
            .run(
                addr,
                FnHandler::new(move |stream, _peer| {
                    dispatch_connection(stream, &http_handle, &router, &log_trace);
                    real_std::future::ready(())
                }),
            )
            .map_err(|err| -> Box<dyn real_std::error::Error + Send + Sync> {
                crate::events::emit_runtime_failed(
                    &self.log_trace,
                    "io_uring",
                    "backend_run",
                    &err,
                );
                Box::new(err)
            })
    }
}

#[cfg(target_os = "linux")]
fn dispatch_connection<S>(
    stream: product_os_io_uring::AcceptedStream,
    http_handle: &tokio::runtime::Handle,
    router: &Arc<crate::flow_impl::Router<S>>,
    log_trace: &LogTrace,
) where
    S: Clone + Send + Sync + 'static,
{
    let tokio_stream = {
        let _entered = http_handle.enter();
        match product_os_io_uring::into_tokio_tcp_stream(stream) {
            Ok(stream) => stream,
            Err(error) => {
                crate::events::emit_runtime_failed(
                    log_trace,
                    "io_uring",
                    "connection_bridge",
                    &error,
                );
                return;
            }
        }
    };
    let router = Arc::clone(router);
    let log_trace = log_trace.clone();
    http_handle.spawn(async move {
        let io = hyper_util::rt::TokioIo::new(tokio_stream);
        serve_connection(io, (*router).clone(), log_trace).await;
    });
}

#[cfg(not(target_os = "linux"))]
impl IoUringServer {
    pub fn run<S>(
        &self,
        _addr: SocketAddr,
        _router: crate::flow_impl::Router<S>,
    ) -> Result<(), Box<dyn real_std::error::Error + Send + Sync>>
    where
        S: Clone + Send + Sync + 'static,
    {
        crate::events::emit_server_failed(
            &self.log_trace,
            "io_uring",
            "backend_initialize",
            "unsupported_platform",
        );
        Err("IoUringServer requires Linux (io_uring). \
             Use flow_perf_portable for cross-platform support, or call \
             product-os-io-uring AcceptServer with BackendPreference::Portable."
            .into())
    }
}

#[cfg(target_os = "linux")]
async fn serve_connection<S, I>(io: I, router: crate::flow_impl::Router<S>, log_trace: LogTrace)
where
    S: Clone + Send + Sync + 'static,
    I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
{
    use tower::Service;

    let mut observation =
        super::connection_observation::ConnectionObservation::new(log_trace, "io_uring");

    let hyper_svc =
        hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
            let mut router = router.clone();
            async move {
                let (parts, body) = req.into_parts();
                #[cfg(feature = "flow_axum_compat")]
                let body = crate::flow_impl::core::body::Body::new(body);
                #[cfg(not(feature = "flow_axum_compat"))]
                let body = crate::flow_impl::core::body::Body::from(body);
                let req = hyper::Request::from_parts(parts, body);
                router.call(req).await
            }
        });

    let builder =
        hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new());
    observation.finish(builder.serve_connection(io, hyper_svc).await);
}

#[cfg(all(test, target_os = "linux"))]
mod diagnostic_native_tests {
    use super::super::connection_observation::test_support::Capture;
    use super::*;
    use real_std::io::{Read, Write};
    use real_std::time::{Duration, Instant};

    #[test]
    fn diagnostic_http_handoff_runs_on_the_tokio_reactor() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let listener = real_std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = real_std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let (socket, _) = listener.accept().unwrap();
        let stream = {
            let _entered = runtime.enter();
            socket.set_nonblocking(true).unwrap();
            tokio::net::TcpStream::from_std(socket).unwrap()
        };
        dispatch_connection(
            product_os_io_uring::AcceptedStream::Tokio(stream),
            runtime.handle(),
            &Arc::new(crate::flow_impl::Router::<()>::new()),
            &trace,
        );
        client
            .write_all(
                b"GET /PRIVATE_PATH HTTP/1.1\r\nHost: PRIVATE_HOST\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        let mut response = Vec::new();
        client.read_to_end(&mut response).unwrap();
        assert!(String::from_utf8_lossy(&response).contains("404"));
        let deadline = Instant::now() + Duration::from_secs(3);
        while capture.0.lock().unwrap().is_empty() && Instant::now() < deadline {
            real_std::thread::sleep(Duration::from_millis(10));
        }
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].0, "product_os.router.connection.closed");
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }
}
