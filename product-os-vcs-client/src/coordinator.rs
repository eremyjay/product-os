//! Scoped, non-interactive access to the dual coordinator for embedding hosts.
use crate::{dual, git, remote, Mode};
use product_os_patchwork::workloom::{CoordinatorAction, Workloom};
use serde_json::Value;
use std::{
    ffi::OsString,
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

#[derive(Clone, Debug, serde::Serialize)]
pub enum CoordinatorOperation {
    Stage {
        paths: Vec<String>,
    },
    Commit {
        message: String,
    },
    Push,
    Fetch,
    Pull,
    Recover {
        accepted_head: Option<String>,
    },
    Retry {
        accepted_head: Option<String>,
    },
    Reconcile {
        git_tip: String,
        patchwork_tip: String,
    },
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct CoordinatorOutcome {
    pub exit_code: i32,
}

/// A single approved repository. The capability is kept in the native handle
/// and is never included in output or debug formatting.
#[derive(Clone)]
pub struct Coordinator {
    root: PathBuf,
    loom: Workloom,
}

impl Coordinator {
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn open(root: &Path, token: Option<&str>) -> Result<Self, String> {
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        let loom = match token {
            Some(token) => Workloom::open_with_capability(&root, token)?,
            None => Workloom::open(&root)?,
        };
        let coordinator = Self { root, loom };
        coordinator.validate_root()?;
        Ok(coordinator)
    }

    fn validate_root(&self) -> Result<crate::Route, String> {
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
                return Err(format!("{key} is unsupported for scoped coordination"));
            }
        }
        // Linked worktrees and redirected metadata can write outside the
        // approved directory. Require a conventional, local Git directory.
        for name in [".git", ".patchwork"] {
            let path = self.root.join(name);
            if !fs::symlink_metadata(&path)
                .map_err(|e| e.to_string())?
                .file_type()
                .is_dir()
                || path.canonicalize().map_err(|e| e.to_string())? != path
            {
                return Err("coordinator requires local repository metadata directories".into());
            }
        }
        let route = crate::discover(&["-C".into(), self.root.clone().into_os_string()])?;
        if route.mode() != Mode::Dual
            || route.target_directory != self.root
            || dual::root_from(&self.root)? != self.root
        {
            return Err("approved directory must be a configured dual repository root".into());
        }
        let mut command = Command::new(git::real_git()?);
        let output = git::remove_agent_credentials(&mut command)
            .arg("-C")
            .arg(&self.root)
            .args([
                "rev-parse",
                "--show-toplevel",
                "--absolute-git-dir",
                "--git-common-dir",
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err("could not verify Git repository boundaries".into());
        }
        let text = String::from_utf8(output.stdout).map_err(|e| e.to_string())?;
        let paths: Vec<_> = text.lines().collect();
        if paths.len() != 3
            || Path::new(paths[0]).canonicalize().ok().as_ref() != Some(&self.root)
            || Path::new(paths[1]).canonicalize().ok() != Some(self.root.join(".git"))
            || self.root.join(paths[2]).canonicalize().ok() != Some(self.root.join(".git"))
        {
            return Err("Git metadata must remain inside the approved repository".into());
        }
        Ok(route)
    }

    fn stage_arguments(&self, paths: &[String]) -> Result<Vec<OsString>, String> {
        if paths.is_empty() || paths.len() > 100 {
            return Err("stage requires 1 to 100 explicit paths".into());
        }
        let mut args = vec!["add".into(), "--".into()];
        let mut size = 0usize;
        for path in paths {
            size = size.saturating_add(path.len());
            if path.is_empty()
                || path.len() > 1024
                || path.contains('\0')
                || size > 16384
                || Path::new(&path)
                    .components()
                    .any(|c| !matches!(c, Component::Normal(_)))
                || path.split(['/', '\\']).any(|part| {
                    part.is_empty()
                        || part == "."
                        || part == ".."
                        || part.eq_ignore_ascii_case(".git")
                        || part.eq_ignore_ascii_case(".patchwork")
                })
            {
                return Err(
                    "stage paths must be bounded repository-relative paths outside metadata".into(),
                );
            }
            let mut parent = self.root.clone();
            if let Some(relative) = Path::new(&path).parent() {
                for component in relative.components() {
                    parent.push(component);
                    match fs::symlink_metadata(&parent) {
                        Ok(m) if !m.file_type().is_dir() => {
                            return Err("stage path has a non-directory ancestor".into())
                        }
                        Ok(_) => (),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                        Err(e) => return Err(e.to_string()),
                    }
                }
            }
            args.push(format!(":(literal){path}").into());
        }
        Ok(args)
    }

    pub fn status(&self) -> Result<Value, String> {
        self.validate_root()?;
        self.loom
            .authorize_coordinator(CoordinatorAction::Inspect)?;
        dual::status(&self.root)
    }

    /// Validate bounded inputs without performing a write.
    pub fn validate_operation(&self, operation: &CoordinatorOperation) -> Result<(), String> {
        match operation {
            CoordinatorOperation::Stage { paths } => {
                self.stage_arguments(paths)?;
            }
            CoordinatorOperation::Commit { message }
                if message.trim().is_empty() || message.len() > 65536 || message.contains('\0') =>
            {
                return Err("commit requires a nonempty bounded message".into())
            }
            _ => (),
        }
        Ok(())
    }

    /// Check permissions before a host records an operation receipt.
    pub fn authorize(&self, operation: &CoordinatorOperation) -> Result<(), String> {
        self.validate_root()?;
        self.validate_operation(operation)?;
        let action = match operation {
            CoordinatorOperation::Stage { .. } => CoordinatorAction::Stage,
            CoordinatorOperation::Commit { .. } => CoordinatorAction::Commit,
            CoordinatorOperation::Push => CoordinatorAction::Push,
            CoordinatorOperation::Fetch => CoordinatorAction::Fetch,
            CoordinatorOperation::Pull => CoordinatorAction::Pull,
            CoordinatorOperation::Recover { .. }
            | CoordinatorOperation::Retry { .. }
            | CoordinatorOperation::Reconcile { .. } => CoordinatorAction::Recover,
        };
        self.loom.authorize_coordinator(action)?;
        match operation {
            CoordinatorOperation::Retry { .. } => {
                self.loom.authorize_coordinator(CoordinatorAction::Push)?;
                self.loom.authorize_coordinator(CoordinatorAction::Pull)?;
            }
            CoordinatorOperation::Reconcile { .. } => {
                self.loom.authorize_coordinator(CoordinatorAction::Pull)?;
            }
            _ => (),
        }
        Ok(())
    }

    pub fn reconcile_preview(&self) -> Result<Value, String> {
        self.validate_root()?;
        self.loom
            .authorize_coordinator(CoordinatorAction::Inspect)?;
        remote::reconcile_preview(&self.root)
    }

    /// Started operations run to completion. Hosts should check cancellation
    /// before calling and inspect status after an interrupted host process.
    pub fn execute(&self, operation: CoordinatorOperation) -> Result<CoordinatorOutcome, String> {
        self.authorize(&operation)?;
        let action = match &operation {
            CoordinatorOperation::Stage { .. } => CoordinatorAction::Stage,
            CoordinatorOperation::Commit { .. } => CoordinatorAction::Commit,
            CoordinatorOperation::Push => CoordinatorAction::Push,
            CoordinatorOperation::Fetch => CoordinatorAction::Fetch,
            CoordinatorOperation::Pull => CoordinatorAction::Pull,
            CoordinatorOperation::Recover { .. }
            | CoordinatorOperation::Retry { .. }
            | CoordinatorOperation::Reconcile { .. } => CoordinatorAction::Recover,
        };
        self.loom
            .with_coordinator_identity(action, || self.execute_authorized(operation))?
    }

    fn execute_authorized(
        &self,
        operation: CoordinatorOperation,
    ) -> Result<CoordinatorOutcome, String> {
        match &operation {
            CoordinatorOperation::Recover { accepted_head } => {
                dual::recover(&self.root, accepted_head.as_deref())?;
                return Ok(CoordinatorOutcome { exit_code: 0 });
            }
            CoordinatorOperation::Retry { accepted_head } => {
                remote::retry_with_loom(&self.root, accepted_head.as_deref(), &self.loom)?;
                return Ok(CoordinatorOutcome { exit_code: 0 });
            }
            CoordinatorOperation::Reconcile {
                git_tip,
                patchwork_tip,
            } => {
                remote::reconcile_apply_with_loom(
                    &self.root,
                    git_tip,
                    patchwork_tip,
                    Some(&self.loom),
                )?;
                return Ok(CoordinatorOutcome { exit_code: 0 });
            }
            _ => (),
        }
        let route = self.validate_root()?;
        let (action, args): (_, Vec<OsString>) = match operation {
            CoordinatorOperation::Stage { paths } => {
                (CoordinatorAction::Stage, self.stage_arguments(&paths)?)
            }
            CoordinatorOperation::Commit { message } => {
                if message.trim().is_empty() || message.len() > 65536 || message.contains('\0') {
                    return Err("commit requires a nonempty bounded message".into());
                }
                (
                    CoordinatorAction::Commit,
                    vec!["commit".into(), "-m".into(), message.into()],
                )
            }
            CoordinatorOperation::Push => (CoordinatorAction::Push, vec!["push".into()]),
            CoordinatorOperation::Fetch => (CoordinatorAction::Fetch, vec!["fetch".into()]),
            CoordinatorOperation::Pull => (
                CoordinatorAction::Pull,
                vec!["pull".into(), "--ff-only".into()],
            ),
            CoordinatorOperation::Recover { .. }
            | CoordinatorOperation::Retry { .. }
            | CoordinatorOperation::Reconcile { .. } => unreachable!(),
        };
        self.loom.authorize_coordinator(action)?;
        let request = dual::prepare(&route, &args)?;
        let exit_code = match &request {
            dual::DualRequest::Remote(request) => remote::execute_with_loom(request, &self.loom)?,
            _ => dual::execute_with_io(&request, &args, &self.root, true)?,
        };
        Ok(CoordinatorOutcome { exit_code })
    }
}
