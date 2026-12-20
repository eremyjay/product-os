use std::{
    env,
    ffi::OsString,
    path::Path,
    process::{Command, Stdio},
};

pub(super) fn run() -> Result<i32, String> {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    if env::var_os("PRODUCT_OS_VCS_COORDINATING").as_deref() == Some(std::ffi::OsStr::new("1")) {
        return delegate_to_git(&args);
    }
    let cwd = env::current_dir().map_err(display)?;
    let (cwd, patchwork_args) = patchwork_invocation(&cwd, &args)?;
    if contains_patchwork_store(&cwd) {
        let cwd = cwd.canonicalize().map_err(|error| {
            format!(
                "cannot resolve Patchwork command directory {}: {error}",
                cwd.display()
            )
        })?;
        run_patchwork(&cwd, &patchwork_args)
    } else {
        delegate_to_git(&args)
    }
}

fn patchwork_invocation(
    cwd: &Path,
    args: &[OsString],
) -> Result<(std::path::PathBuf, Vec<OsString>), String> {
    let mut cwd = cwd.to_path_buf();
    let mut index = 0;
    while let Some(argument) = args.get(index) {
        if argument == "-C" {
            let path = args.get(index + 1).ok_or("git -C requires a directory")?;
            cwd = cwd.join(path);
            index += 2;
        } else if let Some(path) = argument.to_str().and_then(|text| text.strip_prefix("-C")) {
            if path.is_empty() {
                break;
            }
            cwd = cwd.join(path);
            index += 1;
        } else {
            break;
        }
    }
    Ok((cwd, args[index..].to_vec()))
}

fn contains_patchwork_store(cwd: &Path) -> bool {
    let mut at = Some(cwd);
    while let Some(path) = at {
        if path.join(".patchwork").exists() {
            return true;
        }
        if path.join(".git").exists() {
            return false;
        }
        at = path.parent();
    }
    false
}

fn run_patchwork(cwd: &Path, args: &[OsString]) -> Result<i32, String> {
    let root = super::repo(cwd)?;
    let args = args
        .iter()
        .map(|arg| {
            arg.to_str()
                .map(str::to_owned)
                .ok_or("Patchwork compatibility commands require UTF-8 arguments")
        })
        .collect::<Result<Vec<_>, _>>()?;
    let command = args.first().map(String::as_str).ok_or_else(usage)?;
    let rest = &args[1..];
    if super::is_current_stitch_repository() && !compatibility_command_is_read_only(command, rest) {
        return Err("Git compatibility commands that change Patchwork state are disabled while a stitch check is running".into());
    }
    match command {
        "status" => {
            if rest.is_empty() {
                return super::status(cwd, false).map(|()| 0);
            }
            let mut format = None;
            let mut branch = false;
            let mut untracked = true;
            for option in rest {
                match option.as_str() {
                    "--short" | "--porcelain" | "--porcelain=v1"
                        if format.is_none() =>
                    {
                        format = Some(option.as_str());
                    }
                    "-sb" if format.is_none() && !branch => {
                        format = Some("--short");
                        branch = true;
                    }
                    "--branch" if !branch => branch = true,
                    "--untracked-files=no" if untracked => untracked = false,
                    _ => return Err(unsupported(command, rest)),
                }
            }
            if format.is_none() {
                return Err(unsupported(command, rest));
            }
            status_short_with_options(cwd, branch, untracked)
        }
        "diff" => {
            let mut cached = false;
            let mut names_only = false;
            let mut quiet = false;
            let mut check = false;
            for option in rest {
                match option.as_str() {
                    "--cached" | "--staged" if !cached => cached = true,
                    "--name-only" if !names_only => names_only = true,
                    "--quiet" | "-q" if !quiet => quiet = true,
                    "--check" if !check => check = true,
                    _ => return Err(unsupported(command, rest)),
                }
            }
            if check {
                if names_only || quiet {
                    return Err(unsupported(command, rest));
                }
                return super::diff_check(cwd, cached).map(|found_errors| {
                    if found_errors { 2 } else { 0 }
                });
            }
            if quiet {
                if names_only {
                    return Err(unsupported(command, rest));
                }
                return super::diff_is_changed(cwd, cached)
                    .map(|changed| if changed { 1 } else { 0 });
            }
            if names_only {
                super::diff_names(cwd, cached)
            } else {
                super::diff_with_style(cwd, cached, false, true)
            }
        }
        "add" => {
            if matches!(rest, [option] if option == "-A" || option == "--all") {
                return add_all(cwd).map(|()| 0);
            }
            if rest.is_empty() || rest.iter().any(|arg| arg.starts_with('-')) {
                return Err(unsupported(command, rest));
            }
            super::include_with_feedback(cwd, rest, false)
        }
        "commit" => commit(cwd, rest),
        "remote" => git_remote(cwd, rest),
        "fetch" => git_fetch(cwd, rest),
        "push" => git_push(cwd, rest),
        "log" => {
            log(cwd, rest)
        }
        "branch" => branch(cwd, rest),
        "switch" | "checkout" => switch(cwd, &root, command, rest),
        "restore" => restore(cwd, rest),
        "reset" => reset(cwd, rest),
        "merge" => {
            if rest.len() != 1 || rest[0].starts_with('-') {
                return Err(unsupported(command, rest));
            }
            super::weave_command(cwd, &["--from-thread".into(), rest[0].clone()])
        }
        "rev-parse" => rev_parse(cwd, &root, rest),
        _ => Err(format!(
            "'{command}' is not supported for a Patchwork repository by the Git compatibility command; use 'patchwork help' or 'pw help' for native operations"
        )),
    }?;
    Ok(0)
}

