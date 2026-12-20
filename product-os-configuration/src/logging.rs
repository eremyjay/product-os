//! Logging configuration structures

use core::default::Default;
use serde::{Deserialize, Serialize};

/// Log level for the application
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
pub enum LogLevel {
    /// Error level - only errors
    ERROR,
    /// Warning level - warnings and errors
    WARN,
    /// Info level - informational messages, warnings, and errors
    INFO,
    /// Debug level - debug messages and all above
    DEBUG,
    /// Trace level - trace messages and all above
    TRACE,
    /// Logging disabled
    #[default]
    OFF,
}

/// Logging configuration
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Logging {
    /// The log level for the application
    pub level: LogLevel,
}
