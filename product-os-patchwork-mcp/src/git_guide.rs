use serde::Serialize;
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MappingKind {
    ShimSupported,
    NativeWorkflowAnalogy,
    Partial,
    Ambiguous,
    Unsupported,
}

#[derive(Clone, Debug, Serialize)]
pub struct Mapping {
    pub git_input: String,
    pub mapping_kind: MappingKind,
    pub patchwork_terms: Vec<String>,
    pub native_cli: Option<String>,
    pub mcp_tools: Vec<String>,
    pub caveats: Vec<String>,
    pub source: String,
}

const SOURCE: &str =
    "Patchwork SUPPORT.md, Optional Git command adapter; plans/patchwork/naming-conventions.md";

pub fn explain(input: &str, intent: Option<&str>) -> Mapping {
    let original = input.trim();
    let words_storage = tokenize(original).unwrap_or_default();
    let normalized = words_storage
        .iter()
        .map(|word| word.to_ascii_lowercase())
        .collect::<Vec<_>>();
    let words = normalized.iter().map(String::as_str).collect::<Vec<_>>();
    let words = words.strip_prefix(&["git"]).unwrap_or(&words);
    let mut command_offset = 0;
    let mut has_directory_context = false;
    while let Some(word) = words.get(command_offset) {
        if *word == "-C" {
            has_directory_context = true;
            if words.get(command_offset + 1).is_none() {
                break;
            }
            command_offset += 2;
        } else if word.starts_with("-C") && word.len() > 2 {
            has_directory_context = true;
            command_offset += 1;
        } else {
            break;
        }
    }
    let words = &words[command_offset..];
    let intent = intent.unwrap_or_default().trim().to_ascii_lowercase();
    let (kind, terms, native_cli, mcp_tools, caveats) = match words {
        ["status", rest @ ..] if supported_status(rest) => (
            MappingKind::ShimSupported,
            vec!["Workloom status".into()],
            Some("patchwork status --json".into()),
            vec!["patchwork.status".into()],
            vec!["Patchwork status separates included changes, Workloom edits, and unrecorded paths; it does not expose Git's index.".into()],
        ),
        ["diff", rest @ ..] if supported_diff(rest) => {
            let included = rest.iter().any(|option| matches!(*option, "--cached" | "--staged"));
            let view = if included { "included" } else { "Workloom" };
            let has_special_output = rest.iter().any(|option| {
                matches!(*option, "--name-only" | "--quiet" | "-q" | "--check")
            });
            let mcp_tools = if rest.contains(&"--check") {
                vec![]
            } else {
                vec!["patchwork.diff".into()]
            };
            let mut caveats = vec![format!(
                "This compares {view} content with Patchwork's active thread; Patchwork does not have Git's index."
            )];
            if has_special_output {
                caveats.push("The MCP tool returns structured Patchwork diff data; it does not reproduce Git's name-only output, exit status, or trailing-whitespace report.".into());
            }
            if rest.contains(&"--check") {
                caveats.push("The exact `git diff --check` form is supported only by the optional Git shim; there is no equivalent MCP tool.".into());
            }
            (
                MappingKind::ShimSupported,
                vec![if included { "included-content diff".into() } else { "Workloom diff".into() }],
                if rest.contains(&"--check") { None } else if included {
                    Some("patchwork diff --pending --json".into())
                } else {
                    Some("patchwork diff --json".into())
                },
                mcp_tools,
                caveats,
            )
        }
        ["add", "-A"] | ["add", "--all"] => (
            MappingKind::ShimSupported,
            vec!["include visible changes".into()],
            Some("patchwork include <visible-paths>".into()),
            vec!["patchwork.include".into()],
            vec!["The MCP tool requires explicit paths; it does not offer an include-all switch. `.patchworkignore` determines visibility.".into()],
        ),
        ["add", paths @ ..] if !paths.is_empty() && paths.iter().all(|path| !path.starts_with('-')) => (
            MappingKind::ShimSupported,
            vec!["include paths".into()],
            Some("patchwork include <path>...".into()),
            vec!["patchwork.include".into()],
            vec!["Paths are Workloom-relative and must pass Patchwork path and ignore rules.".into()],
        ),
        ["restore", "--staged", paths @ ..] if supported_restore_paths(paths) => (
            MappingKind::ShimSupported,
            vec!["exclude paths from pending changes".into()],
            Some("patchwork exclude <path>...".into()),
            vec!["patchwork.exclude".into()],
            vec!["This preserves Workloom files. Plain `git restore` file-discarding forms are unsupported.".into()],
        ),
        ["reset", "HEAD", "--", paths @ ..]
            if !paths.is_empty() && paths.iter().all(|path| !path.starts_with('-')) =>
        (
            MappingKind::ShimSupported,
            vec!["exclude paths from pending changes".into()],
            Some("patchwork exclude <path>...".into()),
            vec!["patchwork.exclude".into()],
            vec!["Only `git reset HEAD -- <paths>` is supported; other reset forms are unsupported.".into()],
        ),
        ["commit", "-m", message] if !message.is_empty() => (
            MappingKind::ShimSupported,
            vec!["record a revision".into()],
            Some("patchwork record -m <message> --expect-thread-tip <revision-id|empty>".into()),
            vec!["patchwork.record".into()],
            vec!["A Patchwork revision is not a Git commit object. Inspect status and supply the observed thread tip before recording.".into()],
        ),
        ["commit", "--message", message] if !message.is_empty() => (
            MappingKind::ShimSupported,
            vec!["record a revision".into()],
            Some("patchwork record -m <message> --expect-thread-tip <revision-id|empty>".into()),
            vec!["patchwork.record".into()],
            vec!["A Patchwork revision is not a Git commit object. Inspect status and supply the observed thread tip before recording.".into()],
        ),
        ["commit", flag] if flag.starts_with("--message=") && flag.len() > "--message=".len() => (
            MappingKind::ShimSupported,
            vec!["record a revision".into()],
            Some("patchwork record -m <message> --expect-thread-tip <revision-id|empty>".into()),
            vec!["patchwork.record".into()],
            vec!["A Patchwork revision is not a Git commit object. Inspect status and supply the observed thread tip before recording.".into()],
        ),
        ["log", rest @ ..] if supported_log(rest) => (
            MappingKind::ShimSupported,
            vec!["thread history".into(), "revision".into()],
            Some("patchwork history --summary --json --limit <count>".into()),
            vec!["patchwork.history".into()],
            vec!["History output and revision identifiers are native Patchwork data, not Git objects.".into()],
        ),
        ["log", count] if count.starts_with("--max-count=") => (
            MappingKind::ShimSupported,
            vec!["thread history".into(), "revision".into()],
            Some("patchwork history --summary --json --limit <count>".into()),
            vec!["patchwork.history".into()],
            vec!["History output and revision identifiers are native Patchwork data, not Git objects.".into()],
        ),
        ["branch"] | ["branch", "--list"] => (
            MappingKind::ShimSupported,
            vec!["thread".into()],
            Some("patchwork thread list --json".into()),
            vec!["patchwork.threads".into()],
            vec!["A thread is a named line through the Patchwork graph; it is not a Git branch ref.".into()],
        ),
        ["branch", "--show-current"] => (
            MappingKind::ShimSupported,
            vec!["active thread".into()],
            Some("patchwork.status --json".into()),
            vec!["patchwork.status".into()],
            vec!["The active thread is part of the bound Workloom's status.".into()],
        ),
        ["branch", "-r"] | ["branch", "--remotes"] => (
            MappingKind::ShimSupported,
            vec!["exchange peer tips".into()],
            Some("patchwork thread exchange peer list --json".into()),
            vec![],
            vec!["The MCP's first release does not expose peer exchange tools; use the native CLI.".into(), "Fetched peer tips do not move a local thread.".into()],
        ),
        ["branch", name] if !name.starts_with('-') => (
            MappingKind::ShimSupported,
            vec!["thread".into()],
            Some("patchwork thread create <name>".into()),
            vec![],
            vec!["Creating and activating a thread are separate operations. The MCP's first release exposes thread listing only.".into()],
        ),
        ["remote"] | ["remote", "-v"] | ["remote", "--verbose"] => (
            MappingKind::ShimSupported,
            vec!["exchange peers".into()],
            Some("patchwork thread exchange peer list --json".into()),
            vec![],
            vec!["The MCP's first release does not expose peer exchange tools; use the native CLI.".into()],
        ),
        ["remote", "show", name] if !name.starts_with('-') => (
            MappingKind::ShimSupported,
            vec!["exchange peer".into()],
            Some("patchwork thread exchange peer show <name> --json".into()),
            vec![],
            vec!["Peer configuration is Patchwork thread exchange state. The MCP's first release does not expose peer tools.".into()],
        ),
        ["fetch", peer] if !peer.starts_with('-') => (
            MappingKind::ShimSupported,
            vec!["prefetch exchange peer thread tips".into()],
            Some("patchwork thread exchange prefetch <peer>".into()),
            vec![],
            vec!["Prefetch updates exchange tips only; it does not change local thread pointers or Workloom files.".into(), "The MCP's first release does not expose exchange tools.".into()],
        ),
        ["fetch", peer, thread]
            if !peer.starts_with('-') && !thread.starts_with('-') =>
        (
            MappingKind::ShimSupported,
            vec!["prefetch exchange peer thread tips".into()],
            Some("patchwork thread exchange prefetch <peer> <thread>".into()),
            vec![],
            vec!["Prefetch updates exchange tips only; it does not change local thread pointers or Workloom files.".into(), "The MCP's first release does not expose exchange tools.".into()],
        ),
        ["push", rest @ ..] if supported_push(rest) => (
            MappingKind::ShimSupported,
            vec!["publish a thread to an exchange peer".into()],
            Some("patchwork thread exchange publish [thread] --peer <peer>".into()),
            vec![],
            vec!["Publication is fast-forward-only and uses Patchwork's concurrency guard. The MCP's first release does not expose exchange tools.".into()],
        ),
        ["switch", "-c", _name] | ["checkout", "-b", _name] => (
            MappingKind::ShimSupported,
            vec!["thread create".into(), "thread activate".into()],
            Some("patchwork thread create <name>, then activate it".into()),
            vec![],
            vec!["Creation and activation are separate operations; this requires a clean Workloom. The MCP's first release exposes thread listing only.".into()],
        ),
        ["checkout", "--", ..] => (
            MappingKind::Unsupported,
            vec![],
            None,
            vec![],
            vec!["File-restoring `git checkout -- <paths>` forms are unsupported; Patchwork does not provide a destructive file-restore alias.".into()],
        ),
        ["switch", name] | ["checkout", name] if !name.starts_with('-') => (
            MappingKind::ShimSupported,
            vec!["activate a thread".into()],
            Some("patchwork thread activate <name>".into()),
            vec![],
            vec!["The Workloom must be clean. File-restore forms of `checkout` are not this operation. The MCP's first release exposes thread listing only.".into()],
        ),
        ["switch"] | ["checkout"] => (
            MappingKind::Ambiguous,
            vec!["thread activation".into(), "Workloom file inspection".into()],
            None,
            vec![],
            vec!["Specify whether you mean activating a thread or restoring file content. File-restore forms are unsupported.".into()],
        ),
        ["merge", thread] if !thread.starts_with('-') => (
            MappingKind::ShimSupported,
            vec!["weave".into()],
            Some("patchwork weave preview <thread>, then patchwork weave apply <thread> --expect <fingerprint>".into()),
            vec![],
            vec!["Preview first and apply only with the preview's expected state. The MCP's first release does not expose weave tools.".into()],
        ),
        ["stash"] | ["stash", ..] => (
            MappingKind::Ambiguous,
            vec!["loom mark".into(), "trial loom".into()],
            None,
            vec![],
            vec!["Clarify whether you want to save and restore a Workloom state or start isolated alternative work. These use different Patchwork features.".into()],
        ),
        ["tag"] => (
            MappingKind::NativeWorkflowAnalogy,
            vec!["pattern label".into()],
            None,
            vec![],
            vec!["A pattern label describes a Patchwork revision; it is not a Git tag object. This MCP release does not expose label tools.".into()],
        ),
        ["worktree"] | ["worktree", "add", ..] => (
            MappingKind::NativeWorkflowAnalogy,
            vec!["Workloom".into()],
            Some("patchwork loom create --name <name> --from-thread <thread> --path <directory>".into()),
            vec![],
            vec!["A Workloom is an isolated task environment with Patchwork context, not a Git worktree. This MCP process is bound to one Workloom.".into()],
        ),
        ["pull"] | ["pull", ..] if intent.is_empty() => (
            MappingKind::Ambiguous,
            vec!["thread exchange receive".into(), "thread advance".into(), "weave".into()],
            None,
            vec![],
            vec!["Clarify whether you intend to receive remote history, advance a local thread, or combine histories. There is no single `pull` equivalent.".into()],
        ),
        ["pull"] | ["pull", ..] => (
            MappingKind::Partial,
            vec!["thread exchange receive".into(), "weave".into()],
            Some("patchwork thread exchange receive ...; optionally preview and apply a weave".into()),
            vec![],
            vec![format!("The suggested sequence is based on the stated intent ({intent}); verify the remote thread and local target before any change."), "The MCP's first release does not expose exchange or weave tools.".into()],
        ),
        ["rebase", ..] | ["cherry-pick", ..] if intent.contains("combine") || intent.contains("integrat") => (
            MappingKind::NativeWorkflowAnalogy,
            vec!["weave".into()],
            Some("patchwork weave preview <thread>, then patchwork weave apply <thread> --expect <fingerprint>".into()),
            vec![],
            vec!["A weave combines thread histories; it does not reproduce every Git rebase or cherry-pick behavior.".into()],
        ),
        ["rebase", ..] | ["cherry-pick", ..] | ["tag", ..] | ["worktree", ..] => (
            MappingKind::Unsupported,
            vec![],
            None,
            vec![],
            vec!["Patchwork has no direct equivalent for this command form. State the desired history result to identify a safe native workflow.".into()],
        ),
        ["rev-parse", "HEAD"] => (
            MappingKind::ShimSupported,
            vec!["active thread revision".into()],
            Some("patchwork status --json".into()),
            vec!["patchwork.status".into()],
            vec!["The returned revision ID is Patchwork-native, not a Git object ID; an unborn thread has no revision.".into()],
        ),
        ["rev-parse", "--show-toplevel"] => (
            MappingKind::ShimSupported,
            vec!["Workloom root".into()],
            Some("patchwork status --json".into()),
            vec!["patchwork.worklooms".into()],
            vec!["This MCP process is already bound to one Workloom; its context resource includes the configured Workloom path.".into()],
        ),
        ["rev-parse", "--show-prefix"] => (
            MappingKind::ShimSupported,
            vec!["path prefix within the Workloom".into()],
            None,
            vec![],
            vec!["The prefix is relative to the invocation directory, which this Workloom-bound MCP does not expose as a separate tool input.".into()],
        ),
        ["rev-parse", "--is-inside-work-tree"] => (
            MappingKind::ShimSupported,
            vec!["configured Workloom context".into()],
            None,
            vec![],
            vec!["The MCP server starts only after validating its configured Workloom.".into()],
        ),
        ["reset", ..] | ["restore", ..] => (
            MappingKind::Unsupported,
            vec![],
            None,
            vec![],
            vec!["Only `git reset HEAD -- <paths>` and `git restore --staged <paths>` are supported by the Git shim. Other forms are unsupported; they may discard or move Git state.".into()],
        ),
        _ => (
            MappingKind::Unsupported,
            vec![],
            None,
            vec![],
            vec!["The supplied Git command form is not in Patchwork's documented compatibility subset. Describe the intended result to find a native workflow.".into()],
        ),
    };

    let mut caveats = caveats;
    if has_directory_context {
        caveats.insert(0, "Leading `git -C <path>` or `git -C<path>` selects the directory for the shim command; this MCP instance remains bound to its configured Workloom.".into());
    }
    Mapping {
        git_input: original.to_owned(),
        mapping_kind: kind,
        patchwork_terms: terms,
        native_cli,
        mcp_tools,
        caveats,
        source: format!("{SOURCE}; MCP build {}", env!("CARGO_PKG_VERSION")),
    }
}

