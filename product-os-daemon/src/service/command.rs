//! Service control verbs.

use super::spec::InstallOptions;

/// Operations implemented by platform service managers.
#[derive(Debug, Clone)]
pub enum ServiceCommand {
    /// Write unit/plist (or SCM registration) and optionally start.
    Install(InstallOptions),
    /// Stop (if running), disable, and remove registration.
    Uninstall,
    /// Start the service.
    Start,
    /// Stop the service.
    Stop,
    /// Stop then start.
    Restart,
    /// Query whether the service is running.
    Status,
}
