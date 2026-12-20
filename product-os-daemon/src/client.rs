//! Client SDK for communicating with the daemon.
//!
//! The [`DaemonClient`] provides a high-level API for submitting jobs,
//! querying status, streaming logs, and controlling the daemon. All
//! communication uses length-prefixed JSON messages over a [`DaemonListenAddr`]
//! (Unix domain socket, TCP, or on Windows a named pipe).

use std::net::SocketAddr;
#[cfg(unix)]
use std::path::Path;
#[cfg(windows)]
use tokio::net::windows::named_pipe::ClientOptions;
use tokio::net::TcpStream;
#[cfg(unix)]
use tokio::net::UnixStream;
use uuid::Uuid;

use crate::error::{DaemonError, Result};
use crate::job_types::{Job, JobLogEntry, JobStatus};
use crate::listen::DaemonListenAddr;
use crate::protocol::{read_message, write_message, DaemonRequest, DaemonResponse};

/// Information about the daemon's current status.
#[derive(Debug, Clone)]
pub struct DaemonStatusInfo {
    /// Number of currently running jobs.
    pub running_jobs: usize,
    /// Number of jobs waiting to execute.
    pub queued_jobs: usize,
    /// Total number of jobs (all statuses).
    pub total_jobs: usize,
    /// How long the daemon has been running, in seconds.
    pub uptime_secs: u64,
}

/// Client for communicating with the daemon server.
///
/// Each method opens a new connection, sends a request, reads the response,
/// and closes the connection.
#[derive(Debug, Clone)]
pub struct DaemonClient {
    listen: DaemonListenAddr,
}

impl DaemonClient {
    fn map_error_response(
        code: crate::error::DaemonErrorCode,
        message: String,
        job_id: Option<Uuid>,
        job_type: Option<String>,
    ) -> DaemonError {
        DaemonError::from_remote(code, message, job_id, job_type)
    }

    /// Create a new client for the given listen address.
    pub fn new(listen: DaemonListenAddr) -> Self {
        Self { listen }
    }

    /// Create a client and verify the daemon is reachable.
    pub async fn connect(listen: DaemonListenAddr) -> Result<Self> {
        let client = Self::new(listen);
        client.daemon_status().await?;
        Ok(client)
    }

    /// The listen address this client targets.
    pub fn listen_addr(&self) -> &DaemonListenAddr {
        &self.listen
    }

    /// Unix socket path when this client uses [`DaemonListenAddr::Unix`]; otherwise `None`.
    #[cfg(unix)]
    pub fn unix_socket_path(&self) -> Option<&Path> {
        self.listen.unix_socket_path()
    }

    async fn send_request(&self, request: DaemonRequest) -> Result<DaemonResponse> {
        match &self.listen {
            #[cfg(unix)]
            DaemonListenAddr::Unix(path) => {
                let stream = UnixStream::connect(path).await.map_err(|e| {
                    if e.kind() == std::io::ErrorKind::ConnectionRefused
                        || e.kind() == std::io::ErrorKind::NotFound
                    {
                        DaemonError::DaemonNotRunning
                    } else {
                        DaemonError::ConnectionFailed(format!(
                            "Failed to connect to {:?}: {}",
                            path, e
                        ))
                    }
                })?;
                Self::send_on_stream(stream, request).await
            }
            DaemonListenAddr::Tcp(addr) => {
                let stream = TcpStream::connect(*addr).await.map_err(|e| {
                    if e.kind() == std::io::ErrorKind::ConnectionRefused
                        || e.kind() == std::io::ErrorKind::AddrNotAvailable
                    {
                        DaemonError::DaemonNotRunning
                    } else {
                        DaemonError::ConnectionFailed(format!(
                            "Failed to connect to {}: {}",
                            addr, e
                        ))
                    }
                })?;
                Self::send_on_stream(stream, request).await
            }
            #[cfg(windows)]
            DaemonListenAddr::NamedPipe(path) => {
                let stream = ClientOptions::new().open(path).map_err(|e| {
                    if e.kind() == std::io::ErrorKind::NotFound
                        || e.kind() == std::io::ErrorKind::ConnectionRefused
                    {
                        DaemonError::DaemonNotRunning
                    } else {
                        DaemonError::ConnectionFailed(format!(
                            "Failed to connect to named pipe {:?}: {}",
                            path, e
                        ))
                    }
                })?;
                Self::send_on_stream(stream, request).await
            }
        }
    }

