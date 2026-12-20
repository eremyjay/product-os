use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{fs, io::Read, path::Path};

#[derive(Serialize, Deserialize)]
pub(super) struct Grant {
    schema_version: u32,
    pub(super) id: String,
    token_digest: String,
    pub(super) workloom_id: String,
    workloom: String,
    pub(super) actor_id: String,
    role: String,
    all_paths: bool,
    pub(super) path_prefixes: Vec<String>,
    pub(super) actions: Vec<String>,
    created_at: u64,
}

pub(super) struct Authorization {
    pub(super) grant_id: String,
    pub(super) actor_id: String,
    pub(super) workloom_id: String,
    pub(super) path_prefixes: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize)]
struct PendingCapabilityRevocation {
    grant_id: String,
    event: serde_json::Value,
}

#[derive(Serialize, Deserialize)]
struct PendingCapabilityIssue {
    grant: Grant,
    event: serde_json::Value,
}

pub(super) fn command(cwd: &Path, args: &[String]) -> Result<(), String> {
    let source_root = super::repo(cwd)?;
    let root = super::workloom_control_root(&source_root)?;
    recover_pending_changes(&root)?;
    match args.first().map(String::as_str) {
        Some("issue") => issue(cwd, &args[1..]),
        Some("list") => list(cwd, &args[1..]),
        Some("revoke") => revoke(cwd, &args[1..]),
        _ => Err("capability requires issue, list, or revoke".into()),
    }
}

fn issue(cwd: &Path, args: &[String]) -> Result<(), String> {
    let mut workloom_name = None;
    let mut actor_id = None;
    let mut role = None;
    let mut path_prefixes = Vec::new();
    let mut all_paths = false;
    let mut json_output = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--workloom" | "--actor-id" | "--role" | "--path" => {
                let value = args
                    .get(index + 1)
                    .filter(|value| !value.starts_with("--"))
                    .ok_or_else(|| format!("{} requires a value", args[index]))?;
                match args[index].as_str() {
                    "--workloom" => workloom_name = Some(value.clone()),
                    "--actor-id" => actor_id = Some(value.clone()),
                    "--role" => role = Some(value.clone()),
                    "--path" => path_prefixes.push(normalize_prefix(value)?),
                    _ => unreachable!(),
                }
                index += 2;
            }
            "--all-paths" => {
                all_paths = true;
                index += 1;
            }
            "--json" => {
                json_output = true;
                index += 1;
            }
            flag => return Err(format!("unknown capability issue option '{flag}'")),
        }
    }
    if all_paths != path_prefixes.is_empty() {
        return Err("choose either --all-paths or one or more --path prefixes".into());
    }
    let workloom_name = workloom_name.ok_or("capability issue requires --workloom")?;
    let actor_id = actor_id.ok_or("capability issue requires --actor-id")?;
    if actor_id.is_empty()
        || actor_id.len() > 128
        || !actor_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err("actor ID must contain 1 to 128 ASCII letters, digits, '.', '_' or '-'".into());
    }
    let role = role.ok_or("capability issue requires --role reader|contributor|maintainer")?;
    let mut actions =
        actions_for_role(&role).ok_or("role must be reader, contributor, or maintainer")?;
    if !all_paths {
        actions = path_scoped_actions(actions);
        if actions.is_empty() {
            return Err(
                "reader role requires --all-paths because it has no path-scoped mutation actions"
                    .into(),
            );
        }
    }
    let source_root = super::repo(cwd)?;
    let root = super::workloom_control_root(&source_root)?;
    let workloom = super::read_workloom_record(&root, &workloom_name)?;
    if workloom.archived || workloom.pruned {
        return Err("capabilities can only be issued for an active Workloom".into());
    }
    let _policy_lock = super::acquire_thread_lock(&root, "capability-policy")?;
    // Enable enforcement first so a crash can only leave API access more restricted.
    super::atomic_write(
        &root.join("capabilities").join("api-scopes-enabled"),
        b"1\n",
    )?;
    let token = random_token()?;
    let token_digest = super::swatch_id("agent-capability-token", token.as_bytes());
    let id = super::swatch_id("agent-capability-id", token_digest.as_bytes());
    let grant = Grant {
        schema_version: 1,
        id: id.clone(),
        token_digest,
        workloom_id: workloom.id,
        workloom: workloom.name,
        actor_id,
        role,
        all_paths,
        path_prefixes,
        actions,
        created_at: super::unix_time()?,
    };
    let event = json!({
        "schema_version": 1,
        "operation": "capability-issue",
        "grant_id": id,
        "workloom": grant.workloom,
        "workloom_id": grant.workloom_id,
        "actor_id": grant.actor_id,
        "role": grant.role,
        "path_prefixes": grant.path_prefixes,
        "all_paths": grant.all_paths,
        "actions": grant.actions,
        "timestamp": grant.created_at
    });
    let pending = PendingCapabilityIssue { grant, event };
    let journal = issue_journal_path(&root);
    super::atomic_write(
        &journal,
        &serde_json::to_vec(&pending).map_err(super::display)?,
    )?;
    super::crashpoint("capability-issue-intent");
    complete_pending_issue(&root, &pending)?;
    let grant = &pending.grant;
    let result = json!({"schema_version":1,"grant_id":id,"workloom":grant.workloom,"workloom_id":grant.workloom_id,"actor_id":grant.actor_id,"role":grant.role,"actions":grant.actions,"path_prefixes":grant.path_prefixes,"all_paths":grant.all_paths,"token":token});
    if json_output {
        println!(
            "{}",
            serde_json::to_string(&result).map_err(super::display)?
        );
    } else {
        println!("Capability {} issued for Workloom '{}' (actor {}). Store this token now; it cannot be shown again:\n{}", id, grant.workloom, grant.actor_id, token);
    }
    Ok(())
}

