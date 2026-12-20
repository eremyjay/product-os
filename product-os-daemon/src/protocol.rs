//! Wire protocol for daemon communication.
//!
//! All messages between daemon server and clients are serialized as JSON and
//! framed with a 4-byte big-endian length prefix:
//!
//! ```text
//! [4 bytes: message length (big-endian u32)] [N bytes: JSON payload]
//! ```
//!
//! This module defines [`DaemonRequest`] and [`DaemonResponse`] enums plus
//! helper functions [`write_message`] and [`read_message`] for framing.

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

use crate::error::{DaemonError, DaemonErrorCode, Result};
use crate::job_types::{Job, JobLogEntry, JobStatus};

/// Versioned W3C correlation metadata for a trusted job transport.
/// Unknown versions and invalid values are ignored by the receiver.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JobTraceCarrier {
    /// Wire format version, currently 1.
    pub version: u8,
    /// W3C traceparent header.
    pub traceparent: String,
    /// Optional W3C tracestate header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracestate: Option<String>,
}

/// A request sent from a client to the daemon.
#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "type")]
pub enum DaemonRequest {
    /// Submit a new job for execution.
    SubmitJob {
        /// The job type string used to route to a handler.
        job_type: String,
        /// Arbitrary JSON payload for the job.
        payload: serde_json::Value,
    },
    /// Submit a job with a key that deduplicates retries of the same submission.
    SubmitJobIdempotent {
        /// The job type string used to route to a handler.
        job_type: String,
        /// Arbitrary JSON payload for the job.
        payload: serde_json::Value,
        /// Stable key for retransmitting this logical submission.
        idempotency_key: String,
    },
    /// Submit with optional correlation metadata. Requires a compatible daemon.
    SubmitTracedJob {
        /// Job type.
        job_type: String,
        /// Unmodified application payload.
        payload: serde_json::Value,
        /// Optional stable submission key.
        idempotency_key: Option<String>,
        /// Correlation metadata.
        trace: JobTraceCarrier,
    },
    /// Get details of a specific job.
    GetJob {
        /// UUID of the job to retrieve.
        job_id: Uuid,
    },
    /// List jobs with optional status filter and limit.
    ListJobs {
        /// If set, only return jobs with this status.
        status_filter: Option<JobStatus>,
        /// Maximum number of jobs to return.
        limit: Option<usize>,
    },
    /// Cancel a running or queued job.
    CancelJob {
        /// UUID of the job to cancel.
        job_id: Uuid,
    },
    /// Stream log entries for a job starting from an index.
    StreamLogs {
        /// UUID of the job whose logs to stream.
        job_id: Uuid,
        /// Zero-based index of the first log entry to return.
        from_index: usize,
    },
    /// Block until a job completes, fails, or is cancelled.
    WaitForJob {
        /// UUID of the job to wait for.
        job_id: Uuid,
        /// Optional timeout in seconds.
        timeout_secs: Option<u64>,
    },
    /// Get the result of a completed job.
    GetResult {
        /// UUID of the job whose result to retrieve.
        job_id: Uuid,
    },
    /// Query daemon health and statistics.
    DaemonStatus,
    /// Request graceful daemon shutdown.
    Shutdown,
}

/// A response sent from the daemon to a client.
#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "type")]
pub enum DaemonResponse {
    /// A job was successfully submitted.
    JobSubmitted {
        /// UUID assigned to the newly submitted job.
        job_id: Uuid,
    },
    /// Details of a single job.
    JobDetail {
        /// The full job record.
        job: Job,
    },
    /// A list of jobs.
    JobList {
        /// The matching jobs.
        jobs: Vec<Job>,
    },
    /// A job was successfully cancelled.
    JobCancelled {
        /// UUID of the cancelled job.
        job_id: Uuid,
    },
    /// Log entries for a job, with an indicator if more entries may follow.
    LogEntries {
        /// UUID of the job these logs belong to.
        job_id: Uuid,
        /// The requested log entries.
        entries: Vec<JobLogEntry>,
        /// `true` if the job is still running and may produce more entries.
        has_more: bool,
    },
    /// The result of a completed or failed job.
    JobResult {
        /// UUID of the job.
        job_id: Uuid,
        /// Terminal status of the job.
        status: JobStatus,
        /// Result value if the job completed successfully.
        result: Option<serde_json::Value>,
        /// Error message if the job failed.
        error: Option<String>,
    },
    /// Daemon health and statistics.
    Status {
        /// Number of currently running jobs.
        running_jobs: usize,
        /// Number of queued (waiting) jobs.
        queued_jobs: usize,
        /// Total number of known jobs.
        total_jobs: usize,
        /// Daemon uptime in seconds.
        uptime_secs: u64,
    },
    /// Generic success acknowledgement.
    Ok,
    /// An error occurred processing the request.
    Error {
        /// Stable machine-readable error code.
        code: DaemonErrorCode,
        /// Human-readable error description.
        message: String,
        /// Optional job id associated with the error.
        job_id: Option<Uuid>,
        /// Optional job type associated with the error.
        job_type: Option<String>,
    },
}

impl DaemonResponse {
    /// Build a structured error response from a local daemon error.
    pub fn from_error(error: &DaemonError) -> Self {
        Self::Error {
            code: error.code(),
            message: error.message(),
            job_id: error.job_id(),
            job_type: error.job_type().map(ToOwned::to_owned),
        }
    }
}

/// Maximum allowed message size: 64 MiB. Prevents allocating excessive memory
/// from malformed length prefixes.
const MAX_MESSAGE_SIZE: u32 = 64 * 1024 * 1024;

