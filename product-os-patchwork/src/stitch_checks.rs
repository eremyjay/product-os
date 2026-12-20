use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const CHECK_LOG_LIMIT_BYTES: usize = 4 * 1024 * 1024;
const CHECK_SECRET_VALUE_LIMIT_BYTES: usize = 64 * 1024;
const CHECK_FANOUT_LIMIT: usize = 4;
const CHECK_LOG_TRUNCATION_NOTICE: &[u8] = b"\n[Patchwork: check output truncated at 4 MiB]\n";

/// A publication constraint supplied by an authenticated CI/CD caller.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CiCdGuard {
    event: String,
    parent_revision: Option<String>,
    candidate_pattern_id: Option<String>,
    target: String,
    source_revision: Option<String>,
    protected_paths: Vec<String>,
    #[serde(default)]
    inspect_only: bool,
    checks: std::collections::BTreeMap<String, CiCdCheck>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CiCdCheck {
    definition_id: String,
    command: Vec<String>,
    timeout_seconds: u64,
    max_age_seconds: Option<u64>,
}

impl CiCdGuard {
    pub(super) fn validate_operation(&self, command: &str, args: &[String]) -> Result<(), String> {
        let first = args.first().map(String::as_str);
        let has = |flag: &str| {
            args.windows(2)
                .filter(|pair| pair[0] == flag && !pair[1].starts_with("--"))
                .count()
                == 1
                && args.iter().filter(|arg| arg.as_str() == flag).count() == 1
        };
        let valid = match self.event.as_str() {
            "before-record" => command == "record" && has("--expect-thread-tip") && has("-m"),
            "before-weave" => {
                command == "weave"
                    && first == Some("--from-thread")
                    && has("--from-thread")
                    && has("--expected-from-revision")
                    && has("--expected-target-revision")
            }
            "before-thread-move" => {
                command == "thread"
                    && matches!(first, Some("advance" | "rewind"))
                    && has("--to")
                    && has("--expect-current-revision")
            }
            "before-trial-promote" => {
                command == "loom"
                    && first == Some("trial")
                    && args.get(1).is_some_and(|arg| arg == "promote")
                    && has("--into-thread")
                    && has("--expect-target-thread-tip")
            }
            "before-loom-sync" => {
                command == "loom"
                    && first == Some("sync")
                    && has("--expect-workloom-revision")
                    && has("--expect-thread-tip")
                    && !args.iter().any(|arg| arg == "--preview")
            }
            _ => false,
        };
        if !valid
            || self.target.is_empty()
            || self.checks.is_empty()
            || (!self.inspect_only
                && self
                    .candidate_pattern_id
                    .as_deref()
                    .is_none_or(str::is_empty))
        {
            return Err("CI/CD guard requires a supported publication, revision guards, a candidate pattern and required checks".into());
        }
        for path in &self.protected_paths {
            validate_repo_path(path)?;
        }
        if self.checks.iter().any(|(name, check)| {
            name.is_empty()
                || check.definition_id.is_empty()
                || check.command.is_empty()
                || check.timeout_seconds == 0
                || check.max_age_seconds == Some(0)
        }) {
            return Err("CI/CD guard contains an invalid check".into());
        }
        Ok(())
    }

    fn validate_protected_paths(
        &self,
        root: &Path,
        candidate: &Pattern,
        parent: Option<&str>,
    ) -> Result<(), String> {
        let previous = parent
            .map(|id| super::pattern_for_revision(root, id))
            .transpose()?
            .unwrap_or_default();
        for path in self
            .protected_paths
            .iter()
            .map(String::as_str)
            .chain([".product-os/ci-cd.json"])
        {
            if previous.get(path) != candidate.get(path) {
                return Err(format!("CI/CD protected file '{path}' requires a separate owner-approved policy change"));
            }
        }
        Ok(())
    }

    fn validate_candidate(
        &self,
        definitions: &[StitchCheckDefinition],
        candidate: &Pattern,
        parent: &Option<String>,
        trigger: &str,
        target: &str,
        source: Option<&str>,
    ) -> Result<(), String> {
        let candidate_id = pattern_swatch_id(candidate)?;
        if self.event != trigger
            || &self.parent_revision != parent
            || self.target != target
            || self.source_revision.as_deref() != source
        {
            return Err("CI/CD guard rejected a changed event, target, source or parent".into());
        }
        for (name, expected) in &self.checks {
            let definition = definitions
                .iter()
                .find(|definition| &definition.name == name)
                .ok_or_else(|| {
                    format!("CI/CD required stitch '{name}' is missing from '{trigger}'")
                })?;
            if definition.definition_id != expected.definition_id
                || definition.mode != "blocking"
                || definition.command != expected.command
                || definition.timeout_seconds != expected.timeout_seconds
                || !definition.inherit_environment.is_empty()
                || !definition.secret_environment.is_empty()
                || definition.cpu_limit_seconds.is_some()
                || definition.memory_limit_mib.is_some()
            {
                return Err(format!(
                    "CI/CD required stitch '{name}' differs from protected policy"
                ));
            }
        }
        if self.inspect_only {
            return Err(format!("CI_CD_CANDIDATE_PATTERN_ID={candidate_id}"));
        }
        if self.candidate_pattern_id.as_deref() != Some(candidate_id.as_str()) {
            return Err("CI/CD guard rejected a changed candidate pattern".into());
        }
        Ok(())
    }
}

pub(super) fn managed_trial_candidate() -> Result<Option<String>, String> {
    if env::var_os("PATCHWORK_API_CHILD").is_none() {
        return Ok(None);
    }
    let Some(raw) = env::var_os("PATCHWORK_CI_CD_GUARD") else {
        return Ok(None);
    };
    let guard: CiCdGuard = serde_json::from_str(raw.to_str().ok_or("invalid CI/CD guard")?)
        .map_err(|_| "invalid CI/CD guard")?;
    Ok((guard.event == "before-trial-promote")
        .then_some(guard.candidate_pattern_id)
        .flatten())
}

use super::{
    atomic_write, capture_loom, display, encode_pattern_swatch, get_swatch, loom_revision,
    pattern_swatch_id, repo, set_executable, swatch_id, validate_repo_path, validate_thread_name,
    Pattern, Revision,
};

#[derive(Serialize, Deserialize, Clone)]
struct StitchCheckDefinition {
    schema_version: u32,
    name: String,
    command: Vec<String>,
    mode: String,
    trigger: String,
    timeout_seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cpu_limit_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    memory_limit_mib: Option<u64>,
    #[serde(default)]
    inherit_environment: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    secret_environment: Vec<String>,
    #[serde(rename = "stitch_check_id", alias = "definition_id")]
    definition_id: String,
}

#[derive(Serialize, Deserialize)]
struct PendingStitchPolicyChange {
    operation: String,
    name: String,
    definition: Option<StitchCheckDefinition>,
    #[serde(default)]
    workflow: Option<WeaveWorkflowDefinition>,
    #[serde(default)]
    workflow_stitch: Option<WeaveWorkflowStitch>,
    trusted: Option<bool>,
    timestamp: u64,
    event: serde_json::Value,
}

#[derive(Serialize, Deserialize, Clone)]
struct StitchCheckRun {
    schema_version: u32,
    #[serde(rename = "stitch_run_id", alias = "id")]
    id: String,
    #[serde(rename = "stitch_check_name", alias = "check_name")]
    check_name: String,
    #[serde(rename = "stitch_check_id", alias = "definition_id")]
    definition_id: String,
    #[serde(default)]
    task_id: Option<String>,
    #[serde(default)]
    actor_id: Option<String>,
    #[serde(default)]
    capability_grant_id: Option<String>,
    #[serde(default)]
    api_request_id: Option<String>,
    mode: String,
    status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cpu_limit_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    memory_limit_mib: Option<u64>,
    #[serde(default)]
    cpu_limit_hit: bool,
    #[serde(default)]
    memory_limit_hit: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    peak_check_tree_rss_mib: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    peak_stitch_fanout_rss_mib: Option<u64>,
    input_revision: Option<String>,
    revision: Option<String>,
    input_pattern_id: String,
    workloom_path: String,
    snapshot_path: String,
    log_path: String,
    created_at: u64,
    started_at: Option<u64>,
    completed_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    log_pruned_at: Option<u64>,
    exit_code: Option<i32>,
    stale: bool,
    #[serde(default)]
    command_pid: Option<u32>,
    #[serde(default)]
    worker_pid: Option<u32>,
    #[serde(default)]
    #[serde(rename = "retry_stitch_run_id", alias = "retry_of")]
    retry_of: Option<String>,
    #[serde(default)]
    log_truncated: bool,
    #[serde(default)]
    environment_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    program_swatch_id: Option<String>,
    #[serde(default, skip_serializing_if = "bool_is_false")]
    program_identity_captured: bool,
    #[serde(default)]
    command_redacted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(rename = "weave_run_id", alias = "workflow_run_id")]
    workflow_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(rename = "weave_step_name", alias = "workflow_step")]
    workflow_step: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    command: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct PendingStitchLogPrune {
    candidates: Vec<StitchLogCandidate>,
    pruned_at: u64,
    event: serde_json::Value,
}

#[derive(Serialize, Deserialize, Clone)]
struct StitchLogCandidate {
    #[serde(rename = "stitch_run_id", alias = "run_id")]
    run_id: String,
    #[serde(rename = "stitch_check_name", alias = "check_name")]
    check_name: String,
    status: String,
    completed_at: u64,
    bytes: u64,
    digest: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct WeaveWorkflowDefinition {
    schema_version: u32,
    name: String,
    steps: Vec<WeaveWorkflowStep>,
    #[serde(rename = "weave_workflow_id", alias = "workflow_id")]
    workflow_id: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct WeaveWorkflowStitch {
    schema_version: u32,
    stitch_id: String,
    event: String,
    #[serde(rename = "weave_workflow_name", alias = "workflow_name")]
    workflow_name: String,
    #[serde(rename = "weave_workflow_id", alias = "workflow_id")]
    workflow_id: String,
    #[serde(default = "blocking_mode")]
    mode: String,
}

fn blocking_mode() -> String {
    "blocking".into()
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct WeaveWorkflowStep {
    name: String,
    #[serde(rename = "stitch_check", alias = "check")]
    check: String,
    #[serde(default)]
    depends_on: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone)]
struct WeaveWorkflowStepRun {
    #[serde(rename = "stitch_check_name", alias = "check_name")]
    check_name: String,
    status: String,
    #[serde(default)]
    #[serde(rename = "stitch_run_id", alias = "check_run_id")]
    stitch_run_id: Option<String>,
}

#[derive(Serialize, Deserialize, Clone)]
struct WeaveWorkflowRun {
    schema_version: u32,
    #[serde(rename = "weave_run_id", alias = "id")]
    id: String,
    #[serde(rename = "weave_workflow_name", alias = "workflow_name")]
    workflow_name: String,
    #[serde(rename = "weave_workflow_id", alias = "workflow_id")]
    workflow_id: String,
    #[serde(default)]
    trigger_event: Option<String>,
    #[serde(default = "blocking_mode")]
    mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failure: Option<String>,
    input_pattern_id: String,
    input_revision: Option<String>,
    #[serde(default)]
    parent_revision: Option<String>,
    #[serde(default)]
    parent_binding_version: u32,
    status: String,
    steps: std::collections::BTreeMap<String, WeaveWorkflowStepRun>,
    created_at: u64,
    started_at: Option<u64>,
    completed_at: Option<u64>,
}

struct StitchCheckExecutionResult {
    exit_status: Option<ExitStatus>,
    timed_out: bool,
    cancelled: bool,
    log_truncated: bool,
    cpu_limit_hit: bool,
    memory_limit_hit: bool,
    peak_check_tree_rss_mib: Option<u64>,
    peak_stitch_fanout_rss_mib: Option<u64>,
}

struct StitchCheckLimits {
    timeout_seconds: u64,
    cpu_limit_seconds: Option<u64>,
    memory_limit_mib: Option<u64>,
}

pub(super) fn command(cwd: &Path, args: &[String]) -> Result<(), String> {
    let action = args.first().map(String::as_str).ok_or(
        "stitch check requires define, trust, untrust, list, run, cancel, recover, retry, status, log, or history",
    )?;
    let root = repo(cwd)?;
    recover_pending_policy(&root)?;
    recover_log_prune(&root)?;
    match action {
        "define" => define(&root, &args[1..]),
        "trust" => set_trust(&root, &args[1..], true),
        "untrust" => set_trust(&root, &args[1..], false),
        "list" => list(&root, args),
        "run" => run_check(&root, &args[1..]),
        "cancel" => cancel_check(&root, &args[1..]),
        "recover" => recover_check(&root, &args[1..]),
        "retry" => retry_check(&root, &args[1..]),
        "status" => status(&root, &args[1..]),
        "log" if args.get(1).is_some_and(|action| action == "prune") => {
            prune_logs(&root, &args[2..])
        }
        "log" => show_log(&root, &args[1..]),
        "history" => history(&root, args),
        _ => Err(format!("unknown stitch check action '{action}'")),
    }
}

pub(super) fn stitch_command(cwd: &Path, args: &[String]) -> Result<(), String> {
    if args.first().is_some_and(|action| action == "check") {
        return command(cwd, &args[1..]);
    }
    let root = repo(cwd)?;
    recover_pending_policy(&root)?;
    match args.first().map(String::as_str) {
        Some("policy") => protected_ci_cd_policy(&root, &args[1..]),
        Some("list") => list_stitches(&root, args),
        Some("bind") => bind_stitch(&root, &args[1..]),
        Some("unbind") => unbind_stitch(&root, &args[1..]),
        Some(action) => Err(format!("unknown stitch action '{action}'")),
        None => Err("stitch requires list, bind, or unbind".into()),
    }
}

fn protected_ci_cd_policy(root: &Path, args: &[String]) -> Result<(), String> {
    if args.len() != 5
        || args[0] != "--thread"
        || args[2] != "--expect-revision"
        || args[4] != "--json"
    {
        return Err(
            "stitch policy requires --thread <name> --expect-revision <revision> --json".into(),
        );
    }
    let thread = &args[1];
    super::validate_thread_name(thread)?;
    let _lock = super::acquire_thread_lock(root, thread)?;
    let revision = super::revision_for_thread(root, thread)?.ok_or("policy thread is empty")?;
    if revision != args[3] {
        return Err("protected policy thread revision changed".into());
    }
    let pattern = super::pattern_for_revision(root, &revision)?;
    let entry = pattern
        .get(".product-os/ci-cd.json")
        .ok_or("protected CI/CD policy is missing")?;
    if entry.kind != "file" {
        return Err("protected CI/CD policy must be a regular file".into());
    }
    super::verify_swatch(root, &entry.file_id, "file")?;
    let bytes = get_swatch(root, &entry.file_id)?;
    if bytes.len() > 1024 * 1024 {
        return Err("protected CI/CD policy exceeds size limit".into());
    }
    let configuration: serde_json::Value = serde_json::from_slice(&bytes).map_err(display)?;
    println!(
        "{}",
        serde_json::json!({"schema_version":1, "thread":thread, "revision":revision,
        "configuration":configuration})
    );
    Ok(())
}

pub(super) fn weave_workflow_command(cwd: &Path, args: &[String]) -> Result<(), String> {
    let root = repo(cwd)?;
    recover_pending_policy(&root)?;
    recover_log_prune(&root)?;
    workflow_command(&root, args)
}

pub(super) fn worker(args: &[String]) -> Result<(), String> {
    let root = args
        .first()
        .map(PathBuf::from)
        .ok_or("check worker requires repository path and run ID")?;
    let id = args
        .get(1)
        .ok_or("check worker requires repository path and run ID")?;
    run_worker(&root, id)
}

pub(super) fn workflow_worker(args: &[String]) -> Result<(), String> {
    let root = args
        .first()
        .map(PathBuf::from)
        .ok_or("weave workflow worker requires a Workloom path and workflow run ID")?;
    let id = args
        .get(1)
        .ok_or("weave workflow worker requires a workflow run ID")?;
    if args.len() != 2 {
        return Err("weave workflow worker accepts a Workloom path and workflow run ID".into());
    }
    let mut run = read_workflow_run(&root, id)?;
    if run.mode != "advisory" || run.status != "running" {
        return Err(format!("workflow run {id} is not a pending advisory run"));
    }
    let definition = read_workflow_definition(&root, &run.workflow_name)?;
    if definition.workflow_id != run.workflow_id {
        return Err(format!(
            "workflow run {id} no longer matches its workflow definition"
        ));
    }
    let pattern = super::decode_pattern_swatch(&get_swatch(&root, &run.input_pattern_id)?)?;
    run = execute_workflow_from_run(&root, &definition, &pattern, run)?;
    if run.status != "passed" {
        return Err(format!(
            "advisory workflow '{}' {}",
            run.workflow_name, run.status
        ));
    }
    Ok(())
}

fn define(root: &Path, args: &[String]) -> Result<(), String> {
    let _policy_lock = super::acquire_thread_lock(root, "checks-policy")?;
    let name = args.first().ok_or("check define requires a name")?;
    validate_thread_name(name)?;
    let mode = option_value(args, "--mode").unwrap_or("blocking");
    if !matches!(mode, "blocking" | "advisory") {
        return Err("check mode must be 'blocking' or 'advisory'".into());
    }
    let trigger = option_value(args, "--on").unwrap_or("manual");
    if !matches!(
        trigger,
        "manual"
            | "before-record"
            | "after-record"
            | "before-weave"
            | "before-trial-promote"
            | "after-trial-promote"
            | "after-weave"
            | "before-thread-move"
            | "before-loom-sync"
    ) {
        return Err(
            "check trigger must be 'manual', 'before-record', 'after-record', 'before-weave', 'after-weave', 'before-trial-promote', 'after-trial-promote', 'before-thread-move', or 'before-loom-sync'".into(),
        );
    }
    if (matches!(
        trigger,
        "before-record"
            | "before-weave"
            | "before-trial-promote"
            | "before-thread-move"
            | "before-loom-sync"
    ) && mode != "blocking")
        || (matches!(
            trigger,
            "after-record" | "after-weave" | "after-trial-promote"
        ) && mode != "advisory")
    {
        return Err("before-* checks must be blocking and after-* checks must be advisory".into());
    }
    let timeout_seconds = option_value(args, "--timeout")
        .unwrap_or("300")
        .parse::<u64>()
        .map_err(|_| "check timeout must be an integer number of seconds")?;
    if !(1..=3600).contains(&timeout_seconds) {
        return Err("check timeout must be between 1 and 3600 seconds".into());
    }
    let cpu_limit_seconds = option_value(args, "--cpu-limit-seconds")
        .map(|value| {
            value
                .parse::<u64>()
                .map_err(|_| "check CPU limit must be an integer number of seconds")
        })
        .transpose()?;
    if cpu_limit_seconds.is_some_and(|limit| !(1..=3600).contains(&limit)) {
        return Err("check CPU limit must be between 1 and 3600 seconds".into());
    }
    let memory_limit_mib = option_value(args, "--memory-limit-mib")
        .map(|value| {
            value
                .parse::<u64>()
                .map_err(|_| "check memory limit must be an integer number of MiB")
        })
        .transpose()?;
    if memory_limit_mib.is_some_and(|limit| !(64..=65_536).contains(&limit)) {
        return Err("check memory limit must be between 64 and 65536 MiB".into());
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    if memory_limit_mib.is_some() {
        return Err(
            "--memory-limit-mib is currently supported on Linux, macOS, and Windows only".into(),
        );
    }
    #[cfg(not(unix))]
    if cpu_limit_seconds.is_some() {
        return Err("check CPU limits are currently supported only on Unix".into());
    }
    let separator = args
        .iter()
        .position(|arg| arg == "--")
        .ok_or("check define requires '-- <program> [arguments...]'")?;
    let command: Vec<String> = args[separator + 1..].to_vec();
    if command.is_empty() || command[0].is_empty() {
        return Err("stitch check executable cannot be empty".into());
    }
    let mut inherit_environment = Vec::new();
    let mut secret_environment = Vec::new();
    let mut index = 1;
    while index < separator {
        if args[index] == "--inherit-env" || args[index] == "--secret-env" {
            let secret = args[index] == "--secret-env";
            let option = if secret {
                "--secret-env"
            } else {
                "--inherit-env"
            };
            let name = args
                .get(index + 1)
                .filter(|_| index + 1 < separator)
                .ok_or_else(|| format!("{option} requires an environment variable name"))?;
            if !valid_environment_name(name) {
                return Err(format!("invalid environment variable name '{name}'"));
            }
            if inherit_environment.contains(name) {
                return Err(format!(
                    "environment variable '{name}' is listed more than once"
                ));
            }
            inherit_environment.push(name.clone());
            if secret {
                secret_environment.push(name.clone());
            }
            index += 2;
        } else {
            index += 1;
        }
    }
    inherit_environment.sort();
    secret_environment.sort();
    let mut definition = StitchCheckDefinition {
        schema_version: 1,
        name: name.clone(),
        command,
        mode: mode.to_owned(),
        trigger: trigger.to_owned(),
        timeout_seconds,
        cpu_limit_seconds,
        memory_limit_mib,
        inherit_environment,
        secret_environment,
        definition_id: String::new(),
    };
    definition.definition_id = swatch_id(
        "check-definition",
        &stitch_check_definition_identity_bytes(&definition)?,
    );
    let path = definition_path(root, name);
    if path.exists() {
        return Err(format!(
            "check '{name}' already exists; remove it before redefining"
        ));
    }
    persist_policy_change(
        root,
        PendingStitchPolicyChange {
            operation: "check-define".into(),
            name: name.clone(),
            definition: Some(definition),
            workflow: None,
            workflow_stitch: None,
            trusted: None,
            timestamp: super::unix_time()?,
            event: serde_json::Value::Null,
        },
    )?;
    println!("Defined {mode} check {name}; command execution is disabled until trusted");
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WeaveWorkflowSource {
    schema_version: u32,
    steps: Vec<WeaveWorkflowStep>,
}

fn workflow_command(root: &Path, args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("define") => define_workflow(root, &args[1..]),
        Some("list") => list_workflows(root, args),
        Some("run") => run_workflow(root, &args[1..]),
        Some("status") => workflow_status(root, &args[1..]),
        Some("history") => workflow_history(root, args),
        Some("recover") => recover_workflow(root, &args[1..]),
        Some(action) => Err(format!("unknown weave workflow action '{action}'")),
        None => {
            Err("weave workflow requires define, list, run, status, history, or recover".into())
        }
    }
}

fn define_workflow(root: &Path, args: &[String]) -> Result<(), String> {
    let _policy_lock = super::acquire_thread_lock(root, "checks-policy")?;
    let name = args
        .first()
        .ok_or("weave workflow define requires a name")?;
    validate_thread_name(name)?;
    if args.len() != 3 || args[1] != "--file" {
        return Err("usage: weave workflow define <name> --file <workflow.json>".into());
    }
    let source_path = Path::new(&args[2]);
    let metadata = fs::metadata(source_path).map_err(display)?;
    if metadata.len() > 256 * 1024 {
        return Err("workflow definition exceeds the 256 KiB limit".into());
    }
    let mut source: WeaveWorkflowSource =
        serde_json::from_slice(&fs::read(source_path).map_err(display)?).map_err(display)?;
    if source.schema_version != 1 {
        return Err("workflow schema_version must be 1".into());
    }
    if source.steps.is_empty() || source.steps.len() > 64 {
        return Err("a workflow must contain between 1 and 64 steps".into());
    }
    source
        .steps
        .sort_by(|left, right| left.name.cmp(&right.name));
    let mut step_names = std::collections::BTreeSet::new();
    for step in &mut source.steps {
        validate_thread_name(&step.name)?;
        validate_thread_name(&step.check)?;
        if !step_names.insert(step.name.clone()) {
            return Err(format!(
                "workflow step '{}' is defined more than once",
                step.name
            ));
        }
        step.depends_on.sort();
        if step.depends_on.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(format!(
                "workflow step '{}' repeats a dependency",
                step.name
            ));
        }
        read_definition(root, &step.check)?;
    }
    validate_workflow_graph(&source.steps)?;
    let mut definition = WeaveWorkflowDefinition {
        schema_version: 1,
        name: name.clone(),
        steps: source.steps,
        workflow_id: String::new(),
    };
    definition.workflow_id = workflow_definition_id(&definition)?;
    let path = workflow_definition_path(root, name);
    if path.exists() {
        return Err(format!(
            "workflow '{name}' already exists; remove it before redefining"
        ));
    }
    persist_policy_change(
        root,
        PendingStitchPolicyChange {
            operation: "workflow-define".into(),
            name: name.clone(),
            definition: None,
            workflow: Some(definition.clone()),
            workflow_stitch: None,
            trusted: None,
            timestamp: super::unix_time()?,
            event: serde_json::Value::Null,
        },
    )?;
    println!(
        "Defined workflow {name} with {} check steps",
        definition.steps.len()
    );
    Ok(())
}

fn validate_workflow_graph(steps: &[WeaveWorkflowStep]) -> Result<(), String> {
    let mut names = std::collections::BTreeSet::new();
    for step in steps {
        validate_thread_name(&step.name)?;
        validate_thread_name(&step.check)?;
        if !names.insert(step.name.as_str()) {
            return Err(format!(
                "workflow step '{}' is defined more than once",
                step.name
            ));
        }
        if step.depends_on.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(format!(
                "workflow step '{}' repeats a dependency",
                step.name
            ));
        }
    }
    for step in steps {
        for dependency in &step.depends_on {
            if dependency == &step.name {
                return Err(format!(
                    "workflow step '{}' cannot depend on itself",
                    step.name
                ));
            }
            if !names.contains(dependency.as_str()) {
                return Err(format!(
                    "workflow step '{}' depends on unknown step '{dependency}'",
                    step.name
                ));
            }
        }
    }
    let mut completed = std::collections::BTreeSet::new();
    while completed.len() < steps.len() {
        let ready: Vec<_> = steps
            .iter()
            .filter(|step| !completed.contains(step.name.as_str()))
            .filter(|step| {
                step.depends_on
                    .iter()
                    .all(|name| completed.contains(name.as_str()))
            })
            .map(|step| step.name.as_str())
            .collect();
        if ready.is_empty() {
            return Err("workflow dependencies contain a cycle".into());
        }
        completed.extend(ready);
    }
    Ok(())
}

fn workflow_definition_id(definition: &WeaveWorkflowDefinition) -> Result<String, String> {
    let mut identity = definition.clone();
    identity.workflow_id.clear();
    Ok(swatch_id(
        "check-workflow",
        &legacy_identity_bytes(
            &serde_json::to_vec(&identity).map_err(display)?,
            &[
                ("weave_workflow_id", "workflow_id"),
                ("stitch_check", "check"),
            ],
        ),
    ))
}

fn read_workflow_definition(root: &Path, name: &str) -> Result<WeaveWorkflowDefinition, String> {
    validate_thread_name(name)?;
    let definition: WeaveWorkflowDefinition =
        serde_json::from_slice(&fs::read(workflow_definition_path(root, name)).map_err(display)?)
            .map_err(display)?;
    if definition.schema_version != 1
        || definition.name != name
        || definition.workflow_id != workflow_definition_id(&definition)?
    {
        return Err(format!("workflow '{name}' has invalid identity or schema"));
    }
    validate_workflow_graph(&definition.steps)?;
    Ok(definition)
}

fn list_workflows(root: &Path, args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg != "list" && arg != "--json") {
        return Err("weave workflow list accepts only --json".into());
    }
    let directory = root.join("weave-workflows");
    fs::create_dir_all(&directory).map_err(display)?;
    let mut definitions = Vec::new();
    for entry in fs::read_dir(directory).map_err(display)? {
        let entry = entry.map_err(display)?;
        if entry
            .path()
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("json")
        {
            continue;
        }
        let name = entry
            .path()
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or("workflow filename is not valid UTF-8")?
            .to_owned();
        definitions.push(read_workflow_definition(root, &name)?);
    }
    definitions.sort_by(|left, right| left.name.cmp(&right.name));
    if wants_json(args) {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"workflows":definitions})
        );
    } else if definitions.is_empty() {
        println!("No weave workflows defined");
    } else {
        for definition in definitions {
            println!("{} [{} steps]", definition.name, definition.steps.len());
        }
    }
    Ok(())
}

