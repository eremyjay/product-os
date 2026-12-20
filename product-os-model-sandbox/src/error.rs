use std::path::PathBuf;
use std::time::Duration;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum SandboxError {
    #[error("config file not found: {0}")]
    ConfigNotFound(PathBuf),

    #[error("config parse error: {0}")]
    ConfigParse(String),

    #[error("config validation error: {0}")]
    ConfigValidation(String),

    #[error("policy error: {0}")]
    Policy(String),

    #[error("command denied: {command} {args:?}")]
    CommandDenied { command: String, args: Vec<String> },

    #[error("ACL denied: [{category}] {target}: {detail}")]
    AclDenied {
        category: String,
        target: String,
        detail: String,
    },

    #[error("session directory error: {0}")]
    SessionDir(String),

    #[error("signal denied: {signal} to {target}")]
    SignalDenied { signal: String, target: String },

    #[error("command timed out after {0:?}")]
    Timeout(Duration),

    #[error("command idle timed out after {0:?} with no output")]
    IdleTimeout(Duration),

    #[error("command cancelled")]
    Cancelled,

    #[error("command failed to spawn: {0}")]
    SpawnFailed(#[source] std::io::Error),

    #[error("command exited with non-zero status: {0}")]
    NonZeroExit(i32),

    #[error("execution error: {0}")]
    Execution(String),

    #[error("sandbox setup error: {0}")]
    SandboxSetup(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<toml::de::Error> for SandboxError {
    fn from(e: toml::de::Error) -> Self {
        SandboxError::ConfigParse(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, SandboxError>;
