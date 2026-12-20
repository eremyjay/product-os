//! [`ServiceManager`] trait façade.

use super::command::ServiceCommand;
use super::error::Result;
use super::spec::ServiceInstallSpec;
use super::status::ServiceStatus;

/// Platform service operations (systemd, launchd, or Windows SCM).
pub trait ServiceManager: Send + Sync {
    /// Install, remove, lifecycle, or query the supervised daemon for this OS.
    fn execute(&self, cmd: ServiceCommand, spec: &ServiceInstallSpec) -> Result<ServiceStatus>;
}

/// Default [`ServiceManager`] that delegates to [`super::execute`](super::execute).
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultServiceManager;

impl ServiceManager for DefaultServiceManager {
    fn execute(&self, cmd: ServiceCommand, spec: &ServiceInstallSpec) -> Result<ServiceStatus> {
        super::execute(cmd, spec)
    }
}