fn workflow_definition_path(root: &Path, name: &str) -> PathBuf {
    root.join("weave-workflows").join(format!("{name}.json"))
}

fn workflow_run_path(root: &Path, id: &str) -> PathBuf {
    root.join("weave-runs").join(format!("{id}.json"))
}

fn read_workflow_run(root: &Path, id: &str) -> Result<WeaveWorkflowRun, String> {
    if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("invalid workflow run ID: {id}"));
    }
    serde_json::from_slice(&fs::read(workflow_run_path(root, id)).map_err(display)?)
        .map_err(display)
}

fn write_workflow_run(root: &Path, run: &WeaveWorkflowRun) -> Result<(), String> {
    atomic_write(
        &workflow_run_path(root, &run.id),
        &serde_json::to_vec_pretty(run).map_err(display)?,
    )
}

fn run_workflow(root: &Path, args: &[String]) -> Result<(), String> {
    let name = args
        .first()
        .ok_or("weave workflow run requires a workflow name")?;
    if args.iter().skip(1).any(|arg| arg != "--json") {
        return Err("weave workflow run accepts only --json".into());
    }
    let (pattern, _) = capture_loom(root)?;
    let input_revision = loom_revision(root)?;
    let run = execute_workflow(root, name, &pattern, input_revision, None, "blocking")?;
    print_workflow_run(&run)?;
    if run.status != "passed" {
        return Err(format!("workflow '{}' {}", run.workflow_name, run.status));
    }
    Ok(())
}

fn run_workflow_for_event(
    root: &Path,
    name: &str,
    event: &str,
    pattern: &Pattern,
    input_revision: Option<String>,
    mode: &str,
) -> Result<Vec<String>, String> {
    let run = execute_workflow(root, name, pattern, input_revision, Some(event), mode)?;
    if run.status != "passed" {
        return Err(format!("workflow '{}' {}", run.workflow_name, run.status));
    }
    Ok(run
        .steps
        .values()
        .filter_map(|step| step.stitch_run_id.clone())
        .collect())
}

pub(super) fn validate_required_workflow(root: &Path, name: &str) -> Result<(), String> {
    let definition = read_workflow_definition(root, name)?;
    for step in &definition.steps {
        let check = read_definition(root, &step.check)?;
        if check.mode != "blocking" {
            return Err(format!(
                "required workflow '{name}' contains non-blocking stitch check '{}'",
                step.check
            ));
        }
        ensure_trusted(root, &check)?;
    }
    Ok(())
}

pub(super) fn run_required_workflow(
    root: &Path,
    name: &str,
    thread: &str,
    pattern: &Pattern,
    parent_revision: Option<String>,
) -> Result<Vec<String>, String> {
    run_workflow_for_event(
        root,
        name,
        &format!("before-protected-thread-publish:{thread}"),
        pattern,
        parent_revision,
        "blocking",
    )
}

fn execute_workflow(
    root: &Path,
    name: &str,
    pattern: &Pattern,
    input_revision: Option<String>,
    trigger_event: Option<&str>,
    mode: &str,
) -> Result<WeaveWorkflowRun, String> {
    let definition = read_workflow_definition(root, name)?;
    let run = create_workflow_run(
        root,
        &definition,
        pattern,
        input_revision,
        trigger_event,
        mode,
    )?;
    execute_workflow_from_run(root, &definition, pattern, run)
}

fn create_workflow_run(
    root: &Path,
    definition: &WeaveWorkflowDefinition,
    pattern: &Pattern,
    input_revision: Option<String>,
    trigger_event: Option<&str>,
    mode: &str,
) -> Result<WeaveWorkflowRun, String> {
    let pattern_bytes = encode_pattern_swatch(pattern)?;
    let input_pattern_id = super::put_swatch(root, "pattern", &pattern_bytes)?;
    let revision = if input_revision
        .as_deref()
        .is_some_and(|id| revision_matches_pattern(root, id, &input_pattern_id).unwrap_or(false))
    {
        input_revision.clone()
    } else {
        None
    };
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(display)?;
    let id = swatch_id(
        "check-workflow-run",
        format!(
            "{}\0{}\0{}",
            definition.workflow_id,
            input_pattern_id,
            timestamp.as_nanos()
        )
        .as_bytes(),
    );
    let run = WeaveWorkflowRun {
        schema_version: 1,
        id,
        workflow_name: definition.name.clone(),
        workflow_id: definition.workflow_id.clone(),
        trigger_event: trigger_event.map(str::to_owned),
        mode: mode.to_owned(),
        failure: None,
        input_pattern_id,
        input_revision: revision.clone(),
        parent_revision: input_revision,
        parent_binding_version: 1,
        status: "running".into(),
        steps: definition
            .steps
            .iter()
            .map(|step| {
                (
                    step.name.clone(),
                    WeaveWorkflowStepRun {
                        check_name: step.check.clone(),
                        status: "pending".into(),
                        stitch_run_id: None,
                    },
                )
            })
            .collect(),
        created_at: timestamp.as_secs(),
        started_at: Some(now_seconds()?),
        completed_at: None,
    };
    write_workflow_run(root, &run)?;
    Ok(run)
}

fn execute_workflow_from_run(
    root: &Path,
    definition: &WeaveWorkflowDefinition,
    pattern: &Pattern,
    mut run: WeaveWorkflowRun,
) -> Result<WeaveWorkflowRun, String> {
    let mode = run.mode.as_str();
    let input_revision = if run.parent_binding_version == 1 {
        run.parent_revision.clone()
    } else {
        run.input_revision.clone()
    };
    let revision = run.input_revision.clone();
    super::crashpoint("check-workflow-created");

    let mut checks = std::collections::BTreeMap::new();
    for step in &definition.steps {
        let check = read_definition(root, &step.check).and_then(|check| {
            let expected_check_mode = if mode == "advisory" {
                "advisory"
            } else {
                "blocking"
            };
            if check.mode != expected_check_mode {
                return Err(format!(
                    "workflow step '{}' uses {} mode; this {} workflow requires {} stitch checks",
                    step.name, check.mode, mode, expected_check_mode
                ));
            }
            ensure_trusted(root, &check)?;
            Ok(check)
        });
        match check {
            Ok(check) => {
                checks.insert(step.name.clone(), check);
            }
            Err(error) => {
                for step_run in run.steps.values_mut() {
                    step_run.status = "skipped".into();
                }
                run.steps.get_mut(&step.name).unwrap().status = "failed".into();
                run.failure = Some(error);
                run.status = "failed".into();
                run.completed_at = Some(now_seconds()?);
                write_workflow_run(root, &run)?;
                return Ok(run);
            }
        }
    }

    let mut remaining: std::collections::BTreeSet<String> = definition
        .steps
        .iter()
        .map(|step| step.name.clone())
        .collect();
    while !remaining.is_empty() {
        let skipped: Vec<_> = definition
            .steps
            .iter()
            .filter(|step| remaining.contains(&step.name))
            .filter(|step| {
                step.depends_on.iter().any(|dependency| {
                    matches!(
                        run.steps[dependency].status.as_str(),
                        "failed" | "skipped" | "interrupted"
                    )
                })
            })
            .map(|step| step.name.clone())
            .collect();
        for name in skipped {
            run.steps.get_mut(&name).unwrap().status = "skipped".into();
            remaining.remove(&name);
        }
        write_workflow_run(root, &run)?;

        let ready: Vec<_> = definition
            .steps
            .iter()
            .filter(|step| remaining.contains(&step.name))
            .filter(|step| {
                step.depends_on
                    .iter()
                    .all(|dependency| run.steps[dependency].status == "passed")
            })
            .cloned()
            .collect();
        if ready.is_empty() {
            if remaining.is_empty() {
                break;
            }
            return Err(format!("workflow run {} cannot make progress", run.id));
        }

        let mut step_runs = Vec::with_capacity(ready.len());
        for step in &ready {
            run.steps.get_mut(&step.name).unwrap().status = "preparing".into();
            write_workflow_run(root, &run)?;
            super::crashpoint("check-workflow-step-preparing");
            let check = &checks[&step.name];
            let stitch_run = create_workflow_stitch_run(
                root,
                check,
                pattern,
                input_revision.clone(),
                revision.clone(),
                &run.id,
                &step.name,
            )?;
            super::crashpoint("check-workflow-step-created");
            let step_run = run.steps.get_mut(&step.name).unwrap();
            step_run.status = "queued".into();
            step_run.stitch_run_id = Some(stitch_run.id.clone());
            step_runs.push((step.clone(), stitch_run));
            write_workflow_run(root, &run)?;
        }
        for batch in step_runs.chunks(CHECK_FANOUT_LIMIT) {
            for (name, error) in run_workflow_batch(root, batch) {
                let stitch_run_id = run.steps[&name]
                    .stitch_run_id
                    .clone()
                    .expect("workflow step run was persisted before launch");
                let stitch_run = read_run(root, &stitch_run_id)?;
                if matches!(
                    stitch_run.status.as_str(),
                    "queued" | "running" | "cancelling"
                ) {
                    mark_run_failed(root, &stitch_run, &error)?;
                }
            }
            for (step, stitch_run) in batch {
                let result = read_run(root, &stitch_run.id)?;
                let step_run = run.steps.get_mut(&step.name).unwrap();
                step_run.status = if result.status == "passed" {
                    "passed"
                } else {
                    "failed"
                }
                .into();
            }
            write_workflow_run(root, &run)?;
        }
        for step in ready {
            remaining.remove(&step.name);
        }
    }
    run.status = if run.steps.values().all(|step| step.status == "passed") {
        "passed"
    } else {
        "failed"
    }
    .into();
    run.completed_at = Some(now_seconds()?);
    write_workflow_run(root, &run)?;
    Ok(run)
}

fn run_workflow_batch(
    root: &Path,
    batch: &[(WeaveWorkflowStep, StitchCheckRun)],
) -> Vec<(String, String)> {
    thread::scope(|scope| {
        let workers: Vec<_> = batch
            .iter()
            .map(|(step, run)| {
                let id = run.id.clone();
                let name = step.name.clone();
                let worker = scope.spawn(move || run_worker(root, &id));
                (name, run.id.clone(), worker)
            })
            .collect();
        workers
            .into_iter()
            .filter_map(|(name, id, worker)| match worker.join() {
                Ok(Ok(())) => None,
                Ok(Err(error)) => Some((name, error)),
                Err(_) => Some((
                    name,
                    format!("check worker stopped unexpectedly (run {id})"),
                )),
            })
            .collect()
    })
}

fn workflow_status(root: &Path, args: &[String]) -> Result<(), String> {
    let id = args
        .first()
        .ok_or("weave workflow status requires a workflow run ID")?;
    if args.len() > 2 || args.get(1).is_some_and(|arg| arg != "--json") {
        return Err("weave workflow status accepts a run ID and optional --json".into());
    }
    print_workflow_run(&read_workflow_run(root, id)?)
}

fn workflow_history(root: &Path, args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg != "history" && arg != "--json") {
        return Err("weave workflow history accepts only --json".into());
    }
    let directory = root.join("weave-runs");
    fs::create_dir_all(&directory).map_err(display)?;
    let mut runs = Vec::new();
    for entry in fs::read_dir(directory).map_err(display)? {
        let entry = entry.map_err(display)?;
        if entry
            .path()
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("json")
        {
            continue;
        }
        let path = entry.path();
        let id = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or("workflow run filename is not valid UTF-8")?
            .to_owned();
        runs.push(read_workflow_run(root, &id)?);
    }
    runs.sort_by(|left, right| {
        left.created_at
            .cmp(&right.created_at)
            .then(left.id.cmp(&right.id))
    });
    println!("{}", serde_json::json!({"schema_version":1,"runs":runs}));
    Ok(())
}

