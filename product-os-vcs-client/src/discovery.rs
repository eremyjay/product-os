use crate::{ClientConfig, Mode};
use std::{
    env,
    ffi::OsString,
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct Route {
    /// Working directory after processing Git's -C options.
    pub directory: PathBuf,
    /// Repository or creation destination used for configuration discovery.
    pub target_directory: PathBuf,
    pub config_path: Option<PathBuf>,
    pub config: Option<ClientConfig>,
    pub source: &'static str,
}

impl Route {
    pub fn mode(&self) -> Mode {
        self.config.as_ref().map_or(Mode::Git, |config| config.mode)
    }
}

/// Resolve the effective working directory and nearest configuration.
pub fn discover(args: &[OsString]) -> Result<Route, String> {
    let cwd = env::current_dir().map_err(|e| e.to_string())?;
    let (directory, git_dir, work_tree) = match effective_directory(&cwd, args) {
        Ok(context) => context,
        // Git produces the diagnostic for invalid -C arguments before executing a command.
        Err(_) => {
            return Ok(Route {
                directory: cwd.clone(),
                target_directory: cwd,
                config_path: None,
                config: None,
                source: "invalid_git_directory",
            })
        }
    };
    let destination = match creation_destination(args) {
        Ok(destination) => destination,
        Err(error) if git_dir.is_none() && work_tree.is_none() => {
            return git_creation_fallback(directory, args, error)
        }
        Err(error) => return Err(error),
    };
    let absolute = |path: PathBuf| {
        if path.is_absolute() {
            path
        } else {
            directory.join(path)
        }
    };
    let secondary = if work_tree.is_some() {
        git_dir
            .as_ref()
            .map(|path| resolve_allow_missing(&worktree_for_git_dir(&absolute(path.clone()))))
            .transpose()?
    } else {
        None
    };
    let mut other_targets = Vec::new();
    if git_dir.is_some() || work_tree.is_some() {
        if let Some(path) = &destination {
            other_targets.push(absolute(path.clone()));
        }
    }
    if let Some(view) = (crate::GitRequest {
        arguments: args.to_vec(),
    })
    .command_view()
    {
        if view.command == "init" || view.command == "clone" {
            let mut options = view.arguments.iter();
            while let Some(option) = options.next() {
                if option == "--" {
                    break;
                }
                if option == "--separate-git-dir" {
                    if let Some(path) = options.next() {
                        other_targets.push(absolute(PathBuf::from(path)));
                    }
                } else if let Some(path) = option
                    .to_str()
                    .and_then(|s| s.strip_prefix("--separate-git-dir="))
                {
                    other_targets.push(absolute(PathBuf::from(path)));
                }
            }
        }
    }
    let selected = if let Some(path) = work_tree {
        absolute(path)
    } else if let Some(path) = git_dir {
        worktree_for_git_dir(&absolute(path))
    } else if let Some(path) = destination {
        absolute(path)
    } else {
        directory.clone()
    };
    let selected = resolve_allow_missing(&selected)?;
    let route = route_for_target(directory.clone(), selected.clone())?;
    if let Some(secondary) = secondary.filter(|path| path != &selected) {
        let other = route_for_target(directory.clone(), secondary)?;
        if route.mode() != Mode::Git || other.mode() != Mode::Git {
            return Err("Git directory and worktree select different routing targets; refusing an ambiguous request".into());
        }
    }
    for target in other_targets {
        let target = resolve_allow_missing(&target)?;
        if target != selected {
            let other = route_for_target(directory.clone(), target)?;
            if route.mode() != Mode::Git || other.mode() != Mode::Git {
                return Err("creation targets select different routing modes; refusing an ambiguous request".into());
            }
        }
    }
    Ok(route)
}

// Preserve Git's evolving creation options when every plausible destination
// routes to Git. Any non-Git candidate makes the request ambiguous.
fn git_creation_fallback(
    directory: PathBuf,
    args: &[OsString],
    error: String,
) -> Result<Route, String> {
    let route = route_for_target(directory.clone(), directory.clone())?;
    if route.mode() != Mode::Git {
        return Err(error);
    }
    for arg in args {
        let Some(text) = arg.to_str() else {
            return Err(error);
        };
        let value = if let Some((_, value)) = text.split_once('=') {
            value
        } else {
            text
        };
        if value.is_empty() || value.starts_with('-') {
            continue;
        }
        let mut candidates = vec![directory.join(value)];
        if let Some(name) = value.trim_end_matches('/').rsplit(['/', ':']).next() {
            let name = name.strip_suffix(".git").unwrap_or(name);
            if !name.is_empty() && name != "." && name != ".." {
                candidates.push(directory.join(name));
                candidates.push(directory.join(format!("{name}.git")));
            }
        }
        for candidate in candidates {
            let candidate = resolve_allow_missing(&candidate)?;
            if route_for_target(directory.clone(), candidate)?.mode() != Mode::Git {
                return Err(error);
            }
        }
    }
    Ok(route)
}

fn route_for_target(directory: PathBuf, selected: PathBuf) -> Result<Route, String> {
    if let Some((config, path)) = crate::config::user_override(&selected)? {
        return apply_mode_override(Route {
            directory,
            target_directory: selected,
            config_path: Some(path),
            config: Some(config),
            source: "user",
        });
    }
    let mut at = Some(selected.as_path());
    while let Some(path) = at {
        if discovery_boundary(path, &selected) {
            break;
        }
        let candidate = path.join(".patchwork-client.toml");
        match fs::read_to_string(&candidate) {
            Ok(text) => {
                let config = ClientConfig::parse(&text)
                    .map_err(|e| format!("{}: {e}", candidate.display()))?;
                return apply_mode_override(Route {
                    directory,
                    target_directory: selected.clone(),
                    config_path: Some(candidate),
                    config: Some(config),
                    source: "repository",
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", candidate.display())),
        }
        if path.join(".git").exists() || path.join(".patchwork").exists() || is_bare(path) {
            break;
        }
        at = path.parent();
    }
    apply_mode_override(Route {
        directory,
        target_directory: selected,
        config_path: None,
        config: None,
        source: "default",
    })
}

fn apply_mode_override(mut route: Route) -> Result<Route, String> {
    if let Some(mode) = crate::config::mode_override()? {
        let config = route
            .config
            .get_or_insert_with(|| ClientConfig::for_mode(mode));
        config.mode = mode;
        config.authority = (mode == Mode::Dual).then(|| "git".into());
        route.source = "environment";
    }
    Ok(route)
}

fn is_bare(path: &Path) -> bool {
    path.join("HEAD").is_file() && path.join("objects").is_dir() && path.join("refs").is_dir()
}

fn worktree_for_git_dir(path: &Path) -> PathBuf {
    if path.file_name().is_some_and(|name| name == ".git") {
        return path.parent().unwrap_or(path).to_path_buf();
    }
    if let Ok(link) = fs::read_to_string(path.join("gitdir")) {
        let link = PathBuf::from(link.trim());
        let link = if link.is_absolute() {
            link
        } else {
            path.join(link)
        };
        if link.file_name().is_some_and(|name| name == ".git") {
            return link.parent().unwrap_or(&link).to_path_buf();
        }
    }
    path.to_path_buf()
}

// Resolve existing symlinks before applying remaining missing components.
fn resolve_allow_missing(path: &Path) -> Result<PathBuf, String> {
    let mut resolved = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            other => {
                resolved.push(other.as_os_str());
                match fs::symlink_metadata(&resolved) {
                    Ok(_) => {
                        resolved = resolved
                            .canonicalize()
                            .map_err(|e| format!("{}: {e}", resolved.display()))?;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(format!("{}: {e}", resolved.display())),
                }
            }
        }
    }
    Ok(resolved)
}

fn discovery_boundary(path: &Path, selected: &Path) -> bool {
    let at_ceiling = env::var_os("GIT_CEILING_DIRECTORIES").is_some_and(|value| {
        env::split_paths(&value)
            .filter(|p| p.is_absolute())
            .any(|p| p.canonicalize().ok().as_deref() == Some(path))
    });
    if at_ceiling && path != selected {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if env::var_os("GIT_DISCOVERY_ACROSS_FILESYSTEM").is_none() {
            if let (Ok(current), Ok(start)) = (
                fs::metadata(path),
                fs::metadata(
                    selected
                        .ancestors()
                        .find(|p| p.exists())
                        .unwrap_or(selected),
                ),
            ) {
                return current.dev() != start.dev();
            }
        }
    }
    false
}

// Route creation commands by destination, including directories that do not
// exist yet. Unknown options can make the destination ambiguous.
fn creation_destination(args: &[OsString]) -> Result<Option<PathBuf>, String> {
    let mut index = 0;
    while let Some(arg) = args.get(index).and_then(|a| a.to_str()) {
        if matches!(
            arg,
            "-C" | "-c" | "--git-dir" | "--work-tree" | "--config-env"
        ) {
            index += 2;
        } else if arg.starts_with('-') {
            index += 1;
        } else {
            break;
        }
    }
    let Some(command @ ("init" | "clone")) = args.get(index).and_then(|a| a.to_str()) else {
        return Ok(None);
    };
    index += 1;
    let mut positional = Vec::new();
    let mut options = true;
    let mut bare = false;
    while let Some(arg) = args.get(index) {
        let text = arg.to_str();
        if options && text == Some("--") {
            options = false;
            index += 1;
            continue;
        }
        if options && text.is_some_and(|s| s.starts_with('-')) {
            let flag = text.unwrap();
            if matches!(flag, "--bare" | "--mirror") {
                bare = true;
            }
            if flag == "--no-bare" {
                bare = false;
            }
            let takes_value = matches!(
                (command, flag),
                (
                    "init",
                    "-b" | "--initial-branch"
                        | "--template"
                        | "--object-format"
                        | "--ref-format"
                        | "--separate-git-dir"
                ) | (
                    "clone",
                    "-b" | "--branch"
                        | "-o"
                        | "--origin"
                        | "--depth"
                        | "--filter"
                        | "--reference"
                        | "--template"
                        | "--reference-if-able"
                        | "--separate-git-dir"
                        | "--ref-format"
                        | "-c"
                        | "--config"
                        | "-j"
                        | "--jobs"
                        | "-u"
                        | "--upload-pack"
                        | "--revision"
                        | "--shallow-since"
                        | "--shallow-exclude"
                        | "--server-option"
                        | "--bundle-uri"
                )
            );
            let known = takes_value
                || matches!(
                    flag,
                    "-q" | "--quiet"
                        | "-v"
                        | "--verbose"
                        | "--bare"
                        | "--no-bare"
                        | "--mirror"
                        | "--no-checkout"
                        | "-n"
                        | "--single-branch"
                        | "--no-single-branch"
                        | "--local"
                        | "--no-local"
                        | "--shared"
                        | "--no-hardlinks"
                        | "--recurse-submodules"
                        | "--no-recurse-submodules"
                        | "--sparse"
                        | "--no-tags"
                        | "--progress"
                )
                || matches!(
                    flag,
                    "-l" | "-s"
                        | "-4"
                        | "-6"
                        | "--checkout"
                        | "--reject-shallow"
                        | "--no-reject-shallow"
                        | "--hardlinks"
                        | "--no-shared"
                        | "--no-template"
                        | "--dissociate"
                        | "--tags"
                        | "--shallow-submodules"
                        | "--remote-submodules"
                        | "--also-filter-submodules"
                        | "--recursive"
                        | "--no-recursive"
                )
                || [
                    "--initial-branch=",
                    "--template=",
                    "--shared=",
                    "--object-format=",
                    "--ref-format=",
                    "--branch=",
                    "--origin=",
                    "--depth=",
                    "--filter=",
                    "--reference=",
                    "--recurse-submodules=",
                    "--separate-git-dir=",
                    "--revision=",
                    "--shallow-since=",
                    "--shallow-exclude=",
                    "--server-option=",
                    "--bundle-uri=",
                    "--config=",
                    "--jobs=",
                    "--upload-pack=",
                    "--reference-if-able=",
                ]
                .iter()
                .any(|p| flag.starts_with(p));
            if !known {
                return Err(format!("cannot safely route {command} with option {flag}; specify a supported destination form"));
            }
            if takes_value && args.get(index + 1).is_none() {
                return Err(format!("{flag} requires a value"));
            }
            index += if takes_value { 2 } else { 1 };
        } else {
            positional.push(PathBuf::from(arg));
            index += 1;
        }
    }
    match (command, positional.as_slice()) {
        ("init", []) => Ok(None),
        ("init", [path]) => Ok(Some(path.clone())),
        ("clone", [_, path]) => Ok(Some(path.clone())),
        ("clone", [source]) => {
            let name = source
                .to_str()
                .and_then(|s| s.trim_end_matches('/').rsplit(['/', ':']).next())
                .map(|s| s.strip_suffix(".git").unwrap_or(s))
                .filter(|s| !s.is_empty() && *s != "." && *s != "..")
                .ok_or("cannot determine clone destination; specify it explicitly")?;
            Ok(Some(PathBuf::from(if bare {
                format!("{name}.git")
            } else {
                name.to_owned()
            })))
        }
        _ => Err(format!("cannot determine {command} destination")),
    }
}

fn effective_directory(
    cwd: &Path,
    args: &[OsString],
) -> Result<(PathBuf, Option<PathBuf>, Option<PathBuf>), String> {
    let mut directory = cwd.to_path_buf();
    let mut git_dir = env::var_os("GIT_DIR").map(PathBuf::from);
    let mut work_tree = env::var_os("GIT_WORK_TREE").map(PathBuf::from);
    let mut bare = false;
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        if arg == "-C" {
            let value = args.get(index + 1).ok_or("git -C requires a directory")?;
            if !value.is_empty() {
                directory.push(value);
                directory = directory.canonicalize().map_err(|e| e.to_string())?;
                if !directory.is_dir() {
                    return Err("-C target is not a directory".into());
                }
            }
            index += 2;
        } else if arg == "--git-dir" || arg == "--work-tree" {
            let value = args
                .get(index + 1)
                .ok_or("missing Git directory argument")?;
            if arg == "--git-dir" {
                git_dir = Some(PathBuf::from(value));
            } else {
                work_tree = Some(PathBuf::from(value));
            }
            index += 2;
        } else if let Some(value) = arg.to_str().and_then(|s| s.strip_prefix("--git-dir=")) {
            git_dir = Some(PathBuf::from(value));
            index += 1;
        } else if let Some(value) = arg.to_str().and_then(|s| s.strip_prefix("--work-tree=")) {
            work_tree = Some(PathBuf::from(value));
            index += 1;
        } else if arg == "-c" || arg == "--config-env" {
            index += 2;
        } else if arg == "--bare" {
            bare = true;
            index += 1;
        } else if arg.to_str().is_some_and(|s| {
            s.starts_with("--config-env=")
                || s.starts_with("--namespace=")
                || matches!(
                    s,
                    "--no-pager"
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
        }) {
            index += 1;
        } else {
            break;
        }
    }
    if bare && git_dir.is_none() {
        git_dir = Some(directory.clone());
    }
    Ok((directory, git_dir, work_tree))
}
