//! Windows Service Control Manager (SCM).

use std::ffi::OsString;

use windows_service::service::{
    ServiceAccess, ServiceErrorControl, ServiceInfo, ServiceStartType, ServiceState, ServiceType,
};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

use super::command::ServiceCommand;
use super::error::{Result, ServiceError};
use super::spec::ServiceInstallSpec;
use super::status::ServiceStatus;
use super::windows_host::WINDOWS_SERVICE_ENTRY_ARG;

fn werr(e: windows_service::Error) -> ServiceError {
    ServiceError::Windows(e.to_string())
}

fn open_manager_for_install() -> Result<ServiceManager> {
    ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )
    .map_err(werr)
}

fn open_manager_connect() -> Result<ServiceManager> {
    ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).map_err(werr)
}

/// Execute a service command using the Windows SCM.
pub fn execute(cmd: ServiceCommand, spec: &ServiceInstallSpec) -> Result<ServiceStatus> {
    spec.validate().map_err(ServiceError::InvalidSpec)?;
    let name = OsString::from(spec.service_id.clone());

    match cmd {
        ServiceCommand::Install(opts) => {
            let manager = open_manager_for_install()?;
            if let Ok(existing) = manager.open_service(
                &name,
                ServiceAccess::STOP | ServiceAccess::QUERY_STATUS | ServiceAccess::DELETE,
            ) {
                let _ = existing.stop();
                let _ = existing.delete();
            }
            let mut launch_args: Vec<OsString> = vec![OsString::from(WINDOWS_SERVICE_ENTRY_ARG)];
            for a in &spec.run_arguments {
                launch_args.push(OsString::from(a));
            }
            let start_type = if opts.start_now {
                ServiceStartType::AutoStart
            } else {
                ServiceStartType::OnDemand
            };
            let info = ServiceInfo {
                name: name.clone(),
                display_name: OsString::from(spec.display_name.clone()),
                service_type: ServiceType::OWN_PROCESS,
                start_type,
                error_control: ServiceErrorControl::Normal,
                executable_path: spec.program.clone(),
                launch_arguments: launch_args,
                dependencies: vec![],
                account_name: None,
                account_password: None,
            };
            let svc = manager
                .create_service(
                    &info,
                    ServiceAccess::QUERY_STATUS
                        | ServiceAccess::START
                        | ServiceAccess::CHANGE_CONFIG,
                )
                .map_err(werr)?;
            if let Some(desc) = &spec.description {
                let _ = svc.set_description(desc);
            }
            if opts.start_now {
                svc.start(&[] as &[&std::ffi::OsStr]).map_err(werr)?;
            }
            Ok(ServiceStatus::Installed)
        }
        ServiceCommand::Uninstall => {
            let manager = open_manager_connect()?;
            let Ok(svc) = manager.open_service(&name, ServiceAccess::STOP | ServiceAccess::DELETE)
            else {
                return Ok(ServiceStatus::Uninstalled);
            };
            let _ = svc.stop();
            svc.delete().map_err(werr)?;
            Ok(ServiceStatus::Uninstalled)
        }
        ServiceCommand::Start => {
            let manager = open_manager_connect()?;
            let svc = manager
                .open_service(&name, ServiceAccess::START)
                .map_err(werr)?;
            svc.start(&[] as &[&std::ffi::OsStr]).map_err(werr)?;
            Ok(ServiceStatus::Ok)
        }
        ServiceCommand::Stop => {
            let manager = open_manager_connect()?;
            let svc = manager
                .open_service(&name, ServiceAccess::STOP)
                .map_err(werr)?;
            let _ = svc.stop().map_err(werr)?;
            Ok(ServiceStatus::Ok)
        }
        ServiceCommand::Restart => {
            let manager = open_manager_connect()?;
            let svc = manager
                .open_service(&name, ServiceAccess::START | ServiceAccess::STOP)
                .map_err(werr)?;
            let _ = svc.stop().map_err(werr)?;
            svc.start(&[] as &[&std::ffi::OsStr]).map_err(werr)?;
            Ok(ServiceStatus::Ok)
        }
        ServiceCommand::Status => {
            let manager = open_manager_connect()?;
            let Ok(svc) = manager.open_service(&name, ServiceAccess::QUERY_STATUS) else {
                return Ok(ServiceStatus::NotInstalled);
            };
            let st = svc.query_status().map_err(werr)?;
            Ok(match st.current_state {
                ServiceState::Running => ServiceStatus::Running,
                ServiceState::Stopped => ServiceStatus::Stopped,
                other => ServiceStatus::Unknown(format!("{:?}", other)),
            })
        }
    }
}
