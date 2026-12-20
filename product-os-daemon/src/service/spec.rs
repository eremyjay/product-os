//! Install-time specification for a supervised daemon process.

use std::path::{Path, PathBuf};

/// Where to register the service (per-user is the default and does not require admin).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ServiceScope {
    /// Per-user supervisor (systemd user unit, `~/Library/LaunchAgents`, or current-session SCM context).
    #[default]
    User,
    /// System-wide registration (requires elevated privileges).
    System,
}

/// Extra options only used by some backends (for example launchd `KeepAlive`).
#[derive(Debug, Clone, Default)]
pub struct InstallOptions {
    /// If true, enable and start the service immediately after install (systemd: `--now`; launchd: `bootstrap` + `enable`).
    pub start_now: bool,
    /// macOS only: set `KeepAlive` in the LaunchAgent plist.
    pub keep_alive: bool,
}

/// Everything needed to generate a unit file or register with SCM.
#[derive(Debug, Clone)]
pub struct ServiceInstallSpec {
    /// Short stable id: systemd unit stem (without `.service`), launchd `Label`, Windows service name.
    ///
    /// Allowed characters: ASCII letters, digits, `-`, `_`, `.`. Must not be empty.
    pub service_id: String,
    /// Human-readable name (Windows display name; systemd `Description`; launchd unused in plist).
    pub display_name: String,
    /// Optional longer description (systemd `Documentation=` or comments; Windows description).
    pub description: Option<String>,
    /// Absolute path to the binary to execute.
    pub program: PathBuf,
    /// Arguments after the program path (for example `vec!["run".into()]`).
    pub run_arguments: Vec<String>,
    /// Optional working directory for the supervised process.
    pub working_directory: Option<PathBuf>,
    /// Environment variables passed to the supervised process.
    pub environment: Vec<(String, String)>,
    /// User vs system registration.
    pub scope: ServiceScope,
}

impl ServiceInstallSpec {
    /// Validate identifiers and paths; returns an error message suitable for [`crate::service::ServiceError::InvalidSpec`].
    pub fn validate(&self) -> Result<(), String> {
        if self.service_id.is_empty() {
            return Err("service_id must not be empty".into());
        }
        if !self
            .service_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        {
            return Err(
                "service_id may only contain ASCII letters, digits, '-', '_', and '.'".into(),
            );
        }
        if self.display_name.is_empty() {
            return Err("display_name must not be empty".into());
        }
        if !self.program.is_absolute() {
            return Err("program must be an absolute path".into());
        }
        if let Some(wd) = &self.working_directory {
            if !wd.is_absolute() {
                return Err("working_directory must be an absolute path if set".into());
            }
        }
        for (k, _) in &self.environment {
            if k.is_empty() || k.contains('=') {
                return Err(format!("invalid environment variable name: {:?}", k));
            }
        }
        Ok(())
    }

    /// systemd unit file name (`{service_id}.service`).
    pub fn systemd_unit_name(&self) -> String {
        format!("{}.service", self.service_id)
    }

    /// Default path for a user-scoped systemd unit file.
    pub fn systemd_user_unit_path(&self) -> PathBuf {
        systemd_user_dir().join(self.systemd_unit_name())
    }

    /// Default path for a system-scoped systemd unit file.
    pub fn systemd_system_unit_path(&self) -> PathBuf {
        PathBuf::from("/etc/systemd/system").join(self.systemd_unit_name())
    }

    /// Resolved systemd unit path for the configured scope.
    pub fn systemd_unit_path(&self) -> PathBuf {
        match self.scope {
            ServiceScope::User => self.systemd_user_unit_path(),
            ServiceScope::System => self.systemd_system_unit_path(),
        }
    }

    /// Path to the LaunchAgent or LaunchDaemon plist.
    ///
    /// User scope: `~/Library/LaunchAgents/{service_id}.plist`.  
    /// System scope: `/Library/LaunchDaemons/{service_id}.plist` (requires root).
    ///
    /// `service_id` is typically a reverse-DNS label (for example `com.example.mydaemon`).
    pub fn launchd_plist_path(&self) -> PathBuf {
        match self.scope {
            ServiceScope::User => launch_agents_dir().join(format!("{}.plist", self.service_id)),
            ServiceScope::System => {
                PathBuf::from("/Library/LaunchDaemons").join(format!("{}.plist", self.service_id))
            }
        }
    }
}

fn systemd_user_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"));
    base.join("systemd/user")
}

fn launch_agents_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(|h| Path::new(&h).join("Library/LaunchAgents"))
        .unwrap_or_else(|| PathBuf::from("Library/LaunchAgents"))
}