fn recover_workflow(root: &Path, args: &[String]) -> Result<(), String> {
    let id = args
        .first()
        .ok_or("weave workflow recover requires a workflow run ID")?;
    if args.len() != 1 {
        return Err("weave workflow recover accepts exactly one run ID".into());
    }
    let mut run = read_workflow_run(root, id)?;
    if !matches!(run.status.as_str(), "running" | "recovering") {
        print_workflow_run(&run)?;
        return Ok(());
    }
    run.status = "recovering".into();
    write_workflow_run(root, &run)?;
    let linked_runs = read_workflow_child_runs(root, &run.id)?;
    for (step_name, step) in &mut run.steps {
        match step.status.as_str() {
            "preparing" | "queued" | "running" => {
                if step.stitch_run_id.is_none() {
                    step.stitch_run_id = linked_runs
                        .iter()
                        .find(|stitch_run| stitch_run.workflow_step.as_deref() == Some(step_name))
                        .map(|stitch_run| stitch_run.id.clone());
                }
                if let Some(stitch_run_id) = &step.stitch_run_id {
                    recover_stitch_run(root, stitch_run_id, false)?;
                    let child = read_run(root, stitch_run_id)?;
                    step.status = match child.status.as_str() {
                        "passed" => "passed",
                        "failed" | "timed-out" | "cancelled" => "failed",
                        "skipped" => "skipped",
                        _ => "interrupted",
                    }
                    .into();
                } else {
                    step.status = "interrupted".into();
                }
            }
            "pending" => step.status = "skipped".into(),
            _ => {}
        }
    }
    run.status = if run.steps.values().all(|step| step.status == "passed") {
        "passed"
    } else if run.steps.values().any(|step| step.status == "failed") {
        "failed"
    } else {
        "interrupted"
    }
    .into();
    run.completed_at = Some(now_seconds()?);
    write_workflow_run(root, &run)?;
    print_workflow_run(&run)
}

fn read_workflow_child_runs(
    root: &Path,
    workflow_run_id: &str,
) -> Result<Vec<StitchCheckRun>, String> {
    let directory = root.join("stitch-runs");
    let mut runs = Vec::new();
    for entry in fs::read_dir(directory).map_err(display)? {
        let entry = entry.map_err(display)?;
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let run = read_run(root, id)?;
        if run.workflow_run_id.as_deref() == Some(workflow_run_id) {
            runs.push(run);
        }
    }
    Ok(runs)
}

fn print_workflow_run(run: &WeaveWorkflowRun) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string(&serde_json::json!({
            "schema_version": 1,
            "weave_run_id": run.id,
            "weave_workflow_name": run.workflow_name,
            "weave_workflow_id": run.workflow_id,
            "trigger_event": run.trigger_event,
            "mode": run.mode,
            "failure": run.failure,
            "status": run.status,
            "input_pattern_id": run.input_pattern_id,
            "input_revision": run.input_revision,
            "parent_revision": run.parent_revision,
            "parent_binding_version": run.parent_binding_version,
            "steps": run.steps,
        }))
        .map_err(display)?
    );
    Ok(())
}

fn revision_matches_pattern(
    root: &Path,
    revision_id: &str,
    pattern_id: &str,
) -> Result<bool, String> {
    let revision: Revision =
        serde_json::from_slice(&get_swatch(root, revision_id)?).map_err(display)?;
    Ok(revision.pattern_id == pattern_id)
}

fn set_trust(root: &Path, args: &[String], trusted: bool) -> Result<(), String> {
    let _policy_lock = super::acquire_thread_lock(root, "checks-policy")?;
    let name = args.first().ok_or("check trust requires a check name")?;
    validate_thread_name(name)?;
    let definition = read_definition(root, name)?;
    let path = trust_path(root, name);
    if trusted {
        persist_policy_change(
            root,
            PendingStitchPolicyChange {
                operation: "check-trust".into(),
                name: name.clone(),
                definition: None,
                workflow: None,
                workflow_stitch: None,
                trusted: Some(true),
                timestamp: super::unix_time()?,
                event: serde_json::Value::Null,
            },
        )?;
        println!(
            "Trusted check {name} definition {}",
            definition.definition_id
        );
    } else if path.exists() {
        persist_policy_change(
            root,
            PendingStitchPolicyChange {
                operation: "check-untrust".into(),
                name: name.clone(),
                definition: None,
                workflow: None,
                workflow_stitch: None,
                trusted: Some(false),
                timestamp: super::unix_time()?,
                event: serde_json::Value::Null,
            },
        )?;
        println!("Removed trust for check {name}");
    } else {
        println!("Check {name} is not trusted");
    }
    Ok(())
}

fn persist_policy_change(
    root: &Path,
    mut pending: PendingStitchPolicyChange,
) -> Result<(), String> {
    let mut event = serde_json::json!({
        "schema_version": 1,
        "operation": pending.operation.clone(),
        "trusted": pending.trusted,
        "timestamp": pending.timestamp,
    });
    if let Some(stitch) = &pending.workflow_stitch {
        event["weave_workflow_name"] = serde_json::json!(stitch.workflow_name);
        event["weave_workflow_id"] = serde_json::json!(stitch.workflow_id);
        event["stitch_id"] = serde_json::json!(stitch.stitch_id);
        event["event"] = serde_json::json!(stitch.event);
    } else if let Some(workflow) = &pending.workflow {
        event["weave_workflow_name"] = serde_json::json!(pending.name);
        event["weave_workflow_id"] = serde_json::json!(workflow.workflow_id);
    } else {
        event["stitch_check_name"] = serde_json::json!(pending.name);
        event["stitch_check_id"] = serde_json::json!(pending
            .definition
            .as_ref()
            .map(|definition| definition.definition_id.clone()));
    }
    if let Some(extra) = pending.event.as_object() {
        for (key, value) in extra {
            event[key] = value.clone();
        }
    }
    super::add_workloom_identity(root, &mut event)?;
    pending.event = event;
    let journal = policy_journal_path(root);
    atomic_write(&journal, &serde_json::to_vec(&pending).map_err(display)?)?;
    super::crashpoint("check-policy-intent");
    complete_policy_change(root, &pending)
}

pub(super) fn recover_pending_policy(root: &Path) -> Result<bool, String> {
    let _policy_lock = super::acquire_thread_lock(root, "checks-policy")?;
    let journal = policy_journal_path(root);
    if !journal.exists() {
        return Ok(false);
    }
    let pending: PendingStitchPolicyChange =
        serde_json::from_slice(&fs::read(&journal).map_err(display)?).map_err(display)?;
    complete_policy_change(root, &pending)?;
    Ok(true)
}

fn complete_policy_change(root: &Path, pending: &PendingStitchPolicyChange) -> Result<(), String> {
    let definition_path = definition_path(root, &pending.name);
    let workflow_path = workflow_definition_path(root, &pending.name);
    match pending.operation.as_str() {
        "check-define" => {
            let definition = pending
                .definition
                .as_ref()
                .ok_or("check policy recovery is missing its definition")?;
            if definition_path.exists() {
                let current = read_definition(root, &pending.name)?;
                if current.definition_id != definition.definition_id {
                    return Err(format!(
                        "check policy recovery stopped: check '{}' changed unexpectedly",
                        pending.name
                    ));
                }
            } else {
                atomic_write(
                    &definition_path,
                    &serde_json::to_vec_pretty(definition).map_err(display)?,
                )?;
            }
        }
        "stitch-bind" | "stitch-unbind" => {
            let definition = pending
                .definition
                .as_ref()
                .ok_or("stitch recovery is missing its check definition")?;
            atomic_write(
                &definition_path,
                &serde_json::to_vec_pretty(definition).map_err(display)?,
            )?;
            let trust_path = trust_path(root, &pending.name);
            if trust_path.exists() {
                fs::remove_file(trust_path).map_err(display)?;
            }
        }
        "workflow-stitch-bind" | "workflow-stitch-unbind" => {
            let stitch = pending
                .workflow_stitch
                .as_ref()
                .ok_or("workflow stitch recovery is missing its binding")?;
            let workflow = read_workflow_definition(root, &stitch.workflow_name)?;
            if workflow.workflow_id != stitch.workflow_id {
                return Err(format!(
                    "workflow stitch recovery stopped: workflow '{}' changed unexpectedly",
                    stitch.workflow_name
                ));
            }
            let stitch_path = workflow_stitch_path(root, &stitch.stitch_id);
            match pending.operation.as_str() {
                "workflow-stitch-bind" => {
                    if stitch_path.exists() {
                        let current: WeaveWorkflowStitch =
                            serde_json::from_slice(&fs::read(&stitch_path).map_err(display)?)
                                .map_err(display)?;
                        if current.workflow_id != stitch.workflow_id
                            || current.event != stitch.event
                            || current.workflow_name != stitch.workflow_name
                        {
                            return Err(format!(
                                "workflow stitch recovery stopped: binding '{}' changed unexpectedly",
                                stitch.stitch_id
                            ));
                        }
                        if current.mode != stitch.mode {
                            atomic_write(
                                &stitch_path,
                                &serde_json::to_vec_pretty(stitch).map_err(display)?,
                            )?;
                        }
                    } else {
                        atomic_write(
                            &stitch_path,
                            &serde_json::to_vec_pretty(stitch).map_err(display)?,
                        )?;
                    }
                }
                "workflow-stitch-unbind" => {
                    if stitch_path.exists() {
                        let current: WeaveWorkflowStitch =
                            serde_json::from_slice(&fs::read(&stitch_path).map_err(display)?)
                                .map_err(display)?;
                        if current.workflow_id != stitch.workflow_id {
                            return Err(format!(
                                "workflow stitch recovery stopped: binding '{}' changed unexpectedly",
                                stitch.stitch_id
                            ));
                        }
                        fs::remove_file(stitch_path).map_err(display)?;
                    }
                }
                _ => unreachable!(),
            }
        }
        "check-trust" => {
            let definition = read_definition(root, &pending.name)?;
            atomic_write(
                &trust_path(root, &pending.name),
                definition.definition_id.as_bytes(),
            )?;
        }
        "check-untrust" => {
            let trust_path = trust_path(root, &pending.name);
            if trust_path.exists() {
                fs::remove_file(trust_path).map_err(display)?;
            }
        }
        "workflow-define" => {
            let workflow = pending
                .workflow
                .as_ref()
                .ok_or("workflow recovery is missing its definition")?;
            if workflow_path.exists() {
                let current = read_workflow_definition(root, &pending.name)?;
                if current.workflow_id != workflow.workflow_id {
                    return Err(format!(
                        "workflow recovery stopped: '{}' changed unexpectedly",
                        pending.name
                    ));
                }
            } else {
                atomic_write(
                    &workflow_path,
                    &serde_json::to_vec_pretty(workflow).map_err(display)?,
                )?;
            }
        }
        _ => return Err("check policy recovery has an unknown operation".into()),
    }
    super::crashpoint("check-policy-state");
    super::write_seam_event(root, &pending.event)?;
    super::crashpoint("check-policy-event");
    let journal = policy_journal_path(root);
    if journal.exists() {
        fs::remove_file(journal).map_err(display)?;
    }
    super::crashpoint("check-policy-cleanup");
    Ok(())
}

fn list_stitches(root: &Path, args: &[String]) -> Result<(), String> {
    if args
        .iter()
        .any(|argument| argument != "list" && argument != "--json")
    {
        return Err("stitch list accepts only --json".into());
    }
    let definitions = read_definitions(root)?;
    let mut stitches = Vec::new();
    for definition in definitions
        .into_iter()
        .filter(|definition| definition.trigger != "manual")
    {
        let stitch_id = stitch_id(&definition.name, &definition.trigger);
        stitches.push(serde_json::json!({
            "stitch_id": stitch_id,
            "event": definition.trigger,
            "stitch_check_name": definition.name,
            "stitch_check_id": definition.definition_id,
            "mode": definition.mode,
            "trusted": is_trusted(root, &definition.name, &definition.definition_id)?,
        }));
    }
    for stitch in read_workflow_stitches(root)? {
        stitches.push(serde_json::json!({
            "stitch_id": stitch.stitch_id,
            "event": stitch.event,
            "weave_workflow_name": stitch.workflow_name,
            "weave_workflow_id": stitch.workflow_id,
            "target_type": "workflow",
            "mode": stitch.mode,
            "trusted": true,
        }));
    }
    stitches.sort_by(|left, right| {
        left["event"]
            .as_str()
            .cmp(&right["event"].as_str())
            .then_with(|| {
                left["target_type"]
                    .as_str()
                    .unwrap_or("check")
                    .cmp(right["target_type"].as_str().unwrap_or("check"))
            })
            .then_with(|| {
                left["stitch_check_name"]
                    .as_str()
                    .unwrap_or_else(|| left["weave_workflow_name"].as_str().unwrap_or_default())
                    .cmp(right["stitch_check_name"].as_str().unwrap_or_else(|| {
                        right["weave_workflow_name"].as_str().unwrap_or_default()
                    }))
            })
    });
    if wants_json(args) {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"stitches":stitches})
        );
    } else if stitches.is_empty() {
        println!("No stitches bound");
    } else {
        for stitch in stitches {
            println!(
                "{} -> {} {} [{}] {}",
                stitch["event"].as_str().unwrap_or_default(),
                stitch["target_type"].as_str().unwrap_or("check"),
                stitch["stitch_check_name"]
                    .as_str()
                    .or_else(|| stitch["weave_workflow_name"].as_str())
                    .unwrap_or_default(),
                stitch["mode"].as_str().unwrap_or_default(),
                if stitch["trusted"] == true {
                    "trusted"
                } else {
                    "untrusted"
                }
            );
        }
    }
    Ok(())
}

fn bind_stitch(root: &Path, args: &[String]) -> Result<(), String> {
    let _policy_lock = super::acquire_thread_lock(root, "checks-policy")?;
    let event = args.first().ok_or("stitch bind requires an event")?;
    if args.len() != 3 && args.len() != 5 {
        return Err("usage: stitch bind <event> --check <name>|--workflow <name> [--mode blocking|advisory]".into());
    }
    if args[1] == "--workflow" {
        let mode = if args.len() == 5 {
            if args[3] != "--mode" || !matches!(args[4].as_str(), "blocking" | "advisory") {
                return Err(
                    "workflow stitch mode must be --mode blocking or --mode advisory".into(),
                );
            }
            args[4].as_str()
        } else {
            "blocking"
        };
        return bind_workflow_stitch(root, event, &args[2], mode);
    }
    if args.len() != 3 {
        return Err("check stitches do not accept a workflow mode option".into());
    }
    if args[1] != "--check" {
        return Err("stitch bind requires --check or --workflow".into());
    }
    let check_name = option_value(args, "--check").ok_or("stitch bind requires --check <name>")?;
    let mut definition = read_definition(root, check_name)?;
    validate_stitch_mode(event, &definition.mode)?;
    if definition.trigger == event.as_str() {
        println!("Stitch {} is already bound", stitch_id(check_name, event));
        return Ok(());
    }
    definition.trigger = event.to_owned();
    definition.definition_id.clear();
    definition.definition_id = swatch_id(
        "check-definition",
        &stitch_check_definition_identity_bytes(&definition)?,
    );
    let id = stitch_id(check_name, event);
    persist_policy_change(
        root,
        PendingStitchPolicyChange {
            operation: "stitch-bind".into(),
            name: check_name.to_owned(),
            definition: Some(definition),
            workflow: None,
            workflow_stitch: None,
            trusted: None,
            timestamp: super::unix_time()?,
            event: serde_json::json!({"stitch_id":id,"event":event}),
        },
    )?;
    println!("Bound stitch {id}: {event} -> check {check_name}; review and trust the updated check definition before execution");
    Ok(())
}

fn bind_workflow_stitch(
    root: &Path,
    event: &str,
    workflow_name: &str,
    mode: &str,
) -> Result<(), String> {
    validate_workflow_stitch_event(event, mode)?;
    let workflow = read_workflow_definition(root, workflow_name)?;
    for step in &workflow.steps {
        let check = read_definition(root, &step.check)?;
        if check.mode != mode {
            return Err(format!(
                "workflow step '{}' must use a {mode} stitch check before {mode} event binding",
                step.name
            ));
        }
    }
    let stitch_id = workflow_stitch_id(workflow_name, event);
    if let Some(current) = read_workflow_stitches(root)?
        .into_iter()
        .find(|stitch| stitch.stitch_id == stitch_id)
    {
        if current.mode == mode {
            println!("Workflow stitch {} is already bound", current.stitch_id);
            return Ok(());
        }
    }
    let stitch = WeaveWorkflowStitch {
        schema_version: 1,
        stitch_id: stitch_id.clone(),
        event: event.to_owned(),
        workflow_name: workflow.name.clone(),
        workflow_id: workflow.workflow_id.clone(),
        mode: mode.to_owned(),
    };
    persist_policy_change(
        root,
        PendingStitchPolicyChange {
            operation: "workflow-stitch-bind".into(),
            name: workflow.name.clone(),
            definition: None,
            workflow: None,
            workflow_stitch: Some(stitch),
            trusted: None,
            timestamp: super::unix_time()?,
            event: serde_json::json!({"stitch_id":stitch_id,"event":event,"mode":mode}),
        },
    )?;
    println!("Bound workflow stitch {stitch_id}: {event} -> workflow {workflow_name}");
    Ok(())
}

fn unbind_workflow_stitch(root: &Path, stitch: WeaveWorkflowStitch) -> Result<(), String> {
    persist_policy_change(
        root,
        PendingStitchPolicyChange {
            operation: "workflow-stitch-unbind".into(),
            name: stitch.workflow_name.clone(),
            definition: None,
            workflow: None,
            workflow_stitch: Some(stitch.clone()),
            trusted: None,
            timestamp: super::unix_time()?,
            event: serde_json::json!({
                "stitch_id":stitch.stitch_id,
                "event":stitch.event,
                "weave_workflow_name":stitch.workflow_name,
            }),
        },
    )?;
    println!(
        "Unbound workflow stitch {} from workflow {}",
        stitch.stitch_id, stitch.workflow_name
    );
    Ok(())
}

fn validate_workflow_stitch_event(event: &str, mode: &str) -> Result<(), String> {
    let supported = match mode {
        "blocking" => matches!(
            event,
            "before-record"
                | "before-weave"
                | "before-trial-promote"
                | "before-thread-move"
                | "before-loom-sync"
        ),
        "advisory" => matches!(
            event,
            "after-record" | "after-weave" | "after-trial-promote"
        ),
        _ => false,
    };
    if !supported {
        return Err(format!(
            "{mode} workflow stitches do not support event '{event}'"
        ));
    }
    Ok(())
}

fn unbind_stitch(root: &Path, args: &[String]) -> Result<(), String> {
    let _policy_lock = super::acquire_thread_lock(root, "checks-policy")?;
    let id = args.first().ok_or("stitch unbind requires a stitch ID")?;
    if args.len() != 1 {
        return Err("stitch unbind accepts exactly one stitch ID".into());
    }
    if let Some(stitch) = read_workflow_stitches(root)?
        .into_iter()
        .find(|stitch| stitch.stitch_id == *id)
    {
        return unbind_workflow_stitch(root, stitch);
    }
    let mut definition = read_definitions(root)?
        .into_iter()
        .find(|definition| {
            definition.trigger != "manual"
                && stitch_id(&definition.name, &definition.trigger).as_str() == id
        })
        .ok_or_else(|| format!("stitch '{id}' does not exist"))?;
    let event = definition.trigger.clone();
    let check_name = definition.name.clone();
    definition.trigger = "manual".into();
    definition.definition_id.clear();
    definition.definition_id = swatch_id(
        "check-definition",
        &stitch_check_definition_identity_bytes(&definition)?,
    );
    persist_policy_change(
        root,
        PendingStitchPolicyChange {
            operation: "stitch-unbind".into(),
            name: check_name.clone(),
            definition: Some(definition),
            workflow: None,
            workflow_stitch: None,
            trusted: None,
            timestamp: super::unix_time()?,
            event: serde_json::json!({"stitch_id":id,"event":event}),
        },
    )?;
    println!("Unbound stitch {id} from check {check_name}; the check is now manual and untrusted");
    Ok(())
}

