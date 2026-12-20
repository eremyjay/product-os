//! Coordinated remote operations. Receipts are durable and writes are never
//! repeated until the destination has been inspected.
use crate::{dual, git, Route};
use product_os_patchwork::{
    git_coordination as native,
    workloom::{ExchangePeer, Workloom},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::mpsc,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemoteKind {
    Push,
    Fetch,
    Pull,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteRequest {
    pub root: PathBuf,
    pub kind: RemoteKind,
    pub remote: String,
    pub peer: String,
    pub publish_git: bool,
    pub publish_patchwork: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Outcome {
    Pending,
    Unknown,
    Succeeded,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Receipt {
    version: u32,
    id: String,
    kind: RemoteKind,
    remote: String,
    peer: String,
    git_endpoint: String,
    peer_endpoint: String,
    branch: String,
    thread: String,
    git_target: Option<String>,
    patchwork_target: Option<String>,
    git_expected: Option<String>,
    patchwork_expected: Option<String>,
    git: Option<Outcome>,
    patchwork: Option<Outcome>,
    integrating: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Observation {
    git: Option<String>,
    patchwork: Option<String>,
    relation: String,
}

fn dir(root: &Path) -> PathBuf {
    root.join(".patchwork/adapters/git")
}
fn journal(root: &Path) -> PathBuf {
    dir(root).join("remote-operation.json")
}
fn observation(root: &Path) -> PathBuf {
    dir(root).join("remote-observation.json")
}

fn archive(root: &Path, receipt: &Receipt) -> Result<(), String> {
    if !receipt.id.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
        return Err("invalid receipt ID".into());
    }
    let receipts = dir(root).join("remote-receipts");
    fs::create_dir_all(&receipts).map_err(|e| e.to_string())?;
    dual::save(
        &receipts.join(format!("receipt-{}.json", receipt.id)),
        receipt,
    )?;
    let mut entries = fs::read_dir(&receipts)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_prefix("receipt-"))
                .and_then(|n| n.strip_suffix(".json"))
                .is_some_and(|id| {
                    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit() || b == b'-')
                })
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok());
    let excess = entries.len().saturating_sub(20);
    for path in entries.into_iter().take(excess) {
        if let Some(old) = read::<Receipt>(&path)? {
            cleanup_checkpoint(root, &old)?;
        }
        dual::remove(&path)?;
    }
    Ok(())
}

fn checkpoint_path(root: &Path, r: &Receipt) -> PathBuf {
    dir(root).join("checkpoints").join(&r.id)
}

fn checkpoint_ref(r: &Receipt) -> String {
    format!("refs/patchwork/checkpoints/{}/head", r.id)
}

fn cleanup_checkpoint(root: &Path, r: &Receipt) -> Result<(), String> {
    if r.id.is_empty() || !r.id.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
        return Err("invalid receipt ID".into());
    }
    let path = checkpoint_path(root, r);
    if !path.exists() {
        return Ok(());
    }
    if let Some(head) = r.git_target.as_deref() {
        let exe = git::real_git()?;
        let reference = checkpoint_ref(r);
        if command(&exe, root, &["rev-parse", "--verify", &reference])?
            .status
            .success()
        {
            checked(
                &exe,
                root,
                &[
                    "-c",
                    "core.hooksPath=/dev/null",
                    "update-ref",
                    "-d",
                    &reference,
                    head,
                ],
            )?;
        }
    }
    fs::remove_dir_all(path).map_err(|e| e.to_string())
}