fn status_short_with_options(
    cwd: &Path,
    include_branch: bool,
    include_untracked: bool,
) -> Result<(), String> {
    let root = super::repo(cwd)?;
    if include_branch {
        let thread = super::active_thread(&root)?;
        let suffix = status_destination_suffix(&root, &thread)?.unwrap_or_default();
        println!("## {thread}{suffix}");
    }
    let output = super::status_report_with_paths(cwd, &[], false, true, include_untracked)?;
    for line in output.git_short_status {
        println!("{line}");
    }
    Ok(())
}

fn status_destination_suffix(root: &Path, thread: &str) -> Result<Option<String>, String> {
    let Some((peer, peer_thread)) = super::exchange_peers::saved_destination(root, thread)? else {
        return Ok(None);
    };
    let Some(peer_tip) = super::exchange_peers::exchange_tip(root, &peer, &peer_thread)? else {
        return Ok(Some(format!("...{peer}/{peer_thread} [no exchange tip]")));
    };
    let local_tip = super::revision_for_thread(root, thread)?;
    let local = super::thread_exchange::reachable_revision_ids(root, local_tip.as_deref())?;
    let peer_ids = super::thread_exchange::reachable_revision_ids(root, peer_tip.as_deref())?;
    let ahead = local.difference(&peer_ids).count();
    let behind = peer_ids.difference(&local).count();
    let mut suffix = format!("...{peer}/{peer_thread}");
    if ahead > 0 || behind > 0 {
        let mut states = Vec::new();
        if ahead > 0 {
            states.push(format!("ahead {ahead}"));
        }
        if behind > 0 {
            states.push(format!("behind {behind}"));
        }
        suffix.push_str(&format!(" [{}]", states.join(", ")));
    }
    Ok(Some(suffix))
}

fn git_remote(cwd: &Path, args: &[String]) -> Result<(), String> {
    let peers = super::exchange_peers::peer_configuration_rows(cwd)?;
    if args.is_empty() {
        for (name, _, _) in peers {
            println!("{name}");
        }
        return Ok(());
    }
    if matches!(args, [option] if option == "-v" || option == "--verbose") {
        for (name, endpoint, repository) in peers {
            let url = format!("{endpoint}:{repository}");
            println!("{name}\t{url} (fetch)");
            println!("{name}\t{url} (push)");
        }
        return Ok(());
    }
    if let [action, name] = args {
        if action == "show" {
            let (_, endpoint, repository) = peers
                .into_iter()
                .find(|(configured, _, _)| configured == name)
                .ok_or_else(|| format!("unknown exchange peer '{name}'"))?;
            println!("* exchange peer {name}\n  endpoint: {endpoint}\n  repository: {repository}");
            return Ok(());
        }
    }
    Err(unsupported("remote", args))
}

