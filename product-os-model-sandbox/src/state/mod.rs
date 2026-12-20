use std::time::Instant;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuditFormat {
    Jsonl,
    Csv,
}

pub(crate) struct AuditWriteFailure {
    pub stage: &'static str,
    pub error: std::io::Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AuditConfig {
    pub enabled: Option<bool>,
    pub log_file: Option<String>,
    pub format: Option<AuditFormat>,
    pub max_entries: Option<usize>,
}

impl AuditConfig {
    pub fn merge(self, other: Self) -> Self {
        Self {
            enabled: other.enabled.or(self.enabled),
            log_file: other.log_file.or(self.log_file),
            format: other.format.or(self.format),
            max_entries: other.max_entries.or(self.max_entries),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum AuditCategory {
    Command,
    FileRead,
    FileWrite,
    FileExecute,
    NetworkConnect,
    NetworkListen,
    EnvironmentRead,
    SignalSend,
    SyscallInvoke,
    DeviceAccess,
    IpcAccess,
    DnsResolve,
    ClipboardRead,
    ClipboardWrite,
    RuntimeInvoke,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEntry {
    pub timestamp: DateTime<Utc>,
    pub category: AuditCategory,
    pub target: String,
    pub verdict: String,
    pub detail: Option<String>,
    pub source_file: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SandboxStats {
    pub commands_allowed: u64,
    pub commands_denied: u64,
    pub files_read: u64,
    pub files_written: u64,
    pub network_connections: u64,
    pub network_denied: u64,
}

/// Placeholder for `Vec<crate::acl::AclRule>` until AclRule construction is needed.
pub type RuntimeRulesPlaceholder = Vec<String>;

#[derive(Debug, Clone)]
pub struct SandboxState {
    pub id: String,
    pub created_at: Instant,
    pub audit_log: Vec<AuditEntry>,
    pub runtime_rules: RuntimeRulesPlaceholder,
    pub stats: SandboxStats,
}

impl SandboxState {
    pub fn new() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            created_at: Instant::now(),
            audit_log: Vec::new(),
            runtime_rules: Vec::new(),
            stats: SandboxStats::default(),
        }
    }

    pub fn log_entry(&mut self, entry: AuditEntry) {
        self.audit_log.push(entry);
    }

    pub fn log_entry_with_limit(&mut self, entry: AuditEntry, max_entries: Option<usize>) {
        self.log_entry(entry);

        if let Some(limit) = max_entries
            && self.audit_log.len() > limit
        {
            let drop_count = self.audit_log.len() - limit;
            self.audit_log.drain(0..drop_count);
        }
    }

    /// Persists an audit entry to a file. Call with `path` and `format` from `AuditConfig`
    /// when file logging is desired.
    pub fn write_audit_entry(
        &self,
        entry: &AuditEntry,
        path: Option<&str>,
        format: Option<&AuditFormat>,
    ) -> std::io::Result<()> {
        self.write_audit_entry_detailed(entry, path, format)
            .map_err(|failure| failure.error)
    }

    pub(crate) fn write_audit_entry_detailed(
        &self,
        entry: &AuditEntry,
        path: Option<&str>,
        format: Option<&AuditFormat>,
    ) -> Result<(), AuditWriteFailure> {
        let Some(path) = path else {
            return Ok(());
        };

        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|error| AuditWriteFailure {
                stage: "audit_open",
                error,
            })?;

        let line = match format {
            Some(AuditFormat::Csv) => format!(
                "{},{},{},{},{},{}\n",
                entry.timestamp.to_rfc3339(),
                format_args!("{:?}", entry.category),
                entry.target,
                entry.verdict,
                entry.detail.as_deref().unwrap_or(""),
                entry.source_file.as_deref().unwrap_or("")
            ),
            _ => {
                let mut json = serde_json::to_string(entry).map_err(|error| AuditWriteFailure {
                    stage: "audit_serialize",
                    error: std::io::Error::other(error),
                })?;
                json.push('\n');
                json
            }
        };

        std::io::Write::write_all(&mut file, line.as_bytes()).map_err(|error| AuditWriteFailure {
            stage: "audit_write",
            error,
        })
    }
}

impl Default for SandboxState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_write_distinguishes_open_failure_and_success() {
        let state = SandboxState::new();
        let entry = AuditEntry {
            timestamp: Utc::now(),
            category: AuditCategory::Command,
            target: "PRIVATE_PAYLOAD".into(),
            verdict: "allow".into(),
            detail: None,
            source_file: None,
        };
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing").join("audit.jsonl");
        let failure = state
            .write_audit_entry_detailed(&entry, missing.to_str(), None)
            .err()
            .unwrap();
        assert_eq!(failure.stage, "audit_open");
        assert_eq!(failure.error.kind(), std::io::ErrorKind::NotFound);
        let path = directory.path().join("audit.jsonl");
        assert!(
            state
                .write_audit_entry_detailed(&entry, path.to_str(), None)
                .is_ok()
        );
        let contents = std::fs::read_to_string(path).unwrap();
        assert_eq!(
            serde_json::from_str::<AuditEntry>(&contents)
                .unwrap()
                .target,
            "PRIVATE_PAYLOAD"
        );
    }

    #[test]
    fn log_entry_with_limit_drops_oldest_entries() {
        let mut state = SandboxState::new();
        for idx in 0..3 {
            state.log_entry_with_limit(
                AuditEntry {
                    timestamp: Utc::now(),
                    category: AuditCategory::Command,
                    target: format!("cmd-{idx}"),
                    verdict: "allow".into(),
                    detail: None,
                    source_file: None,
                },
                Some(2),
            );
        }

        assert_eq!(state.audit_log.len(), 2);
        assert_eq!(state.audit_log[0].target, "cmd-1");
        assert_eq!(state.audit_log[1].target, "cmd-2");
    }
}