fn list(cwd: &Path, args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg != "--json") {
        return Err("capability list accepts only --json".into());
    }
    let root = super::workloom_control_root(&super::repo(cwd)?)?;
    let grant_dir = root.join("capabilities").join("grants");
    let mut grants = Vec::new();
    match fs::read_dir(&grant_dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(super::display)?;
                if entry.file_type().map_err(super::display)?.is_file() {
                    let grant: Grant =
                        serde_json::from_slice(&fs::read(entry.path()).map_err(super::display)?)
                            .map_err(super::display)?;
                    let actions = grant
                        .actions
                        .iter()
                        .map(|action| canonical_action_name(action))
                        .collect::<Vec<_>>();
                    grants.push(json!({"grant_id":grant.id,"workloom":grant.workloom,"workloom_id":grant.workloom_id,"actor_id":grant.actor_id,"role":grant.role,"actions":actions,"path_prefixes":grant.path_prefixes,"all_paths":grant.all_paths,"created_at":grant.created_at}));
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(super::display(error)),
    }
    grants.sort_by(|left, right| left["grant_id"].as_str().cmp(&right["grant_id"].as_str()));
    println!(
        "{}",
        json!({"schema_version":1,"api_scopes_enabled":root.join("capabilities/api-scopes-enabled").is_file(),"grants":grants})
    );
    Ok(())
}

fn revoke(cwd: &Path, args: &[String]) -> Result<(), String> {
    if args.len() != 1 {
        return Err("capability revoke requires a grant ID".into());
    }
    let root = super::workloom_control_root(&super::repo(cwd)?)?;
    let id = &args[0];
    if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("grant ID must be a 64-character hexadecimal identifier".into());
    }
    let _policy_lock = super::acquire_thread_lock(&root, "capability-policy")?;
    let path = root
        .join("capabilities")
        .join("grants")
        .join(format!("{id}.json"));
    let grant: Grant = serde_json::from_slice(&fs::read(&path).map_err(super::display)?)
        .map_err(super::display)?;
    let event = json!({"schema_version":1,"operation":"capability-revoke","grant_id":id,"workloom":grant.workloom,"workloom_id":grant.workloom_id,"actor_id":grant.actor_id,"timestamp":super::unix_time()?});
    let pending = PendingCapabilityRevocation {
        grant_id: id.clone(),
        event,
    };
    let journal = revocation_journal_path(&root);
    super::atomic_write(
        &journal,
        &serde_json::to_vec(&pending).map_err(super::display)?,
    )?;
    super::crashpoint("capability-revoke-intent");
    complete_pending_revocation(&root, &pending)?;
    println!("Revoked capability {id}");
    Ok(())
}

pub(super) fn recover_pending_changes(root: &Path) -> Result<bool, String> {
    let _policy_lock = super::acquire_thread_lock(root, "capability-policy")?;
    let issue_journal = issue_journal_path(root);
    let mut recovered = false;
    if issue_journal.exists() {
        let pending: PendingCapabilityIssue =
            serde_json::from_slice(&fs::read(&issue_journal).map_err(super::display)?)
                .map_err(super::display)?;
        complete_pending_issue(root, &pending)?;
        recovered = true;
    }
    let revoke_journal = revocation_journal_path(root);
    if revoke_journal.exists() {
        let pending: PendingCapabilityRevocation =
            serde_json::from_slice(&fs::read(&revoke_journal).map_err(super::display)?)
                .map_err(super::display)?;
        complete_pending_revocation(root, &pending)?;
        recovered = true;
    }
    Ok(recovered)
}

fn issue_journal_path(root: &Path) -> std::path::PathBuf {
    root.join("capabilities").join("pending-issue.json")
}