/// Preserve the original index and affected working files before a fast-forward.
#[cfg(unix)]
fn checkpoint(root: &Path, exe: &Path, r: &Receipt, target: &str) -> Result<(), String> {
    use std::os::unix::{ffi::OsStrExt, fs::OpenOptionsExt};
    if !r.id.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
        return Err("invalid operation ID".into());
    }
    let head = r
        .git_target
        .as_deref()
        .ok_or("checkpoint requires an existing HEAD")?;
    let path = checkpoint_path(root, r);
    let parent = path.parent().ok_or("invalid checkpoint path")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    if !path.exists() {
        let temp = parent.join(format!(".{}-partial", r.id));
        if temp.exists() {
            fs::remove_dir_all(&temp).map_err(|e| e.to_string())?;
        }
        let mut builder = fs::DirBuilder::new();
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&temp).map_err(|e| e.to_string())?;
        let index = checked(
            exe,
            root,
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
        )?;
        let index = Path::new(&index);
        if !fs::symlink_metadata(index)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_file()
        {
            return Err("Git index is not a regular file".into());
        }
        fs::copy(index, temp.join("index")).map_err(|e| e.to_string())?;
        File::open(temp.join("index"))
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        let output = command(
            exe,
            root,
            &[
                "diff-tree",
                "--no-commit-id",
                "--no-ext-diff",
                "--no-renames",
                "--name-only",
                "-r",
                "-z",
                head,
                target,
            ],
        )?;
        if !output.status.success() {
            return Err("cannot enumerate checkpoint paths".into());
        }
        let mut entries = Vec::new();
        for name in output.stdout.split(|b| *b == 0).filter(|s| !s.is_empty()) {
            let name = std::str::from_utf8(name).map_err(|_| "checkpoint paths must be UTF-8")?;
            let relative = Path::new(name);
            if relative
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err("unsafe checkpoint path".into());
            }
            let mut current = root.to_path_buf();
            if let Some(parent) = relative.parent() {
                for component in parent.components() {
                    current.push(component);
                    match fs::symlink_metadata(&current) {
                        Ok(m) if !m.file_type().is_dir() => {
                            return Err("checkpoint path has a non-directory ancestor".into())
                        }
                        Ok(_) => (),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                        Err(e) => return Err(e.to_string()),
                    }
                }
            }
            let source = root.join(relative);
            let data = temp.join(format!("file-{}", entries.len()));
            let kind = match fs::symlink_metadata(&source) {
                Ok(m) if m.file_type().is_symlink() => {
                    let link = fs::read_link(&source).map_err(|e| e.to_string())?;
                    let file = File::create(&data).map_err(|e| e.to_string())?;
                    use std::io::Write;
                    (&file)
                        .write_all(link.as_os_str().as_bytes())
                        .and_then(|_| file.sync_all())
                        .map_err(|e| e.to_string())?;
                    "symlink"
                }
                Ok(m) if m.is_file() => {
                    let input = OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_NOFOLLOW)
                        .open(source)
                        .map_err(|e| e.to_string())?;
                    let mut output = File::create(&data).map_err(|e| e.to_string())?;
                    std::io::copy(&mut &input, &mut output)
                        .and_then(|_| output.sync_all())
                        .map_err(|e| e.to_string())?;
                    fs::set_permissions(&data, m.permissions()).map_err(|e| e.to_string())?;
                    "file"
                }
                Ok(_) => return Err("unsupported checkpoint file type".into()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => "missing",
                Err(e) => return Err(e.to_string()),
            };
            entries.push(serde_json::json!({"path": name, "kind": kind}));
        }
        dual::save(
            &temp.join("manifest.json"),
            &serde_json::json!({"head": head, "target": target, "entries": entries}),
        )?;
        dual::sync_dir(&temp)?;
        fs::rename(&temp, &path).map_err(|e| e.to_string())?;
        dual::sync_dir(parent)?;
    }
    let reference = checkpoint_ref(r);
    let current = command(exe, root, &["rev-parse", "--verify", &reference])?;
    if current.status.success() {
        if String::from_utf8_lossy(&current.stdout).trim() != head {
            return Err("checkpoint ref changed".into());
        }
    } else {
        checked(
            exe,
            root,
            &[
                "-c",
                "core.hooksPath=/dev/null",
                "update-ref",
                &reference,
                head,
                &"0".repeat(head.len()),
            ],
        )?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn checkpoint(_: &Path, _: &Path, _: &Receipt, _: &str) -> Result<(), String> {
    Err("dual pull checkpoints are currently supported on Unix only".into())
}

fn complete(root: &Path, receipt: &Receipt) -> Result<(), String> {
    archive(root, receipt)?;
    dual::remove(&journal(root))
}
fn remote_lock(root: &Path) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir(root).join("remote.lock"))
        .map_err(|e| e.to_string())?;
    file.lock().map_err(|e| e.to_string())?;
    Ok(file)
}
fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
pub(crate) fn status(root: &Path) -> Result<serde_json::Value, String> {
    Ok(
        serde_json::json!({"operation": read::<Receipt>(&journal(root))?,
        "observation": read::<Observation>(&observation(root))?}),
    )
}
pub(crate) fn ensure_local_writable(root: &Path) -> Result<(), String> {
    if journal(root).exists() {
        return Err(
            "unfinished remote operation; inspect coordination-status and run vcs-client retry"
                .into(),
        );
    }
    if read::<Observation>(&observation(root))?
        .is_some_and(|o| matches!(o.relation.as_str(), "behind" | "diverged" | "unknown"))
    {
        return Err(
            "remote histories require reconciliation; run vcs-client reconcile --dry-run".into(),
        );
    }
    Ok(())
}

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
        && !s.contains("..")
        && !s.contains("//")
        && !s.ends_with('/')
}

