use crate::Route;
use product_os_patchwork::workloom::{DiffFormat, Workloom};
use std::{
    env,
    ffi::OsString,
    fmt::Write,
    path::{Component, Path, PathBuf},
};

/// Supported native operations, parsed before opening or mutating a Workloom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeCommand {
    Initialize {
        destination: PathBuf,
        quiet: bool,
    },
    Clone {
        source: PathBuf,
        destination: PathBuf,
        quiet: bool,
    },
    Status {
        short: bool,
        branch: bool,
        untracked: bool,
        all: bool,
        nul: bool,
    },
    Diff {
        staged: bool,
        format: NativeDiffFormat,
        exit_code: bool,
        paths: Vec<String>,
    },
    Include {
        paths: Vec<String>,
    },
    IncludeAll,
    Unstage {
        paths: Vec<String>,
    },
    Record {
        message: String,
    },
    History {
        oneline: bool,
        limit: usize,
    },
    BranchList {
        current_only: bool,
    },
    BranchCreate {
        name: String,
    },
    Switch {
        name: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeDiffFormat {
    Patch,
    Names,
    Quiet,
}

impl NativeCommand {
    pub fn is_mutation(&self) -> bool {
        matches!(
            self,
            Self::Initialize { .. }
                | Self::Clone { .. }
                | Self::Include { .. }
                | Self::IncludeAll
                | Self::Unstage { .. }
                | Self::Record { .. }
                | Self::BranchCreate { .. }
                | Self::Switch { .. }
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeRequest {
    pub root: PathBuf,
    pub command: NativeCommand,
}

pub(crate) struct NativeOutput {
    pub output: String,
    pub diagnostics: Option<String>,
    pub exit_code: i32,
}

pub(crate) fn prepare(route: &Route, args: &[OsString]) -> Result<NativeRequest, String> {
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
    ] {
        if env::var_os(key).is_some() {
            return Err(format!("{key} is unsupported in Patchwork mode"));
        }
    }
    let mut index = 0;
    while args.get(index).is_some_and(|arg| arg == "-C") {
        index += 2;
    }
    let rest = args.get(index..).ok_or("missing -C directory")?;
    let command = rest
        .first()
        .and_then(|s| s.to_str())
        .ok_or("a supported Git command is required")?;
    let options = rest[1..]
        .iter()
        .map(|s| {
            s.to_str()
                .map(str::to_owned)
                .ok_or_else(|| "Patchwork commands require UTF-8 arguments".to_owned())
        })
        .collect::<Result<Vec<_>, _>>()?;

    if command == "init" {
        let (quiet, positional) = creation_options(&options)?;
        if positional.len() > 1 {
            return Err("git init accepts at most one destination".into());
        }
        let destination = route.target_directory.clone();
        return Ok(NativeRequest {
            root: destination.clone(),
            command: NativeCommand::Initialize { destination, quiet },
        });
    }
    if command == "clone" {
        let (quiet, positional) = creation_options(&options)?;
        let ([source] | [source, _]) = positional.as_slice() else {
            return Err("git clone requires a local Workloom and an optional destination".into());
        };
        if source.contains("://") || source.contains(':') {
            return Err("Patchwork clone currently supports local filesystem sources only".into());
        }
        let source = route
            .directory
            .join(source)
            .canonicalize()
            .map_err(|e| format!("invalid local clone source: {e}"))?;
        let destination = route.target_directory.clone();
        return Ok(NativeRequest {
            root: destination.clone(),
            command: NativeCommand::Clone {
                source,
                destination,
                quiet,
            },
        });
    }

    let root = route
        .directory
        .ancestors()
        .find_map(|p| {
            if p.join(".patchwork/format.json").is_file() {
                Some(Ok(p.to_path_buf()))
            } else if p.join(".git").exists() {
                Some(Err(
                    "no Patchwork Workloom found for this directory".to_owned()
                ))
            } else {
                None
            }
        })
        .transpose()?
        .ok_or("no Patchwork Workloom found for this directory")?;
    let paths = |values: &[String]| {
        values
            .iter()
            .map(|path| relative_path(&root, &route.directory, path))
            .collect::<Result<Vec<_>, _>>()
    };
    let parsed = match command {
        "status" => {
            let mut short = false;
            let mut branch = false;
            let mut untracked = true;
            let mut all = false;
            let mut nul = false;
            for option in &options {
                match option.as_str() {
                    "-s" | "--short" | "--porcelain" | "--porcelain=v1" if !short => short = true,
                    "-sb" | "-bs" if !short && !branch => {
                        short = true;
                        branch = true;
                    }
                    "-b" | "--branch" if !branch => branch = true,
                    "-z" if !nul => {
                        nul = true;
                        short = true;
                    }
                    "-uno" | "--untracked-files=no" if untracked => untracked = false,
                    "-uall" | "--untracked-files=all" if untracked && !all => all = true,
                    _ => return Err(format!("unsupported Patchwork git status option: {option}")),
                }
            }
            NativeCommand::Status {
                short,
                branch,
                untracked,
                all,
                nul,
            }
        }
        "diff" => {
            let mut staged = false;
            let mut format = NativeDiffFormat::Patch;
            let mut exit_code = false;
            let mut path_start = options.len();
            for (i, option) in options.iter().enumerate() {
                match option.as_str() {
                    "--" => {
                        path_start = i + 1;
                        break;
                    }
                    "--cached" | "--staged" if !staged => staged = true,
                    "--name-only" if format == NativeDiffFormat::Patch => {
                        format = NativeDiffFormat::Names
                    }
                    "--quiet" if format == NativeDiffFormat::Patch => {
                        format = NativeDiffFormat::Quiet;
                        exit_code = true;
                    }
                    "--exit-code" if !exit_code => exit_code = true,
                    _ => return Err(format!("unsupported Patchwork git diff option: {option}")),
                }
            }
            let mut selected = paths(&options[path_start..])?;
            if selected.iter().any(|p| p == ".") {
                selected.clear();
            }
            NativeCommand::Diff {
                staged,
                format,
                exit_code,
                paths: selected,
            }
        }
        "add" if matches!(options.as_slice(), [flag] if flag == "-A" || flag == "--all") => {
            NativeCommand::IncludeAll
        }
        "add" => {
            let (values, explicit) = path_arguments(&options)?;
            if values.is_empty() || (!explicit && values.iter().any(|p| p.starts_with('-'))) {
                return Err("git add requires paths or --all".into());
            }
            NativeCommand::Include {
                paths: paths(values)?,
            }
        }
        "restore" | "reset" => {
            let expected = if command == "restore" {
                "--staged"
            } else {
                "HEAD"
            };
            let values = if options.first().is_some_and(|o| o == expected) {
                &options[1..]
            } else {
                return Err(
                    "only git restore --staged or git reset HEAD with explicit paths is supported"
                        .into(),
                );
            };
            let (values, explicit) = path_arguments(values)?;
            if values.is_empty() || (!explicit && values.iter().any(|p| p.starts_with('-'))) {
                return Err("unstaging requires explicit paths".into());
            }
            let selected = paths(values)?;
            NativeCommand::Unstage { paths: selected }
        }
        "commit" => {
            let message = match options.as_slice() {
                [flag, message] if flag == "-m" || flag == "--message" => message.clone(),
                [option] if option.starts_with("--message=") => option[10..].to_owned(),
                _ => return Err("Patchwork git commit requires -m <message>".into()),
            };
            if message.trim().is_empty() {
                return Err("commit message must not be empty".into());
            }
            NativeCommand::Record { message }
        }
        "log" => {
            let (oneline, limit) = log_options(&options)?;
            NativeCommand::History { oneline, limit }
        }
        "branch" => match options.as_slice() {
            [] => NativeCommand::BranchList {
                current_only: false,
            },
            [flag] if flag == "--list" => NativeCommand::BranchList {
                current_only: false,
            },
            [flag] if flag == "--show-current" => NativeCommand::BranchList { current_only: true },
            [name] if !name.starts_with('-') => {
                validate_name(name)?;
                NativeCommand::BranchCreate { name: name.clone() }
            }
            _ => return Err("unsupported Patchwork git branch form".into()),
        },
        "switch" | "checkout" => match options.as_slice() {
            [name] if !name.starts_with('-') => {
                validate_name(name)?;
                NativeCommand::Switch { name: name.clone() }
            }
            _ => return Err("only switching to an existing Patchwork branch is supported".into()),
        },
        _ => {
            return Err(format!(
                "git {command} with these arguments is unsupported in Patchwork mode"
            ))
        }
    };
    Ok(NativeRequest {
        root,
        command: parsed,
    })
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 96
        || name == "."
        || name == ".."
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err("invalid Patchwork branch name".into());
    }
    Ok(())
}

pub(crate) fn creation_options(options: &[String]) -> Result<(bool, Vec<String>), String> {
    let mut quiet = false;
    let mut positional = Vec::new();
    let mut flags = true;
    for option in options {
        if flags && option == "--" {
            flags = false;
        } else if flags && matches!(option.as_str(), "-q" | "--quiet") && !quiet {
            quiet = true;
        } else if flags && option.starts_with('-') {
            return Err(format!("unsupported Patchwork creation option: {option}"));
        } else {
            positional.push(option.clone());
        }
    }
    Ok((quiet, positional))
}

fn path_arguments(options: &[String]) -> Result<(&[String], bool), String> {
    if options.first().is_some_and(|p| p == "--") {
        Ok((&options[1..], true))
    } else {
        Ok((options, false))
    }
}

pub(crate) fn execute(request: &NativeRequest) -> Result<NativeOutput, String> {
    let mut output = String::new();
    let mut diagnostics = None;
    let mut exit_code = 0;
    match &request.command {
        NativeCommand::Initialize { destination, quiet } => {
            Workloom::initialize_at(destination)?;
            if !quiet {
                writeln!(
                    output,
                    "Initialized empty Patchwork repository in {}",
                    destination.display()
                )
                .unwrap();
            }
        }
        NativeCommand::Clone {
            source,
            destination,
            quiet,
        } => {
            Workloom::clone_local(source, destination)?;
            if !quiet {
                diagnostics = Some(format!(
                    "Cloned Patchwork repository into '{}'\n",
                    destination.display()
                ));
            }
        }
        command => {
            let loom = Workloom::open(&request.root)?;
            match command {
                NativeCommand::Status {
                    short,
                    branch,
                    untracked,
                    all,
                    nul,
                } => {
                    if *short {
                        output = loom.short_status(*branch, *untracked, *all, *nul)?;
                    } else {
                        let status = loom.status()?;
                        writeln!(output, "On branch {}", status.thread).unwrap();
                        if status.thread_revision.is_none() {
                            writeln!(output, "\nNo commits yet").unwrap();
                        }
                        if status.stale {
                            writeln!(
                                output,
                                "Workloom is behind its thread; run patchwork loom sync."
                            )
                            .unwrap();
                        }
                        for (heading, paths) in [
                            ("Changes to be committed", &status.pending),
                            ("Changes not staged for commit", &status.modified),
                            ("Untracked files", &status.unrecorded),
                        ] {
                            if !paths.is_empty() && (*untracked || heading != "Untracked files") {
                                writeln!(output, "\n{heading}:").unwrap();
                                for path in paths {
                                    writeln!(output, "\t{path}").unwrap();
                                }
                            }
                        }
                        if status.pending.is_empty()
                            && status.modified.is_empty()
                            && (!*untracked || status.unrecorded.is_empty())
                        {
                            writeln!(output, "\nnothing to commit, working tree clean").unwrap();
                        }
                    }
                }
                NativeCommand::Diff {
                    staged,
                    format,
                    exit_code: report_exit,
                    paths,
                } => {
                    let format = match format {
                        NativeDiffFormat::Patch => DiffFormat::Patch,
                        NativeDiffFormat::Names => DiffFormat::Names,
                        NativeDiffFormat::Quiet => DiffFormat::Quiet,
                    };
                    let diff = loom.diff(*staged, paths, format)?;
                    output = diff.output;
                    if *report_exit && diff.changed {
                        exit_code = 1;
                    }
                }
                NativeCommand::Include { paths } => loom.include_paths(paths)?,
                NativeCommand::IncludeAll => loom.include_all()?,
                NativeCommand::Unstage { paths } => loom.unstage(paths)?,
                NativeCommand::Record { message } => {
                    let status = loom.status()?;
                    let revision = loom.record(message, status.thread_revision.as_deref())?;
                    writeln!(
                        output,
                        "[{} {}] {message}",
                        status.thread,
                        &revision[..12.min(revision.len())]
                    )
                    .unwrap();
                }
                NativeCommand::History { oneline, limit } => {
                    for revision in loom.history(*limit)? {
                        if *oneline {
                            writeln!(
                                output,
                                "{} {}",
                                &revision.id[..revision.id.len().min(12)],
                                revision.message.lines().next().unwrap_or("")
                            )
                            .unwrap();
                        } else {
                            writeln!(
                                output,
                                "commit {}\nDate: {}\n\n    {}\n",
                                revision.id, revision.timestamp, revision.message
                            )
                            .unwrap();
                        }
                    }
                }
                NativeCommand::BranchList { current_only } => {
                    let active = loom.status()?.thread;
                    if *current_only {
                        writeln!(output, "{active}").unwrap();
                    } else {
                        for (name, _) in loom.threads()? {
                            writeln!(output, "{} {name}", if name == active { "*" } else { " " })
                                .unwrap();
                        }
                    }
                }
                NativeCommand::BranchCreate { name } => {
                    let tip = loom.status()?.thread_revision;
                    loom.create_thread(name, tip.as_deref())?;
                }
                NativeCommand::Switch { name } => {
                    let tip = loom.status()?.thread_revision;
                    loom.activate_thread(name, tip.as_deref())?;
                    diagnostics = Some(format!("Switched to branch '{name}'\n"));
                }
                NativeCommand::Initialize { .. } | NativeCommand::Clone { .. } => unreachable!(),
            }
        }
    }
    Ok(NativeOutput {
        output,
        diagnostics,
        exit_code,
    })
}

fn log_options(options: &[String]) -> Result<(bool, usize), String> {
    let mut oneline = false;
    let mut limit = None;
    let mut index = 0;
    while index < options.len() {
        let option = options[index].as_str();
        if option == "--oneline" && !oneline {
            oneline = true;
        } else {
            let value = if option == "-n" || option == "--max-count" {
                index += 1;
                options
                    .get(index)
                    .map(String::as_str)
                    .ok_or("log count requires a value")?
            } else if let Some(value) = option.strip_prefix("--max-count=") {
                value
            } else if let Some(value) = option.strip_prefix("-n").filter(|v| !v.is_empty()) {
                value
            } else {
                return Err("unsupported Patchwork git log option".into());
            };
            let count = value.parse::<usize>().map_err(|_| "invalid log count")?;
            if !(1..=10_000).contains(&count) || limit.replace(count).is_some() {
                return Err("log accepts one count between 1 and 10000".into());
            }
        }
        index += 1;
    }
    Ok((oneline, limit.unwrap_or(10_000)))
}

fn relative_path(root: &Path, cwd: &Path, value: &str) -> Result<String, String> {
    if value.contains(['*', '?', '[', ']', '\\', ':']) {
        return Err("Git pathspec magic and escaped paths are unsupported".into());
    }
    let input = Path::new(value);
    if input.is_absolute() {
        return Err("Patchwork paths must be relative".into());
    }
    let mut full = cwd.to_path_buf();
    for component in input.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => full.push(part),
            Component::ParentDir => {
                full.pop();
            }
            _ => return Err("invalid path".into()),
        }
    }
    let relative = full
        .strip_prefix(root)
        .map_err(|_| "path escapes the Workloom")?;
    if relative.as_os_str().is_empty() {
        return Ok(".".into());
    }
    relative
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| "paths must be UTF-8".into())
}
