//! Runtime status reported by service control commands.

/// High-level state returned from `status` and some other operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceStatus {
    /// Service is loaded and running (active).
    Running,
    /// Service is installed but not running.
    Stopped,
    /// Service unit exists but state could not be mapped to running/stopped.
    Unknown(String),
    /// No unit or plist is installed for this identifier.
    NotInstalled,
    /// Install completed successfully (install command).
    Installed,
    /// Uninstall completed successfully.
    Uninstalled,
    /// Start/stop/restart completed without parsing further state.
    Ok,
}
