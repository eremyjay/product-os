//! Linux io_uring accept backend.

use std::net::SocketAddr;
use std::sync::Arc;

use crate::affinity::{get_core_ids, try_pin_current_thread_with_log_trace};
use crate::config::RuntimeConfig;
use crate::error::{Error, Result};
use crate::listener::create_reuseport_listener_with_log_trace;
use crate::net::{AcceptedStream, ConnectionHandler};
use crate::runtime::apply_uring_builder;

#[cfg(feature = "advanced")]
use crate::registered::RegisteredBuffers;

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
    let config = config.clone();
    let log_trace = config.log_trace().clone();
    let metrics = super::metrics::RuntimeMetrics::new(config.metric_trace.clone());
    let mut supervisor =
        super::supervisor::Supervisor::new("io_uring", log_trace.clone(), n, shutdown);

    for i in 0..n {
        let handler = Arc::clone(&handler);
        let config = config.clone();
        let prefix = config.thread_name_prefix.clone();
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

            let std_listener = match create_reuseport_listener_with_log_trace(
                addr,
                config.backlog,
                config.reuse_port,
                &worker_log_trace,
            ) {
                Ok(listener) => listener,
                Err(error) => return Err(error),
            };

            let builder = apply_uring_builder(&config);
            let runtime = initialize_runtime(&builder, &worker_log_trace)?;
            runtime.block_on(async move {
                #[cfg(feature = "advanced")]
                let _registered = if let Some(pool) = config.register_buffers {
                    match RegisteredBuffers::register(pool) {
                        Ok(reg) => Some(reg),
                        Err(err) => {
                            let reason = if pool.buf_size == 0 || pool.num_buffers == 0 {
                                "invalid_buffer_config"
                            } else if let Error::Io(ref error) = err {
                                crate::events::io_reason(error)
                            } else {
                                "buffer_registration_failed"
                            };
                            if config.strict_uring_features {
                                crate::events::emit_worker_failed(
                                    &worker_log_trace,
                                    "io_uring",
                                    "buffer_registration",
                                    reason,
                                );
                                return Err(err);
                            }
                            crate::events::emit_configuration_warning(
                                &worker_log_trace,
                                "io_uring",
                                "buffer_registration",
                                reason,
                            );
                            None
                        }
                    }
                } else {
                    None
                };

                let uring_listener = tokio_uring::net::TcpListener::from_std(std_listener);

                crate::events::emit_state(&worker_log_trace, "io_uring", true);
                let _worker = metrics.worker();
                let mut tasks = tokio::task::JoinSet::new();
                let result = 'accept: loop {
                    // Keep the submitted accept alive while completed handlers
                    // are reaped. Dropping it can discard an accepted socket.
                    let accept = uring_listener.accept();
                    tokio::pin!(accept);
                    let accepted = loop {
                        tokio::select! {
                            biased;
                            _ = stop.changed() => break 'accept Ok(()),
                            Some(result) = tasks.join_next(), if !tasks.is_empty() => {
                                super::connections::observe(result, &worker_log_trace, "io_uring");
                            }
                            accepted = &mut accept => break accepted,
                        }
                    };
                    match accepted {
                        Ok((stream, peer)) => {
                            let handler = Arc::clone(&handler);
                            let connection = metrics.connection();
                            tasks.spawn_local(async move {
                                let _connection = connection;
                                handler.handle(AcceptedStream::Uring(stream), peer).await;
                            });
                        }
                        Err(err) => {
                            crate::events::emit_worker_failed(
                                &worker_log_trace,
                                "io_uring",
                                "accept_loop",
                                crate::events::io_reason(&err),
                            );
                            break Err(Error::Io(err));
                        }
                    }
                };
                super::connections::drain(
                    &mut tasks,
                    config.drain_timeout,
                    &worker_log_trace,
                    "io_uring",
                )
                .await;
                result
            })
        })?;
    }

    supervisor.wait()
}

fn initialize_runtime(
    builder: &tokio_uring::Builder,
    trace: &product_os_log_trace::LogTrace,
) -> Result<tokio_uring::Runtime> {
    tokio_uring::Runtime::new(builder).map_err(|error| report_initialization_error(trace, error))
}

fn report_initialization_error(
    trace: &product_os_log_trace::LogTrace,
    error: std::io::Error,
) -> Error {
    crate::events::emit_worker_failed(
        trace,
        "io_uring",
        "runtime_initialize",
        crate::events::io_reason(&error),
    );
    Error::Io(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, String)>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> std::result::Result<(), EmitError> {
            event.validate().unwrap();
            let code = |key| {
                event
                    .fields
                    .iter()
                    .find_map(|field| match field.value {
                        FieldValue::Code(value) if field.key == key => Some(value.to_owned()),
                        _ => None,
                    })
                    .unwrap()
            };
            self.0.lock().unwrap().push((code("stage"), code("reason")));
            Ok(())
        }
    }

    #[test]
    fn initialization_failure_preserves_os_cause_without_panicking() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let error = report_initialization_error(
            &trace,
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, "PRIVATE_OS_MESSAGE"),
        );
        assert!(
            matches!(error, Error::Io(ref e) if e.kind() == std::io::ErrorKind::PermissionDenied)
        );
        let events = capture.0.lock().unwrap();
        assert_eq!(
            events.as_slice(),
            &[("runtime_initialize".into(), "permission_denied".into())]
        );
        assert!(!format!("{events:?}").contains("PRIVATE_OS_MESSAGE"));
    }

    #[test]
    fn real_runtime_initialization_returns_or_reports_kernel_rejection() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let config = RuntimeConfig::builder().build();
        let builder = apply_uring_builder(&config);
        match initialize_runtime(&builder, &trace) {
            Ok(runtime) => {
                drop(runtime);
                assert!(capture.0.lock().unwrap().is_empty());
            }
            Err(Error::Io(error)) => assert_eq!(
                capture.0.lock().unwrap().as_slice(),
                &[(
                    "runtime_initialize".into(),
                    crate::events::io_reason(&error).into()
                )]
            ),
            Err(error) => panic!("unexpected initialization error: {error}"),
        }
    }
}
