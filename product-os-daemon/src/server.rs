//! Daemon server implementation.
//!
//! The [`DaemonServer`] binds a [`DaemonListenAddr`] (Unix domain socket on Unix, TCP, or on
//! Windows a named pipe) and dispatches incoming client requests to the [`JobManager`]. Each client connection is
//! handled in its own tokio task.
//!
//! # Lifecycle
//!
//! 1. Create a [`DaemonConfig`] specifying listen address, jobs directory, etc.
//! 2. Call [`DaemonServer::start`] with the config and registered handlers.
//! 3. The server runs until it receives a shutdown signal (SIGTERM/SIGINT on Unix)
//!    or a `Shutdown` request from a client.
//! 4. On shutdown, the server stops accepting new connections, waits for
//!    running jobs to drain (with timeout), and cleans up the PID file, optional
//!    Unix socket, and optional TCP address sidecar file.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

#[cfg(windows)]
use std::ffi::OsString;
use tokio::io::{AsyncRead, AsyncWrite};
#[cfg(windows)]
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::net::TcpListener;
#[cfg(unix)]
use tokio::net::UnixListener;
use tokio::sync::watch;
#[cfg(windows)]
use tokio::sync::Mutex;

use crate::error::{DaemonError, Result};
use crate::handler::JobHandler;
use crate::job_manager::JobManager;
use crate::job_store::JobStore;
use crate::listen::DaemonListenAddr;
use crate::pid;
use crate::protocol::{read_message, write_message, DaemonRequest, DaemonResponse};
use crate::server_diagnostics;
use crate::signals;

/// Configuration for the daemon server.
#[derive(Debug, Clone)]
pub struct DaemonConfig {
    /// Where to accept framed JSON connections.
    pub listen: DaemonListenAddr,
    /// Directory for persisting job files.
    pub jobs_dir: PathBuf,
    /// Path to the PID file.
    pub pid_file: PathBuf,
    /// Maximum number of jobs that can execute concurrently.
    pub max_concurrent_jobs: usize,
    /// Timeout in seconds for draining running jobs during shutdown.
    pub shutdown_timeout_secs: u64,
}

impl DaemonConfig {
    /// Path to the one-line `ip:port` file written when listening on TCP (including ephemeral binds).
    ///
    /// Derived from [`Self::pid_file`] by replacing the extension with `addr` (for example
    /// `daemon.pid` becomes `daemon.addr`).
    pub fn tcp_addr_file(&self) -> PathBuf {
        self.pid_file.with_extension("addr")
    }
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            listen: DaemonListenAddr::default(),
            jobs_dir: PathBuf::from("/tmp/product-os-daemon/jobs"),
            pid_file: PathBuf::from("/tmp/product-os-daemon.pid"),
            max_concurrent_jobs: 10,
            shutdown_timeout_secs: 30,
        }
    }
}

enum BoundListener {
    #[cfg(unix)]
    Unix(UnixListener),
    Tcp(TcpListener),
    #[cfg(windows)]
    NamedPipe {
        path: OsString,
        server: Mutex<NamedPipeServer>,
    },
}

impl BoundListener {
    async fn accept(&self) -> std::io::Result<AcceptedStream> {
        match self {
            #[cfg(unix)]
            Self::Unix(l) => {
                let (s, _) = l.accept().await?;
                Ok(AcceptedStream::Unix(s))
            }
            Self::Tcp(l) => {
                let (s, _) = l.accept().await?;
                Ok(AcceptedStream::Tcp(s))
            }
            #[cfg(windows)]
            Self::NamedPipe { path, server } => {
                let mut guard = server.lock().await;
                guard.connect().await?;
                let connected = std::mem::replace(
                    &mut *guard,
                    ServerOptions::new()
                        .first_pipe_instance(false)
                        .create(path)?,
                );
                Ok(AcceptedStream::NamedPipe(connected))
            }
        }
    }
}

enum AcceptedStream {
    #[cfg(unix)]
    Unix(tokio::net::UnixStream),
    Tcp(tokio::net::TcpStream),
    #[cfg(windows)]
    NamedPipe(NamedPipeServer),
}

/// The daemon server.
///
/// Binds a transport, processes client connections, and manages the job manager lifecycle.
pub struct DaemonServer;

impl DaemonServer {
    /// Start the daemon server with the given configuration and handlers.
    pub async fn start(config: DaemonConfig, handlers: Vec<Arc<dyn JobHandler>>) -> Result<()> {
        Self::start_inner(
            config,
            handlers,
            true,
            None,
            product_os_log_trace::LogTrace::noop(),
        )
        .await
    }

