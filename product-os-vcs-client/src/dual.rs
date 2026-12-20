//! Git-authoritative local coordination. The journal never replays a Git write.
use crate::{git, patchwork, ClientConfig, GitRequest, Mode, Route};
use product_os_patchwork::git_coordination as native;
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DualRequest {
    Create {
        destination: PathBuf,
        source: Option<PathBuf>,
        quiet: bool,
        local_config: Option<Box<ClientConfig>>,
    },
    Read {
        root: PathBuf,
    },
    Stage {
        root: PathBuf,
    },
    Commit {
        root: PathBuf,
    },
    Remote(crate::remote::RemoteRequest),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Kind {
    Stage,
    Commit,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    version: u32,
    id: String,
    kind: Kind,
    branch: String,
    previous_head: Option<String>,
    finished: bool,
    observed_head: Option<String>,
    exit_code: Option<i32>,
}

pub(crate) fn root_from(directory: &Path) -> Result<PathBuf, String> {
    for path in directory.ancestors() {
        if path.join(".patchwork/format.json").is_file() {
            return Ok(path.to_path_buf());
        }
        if path.join(".git").exists()
            || (path.join("HEAD").is_file() && path.join("objects").is_dir())
        {
            break;
        }
    }
    Err("dual repository is not bootstrapped; run vcs-client bootstrap".into())
}

pub(crate) fn prepare(route: &Route, args: &[OsString]) -> Result<DualRequest, String> {
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_NAMESPACE",
        "GIT_REPLACE_REF_BASE",
        "GIT_SHALLOW_FILE",
    ] {
        if std::env::var_os(key).is_some() {
            return Err(format!("{key} is unsupported in dual mode"));
        }
    }
    let request = GitRequest {
        arguments: args.to_vec(),
    };
    let view = request
        .command_view()
        .ok_or("unsupported dual Git request")?;
    let mut i = 0;
    while i < view.globals.len() {
        if view.globals[i] != "-C" || i + 1 >= view.globals.len() {
            return Err("dual mode supports only -C global options".into());
        }
        i += 2;
    }
    let command = view
        .command
        .to_str()
        .ok_or("dual commands require UTF-8 names")?;
    if matches!(command, "init" | "clone") {
        let options = view
            .arguments
            .iter()
            .map(|s| {
                s.to_str()
                    .map(str::to_owned)
                    .ok_or("dual creation requires UTF-8 arguments")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let (quiet, positional) = patchwork::creation_options(&options)?;
        let source = match (command, positional.as_slice()) {
            ("init", [] | [_]) => None,
            ("clone", [source] | [source, _]) => {
                if source.contains("://") || source.contains(':') {
                    return Err("dual clone currently supports local Git sources only".into());
                }
                Some(
                    route
                        .directory
                        .join(source)
                        .canonicalize()
                        .map_err(|e| format!("invalid clone source: {e}"))?,
                )
            }
            _ => return Err("invalid dual init or clone arguments".into()),
        };
        return Ok(DualRequest::Create {
            destination: route.target_directory.clone(),
            source,
            quiet,
            local_config: (route.source == "repository")
                .then(|| route.config.clone())
                .flatten()
                .map(Box::new),
        });
    }
    let root = root_from(&route.directory)?;
    match command {
        "push" | "fetch" | "pull" => {
            crate::remote::prepare(route, &root, command, view.arguments).map(DualRequest::Remote)
        }
        "status" | "diff" | "log" => {
            patchwork::prepare(route, args)?;
            Ok(DualRequest::Read { root })
        }
        "branch"
            if view.arguments.is_empty()
                || view.arguments == [OsString::from("--show-current")]
                || view.arguments == [OsString::from("--list")] =>
        {
            Ok(DualRequest::Read { root })
        }
        "add" => {
            let options: Vec<_> = view
                .arguments
                .iter()
                .map(|s| s.to_str().ok_or("dual paths must be UTF-8"))
                .collect::<Result<_, _>>()?;
            let mut paths = false;
            let mut literal = false;
            for option in &options {
                if !literal && *option == "--" {
                    literal = true;
                } else if !literal && option.starts_with('-') {
                    if !matches!(
                        *option,
                        "-A" | "--all"
                            | "-u"
                            | "--update"
                            | "-p"
                            | "--patch"
                            | "--chmod=+x"
                            | "--chmod=-x"
                    ) {
                        return Err(format!("unsupported dual git add option {option}"));
                    }
                } else {
                    paths = true;
                }
            }
            if !paths
                && !options
                    .iter()
                    .any(|s| matches!(*s, "-A" | "--all" | "-u" | "--update" | "-p" | "--patch"))
            {
                return Err("dual git add requires paths or a staging option".into());
            }
            Ok(DualRequest::Stage { root })
        }
        "restore" | "reset" => {
            patchwork::prepare(route, args)?;
            Ok(DualRequest::Stage { root })
        }
        "commit" => {
            patchwork::prepare(route, args)?;
            Ok(DualRequest::Commit { root })
        }
        _ => Err(format!("git {command} is unsupported in dual local mode")),
    }
}

pub(crate) fn paths(root: &Path) -> (PathBuf, PathBuf) {
    let dir = root.join(".patchwork/adapters/git");
    (dir.join("client.lock"), dir.join("client-operation.json"))
}

pub(crate) fn lock(root: &Path) -> Result<File, String> {
    let (path, _) = paths(root);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.lock().map_err(|e| e.to_string())?;
    Ok(file)
}

pub(crate) fn sync_dir(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    File::open(path)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

pub(crate) fn save<T: Serialize>(path: &Path, journal: &T) -> Result<(), String> {
    save_with(path, journal, |file, bytes| {
        file.write_all(bytes)?;
        file.sync_all()
    })
}

pub(crate) fn save_with<T: Serialize>(
    path: &Path,
    journal: &T,
    write: impl FnOnce(&mut File, &[u8]) -> std::io::Result<()>,
) -> Result<(), String> {
    let parent = path.parent().ok_or("invalid journal path")?;
    let temp = parent.join(format!(
        ".client-operation-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
    ));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        write(
            &mut file,
            &serde_json::to_vec_pretty(journal).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        fs::rename(&temp, path).map_err(|e| e.to_string())?;
        sync_dir(parent)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

pub(crate) fn remove(path: &Path) -> Result<(), String> {
    fs::remove_file(path).map_err(|e| e.to_string())?;
    sync_dir(path.parent().ok_or("invalid journal path")?)
}

struct CreationDirectory(PathBuf);

impl Drop for CreationDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn publish_new_directory(source: &Path, destination: &Path) -> Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let source = CString::new(source.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        let destination =
            CString::new(destination.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        // Both paths remain valid throughout the no-replace rename.
        let result = unsafe {
            #[cfg(target_os = "macos")]
            {
                libc::renamex_np(source.as_ptr(), destination.as_ptr(), libc::RENAME_EXCL) as i64
            }
            #[cfg(target_os = "linux")]
            {
                libc::syscall(
                    libc::SYS_renameat2,
                    libc::AT_FDCWD,
                    source.as_ptr(),
                    libc::AT_FDCWD,
                    destination.as_ptr(),
                    libc::RENAME_NOREPLACE,
                ) as i64
            }
        };
        if result != 0 {
            return Err(format!(
                "could not publish new repository: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (source, destination);
        Err("atomic repository creation is unavailable on this platform".into())
    }
}

fn create(
    destination: &Path,
    source: Option<&Path>,
    quiet: bool,
    local_config: Option<&ClientConfig>,
) -> Result<i32, String> {
    let executable = git::real_git()?;
    let parent = destination
        .parent()
        .ok_or("destination has no parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let name = destination
        .file_name()
        .ok_or("destination needs a directory name")?;
    let destination = parent.join(name);
    if fs::symlink_metadata(&destination).is_ok() {
        return Err("dual creation requires a new destination".into());
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let stage = parent.join(format!(
        ".product-os-vcs-create-{}-{stamp}",
        std::process::id()
    ));
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&stage).map_err(|e| e.to_string())?;
    let stage = CreationDirectory(stage);
    let tree = stage.0.join("worktree");
    let mut command = Command::new(&executable);
    git::remove_agent_credentials(&mut command);
    command.env("PRODUCT_OS_VCS_COORDINATING", "1");
    if let Some(source) = source {
        command
            .args(["clone", "--quiet", "--no-local", "--"])
            .arg(source)
            .arg(&tree);
    } else {
        command.args(["init", "--quiet", "--"]).arg(&tree);
    }
    let output = command.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "Git creation failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    if let Some(config) = local_config {
        let path = tree.join(".patchwork-client.toml");
        if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err("cloned repository configuration must be a regular file".into());
        }
        match fs::read_to_string(&path) {
            Ok(text) => {
                if ClientConfig::parse(&text)?.mode != Mode::Dual {
                    return Err("cloned repository configuration selects a different mode".into());
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)
                    .map_err(|e| e.to_string())?;
                file.write_all(
                    toml::to_string_pretty(config)
                        .map_err(|e| e.to_string())?
                        .as_bytes(),
                )
                .map_err(|e| e.to_string())?;
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    let preview = native::bootstrap_preview(&tree, &executable)?;
    if !preview.errors.is_empty() {
        return Err(format!(
            "unsupported Git history: {}",
            preview.errors.join("; ")
        ));
    }
    native::bootstrap_repository(&tree, &executable, &preview.source_state_id)?;
    publish_new_directory(&tree, &destination)?;
    sync_dir(&parent)?;
    if !output.stderr.is_empty() {
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
    }
    if !quiet {
        if source.is_some() {
            eprintln!(
                "Cloned Git and Patchwork repository into '{}'",
                destination.display()
            );
        } else {
            println!(
                "Initialized Git and Patchwork repository in {}",
                destination.display()
            );
        }
    }
    Ok(0)
}

fn position(root: &Path, executable: &Path) -> Result<(String, Option<String>), String> {
    let run = |args: &[&str]| -> Result<std::process::Output, String> {
        git::remove_agent_credentials(&mut Command::new(executable))
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .map_err(|e| e.to_string())
    };
    let branch = run(&["symbolic-ref", "--quiet", "HEAD"])?;
    if !branch.status.success() {
        return Err("dual mode requires a named Git branch".into());
    }
    let branch = String::from_utf8(branch.stdout)
        .map_err(|e| e.to_string())?
        .trim()
        .to_owned();
    let head = run(&["rev-parse", "--verify", "HEAD"])?;
    let head = if head.status.success() {
        Some(
            String::from_utf8(head.stdout)
                .map_err(|e| e.to_string())?
                .trim()
                .to_owned(),
        )
    } else {
        None
    };
    Ok((branch, head))
}

fn finish(
    root: &Path,
    executable: &Path,
    journal: &Journal,
    accepted: Option<&str>,
) -> Result<(), String> {
    if journal.version != 1 {
        return Err("unsupported coordination journal".into());
    }
    let (branch, head) = position(root, executable)?;
    if branch != journal.branch {
        return Err("Git branch changed; manual reconciliation is required".into());
    }
    if journal.finished && head != journal.observed_head {
        return Err(
            "Git HEAD changed after the recorded operation; manual reconciliation is required"
                .into(),
        );
    }
    if !journal.finished && accepted != Some(head.as_deref().unwrap_or("unborn")) {
        return Err(format!(
            "Git outcome is unknown; ensure the Git process has stopped, inspect Git, and recover with --accept-head {}",
            head.as_deref().unwrap_or("unborn")
        ));
    }
    if journal.kind == Kind::Stage && head != journal.previous_head {
        return Err("Git HEAD changed during staging; manual reconciliation is required".into());
    }
    if journal.kind == Kind::Commit && head != journal.previous_head {
        native::project_git_commit(root, executable)?;
    } else {
        native::project_git_index(root, executable)?;
    }
    Ok(())
}

pub(crate) fn execute(request: &DualRequest, args: &[OsString], cwd: &Path) -> Result<i32, String> {
    execute_with_io(request, args, cwd, false)
}

pub(crate) fn execute_with_io(
    request: &DualRequest,
    args: &[OsString],
    cwd: &Path,
    quiet: bool,
) -> Result<i32, String> {
    let root = match request {
        DualRequest::Remote(request) => return crate::remote::execute(request),
        DualRequest::Create {
            destination,
            source,
            quiet,
            local_config,
        } => {
            return create(
                destination,
                source.as_deref(),
                *quiet,
                local_config.as_deref(),
            )
        }
        DualRequest::Read { root } | DualRequest::Stage { root } | DualRequest::Commit { root } => {
            root
        }
    };
    if matches!(request, DualRequest::Read { .. }) {
        native::coordination_status(root)?;
        return git::run_child_with_io(args, cwd, true, quiet);
    }
    let executable = git::real_git()?;
    let _lock = lock(root)?;
    crate::remote::ensure_local_writable(root)?;
    let (_, journal_path) = paths(root);
    if journal_path.exists() {
        return Err("unfinished dual operation; run vcs-client recover".into());
    }
    let state = native::validate_coordination(root, &executable)?;
    let kind = if matches!(request, DualRequest::Stage { .. }) {
        Kind::Stage
    } else {
        Kind::Commit
    };
    let mut journal = Journal {
        version: 1,
        id: format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos()
        ),
        kind,
        branch: state.git_branch,
        previous_head: state.git_head,
        finished: false,
        observed_head: None,
        exit_code: None,
    };
    save(&journal_path, &journal)?;
    let code = git::run_child_with_io(args, cwd, true, quiet)
        .map_err(|e| format!("{e}; outcome unknown, run vcs-client recover"))?;
    let (_, head) = position(root, &executable)?;
    journal.finished = true;
    journal.observed_head = head;
    journal.exit_code = Some(code);
    save(&journal_path, &journal)?;
    finish(root, &executable, &journal, None)
        .map_err(|e| format!("Git exited {code}; Patchwork projection needs recovery: {e}"))?;
    remove(&journal_path)?;
    Ok(code)
}

/// Recover by inspecting the current Git result. No Git write is repeated.
pub fn recover(directory: &Path, accepted_head: Option<&str>) -> Result<(), String> {
    let root = root_from(&directory.canonicalize().map_err(|e| e.to_string())?)?;
    let executable = git::real_git()?;
    let _lock = lock(&root)?;
    let (_, path) = paths(&root);
    let journal: Journal = serde_json::from_slice(&fs::read(&path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    finish(&root, &executable, &journal, accepted_head)?;
    remove(&path)
}

/// Project externally staged changes while retaining the current Git HEAD.
pub fn sync_index(directory: &Path) -> Result<native::CoordinationStatus, String> {
    let root = root_from(&directory.canonicalize().map_err(|e| e.to_string())?)?;
    let executable = git::real_git()?;
    let _lock = lock(&root)?;
    crate::remote::ensure_local_writable(&root)?;
    if paths(&root).1.exists() {
        return Err("unfinished dual operation; run vcs-client recover".into());
    }
    native::project_git_index(&root, &executable)
}

pub fn status(directory: &Path) -> Result<serde_json::Value, String> {
    let root = root_from(&directory.canonicalize().map_err(|e| e.to_string())?)?;
    let _lock = lock(&root)?;
    let (_, journal) = paths(&root);
    let pending = if journal.exists() {
        Some(
            serde_json::from_slice::<serde_json::Value>(
                &fs::read(journal).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?,
        )
    } else {
        None
    };
    Ok(
        serde_json::json!({ "state": native::coordination_status(&root)?, "operation": pending,
        "remote": crate::remote::status(&root)? }),
    )
}

/// Preview or explicitly apply a Git-to-Patchwork bootstrap.
pub fn bootstrap(directory: &Path, expected: Option<&str>) -> Result<serde_json::Value, String> {
    let executable = git::real_git()?;
    let output = git::remove_agent_credentials(&mut Command::new(&executable))
        .arg("-C")
        .arg(directory)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().into());
    }
    let root = PathBuf::from(
        String::from_utf8(output.stdout)
            .map_err(|e| e.to_string())?
            .trim(),
    )
    .canonicalize()
    .map_err(|e| e.to_string())?;
    if let Some(expected) = expected {
        let state = native::bootstrap_repository(&root, &executable, expected)?;
        Ok(serde_json::json!({"root": root, "state": state}))
    } else {
        let preview = native::bootstrap_preview(&root, &executable)?;
        Ok(serde_json::json!({"root": root, "preview": preview,
            "local_change": "appends /.patchwork/ to Git's local info/exclude if needed"}))
    }
}