pub(crate) fn prepare(
    route: &Route,
    root: &Path,
    command: &str,
    args: &[OsString],
) -> Result<RemoteRequest, String> {
    let config = route
        .config
        .as_ref()
        .ok_or("dual remote configuration is required")?;
    let kind = match command {
        "push" => RemoteKind::Push,
        "fetch" => RemoteKind::Fetch,
        _ => RemoteKind::Pull,
    };
    let publish = config
        .dual
        .as_ref()
        .and_then(|d| d.publish.as_deref())
        .unwrap_or("both");
    if kind == RemoteKind::Push && publish == "disabled" {
        return Err("dual publication is disabled".into());
    }
    let publish_git = kind != RemoteKind::Push || matches!(publish, "both" | "git");
    let publish_patchwork = kind != RemoteKind::Push || matches!(publish, "both" | "patchwork");
    let remote = config.git.as_ref().and_then(|c| c.remote.clone());
    let peer = config.patchwork.as_ref().and_then(|c| c.peer.clone());
    if publish_git && remote.is_none() {
        return Err("configure git.remote for dual remote operations".into());
    }
    if publish_patchwork && peer.is_none() {
        return Err("configure patchwork.peer for dual remote operations".into());
    }
    let remote = remote
        .or_else(|| peer.clone())
        .ok_or("remote mapping is required")?;
    let peer = peer.unwrap_or_default();
    if !valid_name(&remote) || (!peer.is_empty() && !valid_name(&peer)) {
        return Err("invalid configured remote or peer name".into());
    }
    let words = args
        .iter()
        .map(|s| s.to_str().ok_or("remote arguments must be UTF-8"))
        .collect::<Result<Vec<_>, _>>()?;
    let mut words = words.as_slice();
    if kind == RemoteKind::Pull && words.first() == Some(&"--ff-only") {
        words = &words[1..];
    }
    if words.first().is_some_and(|s| *s != remote) {
        return Err("only the configured Git remote is allowed".into());
    }
    if words.len() > if kind == RemoteKind::Fetch { 1 } else { 2 } {
        return Err("unsupported remote arguments".into());
    }
    if let Some(spec) = words.get(1) {
        if !valid_name(spec.trim_start_matches("refs/heads/")) && !spec.contains(':') {
            return Err("unsupported remote refspec".into());
        }
        if spec.starts_with('+') || spec.starts_with('-') || spec.contains('*') {
            return Err("forced and wildcard refspecs are unsupported".into());
        }
    }
    // Validate explicit refspec against the current branch at execution time.
    let state = native::coordination_status(root)?;
    let branch = state
        .git_branch
        .strip_prefix("refs/heads/")
        .ok_or("a named branch is required")?;
    if let Some(spec) = words.get(1) {
        let allowed = if kind == RemoteKind::Push {
            [
                branch.to_owned(),
                "HEAD".into(),
                format!("HEAD:{branch}"),
                format!("HEAD:refs/heads/{branch}"),
                format!("{branch}:{branch}"),
                format!("{branch}:refs/heads/{branch}"),
            ]
            .iter()
            .any(|s| s == spec)
        } else {
            *spec == branch || *spec == format!("refs/heads/{branch}")
        };
        if !allowed {
            return Err("only the current branch can be coordinated".into());
        }
    }
    Ok(RemoteRequest {
        root: root.into(),
        kind,
        remote,
        peer,
        publish_git,
        publish_patchwork,
    })
}

fn command(exe: &Path, root: &Path, args: &[&str]) -> Result<Output, String> {
    let mut command = Command::new(exe);
    git::remove_agent_credentials(&mut command)
        .arg("-C")
        .arg(root)
        .args(args)
        .env("PRODUCT_OS_VCS_COORDINATING", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|e| e.to_string())
}
fn checked(exe: &Path, root: &Path, args: &[&str]) -> Result<String, String> {
    let out = command(exe, root, args)?;
    if !out.status.success() {
        return Err(format!(
            "Git {} failed (status {}); inspect Git directly for transport diagnostics",
            args[0], out.status
        ));
    }
    String::from_utf8(out.stdout)
        .map(|s| s.trim().to_owned())
        .map_err(|e| e.to_string())
}
fn fingerprint(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
fn url(exe: &Path, root: &Path, remote: &str, push: bool) -> Result<String, String> {
    let mut args = vec!["remote", "get-url", "--all"];
    if push {
        args.push("--push");
    }
    args.push(remote);
    let value = checked(exe, root, &args)?;
    if value.is_empty()
        || value.lines().count() != 1
        || value.starts_with('-')
        || value.contains("::")
        || value.chars().any(char::is_control)
    {
        return Err("a single supported Git remote URL is required".into());
    }
    if let Some((scheme, _)) = value.split_once("://") {
        if !matches!(scheme, "ssh" | "https" | "http" | "git" | "file") {
            return Err("unsupported Git remote transport".into());
        }
    } else if !value
        .split('/')
        .next()
        .is_some_and(|part| part.contains(':'))
    {
        // An absolute local path prevents Git from interpreting a relative
        // path as another configured remote name on the next invocation.
        return root
            .join(&value)
            .canonicalize()
            .map_err(|e| format!("cannot resolve local Git remote: {e}"))?
            .into_os_string()
            .into_string()
            .map_err(|_| "Git remote path must be UTF-8".into());
    }
    Ok(value)
}
fn peer(loom: &Workloom, name: &str) -> Result<ExchangePeer, String> {
    loom.exchange_peers()?
        .into_iter()
        .find(|p| p.name == name)
        .ok_or_else(|| "configured Patchwork peer does not exist".into())
}
fn peer_fingerprint(peer: &ExchangePeer) -> String {
    fingerprint(&serde_json::to_string(&(&peer.endpoint, &peer.repository)).unwrap_or_default())
}
fn git_tip(exe: &Path, root: &Path, url: &str, branch: &str) -> Result<Option<String>, String> {
    let refname = format!("refs/heads/{branch}");
    let text = checked(exe, root, &["ls-remote", "--refs", "--", url, &refname])?;
    if text.is_empty() {
        return Ok(None);
    }
    let (oid, name) = text.split_once('\t').ok_or("invalid Git remote response")?;
    if name != refname
        || !matches!(oid.len(), 40 | 64)
        || !oid.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("invalid Git remote ref".into());
    }
    Ok(Some(oid.to_owned()))
}
fn ancestor(exe: &Path, root: &Path, a: &str, b: &str) -> Result<bool, String> {
    let out = command(exe, root, &["merge-base", "--is-ancestor", a, b])?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err("Git ancestry is unknown; fetch before publishing".into()),
    }
}
fn stamp() -> Result<String, String> {
    Ok(format!(
        "{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
    ))
}

