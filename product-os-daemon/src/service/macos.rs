//! launchd LaunchAgents / LaunchDaemons on macOS.

use std::fs;
use std::process::Command;
use std::process::Output;
use std::thread;
use std::time::Duration;

use super::command::ServiceCommand;
use super::error::{Result, ServiceError};
use super::render_macos::launchd_plist_xml;
use super::spec::{ServiceInstallSpec, ServiceScope};
use super::status::ServiceStatus;

fn uid() -> Result<String> {
    let out = Command::new("/usr/bin/id").arg("-u").output()?;
    if !out.status.success() {
        return Err(ServiceError::CommandFailed {
            program: "id".to_string(),
            output: String::from_utf8_lossy(&out.stderr).into_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn launch_domain_target(spec: &ServiceInstallSpec) -> Result<String> {
    Ok(match spec.scope {
        ServiceScope::User => format!("gui/{}", uid()?),
        ServiceScope::System => "system".to_string(),
    })
}

fn run_launchctl(args: &[&str]) -> Result<std::process::Output> {
    Command::new("/bin/launchctl")
        .args(args)
        .output()
        .map_err(ServiceError::from)
}

fn ensure_ok(program: &str, out: std::process::Output) -> Result<()> {
    if out.status.success() {
        return Ok(());
    }
    let mut combined = String::new();
    combined.push_str(&String::from_utf8_lossy(&out.stdout));
    if !combined.is_empty() && !out.stderr.is_empty() {
        combined.push('\n');
    }
    combined.push_str(&String::from_utf8_lossy(&out.stderr));
    if combined.trim().is_empty() {
        combined = format!("exit status {}", out.status);
    }
    Err(ServiceError::CommandFailed {
        program: program.to_string(),
        output: combined,
    })
}

fn plist_path(spec: &ServiceInstallSpec) -> String {
    spec.launchd_plist_path().to_string_lossy().into_owned()
}

fn launchd_service_target(domain: &str, label: &str) -> String {
    format!("{domain}/{label}")
}

const LAUNCHCTL_RETRY_DELAYS: [Duration; 6] = [
    Duration::from_millis(100),
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];

fn output_text(out: &Output) -> String {
    let mut combined = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !combined.is_empty() && !stderr.is_empty() {
        combined.push('\n');
    }
    combined.push_str(&stderr);
    combined
}

fn command_failed(program: &str, out: Output) -> ServiceError {
    let output = output_text(&out);
    ServiceError::CommandFailed {
        program: program.to_string(),
        output: if output.trim().is_empty() {
            format!("exit status {}", out.status)
        } else {
            output
        },
    }
}

fn service_not_loaded(out: &Output) -> bool {
    let text = output_text(out).to_ascii_lowercase();
    text.contains("could not find service")
        || text.contains("service not found")
        || text.contains("no such service")
        || text.contains("no such process")
}

fn transient_launchctl_error(out: &Output) -> bool {
    let text = output_text(out).to_ascii_lowercase();
    text.contains("bootstrap failed: 5")
        || text.contains("input/output error")
        || text.contains("i/o error")
        || text.contains("no such process")
}

fn launchd_print(domain: &str, label: &str) -> Result<Option<String>> {
    let target = launchd_service_target(domain, label);
    let out = run_launchctl(&["print", &target])?;
    if out.status.success() {
        return Ok(Some(String::from_utf8_lossy(&out.stdout).into_owned()));
    }
    if service_not_loaded(&out) {
        return Ok(None);
    }
    Err(command_failed("launchctl print", out))
}

fn bootout_if_present(domain: &str, label: &str) -> Result<()> {
    let target = launchd_service_target(domain, label);
    for attempt in 0..=LAUNCHCTL_RETRY_DELAYS.len() {
        let out = run_launchctl(&["bootout", &target])?;
        if out.status.success() {
            return wait_until_unloaded(domain, label);
        }

        if service_not_loaded(&out) {
            return Ok(());
        }
        if transient_launchctl_error(&out) && attempt < LAUNCHCTL_RETRY_DELAYS.len() {
            thread::sleep(LAUNCHCTL_RETRY_DELAYS[attempt]);
            continue;
        }
        if launchd_print(domain, label)?.is_none() {
            return Ok(());
        }
        if !transient_launchctl_error(&out) || attempt == LAUNCHCTL_RETRY_DELAYS.len() {
            return Err(command_failed("launchctl bootout", out));
        }
    }
    unreachable!("bootout retry loop returns its final failure")
}

fn wait_until_unloaded(domain: &str, label: &str) -> Result<()> {
    const POLL_INTERVAL: Duration = Duration::from_millis(100);
    const MAX_POLLS: usize = 50;
    for _ in 0..MAX_POLLS {
        if launchd_print(domain, label)?.is_none() {
            return Ok(());
        }
        thread::sleep(POLL_INTERVAL);
    }
    Err(ServiceError::CommandFailed {
        program: "launchctl bootout".into(),
        output: format!("service {domain}/{label} remained loaded after bootout"),
    })
}

fn bootstrap_with_retry<B, U, S>(mut bootstrap: B, mut bootout: U, mut pause: S) -> Result<Output>
where
    B: FnMut() -> Result<Output>,
    U: FnMut() -> Result<()>,
    S: FnMut(Duration),
{
    for attempt in 0..=LAUNCHCTL_RETRY_DELAYS.len() {
        let out = bootstrap()?;
        if out.status.success() || !transient_launchctl_error(&out) {
            return Ok(out);
        }
        if attempt == LAUNCHCTL_RETRY_DELAYS.len() {
            return Ok(out);
        }
        bootout()?;
        pause(LAUNCHCTL_RETRY_DELAYS[attempt]);
    }
    unreachable!("bootstrap retry loop always returns its last output")
}

fn bootstrap_service(domain: &str, plist: &str, label: &str) -> Result<()> {
    let out = bootstrap_with_retry(
        || run_launchctl(&["bootstrap", domain, plist]),
        || bootout_if_present(domain, label),
        thread::sleep,
    )?;
    ensure_ok("launchctl bootstrap", out)
}

fn launchd_status(text: &str) -> ServiceStatus {
    let state = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("state = "))
        .map(str::trim);
    match state {
        Some("running") => ServiceStatus::Running,
        Some("not running") => ServiceStatus::Stopped,
        Some(state) => ServiceStatus::Unknown(launchd_status_detail(state, text)),
        None => ServiceStatus::Unknown("launchctl print did not contain a service state".into()),
    }
}

fn launchd_status_detail(state: &str, text: &str) -> String {
    let detail = text
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("job state =") || line.starts_with("last exit code ="))
        .collect::<Vec<_>>()
        .join("; ");
    if detail.is_empty() {
        format!("launchd state = {state}")
    } else {
        format!("launchd state = {state}; {detail}")
    }
}

fn wait_until_running(domain: &str, label: &str) -> Result<()> {
    const POLL_INTERVAL: Duration = Duration::from_millis(100);
    const MAX_POLLS: usize = 100;
    let mut last_state = "service is not loaded".to_string();
    for _ in 0..MAX_POLLS {
        if let Some(text) = launchd_print(domain, label)? {
            match launchd_status(&text) {
                ServiceStatus::Running => return Ok(()),
                ServiceStatus::Unknown(detail) => last_state = detail,
                ServiceStatus::Stopped => last_state = "launchd state = not running".into(),
                _ => {}
            }
        } else {
            last_state = "service is not loaded".into();
        }
        thread::sleep(POLL_INTERVAL);
    }
    Err(ServiceError::CommandFailed {
        program: "launchctl".into(),
        output: format!("service {domain}/{label} did not reach running state: {last_state}"),
    })
}

/// Execute a service command using launchd.
pub fn execute(cmd: ServiceCommand, spec: &ServiceInstallSpec) -> Result<ServiceStatus> {
    spec.validate().map_err(ServiceError::InvalidSpec)?;
    let plist = plist_path(spec);
    let domain = launch_domain_target(spec)?;
    let label = spec.service_id.as_str();

    match cmd {
        ServiceCommand::Install(opts) => {
            let body = launchd_plist_xml(spec, opts.keep_alive);
            if let Some(parent) = spec.launchd_plist_path().parent() {
                fs::create_dir_all(parent)?;
            }
            let tmp = spec.launchd_plist_path().with_extension("plist.tmp");
            fs::write(&tmp, &body)?;
            // Unload before replacing the plist. launchd may retain a managed
            // registration for the old executable even after the file changes.
            bootout_if_present(&domain, label)?;
            fs::rename(&tmp, spec.launchd_plist_path())?;
            bootstrap_service(&domain, &plist, label)?;
            if opts.start_now {
                let target = launchd_service_target(&domain, label);
                let out = run_launchctl(&["kickstart", "-k", &target])?;
                ensure_ok("launchctl", out)?;
                wait_until_running(&domain, label)?;
            }
            Ok(ServiceStatus::Installed)
        }
        ServiceCommand::Uninstall => {
            bootout_if_present(&domain, label)?;
            let p = spec.launchd_plist_path();
            if p.exists() {
                fs::remove_file(&p)?;
            }
            let tmp = p.with_extension("plist.tmp");
            if tmp.exists() {
                fs::remove_file(tmp)?;
            }
            Ok(ServiceStatus::Uninstalled)
        }
        ServiceCommand::Start => {
            let target = launchd_service_target(&domain, label);
            let out = run_launchctl(&["kickstart", &target])?;
            ensure_ok("launchctl", out)?;
            wait_until_running(&domain, label)?;
            Ok(ServiceStatus::Ok)
        }
        ServiceCommand::Stop => {
            bootout_if_present(&domain, label)?;
            Ok(ServiceStatus::Ok)
        }
        ServiceCommand::Restart => {
            bootout_if_present(&domain, label)?;
            bootstrap_service(&domain, &plist, label)?;
            let target = launchd_service_target(&domain, label);
            let out = run_launchctl(&["kickstart", "-k", &target])?;
            ensure_ok("launchctl", out)?;
            wait_until_running(&domain, label)?;
            Ok(ServiceStatus::Ok)
        }
        ServiceCommand::Status => {
            if !spec.launchd_plist_path().exists() {
                return Ok(ServiceStatus::NotInstalled);
            }
            match launchd_print(&domain, label)? {
                Some(text) => Ok(launchd_status(&text)),
                None => Ok(ServiceStatus::Stopped),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    fn output(code: i32, stderr: &str) -> Output {
        Output {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    #[test]
    fn launchd_status_maps_known_states_and_preserves_diagnostics() {
        assert_eq!(launchd_status("state = running\n"), ServiceStatus::Running);
        assert_eq!(
            launchd_status("state = not running\n"),
            ServiceStatus::Stopped
        );
        assert_eq!(
            launchd_status("state = spawn scheduled\njob state = waiting\nlast exit code = 5\n"),
            ServiceStatus::Unknown(
                "launchd state = spawn scheduled; job state = waiting; last exit code = 5".into()
            )
        );
        assert_eq!(
            launchd_status("job state = waiting\n"),
            ServiceStatus::Unknown("launchctl print did not contain a service state".into())
        );
    }

    #[test]
    fn bootstrap_retries_transient_managed_registration_failure() {
        let mut bootstrap_calls = 0;
        let mut bootout_calls = 0;
        let mut pauses = Vec::new();

        let result = bootstrap_with_retry(
            || {
                bootstrap_calls += 1;
                if bootstrap_calls == 1 {
                    Ok(output(5, "Bootstrap failed: 5: Input/output error"))
                } else {
                    Ok(output(0, ""))
                }
            },
            || {
                bootout_calls += 1;
                Ok(())
            },
            |delay| pauses.push(delay),
        )
        .expect("bootstrap retry should succeed");

        assert!(result.status.success());
        assert_eq!(bootstrap_calls, 2);
        assert_eq!(bootout_calls, 1);
        assert_eq!(pauses, vec![LAUNCHCTL_RETRY_DELAYS[0]]);
    }

    #[test]
    fn bootstrap_does_not_retry_permanent_failure() {
        let mut bootstrap_calls = 0;
        let mut bootout_calls = 0;
        let mut pauses = Vec::new();

        let result = bootstrap_with_retry(
            || {
                bootstrap_calls += 1;
                Ok(output(5, "Bootstrap failed: invalid property list"))
            },
            || {
                bootout_calls += 1;
                Ok(())
            },
            |delay| pauses.push(delay),
        )
        .expect("permanent command failures are returned for caller handling");

        assert!(!result.status.success());
        assert_eq!(bootstrap_calls, 1);
        assert_eq!(bootout_calls, 0);
        assert!(pauses.is_empty());
        assert!(!transient_launchctl_error(&result));
    }

    #[test]
    fn launchctl_error_classification_handles_missing_and_transient_services() {
        let missing = output(113, "Could not find service \"gui/501/example\"");
        let stale_registration = output(5, "Bootstrap failed: 5: Input/output error");

        assert!(service_not_loaded(&missing));
        assert!(!transient_launchctl_error(&missing));
        assert!(transient_launchctl_error(&stale_registration));
    }

    #[test]
    fn launchctl_service_commands_use_one_fully_qualified_target() {
        assert_eq!(
            launchd_service_target("gui/501", "com.productos.agents-daemon"),
            "gui/501/com.productos.agents-daemon"
        );
    }
}