    /// Start with caller-owned diagnostics and the normal signal handlers.
    pub async fn start_with_log_trace(
        config: DaemonConfig,
        handlers: Vec<Arc<dyn JobHandler>>,
        log_trace: product_os_log_trace::LogTrace,
    ) -> Result<()> {
        Self::start_inner(config, handlers, true, None, log_trace).await
    }

    /// Start the daemon server without installing process signal handlers.
    pub async fn start_without_signals(
        config: DaemonConfig,
        handlers: Vec<Arc<dyn JobHandler>>,
    ) -> Result<()> {
        Self::start_inner(
            config,
            handlers,
            false,
            None,
            product_os_log_trace::LogTrace::noop(),
        )
        .await
    }

    /// Start the daemon without signal handlers, shutting down when `external_shutdown` becomes `true`.
    pub async fn start_with_external_shutdown(
        config: DaemonConfig,
        handlers: Vec<Arc<dyn JobHandler>>,
        external_shutdown: watch::Receiver<bool>,
    ) -> Result<()> {
        Self::start_with_external_shutdown_and_log_trace(
            config,
            handlers,
            external_shutdown,
            product_os_log_trace::LogTrace::noop(),
        )
        .await
    }

    /// Start with caller-owned diagnostics and an external shutdown signal.
    pub async fn start_with_external_shutdown_and_log_trace(
        config: DaemonConfig,
        handlers: Vec<Arc<dyn JobHandler>>,
        external_shutdown: watch::Receiver<bool>,
        log_trace: product_os_log_trace::LogTrace,
    ) -> Result<()> {
        Self::start_inner(config, handlers, false, Some(external_shutdown), log_trace).await
    }

    async fn start_inner(
        config: DaemonConfig,
        handlers: Vec<Arc<dyn JobHandler>>,
        install_signal_handlers: bool,
        external_shutdown: Option<watch::Receiver<bool>>,
        log_trace: product_os_log_trace::LogTrace,
    ) -> Result<()> {
        let transport = match &config.listen {
            DaemonListenAddr::Tcp(_) => "tcp",
            #[cfg(unix)]
            DaemonListenAddr::Unix(_) => "unix",
            #[cfg(windows)]
            DaemonListenAddr::NamedPipe(_) => "named_pipe",
        };
        let mut observation = server_diagnostics::Observation::new(&log_trace, transport);
        let result = Self::start_server_inner(
            config,
            handlers,
            install_signal_handlers,
            external_shutdown,
            log_trace,
            transport,
            &mut observation,
        )
        .await;
        observation.finish(&result);
        result
    }

