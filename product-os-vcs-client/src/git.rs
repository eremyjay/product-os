use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) fn remove_agent_credentials(command: &mut Command) -> &mut Command {
    for key in [
        "PATCHWORK_CAPABILITY_TOKEN",
        "PATCHWORK_ACTOR_ID",
        "PATCHWORK_RUN_ID",
        "PATCHWORK_AGENT_ACTOR_ID",
        "PATCHWORK_AGENT_CAPABILITY_ID",
        "PATCHWORK_AGENT_PATH_PREFIXES",
    ] {
        command.env_remove(key);
    }
    command
}

/// Find a real Git executable, excluding this shim. An explicit path is
/// supplied by the user through the trusted environment only.
pub fn real_git() -> Result<PathBuf, String> {
    let current = env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(|e| e.to_string())?;
    let sibling_shim = current
        .parent()
        .filter(|parent| {
            parent
                .join(if cfg!(windows) {
                    "vcs-client.exe"
                } else {
                    "vcs-client"
                })
                .is_file()
        })
        .and_then(|parent| parent.join("git").canonicalize().ok());
    let validate = |path: &Path| -> Result<PathBuf, String> {
        let resolved = path
            .canonicalize()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if resolved == current || sibling_shim.as_ref() == Some(&resolved) || !resolved.is_file() {
            return Err("real Git must be a different executable from the shim".into());
        }
        Ok(resolved)
    };
    if let Some(path) = env::var_os("PRODUCT_OS_VCS_REAL_GIT") {
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            return Err("PRODUCT_OS_VCS_REAL_GIT must be an absolute path".into());
        }
        return validate(&path);
    }
    let path = env::var_os("PATH").ok_or("PATH is unavailable; set PRODUCT_OS_VCS_REAL_GIT")?;
    for directory in env::split_paths(&path) {
        let candidate = directory.join("git");
        if let Ok(resolved) = validate(&candidate) {
            return Ok(resolved);
        }
    }
    Err("real Git not found; set PRODUCT_OS_VCS_REAL_GIT".into())
}

pub fn delegate(args: &[OsString]) -> Result<i32, String> {
    let mut command = Command::new(real_git()?);
    command.args(args);
    set_delegation_depth(&mut command)?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(format!("could not execute Git: {}", command.exec()))
    }
    #[cfg(not(unix))]
    {
        command
            .status()
            .map(|status| status.code().unwrap_or(1))
            .map_err(|e| e.to_string())
    }
}

pub(crate) fn run_child(args: &[OsString], cwd: &Path) -> Result<i32, String> {
    run_child_with_coordination(args, cwd, false)
}

pub(crate) fn run_child_with_coordination(
    args: &[OsString],
    cwd: &Path,
    coordinating: bool,
) -> Result<i32, String> {
    run_child_with_io(args, cwd, coordinating, false)
}

pub(crate) fn run_child_with_io(
    args: &[OsString],
    cwd: &Path,
    coordinating: bool,
    quiet: bool,
) -> Result<i32, String> {
    let mut command = Command::new(real_git()?);
    command.current_dir(cwd).args(args);
    if quiet {
        use std::process::Stdio;
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command.env("GIT_TERMINAL_PROMPT", "0");
        remove_agent_credentials(&mut command);
    }
    if coordinating {
        command.env("PRODUCT_OS_VCS_COORDINATING", "1");
    }
    set_delegation_depth(&mut command)?;
    let status = command.status().map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        Ok(status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)))
    }
    #[cfg(not(unix))]
    {
        Ok(status.code().unwrap_or(1))
    }
}

fn set_delegation_depth(command: &mut Command) -> Result<(), String> {
    let depth = env::var("PRODUCT_OS_VCS_DELEGATION_DEPTH")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0);
    if depth >= 8 {
        return Err("Git delegation recursion detected; set PRODUCT_OS_VCS_REAL_GIT to the real Git executable".into());
    }
    command.env("PRODUCT_OS_VCS_DELEGATION_DEPTH", (depth + 1).to_string());
    Ok(())
}