fn git_fetch(cwd: &Path, args: &[String]) -> Result<(), String> {
    super::exchange_peers::prefetch(cwd, args)
}

fn git_push(cwd: &Path, args: &[String]) -> Result<(), String> {
    let mut set_destination = false;
    let mut positional = Vec::new();
    for argument in args {
        if argument == "--set-upstream" || argument == "-u" {
            if set_destination {
                return Err("Git compatibility push accepts --set-upstream only once".into());
            }
            set_destination = true;
        } else if argument.starts_with('-') {
            return Err(unsupported("push", args));
        } else {
            positional.push(argument.as_str());
        }
    }
    let root = super::repo(cwd)?;
    let active = super::active_thread(&root)?;
    let (peer, local_thread, peer_thread) = match positional.as_slice() {
        [] => {
            let Some((peer, peer_thread)) =
                super::exchange_peers::saved_destination(&root, &active)?
            else {
                return Err(
                    "git push requires an exchange peer and thread, or a saved destination".into(),
                );
            };
            (peer, active, peer_thread)
        }
        [peer_name] => {
            let Some((saved_peer, peer_thread)) =
                super::exchange_peers::saved_destination(&root, &active)?
            else {
                return Err(
                    "without a saved destination, git push requires an exchange peer and thread"
                        .into(),
                );
            };
            if saved_peer != *peer_name {
                return Err(
                    "git push peer does not match the active thread's saved destination".into(),
                );
            }
            (saved_peer, active, peer_thread)
        }
        [peer_name, spec] => {
            let (local, destination) = parse_git_push_thread_spec(spec)?;
            (peer_name.to_string(), local, destination)
        }
        _ => return Err(unsupported("push", args)),
    };
    super::exchange_peers::publish_to_peer(
        cwd,
        &peer,
        &local_thread,
        &peer_thread,
        set_destination,
        false,
        false,
        false,
    )
}

fn parse_git_push_thread_spec(spec: &str) -> Result<(String, String), String> {
    let (local, destination) = match spec.split_once(':') {
        Some((local, destination)) if !destination.contains(':') => (local, destination),
        Some(_) => return Err(unsupported("push", &[spec.to_owned()])),
        None => (spec, spec),
    };
    super::validate_thread_name(local)?;
    super::validate_thread_name(destination)?;
    Ok((local.to_owned(), destination.to_owned()))
}

fn log(cwd: &Path, args: &[String]) -> Result<(), String> {
    let mut oneline = false;
    let mut limit = None;
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        if argument == "--oneline" {
            if oneline {
                return Err(unsupported("log", args));
            }
            oneline = true;
            index += 1;
            continue;
        }
        let parsed_limit = if matches!(argument.as_str(), "-n" | "--max-count") {
            let value = args
                .get(index + 1)
                .ok_or_else(|| unsupported("log", args))?;
            index += 2;
            value
                .parse::<usize>()
                .map_err(|_| unsupported("log", args))?
        } else if let Some(value) = argument.strip_prefix("--max-count=").or_else(|| {
            argument
                .strip_prefix("-n")
                .filter(|value| !value.is_empty())
        }) {
            index += 1;
            value
                .parse::<usize>()
                .map_err(|_| unsupported("log", args))?
        } else {
            return Err(unsupported("log", args));
        };
        if limit.replace(parsed_limit).is_some() {
            return Err(unsupported("log", args));
        }
    }

    if !oneline {
        return match limit {
            Some(limit) => super::history(cwd, &["--limit".into(), limit.to_string()]),
            None => super::history(cwd, &[]),
        };
    }

    let root = super::repo(cwd)?;
    let active = super::active_thread(&root)?;
    let mut pending = super::revision_for_thread(&root, &active)?
        .into_iter()
        .collect::<Vec<_>>();
    let mut visited = std::collections::BTreeSet::new();
    let mut printed = 0usize;
    while let Some(id) = pending.pop() {
        if !visited.insert(id.clone()) {
            continue;
        }
        if limit.is_some_and(|limit| printed >= limit) {
            break;
        }
        let bytes = super::get_swatch(&root, &id)?;
        let revision: super::Revision = serde_json::from_slice(&bytes).map_err(display)?;
        pending.extend(revision.parents.iter().rev().cloned());
        let short_id = id.get(..7).ok_or("invalid Patchwork revision ID")?;
        let subject = revision.message.lines().next().unwrap_or_default().trim();
        println!("{short_id} {subject}");
        printed += 1;
    }
    Ok(())
}

