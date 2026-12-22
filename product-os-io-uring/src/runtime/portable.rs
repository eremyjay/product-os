//! Portable tokio accept backend (macOS/Windows/Linux).

use std::net::SocketAddr;
use std::sync::Arc;

use crate::affinity::{get_core_ids, try_pin_current_thread_with_log_trace};
use crate::config::RuntimeConfig;
use crate::error::{Error, Result};
use crate::listener::create_reuseport_listener_nonblocking_with_log_trace;
use crate::net::{AcceptedStream, ConnectionHandler};

pub(crate) fn run<H: ConnectionHandler>(
    config: &RuntimeConfig,
    addr: SocketAddr,
    handler: H,
    shutdown: Option<super::ShutdownReceiver>,
) -> Result<()> {
    let core_ids = get_core_ids();
    let n = if config.pin_cores && !core_ids.is_empty() {
        config.workers.min(core_ids.len())
    } else {
        config.workers
    };

    let handler = Arc::new(handler);
    let log_trace = config.log_trace().clone();
    let metrics = super::metrics::RuntimeMetrics::new(config.metric_trace.clone());
    let mut supervisor =
        super::supervisor::Supervisor::new("portable", log_trace.clone(), n, shutdown);

    for i in 0..n {
        let handler = Arc::clone(&handler);
        let prefix = config.thread_name_prefix.clone();
        let backlog = config.backlog;
        let drain_timeout = config.drain_timeout;
        let reuse_port = config.reuse_port;
        let pin = config.pin_cores;
        let core = core_ids.get(i).copied();
        let worker_log_trace = log_trace.clone();
        let metrics = metrics.clone();

        supervisor.spawn(i, format!("{prefix}-{i}"), move |mut stop| -> Result<()> {
            if pin {
                if let Some(core) = core {
                    try_pin_current_thread_with_log_trace(core, &worker_log_trace);
                }
            }

            let std_listener = match create_reuseport_listener_nonblocking_with_log_trace(
                addr,
                backlog,
                reuse_port,
                &worker_log_trace,
            ) {
                Ok(listener) => listener,
                Err(error) => return Err(error),
            };

            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(err) => {
                    crate::events::emit_worker_failed(
                        &worker_log_trace,
                        "portable",
                        "runtime_initialize",
                        crate::events::io_reason(&err),
                    );
                    return Err(Error::Io(err));
                }
            };

            // Keep handler futures on this worker, matching the io_uring backend.
            let local = tokio::task::LocalSet::new();
            local.block_on(&rt, async move {
                let listener = match tokio::net::TcpListener::from_std(std_listener) {
                    Ok(listener) => listener,
                    Err(err) => {
                        crate::events::emit_worker_failed(
                            &worker_log_trace,
                            "portable",
                            "listener_convert",
                            crate::events::io_reason(&err),
                        );
                        return Err(Error::Io(err));
                    }
                };

                crate::events::emit_state(&worker_log_trace, "portable", true);
                let _worker = metrics.worker();
                let mut tasks = tokio::task::JoinSet::new();
                let result = loop {
                    let accepted = tokio::select! {
                        biased;
                        _ = stop.changed() => break Ok(()),
                            Some(result) = tasks.join_next(), if !tasks.is_empty() => {
                                super::connections::observe(result, &worker_log_trace, "portable");
                                continue;
                            }
                        accepted = listener.accept() => accepted,
                    };
                    match accepted {
                        Ok((stream, peer)) => {
                            let handler = Arc::clone(&handler);
                            let connection = metrics.connection();
                            tasks.spawn_local(async move {
                                let _connection = connection;
                                handler.handle(AcceptedStream::Tokio(stream), peer).await;
                            });
                        }
                        Err(err) => {
                            crate::events::emit_worker_failed(
                                &worker_log_trace,
                                "portable",
                                "accept_loop",
                                crate::events::io_reason(&err),
                            );
                            break Err(Error::Io(err));
                        }
                    }
                };
                super::connections::drain(&mut tasks, drain_timeout, &worker_log_trace, "portable")
                    .await;
                result
            })
        })?;
    }

    supervisor.wait()
}