pub fn guide_document() -> Value {
    json!({
        "title": "Git equivalents in Patchwork",
        "schema_version": 1,
        "source": SOURCE,
        "rule": "Treat Git command input as a request for explanation only. Never execute it. Use Patchwork-native names for Patchwork operations.",
        "mapping_kinds": [
            {"name":"shim_supported","meaning":"The exact Git command form appears in Patchwork SUPPORT.md's optional Git command adapter table."},
            {"name":"native_workflow_analogy","meaning":"A Patchwork workflow can serve a similar intent, but its semantics or data model differ."},
            {"name":"partial","meaning":"Only part of the Git workflow maps; additional Patchwork steps or choices are needed."},
            {"name":"ambiguous","meaning":"The Git wording has multiple possible intents; ask before recommending a mutation."},
            {"name":"unsupported","meaning":"No documented Patchwork equivalent is known for this command form."}
        ],
        "examples": [
            explain("git status", None),
            explain("git diff", None),
            explain("git diff --cached", None),
            explain("git add src/main.rs", None),
            explain("git commit -m \"message\"", None),
            explain("git log --oneline", None),
            explain("git branch", None),
            explain("git switch feature", None),
            explain("git merge feature", None),
            explain("git fetch origin", None),
            explain("git push", None),
            explain("git pull", None),
            explain("git rev-parse HEAD", None),
            explain("git -C ../workloom status", None),
            explain("git stash", None),
            explain("git worktree add ../task", None),
            explain("git checkout -- src/main.rs", None)
        ],
        "terminology": {
            "thread": "A named line through the Patchwork history graph. Git branch is an analogy, not a native alias.",
            "Workloom": "An isolated task environment containing files and task context. Git worktree is an analogy, not a native alias.",
            "revision": "An immutable Patchwork history entry. Git commit is an analogy, not a Git object.",
            "record": "Create a Patchwork revision from included Workloom changes.",
            "include": "Select Workloom paths for inclusion in the next record.",
            "weave": "Combine compatible histories from threads after previewing and validating expected state.",
            "loom mark": "Save a recoverable Workloom state.",
            "trial loom": "Explore an alternative in an isolated Workloom before promoting it."
        },
        "boundaries": [
            "The optional Git shim is narrow. Consult the installed Patchwork capabilities and current SUPPORT.md for accepted exact forms.",
            "Git terminology belongs only in this comparison and at the compatibility boundary; use native Patchwork terms in tool calls and explanations.",
            "The MCP first release exposes status, diff, history, threads, Workloom context, verify, include, exclude, and record. Other mappings describe the native CLI and have no MCP tool yet."
        ]
    })
}

