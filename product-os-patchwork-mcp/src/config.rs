use std::{
    env,
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub struct Config {
    pub workloom: PathBuf,
    pub patchwork_binary: PathBuf,
    pub capability_token: Option<String>,
    pub coordinator_enabled: bool,
    pub coordinator_local_writes: bool,
    pub coordinator_remote_writes: bool,
    pub coordinator_recovery: bool,
}

impl Config {
    pub fn from_environment() -> Result<Self, String> {
        let mut workloom_argument = None;
        let mut binary_argument = None;
        let mut coordinator_enabled = false;
        let mut coordinator_local_writes = false;
        let mut coordinator_remote_writes = false;
        let mut coordinator_recovery = false;
        let mut arguments = env::args_os().skip(1);
        while let Some(argument) = arguments.next() {
            match argument.to_str() {
                Some("--enable-coordinator") => coordinator_enabled = true,
                Some("--allow-coordinator-local-writes") => coordinator_local_writes = true,
                Some("--allow-coordinator-remote-writes") => coordinator_remote_writes = true,
                Some("--allow-coordinator-recovery") => coordinator_recovery = true,
                Some("--workloom") => {
                    workloom_argument = Some(PathBuf::from(
                        arguments.next().ok_or("--workloom requires a path")?,
                    ));
                }
                Some("--patchwork-bin") => {
                    binary_argument = Some(PathBuf::from(
                        arguments.next().ok_or("--patchwork-bin requires a path")?,
                    ));
                }
                Some("--help" | "-h") => {
                    return Err("usage: patchwork-mcp [--workloom PATH] [--patchwork-bin PATH] [--enable-coordinator] [--allow-coordinator-local-writes] [--allow-coordinator-remote-writes] [--allow-coordinator-recovery]".into());
                }
                _ => return Err(format!("unknown patchwork-mcp argument {:?}", argument)),
            }
        }

        let workloom = choose_path(
            workloom_argument,
            "PATCHWORK_WORKING_DIRECTORY",
            "--workloom",
            "a Workloom directory is required; pass --workloom or set PATCHWORK_WORKING_DIRECTORY",
        )?;
        if !workloom.is_dir() {
            return Err(format!(
                "configured Workloom directory does not exist: {}",
                workloom.display()
            ));
        }
        let workloom = workloom
            .canonicalize()
            .map_err(|error| format!("could not resolve configured Workloom: {error}"))?;

        let explicit_binary =
            binary_argument.or_else(|| env::var_os("PATCHWORK_BIN").map(PathBuf::from));
        let patchwork_binary = match explicit_binary {
            Some(path) => resolve_executable(&path)?,
            None => sibling_patchwork_binary()?.unwrap_or_else(|| PathBuf::from("patchwork")),
        };

        let capability_token = env::var("PATCHWORK_CAPABILITY_TOKEN")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());

        if !coordinator_enabled
            && (coordinator_local_writes || coordinator_remote_writes || coordinator_recovery)
        {
            return Err("coordinator write permissions require --enable-coordinator".into());
        }

        Ok(Self {
            workloom,
            patchwork_binary,
            capability_token,
            coordinator_enabled,
            coordinator_local_writes,
            coordinator_remote_writes,
            coordinator_recovery,
        })
    }
}

fn choose_path(
    argument: Option<PathBuf>,
    environment_name: &str,
    argument_name: &str,
    missing_message: &str,
) -> Result<PathBuf, String> {
    if let Some(argument) = argument {
        if env::var_os(environment_name).is_some() {
            return Err(format!(
                "choose either {argument_name} or {environment_name}"
            ));
        }
        return Ok(argument);
    }
    env::var_os(environment_name)
        .map(PathBuf::from)
        .ok_or_else(|| missing_message.to_owned())
}

fn sibling_patchwork_binary() -> Result<Option<PathBuf>, String> {
    let executable = env::current_exe()
        .map_err(|error| format!("could not locate patchwork-mcp executable: {error}"))?;
    let Some(directory) = executable.parent() else {
        return Ok(None);
    };
    for candidate in binary_names(directory) {
        if candidate.is_file() {
            return candidate.canonicalize().map(Some).map_err(|error| {
                format!("could not resolve bundled Patchwork executable: {error}")
            });
        }
    }
    Ok(None)
}

fn resolve_executable(path: &Path) -> Result<PathBuf, String> {
    if path.components().count() > 1 || path.is_absolute() {
        if !path.is_file() {
            return Err(format!(
                "Patchwork executable does not exist: {}",
                path.display()
            ));
        }
        return path
            .canonicalize()
            .map_err(|error| format!("could not resolve Patchwork executable: {error}"));
    }

    let Some(search_path) = env::var_os("PATH") else {
        return Err("PATH is unavailable and PATCHWORK_BIN is not an executable path".into());
    };
    for directory in env::split_paths(&search_path) {
        let candidate = directory.join(path);
        if candidate.is_file() {
            return candidate
                .canonicalize()
                .map_err(|error| format!("could not resolve Patchwork executable: {error}"));
        }
    }
    Err(format!(
        "could not find Patchwork executable {:?} on PATH",
        path
    ))
}

fn binary_names(directory: &Path) -> Vec<PathBuf> {
    #[cfg(windows)]
    let names = ["patchwork.exe", "pw.exe"];
    #[cfg(not(windows))]
    let names = ["patchwork", "pw"];
    names.iter().map(|name| directory.join(name)).collect()
}
