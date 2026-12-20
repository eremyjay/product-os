//! Thread-per-core server with CPU pinning and SO_REUSEPORT (Linux only)
//!
//! Each CPU core gets its own OS thread, pinned via `core_affinity`, with its
//! own `SO_REUSEPORT` socket and a single-threaded tokio `current_thread`
//! runtime. Uses standard epoll/kqueue rather than io_uring.

use std::prelude::v1::*;

extern crate std as real_std;

use product_os_log_trace::LogTrace;
use real_std::net::SocketAddr;

/// Thread-per-core server configuration.
pub struct ThreadPerCoreServer {
    num_cores: usize,
    log_trace: LogTrace,
}

impl ThreadPerCoreServer {
    pub fn new() -> Self {
        Self {
            num_cores: num_cpus::get(),
            log_trace: LogTrace::noop(),
        }
    }

    pub fn with_cores(n: usize) -> Self {
        Self {
            num_cores: n,
            log_trace: LogTrace::noop(),
        }
    }

    /// Sets the consumer-owned hook for server lifecycle and failure events.
    pub fn with_log_trace(mut self, log_trace: LogTrace) -> Self {
        self.log_trace = log_trace;
        self
    }

    pub fn num_cores(&self) -> usize {
        self.num_cores
    }
}

impl Default for ThreadPerCoreServer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(target_os = "linux")]
impl ThreadPerCoreServer {
    /// Start the thread-per-core server.
    ///
    /// Spawns `num_cores` OS threads, each pinned to a CPU core. Each thread:
    /// 1. Creates a `SO_REUSEPORT` socket bound to `addr`
    /// 2. Builds a single-threaded tokio `current_thread` runtime
    /// 3. Accepts connections and serves them via hyper
    pub fn run<S>(
        &self,
        addr: SocketAddr,
        router: crate::flow_impl::Router<S>,
    ) -> Result<(), Box<dyn real_std::error::Error + Send + Sync>>
    where
        S: Clone + Send + Sync + 'static,
    {
        use real_std::thread;

        let core_ids = match core_affinity::get_core_ids() {
            Some(core_ids) if !core_ids.is_empty() => core_ids,
            _ => {
                crate::events::emit_server_failed(
                    &self.log_trace,
                    "thread_per_core",
                    "worker_configuration",
                    "cpu_core_detection_failed",
                );
                return Err(Box::new(real_std::io::Error::other(
                    "worker configuration failed",
                )));
            }
        };

        let n = self.num_cores.min(core_ids.len());

        crate::events::emit_server_started(&self.log_trace, "thread_per_core", n);
        let log_trace = self.log_trace.clone();

        let mut handles = Vec::with_capacity(n);

        for i in 0..n {
            let core_id = core_ids[i];
            let router = router.clone();
            let worker_log_trace = log_trace.clone();

            let handle = thread::Builder::new()
                .name(format!("tpc-worker-{}", i))
                .spawn(move || -> Result<(), real_std::io::Error> {
                    core_affinity::set_for_current(core_id);

                    let std_listener = match create_reuseport_listener(addr) {
                        Ok(listener) => listener,
                        Err(error) => {
                            crate::events::emit_server_io_failed(
                                &worker_log_trace,
                                "thread_per_core",
                                "listener_initialize",
                                &error,
                            );
                            return Err(real_std::io::Error::other(
                                "listener initialization failed",
                            ));
                        }
                    };
                    if let Err(error) = std_listener.set_nonblocking(true) {
                        crate::events::emit_server_io_failed(
                            &worker_log_trace,
                            "thread_per_core",
                            "listener_initialize",
                            &error,
                        );
                        return Err(real_std::io::Error::other("listener configuration failed"));
                    }

                    let rt = match tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                    {
                        Ok(runtime) => runtime,
                        Err(error) => {
                            crate::events::emit_server_io_failed(
                                &worker_log_trace,
                                "thread_per_core",
                                "runtime_initialize",
                                &error,
                            );
                            return Err(real_std::io::Error::other(
                                "runtime initialization failed",
                            ));
                        }
                    };

                    let local = tokio::task::LocalSet::new();
                    local.block_on(&rt, async move {
                        let listener = match tokio::net::TcpListener::from_std(std_listener) {
                            Ok(listener) => listener,
                            Err(error) => {
                                crate::events::emit_server_io_failed(
                                    &worker_log_trace,
                                    "thread_per_core",
                                    "listener_convert",
                                    &error,
                                );
                                return Err(real_std::io::Error::other(
                                    "listener conversion failed",
                                ));
                            }
                        };

                        loop {
                            match listener.accept().await {
                                Ok((stream, _peer)) => {
                                    let router = router.clone();
                                    let connection_trace = worker_log_trace.clone();
                                    tokio::task::spawn_local(async move {
                                        let io = hyper_util::rt::TokioIo::new(stream);
                                        serve_connection(io, router, connection_trace).await;
                                    });
                                }
                                Err(error) => {
                                    crate::events::emit_server_io_failed(
                                        &worker_log_trace,
                                        "thread_per_core",
                                        "accept_loop",
                                        &error,
                                    );
                                    return Err(real_std::io::Error::other("accept loop failed"));
                                }
                            }
                        }
                    })
                })
                .map_err(|error| {
                    crate::events::emit_server_io_failed(
                        &log_trace,
                        "thread_per_core",
                        "worker_spawn",
                        &error,
                    );
                    Box::new(real_std::io::Error::other("worker spawn failed"))
                        as Box<dyn real_std::error::Error + Send + Sync>
                })?;

            handles.push(handle);
        }

        for h in handles {
            match h.join() {
                Ok(Ok(())) => {}
                Ok(Err(error)) => return Err(Box::new(error)),
                Err(_) => {
                    crate::events::emit_server_failed(
                        &log_trace,
                        "thread_per_core",
                        "worker_join",
                        "worker_panicked",
                    );
                    return Err(Box::new(real_std::io::Error::other(
                        "worker thread panicked",
                    )));
                }
            }
        }

        Ok(())
    }
}

