//! Optional `clap` CLI subtree for service commands.

use clap::Subcommand;

use super::command::ServiceCommand;
use super::spec::InstallOptions;

/// Subcommands for installing and controlling the daemon under the OS supervisor.
///
/// Merge into your top-level `clap` `Subcommand` enum with `#[command(flatten)]`.
#[derive(Debug, Clone, Subcommand)]
pub enum ServiceSubcommand {
    /// Write the unit or plist (or SCM entry) and optionally start the daemon.
    Install {
        /// Start immediately after install (systemd `--now`; launchd `kickstart`).
        #[arg(long, default_value_t = false)]
        start_now: bool,
        /// macOS only: add `KeepAlive` to the LaunchAgent plist.
        #[arg(long, default_value_t = false)]
        keep_alive: bool,
    },
    /// Stop, disable, and remove the supervisor entry.
    Uninstall,
    /// Start the service.
    Start,
    /// Stop the service.
    Stop,
    /// Restart the service.
    Restart,
    /// Print whether the service is running.
    Status,
}

impl ServiceSubcommand {
    /// Convert parsed CLI into a [`ServiceCommand`].
    pub fn to_service_command(&self) -> ServiceCommand {
        match self {
            ServiceSubcommand::Install {
                start_now,
                keep_alive,
            } => ServiceCommand::Install(InstallOptions {
                start_now: *start_now,
                keep_alive: *keep_alive,
            }),
            ServiceSubcommand::Uninstall => ServiceCommand::Uninstall,
            ServiceSubcommand::Start => ServiceCommand::Start,
            ServiceSubcommand::Stop => ServiceCommand::Stop,
            ServiceSubcommand::Restart => ServiceCommand::Restart,
            ServiceSubcommand::Status => ServiceCommand::Status,
        }
    }
}
