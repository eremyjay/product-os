use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct ProtectedThreadPolicy {
    schema_version: u32,
    pub(super) thread_name: String,
    #[serde(rename = "required_weave_workflows")]
    pub(super) required_weave_workflows: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct PendingThreadPolicy {
    thread_name: String,
    policy: Option<ProtectedThreadPolicy>,
    event: serde_json::Value,
}

fn policy_path(root: &Path, thread: &str) -> std::path::PathBuf {
    root.join("loom-policy")
        .join("protected-threads")
        .join(format!("{thread}.json"))
}

pub(super) fn run_required_workflows(
    root: &Path,
    thread: &str,
    pattern: &super::Pattern,
    parent_revision: Option<String>,
) -> Result<Vec<String>, String> {
    // Callers hold this thread's lock across publication, so the global policy
    // lock protects only the short policy read. Workflows for independent
    // threads remain free to execute concurrently.
    let policy = {
        let _policy_lock = super::acquire_thread_lock(root, "protected-thread-policy")?;
        read(root, thread)?
    };
    let Some(policy) = policy else {
        return Ok(Vec::new());
    };
    let mut run_ids = Vec::new();
    for workflow in policy.required_weave_workflows {
        run_ids.extend(super::stitch_checks::run_required_workflow(
            root,
            &workflow,
            thread,
            pattern,
            parent_revision.clone(),
        )?);
    }
    Ok(run_ids)
}

pub(super) fn read(root: &Path, thread: &str) -> Result<Option<ProtectedThreadPolicy>, String> {
    let path = policy_path(root, thread);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(super::display(error)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(format!(
            "protected thread policy for '{thread}' is not a regular file"
        ));
    }
    match fs::read(path) {
        Ok(bytes) => {
            let policy: ProtectedThreadPolicy =
                serde_json::from_slice(&bytes).map_err(super::display)?;
            if policy.schema_version != 1 || policy.thread_name != thread {
                return Err(format!("protected thread policy for '{thread}' is invalid"));
            }
            let mut workflows = std::collections::BTreeSet::new();
            for workflow in &policy.required_weave_workflows {
                super::validate_thread_name(workflow).map_err(|_| {
                    format!(
                        "protected thread policy for '{thread}' has an invalid weave workflow name"
                    )
                })?;
                if !workflows.insert(workflow) {
                    return Err(format!(
                        "protected thread policy for '{thread}' repeats weave workflow '{workflow}'"
                    ));
                }
            }
            if workflows.is_empty() {
                return Err(format!(
                    "protected thread policy for '{thread}' has no required weave workflows"
                ));
            }
            Ok(Some(policy))
        }
        Err(error) => Err(super::display(error)),
    }
}

pub(super) fn thread_protection_fingerprint(
    policy: Option<&ProtectedThreadPolicy>,
) -> Result<String, String> {
    let Some(policy) = policy else {
        return Ok("none".into());
    };
    let mut digest = Sha256::new();
    digest.update(b"patchwork-thread-protection\0v1\0");
    digest.update(serde_json::to_vec(policy).map_err(super::display)?);
    Ok(super::hex(&digest.finalize()))
}

pub(super) fn command(root: &Path, args: &[String], protect: bool) -> Result<(), String> {
    let thread = args.first().ok_or(if protect {
        "thread protect requires a thread name"
    } else {
        "thread unprotect requires a thread name"
    })?;
    super::validate_thread_name(thread)?;
    if !root.join("threads").join(thread).is_file() {
        return Err(format!("unknown thread '{thread}'"));
    }
    let _thread_lock = super::acquire_thread_lock(root, thread)?;
    let _policy_lock = super::acquire_thread_lock(root, "protected-thread-policy")?;
    let mut required_workflows = Vec::new();
    let mut expected_thread_protection_fingerprint = None;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--require-weave-workflow" if protect => {
                let workflow = args
                    .get(index + 1)
                    .filter(|value| !value.starts_with("--"))
                    .ok_or("thread protect --require-weave-workflow requires a workflow name")?;
                super::validate_thread_name(workflow)?;
                super::stitch_checks::validate_required_workflow(root, workflow)?;
                if required_workflows.iter().any(|name| name == workflow) {
                    return Err(format!("required workflow '{workflow}' was listed twice"));
                }
                required_workflows.push(workflow.clone());
                index += 2;
            }
            "--expect-thread-protection-fingerprint" => {
                if expected_thread_protection_fingerprint.is_some() {
                    return Err(
                        "thread protection accepts only one --expect-thread-protection-fingerprint value"
                            .into(),
                    );
                }
                expected_thread_protection_fingerprint = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with("--"))
                        .ok_or("--expect-thread-protection-fingerprint requires a fingerprint or 'none'")?
                        .clone(),
                );
                index += 2;
            }
            option => {
                return Err(format!(
                    "unknown thread {} option '{option}'",
                    if protect { "protect" } else { "unprotect" }
                ));
            }
        }
    }
    let current_policy = read(root, thread)?;
    let current_fingerprint = thread_protection_fingerprint(current_policy.as_ref())?;
    if let Some(expected) = expected_thread_protection_fingerprint.as_deref() {
        if expected != current_fingerprint {
            return Err(format!(
                "thread protection changed since it was observed (expected {expected}, found {current_fingerprint})"
            ));
        }
    }
    if protect && required_workflows.is_empty() {
        return Err("thread protect requires at least one --require-weave-workflow".into());
    }
    required_workflows.sort();
    let policy = protect.then_some(ProtectedThreadPolicy {
        schema_version: 1,
        thread_name: thread.clone(),
        required_weave_workflows: required_workflows.clone(),
    });
    let next_fingerprint = thread_protection_fingerprint(policy.as_ref())?;
    let mut event = serde_json::json!({
        "schema_version": 1,
        "seam_kind": if protect { "thread-protect" } else { "thread-unprotect" },
        "protected_thread": thread,
        "required_weave_workflows": required_workflows,
        "prior_thread_protection_fingerprint": current_fingerprint,
        "thread_protection_fingerprint": next_fingerprint,
        "timestamp": super::unix_time()?,
    });
    super::add_workloom_identity(root, &mut event)?;
    let pending = PendingThreadPolicy {
        thread_name: thread.clone(),
        policy,
        event,
    };
    let journal = root.join("loom-policy").join("pending-thread-policy.json");
    super::atomic_write(
        &journal,
        &serde_json::to_vec(&pending).map_err(super::display)?,
    )?;
    super::crashpoint("thread-policy-intent");
    complete(root, &pending)?;
    if protect {
        println!(
            "Protected thread {thread} with required weave workflows: {}",
            required_workflows.join(", ")
        );
    } else {
        println!("Removed protection from thread {thread}");
    }
    Ok(())
}

