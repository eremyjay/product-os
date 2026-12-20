//! `product-os-daemon` integration helpers for `product-os-jobs`.

#[cfg(feature = "daemon")]
mod coordinated;
#[cfg(feature = "daemon")]
pub use coordinated::{CompletionPollReport, DaemonIdempotentDispatcher};
#[cfg(feature = "daemon")]
pub use product_os_daemon::DaemonListenAddr;

#[cfg(feature = "daemon")]
#[allow(deprecated)]
mod imp {
    use product_os_daemon::{DaemonClient, DaemonListenAddr};
    use tokio::runtime::Handle;
    use uuid::Uuid;

    use crate::error::{JobsError, Result};
    use crate::traits::JobDispatcher;
    use crate::types::{DispatchReceipt, ScheduledRun};

    /// Dispatcher that submits runs into `product-os-daemon`.
    ///
    /// Prefer an isolated runtime dispatcher in production hosts to avoid deadlocks.
    #[deprecated(note = "use an isolated-runtime dispatcher in production daemons")]
    #[derive(Debug, Clone)]
    pub struct DaemonJobDispatcher {
        listen: DaemonListenAddr,
        #[cfg(feature = "distributed-tracing")]
        trace_propagation: bool,
    }

    impl DaemonJobDispatcher {
        /// Create a dispatcher targeting the given listen address (Unix socket or TCP).
        pub fn new(listen: DaemonListenAddr) -> Self {
            Self {
                listen,
                #[cfg(feature = "distributed-tracing")]
                trace_propagation: false,
            }
        }

        /// Permit context propagation to this trusted, upgraded daemon.
        #[cfg(feature = "distributed-tracing")]
        pub fn with_trace_propagation(mut self) -> Self {
            self.trace_propagation = true;
            self
        }

        /// Convenience for daemons listening on a Unix domain socket (Unix hosts only).
        #[cfg(unix)]
        pub fn new_unix_socket(socket_path: std::path::PathBuf) -> Self {
            Self::new(DaemonListenAddr::Unix(socket_path))
        }
    }

    impl JobDispatcher for DaemonJobDispatcher {
        fn dispatch(&self, run: &ScheduledRun) -> Result<DispatchReceipt> {
            let client = DaemonClient::new(self.listen.clone());
            let job_type = run.job.job_type.clone();
            #[cfg(feature = "distributed-tracing")]
            if self.trace_propagation {
                if let Some(context) = product_os_log_trace::opentelemetry::current_context() {
                    let (traceparent, tracestate) =
                        product_os_log_trace::opentelemetry::inject(&context);
                    let trace = product_os_daemon::protocol::JobTraceCarrier {
                        version: 1,
                        traceparent,
                        tracestate,
                    };
                    let execution_id = Handle::current()
                        .block_on(async move {
                            client
                                .submit_traced_job(
                                    &job_type,
                                    run.job.payload.clone(),
                                    run.job.idempotency_key.clone(),
                                    trace,
                                )
                                .await
                        })
                        .map_err(|error| JobsError::Dispatch(error.to_string()))?;
                    return Ok(DispatchReceipt {
                        run_id: run.id,
                        execution_id,
                    });
                }
            }
            let mut payload = run.job.payload.clone();
            if let Some(key) = &run.job.idempotency_key {
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert(
                        "idempotency_key".to_string(),
                        serde_json::Value::String(key.clone()),
                    );
                }
            }
            let execution_id: Uuid = Handle::current()
                .block_on(async move { client.submit_job(&job_type, payload).await })
                .map_err(|error| JobsError::Dispatch(error.to_string()))?;

            Ok(DispatchReceipt {
                run_id: run.id,
                execution_id,
            })
        }
    }
}

#[cfg(feature = "daemon")]
#[allow(deprecated)]
pub use imp::DaemonJobDispatcher;