fn relation(
    root: &Path,
    exe: &Path,
    state: &native::CoordinationStatus,
    git_tip: Option<&str>,
    patch_tip: Option<&str>,
) -> Result<String, String> {
    if git_tip.is_none() && patch_tip.is_none() {
        return Ok("missing".into());
    }
    let (Some(g), Some(p)) = (git_tip, patch_tip) else {
        return Ok("diverged".into());
    };
    // Git ancestry alone can establish a fork even when the remote commit
    // has no native mapping yet.
    if let Some(local) = state.git_head.as_deref() {
        if !ancestor(exe, root, g, local)? && !ancestor(exe, root, local, g)? {
            return Ok("diverged".into());
        }
    }
    let mapped = state
        .mappings
        .get(g)
        .cloned()
        .or_else(|| native::preview_git_successor(root, exe, g).ok());
    if mapped.as_deref() != Some(p) {
        return Ok(if mapped.is_some() {
            "diverged"
        } else {
            "unknown"
        }
        .into());
    }
    if state.git_head.as_deref() == Some(g) && state.native_tip.as_deref() == Some(p) {
        return Ok("synchronized".into());
    }
    let Some(local) = state.git_head.as_deref() else {
        return Ok("unknown".into());
    };
    if ancestor(exe, root, g, local)? {
        return Ok("ahead".into());
    }
    if ancestor(exe, root, local, g)? {
        return Ok("behind".into());
    }
    Ok("diverged".into())
}

fn push_git(exe: &Path, root: &Path, url: &str, r: &Receipt) -> Result<Outcome, String> {
    let target = r.git_target.as_deref().ok_or("no Git commit to publish")?;
    let branch = format!("refs/heads/{}", r.branch);
    let lease = format!(
        "--force-with-lease={branch}:{}",
        r.git_expected.as_deref().unwrap_or("")
    );
    let spec = format!("{target}:{branch}");
    let output = command(
        exe,
        root,
        &[
            "push",
            "--porcelain",
            "--no-follow-tags",
            "--recurse-submodules=no",
            &lease,
            "--",
            url,
            &spec,
        ],
    )?;
    if output.status.success() {
        return Ok(Outcome::Succeeded);
    }
    if output
        .stdout
        .split(|b| *b == b'\n')
        .any(|line| line.starts_with(b"!\t"))
    {
        Ok(Outcome::Failed)
    } else {
        Ok(Outcome::Unknown)
    }
}

fn publish(
    root: &Path,
    exe: &Path,
    url: &str,
    peer: Option<&ExchangePeer>,
    loom: &Workloom,
    r: &mut Receipt,
) -> Result<(), String> {
    // Mark both writes unknown before either can start. A crash then requires inspection.
    if r.git.is_some_and(|o| o != Outcome::Succeeded) {
        r.git = Some(Outcome::Unknown);
    }
    if r.patchwork.is_some_and(|o| o != Outcome::Succeeded) {
        r.patchwork = Some(Outcome::Unknown);
    }
    dual::save(&journal(root), r)?;
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|scope| -> Result<(), String> {
        if r.git == Some(Outcome::Unknown) {
            let tx = tx.clone();
            let snapshot = r.clone();
            scope.spawn(move || {
                let _ = tx.send((true, push_git(exe, root, url, &snapshot)));
            });
        }
        if r.patchwork == Some(Outcome::Unknown) {
            let tx = tx.clone();
            let snapshot = r.clone();
            scope.spawn(move || {
                let result = peer
                    .ok_or_else(|| "Patchwork peer is required".to_owned())
                    .and_then(|peer| {
                        loom.publish_pinned(
                            peer,
                            &snapshot.thread,
                            &snapshot.thread,
                            snapshot.patchwork_target.as_deref(),
                            snapshot.patchwork_expected.as_deref(),
                        )
                    })
                    .map(|_| Outcome::Succeeded);
                let _ = tx.send((false, result));
            });
        }
        drop(tx);
        for (is_git, result) in rx {
            let outcome = result.unwrap_or(Outcome::Unknown);
            if is_git {
                r.git = Some(outcome);
            } else {
                r.patchwork = Some(outcome);
            }
            dual::save(&journal(root), r)?;
        }
        Ok(())
    })?;
    if r.git.is_none_or(|o| o == Outcome::Succeeded)
        && r.patchwork.is_none_or(|o| o == Outcome::Succeeded)
    {
        complete(root, r)?;
        eprintln!("Dual publication completed.");
        Ok(())
    } else {
        Err("publication incomplete or outcome unknown; inspect coordination-status and run vcs-client retry".into())
    }
}