#[cfg(not(target_os = "linux"))]
impl ThreadPerCoreServer {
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
            "thread_per_core",
            "listener_initialize",
            "unsupported_platform",
        );
        Err(
            "Thread-per-core with SO_REUSEPORT is only available on Linux. \
             Use flow_perf_portable for cross-platform support."
                .into(),
        )
    }
}

#[cfg(target_os = "linux")]
fn create_reuseport_listener(addr: SocketAddr) -> real_std::io::Result<real_std::net::TcpListener> {
    use socket2::{Domain, Protocol, Socket, Type};

    let domain = if addr.is_ipv4() {
        Domain::IPV4
    } else {
        Domain::IPV6
    };

    let socket = Socket::new(domain, Type::STREAM, Some(Protocol::TCP))?;
    socket.set_reuse_port(true)?;
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(false)?;
    socket.bind(&addr.into())?;
    socket.listen(1024)?;

    Ok(socket.into())
}

#[cfg(target_os = "linux")]
async fn serve_connection<S, I>(io: I, router: crate::flow_impl::Router<S>, log_trace: LogTrace)
where
    S: Clone + Send + Sync + 'static,
    I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
{
    use tower::Service;

    let mut observation =
        super::connection_observation::ConnectionObservation::new(log_trace, "thread_per_core");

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

    #[test]
    fn diagnostic_listener_conflict_is_reported_without_panicking() {
        let occupied = real_std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let capture = Box::leak(Box::new(Capture::default()));
        let server =
            ThreadPerCoreServer::with_cores(1).with_log_trace(LogTrace::from_static(capture));
        assert!(server
            .run(
                occupied.local_addr().unwrap(),
                crate::flow_impl::Router::<()>::new()
            )
            .is_err());
        let rows = capture.0.lock().unwrap();
        assert!(
            rows.iter().any(|(_, _, fields)| {
                fields.contains(&("stage".into(), "listener_initialize".into()))
                    && fields.contains(&("reason".into(), "address_in_use".into()))
            }),
            "{rows:?}"
        );
    }
}