fn add_all(cwd: &Path) -> Result<(), String> {
    let status = super::status_report_with_paths(cwd, &[], false, false, true)?;
    let paths: std::collections::BTreeSet<_> = status
        .pending
        .into_iter()
        .chain(status.modified)
        .chain(status.unrecorded)
        .collect();
    if paths.is_empty() {
        return Ok(());
    }
    super::include_with_feedback(cwd, &paths.into_iter().collect::<Vec<_>>(), false)
}

fn restore(cwd: &Path, args: &[String]) -> Result<(), String> {
    if args.first().map(String::as_str) != Some("--staged") {
        return Err(unsupported("restore", args));
    }
    let mut paths = &args[1..];
    if paths.first().is_some_and(|argument| argument == "--") {
        paths = &paths[1..];
    }
    if paths.is_empty() || paths.iter().any(|path| path.starts_with('-')) {
        return Err(unsupported("restore", args));
    }
    super::exclude(cwd, paths)
}

fn reset(cwd: &Path, args: &[String]) -> Result<(), String> {
    if args.len() < 3 || args[0] != "HEAD" || args[1] != "--" {
        return Err(unsupported("reset", args));
    }
    let paths = &args[2..];
    if paths.is_empty() || paths.iter().any(|path| path.starts_with('-')) {
        return Err(unsupported("reset", args));
    }
    super::exclude(cwd, paths)
}

fn compatibility_command_is_read_only(command: &str, args: &[String]) -> bool {
    matches!(command, "status" | "diff" | "log" | "rev-parse")
        || (command == "branch"
            && (args.is_empty()
                || (args.len() == 1
                    && matches!(
                        args[0].as_str(),
                        "--list" | "--show-current" | "-r" | "--remotes"
                    ))))
        || (command == "remote"
            && (args.is_empty()
                || matches!(args, [flag] if flag == "-v" || flag == "--verbose")
                || (args.len() == 2 && args[0] == "show")))
}

fn commit(cwd: &Path, args: &[String]) -> Result<(), String> {
    let mut message = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-m" | "--message" => {
                if message.is_some() {
                    return Err("the Git compatibility command accepts one commit message".into());
                }
                message = Some(
                    args.get(index + 1)
                        .ok_or("commit requires -m <message>")?
                        .clone(),
                );
                index += 2;
            }
            argument if argument.starts_with("--message=") => {
                if message.is_some() {
                    return Err("the Git compatibility command accepts one commit message".into());
                }
                message = Some(argument[10..].to_owned());
                index += 1;
            }
            _ => return Err(unsupported("commit", args)),
        }
    }
    let message = message.ok_or("commit requires -m <message>")?;
    super::record(cwd, &message)
}

fn branch(cwd: &Path, args: &[String]) -> Result<(), String> {
    match args {
        [] => super::thread_command(cwd, &["list".into()]),
        [option] if option == "--list" => super::thread_command(cwd, &["list".into()]),
        [option] if option == "--show-current" => {
            let root = super::repo(cwd)?;
            println!("{}", super::active_thread(&root)?);
            Ok(())
        }
        [option] if option == "-r" || option == "--remotes" => {
            let root = super::repo(cwd)?;
            for (peer, thread, tip) in super::exchange_peers::exchange_tip_lines(&root)? {
                println!("{peer}/{thread} {}", tip.as_deref().unwrap_or("<empty>"));
            }
            Ok(())
        }
        [name] if !name.starts_with('-') => {
            super::thread_command(cwd, &["create".into(), name.clone()])
        }
        _ => Err(unsupported("branch", args)),
    }
}

fn switch(cwd: &Path, root: &Path, command: &str, args: &[String]) -> Result<(), String> {
    let (create, target) = match args {
        [target] if !target.starts_with('-') => (false, target.as_str()),
        [option, target] if option == "-c" || option == "-b" => (true, target.as_str()),
        _ => return Err(unsupported(command, args)),
    };
    if create {
        super::ensure_clean_loom(root)?;
        let active = super::active_thread(root)?;
        if super::loom_revision(root)? != super::revision_for_thread(root, &active)? {
            return Err(
                "the active thread moved; run 'patchwork loom sync' before switching".into(),
            );
        }
        super::thread_command(cwd, &["create".into(), target.into()])?;
    }
    super::thread_command(cwd, &["activate".into(), target.into()])
}