fn fetch_git(exe: &Path, root: &Path, url: &str, r: &Receipt) -> Result<(), String> {
    if r.git_expected.is_none() {
        if git_tip(exe, root, url, &r.branch)?.is_some() {
            return Err("Git remote changed during fetch".into());
        }
        return Ok(());
    }
    let source = format!("refs/heads/{}", r.branch);
    let dest = format!(
        "refs/patchwork/observations/{}/{}",
        fingerprint(&r.remote),
        r.branch
    );
    let spec = format!("{source}:{dest}");
    checked(
        exe,
        root,
        &[
            "fetch",
            "--no-tags",
            "--no-write-fetch-head",
            "--no-recurse-submodules",
            "--no-prune",
            "--",
            url,
            &spec,
        ],
    )?;
    let actual = checked(exe, root, &["rev-parse", "--verify", &dest])?;
    if Some(actual.as_str()) != r.git_expected.as_deref() {
        return Err("Git remote changed during fetch; retry with a fresh observation".into());
    }
    Ok(())
}

fn fetch(
    root: &Path,
    exe: &Path,
    url: &str,
    peer: &ExchangePeer,
    loom: &Workloom,
    r: &mut Receipt,
) -> Result<(), String> {
    if r.git != Some(Outcome::Succeeded) {
        r.git = Some(Outcome::Unknown);
    }
    if r.patchwork != Some(Outcome::Succeeded) {
        r.patchwork = Some(Outcome::Unknown);
    }
    dual::save(&journal(root), r)?;
    let (tx, rx) = mpsc::channel();
    let mut errors = Vec::new();
    std::thread::scope(|scope| -> Result<(), String> {
        if r.git == Some(Outcome::Unknown) {
            let tx = tx.clone();
            let snapshot = r.clone();
            scope.spawn(move || {
                let _ = tx.send((true, fetch_git(exe, root, url, &snapshot)));
            });
        }
        if r.patchwork == Some(Outcome::Unknown) {
            let tx = tx.clone();
            let snapshot = r.clone();
            scope.spawn(move || {
                let result = (|| {
                    if snapshot.patchwork_expected.is_none() {
                        let (tip, _, _) = loom.inspect_peer(peer, &snapshot.thread)?;
                        if tip.is_some() {
                            return Err("Patchwork remote changed during fetch".into());
                        }
                    } else {
                        let receipt = loom.prefetch_pinned(peer, &snapshot.thread)?;
                        if receipt.tip != snapshot.patchwork_expected {
                            return Err("Patchwork remote changed during fetch".into());
                        }
                    }
                    Ok(())
                })();
                let _ = tx.send((false, result));
            });
        }
        drop(tx);
        for (is_git, result) in rx {
            let outcome = if result.is_ok() {
                Outcome::Succeeded
            } else {
                Outcome::Failed
            };
            if let Err(e) = result {
                errors.push(e);
            }
            if is_git {
                r.git = Some(outcome);
            } else {
                r.patchwork = Some(outcome);
            }
            dual::save(&journal(root), r)?;
        }
        Ok(())
    })?;
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "fetch incomplete: {}; run vcs-client retry",
            errors.join("; ")
        ))
    }
}

