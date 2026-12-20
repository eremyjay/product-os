//! Errors returned by service supervisor integration.

use std::fmt;

/// Failure installing, removing, or controlling an OS service entry.
#[derive(Debug)]
pub enum ServiceError {
    /// I/O error writing unit files or invoking helpers.
    Io(std::io::Error),
    /// Invalid service identifier or paths supplied by the caller.
    InvalidSpec(String),
    /// No matching backend was compiled in for this OS (enable the right Cargo feature).
    NoBackendForTarget,
    /// A subprocess such as `systemctl` or `launchctl` exited with a non-zero status.
    CommandFailed {
        /// Program name (for example `systemctl`).
        program: String,
        /// Combined stderr/stdout from the child process.
        output: String,
    },
    /// Windows SCM or helper API error.
    #[cfg(all(feature = "service-windows", target_os = "windows"))]
    Windows(String),
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O error: {}", e),
            Self::InvalidSpec(m) => write!(f, "Invalid service install spec: {}", m),
            Self::NoBackendForTarget => write!(
                f,
                "No service backend for this target OS (enable `service-linux`, `service-macos`, or `service-windows` as appropriate)"
            ),
            Self::CommandFailed { program, output } => {
                write!(f, "`{}` failed: {}", program, output)
            }
            #[cfg(all(feature = "service-windows", target_os = "windows"))]
            Self::Windows(m) => write!(f, "Windows service error: {}", m),
        }
    }
}

impl std::error::Error for ServiceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for ServiceError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

/// Convenience alias.
pub type Result<T> = std::result::Result<T, ServiceError>;
