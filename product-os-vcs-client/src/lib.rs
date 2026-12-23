//! Directory-routed Git and Patchwork requests.
//!
//! Planning never mutates a repository. Unsupported native and dual requests
//! are rejected before execution. Git passthrough retains the original argv.

mod config;
mod coordinator;
mod discovery;
mod dual;
mod git;
mod install;
#[cfg(feature = "observability")]
mod observability;
mod patchwork;
mod remote;

pub use config::{ClientConfig, Mode};
pub use coordinator::{Coordinator, CoordinatorOperation, CoordinatorOutcome};
pub use discovery::{discover, Route};
pub use dual::{
    bootstrap as bootstrap_dual, recover as recover_dual, status as dual_status,
    sync_index as sync_dual_index, DualRequest,
};
pub use git::{delegate, real_git};
pub use install::{install, uninstall};
pub use patchwork::{NativeCommand, NativeDiffFormat, NativeRequest};
pub use remote::{
    abandon as abandon_remote, reconcile_apply, reconcile_preview, retry as retry_remote,
    RemoteRequest,
};

use std::{ffi::OsString, path::PathBuf};

/// Lossless input from a Git-compatible caller.
#[derive(Clone, Debug)]
pub struct GitRequest {
    pub arguments: Vec<OsString>,
}

/// A view into the original argument vector. Unknown global options leave
/// the view unavailable while preserving the request for Git passthrough.
#[derive(Clone, Debug)]
pub struct GitCommandView<'a> {
    pub globals: &'a [OsString],
    pub command: &'a OsString,
    pub arguments: &'a [OsString],
}

impl GitRequest {
    pub fn command_view(&self) -> Option<GitCommandView<'_>> {
        let mut index = 0;
        while let Some(arg) = self.arguments.get(index) {
            let text = arg.to_str()?;
            if matches!(
                text,
                "-C" | "-c" | "--git-dir" | "--work-tree" | "--config-env"
            ) {
                self.arguments.get(index + 1)?;
                index += 2;
            } else if text.starts_with("--git-dir=")
                || text.starts_with("--work-tree=")
                || text.starts_with("--config-env=")
                || text.starts_with("--namespace=")
                || matches!(
                    text,
                    "--bare"
                        | "--no-pager"
                        | "--paginate"
                        | "-p"
                        | "-P"
                        | "--no-optional-locks"
                        | "--literal-pathspecs"
                        | "--glob-pathspecs"
                        | "--noglob-pathspecs"
                        | "--icase-pathspecs"
                        | "--no-replace-objects"
                        | "--no-lazy-fetch"
                        | "--no-advice"
                )
            {
                index += 1;
            } else if text.starts_with('-') {
                return None;
            } else {
                return Some(GitCommandView {
                    globals: &self.arguments[..index],
                    command: arg,
                    arguments: &self.arguments[index + 1..],
                });
            }
        }
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanAction {
    GitPassthrough,
    Patchwork(NativeRequest),
    Dual(DualRequest),
    Reject { reason: String },
}

/// A read-only execution decision. Replan after changing configuration.
#[derive(Clone, Debug)]
pub struct ExecutionPlan {
    request: GitRequest,
    invocation_directory: PathBuf,
    route: Route,
    action: PlanAction,
}

impl ExecutionPlan {
    pub fn request(&self) -> &GitRequest {
        &self.request
    }
    pub fn route(&self) -> &Route {
        &self.route
    }
    pub fn action(&self) -> &PlanAction {
        &self.action
    }
}

/// Native operations return their output as data. Git passthrough uses the
/// caller's standard streams to preserve interactive behavior.
#[derive(Debug)]
pub struct ExecutionOutcome {
    pub backend: Backend,
    pub exit_code: i32,
    pub output: Option<String>,
    pub diagnostics: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Git,
    Patchwork,
}

#[derive(Debug)]
pub enum ExecutionError {
    StalePlan(String),
    Unsupported(String),
    Backend {
        backend: Backend,
        message: String,
        outcome_uncertain: bool,
    },
}

impl std::fmt::Display for ExecutionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::StalePlan(message) | Self::Unsupported(message) => f.write_str(message),
            Self::Backend {
                backend, message, ..
            } => write!(f, "{backend:?}: {message}"),
        }
    }
}

impl std::error::Error for ExecutionError {}