    async fn start_server_inner(
        config: DaemonConfig,
        handlers: Vec<Arc<dyn JobHandler>>,
        install_signal_handlers: bool,
        external_shutdown: Option<watch::Receiver<bool>>,
        log_trace: product_os_log_trace::LogTrace,
        transport: &'static str,
        observation: &mut server_diagnostics::Observation,
    ) -> Result<()> {
        if pid::check_stale_pid(&config.pid_file).await? {
            tracing::info!("Cleaning up stale PID file");
            pid::remove_pid_file(&config.pid_file).await?;
            Self::remove_listen_artifacts(&config).await?;
        } else if let Some(existing_pid) = pid::read_pid_file(&config.pid_file).await? {
            if pid::is_process_running(existing_pid) {
                return Err(DaemonError::AlreadyRunning);
            }
        }

        observation.stage = "remove_stale_listen";
        Self::remove_listen_artifacts(&config).await?;

        observation.stage = "store_open";
        let store =
            JobStore::new_with_log_trace(config.jobs_dir.clone(), log_trace.clone()).await?;
        observation.stage = "job_recovery";
        let job_manager =
            Arc::new(JobManager::new(store, handlers, config.max_concurrent_jobs).await?);

        observation.stage = "bind";
        let listener = Self::bind(&config).await?;
        observation.stage = "write_pid";
        pid::write_pid_file(&config.pid_file).await?;
        observation.stage = "accept";
        observation.ready();

        let start_time = Instant::now();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let accept_result = if install_signal_handlers {
            tokio::select! {
                result = Self::accept_loop(listener, Arc::clone(&job_manager), start_time, shutdown_tx.clone(), shutdown_rx.clone(), log_trace.clone(), transport) => {
                    result
                }
                _ = signals::wait_for_shutdown_signal() => {
                    tracing::info!("Shutdown signal received");
                    Ok(())
                }
            }
        } else if let Some(mut ext_rx) = external_shutdown {
            tokio::select! {
                result = Self::accept_loop(listener, Arc::clone(&job_manager), start_time, shutdown_tx.clone(), shutdown_rx.clone(), log_trace.clone(), transport) => {
                    result
                }
                _ = async {
                    if *ext_rx.borrow() {
                        return;
                    }
                    loop {
                        if ext_rx.changed().await.is_err() {
                            return;
                        }
                        if *ext_rx.borrow() {
                            break;
                        }
                    }
                } => {
                    tracing::info!("External shutdown requested");
                    Ok(())
                }
            }
        } else {
            Self::accept_loop(
                listener,
                Arc::clone(&job_manager),
                start_time,
                shutdown_tx.clone(),
                shutdown_rx.clone(),
                log_trace.clone(),
                transport,
            )
            .await
        };

        observation.stage = "shutdown_begin";
        let _ = shutdown_tx.send(true);
        tracing::info!("Daemon shutting down...");

        if let Err(e) = job_manager.begin_shutdown().await {
            observation.degraded("shutdown_begin", "shutdown_begin_failed",
                "The job shutdown sequence failed to start. Queued cancellation and running-job signalling may be incomplete.", Some(&e));
        } else {
            tracing::info!(
                "Shutdown sequence started: queued jobs cancelled, running jobs signalled"
            );
        }

        observation.stage = "drain";
        if config.shutdown_timeout_secs > 0 {
            let timeout = std::time::Duration::from_secs(config.shutdown_timeout_secs);
            tracing::info!(
                "Waiting up to {}s for running jobs to drain...",
                config.shutdown_timeout_secs
            );
            if job_manager.wait_for_drain(timeout).await {
                observation.drain = "drained";
                tracing::info!("All jobs drained successfully");
            } else {
                observation.drain = "timed_out";
                observation.degraded("drain", "drain_timeout",
                    "The shutdown deadline expired before all jobs drained. Running work may remain unconfirmed.", None);
            }
        } else {
            observation.drain = "disabled";
        }

        observation.stage = "remove_pid";
        pid::remove_pid_file(&config.pid_file).await?;
        observation.stage = "remove_listen";
        Self::remove_listen_artifacts(&config).await?;

        observation.stage = "stopped";
        tracing::info!("Daemon stopped");
        accept_result
    }

    async fn remove_listen_artifacts(config: &DaemonConfig) -> Result<()> {
        #[cfg(unix)]
        if let DaemonListenAddr::Unix(path) = &config.listen {
            if path.exists() {
                tokio::fs::remove_file(path).await?;
            }
        }
        if config.listen.is_tcp() {
            let f = config.tcp_addr_file();
            if f.exists() {
                tokio::fs::remove_file(&f).await?;
            }
        }
        Ok(())
    }

    async fn bind(config: &DaemonConfig) -> Result<BoundListener> {
        match &config.listen {
            #[cfg(unix)]
            DaemonListenAddr::Unix(path) => {
                if let Some(parent) = path.parent() {
                    tokio::fs::create_dir_all(parent).await?;
                }
                let l = UnixListener::bind(path)?;
                Ok(BoundListener::Unix(l))
            }
            DaemonListenAddr::Tcp(addr) => {
                let l = TcpListener::bind(*addr).await?;
                let bound = l.local_addr()?;
                let out = config.tcp_addr_file();
                if let Some(parent) = out.parent() {
                    tokio::fs::create_dir_all(parent).await?;
                }
                let tmp = out.with_extension("addr.tmp");
                tokio::fs::write(&tmp, format!("{}\n", bound)).await?;
                tokio::fs::rename(&tmp, &out).await?;
                Ok(BoundListener::Tcp(l))
            }
            #[cfg(windows)]
            DaemonListenAddr::NamedPipe(path) => {
                let server = ServerOptions::new()
                    .first_pipe_instance(true)
                    .create(path)?;
                Ok(BoundListener::NamedPipe {
                    path: path.clone(),
                    server: Mutex::new(server),
                })
            }
        }
    }

