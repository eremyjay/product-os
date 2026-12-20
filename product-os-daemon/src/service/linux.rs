//! systemd user/system units on Linux.

use std::fs;
use std::process::Command;

use super::command::ServiceCommand;
use super::error::{Result, ServiceError};
use super::render_linux::systemd_unit_content;
use super::spec::{ServiceInstallSpec, ServiceScope};
use super::status::ServiceStatus;

fn unit_arg(spec: &ServiceInstallSpec) -> String {
    spec.systemd_unit_name()
}

fn run_systemctl(spec: &ServiceInstallSpec, args: &[&str]) -> Result<std::process::Output> {
    let mut cmd = Command::new("systemctl");
    if matches!(spec.scope, ServiceScope::User) {
        cmd.arg("--user");
    }
    cmd.args(args);
    cmd.output().map_err(ServiceError::from)
}

fn ensure_ok(program: &str, out: std::process::Output) -> Result<()> {
    if out.status.success() {
        return Ok(());
    }
    let mut combined = String::new();
    if !out.stdout.is_empty() {
        combined.push_str(&String::from_utf8_lossy(&out.stdout));
    }
    if !out.stderr.is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(&String::from_utf8_lossy(&out.stderr));
    }
    if combined.trim().is_empty() {
        combined = format!("exit status {}", out.status);
    }
    Err(ServiceError::CommandFailed {
        program: program.to_string(),
        output: combined,
    })
}

fn write_unit_atomic(path: &std::path::Path, contents: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = path.with_extension("service.tmp");
    fs::write(&tmp_path, contents)?;
    fs::rename(&tmp_path, path)?;
    Ok(())
}

/// Execute a service command using systemd.
pub fn execute(cmd: ServiceCommand, spec: &ServiceInstallSpec) -> Result<ServiceStatus> {
    spec.validate().map_err(ServiceError::InvalidSpec)?;
    let unit = unit_arg(spec);
    let path = spec.systemd_unit_path();

    match cmd {
        ServiceCommand::Install(opts) => {
            let body = systemd_unit_content(spec);
            write_unit_atomic(&path, &body)?;
            run_systemctl(spec, &["daemon-reload"]).and_then(|o| ensure_ok("systemctl", o))?;
            if opts.start_now {
                let out = run_systemctl(spec, &["enable", "--now", &unit])?;
                ensure_ok("systemctl", out)?;
            } else {
                let out = run_systemctl(spec, &["enable", &unit])?;
                ensure_ok("systemctl", out)?;
            }
            Ok(ServiceStatus::Installed)
        }
        ServiceCommand::Uninstall => {
            let _ = run_systemctl(spec, &["disable", "--now", &unit]);
            if path.exists() {
                fs::remove_file(&path)?;
            }
            let out = run_systemctl(spec, &["daemon-reload"])?;
            let _ = ensure_ok("systemctl", out);
            Ok(ServiceStatus::Uninstalled)
        }
        ServiceCommand::Start => {
            let out = run_systemctl(spec, &["start", &unit])?;
            ensure_ok("systemctl", out)?;
            Ok(ServiceStatus::Ok)
        }
        ServiceCommand::Stop => {
            let out = run_systemctl(spec, &["stop", &unit])?;
            ensure_ok("systemctl", out)?;
            Ok(ServiceStatus::Ok)
        }
        ServiceCommand::Restart => {
            let out = run_systemctl(spec, &["restart", &unit])?;
            ensure_ok("systemctl", out)?;
            Ok(ServiceStatus::Ok)
        }
        ServiceCommand::Status => {
            if !path.exists() {
                return Ok(ServiceStatus::NotInstalled);
            }
            let out = run_systemctl(spec, &["is-active", &unit])?;
            let text = String::from_utf8_lossy(&out.stdout).trim().to_lowercase();
            match text.as_str() {
                "active" => Ok(ServiceStatus::Running),
                "inactive" | "failed" | "dead" | "activating" => Ok(ServiceStatus::Stopped),
                "" => Ok(ServiceStatus::Unknown(format!(
                    "systemctl is-active exit {:?}",
                    out.status.code()
                ))),
                other => Ok(ServiceStatus::Unknown(other.to_string())),
            }
        }
    }
}