    async fn send_on_stream<S>(stream: S, request: DaemonRequest) -> Result<DaemonResponse>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        let (mut reader, mut writer) = tokio::io::split(stream);
        write_message(&mut writer, &request).await?;
        let response: DaemonResponse = read_message(&mut reader)
            .await?
            .ok_or_else(|| DaemonError::ConnectionFailed("Server closed connection".to_string()))?;
        Ok(response)
    }

    /// Submit correlation metadata to a daemon supporting the versioned protocol.
    /// No automatic retry is attempted against older daemons.
    #[cfg(feature = "distributed-tracing")]
    pub async fn submit_traced_job(
        &self, job_type: &str, payload: serde_json::Value, idempotency_key: Option<String>,
        trace: crate::protocol::JobTraceCarrier,
    ) -> Result<Uuid> {
        let response = self.send_request(DaemonRequest::SubmitTracedJob {
            job_type: job_type.to_owned(), payload, idempotency_key, trace,
        }).await?;
        match response {
            DaemonResponse::JobSubmitted { job_id } => Ok(job_id),
            DaemonResponse::Error { code, message, job_id, job_type } =>
                Err(Self::map_error_response(code, message, job_id, job_type)),
            other => Err(DaemonError::Internal(format!("Unexpected response: {:?}", other))),
        }
    }

    /// Submit a new job for execution.
    pub async fn submit_job(&self, job_type: &str, payload: serde_json::Value) -> Result<Uuid> {
        let response = self
            .send_request(DaemonRequest::SubmitJob {
                job_type: job_type.to_string(),
                payload,
            })
            .await?;

        match response {
            DaemonResponse::JobSubmitted { job_id } => Ok(job_id),
            DaemonResponse::Error {
                code,
                message,
                job_id,
                job_type,
            } => Err(Self::map_error_response(code, message, job_id, job_type)),
            other => Err(DaemonError::Internal(format!(
                "Unexpected response: {:?}",
                other
            ))),
        }
    }

    /// Submit a job with a stable key so an uncertain RPC retry resolves to the
    /// original daemon job instead of starting duplicate work.
    pub async fn submit_job_idempotent(
        &self,
        job_type: &str,
        payload: serde_json::Value,
        idempotency_key: &str,
    ) -> Result<Uuid> {
        let response = self
            .send_request(DaemonRequest::SubmitJobIdempotent {
                job_type: job_type.to_string(),
                payload,
                idempotency_key: idempotency_key.to_string(),
            })
            .await?;

        match response {
            DaemonResponse::JobSubmitted { job_id } => Ok(job_id),
            DaemonResponse::Error {
                code,
                message,
                job_id,
                job_type,
            } => Err(Self::map_error_response(code, message, job_id, job_type)),
            other => Err(DaemonError::Internal(format!(
                "Unexpected response: {:?}",
                other
            ))),
        }
    }

    /// Get details of a job by ID.
    pub async fn get_job(&self, job_id: Uuid) -> Result<Job> {
        let response = self.send_request(DaemonRequest::GetJob { job_id }).await?;

        match response {
            DaemonResponse::JobDetail { job } => Ok(job),
            DaemonResponse::Error {
                code,
                message,
                job_id,
                job_type,
            } => Err(Self::map_error_response(code, message, job_id, job_type)),
            other => Err(DaemonError::Internal(format!(
                "Unexpected response: {:?}",
                other
            ))),
        }
    }

    /// List jobs with optional filters.
    pub async fn list_jobs(
        &self,
        status_filter: Option<JobStatus>,
        limit: Option<usize>,
    ) -> Result<Vec<Job>> {
        let response = self
            .send_request(DaemonRequest::ListJobs {
                status_filter,
                limit,
            })
            .await?;

        match response {
            DaemonResponse::JobList { jobs } => Ok(jobs),
            DaemonResponse::Error {
                code,
                message,
                job_id,
                job_type,
            } => Err(Self::map_error_response(code, message, job_id, job_type)),
            other => Err(DaemonError::Internal(format!(
                "Unexpected response: {:?}",
                other
            ))),
        }
    }

    /// Cancel a job.
    pub async fn cancel_job(&self, job_id: Uuid) -> Result<()> {
        let response = self
            .send_request(DaemonRequest::CancelJob { job_id })
            .await?;

        match response {
            DaemonResponse::JobCancelled { .. } => Ok(()),
            DaemonResponse::Error {
                code,
                message,
                job_id,
                job_type,
            } => Err(Self::map_error_response(code, message, job_id, job_type)),
            other => Err(DaemonError::Internal(format!(
                "Unexpected response: {:?}",
                other
            ))),
        }
    }

    /// Stream log entries for a job.
    pub async fn stream_logs(
        &self,
        job_id: Uuid,
        from_index: usize,
    ) -> Result<(Vec<JobLogEntry>, bool)> {
        let response = self
            .send_request(DaemonRequest::StreamLogs { job_id, from_index })
            .await?;

        match response {
            DaemonResponse::LogEntries {
                job_id: _,
                entries,
                has_more,
            } => Ok((entries, has_more)),
            DaemonResponse::Error {
                code,
                message,
                job_id,
                job_type,
            } => Err(Self::map_error_response(code, message, job_id, job_type)),
            other => Err(DaemonError::Internal(format!(
                "Unexpected response: {:?}",
                other
            ))),
        }
    }

    /// Wait for a job to reach a terminal state.
    pub async fn wait_for_job(&self, job_id: Uuid, timeout_secs: Option<u64>) -> Result<Job> {
        let response = self
            .send_request(DaemonRequest::WaitForJob {
                job_id,
                timeout_secs,
            })
            .await?;

        match response {
            DaemonResponse::JobDetail { job } => Ok(job),
            DaemonResponse::Error {
                code,
                message,
                job_id,
                job_type,
            } => Err(Self::map_error_response(code, message, job_id, job_type)),
            other => Err(DaemonError::Internal(format!(
                "Unexpected response: {:?}",
                other
            ))),
        }
    }

    /// Get the result of a completed job.
    pub async fn get_result(
        &self,
        job_id: Uuid,
    ) -> Result<(JobStatus, Option<serde_json::Value>, Option<String>)> {
        let response = self
            .send_request(DaemonRequest::GetResult { job_id })
            .await?;

        match response {
            DaemonResponse::JobResult {
                job_id: _,
                status,
                result,
                error,
            } => Ok((status, result, error)),
            DaemonResponse::Error {
                code,
                message,
                job_id,
                job_type,
            } => Err(Self::map_error_response(code, message, job_id, job_type)),
            other => Err(DaemonError::Internal(format!(
                "Unexpected response: {:?}",
                other
            ))),
        }
    }

    /// Query daemon status.
    pub async fn daemon_status(&self) -> Result<DaemonStatusInfo> {
        let response = self.send_request(DaemonRequest::DaemonStatus).await?;

        match response {
            DaemonResponse::Status {
                running_jobs,
                queued_jobs,
                total_jobs,
                uptime_secs,
            } => Ok(DaemonStatusInfo {
                running_jobs,
                queued_jobs,
                total_jobs,
                uptime_secs,
            }),
            DaemonResponse::Error {
                code,
                message,
                job_id,
                job_type,
            } => Err(Self::map_error_response(code, message, job_id, job_type)),
            other => Err(DaemonError::Internal(format!(
                "Unexpected response: {:?}",
                other
            ))),
        }
    }

    /// Request graceful shutdown.
    pub async fn shutdown(&self) -> Result<()> {
        let response = self.send_request(DaemonRequest::Shutdown).await?;

        match response {
            DaemonResponse::Ok => Ok(()),
            DaemonResponse::Error {
                code,
                message,
                job_id,
                job_type,
            } => Err(Self::map_error_response(code, message, job_id, job_type)),
            other => Err(DaemonError::Internal(format!(
                "Unexpected response: {:?}",
                other
            ))),
        }
    }

    /// Best-effort check: for Unix sockets, whether the path exists; for TCP and named pipes,
    /// always `false` (use [`Self::is_daemon_running_async`] to probe those).
    pub fn is_daemon_running(listen: &DaemonListenAddr) -> bool {
        match listen {
            #[cfg(unix)]
            DaemonListenAddr::Unix(path) => path.exists(),
            DaemonListenAddr::Tcp(_) => false,
            #[cfg(windows)]
            DaemonListenAddr::NamedPipe(_) => false,
        }
    }

    /// Attempts to connect to verify the daemon is accepting requests.
    pub async fn is_daemon_running_async(listen: &DaemonListenAddr) -> bool {
        match listen {
            #[cfg(unix)]
            DaemonListenAddr::Unix(path) => UnixStream::connect(path).await.is_ok(),
            DaemonListenAddr::Tcp(addr) => TcpStream::connect(*addr).await.is_ok(),
            #[cfg(windows)]
            DaemonListenAddr::NamedPipe(path) => ClientOptions::new().open(path).is_ok(),
        }
    }

    /// Read the bound TCP address from a sidecar file (same path convention as [`crate::server::DaemonConfig::tcp_addr_file`]).
    pub async fn read_tcp_addr_file(path: impl AsRef<std::path::Path>) -> Result<SocketAddr> {
        let text = tokio::fs::read_to_string(path.as_ref())
            .await
            .map_err(DaemonError::from)?;
        let line = text.trim();
        line.parse::<SocketAddr>()
            .map_err(|e| DaemonError::Internal(format!("invalid TCP address file contents: {}", e)))
    }
}