fn complete_pending_issue(root: &Path, pending: &PendingCapabilityIssue) -> Result<(), String> {
    let grant = &pending.grant;
    if grant.schema_version != 1
        || grant.id.len() != 64
        || !grant.id.bytes().all(|byte| byte.is_ascii_hexdigit())
        || grant.id != super::swatch_id("agent-capability-id", grant.token_digest.as_bytes())
        || pending.event["operation"] != "capability-issue"
        || pending.event["grant_id"] != grant.id
        || pending.event["workloom"] != grant.workloom
        || pending.event["workloom_id"] != grant.workloom_id
        || pending.event["actor_id"] != grant.actor_id
        || pending.event["role"] != grant.role
        || pending.event["path_prefixes"] != json!(grant.path_prefixes)
        || pending.event["all_paths"] != grant.all_paths
        || pending.event["actions"] != json!(grant.actions)
        || pending.event["timestamp"] != grant.created_at
    {
        return Err("capability issue recovery found an invalid journal".into());
    }
    let grant_dir = root.join("capabilities").join("grants");
    fs::create_dir_all(&grant_dir).map_err(super::display)?;
    let grant_path = grant_dir.join(format!("{}.json", grant.id));
    match fs::read(&grant_path) {
        Ok(bytes) => {
            let existing: Grant = serde_json::from_slice(&bytes).map_err(super::display)?;
            if existing.id != grant.id || existing.token_digest != grant.token_digest {
                return Err(
                    "capability issue stopped because its grant ID is already in use".into(),
                );
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            super::atomic_write(
                &grant_path,
                &serde_json::to_vec_pretty(grant).map_err(super::display)?,
            )?;
        }
        Err(error) => return Err(super::display(error)),
    }
    super::crashpoint("capability-issue-grant");
    super::write_seam_event(root, &pending.event)?;
    super::crashpoint("capability-issue-event");
    let journal = issue_journal_path(root);
    if journal.exists() {
        fs::remove_file(journal).map_err(super::display)?;
    }
    super::crashpoint("capability-issue-cleanup");
    Ok(())
}

fn revocation_journal_path(root: &Path) -> std::path::PathBuf {
    root.join("capabilities").join("pending-revocation.json")
}

fn complete_pending_revocation(
    root: &Path,
    pending: &PendingCapabilityRevocation,
) -> Result<(), String> {
    if pending.grant_id.len() != 64
        || !pending
            .grant_id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || pending.event["operation"] != "capability-revoke"
        || pending.event["grant_id"] != pending.grant_id
    {
        return Err("capability revocation recovery found an invalid journal".into());
    }
    let grant_path = root
        .join("capabilities")
        .join("grants")
        .join(format!("{}.json", pending.grant_id));
    match fs::read(&grant_path) {
        Ok(bytes) => {
            let grant: Grant = serde_json::from_slice(&bytes).map_err(super::display)?;
            if grant.id != pending.grant_id {
                return Err("capability revocation stopped because its grant changed".into());
            }
            fs::remove_file(&grant_path).map_err(super::display)?;
            super::sync_directory(
                grant_path
                    .parent()
                    .ok_or("capability grant path has no parent")?,
            )?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(super::display(error)),
    }
    super::crashpoint("capability-revoke-grant");
    super::write_seam_event(root, &pending.event)?;
    super::crashpoint("capability-revoke-event");
    let journal = revocation_journal_path(root);
    if journal.exists() {
        fs::remove_file(journal).map_err(super::display)?;
    }
    super::crashpoint("capability-revoke-cleanup");
    Ok(())
}

pub(super) fn authorize_request(
    root: &Path,
    working_directory: &Path,
    token: Option<&str>,
    command: &str,
    arguments: &[String],
) -> Result<Option<Authorization>, String> {
    recover_pending_changes(root)
        .map_err(|message| format!("capability policy recovery failed: {message}"))?;
    if !root.join("capabilities/api-scopes-enabled").is_file() {
        return Ok(None);
    }
    let _policy_lock = super::acquire_thread_lock(root, "capability-policy")
        .map_err(|message| format!("capability policy is unavailable: {message}"))?;
    let token = token.ok_or_else(|| {
        "a capability token is required for API requests in this repository".to_owned()
    })?;
    let token_digest = super::swatch_id("agent-capability-token", token.as_bytes());
    let grants_dir = root.join("capabilities").join("grants");
    let entries = fs::read_dir(&grants_dir).map_err(super::display)?;
    let mut matched = None;
    for entry in entries {
        let entry = entry.map_err(super::display)?;
        if !entry.file_type().map_err(super::display)?.is_file() {
            continue;
        }
        let grant: Grant = serde_json::from_slice(&fs::read(entry.path()).map_err(super::display)?)
            .map_err(super::display)?;
        if grant.token_digest == token_digest {
            matched = Some(grant);
            break;
        }
    }
    let grant = matched.ok_or_else(|| "capability token is invalid or revoked".to_owned())?;
    if grant.schema_version != 1 {
        return Err("capability grant uses an unsupported schema version".into());
    }
    let workloom_root = super::repo(working_directory)?;
    let record: super::WorkloomRecord = serde_json::from_slice(
        &fs::read(workloom_root.join("workloom.json")).map_err(super::display)?,
    )
    .map_err(super::display)?;
    if record.id != grant.workloom_id
        || fs::canonicalize(&record.path).map_err(super::display)?
            != fs::canonicalize(working_directory).map_err(super::display)?
    {
        return Err("capability is scoped to a different Workloom".into());
    }
    let action = action_for(command, arguments)?;
    if !grant
        .actions
        .iter()
        .any(|allowed| canonical_action_name(allowed) == action)
    {
        return Err(format!("capability does not allow action '{action}'"));
    }
    if !grant.all_paths {
        match action.as_str() {
            "status" | "diff" | "history" => {
                check_scoped_read_args(&action, arguments, &grant.path_prefixes)?
            }
            "stitch.check.list"
            | "stitch.check.status"
            | "stitch.check.log"
            | "stitch.check.history"
            | "weave.workflow.list"
            | "weave.workflow.status"
            | "weave.workflow.history" => {}
            "include" | "exclude" => {
                if arguments.is_empty() {
                    return Err(format!("path-scoped {action} requires explicit paths"));
                }
                for path in arguments {
                    ensure_path_allowed(path, &grant.path_prefixes)?;
                }
            }
            "record" => {
                let pending = super::read_pending_changes(&workloom_root)?;
                for path in pending.entries.keys().chain(pending.removals.iter()) {
                    ensure_path_allowed(path, &grant.path_prefixes)?;
                }
                if pending.entries.is_empty() && pending.removals.is_empty() {
                    return Err("path-scoped record has no pending paths".into());
                }
            }
            _ => {
                return Err(format!(
                "path-scoped grants cannot use '{action}' until its path effects can be bounded"
            ))
            }
        }
    }
    Ok(Some(Authorization {
        grant_id: grant.id,
        actor_id: grant.actor_id,
        workloom_id: grant.workloom_id,
        path_prefixes: (!grant.all_paths).then_some(grant.path_prefixes),
    }))
}

fn action_for(command: &str, args: &[String]) -> Result<String, String> {
    let action = match command {
        "status" | "diff" | "history" | "verify" | "capabilities" | "include" | "exclude"
        | "record" | "recover" => command.to_owned(),
        "weave" if args.first().is_some_and(|arg| arg == "workflow") => {
            let action = args.get(1).ok_or("weave workflow action is required")?;
            format!("weave.workflow.{action}")
        }
        "weave" if args.first().is_some_and(|arg| arg == "draft") => {
            let action = args.get(1).ok_or("weave draft action is required")?;
            format!("weave.draft.{action}")
        }
        "weave" => {
            if args.first().is_some_and(|arg| arg == "preview") {
                "weave.preview".into()
            } else {
                "weave.apply".into()
            }
        }
        "loom" if args.first().is_some_and(|action| action == "trial") => {
            let action = args.get(1).ok_or("loom trial action is required")?;
            format!("loom.trial.{action}")
        }
        "loom" if args.first().is_some_and(|action| action == "mark") => {
            let action = args.get(1).ok_or("loom mark action is required")?;
            format!("loom.mark.{action}")
        }
        "loom" if args.first().is_some_and(|action| action == "coordination") => {
            let domain = args.get(1).ok_or("loom coordination action is required")?;
            if matches!(domain.as_str(), "context" | "recommend") {
                format!("loom.coordination.{domain}")
            } else {
                let action = args
                    .get(2)
                    .ok_or("loom coordination subaction is required")?;
                format!("loom.coordination.{domain}.{action}")
            }
        }
        "swatch" if args.first().is_some_and(|action| action == "bundle") => {
            let action = args.get(1).ok_or("swatch bundle action is required")?;
            format!("swatch.bundle.{action}")
        }
        "stitch" if args.first().is_some_and(|action| action == "check") => {
            let action = args.get(1).ok_or("stitch check action is required")?;
            if action == "log" && args.get(2).is_some_and(|subaction| subaction == "prune") {
                "stitch.check.log.prune".into()
            } else {
                format!("stitch.check.{action}")
            }
        }
        "check" if args.first().is_some_and(|action| action == "workflow") => {
            let action = args.get(1).ok_or("weave workflow action is required")?;
            format!("weave.workflow.{action}")
        }
        "check"
            if args.first().is_some_and(|action| action == "log")
                && args.get(1).is_some_and(|action| action == "prune") =>
        {
            "stitch.check.log.prune".into()
        }
        "operation"
            if args
                .first()
                .is_some_and(|action| matches!(action.as_str(), "history" | "undo")) =>
        {
            let action = args.first().expect("matched operation action");
            format!("seam.{action}")
        }
        "check" => {
            let action = args.first().ok_or("check action is required")?;
            format!("stitch.check.{action}")
        }
        "piece" | "change" | "thread" | "loom" | "seam" | "stitch" => {
            let subcommand = args
                .first()
                .ok_or_else(|| format!("{command} action is required"))?;
            if command == "thread" && subcommand == "exchange" {
                let action = args.get(1).ok_or("thread exchange action is required")?;
                if action == "peer" {
                    let peer_action = args
                        .get(2)
                        .ok_or("thread exchange peer action is required")?;
                    format!("thread.exchange.peer.{peer_action}")
                } else {
                    format!("thread.exchange.{action}")
                }
            } else {
                format!("{command}.{subcommand}")
            }
        }
        _ => {
            return Err(format!(
                "command '{command}' has no scoped capability mapping"
            ))
        }
    };
    Ok(action)
}

fn canonical_action_name(action: &str) -> String {
    if let Some(suffix) = action.strip_prefix("check.workflow.") {
        format!("weave.workflow.{suffix}")
    } else if let Some(suffix) = action.strip_prefix("check.") {
        format!("stitch.check.{suffix}")
    } else if let Some(suffix) = action.strip_prefix("operation.") {
        format!("seam.{suffix}")
    } else if let Some(suffix) = action.strip_prefix("change.") {
        format!("piece.{suffix}")
    } else {
        action.to_owned()
    }
}

fn path_scoped_actions(mut actions: Vec<String>) -> Vec<String> {
    actions.retain(|action| {
        matches!(
            action.as_str(),
            "include" | "exclude" | "record" | "status" | "diff" | "history" | "capabilities"
        )
    });
    actions
}

fn actions_for_role(role: &str) -> Option<Vec<String>> {
    let read = [
        "status",
        "diff",
        "history",
        "verify",
        "capabilities",
        "piece.show",
        "thread.list",
        "thread.exchange.list",
        "thread.exchange.verify",
        "thread.exchange.peer.list",
        "thread.exchange.peer.show",
        "thread.exchange.prefetch",
        "loom.list",
        "loom.trial.list",
        "loom.trial.compare",
        "loom.mark.list",
        "loom.coordination.context",
        "loom.coordination.session.list",
        "loom.coordination.session.show",
        "loom.coordination.handoff.show",
        "loom.coordination.profile.list",
        "loom.coordination.profile.show",
        "loom.coordination.recommend",
        "stitch.list",
        "stitch.policy",
        "stitch.check.list",
        "stitch.check.status",
        "stitch.check.log",
        "stitch.check.history",
        "weave.workflow.list",
        "weave.workflow.status",
        "weave.workflow.history",
        "weave.draft.list",
        "weave.draft.show",
        "seam.history",
        "swatch.bundle.verify",
    ];
    let contributor = [
        "include",
        "exclude",
        "record",
        "piece.evolve",
        "thread.exchange.prepare",
        "thread.exchange.publish",
        "loom.mark.create",
        "loom.mark.restore",
        "stitch.check.run",
        "stitch.check.cancel",
        "stitch.check.recover",
        "stitch.check.retry",
        "weave.workflow.run",
        "weave.workflow.recover",
        "weave.draft.create",
        "weave.draft.resolve",
        "weave.draft.discard",
        "loom.sync",
        "loom.coordination.session.start",
        "loom.coordination.session.finish",
        "loom.coordination.session.resume",
        "loom.coordination.event.append",
        "loom.coordination.event.redact",
        "loom.coordination.handoff.set",
        "loom.coordination.handoff.redact",
        "loom.trial.start",
        "swatch.bundle.create",
        "swatch.bundle.restore",
    ];
    let maintainer = [
        "thread.exchange.peer.add",
        "thread.exchange.peer.remove",
        "thread.create",
        "thread.activate",
        "thread.protect",
        "thread.unprotect",
        "thread.advance",
        "thread.rewind",
        "thread.exchange.receive",
        "thread.exchange.discard",
        "weave.preview",
        "weave.apply",
        "weave.draft.apply",
        "loom.create",
        "loom.coordination.profile.set",
        "loom.coordination.availability.set",
        "loom.coordination.availability.clear",
        "loom.archive",
        "loom.restore",
        "loom.prune",
        "loom.trial.promote",
        "loom.trial.discard",
        "loom.trial.prune",
        "stitch.check.define",
        "stitch.check.trust",
        "stitch.check.untrust",
        "stitch.check.log.prune",
        "weave.workflow.define",
        "stitch.bind",
        "stitch.unbind",
        "seam.undo",
    ];
    let mut allowed = read.to_vec();
    match role {
        "reader" => {}
        "contributor" => allowed.extend(contributor),
        "maintainer" => {
            allowed.extend(contributor);
            allowed.extend(maintainer);
        }
        _ => return None,
    }
    Some(allowed.iter().map(|action| (*action).to_owned()).collect())
}

fn ensure_path_allowed(path: &str, prefixes: &[String]) -> Result<(), String> {
    super::validate_repo_path(path)?;
    if prefixes
        .iter()
        .any(|prefix| path == prefix || path.starts_with(&format!("{prefix}/")))
    {
        Ok(())
    } else {
        Err(format!("capability does not allow path '{path}'"))
    }
}

fn check_scoped_read_args(
    action: &str,
    args: &[String],
    allowed_prefixes: &[String],
) -> Result<(), String> {
    let mut requested = Vec::new();
    let mut summary = false;
    let mut json = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--json" => {
                json = true;
                index += 1;
            }
            "--summary" if action == "history" => {
                summary = true;
                index += 1;
            }
            "--pending" if action == "diff" => index += 1,
            "--limit" if action == "history" => {
                let value = args
                    .get(index + 1)
                    .ok_or("history --limit requires a positive integer")?;
                if value
                    .parse::<usize>()
                    .ok()
                    .filter(|limit| *limit > 0)
                    .is_none()
                {
                    return Err("history --limit requires a positive integer".into());
                }
                index += 2;
            }
            "--path" => {
                let value = args
                    .get(index + 1)
                    .ok_or("--path requires a repository-relative path prefix")?;
                let prefix = value.trim_end_matches('/');
                super::validate_repo_path(prefix)?;
                requested.push(prefix.to_owned());
                index += 2;
            }
            flag => {
                return Err(format!(
                    "path-scoped {action} does not allow argument '{flag}'"
                ))
            }
        }
    }
    if action == "history" && (!json || !summary) {
        return Err("path-scoped history requires --summary --json".into());
    }
    for prefix in requested {
        if !allowed_prefixes
            .iter()
            .any(|allowed| prefix == *allowed || prefix.starts_with(&format!("{allowed}/")))
        {
            return Err(format!(
                "capability does not allow inspection path '{prefix}'"
            ));
        }
    }
    Ok(())
}