fn tokenize(input: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut escaped = false;
    for character in input.chars() {
        if escaped {
            current.push(character);
            escaped = false;
            continue;
        }
        match quote {
            Some(delimiter) if character == delimiter => quote = None,
            Some('"') if character == '\\' => escaped = true,
            Some(_) => current.push(character),
            None if matches!(character, '\'' | '"') => quote = Some(character),
            None if character.is_whitespace() => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            None => current.push(character),
        }
    }
    if escaped || quote.is_some() {
        return None;
    }
    if !current.is_empty() {
        words.push(current);
    }
    Some(words)
}

fn supported_status(arguments: &[&str]) -> bool {
    if arguments.is_empty() {
        return true;
    }
    let mut format = None;
    let mut branch = false;
    let mut untracked = true;
    for option in arguments {
        match *option {
            "--short" | "--porcelain" | "--porcelain=v1" if format.is_none() => {
                format = Some(*option);
            }
            "-sb" if format.is_none() && !branch => {
                format = Some("--short");
                branch = true;
            }
            "--branch" if !branch => branch = true,
            "--untracked-files=no" if untracked => untracked = false,
            _ => return false,
        }
    }
    format.is_some()
}

fn supported_diff(arguments: &[&str]) -> bool {
    let (mut cached, mut names_only, mut quiet, mut check) = (false, false, false, false);
    for option in arguments {
        match *option {
            "--cached" | "--staged" if !cached => cached = true,
            "--name-only" if !names_only => names_only = true,
            "--quiet" | "-q" if !quiet => quiet = true,
            "--check" if !check => check = true,
            _ => return false,
        }
    }
    !(check && (names_only || quiet)) && !(quiet && names_only)
}

