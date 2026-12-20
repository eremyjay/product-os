//! # Product OS Daemon
//!
//! A standalone, domain-agnostic daemon library providing:
//!
//! - **Unix domain socket, TCP loopback, or (on Windows) a named pipe** transport with the same JSON-based wire protocol
//! - **Generic job queue** with submit, track, cancel, and wait semantics
//! - **File-based persistence** for jobs (one JSON file per job) and logs (JSONL)
//! - **Crash recovery** — jobs that were running when the daemon crashed are re-queued on restart
//! - **Per-job log streaming** — append-only log files that clients can tail in real time
//! - **Client SDK** — [`DaemonClient`] with methods for all daemon operations
//! - **PID file management** — detect stale daemons and prevent duplicate instances
//! - **Signal handling** — graceful shutdown on SIGTERM/SIGINT
//! - **Optional OS services** — register the binary with systemd, launchd, or Windows SCM
//!   when built with the `service` / `service-*` Cargo features (see crate README)
//!
//! # Architecture
//!
//! The daemon is completely domain-agnostic. It knows nothing about LLM, agents,
//! tools, skills, or any application-specific concepts. Consumers define job
//! behavior by implementing the [`JobHandler`] trait and registering handlers
//! at server startup.
//!
//! ```text
//! ┌──────────┐ UDS / TCP / pipe ┌──────────────┐
//! │  Client   │ ──────────────► │ DaemonServer │
//! │  (SDK)    │ ◄────────────── │              │
//! └──────────┘   JSON frames    │  ┌────────┐  │
//!                               │  │  Job   │  │
//!                               │  │Manager │  │
//!                               │  └───┬────┘  │
//!                               │      │       │
//!                               │  ┌───▼────┐  │
//!                               │  │  Job   │  │
//!                               │  │ Store  │  │
//!                               │  └────────┘  │
//!                               └──────────────┘
//! ```
//!
//! # Quick Start
//!
//! ```rust,no_run
//! use std::future::Future;
//! use std::pin::Pin;
//! use std::sync::Arc;
//! use product_os_daemon::{
//!     DaemonServer, DaemonConfig, DaemonListenAddr, JobHandler, JobLogger,
//!     Job, JobStatus, DaemonClient, DaemonError, JobContext,
//! };
//!
//! // 1. Define a handler
//! struct EchoHandler;
//!
//! impl JobHandler for EchoHandler {
//!     fn handle<'a>(
//!         &'a self,
//!         context: &'a JobContext,
//!         logger: &'a dyn JobLogger,
//!     ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, String>> + Send + 'a>> {
//!         Box::pin(async move {
//!             logger.log_info("Processing echo job".to_string()).await;
//!             Ok(context.payload().clone())
//!         })
//!     }
//!     fn supported_job_types(&self) -> Vec<String> {
//!         vec!["echo".to_string()]
//!     }
//! }
//!
//! // 2. Start the server (in a real app, run this in its own process)
//! async fn run_server() {
//!     let mut config = DaemonConfig::default();
//!     config.listen = DaemonListenAddr::Tcp(([127, 0, 0, 1], 9845).into());
//!     let handlers: Vec<Arc<dyn JobHandler>> = vec![Arc::new(EchoHandler)];
//!     DaemonServer::start(config, handlers).await.unwrap();
//! }
//!
//! // 3. Use the client to submit jobs
//! async fn run_client() {
//!     let client = DaemonClient::new(DaemonListenAddr::Tcp(([127, 0, 0, 1], 9845).into()));
//!     let job_id = client.submit_job("echo", serde_json::json!({"msg": "hi"})).await.unwrap();
//!     let job = client.wait_for_job(job_id, Some(10)).await.unwrap();
//!     println!("Result: {:?}", job.result);
//! }
//! ```

#![warn(missing_docs)]

pub mod client;
/// Structured job-store event contracts for consuming hosts.
pub mod events;
mod store_diagnostics;
mod server_diagnostics;
pub mod error;
pub mod handler;
pub mod handler_compat;
pub mod job_manager;
pub mod job_store;
pub mod job_types;
pub mod listen;
pub mod pid;
pub mod protocol;
pub mod server;
pub mod signals;
pub mod timestamp;

#[cfg(feature = "service")]
pub mod service;

// Re-export primary public API types for convenience.
pub use client::DaemonClient;
pub use error::{DaemonError, DaemonErrorCode};
pub use handler::{JobContext, JobHandler, JobLogger, LegacyJobHandler};
pub use job_types::{Job, JobLogEntry, JobStatus, LogLevel};
pub use listen::DaemonListenAddr;
pub use protocol::{DaemonRequest, DaemonResponse};
pub use server::{DaemonConfig, DaemonServer};
pub use timestamp::Timestamp;