fn normalize_prefix(value: &str) -> Result<String, String> {
    let prefix = value.trim_end_matches('/');
    super::validate_repo_path(prefix)?;
    Ok(prefix.to_owned())
}

fn random_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    #[cfg(unix)]
    fs::File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut bytes))
        .map_err(super::display)?;
    #[cfg(windows)]
    {
        #[link(name = "bcrypt")]
        extern "system" {
            fn BCryptGenRandom(
                algorithm: *mut std::ffi::c_void,
                buffer: *mut u8,
                length: u32,
                flags: u32,
            ) -> i32;
        }
        // BCRYPT_USE_SYSTEM_PREFERRED_RNG
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                bytes.as_mut_ptr(),
                bytes.len() as u32,
                2,
            )
        };
        if status < 0 {
            return Err(format!(
                "operating system could not create a capability token (status {status})"
            ));
        }
    }
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod naming_tests {
    use super::{
        action_for, actions_for_role, canonical_action_name, path_scoped_actions, Grant,
        PendingCapabilityIssue, PendingCapabilityRevocation,
    };

    #[test]
    fn check_log_pruning_requires_maintainer_capability() {
        let action =
            action_for("check", &["log".into(), "prune".into(), "--preview".into()]).unwrap();
        assert_eq!(action, "stitch.check.log.prune");
        assert!(!actions_for_role("contributor").unwrap().contains(&action));
        assert!(actions_for_role("maintainer").unwrap().contains(&action));
    }

    #[test]
    fn weave_resolution_draft_actions_follow_review_and_apply_roles() {
        for (subaction, role) in [
            ("list", "reader"),
            ("show", "reader"),
            ("create", "contributor"),
            ("resolve", "contributor"),
            ("discard", "contributor"),
            ("apply", "maintainer"),
        ] {
            let action = action_for("weave", &["draft".into(), subaction.into()]).unwrap();
            assert_eq!(action, format!("weave.draft.{subaction}"));
            assert!(actions_for_role(role).unwrap().contains(&action));
            assert!(actions_for_role("maintainer").unwrap().contains(&action));
            assert_eq!(
                actions_for_role("reader").unwrap().contains(&action),
                role == "reader"
            );
            assert_eq!(
                actions_for_role("contributor").unwrap().contains(&action),
                role == "contributor" || role == "reader"
            );
        }
        let apply = "weave.draft.apply".to_owned();
        assert!(!actions_for_role("reader").unwrap().contains(&apply));
        assert!(!actions_for_role("contributor").unwrap().contains(&apply));
    }

    #[test]
    fn new_roles_and_legacy_spellings_resolve_only_to_patchwork_actions() {
        let allowed = actions_for_role("maintainer").unwrap();
        assert!(actions_for_role("contributor")
            .unwrap()
            .contains(&"exclude".to_owned()));
        assert_eq!(
            action_for("exclude", &["src/lib.rs".into()]).unwrap(),
            "exclude"
        );
        assert!(!allowed.iter().any(|action| action.starts_with("check.")));
        assert!(!allowed
            .iter()
            .any(|action| action.starts_with("operation.")));
        assert_eq!(
            action_for("check", &["define".into(), "unit".into()]).unwrap(),
            "stitch.check.define"
        );
        assert_eq!(
            action_for("check", &["workflow".into(), "run".into()]).unwrap(),
            "weave.workflow.run"
        );
        assert_eq!(
            action_for("operation", &["undo".into(), "seam-id".into()]).unwrap(),
            "seam.undo"
        );
        assert_eq!(
            canonical_action_name("check.workflow.run"),
            "weave.workflow.run"
        );
        assert_eq!(
            canonical_action_name("check.log.prune"),
            "stitch.check.log.prune"
        );
        assert_eq!(canonical_action_name("operation.history"), "seam.history");
    }

    #[test]
    fn thread_exchange_receive_requires_maintainer_capability() {
        let action = action_for(
            "thread",
            &["exchange".into(), "receive".into(), "package".into()],
        )
        .unwrap();
        assert_eq!(action, "thread.exchange.receive");
        assert!(!actions_for_role("reader").unwrap().contains(&action));
        assert!(!actions_for_role("contributor").unwrap().contains(&action));
        assert!(actions_for_role("maintainer").unwrap().contains(&action));
        let discard = action_for("thread", &["exchange".into(), "discard".into()]).unwrap();
        assert_eq!(discard, "thread.exchange.discard");
        assert!(actions_for_role("maintainer").unwrap().contains(&discard));
    }

    #[test]
    fn thread_exchange_publish_requires_contributor_capability() {
        let action = action_for(
            "thread",
            &["exchange".into(), "publish".into(), "main".into()],
        )
        .unwrap();
        assert_eq!(action, "thread.exchange.publish");
        assert!(!actions_for_role("reader").unwrap().contains(&action));
        assert!(actions_for_role("contributor").unwrap().contains(&action));
        assert!(actions_for_role("maintainer").unwrap().contains(&action));
    }

    #[test]
    fn exchange_peer_reads_and_prefetch_use_reader_capability() {
        let peer_list =
            action_for("thread", &["exchange".into(), "peer".into(), "list".into()]).unwrap();
        let prefetch = action_for("thread", &["exchange".into(), "prefetch".into()]).unwrap();
        assert_eq!(peer_list, "thread.exchange.peer.list");
        assert_eq!(prefetch, "thread.exchange.prefetch");
        for action in [peer_list, prefetch] {
            assert!(actions_for_role("reader").unwrap().contains(&action));
            assert!(actions_for_role("contributor").unwrap().contains(&action));
            assert!(actions_for_role("maintainer").unwrap().contains(&action));
        }
    }

    #[test]
    fn exchange_peer_configuration_changes_require_maintainer_capability() {
        for action_name in ["add", "remove"] {
            let action = action_for(
                "thread",
                &["exchange".into(), "peer".into(), action_name.into()],
            )
            .unwrap();
            assert!(!actions_for_role("reader").unwrap().contains(&action));
            assert!(!actions_for_role("contributor").unwrap().contains(&action));
            assert!(actions_for_role("maintainer").unwrap().contains(&action));
        }
    }

    #[test]
    fn loom_coordination_context_and_recommendation_are_reader_actions() {
        for subcommand in ["context", "recommend"] {
            let action = action_for(
                "loom",
                &["coordination".into(), subcommand.into(), "--json".into()],
            )
            .unwrap();
            assert_eq!(action, format!("loom.coordination.{subcommand}"));
            assert!(actions_for_role("reader").unwrap().contains(&action));
        }

        let append = action_for(
            "loom",
            &[
                "coordination".into(),
                "event".into(),
                "append".into(),
                "session-1".into(),
            ],
        )
        .unwrap();
        assert_eq!(append, "loom.coordination.event.append");
        assert!(!actions_for_role("reader").unwrap().contains(&append));
        assert!(actions_for_role("contributor").unwrap().contains(&append));
    }

    #[test]
    fn path_scoped_grants_exclude_loom_coordination_actions() {
        let actions = path_scoped_actions(actions_for_role("contributor").unwrap());
        assert!(actions.contains(&"status".to_owned()));
        assert!(actions.contains(&"record".to_owned()));
        assert!(!actions
            .iter()
            .any(|action| action.starts_with("loom.coordination.")));
    }

    #[test]
    fn thread_exchange_remote_list_is_reader_scoped() {
        let action = action_for("thread", &["exchange".into(), "list".into()]).unwrap();
        assert_eq!(action, "thread.exchange.list");
        assert!(actions_for_role("reader").unwrap().contains(&action));
        assert!(actions_for_role("contributor").unwrap().contains(&action));
        assert!(actions_for_role("maintainer").unwrap().contains(&action));
    }

    #[test]
    fn stitch_checks_and_weave_workflows_use_native_capabilities() {
        let define =
            action_for("stitch", &["check".into(), "define".into(), "unit".into()]).unwrap();
        let run = action_for("stitch", &["check".into(), "run".into(), "unit".into()]).unwrap();
        let prune = action_for("stitch", &["check".into(), "log".into(), "prune".into()]).unwrap();
        let workflow = action_for(
            "weave",
            &["workflow".into(), "run".into(), "validation".into()],
        )
        .unwrap();
        assert_eq!(define, "stitch.check.define");
        assert_eq!(run, "stitch.check.run");
        assert_eq!(prune, "stitch.check.log.prune");
        assert_eq!(workflow, "weave.workflow.run");
        assert!(actions_for_role("maintainer").unwrap().contains(&define));
        assert!(actions_for_role("contributor").unwrap().contains(&run));
        assert!(actions_for_role("maintainer").unwrap().contains(&prune));
        assert!(actions_for_role("contributor").unwrap().contains(&workflow));
    }

    #[test]
    fn protected_thread_policy_changes_require_maintainer_capability() {
        let protect = action_for("thread", &["protect".into(), "weft".into()]).unwrap();
        let unprotect = action_for("thread", &["unprotect".into(), "weft".into()]).unwrap();
        assert_eq!(protect, "thread.protect");
        assert_eq!(unprotect, "thread.unprotect");
        assert!(!actions_for_role("contributor").unwrap().contains(&protect));
        assert!(!actions_for_role("contributor")
            .unwrap()
            .contains(&unprotect));
        assert!(actions_for_role("maintainer").unwrap().contains(&protect));
        assert!(actions_for_role("maintainer").unwrap().contains(&unprotect));
    }

    #[test]
    fn seam_history_and_undo_use_patchwork_capabilities() {
        let history = action_for("seam", &["history".into(), "--json".into()]).unwrap();
        let undo = action_for("seam", &["undo".into(), "seam-id".into()]).unwrap();
        assert_eq!(history, "seam.history");
        assert_eq!(undo, "seam.undo");
        assert!(actions_for_role("reader").unwrap().contains(&history));
        assert!(!actions_for_role("contributor").unwrap().contains(&undo));
        assert!(actions_for_role("maintainer").unwrap().contains(&undo));
        // Existing callers remain usable through the transitional spelling.
        assert_eq!(
            action_for("operation", &["undo".into(), "seam-id".into()]).unwrap(),
            "seam.undo"
        );
    }

    #[test]
    fn swatch_bundle_actions_use_patchwork_capabilities() {
        let verify = action_for("swatch", &["bundle".into(), "verify".into()]).unwrap();
        let create = action_for("swatch", &["bundle".into(), "create".into()]).unwrap();
        let restore = action_for("swatch", &["bundle".into(), "restore".into()]).unwrap();
        assert_eq!(verify, "swatch.bundle.verify");
        assert_eq!(create, "swatch.bundle.create");
        assert_eq!(restore, "swatch.bundle.restore");
        assert!(actions_for_role("reader").unwrap().contains(&verify));
        assert!(!actions_for_role("reader").unwrap().contains(&create));
        assert!(actions_for_role("contributor").unwrap().contains(&create));
        assert!(actions_for_role("contributor").unwrap().contains(&restore));
    }

    #[test]
    fn loom_mark_actions_use_patchwork_capabilities() {
        let list = action_for("loom", &["mark".into(), "list".into()]).unwrap();
        let create = action_for("loom", &["mark".into(), "create".into()]).unwrap();
        let restore = action_for("loom", &["mark".into(), "restore".into()]).unwrap();
        assert_eq!(list, "loom.mark.list");
        assert_eq!(create, "loom.mark.create");
        assert_eq!(restore, "loom.mark.restore");
        assert!(actions_for_role("reader").unwrap().contains(&list));
        assert!(!actions_for_role("reader").unwrap().contains(&create));
        assert!(actions_for_role("contributor").unwrap().contains(&create));
        assert!(actions_for_role("contributor").unwrap().contains(&restore));
    }

    #[test]
    fn capability_records_use_patchwork_native_fields() {
        let grant = Grant {
            schema_version: 1,
            id: "grant-id".into(),
            token_digest: "digest".into(),
            workloom_id: "workloom-id".into(),
            workloom: "task".into(),
            actor_id: "actor".into(),
            role: "contributor".into(),
            all_paths: true,
            path_prefixes: Vec::new(),
            actions: vec!["record".into()],
            created_at: 0,
        };
        let records = [
            serde_json::to_value(&grant).unwrap(),
            serde_json::to_value(PendingCapabilityIssue {
                grant,
                event: serde_json::Value::Null,
            })
            .unwrap(),
            serde_json::to_value(PendingCapabilityRevocation {
                grant_id: "grant-id".into(),
                event: serde_json::Value::Null,
            })
            .unwrap(),
        ];
        let reserved = [
            "branch",
            "commit",
            "worktree",
            "checkout",
            "merge",
            "rebase",
            "stash",
            "ref",
            "head",
            "tree",
            "blob",
            "object",
            "index",
            "tag",
            "clone",
            "fetch",
            "pull",
            "push",
            "reset",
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
                    "Git-derived native capability field: {field}"
                );
            }
        }
    }
}