fn validate_stitch_mode(event: &str, mode: &str) -> Result<(), String> {
    if !matches!(
        event,
        "before-record"
            | "after-record"
            | "before-weave"
            | "before-trial-promote"
            | "after-trial-promote"
            | "after-weave"
            | "before-thread-move"
            | "before-loom-sync"
    ) {
        return Err(format!("unsupported stitch event '{event}'"));
    }
    if (matches!(
        event,
        "before-record"
            | "before-weave"
            | "before-trial-promote"
            | "before-thread-move"
            | "before-loom-sync"
    ) && mode != "blocking")
        || (matches!(
            event,
            "after-record" | "after-weave" | "after-trial-promote"
        ) && mode != "advisory")
    {
        return Err(format!(
            "stitch event '{event}' is incompatible with {mode} checks"
        ));
    }
    Ok(())
}

fn stitch_id(check_name: &str, event: &str) -> String {
    swatch_id(
        "stitch-binding",
        format!("{event}\0{check_name}").as_bytes(),
    )
}

fn workflow_stitch_id(workflow_name: &str, event: &str) -> String {
    swatch_id(
        "workflow-stitch-binding",
        format!("{event}\0workflow\0{workflow_name}").as_bytes(),
    )
}

fn workflow_stitch_path(root: &Path, id: &str) -> PathBuf {
    root.join("weave-stitches").join(format!("{id}.json"))
}

fn read_workflow_stitches(root: &Path) -> Result<Vec<WeaveWorkflowStitch>, String> {
    let directory = root.join("weave-stitches");
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let mut stitches = Vec::new();
    for entry in fs::read_dir(directory).map_err(display)? {
        let entry = entry.map_err(display)?;
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let stitch: WeaveWorkflowStitch =
            serde_json::from_slice(&fs::read(&path).map_err(display)?).map_err(display)?;
        let expected_filename = format!("{}.json", stitch.stitch_id);
        if stitch.schema_version != 1
            || path.file_name().and_then(|name| name.to_str()) != Some(expected_filename.as_str())
            || stitch.stitch_id != workflow_stitch_id(&stitch.workflow_name, &stitch.event)
        {
            return Err(format!(
                "invalid workflow stitch metadata: {}",
                path.display()
            ));
        }
        validate_workflow_stitch_event(&stitch.event, &stitch.mode)?;
        let workflow = read_workflow_definition(root, &stitch.workflow_name)?;
        if workflow.workflow_id != stitch.workflow_id {
            return Err(format!(
                "workflow stitch {} refers to a changed workflow definition",
                stitch.stitch_id
            ));
        }
        stitches.push(stitch);
    }
    Ok(stitches)
}

fn policy_journal_path(root: &Path) -> PathBuf {
    root.join("stitch-checks").join("pending-policy.json")
}

fn list(root: &Path, args: &[String]) -> Result<(), String> {
    fs::create_dir_all(root.join("stitch-checks")).map_err(display)?;
    let mut definitions = Vec::new();
    for entry in fs::read_dir(root.join("stitch-checks")).map_err(display)? {
        let entry = entry.map_err(display)?;
        if !entry.file_type().map_err(display)?.is_file() {
            continue;
        }
        let definition: StitchCheckDefinition =
            serde_json::from_slice(&fs::read(entry.path()).map_err(display)?).map_err(display)?;
        let mut value = serde_json::to_value(definition).map_err(display)?;
        value["trusted"] = serde_json::json!(is_trusted(
            root,
            value["name"].as_str().unwrap_or(""),
            value["stitch_check_id"].as_str().unwrap_or("")
        )?);
        definitions.push(value);
    }
    definitions.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    if wants_json(args) {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"stitch_checks":definitions})
        );
    } else if definitions.is_empty() {
        println!("No checks defined");
    } else {
        for definition in definitions {
            println!(
                "{} [{}] {}",
                definition["name"].as_str().unwrap_or(""),
                definition["mode"].as_str().unwrap_or(""),
                if definition["trusted"] == true {
                    "trusted"
                } else {
                    "untrusted"
                }
            );
        }
    }
    Ok(())
}

fn run_check(root: &Path, args: &[String]) -> Result<(), String> {
    let name = args
        .first()
        .ok_or("stitch check run requires a stitch-check name")?;
    let definition = read_definition(root, name)?;
    ensure_trusted(root, &definition)?;
    let run = create_run(root, &definition)?;
    if definition.mode == "advisory" {
        launch_worker(root, &run)?;
        let current = read_run(root, &run.id)?;
        print_run(&current, true);
    } else {
        run_worker(root, &run.id)?;
        let current = read_run(root, &run.id)?;
        print_run(&current, false);
        if current.status != "passed" {
            return Err(format!(
                "blocking stitch check '{}' {}",
                name, current.status
            ));
        }
    }
    Ok(())
}

pub(super) fn request_api_check_cancellation(
    root: &Path,
    request_id: &str,
) -> Result<bool, String> {
    let directory = root.join("stitch-runs");
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(display(error)),
    };
    let mut found = false;
    for entry in entries {
        let entry = entry.map_err(display)?;
        if entry
            .path()
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("json")
            || !entry.file_type().map_err(display)?.is_file()
        {
            continue;
        }
        let bytes = fs::read(entry.path()).map_err(display)?;
        let run: StitchCheckRun = serde_json::from_slice(&bytes).map_err(display)?;
        if run.api_request_id.as_deref() != Some(request_id)
            || !matches!(run.status.as_str(), "queued" | "running" | "cancelling")
        {
            continue;
        }
        let _lock = run_lock(root, &run.id)?;
        let mut latest = read_run(root, &run.id)?;
        if latest.api_request_id.as_deref() == Some(request_id)
            && matches!(latest.status.as_str(), "queued" | "running")
        {
            latest.status = "cancelling".into();
            write_run(root, &latest)?;
        }
        if matches!(latest.status.as_str(), "cancelling" | "cancelled") {
            found = true;
        }
    }
    Ok(found)
}

fn create_run(root: &Path, definition: &StitchCheckDefinition) -> Result<StitchCheckRun, String> {
    let (pattern, _) = capture_loom(root)?;
    let revision = loom_revision(root)?;
    let result_revision = if let Some(id) = revision.as_deref() {
        let revision_data: Revision =
            serde_json::from_slice(&get_swatch(root, id)?).map_err(display)?;
        let current_pattern = pattern_swatch_id(&pattern)?;
        (revision_data.pattern_id == current_pattern).then(|| id.to_owned())
    } else {
        None
    };
    create_run_for_pattern(root, definition, &pattern, revision, result_revision)
}

fn create_run_for_pattern(
    root: &Path,
    definition: &StitchCheckDefinition,
    pattern: &Pattern,
    input_revision: Option<String>,
    revision: Option<String>,
) -> Result<StitchCheckRun, String> {
    create_run_for_pattern_linked(root, definition, pattern, input_revision, revision, None)
}

fn create_workflow_stitch_run(
    root: &Path,
    definition: &StitchCheckDefinition,
    pattern: &Pattern,
    input_revision: Option<String>,
    revision: Option<String>,
    workflow_run_id: &str,
    workflow_step: &str,
) -> Result<StitchCheckRun, String> {
    create_run_for_pattern_linked(
        root,
        definition,
        pattern,
        input_revision,
        revision,
        Some((workflow_run_id, workflow_step)),
    )
}

fn create_run_for_pattern_linked(
    root: &Path,
    definition: &StitchCheckDefinition,
    pattern: &Pattern,
    input_revision: Option<String>,
    revision: Option<String>,
    workflow_link: Option<(&str, &str)>,
) -> Result<StitchCheckRun, String> {
    let pattern_bytes = encode_pattern_swatch(pattern)?;
    let input_pattern_id = super::put_swatch(root, "pattern", &pattern_bytes)?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(display)?;
    let id = swatch_id(
        "check-run",
        format!(
            "{}\0{}\0{}\0{}",
            definition.definition_id,
            input_pattern_id,
            timestamp.as_secs(),
            timestamp.as_nanos()
        )
        .as_bytes(),
    );
    let snapshot_base = env::temp_dir().join("patchwork-stitch-runs").join(&id);
    let snapshot_path = snapshot_base.join("pattern");
    fs::create_dir_all(&snapshot_path).map_err(display)?;
    materialize_pattern(root, pattern, &snapshot_path)?;
    fs::create_dir_all(snapshot_base.join("home")).map_err(display)?;
    let workloom_context = super::read_workloom_context(root)?;
    let environment_id = environment_digest(&definition.inherit_environment);
    let program_swatch_id = match check_program_identity(&definition.command[0]) {
        Ok(program_swatch_id) => program_swatch_id,
        Err(error) => {
            let _ = fs::remove_dir_all(&snapshot_base);
            return Err(error);
        }
    };
    let (command, command_redacted) = command_snapshot(definition);
    let run = StitchCheckRun {
        schema_version: 1,
        id: id.clone(),
        check_name: definition.name.clone(),
        definition_id: definition.definition_id.clone(),
        task_id: workloom_context
            .as_ref()
            .and_then(|record| record.task_id.clone()),
        actor_id: workloom_context
            .as_ref()
            .and_then(|record| record.actor_id.clone())
            .or_else(|| env::var("PATCHWORK_AGENT_ACTOR_ID").ok()),
        capability_grant_id: env::var("PATCHWORK_AGENT_CAPABILITY_ID").ok(),
        api_request_id: env::var("PATCHWORK_API_REQUEST_ID").ok(),
        mode: definition.mode.clone(),
        status: if definition.mode == "advisory" {
            "queued"
        } else {
            "running"
        }
        .into(),
        cpu_limit_seconds: definition.cpu_limit_seconds,
        memory_limit_mib: effective_memory_limit_mib(definition.memory_limit_mib),
        cpu_limit_hit: false,
        memory_limit_hit: false,
        peak_check_tree_rss_mib: None,
        peak_stitch_fanout_rss_mib: None,
        input_revision,
        revision,
        input_pattern_id,
        workloom_path: root
            .parent()
            .ok_or("invalid Workloom path")?
            .display()
            .to_string(),
        snapshot_path: snapshot_path.display().to_string(),
        log_path: format!("stitch-runs/{id}.log"),
        created_at: timestamp.as_secs(),
        started_at: None,
        completed_at: None,
        log_pruned_at: None,
        exit_code: None,
        stale: false,
        command_pid: None,
        worker_pid: (definition.mode == "blocking").then(std::process::id),
        retry_of: None,
        log_truncated: false,
        environment_id: Some(environment_id),
        program_swatch_id,
        program_identity_captured: true,
        workflow_run_id: workflow_link.map(|(run_id, _)| run_id.to_owned()),
        workflow_step: workflow_link.map(|(_, step)| step.to_owned()),
        command,
        command_redacted,
    };
    write_run(root, &run)?;
    Ok(run)
}

pub(super) fn run_blocking_checks(
    root: &Path,
    candidate_pattern: &Pattern,
    parent_revision: Option<String>,
    trigger: &str,
    target: &str,
    source_revision: Option<&str>,
) -> Result<Vec<String>, String> {
    let mut definitions: Vec<_> = read_definitions(root)?
        .into_iter()
        .filter(|definition| definition.trigger == trigger)
        .collect();
    definitions.sort_by(|left, right| left.name.cmp(&right.name));
    let guard: Option<CiCdGuard> = if env::var_os("PATCHWORK_API_CHILD").is_some() {
        env::var_os("PATCHWORK_CI_CD_GUARD")
            .map(|raw| {
                serde_json::from_str(raw.to_str().ok_or("invalid CI/CD guard")?)
                    .map_err(|_| "invalid CI/CD guard")
            })
            .transpose()?
    } else {
        None
    };
    let mut primary_guard = false;
    if let Some(guard) = guard.as_ref() {
        if guard.event == "before-trial-promote" && trigger == "before-weave" {
            // Promotion may internally weave. The published result must be
            // the exact pattern checked by the trial gate.
            if guard.target != target
                || guard.parent_revision != parent_revision
                || guard.source_revision.as_deref() != source_revision
                || guard.candidate_pattern_id.as_deref()
                    != Some(pattern_swatch_id(candidate_pattern)?.as_str())
            {
                return Err("CI/CD trial promotion produced a different weave candidate".into());
            }
        } else {
            guard.validate_protected_paths(root, candidate_pattern, parent_revision.as_deref())?;
            guard.validate_candidate(
                &definitions,
                candidate_pattern,
                &parent_revision,
                trigger,
                target,
                source_revision,
            )?;
            primary_guard = true;
        }
    }
    for definition in &definitions {
        ensure_trusted(root, definition)?;
    }
    let mut runs = Vec::with_capacity(definitions.len());
    for definition in definitions {
        let run = create_run_for_pattern(
            root,
            &definition,
            candidate_pattern,
            parent_revision.clone(),
            None,
        )?;
        runs.push((definition, run));
    }
    let candidate_pattern_id = pattern_swatch_id(candidate_pattern)?;
    let mut worker_errors = Vec::new();
    for batch in runs.chunks(CHECK_FANOUT_LIMIT) {
        thread::scope(|scope| {
            let workers: Vec<_> = batch
                .iter()
                .map(|(_, run)| {
                    let id = run.id.clone();
                    scope.spawn(move || run_worker(root, &id))
                })
                .collect();
            for ((definition, run), worker) in batch.iter().zip(workers) {
                // Every check in the batch must finish so the caller receives complete evidence.
                match worker.join() {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => worker_errors.push(format!("{}: {error}", definition.name)),
                    Err(_) => worker_errors.push(format!(
                        "{}: check worker stopped unexpectedly (run {})",
                        definition.name, run.id
                    )),
                }
            }
        });
    }
    let mut run_ids = Vec::with_capacity(runs.len());
    let mut failures = Vec::new();
    let mut guarded_runs = std::collections::BTreeMap::new();
    for (definition, run) in runs {
        let result = read_run(root, &run.id)?;
        guarded_runs.insert(
            definition.name.clone(),
            (
                definition.definition_id.clone(),
                run.id.clone(),
                result.completed_at,
            ),
        );
        run_ids.push(run.id.clone());
        if result.status != "passed" {
            failures.push(format!(
                "blocking stitch check '{}' {} (run {}; inspect with 'patchwork stitch check log {}')",
                definition.name, result.status, result.id, result.id
            ));
        }
    }
    let mut workflow_stitches = read_workflow_stitches(root)?
        .into_iter()
        .filter(|stitch| stitch.mode == "blocking" && stitch.event == trigger)
        .collect::<Vec<_>>();
    workflow_stitches.sort_by(|left, right| left.workflow_name.cmp(&right.workflow_name));
    for stitch in workflow_stitches {
        match run_workflow_for_event(
            root,
            &stitch.workflow_name,
            &stitch.event,
            candidate_pattern,
            parent_revision.clone(),
            "blocking",
        ) {
            Ok(ids) => run_ids.extend(ids),
            Err(error) => worker_errors.push(format!(
                "workflow '{}' on '{trigger}' failed: {error}",
                stitch.workflow_name
            )),
        }
    }
    failures.extend(worker_errors);
    if !failures.is_empty() {
        return Err(format!(
            "blocking stitch checks failed for candidate pattern {}: {}",
            candidate_pattern_id,
            failures.join("; ")
        ));
    }
    if primary_guard {
        let guard = guard.as_ref().ok_or("missing CI/CD guard")?;
        let now = now_seconds()?;
        for (name, check) in &guard.checks {
            let (_, _, completed) = guarded_runs.get(name).ok_or("missing CI/CD run")?;
            let time = completed.ok_or("missing CI/CD completion time")?;
            if time > now || check.max_age_seconds.is_some_and(|age| now - time > age) {
                return Err(format!("CI/CD required stitch '{name}' is stale"));
            }
        }
        let receipt = serde_json::json!({
            "event": trigger, "target": target, "source_revision": source_revision,
            "parent_revision": parent_revision, "candidate_pattern_id": candidate_pattern_id,
            "runs": guarded_runs, "completed_at": now
        });
        eprintln!("CI_CD_GATE_RECEIPT={receipt}");
    }
    Ok(run_ids)
}

pub(super) fn run_advisory_checks(root: &Path, pattern: &Pattern, revision: &str, trigger: &str) {
    let definitions = match read_definitions(root) {
        Ok(definitions) => definitions,
        Err(error) => {
            eprintln!("patchwork: could not inspect advisory checks: {error}");
            Vec::new()
        }
    };
    for definition in definitions
        .into_iter()
        .filter(|definition| definition.trigger == trigger)
    {
        if let Err(error) = ensure_trusted(root, &definition) {
            eprintln!(
                "patchwork: advisory check '{}' was not started: {error}",
                definition.name
            );
            continue;
        }
        let result = create_run_for_pattern(
            root,
            &definition,
            pattern,
            Some(revision.to_owned()),
            Some(revision.to_owned()),
        )
        .and_then(|run| {
            launch_worker(root, &run)?;
            Ok(run)
        });
        if let Err(error) = result {
            eprintln!(
                "patchwork: could not start advisory check '{}': {error}",
                definition.name
            );
        }
    }
    run_advisory_workflows(root, pattern, revision, trigger);
}

pub(super) fn run_advisory_checks_for_revision(root: &Path, revision: &str, trigger: &str) {
    let has_check = match read_definitions(root) {
        Ok(definitions) => definitions
            .iter()
            .any(|definition| definition.trigger == trigger),
        Err(error) => {
            eprintln!("patchwork: could not inspect advisory checks: {error}");
            false
        }
    };
    let has_workflow = match read_workflow_stitches(root) {
        Ok(stitches) => stitches
            .iter()
            .any(|stitch| stitch.mode == "advisory" && stitch.event == trigger),
        Err(error) => {
            eprintln!("patchwork: could not inspect advisory weave workflows: {error}");
            false
        }
    };
    if !has_check && !has_workflow {
        return;
    }
    match super::pattern_for_revision(root, revision) {
        Ok(pattern) => run_advisory_checks(root, &pattern, revision, trigger),
        Err(error) => eprintln!(
            "patchwork: could not prepare {trigger} pattern for advisory stitches: {error}"
        ),
    }
}

fn run_advisory_workflows(root: &Path, pattern: &Pattern, revision: &str, trigger: &str) {
    let stitches = match read_workflow_stitches(root) {
        Ok(stitches) => stitches,
        Err(error) => {
            eprintln!("patchwork: could not inspect advisory weave workflows: {error}");
            return;
        }
    };
    for stitch in stitches
        .into_iter()
        .filter(|stitch| stitch.mode == "advisory" && stitch.event == trigger)
    {
        let run =
            match read_workflow_definition(root, &stitch.workflow_name).and_then(|definition| {
                create_workflow_run(
                    root,
                    &definition,
                    pattern,
                    Some(revision.to_owned()),
                    Some(trigger),
                    "advisory",
                )
            }) {
                Ok(run) => run,
                Err(error) => {
                    eprintln!(
                        "patchwork: could not register advisory weave workflow '{}': {error}",
                        stitch.workflow_name
                    );
                    continue;
                }
            };
        let executable = match env::current_exe() {
            Ok(executable) => executable,
            Err(error) => {
                eprintln!("patchwork: could not locate advisory workflow worker: {error}");
                fail_unstarted_workflow(root, run, error.to_string());
                continue;
            }
        };
        let mut command = Command::new(executable);
        command
            .arg("__weave-workflow-worker")
            .arg(root)
            .arg(&run.id)
            .current_dir(root.parent().unwrap_or(root))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .env("PATCHWORK_WEAVE_WORKFLOW_WORKER", "1");
        if let Err(error) = command.spawn() {
            eprintln!(
                "patchwork: could not start advisory weave workflow '{}': {error}",
                stitch.workflow_name
            );
            fail_unstarted_workflow(root, run, error.to_string());
        }
    }
}