    async fn accept_loop(
        listener: BoundListener,
        job_manager: Arc<JobManager>,
        start_time: Instant,
        shutdown_tx: watch::Sender<bool>,
        mut shutdown_rx: watch::Receiver<bool>,
        log_trace: product_os_log_trace::LogTrace,
        transport: &'static str,
    ) -> Result<()> {
        loop {
            tokio::select! {
                accept_result = async {
                    let started = Instant::now();
                    (started, listener.accept().await)
                } => {
                    let (started, accept_result) = accept_result;
                    match accept_result {
                        Ok(stream) => {
                            let jm = Arc::clone(&job_manager);
                            let start = start_time;
                            let stx = shutdown_tx.clone();
                            let trace = log_trace.clone();
                            tokio::spawn(async move {
                                let r = match stream {
                                    #[cfg(unix)]
                                    AcceptedStream::Unix(s) => {
                                        Self::handle_connection(s, jm, start, stx, trace, transport).await
                                    }
                                    AcceptedStream::Tcp(s) => {
                                        Self::handle_connection(s, jm, start, stx, trace, transport).await
                                    }
                                    #[cfg(windows)]
                                    AcceptedStream::NamedPipe(s) => {
                                        Self::handle_connection(s, jm, start, stx, trace, transport).await
                                    }
                                };
                                // The read or response-write boundary reports errors.
                                let _ = r;
                            });
                        }
                        Err(e) => {
                            server_diagnostics::transport_failed(&log_trace, transport, "accept", started, &e.into());
                        }
                    }
                }
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        tracing::info!("Accept loop stopping due to shutdown");
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    async fn handle_connection<S>(
        stream: S,
        job_manager: Arc<JobManager>,
        start_time: Instant,
        shutdown_tx: watch::Sender<bool>,
        log_trace: product_os_log_trace::LogTrace,
        transport: &'static str,
    ) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        let (mut reader, mut writer) = tokio::io::split(stream);

        let read_started = Instant::now();
        let request: Option<DaemonRequest> = read_message(&mut reader).await.map_err(|error| {
            server_diagnostics::transport_failed(
                &log_trace,
                transport,
                "request_read",
                read_started,
                &error,
            );
            error
        })?;
        let request = match request {
            Some(req) => req,
            None => return Ok(()),
        };

        tracing::debug!("Received daemon request");

        let response = match request {
            DaemonRequest::SubmitJob { job_type, payload } => {
                match job_manager.submit_job(job_type, payload).await {
                    Ok(job_id) => DaemonResponse::JobSubmitted { job_id },
                    Err(e) => DaemonResponse::from_error(&e),
                }
            }

            DaemonRequest::SubmitJobIdempotent {
                job_type,
                payload,
                idempotency_key,
            } => {
                match job_manager
                    .submit_job_idempotent(job_type, payload, idempotency_key)
                    .await
                {
                    Ok(job_id) => DaemonResponse::JobSubmitted { job_id },
                    Err(e) => DaemonResponse::from_error(&e),
                }
            }

            DaemonRequest::SubmitTracedJob {
                job_type,
                payload,
                idempotency_key,
                trace,
            } => {
                #[cfg(feature = "distributed-tracing")]
                let result = job_manager
                    .submit_traced_job(job_type, payload, idempotency_key, trace)
                    .await;
                #[cfg(not(feature = "distributed-tracing"))]
                let result = {
                    let _ = trace;
                    match idempotency_key {
                        Some(key) => {
                            job_manager
                                .submit_job_idempotent(job_type, payload, key)
                                .await
                        }
                        None => job_manager.submit_job(job_type, payload).await,
                    }
                };
                match result {
                    Ok(job_id) => DaemonResponse::JobSubmitted { job_id },
                    Err(e) => DaemonResponse::from_error(&e),
                }
            }

            DaemonRequest::GetJob { job_id } => match job_manager.get_job(job_id).await {
                Ok(job) => DaemonResponse::JobDetail { job },
                Err(e) => DaemonResponse::from_error(&e),
            },

            DaemonRequest::ListJobs {
                status_filter,
                limit,
            } => {
                let jobs = job_manager.list_jobs(status_filter, limit).await;
                DaemonResponse::JobList { jobs }
            }

            DaemonRequest::CancelJob { job_id } => match job_manager.cancel_job(job_id).await {
                Ok(()) => DaemonResponse::JobCancelled { job_id },
                Err(e) => DaemonResponse::from_error(&e),
            },

            DaemonRequest::StreamLogs { job_id, from_index } => {
                match job_manager.stream_logs(job_id, from_index).await {
                    Ok((entries, has_more)) => DaemonResponse::LogEntries {
                        job_id,
                        entries,
                        has_more,
                    },
                    Err(e) => DaemonResponse::from_error(&e),
                }
            }

            DaemonRequest::WaitForJob {
                job_id,
                timeout_secs,
            } => {
                let timeout = timeout_secs.map(std::time::Duration::from_secs);
                match job_manager.wait_for_job(job_id, timeout).await {
                    Ok(job) => DaemonResponse::JobDetail { job },
                    Err(e) => DaemonResponse::from_error(&e),
                }
            }

            DaemonRequest::GetResult { job_id } => match job_manager.get_result(job_id).await {
                Ok((status, result, error)) => DaemonResponse::JobResult {
                    job_id,
                    status,
                    result,
                    error,
                },
                Err(e) => DaemonResponse::from_error(&e),
            },

            DaemonRequest::DaemonStatus => {
                let (running_jobs, queued_jobs, total_jobs) = job_manager.job_counts().await;
                let uptime_secs = start_time.elapsed().as_secs();
                DaemonResponse::Status {
                    running_jobs,
                    queued_jobs,
                    total_jobs,
                    uptime_secs,
                }
            }

            DaemonRequest::Shutdown => {
                tracing::info!("Shutdown requested by client");
                let response = DaemonResponse::Ok;
                let write_started = Instant::now();
                write_message(&mut writer, &response)
                    .await
                    .map_err(|error| {
                        server_diagnostics::transport_failed(
                            &log_trace,
                            transport,
                            "response_write",
                            write_started,
                            &error,
                        );
                        error
                    })?;

                let _ = shutdown_tx.send(true);
                return Ok(());
            }
        };

        let write_started = Instant::now();
        write_message(&mut writer, &response)
            .await
            .map_err(|error| {
                server_diagnostics::transport_failed(
                    &log_trace,
                    transport,
                    "response_write",
                    write_started,
                    &error,
                );
                error
            })?;
        Ok(())
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    use std::sync::Mutex as StdMutex;
    use tokio::io::AsyncWriteExt;

    #[derive(Default)]
    struct Capture(StdMutex<Vec<(String, Vec<(String, String)>)>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> std::result::Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    let value = match field.value {
                        FieldValue::Code(value) => value.to_owned(),
                        FieldValue::Explanation(value) => value.as_str().to_owned(),
                        _ => format!("{:?}", field.value),
                    };
                    (field.key.to_owned(), value)
                })
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().to_owned(), fields));
            Ok(())
        }
    }

    #[tokio::test]
    async fn diagnostic_server_reports_ready_bad_frame_and_drained_shutdown() {
        let dir = tempfile::tempdir().unwrap();
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let config = DaemonConfig {
            listen: DaemonListenAddr::Tcp(([127, 0, 0, 1], 0).into()),
            jobs_dir: dir.path().join("jobs"),
            pid_file: dir.path().join("daemon.pid"),
            max_concurrent_jobs: 1,
            shutdown_timeout_secs: 1,
        };
        let addr_file = config.tcp_addr_file();
        let (shutdown, receiver) = watch::channel(false);
        let server = tokio::spawn(DaemonServer::start_with_external_shutdown_and_log_trace(
            config,
            Vec::new(),
            receiver,
            trace,
        ));
        let wait_for = |code: &'static str| {
            let capture = capture.clone();
            async move {
                tokio::time::timeout(std::time::Duration::from_secs(5), async move {
                    loop {
                        if capture
                            .0
                            .lock()
                            .unwrap()
                            .iter()
                            .any(|(actual, _)| actual.ends_with(code))
                        {
                            break;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                })
                .await
                .unwrap();
            }
        };
        wait_for(".ready").await;
        let address: std::net::SocketAddr = tokio::fs::read_to_string(addr_file)
            .await
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let payload = b"{PRIVATE";
        stream
            .write_all(&(payload.len() as u32).to_be_bytes())
            .await
            .unwrap();
        stream.write_all(payload).await.unwrap();
        wait_for(".rejected").await;
        let mut truncated = tokio::net::TcpStream::connect(address).await.unwrap();
        truncated.write_all(&[0, 0]).await.unwrap();
        truncated.shutdown().await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if capture.0.lock().unwrap().iter().any(|(_, fields)| {
                    fields.contains(&("reason".into(), "truncated_frame".into()))
                }) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        shutdown.send(true).unwrap();
        server.await.unwrap().unwrap();
        let records = capture.0.lock().unwrap();
        assert!(records
            .iter()
            .any(|(code, fields)| code.ends_with(".rejected")
                && fields.contains(&("stage".into(), "request_read".into()))));
        assert!(records
            .iter()
            .any(|(code, fields)| code.ends_with(".stopped")
                && fields.contains(&("drain".into(), "drained".into()))));
        assert!(!format!("{records:?}").contains("PRIVATE"));
        assert!(!format!("{records:?}").contains(dir.path().to_str().unwrap()));
    }
}
