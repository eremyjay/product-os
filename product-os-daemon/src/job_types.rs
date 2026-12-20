//! Core job data types for the daemon.
//!
//! Defines [`Job`], [`JobStatus`], [`JobLogEntry`], and [`LogLevel`] which form
//! the backbone of the job system. These types are serializable, cloneable, and
//! designed for both in-memory usage and JSON file persistence.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::timestamp::Timestamp;

/// The lifecycle status of a job.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum JobStatus {
    /// Job is waiting to be picked up by a handler.
    Queued,
    /// Job is currently being executed.
    Running,
    /// Job completed successfully.
    Completed,
    /// Job failed with an error.
    Failed,
    /// Job was cancelled by the user or system.
    Cancelled,
}

/// Severity level for job log entries.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum LogLevel {
    /// Verbose diagnostic information, usually disabled in production.
    Debug,
    /// Normal operational information.
    Info,
    /// Something unexpected but non-fatal.
    Warn,
    /// A failure or significant error.
    Error,
}

/// A single log entry produced during job execution.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct JobLogEntry {
    /// When this log entry was created.
    pub timestamp: Timestamp,
    /// Severity level.
    pub level: LogLevel,
    /// Human-readable log message.
    pub message: String,
}

/// A job tracked by the daemon.
///
/// Jobs are created with [`JobStatus::Queued`], transition to [`JobStatus::Running`]
/// when a handler picks them up, and end in [`JobStatus::Completed`],
/// [`JobStatus::Failed`], or [`JobStatus::Cancelled`].
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Job {
    /// Unique identifier for this job.
    pub id: Uuid,
    /// The type of job (e.g., "build", "deploy", "transform"). Used to route to handlers.
    pub job_type: String,
    /// Arbitrary JSON payload provided at submission time.
    pub payload: serde_json::Value,
    /// Optional distributed correlation metadata, persisted across restarts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace: Option<crate::protocol::JobTraceCarrier>,
    /// Current lifecycle status.
    pub status: JobStatus,
    /// When the job was submitted.
    pub created_at: Timestamp,
    /// When the job started executing (set when status transitions to Running).
    pub started_at: Option<Timestamp>,
    /// When the job finished (set on Completed, Failed, or Cancelled).
    pub completed_at: Option<Timestamp>,
    /// The result payload on success.
    pub result: Option<serde_json::Value>,
    /// Error message on failure.
    pub error: Option<String>,
    /// In-memory log entries. The `.log` sidecar file is the canonical persisted
    /// source of truth; this field is excluded from serde payloads to avoid
    /// duplicating large log histories into job metadata.
    #[serde(default, skip_serializing, skip_deserializing)]
    pub logs: Vec<JobLogEntry>,
}

impl Job {
    /// Create a new job in Queued status.
    pub fn new(job_type: String, payload: serde_json::Value) -> Self {
        Self {
            id: Uuid::new_v4(),
            job_type,
            payload,
            trace: None,
            status: JobStatus::Queued,
            created_at: Timestamp::now(),
            started_at: None,
            completed_at: None,
            result: None,
            error: None,
            logs: Vec::new(),
        }
    }
}