fn fail_unstarted_workflow(root: &Path, mut run: WeaveWorkflowRun, reason: String) {
    for step in run.steps.values_mut() {
        step.status = "skipped".into();
    }
    run.status = "failed".into();
    run.failure = Some(format!("advisory worker could not start: {reason}"));
    run.completed_at = now_seconds().ok();
    if let Err(error) = write_workflow_run(root, &run) {
        eprintln!(
            "patchwork: could not persist failed advisory weave workflow '{}': {error}",
            run.workflow_name
        );
    }
}

pub(super) fn bind_runs_to_revision(
    root: &Path,
    run_ids: &[String],
    revision: &str,
) -> Result<(), String> {
    for id in run_ids {
        let mut run = read_run(root, id)?;
        run.revision = Some(revision.to_owned());
        write_run(root, &run)?;
    }
    Ok(())
}

pub(super) fn piece_evidence(
    root: &Path,
    run_ids: &[String],
    revision: &str,
    pattern_id: &str,
) -> Result<Vec<serde_json::Value>, String> {
    let mut run_ids = run_ids
        .iter()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    let runs_directory = root.join("stitch-runs");
    if runs_directory.exists() {
        for entry in fs::read_dir(&runs_directory).map_err(display)? {
            let entry = entry.map_err(display)?;
            if entry
                .path()
                .extension()
                .and_then(|extension| extension.to_str())
                != Some("json")
            {
                continue;
            }
            let run: StitchCheckRun =
                serde_json::from_slice(&fs::read(entry.path()).map_err(display)?)
                    .map_err(display)?;
            if run.revision.as_deref() == Some(revision) {
                run_ids.insert(run.id);
            }
        }
    }
    let mut evidence = Vec::new();
    for id in run_ids {
        let run = read_run(root, &id)?;
        let mut stale_reasons = Vec::new();
        if run.revision.as_deref() != Some(revision) {
            stale_reasons.push("run is not bound to this revision");
        }
        if run.input_pattern_id != pattern_id {
            stale_reasons.push("run tested a different content pattern");
        }
        let current_definition = repo(Path::new(&run.workloom_path))
            .and_then(|workloom_root| read_definition(&workloom_root, &run.check_name))
            .ok();
        let definition_current = current_definition
            .as_ref()
            .is_some_and(|definition| definition.definition_id == run.definition_id);
        if !definition_current {
            stale_reasons.push("check definition is missing or changed");
        }
        if run.program_identity_captured {
            let current_program_swatch = current_definition
                .as_ref()
                .filter(|_| definition_current)
                .and_then(|definition| {
                    check_program_identity(&definition.command[0])
                        .ok()
                        .flatten()
                });
            if current_program_swatch != run.program_swatch_id {
                stale_reasons.push("check program executable is missing or changed");
            }
        }
        evidence.push(serde_json::json!({
            "stitch_run_id": run.id,
            "stitch_check_name": run.check_name,
            "status": run.status,
            "mode": run.mode,
            "exit_code": run.exit_code,
            "created_at": run.created_at,
            "task_id": run.task_id,
            "actor_id": run.actor_id,
            "stitch_check_id": run.definition_id,
            "command": if run.command.is_empty() {
                current_definition
                    .as_ref()
                    .filter(|_| definition_current)
                    .map(|definition| definition.command.clone())
                    .unwrap_or_default()
            } else {
                run.command.clone()
            },
            "command_snapshot_available": !run.command.is_empty() || definition_current,
            "command_redacted": run.command_redacted,
            "program_swatch_id": run.program_swatch_id,
            "input_revision": run.input_revision,
            "revision": run.revision,
            "input_pattern_id": run.input_pattern_id,
            "environment_id": run.environment_id,
            "log": run.log_path,
            "log_available": run.log_pruned_at.is_none(),
            "log_pruned_at": run.log_pruned_at,
            "log_truncated": run.log_truncated,
            "evidence_stale": !stale_reasons.is_empty(),
            "stale_reasons": stale_reasons,
        }));
    }
    evidence.sort_by(|a, b| {
        a["created_at"]
            .as_u64()
            .cmp(&b["created_at"].as_u64())
            .then_with(|| {
                a["stitch_run_id"]
                    .as_str()
                    .cmp(&b["stitch_run_id"].as_str())
            })
    });
    Ok(evidence)
}

pub(super) fn verify(root: &Path) -> Result<(), String> {
    let _ = read_definitions(root)?;
    verify_workflow_definitions(root)?;
    verify_workflow_runs(root)?;
    let directory = root.join("stitch-runs");
    if !directory.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(directory).map_err(display)? {
        let entry = entry.map_err(display)?;
        if entry.path().extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let run: StitchCheckRun =
            serde_json::from_slice(&fs::read(entry.path()).map_err(display)?).map_err(display)?;
        if run.schema_version != 1
            || entry.file_name().to_string_lossy() != format!("{}.json", run.id)
        {
            return Err(format!("invalid stitch run metadata: {}", run.id));
        }
        super::verify_swatch(root, &run.input_pattern_id, "pattern")?;
        if let Some(revision) = run.revision.as_deref() {
            let data: Revision =
                serde_json::from_slice(&get_swatch(root, revision)?).map_err(display)?;
            if data.pattern_id != run.input_pattern_id {
                return Err(format!(
                    "stitch run {} is bound to the wrong revision",
                    run.id
                ));
            }
        }
        if let Some(previous_id) = run.retry_of.as_deref() {
            let previous = read_run(root, previous_id)?;
            if previous.id == run.id
                || previous.definition_id != run.definition_id
                || previous.input_pattern_id != run.input_pattern_id
                || previous.input_revision != run.input_revision
                || previous.revision != run.revision
            {
                return Err(format!("stitch run {} has invalid retry ancestry", run.id));
            }
        }
        if let (Some(workflow_id), Some(step_name)) =
            (run.workflow_run_id.as_deref(), run.workflow_step.as_deref())
        {
            let workflow_run = read_workflow_run(root, workflow_id)?;
            let step = workflow_run.steps.get(step_name).ok_or_else(|| {
                format!("stitch run {} references an unknown workflow step", run.id)
            })?;
            if step.stitch_run_id.as_deref() != Some(run.id.as_str())
                || step.check_name != run.check_name
            {
                return Err(format!(
                    "stitch run {} has an invalid workflow link",
                    run.id
                ));
            }
        } else if run.workflow_run_id.is_some() || run.workflow_step.is_some() {
            return Err(format!(
                "stitch run {} has an incomplete workflow link",
                run.id
            ));
        }
    }
    Ok(())
}

fn verify_workflow_definitions(root: &Path) -> Result<(), String> {
    let directory = root.join("weave-workflows");
    if directory.exists() {
        for entry in fs::read_dir(directory).map_err(display)? {
            let entry = entry.map_err(display)?;
            if entry
                .path()
                .extension()
                .and_then(|extension| extension.to_str())
                != Some("json")
            {
                continue;
            }
            let name = entry
                .path()
                .file_stem()
                .and_then(|stem| stem.to_str())
                .ok_or("workflow definition filename is not valid UTF-8")?
                .to_owned();
            let definition = read_workflow_definition(root, &name)?;
            for step in definition.steps {
                read_definition(root, &step.check)?;
            }
        }
    }
    let _ = read_workflow_stitches(root)?;
    Ok(())
}

fn verify_workflow_runs(root: &Path) -> Result<(), String> {
    let directory = root.join("weave-runs");
    if !directory.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(directory).map_err(display)? {
        let entry = entry.map_err(display)?;
        if entry
            .path()
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("json")
        {
            continue;
        }
        let path = entry.path();
        let id = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or("workflow run filename is not valid UTF-8")?
            .to_owned();
        let run = read_workflow_run(root, &id)?;
        if run.schema_version != 1 || run.id != id {
            return Err(format!("invalid workflow run metadata: {id}"));
        }
        let definition = read_workflow_definition(root, &run.workflow_name)?;
        if definition.workflow_id != run.workflow_id {
            return Err(format!(
                "workflow run {id} refers to a changed workflow definition"
            ));
        }
        super::verify_swatch(root, &run.input_pattern_id, "pattern")?;
        let expected_steps: std::collections::BTreeSet<_> = definition
            .steps
            .iter()
            .map(|step| step.name.as_str())
            .collect();
        let actual_steps: std::collections::BTreeSet<_> =
            run.steps.keys().map(String::as_str).collect();
        if expected_steps != actual_steps {
            return Err(format!("workflow run {id} has a mismatched step set"));
        }
        for (step_name, step) in &run.steps {
            if !matches!(
                step.status.as_str(),
                "pending"
                    | "preparing"
                    | "queued"
                    | "running"
                    | "passed"
                    | "failed"
                    | "skipped"
                    | "interrupted"
            ) {
                return Err(format!(
                    "workflow run {id} has an invalid status for step {step_name}"
                ));
            }
            match step.stitch_run_id.as_deref() {
                Some(stitch_run_id) => {
                    let child = read_run(root, stitch_run_id)?;
                    if child.workflow_run_id.as_deref() != Some(id.as_str())
                        || child.workflow_step.as_deref() != Some(step_name)
                        || child.check_name != step.check_name
                    {
                        return Err(format!(
                            "workflow run {id} has invalid evidence for step {step_name}"
                        ));
                    }
                }
                None if !(matches!(step.status.as_str(), "pending" | "preparing" | "skipped")
                    || run.status == "interrupted" && step.status == "interrupted"
                    || run.status == "failed"
                        && run.failure.is_some()
                        && step.status == "failed") =>
                {
                    return Err(format!(
                        "workflow run {id} is missing evidence for step {step_name}"
                    ));
                }
                None => {}
            }
        }
        if run.failure.is_some() && run.status != "failed" {
            return Err(format!(
                "workflow run {id} has a failure reason but is not failed"
            ));
        }
    }
    Ok(())
}

fn launch_worker(root: &Path, run: &StitchCheckRun) -> Result<(), String> {
    let definition = read_definition(root, &run.check_name)?;
    let inherited = capture_environment(&definition.inherit_environment);
    if !run_environment_matches(run, &definition, &inherited) {
        mark_run_failed(
            root,
            run,
            "check environment changed before the advisory run started",
        )?;
        return Err(
            "check environment changed before the advisory run started; create a new run".into(),
        );
    }
    let executable = env::current_exe().map_err(display)?;
    let mut command = Command::new(executable);
    command
        .arg("__stitch-check-worker")
        .arg(root)
        .arg(&run.id)
        .current_dir(&run.snapshot_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    set_worker_environment(
        &mut command,
        Path::new(&run.snapshot_path),
        Path::new(&run.workloom_path),
        &inherited,
    );
    command.env("PATCHWORK_STITCH_CHECK_WORKER", "1");
    if let Err(error) = command.spawn() {
        let _lock = run_lock(root, &run.id)?;
        let mut failed = read_run(root, &run.id)?;
        if failed.status == "cancelling" {
            failed.status = "cancelled".into();
        } else {
            failed.status = "failed".into();
        }
        failed.completed_at = Some(now_seconds()?);
        write_run(root, &failed)?;
        let _ = fs::remove_dir_all(Path::new(&run.snapshot_path).parent().unwrap());
        return Err(format!("could not start advisory check worker: {error}"));
    }
    Ok(())
}

fn run_worker(root: &Path, id: &str) -> Result<(), String> {
    let _worker_lease = acquire_worker_lease(root, id)?
        .ok_or_else(|| format!("stitch run {id} already has an active worker"))?;
    let mut run = {
        let _lock = run_lock(root, id)?;
        let mut run = read_run(root, id)?;
        if matches!(run.status.as_str(), "cancelled" | "cancelling") {
            run.status = "cancelled".into();
            run.completed_at = Some(now_seconds()?);
            write_run(root, &run)?;
            cleanup_snapshot(&run);
            return Ok(());
        }
        if !matches!(run.status.as_str(), "queued" | "running") {
            return Err(format!(
                "stitch run {} cannot start from status {}",
                run.id, run.status
            ));
        }
        run.status = "running".into();
        run.worker_pid = Some(std::process::id());
        run.started_at.get_or_insert(now_seconds()?);
        write_run(root, &run)?;
        run
    };
    let definition = read_definition(root, &run.check_name)?;
    if definition.definition_id != run.definition_id {
        return Err("check definition changed after this run was created".into());
    }
    let inherited = capture_environment(&definition.inherit_environment);
    if !run_environment_matches(&run, &definition, &inherited) {
        mark_run_failed(root, &run, "check environment changed before execution")?;
        return Err("check environment changed before execution; create a new run".into());
    }
    if run.program_identity_captured {
        let current = check_program_identity(&definition.command[0])?;
        if current != run.program_swatch_id {
            mark_run_failed(
                root,
                &run,
                "check program changed after this run was created",
            )?;
            return Err(
                "check program changed after this run was created; create a new run".into(),
            );
        }
    }

    let log_path = root.join(&run.log_path);
    if let Some(parent) = log_path.parent() {
        fs::create_dir_all(parent).map_err(display)?;
    }
    let log = fs::File::create(&log_path).map_err(display)?;
    let secret_patterns = match secret_patterns(&definition.secret_environment, &inherited) {
        Ok(patterns) => patterns,
        Err(error) => {
            mark_run_failed(root, &run, &error)?;
            return Err(error);
        }
    };
    let mut command = Command::new(&definition.command[0]);
    command
        .args(&definition.command[1..])
        .current_dir(&run.snapshot_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    set_worker_environment(
        &mut command,
        Path::new(&run.snapshot_path),
        Path::new(&run.workloom_path),
        &inherited,
    );
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
        if definition.cpu_limit_seconds.is_some() || definition.memory_limit_mib.is_some() {
            let cpu_limit_seconds = definition.cpu_limit_seconds;
            #[cfg(target_os = "linux")]
            let memory_limit_mib = definition.memory_limit_mib;
            unsafe {
                command.pre_exec(move || {
                    if let Some(seconds) = cpu_limit_seconds {
                        let limit = libc::rlimit {
                            rlim_cur: seconds as libc::rlim_t,
                            // Give the soft limit time to deliver SIGXCPU before
                            // the kernel enforces the hard limit with SIGKILL.
                            rlim_max: (seconds + 1) as libc::rlim_t,
                        };
                        if libc::setrlimit(libc::RLIMIT_CPU, &limit) != 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                    }
                    #[cfg(target_os = "linux")]
                    {
                        if let Some(mebibytes) = memory_limit_mib {
                            let bytes =
                                libc::rlim_t::try_from(mebibytes * 1024 * 1024).map_err(|_| {
                                    std::io::Error::new(
                                        std::io::ErrorKind::InvalidInput,
                                        "check memory limit does not fit this platform",
                                    )
                                })?;
                            let limit = libc::rlimit {
                                rlim_cur: bytes,
                                rlim_max: bytes,
                            };
                            if libc::setrlimit(libc::RLIMIT_AS, &limit) != 0 {
                                return Err(std::io::Error::last_os_error());
                            }
                        }
                    }
                    Ok(())
                });
            }
        }
    }
    let outcome = run_with_timeout(
        &mut command,
        StitchCheckLimits {
            timeout_seconds: definition.timeout_seconds,
            cpu_limit_seconds: definition.cpu_limit_seconds,
            memory_limit_mib: effective_memory_limit_mib(definition.memory_limit_mib),
        },
        log,
        secret_patterns,
        || run_is_cancelling(root, id),
        |pid| register_command_pid(root, id, pid),
    );
    let (
        status,
        exit_code,
        log_truncated,
        cpu_limit_hit,
        memory_limit_hit,
        peak_check_tree_rss_mib,
        peak_stitch_fanout_rss_mib,
    ) = match outcome {
        Ok(result) if result.cancelled => (
            "cancelled",
            None,
            result.log_truncated,
            result.cpu_limit_hit,
            result.memory_limit_hit,
            result.peak_check_tree_rss_mib,
            result.peak_stitch_fanout_rss_mib,
        ),
        Ok(result) if result.timed_out => (
            "timed-out",
            None,
            result.log_truncated,
            result.cpu_limit_hit,
            result.memory_limit_hit,
            result.peak_check_tree_rss_mib,
            result.peak_stitch_fanout_rss_mib,
        ),
        Ok(result) if result.memory_limit_hit => (
            "memory-limit-hit",
            None,
            result.log_truncated,
            result.cpu_limit_hit,
            true,
            result.peak_check_tree_rss_mib,
            result.peak_stitch_fanout_rss_mib,
        ),
        Ok(result) => match result.exit_status {
            Some(code) if code.success() => (
                "passed",
                Some(code.code().unwrap_or(0)),
                result.log_truncated,
                result.cpu_limit_hit,
                result.memory_limit_hit,
                result.peak_check_tree_rss_mib,
                result.peak_stitch_fanout_rss_mib,
            ),
            Some(code) => (
                "failed",
                code.code(),
                result.log_truncated,
                result.cpu_limit_hit,
                result.memory_limit_hit,
                result.peak_check_tree_rss_mib,
                result.peak_stitch_fanout_rss_mib,
            ),
            None => (
                "failed",
                None,
                result.log_truncated,
                result.cpu_limit_hit,
                result.memory_limit_hit,
                result.peak_check_tree_rss_mib,
                result.peak_stitch_fanout_rss_mib,
            ),
        },
        Err(error) => {
            let mut log = fs::OpenOptions::new()
                .append(true)
                .open(&log_path)
                .map_err(display)?;
            writeln!(log, "Patchwork runner error: {error}").map_err(display)?;
            ("failed", None, false, false, false, None, None)
        }
    };
    {
        let _lock = run_lock(root, id)?;
        let mut latest = read_run(root, id)?;
        latest.status = if matches!(latest.status.as_str(), "cancelling" | "cancelled")
            || status == "cancelled"
        {
            "cancelled".into()
        } else {
            status.into()
        };
        latest.exit_code = exit_code;
        latest.completed_at = Some(now_seconds()?);
        latest.command_pid = None;
        latest.worker_pid = None;
        latest.log_truncated = log_truncated;
        latest.cpu_limit_hit = cpu_limit_hit;
        latest.memory_limit_hit = memory_limit_hit;
        latest.peak_check_tree_rss_mib = peak_check_tree_rss_mib;
        latest.peak_stitch_fanout_rss_mib = peak_stitch_fanout_rss_mib;
        latest.stale = is_stale(&latest).unwrap_or(true);
        write_run(root, &latest)?;
        run = latest;
    }
    cleanup_snapshot(&run);
    Ok(())
}

fn run_with_timeout(
    command: &mut Command,
    limits: StitchCheckLimits,
    log: fs::File,
    secret_patterns: Vec<Vec<u8>>,
    mut cancelling: impl FnMut() -> Result<bool, String>,
    mut register_pid: impl FnMut(u32) -> Result<bool, String>,
) -> Result<StitchCheckExecutionResult, String> {
    #[cfg(windows)]
    let process_job = {
        let mut process_job =
            super::stitch_process_windows::WindowsStitchJob::create(limits.memory_limit_mib)?;
        process_job.prepare_command(command);
        process_job
    };
    let mut child = command.spawn().map_err(display)?;
    #[cfg(windows)]
    if let Err(error) = process_job.attach_and_resume(&child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    let output = Arc::new(Mutex::new(BoundedStitchCheckLog {
        file: log,
        captured: 0,
        truncated: false,
        error: None,
    }));
    let mut readers = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        readers.push(spawn_log_reader(
            stdout,
            output.clone(),
            secret_patterns.clone(),
        ));
    }
    if let Some(stderr) = child.stderr.take() {
        readers.push(spawn_log_reader(stderr, output.clone(), secret_patterns));
    }
    let registered = match register_pid(child.id()) {
        Ok(registered) => registered,
        Err(error) => {
            #[cfg(windows)]
            let _ = process_job.terminate();
            let _ = terminate_command(child.id());
            let _ = child.kill();
            let _ = child.wait();
            finish_log_readers(&mut readers, child.id(), &output)?;
            return Err(error);
        }
    };
    if !registered {
        let status = stop_check_process(&mut child);
        let truncated = finish_log_readers(&mut readers, child.id(), &output)?;
        let status = status?;
        return Ok(StitchCheckExecutionResult {
            exit_status: Some(status),
            timed_out: false,
            cancelled: true,
            log_truncated: truncated,
            cpu_limit_hit: false,
            memory_limit_hit: false,
            peak_check_tree_rss_mib: None,
            peak_stitch_fanout_rss_mib: None,
        });
    }
    #[cfg(target_os = "macos")]
    let _memory_guard = match MacStitchMemoryGuard::register(child.id()) {
        Ok(guard) => guard,
        Err(error) => {
            let _ = terminate_command(child.id());
            let _ = child.kill();
            let _ = child.wait();
            finish_log_readers(&mut readers, child.id(), &output)?;
            return Err(error);
        }
    };
    let started = Instant::now();
    #[cfg(target_os = "macos")]
    let mut peak_check_tree_rss_mib = 0;
    #[cfg(target_os = "macos")]
    let mut peak_stitch_fanout_rss_mib = 0;
    let outcome = loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                #[cfg(unix)]
                if let Err(error) = terminate_command(child.id()) {
                    break Err(error);
                }
                #[cfg(windows)]
                if let Err(error) = process_job.terminate() {
                    break Err(error);
                }
                break Ok((Some(status), false, false, false));
            }
            Ok(None) => {}
            Err(error) => {
                #[cfg(windows)]
                let _ = process_job.terminate();
                let _ = terminate_command(child.id());
                let _ = child.kill();
                let _ = child.wait();
                break Err(display(error));
            }
        }
        let is_cancelling = match cancelling() {
            Ok(is_cancelling) => is_cancelling,
            Err(error) => {
                #[cfg(windows)]
                let _ = process_job.terminate();
                let _ = terminate_command(child.id());
                let _ = child.kill();
                let _ = child.wait();
                break Err(error);
            }
        };
        if is_cancelling {
            #[cfg(windows)]
            break stop_check_process_in_job(&mut child, &process_job)
                .map(|status| (Some(status), false, true, false));
            #[cfg(not(windows))]
            break stop_check_process(&mut child).map(|status| (Some(status), false, true, false));
        }
        if started.elapsed() >= Duration::from_secs(limits.timeout_seconds) {
            #[cfg(windows)]
            break stop_check_process_in_job(&mut child, &process_job)
                .map(|status| (Some(status), true, false, false));
            #[cfg(not(windows))]
            break stop_check_process(&mut child).map(|status| (Some(status), true, false, false));
        }
        #[cfg(target_os = "macos")]
        {
            let snapshot = match mac_stitch_memory_snapshot() {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    let _ = terminate_command(child.id());
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(error);
                }
            };
            let tree_mib = snapshot
                .tree_rss_kib
                .get(&child.id())
                .copied()
                .unwrap_or(0)
                .div_ceil(1024);
            peak_check_tree_rss_mib = peak_check_tree_rss_mib.max(tree_mib);
            let aggregate_mib = snapshot.aggregate_rss_kib.div_ceil(1024);
            peak_stitch_fanout_rss_mib = peak_stitch_fanout_rss_mib.max(aggregate_mib);
            if tree_mib > limits.memory_limit_mib.unwrap_or(1024) || aggregate_mib > 4096 {
                let status = stop_check_process(&mut child);
                break status.map(|status| (Some(status), false, false, true));
            }
        }
        thread::sleep(Duration::from_millis(if cfg!(target_os = "macos") {
            100
        } else {
            20
        }));
    };
    let truncated = finish_log_readers(&mut readers, child.id(), &output)?;
    let (exit_status, timed_out, cancelled, memory_limit_hit) = outcome?;
    let cpu_limit_hit = exit_status
        .as_ref()
        .is_some_and(|status| check_cpu_limit_hit(status, limits.cpu_limit_seconds));
    Ok(StitchCheckExecutionResult {
        exit_status,
        timed_out,
        cancelled,
        log_truncated: truncated,
        cpu_limit_hit,
        memory_limit_hit,
        #[cfg(target_os = "macos")]
        peak_check_tree_rss_mib: Some(peak_check_tree_rss_mib),
        #[cfg(not(target_os = "macos"))]
        peak_check_tree_rss_mib: None,
        #[cfg(target_os = "macos")]
        peak_stitch_fanout_rss_mib: Some(peak_stitch_fanout_rss_mib),
        #[cfg(not(target_os = "macos"))]
        peak_stitch_fanout_rss_mib: None,
    })
}