fn finish_fetch(
    root: &Path,
    exe: &Path,
    r: &mut Receipt,
    accepted: Option<&str>,
) -> Result<i32, String> {
    let state = native::coordination_status(root)?;
    let relation = relation(
        root,
        exe,
        &state,
        r.git_expected.as_deref(),
        r.patchwork_expected.as_deref(),
    )?;
    dual::save(
        &observation(root),
        &Observation {
            git: r.git_expected.clone(),
            patchwork: r.patchwork_expected.clone(),
            relation: relation.clone(),
        },
    )?;
    if r.kind == RemoteKind::Fetch {
        complete(root, r)?;
        eprintln!("Dual fetch completed ({relation}).");
        return Ok(0);
    }
    if !matches!(relation.as_str(), "synchronized" | "ahead" | "behind") {
        return Err(format!(
            "pull stopped: remote histories are {relation}; inspect vcs-client reconcile --dry-run"
        ));
    }
    let _local = dual::lock(root)?;
    let (branch, head) = position(root, exe)?;
    if branch != format!("refs/heads/{}", r.branch) {
        return Err("local branch changed during pull".into());
    }
    if r.integrating {
        if accepted != Some(head.as_deref().unwrap_or("unborn")) {
            return Err(format!(
                "pull outcome unknown; ensure Git has stopped and retry with --accept-head {}",
                head.as_deref().unwrap_or("unborn")
            ));
        }
        if head == r.git_expected {
            native::project_git_fast_forward(
                root,
                exe,
                head.as_deref().ok_or("missing pull HEAD")?,
            )?;
            dual::save(
                &observation(root),
                &Observation {
                    git: r.git_expected.clone(),
                    patchwork: r.patchwork_expected.clone(),
                    relation: "synchronized".into(),
                },
            )?;
            complete(root, r)?;
            return Ok(0);
        }
        if head != r.git_target {
            return Err("Git HEAD changed during pull; manual reconciliation required".into());
        }
    } else if head != r.git_target {
        return Err("Git HEAD changed during fetch; pull again after inspecting state".into());
    }
    if relation != "behind" || head == r.git_expected {
        complete(root, r)?;
        return Ok(0);
    }
    native::validate_coordination(root, exe)?;
    let dirty = command(
        exe,
        root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=no"],
    )?;
    if !dirty.status.success() || !dirty.stdout.is_empty() {
        return Err("pull requires a clean tracked worktree and index".into());
    }
    let target = r
        .git_expected
        .as_deref()
        .ok_or("remote Git branch is missing")?;
    if native::preview_git_successor(root, exe, target)?
        != r.patchwork_expected.as_deref().unwrap_or("")
    {
        return Err("pull requires matching linear Git and Patchwork successors".into());
    }
    checkpoint(root, exe, r, target)?;
    native::validate_coordination(root, exe)?;
    let clean = command(
        exe,
        root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=no"],
    )?;
    if !clean.status.success() || !clean.stdout.is_empty() {
        return Err("worktree changed while checkpointing".into());
    }
    r.integrating = true;
    dual::save(&journal(root), r)?;
    checked(
        exe,
        root,
        &[
            "merge",
            "--ff-only",
            "--no-edit",
            "--no-autostash",
            "--no-overwrite-ignore",
            target,
        ],
    )?;
    let (_, head) = position(root, exe)?;
    if head.as_deref() != Some(target) {
        return Err("Git merge outcome requires inspection".into());
    }
    native::project_git_fast_forward(root, exe, target)?;
    dual::save(
        &observation(root),
        &Observation {
            git: r.git_expected.clone(),
            patchwork: r.patchwork_expected.clone(),
            relation: "synchronized".into(),
        },
    )?;
    complete(root, r)?;
    eprintln!("Dual pull completed.");
    Ok(0)
}

fn position(root: &Path, exe: &Path) -> Result<(String, Option<String>), String> {
    let branch = checked(exe, root, &["symbolic-ref", "--quiet", "HEAD"])?;
    let out = command(exe, root, &["rev-parse", "--verify", "HEAD"])?;
    let head = if out.status.success() {
        Some(
            String::from_utf8(out.stdout)
                .map_err(|e| e.to_string())?
                .trim()
                .into(),
        )
    } else {
        None
    };
    Ok((branch, head))
}

pub(crate) fn execute(request: &RemoteRequest) -> Result<i32, String> {
    execute_expected(request, None, None)
}

pub(crate) fn execute_with_loom(request: &RemoteRequest, loom: &Workloom) -> Result<i32, String> {
    execute_expected(request, None, Some(loom))
}

fn execute_expected(
    request: &RemoteRequest,
    expected: Option<(&str, &str)>,
    scoped_loom: Option<&Workloom>,
) -> Result<i32, String> {
    let root = &request.root;
    let default_loom;
    let loom = match scoped_loom {
        Some(loom) => loom,
        None => {
            default_loom = Workloom::open(root)?;
            &default_loom
        }
    };
    let exe = git::real_git()?;
    let _remote = remote_lock(root)?;
    let remote_url = if request.publish_git {
        url(
            &exe,
            root,
            &request.remote,
            request.kind == RemoteKind::Push,
        )?
    } else {
        String::new()
    };
    let selected_peer = if request.publish_patchwork {
        Some(peer(loom, &request.peer)?)
    } else {
        None
    };
    let state = {
        let _local = dual::lock(root)?;
        if journal(root).exists() || dual::paths(root).1.exists() {
            return Err("unfinished operation; inspect coordination-status".into());
        }
        if request.kind == RemoteKind::Push {
            ensure_local_writable(root)?;
        }
        native::validate_coordination(root, &exe)?
    };
    let branch = state
        .git_branch
        .strip_prefix("refs/heads/")
        .ok_or("named branch required")?
        .to_owned();
    let git_expected = if request.publish_git {
        git_tip(&exe, root, &remote_url, &branch)?
    } else {
        None
    };
    let patchwork_expected = if request.publish_patchwork {
        let (tip, protected, _) = loom.inspect_peer(
            selected_peer.as_ref().ok_or("missing Patchwork peer")?,
            &state.thread,
        )?;
        if protected && request.kind == RemoteKind::Push {
            return Err("Patchwork destination is protected".into());
        }
        tip
    } else {
        None
    };
    if let Some((git, patchwork)) = expected {
        if git_expected.as_deref() != Some(git) || patchwork_expected.as_deref() != Some(patchwork)
        {
            return Err("remote tips changed since reconciliation preview".into());
        }
    }
    if request.kind == RemoteKind::Push {
        if state.git_head.is_none() || state.native_tip.is_none() {
            return Err("cannot publish an unborn branch".into());
        }
        if let Some(old) = git_expected.as_deref() {
            if !ancestor(&exe, root, old, state.git_head.as_deref().unwrap())? {
                return Err("Git destination is not an ancestor; fetch and reconcile first".into());
            }
        }
    }
    let mut r = Receipt {
        version: 1,
        id: stamp()?,
        kind: request.kind,
        remote: request.remote.clone(),
        peer: request.peer.clone(),
        git_endpoint: fingerprint(&remote_url),
        peer_endpoint: selected_peer
            .as_ref()
            .map(peer_fingerprint)
            .unwrap_or_default(),
        branch,
        thread: state.thread.clone(),
        git_target: state.git_head.clone(),
        patchwork_target: state.native_tip.clone(),
        git_expected,
        patchwork_expected,
        git: request.publish_git.then_some(Outcome::Pending),
        patchwork: request.publish_patchwork.then_some(Outcome::Pending),
        integrating: false,
    };
    {
        let _local = dual::lock(root)?;
        if journal(root).exists() || dual::paths(root).1.exists() {
            return Err("another operation started".into());
        }
        if request.kind == RemoteKind::Push {
            ensure_local_writable(root)?;
        }
        let current = native::validate_coordination(root, &exe)?;
        if current.git_head != r.git_target
            || current.native_tip != r.patchwork_target
            || current.git_branch != state.git_branch
        {
            return Err("local history changed during remote inspection; retry".into());
        }
        dual::save(&journal(root), &r)?;
    }
    if request.kind == RemoteKind::Push {
        publish(
            root,
            &exe,
            &remote_url,
            selected_peer.as_ref(),
            loom,
            &mut r,
        )?;
        Ok(0)
    } else {
        fetch(
            root,
            &exe,
            &remote_url,
            selected_peer.as_ref().ok_or("missing Patchwork peer")?,
            loom,
            &mut r,
        )?;
        finish_fetch(root, &exe, &mut r, None)
    }
}