pub(super) fn recover(root: &Path) -> Result<bool, String> {
    let _policy_lock = super::acquire_thread_lock(root, "protected-thread-policy")?;
    let journal = root.join("loom-policy").join("pending-thread-policy.json");
    if !journal.exists() {
        return Ok(false);
    }
    let pending: PendingThreadPolicy =
        serde_json::from_slice(&fs::read(&journal).map_err(super::display)?)
            .map_err(super::display)?;
    complete(root, &pending)?;
    Ok(true)
}

fn complete(root: &Path, pending: &PendingThreadPolicy) -> Result<(), String> {
    super::validate_thread_name(&pending.thread_name)?;
    let directory = root.join("loom-policy").join("protected-threads");
    fs::create_dir_all(&directory).map_err(super::display)?;
    let path = policy_path(root, &pending.thread_name);
    if let Some(policy) = &pending.policy {
        if policy.schema_version != 1 || policy.thread_name != pending.thread_name {
            return Err("thread policy journal contains an invalid policy".into());
        }
        super::atomic_write(
            &path,
            &serde_json::to_vec_pretty(policy).map_err(super::display)?,
        )?;
    } else if path.exists() {
        fs::remove_file(&path).map_err(super::display)?;
        super::sync_directory(&directory)?;
    }
    super::crashpoint("thread-policy-state");
    super::write_seam_event(root, &pending.event)?;
    super::crashpoint("thread-policy-event");
    let journal = root.join("loom-policy").join("pending-thread-policy.json");
    if journal.exists() {
        fs::remove_file(&journal).map_err(super::display)?;
        super::sync_directory(
            journal
                .parent()
                .ok_or("thread policy journal has no parent")?,
        )?;
    }
    super::crashpoint("thread-policy-cleanup");
    Ok(())
}