fn supported_log(arguments: &[&str]) -> bool {
    let mut oneline = false;
    let mut limit = false;
    let mut index = 0;
    while index < arguments.len() {
        let argument = arguments[index];
        if argument == "--oneline" {
            if oneline {
                return false;
            }
            oneline = true;
            index += 1;
            continue;
        }
        let count = if matches!(argument, "-n" | "--max-count") {
            let Some(value) = arguments.get(index + 1) else {
                return false;
            };
            index += 2;
            *value
        } else if let Some(value) = argument.strip_prefix("--max-count=").or_else(|| {
            argument
                .strip_prefix("-n")
                .filter(|value| !value.is_empty())
        }) {
            index += 1;
            value
        } else {
            return false;
        };
        if limit || count.parse::<usize>().is_err() {
            return false;
        }
        limit = true;
    }
    true
}

fn supported_restore_paths(paths: &[&str]) -> bool {
    let paths = paths.strip_prefix(&["--"]).unwrap_or(paths);
    !paths.is_empty() && paths.iter().all(|path| !path.starts_with('-'))
}

fn supported_push(arguments: &[&str]) -> bool {
    let mut set_upstream = false;
    let mut positional = Vec::new();
    for argument in arguments {
        match *argument {
            "--set-upstream" | "-u" if !set_upstream => set_upstream = true,
            option if option.starts_with('-') => return false,
            value => positional.push(value),
        }
    }
    positional.len() <= 2
}