fn effective_memory_limit_mib(requested: Option<u64>) -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        Some(requested.unwrap_or(1024))
    }
    #[cfg(not(target_os = "macos"))]
    {
        requested
    }
}

#[cfg(target_os = "macos")]
struct MacStitchMemorySnapshot {
    tree_rss_kib: std::collections::BTreeMap<u32, u64>,
    aggregate_rss_kib: u64,
}

#[cfg(target_os = "macos")]
struct MacStitchMemoryGuard(u32);

#[cfg(target_os = "macos")]
fn mac_stitch_memory_roots() -> &'static Mutex<std::collections::BTreeSet<u32>> {
    use std::sync::OnceLock;
    static ROOTS: OnceLock<Mutex<std::collections::BTreeSet<u32>>> = OnceLock::new();
    ROOTS.get_or_init(|| Mutex::new(std::collections::BTreeSet::new()))
}

#[cfg(target_os = "macos")]
impl MacStitchMemoryGuard {
    fn register(pid: u32) -> Result<Self, String> {
        mac_stitch_memory_roots()
            .lock()
            .map_err(|_| "stitch memory monitor lock was poisoned".to_string())?
            .insert(pid);
        Ok(Self(pid))
    }

    fn roots() -> Result<Vec<u32>, String> {
        Ok(mac_stitch_memory_roots()
            .lock()
            .map_err(|_| "stitch memory monitor lock was poisoned".to_string())?
            .iter()
            .copied()
            .collect())
    }
}

#[cfg(target_os = "macos")]
impl Drop for MacStitchMemoryGuard {
    fn drop(&mut self) {
        if let Ok(mut roots) = mac_stitch_memory_roots().lock() {
            roots.remove(&self.0);
        }
    }
}

#[cfg(target_os = "macos")]
fn mac_stitch_memory_snapshot() -> Result<MacStitchMemorySnapshot, String> {
    let roots = MacStitchMemoryGuard::roots()?;
    let mut tree_rss_kib = std::collections::BTreeMap::new();
    for root in roots {
        let root_pid = libc::pid_t::try_from(root)
            .map_err(|_| "stitch process identifier does not fit the macOS process API")?;
        let mut total_bytes = 0u64;
        let mut pending = vec![root_pid];
        let mut seen = std::collections::BTreeSet::new();
        while let Some(pid) = pending.pop() {
            if !seen.insert(pid) {
                continue;
            }
            if seen.len() > 65_536 {
                return Err("stitch process tree exceeds the memory monitor process limit".into());
            }
            if let Some(rss_bytes) = mac_process_rss_bytes(pid)? {
                total_bytes = total_bytes.saturating_add(rss_bytes);
            }
            let mut child_pids = [0 as libc::pid_t; 4096];
            let child_count = unsafe {
                libc::proc_listchildpids(
                    pid,
                    child_pids.as_mut_ptr().cast(),
                    std::mem::size_of_val(&child_pids) as libc::c_int,
                )
            };
            if child_count < 0 {
                return Err(format!(
                    "could not enumerate descendants of stitch process {pid}: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let child_count = child_count as usize;
            if child_count >= child_pids.len() {
                return Err(
                    "stitch process has more descendants than the memory monitor limit".into(),
                );
            }
            pending.extend(child_pids[..child_count].iter().copied());
        }
        tree_rss_kib.insert(root, total_bytes.div_ceil(1024));
    }
    Ok(MacStitchMemorySnapshot {
        aggregate_rss_kib: tree_rss_kib
            .values()
            .copied()
            .fold(0u64, u64::saturating_add),
        tree_rss_kib,
    })
}

#[cfg(target_os = "macos")]
fn mac_process_rss_bytes(pid: libc::pid_t) -> Result<Option<u64>, String> {
    let mut task_info = std::mem::MaybeUninit::<libc::proc_taskinfo>::uninit();
    let bytes = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTASKINFO,
            0,
            task_info.as_mut_ptr().cast(),
            std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int,
        )
    };
    if bytes == 0 {
        return Ok(None);
    }
    if bytes < 0 {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ESRCH) {
            return Ok(None);
        }
        return Err(format!("could not inspect stitch process {pid}: {error}"));
    }
    if bytes as usize != std::mem::size_of::<libc::proc_taskinfo>() {
        return Err(format!(
            "macOS returned an incomplete memory record for stitch process {pid}"
        ));
    }
    Ok(Some(unsafe { task_info.assume_init() }.pti_resident_size))
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn mac_stitch_memory_sampler_observes_registered_process_tree() {
    use std::os::unix::process::CommandExt;
    let mut child = Command::new("/bin/sh")
        .args(["-c", "sleep 5 & wait"])
        .process_group(0)
        .spawn()
        .unwrap();
    let _guard = MacStitchMemoryGuard::register(child.id()).unwrap();
    thread::sleep(Duration::from_millis(50));
    let snapshot = mac_stitch_memory_snapshot().unwrap();
    let tree_rss = snapshot.tree_rss_kib.get(&child.id()).copied().unwrap_or(0);
    let aggregate_rss = snapshot.aggregate_rss_kib;
    let root_rss = mac_process_rss_bytes(child.id() as libc::pid_t)
        .unwrap()
        .unwrap()
        .div_ceil(1024);
    let _ = terminate_command(child.id());
    let _ = child.wait();
    assert!(tree_rss > root_rss, "descendant RSS was not included");
    assert!(aggregate_rss > 0);
}

fn check_cpu_limit_hit(status: &ExitStatus, cpu_limit_seconds: Option<u64>) -> bool {
    if cpu_limit_seconds.is_none() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal() == Some(libc::SIGXCPU)
    }
    #[cfg(not(unix))]
    {
        let _ = status;
        false
    }
}

fn stop_check_process(child: &mut Child) -> Result<ExitStatus, String> {
    let terminate = terminate_command(child.id());
    let _ = child.kill();
    let status = child.wait().map_err(display)?;
    terminate?;
    Ok(status)
}

#[cfg(windows)]
fn stop_check_process_in_job(
    child: &mut Child,
    process_job: &super::stitch_process_windows::WindowsStitchJob,
) -> Result<ExitStatus, String> {
    process_job.terminate()?;
    let _ = child.kill();
    child.wait().map_err(display)
}

struct BoundedStitchCheckLog {
    file: fs::File,
    captured: usize,
    truncated: bool,
    error: Option<String>,
}

fn spawn_log_reader<R: Read + Send + 'static>(
    mut input: R,
    output: Arc<Mutex<BoundedStitchCheckLog>>,
    secret_patterns: Vec<Vec<u8>>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buffer = [0u8; 16 * 1024];
        let mut redactor = StreamingRedactor::new(secret_patterns);
        loop {
            let read = match input.read(&mut buffer) {
                Ok(0) => {
                    if let Err(error) = write_redacted(&output, &redactor.finish()) {
                        if let Ok(mut output) = output.lock() {
                            output.error = Some(error);
                        }
                    }
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    if let Ok(mut output) = output.lock() {
                        output.error = Some(display(error));
                    }
                    break;
                }
                Ok(read) => read,
            };
            if let Err(error) = write_redacted(&output, &redactor.push(&buffer[..read])) {
                if let Ok(mut output) = output.lock() {
                    output.error = Some(error);
                }
                break;
            }
        }
    })
}

fn write_redacted(output: &Arc<Mutex<BoundedStitchCheckLog>>, bytes: &[u8]) -> Result<(), String> {
    let mut output = output
        .lock()
        .map_err(|_| "stitch check log lock was poisoned")?;
    let remaining = CHECK_LOG_LIMIT_BYTES.saturating_sub(output.captured);
    let keep = remaining.min(bytes.len());
    output.file.write_all(&bytes[..keep]).map_err(display)?;
    output.captured += keep;
    output.truncated |= keep < bytes.len();
    Ok(())
}

struct StreamingRedactor {
    patterns: Vec<Vec<u8>>,
    pending: Vec<u8>,
    max_pattern_len: usize,
}

impl StreamingRedactor {
    fn new(patterns: Vec<Vec<u8>>) -> Self {
        let max_pattern_len = patterns.iter().map(Vec::len).max().unwrap_or(0);
        Self {
            patterns,
            pending: Vec::new(),
            max_pattern_len,
        }
    }

    fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.pending.extend_from_slice(bytes);
        let safe_len = self
            .pending
            .len()
            .saturating_sub(self.max_pattern_len.saturating_sub(1));
        self.drain(safe_len)
    }

    fn finish(&mut self) -> Vec<u8> {
        self.drain(self.pending.len())
    }

    fn drain(&mut self, safe_len: usize) -> Vec<u8> {
        let mut output = Vec::with_capacity(safe_len);
        let mut position = 0;
        while position < safe_len {
            if let Some(pattern) = self
                .patterns
                .iter()
                .find(|pattern| self.pending[position..].starts_with(pattern))
            {
                output.extend_from_slice(b"[REDACTED]");
                position += pattern.len();
            } else {
                output.push(self.pending[position]);
                position += 1;
            }
        }
        self.pending.drain(..position);
        output
    }
}

fn secret_patterns(
    secret_names: &[String],
    inherited: &[(String, std::ffi::OsString)],
) -> Result<Vec<Vec<u8>>, String> {
    let mut patterns = Vec::new();
    for name in secret_names {
        let Some((_, value)) = inherited
            .iter()
            .find(|(inherited_name, _)| inherited_name == name)
        else {
            continue;
        };
        let pattern = environment_value_bytes(value);
        if pattern.len() > CHECK_SECRET_VALUE_LIMIT_BYTES {
            return Err(format!(
                "secret environment value '{name}' exceeds the 64 KiB redaction limit"
            ));
        }
        if !pattern.is_empty() && !patterns.contains(&pattern) {
            patterns.push(pattern);
        }
    }
    patterns.sort_by_key(|pattern| std::cmp::Reverse(pattern.len()));
    Ok(patterns)
}

fn finish_log_readers(
    readers: &mut Vec<thread::JoinHandle<()>>,
    process_id: u32,
    output: &Arc<Mutex<BoundedStitchCheckLog>>,
) -> Result<bool, String> {
    let deadline = Instant::now() + Duration::from_millis(250);
    while readers.iter().any(|reader| !reader.is_finished()) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    if readers.iter().any(|reader| !reader.is_finished()) {
        // A descendant kept an output pipe open after the checked command exited.
        let _ = terminate_command(process_id);
    }
    for reader in readers.drain(..) {
        let _ = reader.join();
    }
    let mut output = output
        .lock()
        .map_err(|_| "check output capture is unavailable")?;
    if output.truncated {
        output
            .file
            .write_all(CHECK_LOG_TRUNCATION_NOTICE)
            .map_err(display)?;
    }
    output.file.sync_all().map_err(display)?;
    if let Some(error) = output.error.take() {
        return Err(format!("could not capture check output: {error}"));
    }
    Ok(output.truncated)
}

fn cancel_check(root: &Path, args: &[String]) -> Result<(), String> {
    let id = args.first().ok_or("check cancel requires a run ID")?;
    let command_pid = {
        let _lock = run_lock(root, id)?;
        let mut run = read_run(root, id)?;
        match run.status.as_str() {
            "queued" | "running" => {
                run.status = "cancelling".into();
                write_run(root, &run)?;
            }
            "cancelling" => {}
            _ => {
                print_run(&run, run.mode == "advisory");
                return Ok(());
            }
        }
        run.command_pid
    };
    if let Some(pid) = command_pid {
        terminate_command(pid)?;
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let run = read_run(root, id)?;
        if run.status != "cancelling" || Instant::now() >= deadline {
            if run.status == "cancelling" {
                let _lock = run_lock(root, id)?;
                let mut latest = read_run(root, id)?;
                if latest.status == "cancelling" {
                    latest.status = "cancelled".into();
                    latest.completed_at = Some(now_seconds()?);
                    latest.command_pid = None;
                    write_run(root, &latest)?;
                    cleanup_snapshot(&latest);
                }
            }
            let result = read_run(root, id)?;
            print_run(&result, result.mode == "advisory");
            return Ok(());
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn retry_check(root: &Path, args: &[String]) -> Result<(), String> {
    let id = args.first().ok_or("check retry requires a run ID")?;
    let previous = read_run(root, id)?;
    if matches!(
        previous.status.as_str(),
        "queued" | "running" | "cancelling"
    ) {
        return Err(format!(
            "stitch run {id} is still {}; cancel it before retrying",
            previous.status
        ));
    }
    let definition = read_definition(root, &previous.check_name)?;
    if definition.definition_id != previous.definition_id {
        return Err(
            "check definition changed after this run; define and trust a new check instead".into(),
        );
    }
    ensure_trusted(root, &definition)?;
    let pattern = super::decode_pattern_swatch(&get_swatch(root, &previous.input_pattern_id)?)?;
    let mut retry = create_run_for_pattern(
        root,
        &definition,
        &pattern,
        previous.input_revision,
        previous.revision,
    )?;
    retry.retry_of = Some(id.to_owned());
    write_run(root, &retry)?;
    if definition.mode == "advisory" {
        launch_worker(root, &retry)?;
        retry = read_run(root, &retry.id)?;
        print_run(&retry, true);
    } else {
        run_worker(root, &retry.id)?;
        retry = read_run(root, &retry.id)?;
        print_run(&retry, false);
        if retry.status != "passed" {
            return Err(format!(
                "blocking stitch check '{}' {}",
                retry.check_name, retry.status
            ));
        }
    }
    Ok(())
}

fn recover_check(root: &Path, args: &[String]) -> Result<(), String> {
    let id = args.first().ok_or("check recover requires a run ID")?;
    recover_stitch_run(root, id, true)
}

pub(super) fn recover_check_after_api_exit(root: &Path, id: &str) -> Result<(), String> {
    recover_stitch_run(root, id, false)
}

fn recover_stitch_run(root: &Path, id: &str, report: bool) -> Result<(), String> {
    let Some(_worker_lease) = acquire_worker_lease(root, id)? else {
        return Err(format!("stitch run {id} still has an active worker"));
    };
    let command_pid = {
        let _lock = run_lock(root, id)?;
        let run = read_run(root, id)?;
        if !matches!(run.status.as_str(), "queued" | "running" | "cancelling") {
            if report {
                print_run(&run, run.mode == "advisory");
            }
            return Ok(());
        }
        run.command_pid
    };
    if let Some(pid) = command_pid {
        terminate_command(pid)?;
    }
    let run = {
        let _lock = run_lock(root, id)?;
        let mut run = read_run(root, id)?;
        if matches!(run.status.as_str(), "queued" | "running" | "cancelling") {
            run.status = "interrupted".into();
            run.completed_at = Some(now_seconds()?);
            run.command_pid = None;
            run.worker_pid = None;
            write_run(root, &run)?;
        }
        run
    };
    cleanup_snapshot(&run);
    if report {
        print_run(&run, run.mode == "advisory");
    }
    Ok(())
}

fn run_is_cancelling(root: &Path, id: &str) -> Result<bool, String> {
    Ok(read_run(root, id)?.status == "cancelling")
}

fn register_command_pid(root: &Path, id: &str, pid: u32) -> Result<bool, String> {
    let _lock = run_lock(root, id)?;
    let mut run = read_run(root, id)?;
    if matches!(run.status.as_str(), "cancelling" | "cancelled") {
        return Ok(false);
    }
    run.command_pid = Some(pid);
    write_run(root, &run)?;
    Ok(true)
}

#[cfg(unix)]
fn terminate_command(pid: u32) -> Result<(), String> {
    let result = unsafe { libc::kill(-(pid as i32), libc::SIGKILL) };
    if result == 0 {
        Ok(())
    } else {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ESRCH) {
            Ok(())
        } else {
            Err(display(error))
        }
    }
}

#[cfg(windows)]
fn terminate_command(pid: u32) -> Result<(), String> {
    let status = Command::new("taskkill.exe")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(display)?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("could not stop stitch check process {pid}"))
    }
}