/// Inspect destinations before retrying any uncertain publication. Fetches may
/// be repeated against their pinned observations; integration needs acknowledgment.
pub fn retry(directory: &Path, accepted_head: Option<&str>) -> Result<(), String> {
    let root = dual::root_from(&directory.canonicalize().map_err(|e| e.to_string())?)?;
    let loom = Workloom::open(&root)?;
    retry_with_loom(&root, accepted_head, &loom)
}

pub(crate) fn retry_with_loom(
    root: &Path,
    accepted_head: Option<&str>,
    loom: &Workloom,
) -> Result<(), String> {
    let root = root.to_path_buf();
    let exe = git::real_git()?;
    let _remote = remote_lock(&root)?;
    let mut r = read::<Receipt>(&journal(&root))?.ok_or("no remote operation to retry")?;
    if r.version != 1 {
        return Err("unsupported remote journal".into());
    }
    let remote_url = if r.git.is_some() {
        url(&exe, &root, &r.remote, r.kind == RemoteKind::Push)?
    } else {
        String::new()
    };
    let selected_peer = if r.patchwork.is_some() {
        Some(peer(loom, &r.peer)?)
    } else {
        None
    };
    if fingerprint(&remote_url) != r.git_endpoint
        || selected_peer
            .as_ref()
            .map(peer_fingerprint)
            .unwrap_or_default()
            != r.peer_endpoint
    {
        return Err(
            "remote endpoint configuration changed; inspect the journal before proceeding".into(),
        );
    }
    if r.kind == RemoteKind::Push {
        if r.git.is_some() {
            let current = git_tip(&exe, &root, &remote_url, &r.branch)?;
            if current == r.git_target {
                r.git = Some(Outcome::Succeeded);
            } else if r.git == Some(Outcome::Succeeded) {
                return Err("Git destination changed after publication; refusing to retry".into());
            } else if current != r.git_expected {
                return Err("Git destination changed; refusing to retry publication".into());
            } else {
                r.git = Some(Outcome::Pending);
            }
        }
        if r.patchwork.is_some() {
            let (current, protected, _) = loom.inspect_peer(
                selected_peer.as_ref().ok_or("missing Patchwork peer")?,
                &r.thread,
            )?;
            if current == r.patchwork_target {
                r.patchwork = Some(Outcome::Succeeded);
            } else if r.patchwork == Some(Outcome::Succeeded) {
                return Err(
                    "Patchwork destination changed after publication; refusing to retry".into(),
                );
            } else if current != r.patchwork_expected || protected {
                return Err(
                    "Patchwork destination changed or is protected; refusing to retry".into(),
                );
            } else {
                r.patchwork = Some(Outcome::Pending);
            }
        }
        dual::save(&journal(&root), &r)?;
        publish(
            &root,
            &exe,
            &remote_url,
            selected_peer.as_ref(),
            loom,
            &mut r,
        )?;
    } else {
        if !r.integrating {
            fetch(
                &root,
                &exe,
                &remote_url,
                selected_peer.as_ref().ok_or("missing Patchwork peer")?,
                loom,
                &mut r,
            )?;
        }
        finish_fetch(&root, &exe, &mut r, accepted_head)?;
    }
    Ok(())
}