fn rev_parse(cwd: &Path, root: &Path, args: &[String]) -> Result<(), String> {
    match args {
        [revision] if revision == "HEAD" => {
            let thread = super::active_thread(root)?;
            let revision = super::revision_for_thread(root, &thread)?
                .ok_or("the active Patchwork thread has no recorded revision")?;
            println!("{revision}");
            Ok(())
        }
        [option] if option == "--show-toplevel" => {
            let workloom = root.parent().ok_or("invalid Patchwork Workloom path")?;
            println!("{}", workloom.display());
            Ok(())
        }
        [option] if option == "--show-prefix" => {
            let workloom = root.parent().ok_or("invalid Patchwork Workloom path")?;
            let relative = cwd.strip_prefix(workloom).map_err(display)?;
            let prefix = if relative.as_os_str().is_empty() {
                String::new()
            } else {
                format!("{}/", relative.to_string_lossy().replace('\\', "/"))
            };
            print!("{prefix}");
            Ok(())
        }
        [option] if option == "--is-inside-work-tree" => {
            println!("true");
            Ok(())
        }
        _ => Err(unsupported("rev-parse", args)),
    }
}

fn delegate_to_git(args: &[OsString]) -> Result<i32, String> {
    let executable = real_git_executable()?;
    let status = Command::new(&executable)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|error| {
            format!(
                "could not run real Git at {}: {error}",
                executable.display()
            )
        })?;
    Ok(status.code().unwrap_or(128))
}

fn real_git_executable() -> Result<std::path::PathBuf, String> {
    if let Some(path) =
        env::var_os("PRODUCT_OS_VCS_REAL_GIT").or_else(|| env::var_os("PATCHWORK_REAL_GIT"))
    {
        let path = std::path::PathBuf::from(path);
        if path.is_absolute()
            && path.is_file()
            && path.canonicalize().ok() != env::current_exe().ok()
        {
            return Ok(path);
        }
        return Err(format!(
            "PATCHWORK_REAL_GIT does not name a file: {}",
            path.display()
        ));
    }
    let shim = env::current_exe().map_err(display)?;
    let canonical_shim = shim.canonicalize().ok();
    let search_path = env::var_os("PATH").ok_or("PATH is not set; set PATCHWORK_REAL_GIT")?;
    for directory in env::split_paths(&search_path) {
        let candidate = directory.join(if cfg!(windows) { "git.exe" } else { "git" });
        if !candidate.is_file() {
            continue;
        }
        let canonical_candidate = candidate.canonicalize().ok();
        if canonical_candidate.is_some() && canonical_candidate == canonical_shim {
            continue;
        }
        if canonical_candidate.is_none() && candidate == shim {
            continue;
        }
        return Ok(candidate);
    }
    Err("could not find the real Git executable; set PATCHWORK_REAL_GIT".into())
}

fn unsupported(command: &str, args: &[String]) -> String {
    format!(
        "unsupported argument or behavior for Git compatibility command '{command}': {}",
        args.join(" ")
    )
}

fn usage() -> String {
    "usage: git <status|diff|add|commit|log|branch|switch|checkout|merge|restore|reset|rev-parse> [supported options] in a Patchwork repository".into()
}

fn display(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::compatibility_command_is_read_only;

    #[test]
    fn check_execution_blocks_mutating_git_compatibility_commands() {
        assert!(compatibility_command_is_read_only("status", &[]));
        assert!(compatibility_command_is_read_only("branch", &[]));
        assert!(compatibility_command_is_read_only(
            "branch",
            &["--list".into()]
        ));
        assert!(!compatibility_command_is_read_only(
            "add",
            &["file.rs".into()]
        ));
        assert!(!compatibility_command_is_read_only(
            "commit",
            &["-m".into(), "x".into()]
        ));
        assert!(!compatibility_command_is_read_only(
            "merge",
            &["peer".into()]
        ));
    }
}