/// Write a length-prefixed JSON message to an async writer.
///
/// Format: `[4-byte big-endian u32 length][JSON bytes]`
pub async fn write_message<W, T>(writer: &mut W, message: &T) -> Result<()>
where
    W: AsyncWriteExt + Unpin,
    T: Serialize,
{
    let json = serde_json::to_vec(message)?;
    let len = u32::try_from(json.len()).map_err(|_| {
        DaemonError::Internal(format!("Message size {} exceeds u32::MAX", json.len()))
    })?;
    if len > MAX_MESSAGE_SIZE {
        return Err(DaemonError::Internal(format!(
            "Message size {} exceeds maximum {}",
            len, MAX_MESSAGE_SIZE
        )));
    }
    writer.write_all(&len.to_be_bytes()).await?;
    writer.write_all(&json).await?;
    writer.flush().await?;
    Ok(())
}

/// Read a length-prefixed JSON message from an async reader.
///
/// Returns `Ok(None)` if the stream is closed (zero bytes read for the header).
pub async fn read_message<R, T>(reader: &mut R) -> Result<Option<T>>
where
    R: AsyncReadExt + Unpin,
    T: for<'de> Deserialize<'de>,
{
    let mut len_buf = [0u8; 4];
    // A clean close is only possible before the first header byte. A close
    // during the header is a truncated frame and must remain observable.
    if reader.read(&mut len_buf[..1]).await? == 0 {
        return Ok(None);
    }
    reader.read_exact(&mut len_buf[1..]).await?;

    let len = u32::from_be_bytes(len_buf);
    if len > MAX_MESSAGE_SIZE {
        return Err(DaemonError::Internal(format!(
            "Message size {} exceeds maximum {}",
            len, MAX_MESSAGE_SIZE
        )));
    }

    let mut buf = vec![0u8; len as usize];
    reader.read_exact(&mut buf).await?;
    let message = serde_json::from_slice(&buf)?;
    Ok(Some(message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[tokio::test]
    async fn diagnostic_truncated_frames_are_distinct_from_clean_close() {
        let mut empty = Cursor::new(Vec::<u8>::new());
        assert!(read_message::<_, DaemonRequest>(&mut empty)
            .await
            .unwrap()
            .is_none());
        for bytes in [vec![0, 0], vec![0, 0, 0, 4, b'{']] {
            let mut reader = Cursor::new(bytes);
            assert!(matches!(
                read_message::<_, DaemonRequest>(&mut reader).await,
                Err(DaemonError::IoError(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof
            ));
        }
    }

    #[tokio::test]
    async fn test_roundtrip_request() {
        let req = DaemonRequest::DaemonStatus;
        let mut buf = Vec::new();
        write_message(&mut buf, &req).await.unwrap();

        let mut cursor = Cursor::new(buf);
        let decoded: Option<DaemonRequest> = read_message(&mut cursor).await.unwrap();
        assert!(decoded.is_some());
    }

    #[tokio::test]
    async fn test_roundtrip_response() {
        let resp = DaemonResponse::Status {
            running_jobs: 1,
            queued_jobs: 2,
            total_jobs: 10,
            uptime_secs: 300,
        };
        let mut buf = Vec::new();
        write_message(&mut buf, &resp).await.unwrap();

        let mut cursor = Cursor::new(buf);
        let decoded: Option<DaemonResponse> = read_message(&mut cursor).await.unwrap();
        assert!(decoded.is_some());
    }

    #[tokio::test]
    async fn test_read_empty_stream() {
        let mut cursor = Cursor::new(Vec::<u8>::new());
        let result: Result<Option<DaemonRequest>> = read_message(&mut cursor).await;
        assert!(result.unwrap().is_none());
    }

    #[tokio::test]
    async fn test_roundtrip_structured_error_response() {
        let resp = DaemonResponse::Error {
            code: DaemonErrorCode::JobNotFound,
            message: "Job not found".to_string(),
            job_id: Some(Uuid::nil()),
            job_type: None,
        };
        let mut buf = Vec::new();
        write_message(&mut buf, &resp).await.unwrap();

        let mut cursor = Cursor::new(buf);
        let decoded: Option<DaemonResponse> = read_message(&mut cursor).await.unwrap();
        assert!(decoded.is_some());
    }
}

#[cfg(test)]
mod trace_carrier_tests {
    use super::*;
    #[test]
    fn legacy_and_versioned_jobs_round_trip_without_payload_changes() {
        let legacy = r#"{"type":"SubmitJob","job_type":"example","payload":{"value":1}}"#;
        assert!(matches!(
            serde_json::from_str::<DaemonRequest>(legacy).unwrap(),
            DaemonRequest::SubmitJob { .. }
        ));
        let request = DaemonRequest::SubmitTracedJob {
            job_type: "example".into(),
            payload: serde_json::json!({"value": 1}),
            idempotency_key: Some("stable".into()),
            trace: JobTraceCarrier {
                version: 1,
                traceparent: "00-11111111111111111111111111111111-2222222222222222-01".into(),
                tracestate: None,
            },
        };
        let encoded = serde_json::to_string(&request).unwrap();
        match serde_json::from_str::<DaemonRequest>(&encoded).unwrap() {
            DaemonRequest::SubmitTracedJob {
                payload,
                trace,
                idempotency_key,
                ..
            } => {
                assert_eq!(payload, serde_json::json!({"value": 1}));
                assert_eq!(trace.version, 1);
                assert_eq!(idempotency_key.as_deref(), Some("stable"));
            }
            _ => panic!("unexpected request"),
        }
    }
}