#[cfg(not(any(unix, windows)))]
fn terminate_command(_pid: u32) -> Result<(), String> {
    Err("stitch check cancellation is unsupported on this platform".into())
}

fn cleanup_snapshot(run: &StitchCheckRun) {
    if let Some(parent) = Path::new(&run.snapshot_path).parent() {
        let _ = fs::remove_dir_all(parent);
    }
}

fn run_lock(root: &Path, id: &str) -> Result<super::ThreadLock, String> {
    super::acquire_thread_lock(root, &format!("check-run-{id}"))
}

fn acquire_worker_lease(root: &Path, id: &str) -> Result<Option<fs::File>, String> {
    let directory = root.join("locks");
    fs::create_dir_all(&directory).map_err(display)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join(format!("check-worker-{id}.lock")))
        .map_err(display)?;
    if try_lock_file(&file)? {
        Ok(Some(file))
    } else {
        Ok(None)
    }
}

#[cfg(unix)]
fn try_lock_file(file: &fs::File) -> Result<bool, String> {
    use std::os::fd::AsRawFd;
    loop {
        let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if result == 0 {
            return Ok(true);
        }
        let error = std::io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::EWOULDBLOCK) => return Ok(false),
            Some(libc::EINTR) => continue,
            _ => return Err(display(error)),
        }
    }
}

#[cfg(windows)]
fn try_lock_file(file: &fs::File) -> Result<bool, String> {
    use std::{mem, os::windows::io::AsRawHandle};
    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        event: *mut std::ffi::c_void,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LockFileEx(
            file: *mut std::ffi::c_void,
            flags: u32,
            reserved: u32,
            bytes_low: u32,
            bytes_high: u32,
            overlapped: *mut Overlapped,
        ) -> i32;
    }
    let mut overlapped: Overlapped = unsafe { mem::zeroed() };
    let result = unsafe {
        LockFileEx(
            file.as_raw_handle().cast(),
            0x0000_0001 | 0x0000_0002,
            0,
            1,
            0,
            &mut overlapped,
        )
    };
    if result != 0 {
        Ok(true)
    } else {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(33) {
            Ok(false)
        } else {
            Err(display(error))
        }
    }
}

#[cfg(not(any(unix, windows)))]
fn try_lock_file(_: &fs::File) -> Result<bool, String> {
    Err("check worker leases are unsupported on this platform".into())
}

fn set_worker_environment(
    command: &mut Command,
    snapshot: &Path,
    workloom_root: &Path,
    inherited: &[(String, std::ffi::OsString)],
) {
    command.env_clear();
    if let Some(path) = env::var_os("PATH") {
        command.env("PATH", path);
    }
    let home = snapshot.parent().unwrap_or(snapshot).join("home");
    command.env("HOME", home);
    command.env("TMPDIR", snapshot.parent().unwrap_or(snapshot));
    #[cfg(windows)]
    {
        if let Some(system_root) = env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        let temporary = snapshot.parent().unwrap_or(snapshot);
        command.env("TEMP", temporary);
        command.env("TMP", temporary);
    }
    command.env("PATCHWORK_STITCH_CHECK", "1");
    command.env("PATCHWORK_STITCH_CHECK_ROOT", workloom_root);
    for (name, value) in inherited {
        command.env(name, value);
    }
}

fn check_program_identity(program: &str) -> Result<Option<String>, String> {
    let Some(path) = resolve_check_program(program) else {
        return Ok(None);
    };
    check_program_swatch(&path)
}

fn check_program_swatch(path: &Path) -> Result<Option<String>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let mut file = fs::File::open(path).map_err(display)?;
    super::swatch_id_reader("check-program", &mut file).map(Some)
}

fn resolve_check_program(program: &str) -> Option<PathBuf> {
    let requested = Path::new(program);
    let has_path_component = requested.is_absolute()
        || requested.components().count() > 1
        || program.contains('/')
        || program.contains('\\');
    let mut candidates = Vec::new();
    if has_path_component {
        if requested.is_absolute() {
            candidates.push(requested.to_path_buf());
        } else {
            // Relative programs are resolved from the content snapshot and
            // are already covered by the run's input pattern identity.
            return None;
        }
    } else if let Some(search_path) = env::var_os("PATH") {
        for directory in env::split_paths(&search_path) {
            if directory.is_absolute() {
                candidates.push(directory.join(requested));
            }
        }
    }

    for candidate in candidates {
        let Ok(resolved) = candidate.canonicalize() else {
            continue;
        };
        let Ok(metadata) = fs::metadata(&resolved) else {
            continue;
        };
        if !metadata.is_file() || !program_is_executable(&metadata) {
            continue;
        }
        return Some(resolved);
    }
    None
}

#[cfg(unix)]
fn program_is_executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn program_is_executable(_: &fs::Metadata) -> bool {
    true
}

fn mark_run_failed(root: &Path, run: &StitchCheckRun, reason: &str) -> Result<(), String> {
    let log_path = root.join(&run.log_path);
    if let Some(parent) = log_path.parent() {
        fs::create_dir_all(parent).map_err(display)?;
    }
    fs::write(&log_path, format!("Patchwork runner error: {reason}\n")).map_err(display)?;
    let _lock = run_lock(root, &run.id)?;
    let mut latest = read_run(root, &run.id)?;
    latest.status = "failed".into();
    latest.completed_at = Some(now_seconds()?);
    latest.worker_pid = None;
    latest.command_pid = None;
    write_run(root, &latest)?;
    cleanup_snapshot(&latest);
    Ok(())
}

fn valid_environment_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && chars.all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
}

fn capture_environment(names: &[String]) -> Vec<(String, std::ffi::OsString)> {
    names
        .iter()
        .filter_map(|name| env::var_os(name).map(|value| (name.clone(), value)))
        .collect()
}

fn command_snapshot(definition: &StitchCheckDefinition) -> (Vec<String>, bool) {
    let values = capture_environment(&definition.inherit_environment)
        .into_iter()
        .filter_map(|(_, value)| value.into_string().ok())
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    let mut redacted = false;
    let command = definition
        .command
        .iter()
        .map(|argument| {
            let mut snapshot = argument.clone();
            for value in &values {
                if snapshot.contains(value) {
                    snapshot = snapshot.replace(value, "[REDACTED]");
                    redacted = true;
                }
            }
            snapshot
        })
        .collect();
    (command, redacted)
}

fn environment_digest(names: &[String]) -> String {
    environment_digest_values(names, &capture_environment(names))
}

fn environment_digest_values(names: &[String], values: &[(String, std::ffi::OsString)]) -> String {
    let mut bytes = Vec::new();
    for name in names {
        bytes.extend_from_slice(&(name.len() as u64).to_le_bytes());
        bytes.extend_from_slice(name.as_bytes());
        if let Some((_, value)) = values.iter().find(|(value_name, _)| value_name == name) {
            bytes.push(1);
            let value = environment_value_bytes(value);
            bytes.extend_from_slice(&(value.len() as u64).to_le_bytes());
            bytes.extend_from_slice(&value);
        } else {
            bytes.push(0);
        }
    }
    swatch_id("check-environment", &bytes)
}

#[cfg(unix)]
fn environment_value_bytes(value: &std::ffi::OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    value.as_bytes().to_vec()
}

#[cfg(windows)]
fn environment_value_bytes(value: &std::ffi::OsStr) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    value.encode_wide().flat_map(u16::to_le_bytes).collect()
}

#[cfg(not(any(unix, windows)))]
fn environment_value_bytes(value: &std::ffi::OsStr) -> Vec<u8> {
    value.to_string_lossy().as_bytes().to_vec()
}

fn run_environment_matches(
    run: &StitchCheckRun,
    definition: &StitchCheckDefinition,
    inherited: &[(String, std::ffi::OsString)],
) -> bool {
    match run.environment_id.as_deref() {
        Some(expected) => {
            environment_digest_values(&definition.inherit_environment, inherited) == expected
        }
        None => definition.inherit_environment.is_empty(),
    }
}

fn materialize_pattern(root: &Path, pattern: &Pattern, destination: &Path) -> Result<(), String> {
    for relative in pattern.keys() {
        let mut parent = Path::new(relative).parent();
        while let Some(path) = parent {
            let ancestor = path.to_string_lossy().replace('\\', "/");
            if pattern.contains_key(&ancestor) {
                return Err(format!(
                    "cannot create check snapshot with a file or symlink above '{relative}'"
                ));
            }
            parent = path.parent();
        }
    }
    for (relative, entry) in pattern {
        validate_repo_path(relative)?;
        let full = destination.join(relative);
        let parent = full.parent().ok_or("check snapshot path has no parent")?;
        fs::create_dir_all(parent).map_err(display)?;
        let bytes = get_swatch(root, &entry.file_id)?;
        if entry.kind == "symlink" {
            validate_link_target(relative, &bytes)?;
            create_symlink(&full, &bytes)?;
        } else if entry.kind == "file" {
            fs::write(&full, bytes).map_err(display)?;
            set_executable(&full, entry.executable)?;
        } else {
            return Err(format!(
                "unsupported check snapshot entry '{}': {relative}",
                entry.kind
            ));
        }
    }
    Ok(())
}

fn validate_link_target(link: &str, target: &[u8]) -> Result<(), String> {
    let target = std::str::from_utf8(target).map_err(|_| {
        format!("check snapshot cannot safely materialize non-UTF-8 symlink '{link}'")
    })?;
    let path = Path::new(target);
    if path.is_absolute() {
        return Err(format!(
            "check snapshot refuses absolute symlink target at '{link}'"
        ));
    }
    let mut depth = Path::new(link).parent().map_or(0, |parent| {
        parent
            .components()
            .filter(|part| matches!(part, std::path::Component::Normal(_)))
            .count()
    });
    for component in path.components() {
        match component {
            std::path::Component::Normal(_) => depth += 1,
            std::path::Component::ParentDir => {
                if depth == 0 {
                    return Err(format!(
                        "check snapshot refuses escaping symlink target at '{link}'"
                    ));
                }
                depth -= 1;
            }
            std::path::Component::CurDir => {}
            std::path::Component::RootDir | std::path::Component::Prefix(_) => {
                return Err(format!(
                    "check snapshot refuses absolute symlink target at '{link}'"
                ));
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn create_symlink(path: &Path, target: &[u8]) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;
    let target = std::ffi::OsStr::from_bytes(target);
    symlink(target, path).map_err(display)
}

#[cfg(not(unix))]
fn create_symlink(path: &Path, target: &[u8]) -> Result<(), String> {
    let target = std::str::from_utf8(target).map_err(display)?;
    std::os::windows::fs::symlink_file(target, path).map_err(display)
}

fn status(root: &Path, args: &[String]) -> Result<(), String> {
    let id = args
        .first()
        .ok_or("stitch check status requires a run ID")?;
    let mut run = read_run(root, id)?;
    run.stale = is_stale(&run).unwrap_or(true);
    print_run(&run, false);
    Ok(())
}

fn show_log(root: &Path, args: &[String]) -> Result<(), String> {
    let id = args.first().ok_or("stitch check log requires a run ID")?;
    let _lock = super::acquire_thread_lock(root, "check-log-prune")?;
    let run = read_run(root, id)?;
    if run.log_pruned_at.is_some() {
        return Err(format!(
            "output for stitch run {id} was pruned; run evidence remains available with stitch check history"
        ));
    }
    let mut stdout = std::io::stdout().lock();
    std::io::copy(
        &mut fs::File::open(root.join(run.log_path)).map_err(display)?,
        &mut stdout,
    )
    .map_err(display)?;
    Ok(())
}

fn prune_logs(root: &Path, args: &[String]) -> Result<(), String> {
    let mut before = None;
    let mut preview = false;
    let mut apply = false;
    let mut expected = None;
    let mut at = 0;
    while at < args.len() {
        match args[at].as_str() {
            "--before" => {
                at += 1;
                let value = args.get(at).ok_or("--before requires Unix seconds")?;
                before = Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| "--before must be Unix seconds")?,
                );
            }
            "--preview" => preview = true,
            "--apply" => apply = true,
            "--expect" => {
                at += 1;
                expected = Some(
                    args.get(at)
                        .ok_or("--expect requires a fingerprint")?
                        .clone(),
                );
            }
            "--json" | "--format=json" => {}
            option => return Err(format!("unknown stitch check log prune option '{option}'")),
        }
        at += 1;
    }
    let before = before.ok_or("stitch check log prune requires --before <unix-seconds>")?;
    if preview == apply {
        return Err("stitch check log prune requires exactly one of --preview or --apply".into());
    }
    if preview && expected.is_some() {
        return Err("stitch check log prune --preview does not accept --expect".into());
    }
    if apply && expected.is_none() {
        return Err(
            "stitch check log prune --apply requires --expect <fingerprint> from a preview".into(),
        );
    }

    let _swatch_bundle_lifecycle = super::acquire_thread_lock(root, "swatch-bundle-lifecycle")?;
    let _lock = super::acquire_thread_lock(root, "check-log-prune")?;
    let candidates = check_log_candidates(root, before)?;
    let fingerprint = check_log_prune_fingerprint(before, &candidates)?;
    let total_bytes = candidates
        .iter()
        .try_fold(0u64, |total, candidate| total.checked_add(candidate.bytes))
        .ok_or("stitch check log prune byte count overflow")?;
    if preview {
        print_check_log_prune(
            wants_json(args),
            true,
            before,
            &candidates,
            total_bytes,
            &fingerprint,
            None,
        );
        return Ok(());
    }
    let expected = expected.as_deref().unwrap();
    if fingerprint != expected {
        return Err(
            "stitch run logs changed since preview; run stitch check log prune --preview again"
                .into(),
        );
    }
    if candidates.is_empty() {
        print_check_log_prune(
            wants_json(args),
            false,
            before,
            &candidates,
            0,
            &fingerprint,
            None,
        );
        return Ok(());
    }
    let pruned_at = now_seconds()?;
    let run_ids = candidates
        .iter()
        .map(|candidate| candidate.run_id.clone())
        .collect::<Vec<_>>();
    let mut event = serde_json::json!({
        "schema_version": 1,
        "operation": "check-log-prune",
        "before": before,
        "run_ids": run_ids,
        "bytes_reclaimed": total_bytes,
        "fingerprint": fingerprint,
        "timestamp": pruned_at,
    });
    super::add_workloom_identity(root, &mut event)?;
    let seam_id = super::seam_event_id(&event)?;
    let pending = PendingStitchLogPrune {
        candidates: candidates.clone(),
        pruned_at,
        event,
    };
    atomic_write(
        &root.join("stitch-checks/pending-stitch-log-prune.json"),
        &serde_json::to_vec_pretty(&pending).map_err(display)?,
    )?;
    recover_log_prune_locked(root)?;
    print_check_log_prune(
        wants_json(args),
        false,
        before,
        &candidates,
        total_bytes,
        &fingerprint,
        Some(&seam_id),
    );
    Ok(())
}

fn check_log_candidates(root: &Path, before: u64) -> Result<Vec<StitchLogCandidate>, String> {
    let directory = root.join("stitch-runs");
    let mut candidates = Vec::new();
    for entry in fs::read_dir(&directory).map_err(display)? {
        let entry = entry.map_err(display)?;
        if !entry.file_type().map_err(display)?.is_file()
            || entry
                .path()
                .extension()
                .and_then(|extension| extension.to_str())
                != Some("json")
        {
            continue;
        }
        let run: StitchCheckRun =
            serde_json::from_slice(&fs::read(entry.path()).map_err(display)?).map_err(display)?;
        if run.id.len() != 64
            || !run.id.bytes().all(|byte| byte.is_ascii_hexdigit())
            || entry.file_name().to_string_lossy() != format!("{}.json", run.id)
        {
            return Err("stitch check log retention found invalid run metadata".into());
        }
        if !matches!(
            run.status.as_str(),
            "passed" | "failed" | "cancelled" | "timed-out" | "skipped" | "interrupted"
        ) || run.log_pruned_at.is_some()
        {
            continue;
        }
        let Some(completed_at) = run.completed_at else {
            continue;
        };
        if completed_at > before {
            continue;
        }
        let expected_path = format!("stitch-runs/{}.log", run.id);
        if run.log_path != expected_path {
            return Err(format!(
                "stitch run {} has an invalid log path; refusing retention cleanup",
                run.id
            ));
        }
        let log_path = root.join(&run.log_path);
        let metadata = fs::symlink_metadata(&log_path).map_err(display)?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(format!(
                "check output for run {} is not a regular file",
                run.id
            ));
        }
        let digest = digest_check_log(&log_path)?;
        candidates.push(StitchLogCandidate {
            run_id: run.id,
            check_name: run.check_name,
            status: run.status,
            completed_at,
            bytes: metadata.len(),
            digest,
        });
    }
    candidates.sort_by(|left, right| left.run_id.cmp(&right.run_id));
    Ok(candidates)
}

fn digest_check_log(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(display)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(display)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn check_log_prune_fingerprint(
    before: u64,
    candidates: &[StitchLogCandidate],
) -> Result<String, String> {
    let bytes = serde_json::to_vec(&serde_json::json!({
        "schema_version": 1,
        "before": before,
        "candidates": candidates,
    }))
    .map_err(display)?;
    Ok(swatch_id("check-log-prune-plan", &bytes))
}

fn print_check_log_prune(
    json: bool,
    preview: bool,
    before: u64,
    candidates: &[StitchLogCandidate],
    total_bytes: u64,
    fingerprint: &str,
    seam_id: Option<&str>,
) {
    let runs = candidates
        .iter()
        .map(|candidate| {
            serde_json::json!({
                "stitch_run_id": candidate.run_id,
                "stitch_check_name": candidate.check_name,
                "status": candidate.status,
                "completed_at": candidate.completed_at,
                "bytes": candidate.bytes,
            })
        })
        .collect::<Vec<_>>();
    if json {
        println!(
            "{}",
            serde_json::json!({
                "schema_version": 1,
                "seam_kind": "check-log-prune",
                "preview": preview,
                "before": before,
                "run_count": candidates.len(),
                "bytes_reclaimed": total_bytes,
                "runs": runs,
                "fingerprint": fingerprint,
                "seam_id": seam_id,
            })
        );
    } else if preview {
        println!(
            "Check log prune preview: {} run logs, {total_bytes} bytes; apply with --expect {fingerprint}",
            candidates.len()
        );
    } else {
        println!(
            "Pruned {} stitch run logs ({total_bytes} bytes){}",
            candidates.len(),
            seam_id.map(|id| format!("; seam {id}")).unwrap_or_default()
        );
    }
}

pub(super) fn recover_log_prune(root: &Path) -> Result<bool, String> {
    let path = root.join("stitch-checks/pending-stitch-log-prune.json");
    if !path.exists() {
        return Ok(false);
    }
    let _lock = super::acquire_thread_lock(root, "check-log-prune")?;
    recover_log_prune_locked(root)
}

fn recover_log_prune_locked(root: &Path) -> Result<bool, String> {
    let journal_path = root.join("stitch-checks/pending-stitch-log-prune.json");
    if !journal_path.exists() {
        return Ok(false);
    }
    let pending: PendingStitchLogPrune =
        serde_json::from_slice(&fs::read(&journal_path).map_err(display)?).map_err(display)?;
    for candidate in &pending.candidates {
        let id = &candidate.run_id;
        if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("stitch check log retention journal contains an invalid run ID".into());
        }
        let mut run = read_run(root, id)?;
        if run.log_path != format!("stitch-runs/{id}.log") {
            return Err(format!("stitch run {id} has an invalid log path"));
        }
        let log_path = root.join(&run.log_path);
        let pending_path = root.join(format!("stitch-runs/{id}.log-prune-pending"));
        if log_path.exists() && pending_path.exists() {
            return Err(format!(
                "stitch check log recovery found duplicate payloads for run {id}"
            ));
        }
        if log_path.exists() {
            let metadata = fs::symlink_metadata(&log_path).map_err(display)?;
            if !metadata.is_file() || metadata.file_type().is_symlink() {
                return Err(format!("check output for run {id} is not a regular file"));
            }
            if metadata.len() != candidate.bytes || digest_check_log(&log_path)? != candidate.digest
            {
                return Err(format!(
                    "check output changed during retention cleanup for run {id}"
                ));
            }
            fs::rename(&log_path, &pending_path).map_err(display)?;
            super::sync_directory(&root.join("stitch-runs"))?;
            super::crashpoint("check-log-prune-moved");
        } else if !pending_path.exists() && run.log_pruned_at != Some(pending.pruned_at) {
            return Err(format!(
                "stitch check log recovery cannot find payload for run {id}"
            ));
        }
        if pending_path.exists() {
            let metadata = fs::symlink_metadata(&pending_path).map_err(display)?;
            if !metadata.is_file()
                || metadata.file_type().is_symlink()
                || metadata.len() != candidate.bytes
                || digest_check_log(&pending_path)? != candidate.digest
            {
                return Err(format!(
                    "stitch check log recovery found changed payload for run {id}"
                ));
            }
        }
        if run.log_pruned_at.is_some_and(|at| at != pending.pruned_at) {
            return Err(format!(
                "stitch check log recovery found conflicting retention state for run {id}"
            ));
        }
        run.log_pruned_at = Some(pending.pruned_at);
        write_run(root, &run)?;
        super::crashpoint("check-log-prune-marked");
        if pending_path.exists() {
            fs::remove_file(&pending_path).map_err(display)?;
            super::sync_directory(&root.join("stitch-runs"))?;
        }
        super::crashpoint("check-log-prune-removed");
    }
    super::write_seam_event(root, &pending.event)?;
    super::crashpoint("check-log-prune-event");
    fs::remove_file(&journal_path).map_err(display)?;
    super::sync_directory(&root.join("stitch-checks"))?;
    Ok(true)
}