/// Report the last observed remote relation and proposed safe action.
pub fn reconcile_preview(directory: &Path) -> Result<serde_json::Value, String> {
    let root = dual::root_from(&directory.canonicalize().map_err(|e| e.to_string())?)?;
    let _remote = remote_lock(&root)?;
    let mut observed = read::<Observation>(&observation(&root))?;
    if let Some(o) = observed.as_mut().filter(|o| o.relation != "unknown") {
        let exe = git::real_git()?;
        o.relation = relation(
            &root,
            &exe,
            &native::coordination_status(&root)?,
            o.git.as_deref(),
            o.patchwork.as_deref(),
        )?;
    }
    let action = match observed.as_ref().map(|o| o.relation.as_str()) {
        Some("behind") => "pull --ff-only",
        Some("ahead") => "push",
        Some("synchronized") => "none",
        Some("missing") => "publish to both destinations",
        _ => "inspect both histories and reconcile explicitly",
    };
    Ok(
        serde_json::json!({"observation": observed, "pending": read::<Receipt>(&journal(&root))?, "suggested_action": action}),
    )
}

/// Reconcile a matching, linear remote advance at explicitly accepted tips.
pub fn reconcile_apply(directory: &Path, git_tip: &str, patchwork_tip: &str) -> Result<(), String> {
    reconcile_apply_with_loom(directory, git_tip, patchwork_tip, None)
}

pub(crate) fn reconcile_apply_with_loom(
    directory: &Path,
    git_tip: &str,
    patchwork_tip: &str,
    loom: Option<&Workloom>,
) -> Result<(), String> {
    if !matches!(git_tip.len(), 40 | 64)
        || patchwork_tip.len() != 64
        || !git_tip
            .bytes()
            .chain(patchwork_tip.bytes())
            .all(|b| b.is_ascii_hexdigit())
    {
        return Err("reconciliation requires full Git and Patchwork object IDs".into());
    }
    let root = dual::root_from(&directory.canonicalize().map_err(|e| e.to_string())?)?;
    let route = crate::discover(&["-C".into(), root.clone().into_os_string()])?;
    if route.mode() != crate::Mode::Dual {
        return Err("reconciliation requires dual mode configuration".into());
    }
    let request = prepare(&route, &root, "pull", &[])?;
    execute_expected(&request, Some((git_tip, patchwork_tip)), loom)?;
    Ok(())
}

/// Retain an interrupted receipt and stop retrying it. No remote is changed.
pub fn abandon(directory: &Path, expected_operation: &str) -> Result<(), String> {
    let root = dual::root_from(&directory.canonicalize().map_err(|e| e.to_string())?)?;
    let _remote = remote_lock(&root)?;
    let _local = dual::lock(&root)?;
    let r = read::<Receipt>(&journal(&root))?.ok_or("no remote operation to abandon")?;
    if r.id != expected_operation {
        return Err("operation ID changed; inspect coordination-status".into());
    }
    if r.integrating {
        return Err(
            "pull integration may have started; use retry --accept-head after inspecting Git"
                .into(),
        );
    }
    archive(&root, &r)?;
    dual::save(
        &observation(&root),
        &Observation {
            git: r.git_expected.clone(),
            patchwork: r.patchwork_expected.clone(),
            relation: "unknown".into(),
        },
    )?;
    dual::remove(&journal(&root))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn remote_journal_checkpoints_preserve_previous_receipt_on_storage_failure() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("remote-operation.json");
        let base = Receipt {
            version: 1,
            id: "1-2".into(),
            kind: RemoteKind::Push,
            remote: "origin".into(),
            peer: "origin".into(),
            git_endpoint: "g".into(),
            peer_endpoint: "p".into(),
            branch: "main".into(),
            thread: "weft".into(),
            git_target: Some("a".repeat(40)),
            patchwork_target: Some("b".repeat(64)),
            git_expected: None,
            patchwork_expected: None,
            git: Some(Outcome::Pending),
            patchwork: Some(Outcome::Pending),
            integrating: false,
        };
        let mut states = vec![base.clone()];
        let mut state = base;
        state.git = Some(Outcome::Unknown);
        state.patchwork = Some(Outcome::Unknown);
        states.push(state.clone());
        state.git = Some(Outcome::Succeeded);
        states.push(state.clone());
        state.patchwork = Some(Outcome::Failed);
        states.push(state.clone());
        state.patchwork = Some(Outcome::Succeeded);
        states.push(state.clone());
        state.kind = RemoteKind::Pull;
        state.integrating = true;
        states.push(state);
        for (index, next) in states.iter().enumerate() {
            let previous = &states[index.saturating_sub(1)];
            dual::save(&path, previous).unwrap();
            let before = fs::read(&path).unwrap();
            for fail_after_write in [false, true] {
                let result = dual::save_with(&path, next, |file, bytes| {
                    let length = if fail_after_write {
                        bytes.len()
                    } else {
                        bytes.len() / 2
                    };
                    file.write_all(&bytes[..length])?;
                    Err(std::io::Error::from_raw_os_error(libc::ENOSPC))
                });
                assert!(result.is_err());
                assert_eq!(fs::read(&path).unwrap(), before);
                assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
            }
            dual::save(&path, next).unwrap();
        }
    }
}