pub fn plan(request: GitRequest) -> Result<ExecutionPlan, String> {
    let invocation_directory = std::env::current_dir().map_err(|e| e.to_string())?;
    let route = discover(&request.arguments)?;
    let mut index = 0;
    while request.arguments.get(index).is_some_and(|arg| arg == "-C") {
        index += 2;
    }
    let version = request
        .arguments
        .get(index)
        .is_some_and(|arg| arg == "--version" || arg == "-v")
        && index + 1 == request.arguments.len();
    let action = if version {
        PlanAction::GitPassthrough
    } else {
        match route.mode() {
            Mode::Git => PlanAction::GitPassthrough,
            Mode::Patchwork => match patchwork::prepare(&route, &request.arguments) {
                Ok(request) => PlanAction::Patchwork(request),
                Err(reason) => PlanAction::Reject { reason },
            },
            Mode::Dual => match dual::prepare(&route, &request.arguments) {
                Ok(request) => PlanAction::Dual(request),
                Err(reason) => PlanAction::Reject { reason },
            },
        }
    };
    Ok(ExecutionPlan {
        request,
        invocation_directory,
        route,
        action,
    })
}

/// Execute a plan without replacing the calling process.
pub fn execute(plan: &ExecutionPlan) -> Result<ExecutionOutcome, ExecutionError> {
    validate_plan(plan).map_err(ExecutionError::StalePlan)?;
    match plan.action() {
        PlanAction::GitPassthrough => Ok(ExecutionOutcome {
            backend: Backend::Git,
            exit_code: git::run_child(&plan.request.arguments, &plan.invocation_directory)
                .map_err(|message| ExecutionError::Backend {
                    backend: Backend::Git,
                    message,
                    outcome_uncertain: false,
                })?,
            output: None,
            diagnostics: None,
        }),
        PlanAction::Patchwork(request) => {
            let result =
                patchwork::execute(request).map_err(|message| ExecutionError::Backend {
                    backend: Backend::Patchwork,
                    message,
                    outcome_uncertain: request.command.is_mutation(),
                })?;
            Ok(ExecutionOutcome {
                backend: Backend::Patchwork,
                exit_code: result.exit_code,
                output: Some(result.output),
                diagnostics: result.diagnostics,
            })
        }
        PlanAction::Dual(request) => Ok(ExecutionOutcome {
            backend: Backend::Git,
            exit_code: dual::execute(request, &plan.request.arguments, &plan.invocation_directory)
                .map_err(|message| ExecutionError::Backend {
                    backend: Backend::Git,
                    message,
                    outcome_uncertain: !matches!(request, DualRequest::Read { .. }),
                })?,
            output: None,
            diagnostics: None,
        }),
        PlanAction::Reject { reason } => Err(ExecutionError::Unsupported(reason.clone())),
    }
}

fn validate_plan(plan: &ExecutionPlan) -> Result<(), String> {
    if std::env::current_dir().map_err(|e| e.to_string())? != plan.invocation_directory {
        return Err("working directory changed after planning; create a new plan".into());
    }
    let current = self::plan(plan.request.clone())?;
    if current.route.directory != plan.route.directory
        || current.route.target_directory != plan.route.target_directory
        || current.route.config_path != plan.route.config_path
        || current.route.config != plan.route.config
        || current.route.source != plan.route.source
        || current.action != plan.action
    {
        return Err("routing changed after planning; create a new plan".into());
    }
    Ok(())
}

/// CLI entry point. Git passthrough replaces the process on Unix.
pub fn run(args: Vec<OsString>) -> Result<i32, String> {
    // Git hooks may invoke Git again while the coordinator holds its lock.
    // Those invocations belong to the enclosing Git operation.
    if std::env::var_os("PRODUCT_OS_VCS_COORDINATING").as_deref() == Some(std::ffi::OsStr::new("1"))
    {
        return delegate(&args);
    }
    let plan = plan(GitRequest { arguments: args })?;
    if matches!(plan.action(), PlanAction::GitPassthrough) {
        validate_plan(&plan)?;
        return delegate(&plan.request.arguments);
    }
    let outcome = execute(&plan).map_err(|e| e.to_string())?;
    if let Some(output) = outcome.output {
        print!("{output}");
    }
    if let Some(diagnostics) = outcome.diagnostics {
        eprint!("{diagnostics}");
    }
    Ok(outcome.exit_code)
}
