//! Traits for job execution and logging.
//!
//! Consumers of this crate implement [`JobHandler`] to define how specific job
//! types are processed. During execution, handlers write progress information
//! through the [`JobLogger`] trait.

use std::future::Future;
use std::pin::Pin;

use tokio::sync::watch;

use crate::job_types::{Job, LogLevel};

/// Execution context passed to a job handler.
#[derive(Clone, Debug)]
pub struct JobContext {
    job: Job,
    cancel_rx: watch::Receiver<bool>,
}

impl JobContext {
    /// Build a new execution context for a job.
    pub fn new(job: Job, cancel_rx: watch::Receiver<bool>) -> Self {
        Self { job, cancel_rx }
    }

    /// Full job metadata snapshot for this execution.
    pub fn job(&self) -> &Job {
        &self.job
    }

    /// Job identifier.
    pub fn job_id(&self) -> uuid::Uuid {
        self.job.id
    }

    /// Job type string.
    pub fn job_type(&self) -> &str {
        &self.job.job_type
    }

    /// Job payload.
    pub fn payload(&self) -> &serde_json::Value {
        &self.job.payload
    }

    /// Returns `true` when cancellation or shutdown has been requested.
    pub fn is_cancelled(&self) -> bool {
        *self.cancel_rx.borrow()
    }

    /// Alias for [`Self::is_cancelled`] so handlers can treat shutdown as a first-class signal.
    pub fn is_shutdown_requested(&self) -> bool {
        self.is_cancelled()
    }

    /// Clone the cancellation signal for a nested adapter that must terminate an owned process.
    pub fn cancellation_receiver(&self) -> watch::Receiver<bool> {
        self.cancel_rx.clone()
    }

    /// Wait until cancellation or shutdown has been requested.
    pub async fn cancelled(&mut self) {
        while !*self.cancel_rx.borrow() {
            if self.cancel_rx.changed().await.is_err() {
                return;
            }
        }
    }

    /// Alias for [`Self::cancelled`].
    pub async fn shutdown_requested(&mut self) {
        self.cancelled().await;
    }
}

/// Trait for handling job execution.
///
/// Implement this trait to define the logic for one or more job types.
/// The daemon will route incoming jobs to the appropriate handler based
/// on the `job_type` field matching one of [`JobHandler::supported_job_types`].
///
/// This trait is object-safe and can be used behind `Arc<dyn JobHandler>`.
///
/// # Example
///
/// ```rust,no_run
/// use product_os_daemon::handler::{JobHandler, JobLogger};
/// use product_os_daemon::job_types::Job;
/// use std::pin::Pin;
/// use std::future::Future;
///
/// struct EchoHandler;
///
/// impl JobHandler for EchoHandler {
///     fn handle<'a>(
///         &'a self,
///         context: &'a product_os_daemon::JobContext,
///         logger: &'a dyn JobLogger,
///     ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, String>> + Send + 'a>> {
///         Box::pin(async move {
///             logger.log_info("Echoing payload back".to_string()).await;
///             Ok(context.payload().clone())
///         })
///     }
///
///     fn supported_job_types(&self) -> Vec<String> {
///         vec!["echo".to_string()]
///     }
/// }
/// ```
pub trait JobHandler: Send + Sync + 'static {
    /// Execute a job. Write progress to `logger`. Return result on success.
    ///
    /// The handler receives a [`JobContext`] with the immutable job snapshot plus
    /// cancellation/shutdown signals, and should return the result value on success
    /// or an error string on failure.
    fn handle<'a>(
        &'a self,
        context: &'a JobContext,
        logger: &'a dyn JobLogger,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, String>> + Send + 'a>>;

    /// Whether the handler owns cooperative cancellation and cleanup.
    ///
    /// When true, the job manager signals cancellation through [`JobContext`] and waits for the
    /// handler to finish cleanup instead of dropping its future immediately. This is useful for
    /// handlers that own external processes and must terminate and reap them before completion.
    fn handles_cancellation(&self) -> bool {
        false
    }

    /// Which `job_type` strings this handler supports.
    ///
    /// The daemon uses this to build a routing table from job types to handlers.
    fn supported_job_types(&self) -> Vec<String>;
}

/// Backward-compatible handler trait using the pre-`JobContext` signature.
///
/// New code should implement [`JobHandler`] directly. This trait remains available
/// as a bridge for one release cycle so older handlers can be adapted with no
/// runtime overhead beyond a small context wrapper.
pub trait LegacyJobHandler: Send + Sync + 'static {
    /// Execute a job with the legacy `(&Job, &dyn JobLogger)` signature.
    fn handle<'a>(
        &'a self,
        job: &'a Job,
        logger: &'a dyn JobLogger,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, String>> + Send + 'a>>;

    /// Which `job_type` strings this handler supports.
    fn supported_job_types(&self) -> Vec<String>;
}

impl<T> JobHandler for T
where
    T: LegacyJobHandler,
{
    fn handle<'a>(
        &'a self,
        context: &'a JobContext,
        logger: &'a dyn JobLogger,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, String>> + Send + 'a>> {
        LegacyJobHandler::handle(self, context.job(), logger)
    }

    fn supported_job_types(&self) -> Vec<String> {
        LegacyJobHandler::supported_job_types(self)
    }
}

/// Logger interface for writing job log entries.
///
/// Implementations persist log entries to the job store and keep the in-memory
/// job state in sync. Handlers should use this to report progress, warnings,
/// and errors during execution.
///
/// This trait is object-safe and can be used behind `&dyn JobLogger`.
pub trait JobLogger: Send + Sync {
    /// Write a log entry at the given severity level.
    fn log<'a>(
        &'a self,
        level: LogLevel,
        message: String,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

    /// Convenience: log at Info level.
    fn log_info<'a>(&'a self, message: String) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        self.log(LogLevel::Info, message)
    }

    /// Convenience: log at Error level.
    fn log_error<'a>(&'a self, message: String) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        self.log(LogLevel::Error, message)
    }

    /// Convenience: log at Debug level.
    fn log_debug<'a>(&'a self, message: String) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        self.log(LogLevel::Debug, message)
    }

    /// Convenience: log at Warn level.
    fn log_warn<'a>(&'a self, message: String) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        self.log(LogLevel::Warn, message)
    }
}
