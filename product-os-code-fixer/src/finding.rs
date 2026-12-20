//! Finding model: severity, category, and serialization for reports.

use serde::{Deserialize, Serialize};

/// Severity ordering: Error > Warning > Info for comparison and --fail-on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// A single finding (stub, style, etc.).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    /// File path (relative to crate root or absolute).
    pub path: String,
    /// Line number (1-based), if known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// Optional span description (e.g. "10:20-10:30").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub span: Option<String>,
    pub severity: Severity,
    /// Category string (e.g. "stub").
    pub category: String,
    pub message: String,
    /// Optional suggestion or command.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
    /// Optional URL for remediation docs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation_url: Option<String>,
    /// Optional snippet of command output (stdout/stderr) showing what failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}
