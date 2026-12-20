//! Host the daemon under the Windows Service Control Manager.
//!
//! Install the service with [`super::execute`](super::execute) using a
//! [`super::ServiceInstallSpec`](super::ServiceInstallSpec) whose `run_arguments` are
//! appended after [`WINDOWS_SERVICE_ENTRY_ARG`]. The binary path in the spec must match
//! the installed image path.
//!
//! In `main`, call [`try_dispatch_windows_service`] before starting your interactive CLI.
//! If it returns `Some`, the process is running as a service and the function does not return
//! until the service stops.

use std::ffi::OsString;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use tokio::sync::watch;
use windows_service::define_windows_service;
use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_dispatcher;

use crate::error::Result as DaemonResult;

/// First argv after the executable when launched from SCM (must match install `launch_arguments`).
pub const WINDOWS_SERVICE_ENTRY_ARG: &str = "--product-os-daemon-windows-service";

type Runner = Box<
    dyn FnOnce(watch::Receiver<bool>) -> Pin<Box<dyn Future<Output = DaemonResult<()>> + Send>>
        + Send,
>;

static WINDOWS_SERVICE_RUNNER: OnceLock<Mutex<Option<Runner>>> = OnceLock::new();

define_windows_service!(ffi_service_main, service_main_entry);

fn service_main_entry(arguments: Vec<OsString>) {
    if let Err(e) = run_service_inner(arguments) {
        tracing::error!("Windows service failed: {}", e);
    }
}

fn run_service_inner(arguments: Vec<OsString>) -> std::result::Result<(), String> {
    let service_name = arguments
        .get(0)
        .cloned()
        .unwrap_or_else(|| OsString::from("product_os_daemon"));
    let runner_cell = WINDOWS_SERVICE_RUNNER
        .get()
        .ok_or_else(|| "internal error: service runner not registered".to_string())?;
    let runner = runner_cell
        .lock()
        .map_err(|e| e.to_string())?
        .take()
        .ok_or_else(|| "internal error: service runner already consumed".to_string())?;

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let shutdown_tx_ctrl = shutdown_tx.clone();

    let status_handle =
        service_control_handler::register(service_name, move |control_event| match control_event {
            ServiceControl::Stop => {
                let _ = shutdown_tx_ctrl.send(true);
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        })
        .map_err(|e| e.to_string())?;

    let mut status = ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::StartPending,
        controls_accepted: ServiceControlAccept::empty(),
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::from_secs(10),
        process_id: None,
    };
    status_handle
        .set_service_status(status.clone())
        .map_err(|e| e.to_string())?;

    status.current_state = ServiceState::Running;
    status.controls_accepted = ServiceControlAccept::STOP;
    status.wait_hint = Duration::default();
    status_handle
        .set_service_status(status.clone())
        .map_err(|e| e.to_string())?;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;

    let run_result = rt.block_on(runner(shutdown_rx));

    status.current_state = ServiceState::StopPending;
    status.controls_accepted = ServiceControlAccept::empty();
    status_handle
        .set_service_status(status.clone())
        .map_err(|e| e.to_string())?;

    if let Err(e) = run_result {
        tracing::error!("Daemon exited with error: {}", e);
    }

    status.current_state = ServiceState::Stopped;
    status_handle
        .set_service_status(status)
        .map_err(|e| e.to_string())?;

    Ok(())
}

/// If the process was started by SCM with [`WINDOWS_SERVICE_ENTRY_ARG`] as the first argument,
/// registers `runner`, blocks in the service dispatcher, and never returns `None`.
///
/// `registered_name` must match the service name passed to [`service_dispatcher::start`](service_dispatcher::start)
/// and the name used when installing the service.
pub fn try_dispatch_windows_service<F, Fut>(
    registered_name: impl AsRef<std::ffi::OsStr>,
    runner: F,
) -> Option<windows_service::Result<()>>
where
    F: FnOnce(watch::Receiver<bool>) -> Fut + Send + 'static,
    Fut: Future<Output = DaemonResult<()>> + Send + 'static,
{
    if std::env::args().nth(1).as_deref() != Some(WINDOWS_SERVICE_ENTRY_ARG) {
        return None;
    }
    let cell = WINDOWS_SERVICE_RUNNER.get_or_init(|| Mutex::new(None));
    *cell.lock().expect("runner mutex") = Some(Box::new(move |rx| Box::pin(runner(rx))));
    Some(service_dispatcher::start(registered_name, ffi_service_main))
}
