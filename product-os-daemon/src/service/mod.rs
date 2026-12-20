//! Register and control the daemon as an OS-managed service (systemd, launchd, Windows SCM).
//!
//! # Cargo features
//!
//! - **`service`** — shared types only; [`execute`] returns [`ServiceError::NoBackendForTarget`]
//!   unless you also enable a platform feature.
//! - **`service-linux`** — systemd user/system units on Linux.
//! - **`service-macos`** — LaunchAgents / LaunchDaemons on macOS.
//! - **`service-windows`** — Windows SCM; see [`windows_host`] for the process entry point.
//! - **`service-clap`** — optional [`clap_args::ServiceSubcommand`] for `clap` (flatten into your CLI enum).
//!
//! # Privilege model
//!
//! The default [`ServiceScope::User`](spec::ServiceScope::User) installs per-user units
//! (`~/.config/systemd/user`, `~/Library/LaunchAgents`) and does not require root.  
//! [`ServiceScope::System`](spec::ServiceScope::System) targets system locations and
//! typically requires administrator privileges.
//!
//! # Runtime
//!
//! Under a supervisor, prefer [`crate::DaemonServer::start_without_signals`] (signals only)
//! or [`crate::DaemonServer::start_with_external_shutdown`](crate::DaemonServer::start_with_external_shutdown)
//! (Windows SCM via [`windows_host::try_dispatch_windows_service`](windows_host::try_dispatch_windows_service)).

mod command;
mod error;
mod manager;
mod spec;
mod status;

#[cfg(feature = "service-linux")]
mod render_linux;
#[cfg(feature = "service-macos")]
mod render_macos;

#[cfg(all(feature = "service-linux", target_os = "linux"))]
mod linux;
#[cfg(all(feature = "service-macos", target_os = "macos"))]
mod macos;
#[cfg(all(feature = "service-windows", target_os = "windows"))]
mod windows;
#[cfg(all(feature = "service-windows", target_os = "windows"))]
pub mod windows_host;

#[cfg(feature = "service-clap")]
pub mod clap_args;

pub use command::ServiceCommand;
pub use error::{Result as ServiceResult, ServiceError};
pub use manager::{DefaultServiceManager, ServiceManager};
pub use spec::{InstallOptions, ServiceInstallSpec, ServiceScope};
pub use status::ServiceStatus;

#[cfg(feature = "service-linux")]
pub use render_linux::{systemd_escape_arg, systemd_exec_start_line, systemd_unit_content};
#[cfg(feature = "service-macos")]
pub use render_macos::launchd_plist_xml;

/// Dispatch `cmd` to the platform backend enabled at compile time for this target OS.
pub fn execute(_cmd: ServiceCommand, _spec: &ServiceInstallSpec) -> ServiceResult<ServiceStatus> {
    #[cfg(all(feature = "service-linux", target_os = "linux"))]
    {
        return linux::execute(_cmd, _spec);
    }
    #[cfg(all(feature = "service-macos", target_os = "macos"))]
    {
        return macos::execute(_cmd, _spec);
    }
    #[cfg(all(feature = "service-windows", target_os = "windows"))]
    {
        return windows::execute(_cmd, _spec);
    }
    #[cfg(not(any(
        all(feature = "service-linux", target_os = "linux"),
        all(feature = "service-macos", target_os = "macos"),
        all(feature = "service-windows", target_os = "windows"),
    )))]
    {
        Err(ServiceError::NoBackendForTarget)
    }
}