fn history(root: &Path, args: &[String]) -> Result<(), String> {
    fs::create_dir_all(root.join("stitch-runs")).map_err(display)?;
    let mut runs = Vec::new();
    for entry in fs::read_dir(root.join("stitch-runs")).map_err(display)? {
        let entry = entry.map_err(display)?;
        if entry.path().extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let mut run: StitchCheckRun =
            serde_json::from_slice(&fs::read(entry.path()).map_err(display)?).map_err(display)?;
        run.stale = is_stale(&run).unwrap_or(true);
        runs.push(run);
    }
    runs.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    if wants_json(args) {
        let runs = runs
            .iter()
            .map(|run| {
                let mut value = serde_json::to_value(run).map_err(display)?;
                value["log_available"] = serde_json::json!(run.log_pruned_at.is_none());
                Ok(value)
            })
            .collect::<Result<Vec<_>, String>>()?;
        println!("{}", serde_json::json!({"schema_version":1,"runs":runs}));
    } else if runs.is_empty() {
        println!("No stitch runs");
    } else {
        for run in runs {
            println!(
                "{} {} {} [{}]",
                run.id, run.check_name, run.status, run.mode
            );
        }
    }
    Ok(())
}

fn is_stale(run: &StitchCheckRun) -> Result<bool, String> {
    let workloom_root = repo(Path::new(&run.workloom_path))?;
    let definition = read_definition(&workloom_root, &run.check_name)?;
    if definition.definition_id != run.definition_id {
        return Ok(true);
    }
    let (pattern, _) = capture_loom(&workloom_root)?;
    let current_pattern = pattern_swatch_id(&pattern)?;
    let expected_revision = run.revision.as_ref().or(run.input_revision.as_ref());
    Ok(current_pattern != run.input_pattern_id
        || loom_revision(&workloom_root)?.as_ref() != expected_revision)
}

fn read_definition(root: &Path, name: &str) -> Result<StitchCheckDefinition, String> {
    validate_thread_name(name)?;
    let mut definition: StitchCheckDefinition =
        serde_json::from_slice(&fs::read(definition_path(root, name)).map_err(display)?)
            .map_err(display)?;
    let expected = definition.definition_id.clone();
    definition.definition_id.clear();
    let actual = swatch_id(
        "check-definition",
        &stitch_check_definition_identity_bytes(&definition)?,
    );
    if actual != expected {
        return Err(format!(
            "check '{name}' definition identity does not match its contents"
        ));
    }
    definition.definition_id = expected;
    Ok(definition)
}

fn read_definitions(root: &Path) -> Result<Vec<StitchCheckDefinition>, String> {
    fs::create_dir_all(root.join("stitch-checks")).map_err(display)?;
    let mut definitions = Vec::new();
    for entry in fs::read_dir(root.join("stitch-checks")).map_err(display)? {
        let entry = entry.map_err(display)?;
        if entry.file_type().map_err(display)?.is_file() {
            let name = entry
                .path()
                .file_stem()
                .and_then(|value| value.to_str())
                .ok_or("invalid check definition filename")?
                .to_owned();
            definitions.push(read_definition(root, &name)?);
        }
    }
    Ok(definitions)
}

fn ensure_trusted(root: &Path, definition: &StitchCheckDefinition) -> Result<(), String> {
    if is_trusted(root, &definition.name, &definition.definition_id)? {
        Ok(())
    } else {
        Err(format!(
            "stitch check '{}' is not trusted; inspect its executable, then run 'patchwork stitch check trust {}'",
            definition.name, definition.name
        ))
    }
}

fn is_trusted(root: &Path, name: &str, definition_id: &str) -> Result<bool, String> {
    let path = trust_path(root, name);
    if !path.exists() {
        return Ok(false);
    }
    Ok(fs::read_to_string(path).map_err(display)?.trim() == definition_id)
}

fn definition_path(root: &Path, name: &str) -> PathBuf {
    root.join("stitch-checks").join(format!("{name}.json"))
}

fn trust_path(root: &Path, name: &str) -> PathBuf {
    root.join("loom-policy")
        .join("trusted-stitch-checks")
        .join(name)
}

fn run_path(root: &Path, id: &str) -> PathBuf {
    root.join("stitch-runs").join(format!("{id}.json"))
}

fn read_run(root: &Path, id: &str) -> Result<StitchCheckRun, String> {
    if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("invalid stitch run ID: {id}"));
    }
    serde_json::from_slice(&fs::read(run_path(root, id)).map_err(display)?).map_err(display)
}

fn write_run(root: &Path, run: &StitchCheckRun) -> Result<(), String> {
    atomic_write(
        &run_path(root, &run.id),
        &serde_json::to_vec_pretty(run).map_err(display)?,
    )
}

fn print_run(run: &StitchCheckRun, advisory: bool) {
    println!(
        "{}",
        serde_json::json!({
            "schema_version": 1,
            "stitch_run_id": run.id,
            "stitch_check_name": run.check_name,
            "task_id": run.task_id,
            "actor_id": run.actor_id,
            "capability_grant_id": run.capability_grant_id,
            "api_request_id": run.api_request_id,
            "mode": run.mode,
            "status": run.status,
            "cpu_limit_seconds": run.cpu_limit_seconds,
            "memory_limit_mib": run.memory_limit_mib,
            "cpu_limit_hit": run.cpu_limit_hit,
            "memory_limit_hit": run.memory_limit_hit,
            "peak_check_tree_rss_mib": run.peak_check_tree_rss_mib,
            "peak_stitch_fanout_rss_mib": run.peak_stitch_fanout_rss_mib,
            "command": run.command,
            "command_redacted": run.command_redacted,
            "program_swatch_id": run.program_swatch_id,
            "stitch_check_id": run.definition_id,
            "input_revision": run.input_revision,
            "revision": run.revision,
            "input_pattern_id": run.input_pattern_id,
            "retry_stitch_run_id": run.retry_of,
            "stale": run.stale,
            "log": run.log_path,
            "log_available": run.log_pruned_at.is_none(),
            "log_pruned_at": run.log_pruned_at,
            "log_truncated": run.log_truncated,
            "environment_id": run.environment_id,
            "advisory": advisory,
        })
    );
}

fn wants_json(args: &[String]) -> bool {
    args.iter()
        .any(|arg| arg == "--json" || arg == "--format=json")
}

fn option_value<'a>(args: &'a [String], option: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|pair| pair[0] == option)
        .map(|pair| pair[1].as_str())
}

fn bool_is_false(value: &bool) -> bool {
    !value
}

fn stitch_check_definition_identity_bytes(
    definition: &StitchCheckDefinition,
) -> Result<Vec<u8>, String> {
    let encoded = serde_json::to_vec(definition).map_err(display)?;
    Ok(legacy_identity_bytes(
        &encoded,
        &[("stitch_check_id", "definition_id")],
    ))
}

fn legacy_identity_bytes(encoded: &[u8], names: &[(&str, &str)]) -> Vec<u8> {
    let mut result = encoded.to_vec();
    for (native, legacy) in names {
        let native = format!("\"{native}\"").into_bytes();
        let legacy = format!("\"{legacy}\"").into_bytes();
        let mut rewritten = Vec::with_capacity(result.len());
        let mut remaining = result.as_slice();
        while let Some(offset) = remaining
            .windows(native.len())
            .position(|window| window == native)
        {
            rewritten.extend_from_slice(&remaining[..offset]);
            rewritten.extend_from_slice(&legacy);
            remaining = &remaining[offset + native.len()..];
        }
        rewritten.extend_from_slice(remaining);
        result = rewritten;
    }
    result
}

fn now_seconds() -> Result<u64, String> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(display)?
        .as_secs())
}

#[cfg(test)]
mod redaction_tests {
    use super::*;

    #[test]
    fn persisted_check_and_workflow_records_use_patchwork_names() {
        let definition = StitchCheckDefinition {
            schema_version: 1,
            name: "unit".into(),
            command: vec!["true".into()],
            mode: "blocking".into(),
            trigger: "manual".into(),
            timeout_seconds: 1,
            cpu_limit_seconds: None,
            memory_limit_mib: None,
            inherit_environment: Vec::new(),
            secret_environment: Vec::new(),
            definition_id: "definition-id".into(),
        };
        let workflow = WeaveWorkflowDefinition {
            schema_version: 1,
            name: "sample".into(),
            steps: vec![WeaveWorkflowStep {
                name: "unit".into(),
                check: "unit".into(),
                depends_on: Vec::new(),
            }],
            workflow_id: "workflow-id".into(),
        };
        let stitch = WeaveWorkflowStitch {
            schema_version: 1,
            stitch_id: "stitch-id".into(),
            event: "before-record".into(),
            workflow_name: "sample".into(),
            workflow_id: "workflow-id".into(),
            mode: "blocking".into(),
        };
        let stitch_run = StitchCheckRun {
            schema_version: 1,
            id: "run-id".into(),
            check_name: "unit".into(),
            definition_id: "definition-id".into(),
            task_id: None,
            actor_id: None,
            capability_grant_id: None,
            api_request_id: None,
            mode: "blocking".into(),
            status: "passed".into(),
            cpu_limit_seconds: None,
            memory_limit_mib: None,
            cpu_limit_hit: false,
            memory_limit_hit: false,
            peak_check_tree_rss_mib: None,
            peak_stitch_fanout_rss_mib: None,
            input_revision: None,
            revision: None,
            input_pattern_id: "pattern-id".into(),
            workloom_path: "workloom".into(),
            snapshot_path: "snapshot".into(),
            log_path: "log".into(),
            created_at: 0,
            started_at: None,
            completed_at: None,
            log_pruned_at: None,
            exit_code: Some(0),
            stale: false,
            command_pid: None,
            worker_pid: None,
            retry_of: None,
            log_truncated: false,
            environment_id: None,
            program_swatch_id: None,
            program_identity_captured: false,
            command_redacted: false,
            workflow_run_id: None,
            workflow_step: None,
            command: vec!["true".into()],
        };
        let workflow_run = WeaveWorkflowRun {
            schema_version: 1,
            id: "workflow-run-id".into(),
            workflow_name: "sample".into(),
            workflow_id: "workflow-id".into(),
            trigger_event: None,
            mode: "blocking".into(),
            failure: None,
            input_pattern_id: "pattern-id".into(),
            input_revision: None,
            parent_revision: None,
            parent_binding_version: 1,
            status: "passed".into(),
            steps: [(
                "unit".into(),
                WeaveWorkflowStepRun {
                    check_name: "unit".into(),
                    status: "passed".into(),
                    stitch_run_id: Some("run-id".into()),
                },
            )]
            .into_iter()
            .collect(),
            created_at: 0,
            started_at: None,
            completed_at: None,
        };
        let pending_policy = PendingStitchPolicyChange {
            operation: "check-define".into(),
            name: "unit".into(),
            definition: Some(definition.clone()),
            workflow: Some(workflow.clone()),
            workflow_stitch: Some(stitch.clone()),
            trusted: Some(true),
            timestamp: 0,
            event: serde_json::Value::Null,
        };
        let records = [
            serde_json::to_value(definition).unwrap(),
            serde_json::to_value(stitch_run).unwrap(),
            serde_json::to_value(workflow).unwrap(),
            serde_json::to_value(stitch).unwrap(),
            serde_json::to_value(pending_policy).unwrap(),
            serde_json::to_value(workflow_run).unwrap(),
        ];
        assert!(records[0].get("stitch_check_id").is_some());
        assert!(records[0].get("definition_id").is_none());
        assert!(records[1].get("stitch_run_id").is_some());
        assert!(records[1].get("stitch_check_id").is_some());
        assert!(records[2].get("weave_workflow_id").is_some());
        assert!(records[3].get("weave_workflow_id").is_some());
        assert!(records[5].get("weave_run_id").is_some());
        assert!(records[5]["steps"]["unit"].get("stitch_run_id").is_some());
        let reserved = [
            "branch",
            "branches",
            "commit",
            "commits",
            "worktree",
            "worktrees",
            "checkout",
            "merge",
            "rebase",
            "stash",
            "ref",
            "refs",
            "head",
            "heads",
            "tree",
            "trees",
            "blob",
            "blobs",
            "object",
            "objects",
            "index",
            "indexes",
            "tag",
            "tags",
            "clone",
            "clones",
            "fetch",
            "fetches",
            "pull",
            "pulls",
            "push",
            "pushes",
            "reset",
            "resets",
            "cherry-pick",
            "fast-forward",
        ];
        for record in records {
            for field in record.as_object().unwrap().keys() {
                let tokens = field
                    .split(|character: char| !character.is_ascii_alphanumeric())
                    .map(str::to_ascii_lowercase)
                    .collect::<Vec<_>>();
                assert!(
                    !reserved.iter().any(|term| {
                        if term.contains('-') {
                            tokens
                                .windows(2)
                                .any(|pair| format!("{}-{}", pair[0], pair[1]) == *term)
                        } else {
                            tokens.iter().any(|token| token == term)
                        }
                    }),
                    "Git-derived native persisted field: {field}"
                );
            }
        }
    }

    #[test]
    fn legacy_definitions_keep_their_identity_bytes() {
        let legacy = r#"{"schema_version":1,"name":"unit","command":["true"],"mode":"blocking","trigger":"manual","timeout_seconds":300,"inherit_environment":[],"definition_id":"legacy"}"#;
        let definition: StitchCheckDefinition = serde_json::from_str(legacy).unwrap();
        let encoded = serde_json::to_string(&definition).unwrap();
        assert!(encoded.contains("\"stitch_check_id\":\"legacy\""));
        assert_eq!(
            stitch_check_definition_identity_bytes(&definition).unwrap(),
            legacy.as_bytes()
        );
    }

    #[test]
    fn check_program_swatch_changes_when_executable_bytes_change() {
        let directory = tempfile::tempdir().unwrap();
        let program_path = directory.path().join("sample-tool");
        fs::write(&program_path, b"first executable contents").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&program_path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let program = program_path.to_str().unwrap();

        let first_swatch = check_program_identity(program).unwrap();
        fs::write(&program_path, b"updated executable contents").unwrap();
        let second_swatch = check_program_identity(program).unwrap();

        assert!(first_swatch.is_some());
        assert_ne!(first_swatch, second_swatch);
    }

    #[test]
    fn redacts_values_split_across_reader_chunks() {
        let mut redactor = StreamingRedactor::new(vec![b"secret-value".to_vec()]);
        let mut output = redactor.push(b"prefix secret-");
        output.extend(redactor.push(b"value suffix"));
        output.extend(redactor.finish());
        assert_eq!(output, b"prefix [REDACTED] suffix");
    }

    #[test]
    fn redacts_secret_at_the_end_of_a_chunk() {
        let mut redactor = StreamingRedactor::new(vec![b"secret-value".to_vec()]);
        let mut first = redactor.push(b"x".repeat(16 * 1024 - 6).as_slice());
        first.extend(redactor.push(b"secret-value"));
        first.extend(redactor.finish());
        assert_eq!(first.len(), 16 * 1024 - 6 + b"[REDACTED]".len());
        assert!(!first
            .windows(b"secret-value".len())
            .any(|window| window == b"secret-value"));
        assert!(first.ends_with(b"[REDACTED]"));
    }
}

#[cfg(test)]
mod ci_cd_guard_tests {
    use super::{CiCdCheck, CiCdGuard, StitchCheckDefinition};
    use std::collections::BTreeMap;

    fn fixture() -> (CiCdGuard, StitchCheckDefinition) {
        let definition = StitchCheckDefinition {
            schema_version: 1,
            name: "smoke".into(),
            command: vec!["/bin/true".into()],
            mode: "blocking".into(),
            trigger: "before-record".into(),
            timeout_seconds: 30,
            cpu_limit_seconds: None,
            memory_limit_mib: None,
            inherit_environment: vec![],
            secret_environment: vec![],
            definition_id: "definition".into(),
        };
        let candidate = super::pattern_swatch_id(&BTreeMap::new()).unwrap();
        let guard = CiCdGuard {
            event: "before-record".into(),
            parent_revision: None,
            candidate_pattern_id: Some(candidate),
            target: "weft".into(),
            source_revision: None,
            protected_paths: vec![],
            inspect_only: false,
            checks: BTreeMap::from([(
                "smoke".into(),
                CiCdCheck {
                    definition_id: "definition".into(),
                    command: vec!["/bin/true".into()],
                    timeout_seconds: 30,
                    max_age_seconds: Some(60),
                },
            )]),
        };
        (guard, definition)
    }

    #[test]
    fn ci_cd_guard_rejects_changed_bindings_and_subjects() {
        let (guard, definition) = fixture();
        let candidate = BTreeMap::new();
        let definitions = vec![definition.clone()];
        assert!(guard
            .validate_candidate(
                &definitions,
                &candidate,
                &None,
                "before-record",
                "weft",
                None
            )
            .is_ok());
        assert!(guard
            .validate_candidate(&[], &candidate, &None, "before-record", "weft", None)
            .is_err());
        assert!(guard
            .validate_candidate(
                &definitions,
                &candidate,
                &Some("other".into()),
                "before-record",
                "weft",
                None
            )
            .is_err());
        assert!(guard
            .validate_candidate(
                &definitions,
                &candidate,
                &None,
                "before-record",
                "other",
                None
            )
            .is_err());
        assert!(guard
            .validate_candidate(
                &definitions,
                &candidate,
                &None,
                "before-record",
                "weft",
                Some("other")
            )
            .is_err());
        let mut changed = definition;
        changed.command.push("changed".into());
        assert!(guard
            .validate_candidate(&[changed], &candidate, &None, "before-record", "weft", None)
            .is_err());
        let mut inspect = guard;
        inspect.inspect_only = true;
        assert!(inspect
            .validate_candidate(
                &definitions,
                &candidate,
                &None,
                "before-record",
                "weft",
                None
            )
            .unwrap_err()
            .starts_with("CI_CD_CANDIDATE_PATTERN_ID="));
        assert!(inspect
            .validate_operation("record", &["-m".into(), "test".into()])
            .is_err());
    }
}
