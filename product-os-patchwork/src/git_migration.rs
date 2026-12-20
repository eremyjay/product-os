use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

use super::{Entry, Pattern, Revision};

thread_local! {
    static TRUSTED_GIT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn git_command() -> Result<Command, String> {
    let trusted = TRUSTED_GIT.with(|slot| slot.borrow().clone());
    let executable = if let Some(path) = trusted.as_ref() {
        path.clone()
    } else {
        let current = std::env::current_exe()
            .map_err(display)?
            .canonicalize()
            .map_err(display)?;
        let explicit = std::env::var_os("PRODUCT_OS_VCS_REAL_GIT")
            .or_else(|| std::env::var_os("PATCHWORK_REAL_GIT"));
        if let Some(path) = explicit {
            let path = PathBuf::from(path);
            if !path.is_absolute() {
                return Err("the real Git path must be absolute".into());
            }
            let path = path.canonicalize().map_err(display)?;
            if path == current || !path.is_file() {
                return Err("invalid real Git executable".into());
            }
            path
        } else {
            let sibling = current
                .parent()
                .filter(|p| {
                    p.join(if cfg!(windows) {
                        "vcs-client.exe"
                    } else {
                        "vcs-client"
                    })
                    .is_file()
                })
                .and_then(|p| {
                    p.join(if cfg!(windows) { "git.exe" } else { "git" })
                        .canonicalize()
                        .ok()
                });
            let path = std::env::var_os("PATH")
                .ok_or("PATH is unavailable; set PRODUCT_OS_VCS_REAL_GIT")?;
            std::env::split_paths(&path)
                .map(|p| p.join(if cfg!(windows) { "git.exe" } else { "git" }))
                .filter_map(|p| p.canonicalize().ok())
                .find(|p| p.is_file() && *p != current && sibling.as_ref() != Some(p))
                .ok_or("real Git not found; set PRODUCT_OS_VCS_REAL_GIT")?
        }
    };
    let mut command = Command::new(executable);
    super::remove_agent_credentials(&mut command);
    // Hooks and child Git processes may invoke the client shim again.
    command.env("PRODUCT_OS_VCS_COORDINATING", "1");
    if trusted.is_some() {
        // Inspection must not refresh or rewrite the user's Git index.
        command
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
            ])
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_REPLACE_OBJECTS", "1");
    }
    Ok(command)
}

struct GitGuard(Option<PathBuf>);

impl Drop for GitGuard {
    fn drop(&mut self) {
        TRUSTED_GIT.with(|slot| {
            slot.replace(self.0.take());
        });
    }
}

fn trusted_git(path: &Path) -> Result<GitGuard, String> {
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
            return Err(format!("{key} is unsupported during dual coordination"));
        }
    }
    let path = path.canonicalize().map_err(display)?;
    if !path.is_file() {
        return Err("trusted Git must be an executable file".into());
    }
    Ok(GitGuard(TRUSTED_GIT.with(|slot| slot.replace(Some(path)))))
}

#[derive(Clone)]
struct ObjectInfo {
    id: String,
    kind: String,
    size: u64,
}

struct CommitInfo {
    id: String,
    tree: String,
    parents: Vec<String>,
    message: String,
    timestamp: u64,
    headers: Vec<Vec<u8>>,
}

struct TreeEntry {
    mode: String,
    name: Vec<u8>,
    id: String,
}

#[derive(Serialize, Clone)]
struct RefMapping {
    source_ref: String,
    source_object_id: String,
    source_object_type: String,
    #[serde(skip)]
    source_target_revision: Option<String>,
    target_revision: Option<String>,
    thread: Option<String>,
    label_id: Option<String>,
}

#[derive(Serialize)]
struct CommitMapping {
    source_object_id: String,
    native_revision: String,
    source_headers_hex: Vec<String>,
}

#[derive(Serialize)]
struct GitImportManifest {
    schema_version: u32,
    source_working_directory: String,
    source_git_directory: String,
    source_object_format: String,
    source_head: Option<String>,
    source_state_id: String,
    commits: Vec<CommitMapping>,
    refs: Vec<RefMapping>,
    warnings: Vec<String>,
}

#[derive(Deserialize)]
struct GitImportIdentityManifest {
    schema_version: u32,
    commits: Vec<GitImportIdentityCommit>,
}

#[derive(Deserialize)]
struct GitImportIdentityCommit {
    native_revision: String,
    source_headers_hex: Vec<String>,
}

#[derive(Clone)]
struct GitIdentity {
    name: String,
    email: String,
    date: String,
}

#[derive(Default)]
struct GitCommitIdentities {
    author: Option<GitIdentity>,
    committer: Option<GitIdentity>,
}

#[derive(Serialize, Deserialize)]
struct MigrationJournal {
    schema_version: u32,
    phase: String,
    source_git_directory: String,
    source_head: Option<String>,
    source_state_id: String,
    object_format: String,
    temporary_name: String,
}

const MIGRATION_JOURNAL: &str = ".patchwork-git-migration.json";
const MIGRATION_STAGING: &str = ".patchwork-migrate";
const GIT_EXPORT_JOURNAL: &str = "adapters/git/export-journal.json";
const GIT_EXPORT_MANIFEST: &str = ".patchwork-export.json";
const GIT_PUBLISH_STATE_DIR: &str = "adapters/git/publish-states";
const GIT_FETCH_STATE_DIR: &str = "adapters/git/fetch-states";
const GIT_FETCH_JOURNAL: &str = "adapters/git/fetch-journal.json";
const GIT_FINALIZATION_JOURNAL: &str = "adapters/git/finalization.json";
const IMPORT_IDENTITY_MANIFEST_LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct GitExportJournal {
    schema_version: u32,
    phase: String,
    mode: String,
    destination: String,
    temporary_path: Option<String>,
    index_path: String,
    source_state_id: String,
    previous_refs: BTreeMap<String, String>,
    refs: BTreeMap<String, String>,
    previous_default_ref: Option<String>,
    default_ref: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct GitExportManifest {
    schema_version: u32,
    source_state_id: String,
    refs: BTreeMap<String, String>,
    default_ref: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct GitPublishState {
    schema_version: u32,
    remote_id: String,
    source_state_id: String,
    refs: BTreeMap<String, String>,
}

#[derive(Serialize)]
struct GitPublishReport {
    schema_version: u32,
    operation: &'static str,
    remote_id: String,
    source_state_id: String,
    updated_refs: Vec<String>,
    unchanged_refs: Vec<String>,
    retained_remote_refs: Vec<String>,
    warnings: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone)]
struct GitFetchRefState {
    source_object_id: String,
    thread: String,
    revision: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct GitFetchLabelState {
    source_object_id: String,
    label_id: String,
    target_revision: String,
}

#[derive(Serialize, Deserialize)]
struct GitFetchState {
    schema_version: u32,
    remote_id: String,
    thread_prefix: String,
    source_state_id: String,
    refs: BTreeMap<String, GitFetchRefState>,
    labels: BTreeMap<String, GitFetchLabelState>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    identities: BTreeMap<String, Vec<String>>,
}

#[derive(Serialize, Deserialize)]
struct GitFetchThreadUpdate {
    thread: String,
    previous_revision: Option<String>,
    target_revision: String,
}

#[derive(Serialize, Deserialize)]
struct GitFetchJournal {
    schema_version: u32,
    phase: String,
    state: GitFetchState,
    thread_updates: Vec<GitFetchThreadUpdate>,
    label_writes: BTreeMap<String, String>,
    event: serde_json::Value,
}

#[derive(Serialize)]
struct GitFetchReport {
    schema_version: u32,
    operation: &'static str,
    remote_id: String,
    source_state_id: String,
    fetched_refs: Vec<String>,
    fetched_labels: Vec<String>,
    advanced_threads: Vec<String>,
    unchanged_threads: Vec<String>,
    retained_threads: Vec<String>,
    errors: Vec<String>,
    warnings: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct GitFinalizationJournal {
    schema_version: u32,
    source_state_id: String,
    source_git_directory: String,
    retained_source_directory: String,
    phase: String,
}

struct ImportPlan {
    root: PathBuf,
    destination: PathBuf,
    git_directory: PathBuf,
    object_format: String,
    source_state_id: String,
    head: Option<String>,
    current_ref: Option<String>,
    infos: BTreeMap<String, ObjectInfo>,
    commits: Vec<CommitInfo>,
    revision_identities: BTreeMap<String, Vec<String>>,
    trees: BTreeMap<String, Vec<TreeEntry>>,
    refs: Vec<RefMapping>,
    blob_kinds: BTreeMap<String, BTreeSet<String>>,
    warnings: Vec<String>,
    errors: Vec<String>,
}

#[derive(Serialize)]
struct GitExportReport {
    operation: &'static str,
    source_repository: String,
    destination: String,
    threads: Vec<String>,
    revisions: usize,
    labels: usize,
    warnings: Vec<String>,
}

fn export_command(cwd: &Path, args: &[String]) -> Result<(), String> {
    export_command_inner(cwd, args, true)
}

fn export_command_inner(cwd: &Path, args: &[String], print_report: bool) -> Result<(), String> {
    let mut source = PathBuf::from(".");
    let mut destination = None;
    let mut apply = false;
    let mut dry_run = false;
    let mut update = false;
    let mut json = false;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--export" => index += 1,
            "--source" => {
                source = PathBuf::from(
                    args.get(index + 1)
                        .ok_or("migrate git --export --source requires a Patchwork repository")?,
                );
                index += 2;
            }
            "--destination" => {
                destination = Some(PathBuf::from(
                    args.get(index + 1)
                        .ok_or("migrate git --export --destination requires a new directory")?,
                ));
                index += 2;
            }
            "--update" => {
                if update {
                    return Err("migrate git --export accepts --update only once".into());
                }
                update = true;
                index += 1;
            }
            "--apply" => {
                if apply || dry_run {
                    return Err("choose either --dry-run or --apply, once".into());
                }
                apply = true;
                index += 1;
            }
            "--dry-run" => {
                if apply || dry_run {
                    return Err("choose either --dry-run or --apply, once".into());
                }
                dry_run = true;
                index += 1;
            }
            "--json" | "--format=json" => {
                json = true;
                index += 1;
            }
            other => return Err(format!("unsupported migrate git --export option '{other}'")),
        }
    }
    let source = if source.is_absolute() {
        source
    } else {
        cwd.join(source)
    };
    let root = super::workloom_control_root(&super::repo(&source)?)?;
    super::verify_root(&root)?;
    let _lifecycle_lock = super::acquire_thread_lock(&root, "workloom-lifecycle")?;
    let destination =
        destination.ok_or("migrate git --export requires --destination <new-directory>")?;
    let destination = if destination.is_absolute() {
        destination
    } else {
        cwd.join(destination)
    };
    let parent = destination
        .parent()
        .ok_or("Git export destination has no parent directory")?;
    let parent = fs::canonicalize(parent).map_err(display)?;
    let destination = parent.join(
        destination
            .file_name()
            .ok_or("Git export destination has no directory name")?,
    );
    let previous_manifest = if update {
        if fs::symlink_metadata(&destination).is_err() {
            return Err(format!(
                "Git export update destination does not exist: {}",
                destination.display()
            ));
        }
        Some(read_and_verify_export_manifest(&destination)?)
    } else {
        if fs::symlink_metadata(&destination).is_ok() {
            return Err(format!(
                "Git export destination already exists: {}",
                destination.display()
            ));
        }
        None
    };

    let mut thread_names = Vec::new();
    for item in fs::read_dir(root.join("threads")).map_err(display)? {
        let item = item.map_err(display)?;
        if !item.file_type().map_err(display)?.is_file() {
            continue;
        }
        let name = item
            .file_name()
            .into_string()
            .map_err(|_| "thread name is not valid UTF-8")?;
        thread_names.push(name);
    }
    thread_names.sort();
    let _thread_locks: Vec<_> = thread_names
        .iter()
        .map(|name| super::acquire_thread_lock(&root, name))
        .collect::<Result<_, _>>()?;
    super::verify_root(&root)?;
    let mut threads = Vec::new();
    let mut tips = Vec::new();
    for name in &thread_names {
        let revision = fs::read_to_string(root.join("threads").join(name))
            .map_err(display)?
            .trim()
            .to_owned();
        if revision.is_empty() {
            continue;
        }
        git_check_ref(&format!("refs/heads/{name}"))?;
        threads.push(name.clone());
        tips.push((format!("refs/heads/{name}"), revision));
    }
    let mut label_refs = Vec::new();
    let labels_dir = root.join("labels");
    if labels_dir.exists() {
        for item in fs::read_dir(&labels_dir).map_err(display)? {
            let item = item.map_err(display)?;
            if !item.file_type().map_err(display)?.is_file()
                || item.path().extension().and_then(|v| v.to_str()) != Some("json")
            {
                continue;
            }
            let label: serde_json::Value =
                serde_json::from_slice(&fs::read(item.path()).map_err(display)?)
                    .map_err(display)?;
            let Some(name) = label.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            if let Some(revision) = label.get("target_revision").and_then(|v| v.as_str()) {
                let git_ref = format!("refs/tags/{name}");
                git_check_ref(&git_ref)?;
                label_refs.push((git_ref, revision.to_owned()));
            }
        }
    }
    let mut revisions = BTreeMap::<String, Revision>::new();
    let mut pending: Vec<String> = tips
        .iter()
        .chain(label_refs.iter())
        .map(|(_, id)| id.clone())
        .collect();
    while let Some(id) = pending.pop() {
        if revisions.contains_key(&id) {
            continue;
        }
        let (revision, _) = super::revision_and_pattern(&root, &id)?;
        pending.extend(revision.parents.iter().cloned());
        revisions.insert(id, revision);
    }
    let imported_identities = read_git_revision_identities(&root)?;
    let preserved_identity_count = revisions
        .keys()
        .filter(|id| {
            revisions
                .get(*id)
                .is_some_and(|revision| revision.credit.is_some())
                || imported_identities.get(*id).is_some_and(|identity| {
                    identity.author.is_some() && identity.committer.is_some()
                })
        })
        .count();
    let mut warnings = vec![
        "Patchwork patch-piece IDs and operation history remain in the source; Git commit IDs are newly generated export identifiers.".into(),
        "Patchwork labels are exported as lightweight Git tags; Git tag annotations are not retained.".into(),
    ];
    if preserved_identity_count > 0 {
        warnings.push(format!(
            "Revision author and committer identities and timestamps are preserved for {preserved_identity_count} native, imported, or fetched revisions."
        ));
    }
    if preserved_identity_count < revisions.len() {
        warnings.push(format!(
            "{} revisions lack complete native or source identity; missing author or committer fields export with Patchwork placeholder values.",
            revisions.len() - preserved_identity_count
        ));
    }
    let report = GitExportReport {
        operation: if update {
            if apply {
                "update"
            } else {
                "update-dry-run"
            }
        } else if apply {
            "apply"
        } else {
            "dry-run"
        },
        source_repository: root.parent().unwrap_or(&root).display().to_string(),
        destination: destination.display().to_string(),
        threads,
        revisions: revisions.len(),
        labels: label_refs.len(),
        warnings,
    };
    if !apply {
        if print_report {
            print_export_report(&report, json);
        }
        return Ok(());
    }

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(display)?
        .as_nanos();
    let temp = if update {
        None
    } else {
        Some(parent.join(format!(
            ".patchwork-git-export-{}-{nonce}",
            std::process::id()
        )))
    };
    if temp
        .as_ref()
        .is_some_and(|path| fs::symlink_metadata(path).is_ok())
    {
        return Err(format!(
            "temporary Git export directory already exists: {}",
            temp.as_ref().unwrap().display()
        ));
    }
    let active_thread = fs::read_to_string(root.join("active-thread"))
        .map_err(display)?
        .trim()
        .to_owned();
    let active_ref = format!("refs/heads/{active_thread}");
    let default_ref = if tips.iter().any(|(reference, _)| reference == &active_ref) {
        Some(active_ref.clone())
    } else {
        tips.iter()
            .find(|(reference, _)| reference.starts_with("refs/heads/"))
            .map(|(reference, _)| reference.clone())
            .or(Some(active_ref))
    };
    let source_state_id = super::swatch_id(
        "git-export-state",
        &serde_json::to_vec(&(tips.clone(), label_refs.clone())).map_err(display)?,
    );
    let journal_path = root.join(GIT_EXPORT_JOURNAL);
    let adapter_dir = journal_path
        .parent()
        .ok_or("invalid Git adapter journal path")?;
    fs::create_dir_all(adapter_dir).map_err(display)?;
    if journal_path.exists() {
        return Err("an interrupted Git export exists; run 'patchwork recover'".into());
    }
    let mut journal = GitExportJournal {
        schema_version: 2,
        phase: "building".into(),
        mode: if update { "update" } else { "create" }.into(),
        destination: destination.display().to_string(),
        temporary_path: temp.as_ref().map(|path| path.display().to_string()),
        index_path: adapter_dir
            .join(format!("export-index-{}-{nonce}", std::process::id()))
            .display()
            .to_string(),
        source_state_id: source_state_id.clone(),
        previous_refs: previous_manifest
            .as_ref()
            .map(|manifest| manifest.refs.clone())
            .unwrap_or_default(),
        refs: BTreeMap::new(),
        previous_default_ref: previous_manifest
            .as_ref()
            .and_then(|manifest| manifest.default_ref.clone()),
        default_ref: default_ref.clone(),
    };
    write_export_journal(&journal_path, &journal)?;
    super::crashpoint("git-export-intent");
    let result: Result<(), String> = (|| {
        let git_dir = temp.as_deref().unwrap_or(&destination);
        if let Some(temp_path) = temp.as_deref() {
            git_run(
                None,
                &[
                    "init".into(),
                    "--bare".into(),
                    temp_path.to_string_lossy().into_owned(),
                ],
                None,
            )?;
        }
        super::crashpoint("git-export-building");
        let native_ids = revision_order(&revisions)?;
        let mut exported = BTreeMap::<String, String>::new();
        let index_file = PathBuf::from(&journal.index_path);
        for id in native_ids {
            let revision = revisions
                .get(&id)
                .ok_or("revision disappeared during Git export")?;
            let (_, pattern) = super::revision_and_pattern(&root, &id)?;
            let _ = fs::remove_file(&index_file);
            git_run(
                Some(git_dir),
                &["read-tree".into(), "--empty".into()],
                Some(("GIT_INDEX_FILE", index_file.as_os_str())),
            )?;
            let mut entries = Vec::new();
            for (path, entry) in pattern {
                let bytes = super::get_swatch(&root, &entry.file_id)?;
                let blob = git_run_input(
                    Some(git_dir),
                    &["hash-object".into(), "-w".into(), "--stdin".into()],
                    &bytes,
                    None,
                )?;
                let mode = if entry.kind == "symlink" {
                    "120000"
                } else if entry.executable {
                    "100755"
                } else {
                    "100644"
                };
                entries.extend_from_slice(format!("{mode} {blob}\t").as_bytes());
                entries.extend_from_slice(path.as_bytes());
                entries.push(0);
            }
            git_run_input(
                Some(git_dir),
                &["update-index".into(), "-z".into(), "--index-info".into()],
                &entries,
                Some(("GIT_INDEX_FILE", index_file.as_os_str())),
            )?;
            let tree = git_run(
                Some(git_dir),
                &["write-tree".into()],
                Some(("GIT_INDEX_FILE", index_file.as_os_str())),
            )?;
            let mut commit_args = vec!["commit-tree".into(), tree];
            for parent_id in &revision.parents {
                let parent = exported.get(parent_id).ok_or_else(|| {
                    format!("revision parent was not exported first: {parent_id}")
                })?;
                commit_args.extend(["-p".into(), parent.clone()]);
            }
            commit_args.extend(["-m".into(), revision.message.clone()]);
            let date = format!("@{} +0000", revision.timestamp);
            let identities = imported_identities.get(&id);
            let placeholder_name = "Patchwork".to_owned();
            let placeholder_email = "patchwork@localhost".to_owned();
            let native_credit = revision.credit.as_ref();
            let author = identities.and_then(|identities| identities.author.as_ref());
            let committer = identities.and_then(|identities| identities.committer.as_ref());
            let author_name = author.map_or(placeholder_name.as_str(), |identity| &identity.name);
            let author_email =
                author.map_or(placeholder_email.as_str(), |identity| &identity.email);
            let author_date = author.map_or(date.as_str(), |identity| &identity.date);
            let committer_name =
                committer.map_or(placeholder_name.as_str(), |identity| &identity.name);
            let committer_email =
                committer.map_or(placeholder_email.as_str(), |identity| &identity.email);
            let committer_date = committer.map_or(date.as_str(), |identity| &identity.date);
            let author_name =
                native_credit.map_or(author_name, |credit| credit.author_name.as_str());
            let author_email =
                native_credit.map_or(author_email, |credit| credit.author_email.as_str());
            let author_date =
                native_credit.map_or(author_date, |credit| credit.author_date.as_str());
            let committer_name =
                native_credit.map_or(committer_name, |credit| credit.committer_name.as_str());
            let committer_email =
                native_credit.map_or(committer_email, |credit| credit.committer_email.as_str());
            let committer_date =
                native_credit.map_or(committer_date, |credit| credit.committer_date.as_str());
            let commit = git_run_env(
                Some(git_dir),
                &commit_args,
                None,
                &[
                    ("GIT_AUTHOR_NAME", author_name),
                    ("GIT_AUTHOR_EMAIL", author_email),
                    ("GIT_COMMITTER_NAME", committer_name),
                    ("GIT_COMMITTER_EMAIL", committer_email),
                    ("GIT_AUTHOR_DATE", author_date),
                    ("GIT_COMMITTER_DATE", committer_date),
                ],
            )?;
            exported.insert(id, commit);
        }
        journal.refs = tips
            .iter()
            .chain(label_refs.iter())
            .map(|(reference, native_id)| {
                exported
                    .get(native_id)
                    .cloned()
                    .map(|commit| (reference.clone(), commit))
                    .ok_or_else(|| format!("missing exported revision for {reference}"))
            })
            .collect::<Result<_, _>>()?;
        if !update {
            for (reference, commit) in &journal.refs {
                git_run(
                    Some(git_dir),
                    &["update-ref".into(), reference.clone(), commit.clone()],
                    None,
                )?;
            }
            if let Some(default_ref) = default_ref.as_ref() {
                git_run(
                    Some(git_dir),
                    &["symbolic-ref".into(), "HEAD".into(), default_ref.clone()],
                    None,
                )?;
            }
        }
        git_run(Some(git_dir), &["fsck".into(), "--full".into()], None)?;
        if update {
            ensure_refs_match(
                git_dir,
                &journal.previous_refs,
                journal.previous_default_ref.as_deref(),
            )?;
        } else {
            write_export_manifest(git_dir, &journal)?;
        }
        journal.phase = "ready".into();
        write_export_journal(&journal_path, &journal)?;
        super::crashpoint("git-export-ready");
        if update {
            apply_export_update(&destination, &journal)?;
            write_export_manifest(&destination, &journal)?;
            verify_export_repository(&destination, &journal)?;
        }
        if index_file.exists() {
            fs::remove_file(index_file).map_err(display)?;
        }
        if let Some(temp_path) = temp.as_deref() {
            fs::rename(temp_path, &destination).map_err(display)?;
            super::sync_directory(&parent)?;
        }
        journal.phase = "published".into();
        write_export_journal(&journal_path, &journal)?;
        super::crashpoint("git-export-published");
        fs::remove_file(&journal_path).map_err(display)?;
        super::sync_directory(adapter_dir)?;
        Ok(())
    })();
    result?;
    let report = GitExportReport {
        operation: if update { "updated" } else { "applied" },
        ..report
    };
    if print_report {
        print_export_report(&report, json);
    }
    Ok(())
}

struct TemporaryGitExport(PathBuf);

impl Drop for TemporaryGitExport {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn namespace_fetched_refs(repository: &Path, namespace: &str) -> Result<(), String> {
    let output = git_output(
        repository,
        &[
            "for-each-ref".into(),
            "--format=%(refname)%09%(objectname)%09%(objecttype)".into(),
        ],
    )?;
    let refs = parse_refs(&output)?;
    for (source, object_id, _) in refs {
        let target = if let Some(name) = source.strip_prefix("refs/heads/") {
            format!("refs/remotes/{namespace}/{name}")
        } else if let Some(name) = source.strip_prefix("refs/tags/") {
            format!("refs/tags/{namespace}/{name}")
        } else {
            continue;
        };
        git_check_ref(&target)?;
        git_run(
            Some(repository),
            &["update-ref".into(), target, object_id],
            None,
        )?;
        git_run(
            Some(repository),
            &["update-ref".into(), "-d".into(), source],
            None,
        )?;
    }
    git_run(Some(repository), &["fsck".into(), "--full".into()], None)?;
    Ok(())
}

fn revision_is_ancestor(root: &Path, ancestor: &str, descendant: &str) -> Result<bool, String> {
    let mut pending = vec![descendant.to_owned()];
    let mut seen = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if id == ancestor {
            return Ok(true);
        }
        if !seen.insert(id.clone()) {
            continue;
        }
        pending.extend(super::revision_and_pattern(root, &id)?.0.parents);
    }
    Ok(false)
}

fn merge_fetched_swatches(destination: &Path, source: &Path) -> Result<(), String> {
    let source_singles = source.join("swatches/singles");
    if !source_singles.exists() {
        return Ok(());
    }
    for shard in fs::read_dir(source_singles).map_err(display)? {
        let shard = shard.map_err(display)?;
        if !shard.file_type().map_err(display)?.is_dir() {
            continue;
        }
        for swatch in fs::read_dir(shard.path()).map_err(display)? {
            let swatch = swatch.map_err(display)?;
            if !swatch.file_type().map_err(display)?.is_file() {
                continue;
            }
            let target = destination
                .join("swatches/singles")
                .join(shard.file_name())
                .join(swatch.file_name());
            let id = format!(
                "{}{}",
                shard.file_name().to_string_lossy(),
                swatch.file_name().to_string_lossy()
            );
            let payload = super::get_swatch(source, &id)?;
            if target.exists() {
                if super::get_swatch(destination, &id)? != payload {
                    return Err(format!(
                        "swatch collision while fetching Git history: {}",
                        target.display()
                    ));
                }
            } else {
                let bytes = fs::read(swatch.path()).map_err(display)?;
                super::atomic_write(&target, &bytes)?;
            }
        }
    }
    Ok(())
}

fn write_fetch_journal(root: &Path, journal: &GitFetchJournal) -> Result<(), String> {
    let path = root.join(GIT_FETCH_JOURNAL);
    let parent = path.parent().ok_or("fetch journal has no parent")?;
    fs::create_dir_all(parent).map_err(display)?;
    let bytes = serde_json::to_vec(journal).map_err(display)?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| format!("cannot create Patchwork fetch journal: {error}"))?;
    file.write_all(&bytes).map_err(display)?;
    file.sync_all().map_err(display)?;
    super::sync_directory(parent)
}

fn complete_git_fetch(root: &Path, journal: &GitFetchJournal) -> Result<(), String> {
    if journal.schema_version != 1 || journal.phase != "ready" {
        return Err("unsupported or unsafe Patchwork fetch journal".into());
    }
    validate_fetch_state(&journal.state)?;
    for update in &journal.thread_updates {
        super::validate_thread_name(&update.thread)?;
        if update
            .previous_revision
            .as_ref()
            .is_some_and(|revision| revision.len() != 64 || !is_patchwork_hex(revision))
            || update.target_revision.len() != 64
            || !is_patchwork_hex(&update.target_revision)
        {
            return Err("invalid thread revision in Patchwork fetch journal".into());
        }
    }
    for update in &journal.thread_updates {
        super::validate_thread_name(&update.thread)?;
        let pointer = root.join("threads").join(&update.thread);
        let current = if pointer.exists() {
            Some(
                fs::read_to_string(&pointer)
                    .map_err(display)?
                    .trim()
                    .to_owned(),
            )
        } else {
            None
        };
        if current.as_deref() == Some(&update.target_revision) {
            continue;
        }
        if current != update.previous_revision {
            return Err(format!(
                "cannot recover Git fetch: thread '{}' moved after the fetch journal was written",
                update.thread
            ));
        }
        super::atomic_write(&pointer, update.target_revision.as_bytes())?;
        super::crashpoint("git-fetch-thread-pointer");
    }
    for (label_id, encoded) in &journal.label_writes {
        if label_id.len() != 64 || !label_id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("invalid label ID in Patchwork fetch journal".into());
        }
        let bytes = decode_hex_bytes(encoded)?;
        let label: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|error| format!("invalid label in Patchwork fetch journal: {error}"))?;
        if label["schema_version"] != 1 {
            return Err("unsupported label in Patchwork fetch journal".into());
        }
        super::atomic_write(
            &root.join("labels").join(format!("{label_id}.json")),
            &bytes,
        )?;
    }
    super::crashpoint("git-fetch-labels");
    let state_path = root.join(GIT_FETCH_STATE_DIR).join(format!(
        "{}-{}.json",
        journal.state.remote_id, journal.state.thread_prefix
    ));
    super::atomic_write(
        &state_path,
        &serde_json::to_vec_pretty(&journal.state).map_err(display)?,
    )?;
    super::crashpoint("git-fetch-state");
    super::write_seam_event(root, &journal.event)?;
    super::crashpoint("git-fetch-event");
    super::verify_root(root)
        .map_err(|error| format!("fetched Patchwork store failed verification: {error}"))?;
    let journal_path = root.join(GIT_FETCH_JOURNAL);
    fs::remove_file(&journal_path).map_err(display)?;
    super::sync_directory(journal_path.parent().ok_or("fetch journal has no parent")?)?;
    super::crashpoint("git-fetch-cleanup");
    Ok(())
}

fn decode_hex_bytes(value: &str) -> Result<Vec<u8>, String> {
    if value.len() % 2 != 0 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("invalid hexadecimal byte encoding in Patchwork metadata".into());
    }
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let pair = std::str::from_utf8(pair).map_err(display)?;
            u8::from_str_radix(pair, 16).map_err(display)
        })
        .collect()
}

fn read_git_revision_identities(
    root: &Path,
) -> Result<BTreeMap<String, GitCommitIdentities>, String> {
    let path = root.join("imports/git.json");
    let mut identities = BTreeMap::new();
    match fs::symlink_metadata(&path) {
        Ok(_) => {
            let manifest: GitImportIdentityManifest =
                serde_json::from_slice(&read_bounded_metadata(&path)?).map_err(|error| {
                    format!(
                        "Git import identity metadata is invalid; refusing lossy export: {error}"
                    )
                })?;
            if manifest.schema_version != 1 {
                return Err(format!(
                    "unsupported Git import identity metadata schema {}; refusing lossy export",
                    manifest.schema_version
                ));
            }
            for commit in manifest.commits {
                let identity =
                    parse_identity_headers(&commit.native_revision, commit.source_headers_hex)?;
                insert_identity(&mut identities, commit.native_revision, identity)?;
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(display(error)),
    }
    let fetch_dir = root.join(GIT_FETCH_STATE_DIR);
    match fs::symlink_metadata(&fetch_dir) {
        Ok(dir_meta) => {
            if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
                return Err(
                    "Git fetch identity metadata directory is not a regular directory".into(),
                );
            }
            for entry in fs::read_dir(&fetch_dir).map_err(display)? {
                let path = entry.map_err(display)?.path();
                if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                    continue;
                }
                let state: GitFetchState = serde_json::from_slice(&read_bounded_metadata(&path)?)
                    .map_err(|error| {
                    format!(
                        "Git fetch identity metadata is invalid; refusing lossy export: {error}"
                    )
                })?;
                validate_fetch_state(&state)?;
                for (revision, headers) in state.identities {
                    let identity = parse_identity_headers(&revision, headers)?;
                    insert_identity(&mut identities, revision, identity)?;
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(display(error)),
    }
    Ok(identities)
}

fn read_bounded_metadata(path: &Path) -> Result<Vec<u8>, String> {
    let metadata = fs::symlink_metadata(path).map_err(display)?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err("Git identity metadata is not a regular file".into());
    }
    if metadata.len() > IMPORT_IDENTITY_MANIFEST_LIMIT {
        return Err("Git identity metadata exceeds the 64 MiB export limit".into());
    }
    let mut file = fs::File::open(path).map_err(display)?;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    Read::take(&mut file, IMPORT_IDENTITY_MANIFEST_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(display)?;
    if bytes.len() as u64 > IMPORT_IDENTITY_MANIFEST_LIMIT {
        return Err("Git identity metadata grew beyond the export size limit".into());
    }
    Ok(bytes)
}

fn parse_identity_headers(
    revision: &str,
    headers: Vec<String>,
) -> Result<GitCommitIdentities, String> {
    if !is_patchwork_hex(revision) {
        return Err("Git identity metadata has an invalid native revision ID".into());
    }
    let mut identity = GitCommitIdentities::default();
    for encoded in headers {
        let header = decode_hex_bytes(&encoded)?;
        if let Some(parsed) = parse_git_identity_header(&header, b"author ") {
            identity.author.get_or_insert(parsed);
        } else if let Some(parsed) = parse_git_identity_header(&header, b"committer ") {
            identity.committer.get_or_insert(parsed);
        }
    }
    Ok(identity)
}

fn insert_identity(
    map: &mut BTreeMap<String, GitCommitIdentities>,
    revision: String,
    identity: GitCommitIdentities,
) -> Result<(), String> {
    if let Some(existing) = map.get(&revision) {
        if !same_identity(existing, &identity) {
            return Err(
                "conflicting Git identities for a native revision; refusing lossy export".into(),
            );
        }
    } else {
        map.insert(revision, identity);
    }
    Ok(())
}

fn same_identity(a: &GitCommitIdentities, b: &GitCommitIdentities) -> bool {
    fn eq(a: &Option<GitIdentity>, b: &Option<GitIdentity>) -> bool {
        match (a, b) {
            (Some(a), Some(b)) => a.name == b.name && a.email == b.email && a.date == b.date,
            (None, None) => true,
            _ => false,
        }
    }
    eq(&a.author, &b.author) && eq(&a.committer, &b.committer)
}

fn parse_git_identity_header(header: &[u8], prefix: &[u8]) -> Option<GitIdentity> {
    let value = header.strip_prefix(prefix)?;
    let separator = value.windows(2).rposition(|window| window == b" <")?;
    let email_start = separator + 2;
    let email_end = email_start + value[email_start..].iter().position(|byte| *byte == b'>')?;
    let name = std::str::from_utf8(&value[..separator]).ok()?;
    let email = std::str::from_utf8(&value[email_start..email_end]).ok()?;
    if name.is_empty()
        || email.is_empty()
        || name.chars().any(char::is_control)
        || email.chars().any(char::is_control)
    {
        return None;
    }
    let mut date = std::str::from_utf8(&value[email_end + 1..])
        .ok()?
        .split_ascii_whitespace();
    let timestamp = date.next()?.parse::<i64>().ok()?;
    let timezone = date.next()?;
    if date.next().is_some()
        || timezone.len() != 5
        || !matches!(timezone.as_bytes()[0], b'+' | b'-')
        || !timezone.as_bytes()[1..].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    Some(GitIdentity {
        name: name.to_owned(),
        email: email.to_owned(),
        date: format!("@{timestamp} {timezone}"),
    })
}

fn recover_git_fetch_if_present(root: &Path) -> Result<bool, String> {
    let path = root.join(GIT_FETCH_JOURNAL);
    if !path.exists() {
        return Ok(false);
    }
    let journal: GitFetchJournal = serde_json::from_slice(&fs::read(&path).map_err(display)?)
        .map_err(|error| format!("invalid Patchwork fetch journal: {error}"))?;
    let _lifecycle_lock = super::acquire_thread_lock(root, "workloom-lifecycle")?;
    let mut thread_names: Vec<_> = journal
        .thread_updates
        .iter()
        .map(|update| update.thread.clone())
        .collect();
    thread_names.sort();
    thread_names.dedup();
    let _thread_locks: Vec<_> = thread_names
        .iter()
        .map(|thread| super::acquire_thread_lock(root, thread))
        .collect::<Result<_, _>>()?;
    complete_git_fetch(root, &journal)?;
    Ok(true)
}

fn validate_fetch_state(state: &GitFetchState) -> Result<(), String> {
    if state.schema_version != 1
        || !is_patchwork_hex(&state.remote_id)
        || !is_patchwork_hex(&state.source_state_id)
        || state.thread_prefix.is_empty()
        || state.thread_prefix.len() > 40
    {
        return Err("unsupported or invalid Patchwork fetch state".into());
    }
    super::validate_thread_name(&state.thread_prefix)?;
    for (source_ref, record) in &state.refs {
        git_check_ref(source_ref)?;
        super::validate_thread_name(&record.thread)?;
        if !is_git_object_id(&record.source_object_id) || !is_patchwork_hex(&record.revision) {
            return Err(format!(
                "invalid ref mapping in Patchwork fetch state: {source_ref}"
            ));
        }
    }
    for (source_ref, record) in &state.labels {
        git_check_ref(source_ref)?;
        if !is_git_object_id(&record.source_object_id)
            || !is_patchwork_hex(&record.label_id)
            || !is_patchwork_hex(&record.target_revision)
        {
            return Err(format!(
                "invalid label mapping in Patchwork fetch state: {source_ref}"
            ));
        }
    }
    for (revision, headers) in &state.identities {
        parse_identity_headers(revision, headers.clone())?;
    }
    Ok(())
}

fn is_patchwork_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn print_fetch_report(report: &GitFetchReport, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string(report).unwrap_or_else(|_| "{}".into())
        );
    } else {
        println!(
            "Git fetch {}: {} refs, {} threads advanced, {} unchanged",
            report.operation,
            report.fetched_refs.len(),
            report.advanced_threads.len(),
            report.unchanged_threads.len()
        );
        for warning in &report.warnings {
            println!("  note: {warning}");
        }
    }
}

fn fetch_command(cwd: &Path, args: &[String]) -> Result<(), String> {
    let mut source = PathBuf::from(".");
    let mut remote = None;
    let mut thread_prefix = None;
    let mut apply = false;
    let mut dry_run = false;
    let mut json = false;
    let mut cursor = 1;
    while cursor < args.len() {
        match args[cursor].as_str() {
            "--fetch" => cursor += 1,
            "--source" => {
                source = PathBuf::from(
                    args.get(cursor + 1)
                        .ok_or("migrate git --fetch --source requires a Patchwork repository")?,
                );
                cursor += 2;
            }
            "--remote" => {
                if remote.is_some() {
                    return Err("migrate git --fetch accepts --remote only once".into());
                }
                remote = Some(
                    args.get(cursor + 1)
                        .ok_or("migrate git --fetch requires --remote <URL-or-path>")?
                        .clone(),
                );
                cursor += 2;
            }
            "--thread-prefix" => {
                if thread_prefix.is_some() {
                    return Err("migrate git --fetch accepts --thread-prefix only once".into());
                }
                thread_prefix = Some(
                    args.get(cursor + 1)
                        .ok_or("migrate git --fetch requires --thread-prefix <name>")?
                        .clone(),
                );
                cursor += 2;
            }
            "--apply" => {
                if apply || dry_run {
                    return Err("choose either --dry-run or --apply, once".into());
                }
                apply = true;
                cursor += 1;
            }
            "--dry-run" => {
                if apply || dry_run {
                    return Err("choose either --dry-run or --apply, once".into());
                }
                dry_run = true;
                cursor += 1;
            }
            "--json" | "--format=json" => {
                json = true;
                cursor += 1;
            }
            other => return Err(format!("unsupported migrate git --fetch option '{other}'")),
        }
    }
    let remote = remote.ok_or("migrate git --fetch requires --remote <URL-or-path>")?;
    if remote_has_inline_credentials(&remote) {
        return Err(
            "Git remote credentials must come from a credential helper or SSH agent, not the remote URL".into(),
        );
    }
    let prefix = thread_prefix.ok_or("migrate git --fetch requires --thread-prefix <name>")?;
    super::validate_thread_name(&prefix)?;
    if prefix.len() > 40 {
        return Err("Git fetch thread prefix must be 40 characters or fewer".into());
    }

    let source = if source.is_absolute() {
        source
    } else {
        cwd.join(source)
    };
    let root = super::workloom_control_root(&super::repo(&source)?)?;
    super::verify_root(&root)?;
    recover_git_fetch_if_present(&root)?;
    let _lifecycle_lock = super::acquire_thread_lock(&root, "workloom-lifecycle")?;

    let remote_id = super::swatch_id("git-remote", remote.as_bytes());
    let namespace = format!("{prefix}-{}", &remote_id[..8]);
    let state_path = root
        .join(GIT_FETCH_STATE_DIR)
        .join(format!("{remote_id}-{prefix}.json"));
    let previous_state = if state_path.exists() {
        let state: GitFetchState = serde_json::from_slice(&fs::read(&state_path).map_err(display)?)
            .map_err(|error| format!("invalid Patchwork fetch state: {error}"))?;
        validate_fetch_state(&state)?;
        if state.remote_id != remote_id || state.thread_prefix != prefix {
            return Err("mismatched Patchwork fetch state".into());
        }
        Some(state)
    } else {
        None
    };

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(display)?
        .as_nanos();
    let temporary_path = std::env::temp_dir().join(format!(
        ".patchwork-git-fetch-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&temporary_path).map_err(display)?;
    let _temporary = TemporaryGitExport(temporary_path.clone());
    let source_git = temporary_path.join("source.git");
    let clone = git_command()?
        .args(["clone", "--bare", "--", remote.as_str()])
        .arg(&source_git)
        .output()
        .map_err(display)?;
    if !clone.status.success() {
        return Err(format!(
            "could not fetch Git remote: {}",
            String::from_utf8_lossy(&clone.stderr).trim()
        ));
    }
    namespace_fetched_refs(&source_git, &namespace)?;

    let mut plan = inspect(&source_git, source_git.join(".patchwork"))?;
    let expected_prefix = format!("refs/remotes/{namespace}/");
    let expected_tag_prefix = format!("refs/tags/{namespace}/");
    let fetched_refs: Vec<_> = plan
        .refs
        .iter()
        .filter(|mapping| mapping.source_ref.starts_with(&expected_prefix))
        .map(|mapping| mapping.source_ref.clone())
        .collect();
    let fetched_labels: Vec<_> = plan
        .refs
        .iter()
        .filter(|mapping| {
            mapping.source_ref.starts_with(&expected_tag_prefix) && mapping.label_id.is_some()
        })
        .map(|mapping| mapping.source_ref.clone())
        .collect();
    let retained_threads = previous_state
        .as_ref()
        .into_iter()
        .flat_map(|state| state.refs.iter())
        .filter(|(source_ref, _)| !fetched_refs.iter().any(|name| name == *source_ref))
        .map(|(_, reference)| reference.thread.clone())
        .collect::<Vec<_>>();
    if !plan.errors.is_empty() {
        let report = GitFetchReport {
            schema_version: 1,
            operation: "rejected",
            remote_id,
            source_state_id: plan.source_state_id.clone(),
            fetched_refs,
            fetched_labels,
            advanced_threads: Vec::new(),
            unchanged_threads: Vec::new(),
            retained_threads,
            errors: plan.errors.clone(),
            warnings: plan.warnings.clone(),
        };
        if json {
            println!("{}", serde_json::to_string(&report).map_err(display)?);
        }
        return Err(format!(
            "Git fetch contains unsupported content: {}",
            plan.errors.join("; ")
        ));
    }
    apply_plan_with_report(&mut plan, false, false)?;
    let mut fetched_thread_names: Vec<_> = plan
        .refs
        .iter()
        .filter(|mapping| mapping.source_ref.starts_with(&expected_prefix))
        .filter_map(|mapping| mapping.thread.clone())
        .collect();
    fetched_thread_names.sort();
    fetched_thread_names.dedup();
    let thread_locks: Vec<_> = if apply {
        fetched_thread_names
            .iter()
            .map(|thread| super::acquire_thread_lock(&root, thread))
            .collect::<Result<_, _>>()?
    } else {
        Vec::new()
    };
    let source_state_id = plan.source_state_id.clone();
    let mut next_refs = previous_state
        .as_ref()
        .map(|state| state.refs.clone())
        .unwrap_or_default();
    let mut next_labels = previous_state
        .as_ref()
        .map(|state| state.labels.clone())
        .unwrap_or_default();
    let mut next_identities = previous_state
        .as_ref()
        .map(|state| state.identities.clone())
        .unwrap_or_default();
    next_identities.extend(plan.revision_identities.clone());
    let mut thread_updates = Vec::new();
    let mut label_writes = BTreeMap::new();
    let mut advanced_threads = Vec::new();
    let mut unchanged_threads = Vec::new();
    let mut retained = retained_threads;

    for mapping in &plan.refs {
        if !mapping.source_ref.starts_with(&expected_prefix)
            && !mapping.source_ref.starts_with(&expected_tag_prefix)
        {
            continue;
        }
        if let (Some(thread), Some(target_revision)) =
            (mapping.thread.as_ref(), mapping.target_revision.as_ref())
        {
            let previous = previous_state
                .as_ref()
                .and_then(|state| state.refs.get(&mapping.source_ref));
            let current = if root.join("threads").join(thread).exists() {
                read_thread_revision(&root, thread)?
            } else {
                None
            };
            let prior_tip = previous.map(|record| record.revision.clone());
            if previous.is_none()
                && current.is_some()
                && current.as_deref() != Some(target_revision)
            {
                return Err(format!(
                    "fetch thread '{thread}' already exists with unrelated history"
                ));
            }
            if let Some(previous) = previous {
                if (previous.thread != *thread || current.as_deref() != Some(&previous.revision))
                    && current.as_deref() != Some(target_revision)
                {
                    return Err(format!(
                        "fetch thread '{thread}' moved since its last fetch; inspect it before retrying"
                    ));
                }
                if previous.revision != *target_revision
                    && !revision_is_ancestor(
                        &source_git.join(".patchwork"),
                        &previous.revision,
                        target_revision,
                    )?
                {
                    return Err(format!(
                        "remote history for thread '{thread}' rewrote its previously fetched history; use a new --thread-prefix to retain both lines"
                    ));
                }
            }
            if current.as_deref() != Some(target_revision) {
                thread_updates.push(GitFetchThreadUpdate {
                    thread: thread.clone(),
                    previous_revision: prior_tip,
                    target_revision: target_revision.clone(),
                });
                advanced_threads.push(thread.clone());
            } else {
                unchanged_threads.push(thread.clone());
            }
            next_refs.insert(
                mapping.source_ref.clone(),
                GitFetchRefState {
                    source_object_id: mapping.source_object_id.clone(),
                    thread: thread.clone(),
                    revision: target_revision.clone(),
                },
            );
        } else if mapping.source_ref.starts_with(&expected_tag_prefix) {
            if let Some(label_id) = mapping.label_id.as_ref() {
                if let Some(target_revision) = mapping.target_revision.as_ref() {
                    let label_path = source_git
                        .join(".patchwork/labels")
                        .join(format!("{label_id}.json"));
                    let label_bytes = fs::read(&label_path).map_err(display)?;
                    if let Some(previous) = next_labels.get(&mapping.source_ref) {
                        let existing_path = root.join("labels").join(format!("{label_id}.json"));
                        if existing_path.exists() {
                            let existing: serde_json::Value =
                                serde_json::from_slice(&fs::read(&existing_path).map_err(display)?)
                                    .map_err(display)?;
                            if existing["target_revision"].as_str()
                                != Some(previous.target_revision.as_str())
                                && existing["target_revision"].as_str() != Some(target_revision)
                            {
                                return Err(format!(
                                    "fetched label '{}' changed locally; refusing to overwrite it",
                                    mapping.source_ref
                                ));
                            }
                        }
                    }
                    label_writes.insert(label_id.clone(), super::hex(&label_bytes));
                    next_labels.insert(
                        mapping.source_ref.clone(),
                        GitFetchLabelState {
                            source_object_id: mapping.source_object_id.clone(),
                            label_id: label_id.clone(),
                            target_revision: target_revision.clone(),
                        },
                    );
                }
            }
        }
    }
    retained.sort();
    retained.dedup();
    let state = GitFetchState {
        schema_version: 1,
        remote_id: remote_id.clone(),
        thread_prefix: prefix,
        source_state_id: source_state_id.clone(),
        refs: next_refs,
        labels: next_labels,
        identities: next_identities,
    };
    let report = GitFetchReport {
        schema_version: 1,
        operation: if apply { "fetched" } else { "dry-run" },
        remote_id,
        source_state_id: source_state_id.clone(),
        fetched_refs,
        fetched_labels,
        advanced_threads,
        unchanged_threads,
        retained_threads: retained,
        errors: Vec::new(),
        warnings: vec![
            "Fetched Git history is stored as additive Patchwork threads under the selected prefix.".into(),
            "Remote refs that disappear are retained as local threads; fetch never deletes local history.".into(),
        ],
    };
    if apply {
        merge_fetched_swatches(&root, &source_git.join(".patchwork"))?;
        let journal = GitFetchJournal {
            schema_version: 1,
            phase: "ready".into(),
            state,
            thread_updates,
            label_writes,
            event: {
                let mut event = serde_json::json!({
                    "schema_version": 1,
                    "operation": "thread-refresh",
                    "source_adapter": "git",
                    "source_state_id": source_state_id.clone(),
                    "remote_id": report.remote_id.clone(),
                    "advanced_threads": report.advanced_threads.clone(),
                    "retained_threads": report.retained_threads.clone(),
                    "timestamp": super::unix_time()?
                });
                super::add_workloom_identity(&root, &mut event)?;
                event
            },
        };
        write_fetch_journal(&root, &journal)?;
        super::crashpoint("git-fetch-ready");
        complete_git_fetch(&root, &journal)?;
        drop(thread_locks);
        print_fetch_report(&report, json);
    } else {
        print_fetch_report(&report, json);
    }
    Ok(())
}

fn publish_command(cwd: &Path, args: &[String]) -> Result<(), String> {
    let mut source = PathBuf::from(".");
    let mut remote = None;
    let mut apply = false;
    let mut dry_run = false;
    let mut json = false;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--publish" => index += 1,
            "--source" => {
                source = PathBuf::from(
                    args.get(index + 1)
                        .ok_or("migrate git --publish --source requires a Patchwork repository")?,
                );
                index += 2;
            }
            "--remote" => {
                if remote.is_some() {
                    return Err("migrate git --publish accepts --remote only once".into());
                }
                remote = Some(
                    args.get(index + 1)
                        .ok_or("migrate git --publish requires --remote <URL-or-path>")?
                        .clone(),
                );
                index += 2;
            }
            "--apply" => {
                if apply || dry_run {
                    return Err("choose either --dry-run or --apply, once".into());
                }
                apply = true;
                index += 1;
            }
            "--dry-run" => {
                if apply || dry_run {
                    return Err("choose either --dry-run or --apply, once".into());
                }
                dry_run = true;
                index += 1;
            }
            "--json" | "--format=json" => {
                json = true;
                index += 1;
            }
            other => {
                return Err(format!(
                    "unsupported migrate git --publish option '{other}'"
                ))
            }
        }
    }
    let remote = remote.ok_or("migrate git --publish requires --remote <URL-or-path>")?;
    if remote_has_inline_credentials(&remote) {
        return Err(
            "Git remote credentials must come from a credential helper or SSH agent, not the remote URL".into(),
        );
    }
    let source = if source.is_absolute() {
        source
    } else {
        cwd.join(source)
    };
    let root = super::workloom_control_root(&super::repo(&source)?)?;
    let remote_id = super::swatch_id("git-remote", remote.as_bytes());
    let state_path = root
        .join(GIT_PUBLISH_STATE_DIR)
        .join(format!("{remote_id}.json"));

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(display)?
        .as_nanos();
    let temporary_path = std::env::temp_dir().join(format!(
        ".patchwork-git-publish-{}-{nonce}",
        std::process::id()
    ));
    if fs::symlink_metadata(&temporary_path).is_ok() {
        return Err("temporary Git publish directory already exists".into());
    }
    let _temporary_export = TemporaryGitExport(temporary_path.clone());
    let export_args = vec![
        "git".to_owned(),
        "--export".to_owned(),
        "--source".to_owned(),
        source.display().to_string(),
        "--destination".to_owned(),
        temporary_path.display().to_string(),
        "--apply".to_owned(),
        "--format=json".to_owned(),
    ];
    export_command_inner(cwd, &export_args, false)?;
    let export = read_and_verify_export_manifest(&temporary_path)?;
    let remote_refs = read_remote_refs(&remote)?;
    let previous = if state_path.exists() {
        let state: GitPublishState =
            serde_json::from_slice(&fs::read(&state_path).map_err(display)?)
                .map_err(|error| format!("invalid Patchwork Git publish state: {error}"))?;
        if state.schema_version != 1 || state.remote_id != remote_id {
            return Err("unsupported or mismatched Patchwork Git publish state".into());
        }
        for (reference, object_id) in &state.refs {
            git_check_ref(reference).map_err(|_| {
                format!("invalid Git reference in Patchwork publish state: {reference}")
            })?;
            if !is_git_object_id(object_id) {
                return Err(format!(
                    "invalid Git object identifier in Patchwork publish state for {reference}"
                ));
            }
        }
        state.refs
    } else {
        BTreeMap::new()
    };

    let mut next_refs = previous.clone();
    next_refs.extend(export.refs.clone());
    let already_published = next_refs
        .iter()
        .all(|(reference, id)| remote_refs.get(reference) == Some(id));
    let mut retained_remote_refs: Vec<_> = previous
        .keys()
        .filter(|reference| !export.refs.contains_key(*reference))
        .cloned()
        .collect();
    retained_remote_refs.sort();
    let mut updated_refs = Vec::new();
    let mut unchanged_refs = Vec::new();
    for (reference, target) in &export.refs {
        match remote_refs.get(reference) {
            Some(current) if current == target => unchanged_refs.push(reference.clone()),
            Some(current) if previous.get(reference) == Some(current) => {
                updated_refs.push(reference.clone())
            }
            Some(_) => {
                return Err(format!(
                    "Git remote ref {reference} changed outside Patchwork; publish was refused"
                ));
            }
            None if previous.contains_key(reference) => {
                return Err(format!(
                    "Git remote ref {reference} disappeared outside Patchwork; publish was refused"
                ));
            }
            None => updated_refs.push(reference.clone()),
        }
    }
    for (reference, expected) in &previous {
        if !export.refs.contains_key(reference) && remote_refs.get(reference) != Some(expected) {
            return Err(format!(
                "previously published Git remote ref {reference} changed outside Patchwork; publish was refused"
            ));
        }
    }
    let operation = if already_published {
        "already-published"
    } else if apply {
        "published"
    } else {
        "dry-run"
    };
    let report = GitPublishReport {
        schema_version: 1,
        operation,
        remote_id: remote_id.clone(),
        source_state_id: export.source_state_id.clone(),
        updated_refs: updated_refs.clone(),
        unchanged_refs,
        retained_remote_refs,
        warnings: vec![
            "Remote default-branch settings are managed by the Git host and are not changed by publish.".into(),
            "Previously published refs for removed threads are retained remotely; deletion requires separate explicit support.".into(),
        ],
    };
    if !apply {
        print_publish_report(&report, json);
        return Ok(());
    }

    if !already_published && !updated_refs.is_empty() {
        let mut push_args = vec![
            "push".to_owned(),
            "--atomic".to_owned(),
            "--porcelain".to_owned(),
        ];
        for reference in &updated_refs {
            let expected = previous.get(reference).map(String::as_str).unwrap_or("");
            push_args.push(format!("--force-with-lease={reference}:{expected}"));
        }
        push_args.push(remote.clone());
        push_args.extend(
            updated_refs
                .iter()
                .map(|reference| format!("{reference}:{reference}")),
        );
        git_output(&temporary_path, &push_args)?;
    }
    let published_refs = read_remote_refs(&remote)?;
    if !next_refs
        .iter()
        .all(|(reference, id)| published_refs.get(reference) == Some(id))
    {
        return Err("Git remote refs do not match the verified Patchwork publish result".into());
    }
    let state = GitPublishState {
        schema_version: 1,
        remote_id,
        source_state_id: export.source_state_id,
        refs: next_refs,
    };
    super::atomic_write(
        &state_path,
        &serde_json::to_vec_pretty(&state).map_err(display)?,
    )?;
    let applied = GitPublishReport {
        operation: if already_published {
            "already-published"
        } else {
            "published"
        },
        ..report
    };
    print_publish_report(&applied, json);
    Ok(())
}

fn remote_has_inline_credentials(remote: &str) -> bool {
    let Some((scheme, authority_and_path)) = remote.split_once("://") else {
        return false;
    };
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && authority_and_path
            .split('/')
            .next()
            .is_some_and(|authority| authority.contains('@'))
}

fn is_git_object_id(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn read_remote_refs(remote: &str) -> Result<BTreeMap<String, String>, String> {
    let output = git_command()?
        .args(["ls-remote", "--refs", remote])
        .output()
        .map_err(display)?;
    if !output.status.success() {
        return Err(format!(
            "could not inspect Git remote refs: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let stdout = std::str::from_utf8(&output.stdout)
        .map_err(|_| "Git remote ref listing is not valid UTF-8")?;
    let mut refs = BTreeMap::new();
    for line in stdout.lines() {
        let (id, reference) = line
            .split_once('\t')
            .ok_or("Git remote returned an invalid ref listing")?;
        git_check_ref(reference)?;
        if refs.insert(reference.to_owned(), id.to_owned()).is_some() {
            return Err(format!("Git remote returned duplicate ref {reference}"));
        }
    }
    Ok(refs)
}

fn print_publish_report(report: &GitPublishReport, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string(report).unwrap_or_else(|_| "{}".into())
        );
    } else {
        println!(
            "Git publish {}: {} updated refs, {} unchanged, remote {}",
            report.operation,
            report.updated_refs.len(),
            report.unchanged_refs.len(),
            report.remote_id
        );
        for warning in &report.warnings {
            println!("  note: {warning}");
        }
    }
}

fn revision_order(revisions: &BTreeMap<String, Revision>) -> Result<Vec<String>, String> {
    fn visit(
        id: &str,
        revisions: &BTreeMap<String, Revision>,
        visiting: &mut BTreeSet<String>,
        visited: &mut BTreeSet<String>,
        order: &mut Vec<String>,
    ) -> Result<(), String> {
        if visited.contains(id) {
            return Ok(());
        }
        if !visiting.insert(id.to_owned()) {
            return Err(format!(
                "cycle detected in Patchwork revision history at {id}"
            ));
        }
        let revision = revisions
            .get(id)
            .ok_or_else(|| format!("missing Patchwork revision {id}"))?;
        for parent in &revision.parents {
            visit(parent, revisions, visiting, visited, order)?;
        }
        visiting.remove(id);
        visited.insert(id.to_owned());
        order.push(id.to_owned());
        Ok(())
    }
    let mut order = Vec::with_capacity(revisions.len());
    let mut visiting = BTreeSet::new();
    let mut visited = BTreeSet::new();
    for id in revisions.keys() {
        visit(id, revisions, &mut visiting, &mut visited, &mut order)?;
    }
    Ok(order)
}

fn git_check_ref(reference: &str) -> Result<(), String> {
    let output = git_command()?
        .args(["check-ref-format", reference])
        .output()
        .map_err(display)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "Patchwork name cannot be exported as a Git reference: {reference}"
        ))
    }
}

fn git_run(
    git_dir: Option<&Path>,
    args: &[String],
    index_file: Option<(&str, &std::ffi::OsStr)>,
) -> Result<String, String> {
    git_run_env(git_dir, args, index_file, &[])
}

fn git_run_env(
    git_dir: Option<&Path>,
    args: &[String],
    index_file: Option<(&str, &std::ffi::OsStr)>,
    envs: &[(&str, &str)],
) -> Result<String, String> {
    let mut command = git_command()?;
    if let Some(dir) = git_dir {
        command.arg(format!("--git-dir={}", dir.display()));
    }
    command.args(args);
    if let Some((key, value)) = index_file {
        command.env(key, value);
    }
    for (key, value) in envs {
        command.env(key, value);
    }
    let output = command.output().map_err(display)?;
    if !output.status.success() {
        return Err(format!(
            "Git export command failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn git_run_input(
    git_dir: Option<&Path>,
    args: &[String],
    input: &[u8],
    index_file: Option<(&str, &std::ffi::OsStr)>,
) -> Result<String, String> {
    let mut command = git_command()?;
    if let Some(dir) = git_dir {
        command.arg(format!("--git-dir={}", dir.display()));
    }
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some((key, value)) = index_file {
        command.env(key, value);
    }
    let mut child = command.spawn().map_err(display)?;
    child
        .stdin
        .take()
        .ok_or("failed to open Git export input")?
        .write_all(input)
        .map_err(display)?;
    let output = child.wait_with_output().map_err(display)?;
    if !output.status.success() {
        return Err(format!(
            "Git export command failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn print_export_report(report: &GitExportReport, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string(report).unwrap_or_else(|_| "{}".into())
        );
    } else {
        println!(
            "Git export {}: {} revisions, {} threads, {} labels → {}",
            report.operation,
            report.revisions,
            report.threads.len(),
            report.labels,
            report.destination
        );
    }
}

fn write_export_journal(path: &Path, journal: &GitExportJournal) -> Result<(), String> {
    super::atomic_write(path, &serde_json::to_vec(journal).map_err(display)?)
}

fn journal_phase(path: &Path, journal: &GitExportJournal, phase: &str) -> Result<(), String> {
    let mut updated = GitExportJournal {
        schema_version: journal.schema_version,
        phase: phase.to_owned(),
        mode: journal.mode.clone(),
        destination: journal.destination.clone(),
        temporary_path: journal.temporary_path.clone(),
        index_path: journal.index_path.clone(),
        source_state_id: journal.source_state_id.clone(),
        previous_refs: journal.previous_refs.clone(),
        refs: journal.refs.clone(),
        previous_default_ref: journal.previous_default_ref.clone(),
        default_ref: journal.default_ref.clone(),
    };
    updated.phase = phase.to_owned();
    write_export_journal(path, &updated)
}

fn remove_export_index(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(display(error)),
    }
}

fn recover_git_export(root: &Path, json: bool) -> Result<(), String> {
    let journal_path = root.join(GIT_EXPORT_JOURNAL);
    let journal: GitExportJournal =
        serde_json::from_slice(&fs::read(&journal_path).map_err(display)?)
            .map_err(|error| format!("invalid Git export recovery journal: {error}"))?;
    if journal.schema_version != 2
        || journal.source_state_id.len() != 64
        || !journal
            .source_state_id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("unsupported or invalid Git export recovery journal".into());
    }
    let destination = PathBuf::from(&journal.destination);
    let temporary = journal.temporary_path.as_ref().map(PathBuf::from);
    let index_path = PathBuf::from(&journal.index_path);
    let destination_parent = destination
        .parent()
        .ok_or("invalid Git export destination in recovery journal")?;
    let expected_adapter_dir = root.join("adapters/git");
    let temporary_safe = temporary.as_ref().map_or(true, |temporary| {
        temporary.is_absolute()
            && temporary.parent() == Some(destination_parent)
            && temporary
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(".patchwork-git-export-"))
            && temporary != &destination
    });
    if !destination.is_absolute()
        || !temporary_safe
        || !index_path.is_absolute()
        || index_path.parent() != Some(expected_adapter_dir.as_path())
        || !index_path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("export-index-"))
        || !matches!(journal.mode.as_str(), "create" | "update")
        || (journal.mode == "create") != temporary.is_some()
    {
        return Err("unsafe Git export paths in recovery journal".into());
    }
    for reference in journal.refs.keys() {
        git_check_ref(reference)?;
    }
    let destination_exists = fs::symlink_metadata(&destination).is_ok();
    let temporary_exists = temporary
        .as_ref()
        .is_some_and(|temporary| fs::symlink_metadata(temporary).is_ok());
    let action = match journal.phase.as_str() {
        "building" => {
            if journal.mode == "create" {
                if destination_exists {
                    return Err("Git export staging conflicts with an existing destination; refusing to remove either".into());
                }
                if let Some(temporary) = temporary.as_ref().filter(|_| temporary_exists) {
                    ensure_real_directory(temporary)?;
                    fs::remove_dir_all(temporary).map_err(display)?;
                    super::sync_directory(destination_parent)?;
                }
            } else {
                if !destination_exists {
                    return Err("Git export update destination disappeared during staging".into());
                }
                ensure_refs_match(
                    &destination,
                    &journal.previous_refs,
                    journal.previous_default_ref.as_deref(),
                )?;
            }
            remove_export_index(&index_path)?;
            fs::remove_file(&journal_path).map_err(display)?;
            super::sync_directory(
                journal_path
                    .parent()
                    .ok_or("invalid Git export journal path")?,
            )?;
            "removed_incomplete_export"
        }
        "ready" => {
            if journal.mode == "create" {
                if destination_exists && temporary_exists {
                    return Err(
                        "both Git export staging and destination exist; refusing to choose one"
                            .into(),
                    );
                }
                let temporary = temporary
                    .as_ref()
                    .ok_or("create export journal has no staging path")?;
                let candidate = if destination_exists {
                    &destination
                } else if temporary_exists {
                    temporary
                } else {
                    return Err(
                        "verified Git export staging and destination are both missing".into(),
                    );
                };
                verify_export_repository(candidate, &journal)?;
                if candidate == temporary {
                    fs::rename(temporary, &destination).map_err(display)?;
                    super::sync_directory(destination_parent)?;
                }
            } else {
                if !destination_exists {
                    return Err("Git export update destination is missing".into());
                }
                if !refs_match(&destination, &journal.refs)? {
                    apply_export_update(&destination, &journal)?;
                } else {
                    set_export_default(&destination, journal.default_ref.as_deref())?;
                }
                write_export_manifest(&destination, &journal)?;
                verify_export_repository(&destination, &journal)?;
            }
            remove_export_index(&index_path)?;
            journal_phase(&journal_path, &journal, "published")?;
            fs::remove_file(&journal_path).map_err(display)?;
            super::sync_directory(
                journal_path
                    .parent()
                    .ok_or("invalid Git export journal path")?,
            )?;
            "published_verified_export"
        }
        "published" => {
            if !destination_exists || temporary_exists {
                return Err("published Git export paths do not match the recovery journal".into());
            }
            verify_export_repository(&destination, &journal)?;
            remove_export_index(&index_path)?;
            fs::remove_file(&journal_path).map_err(display)?;
            super::sync_directory(
                journal_path
                    .parent()
                    .ok_or("invalid Git export journal path")?,
            )?;
            "verified_published_export"
        }
        phase => return Err(format!("unknown Git export phase '{phase}'")),
    };
    if json {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"mode":"recovered","operation":"git-export","action":action,"verified":action != "removed_incomplete_export"})
        );
    } else {
        println!("Git export recovery: {action}");
    }
    Ok(())
}

fn ensure_real_directory(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path).map_err(display)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(format!(
            "refusing to remove non-directory Git export staging path: {}",
            path.display()
        ));
    }
    Ok(())
}

fn verify_export_repository(path: &Path, journal: &GitExportJournal) -> Result<(), String> {
    ensure_real_directory(path)?;
    git_run(Some(path), &["fsck".into(), "--full".into()], None)
        .map_err(|error| format!("Git export failed integrity verification: {error}"))?;
    ensure_refs_match(path, &journal.refs, journal.default_ref.as_deref())?;
    let manifest: GitExportManifest =
        serde_json::from_slice(&fs::read(path.join(GIT_EXPORT_MANIFEST)).map_err(display)?)
            .map_err(|error| format!("Git export manifest is invalid: {error}"))?;
    if manifest.schema_version != 1
        || manifest.source_state_id != journal.source_state_id
        || manifest.refs != journal.refs
        || manifest.default_ref != journal.default_ref
    {
        return Err("Git export manifest does not match the recovery journal".into());
    }
    Ok(())
}

fn write_export_manifest(path: &Path, journal: &GitExportJournal) -> Result<(), String> {
    let manifest = GitExportManifest {
        schema_version: 1,
        source_state_id: journal.source_state_id.clone(),
        refs: journal.refs.clone(),
        default_ref: journal.default_ref.clone(),
    };
    super::atomic_write(
        &path.join(GIT_EXPORT_MANIFEST),
        &serde_json::to_vec_pretty(&manifest).map_err(display)?,
    )
}

fn list_export_refs(path: &Path) -> Result<BTreeSet<String>, String> {
    let output = git_run(
        Some(path),
        &[
            "for-each-ref".into(),
            "--format=%(refname)".into(),
            "refs/heads".into(),
            "refs/tags".into(),
        ],
        None,
    )?;
    Ok(output.lines().map(str::to_owned).collect())
}

fn refs_match(path: &Path, refs: &BTreeMap<String, String>) -> Result<bool, String> {
    let actual = list_export_refs(path)?;
    if actual != refs.keys().cloned().collect() {
        return Ok(false);
    }
    for (reference, expected) in refs {
        if !matches!(expected.len(), 40 | 64)
            || !expected.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(format!("invalid exported object ID for {reference}"));
        }
        let actual = git_run(
            Some(path),
            &["rev-parse".into(), "--verify".into(), reference.clone()],
            None,
        )?;
        if actual != *expected {
            return Ok(false);
        }
    }
    Ok(true)
}

fn ensure_refs_match(
    path: &Path,
    refs: &BTreeMap<String, String>,
    default_ref: Option<&str>,
) -> Result<(), String> {
    if !refs_match(path, refs)? {
        return Err("Git export references changed outside Patchwork".into());
    }
    if let Some(default_ref) = default_ref {
        let actual = git_run(Some(path), &["symbolic-ref".into(), "HEAD".into()], None)?;
        if actual != default_ref {
            return Err("Git export default thread changed outside Patchwork".into());
        }
    }
    Ok(())
}

fn read_and_verify_export_manifest(path: &Path) -> Result<GitExportManifest, String> {
    ensure_real_directory(path)?;
    if git_run(
        Some(path),
        &["rev-parse".into(), "--is-bare-repository".into()],
        None,
    )? != "true"
    {
        return Err("Git export update destination is not a bare repository".into());
    }
    git_run(Some(path), &["fsck".into(), "--full".into()], None).map_err(|error| {
        format!("Git export destination failed integrity verification: {error}")
    })?;
    let manifest: GitExportManifest =
        serde_json::from_slice(&fs::read(path.join(GIT_EXPORT_MANIFEST)).map_err(|error| {
            format!("destination is not a Patchwork export or its manifest is missing: {error}")
        })?)
        .map_err(|error| format!("Git export manifest is invalid: {error}"))?;
    if manifest.schema_version != 1
        || manifest.source_state_id.len() != 64
        || !manifest
            .source_state_id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("unsupported or invalid Git export manifest".into());
    }
    for reference in manifest.refs.keys() {
        git_check_ref(reference)?;
    }
    ensure_refs_match(path, &manifest.refs, manifest.default_ref.as_deref())?;
    Ok(manifest)
}

fn apply_export_update(path: &Path, journal: &GitExportJournal) -> Result<(), String> {
    ensure_refs_match(
        path,
        &journal.previous_refs,
        journal.previous_default_ref.as_deref(),
    )?;
    let mut transaction = String::from("start\n");
    for (reference, old) in &journal.previous_refs {
        if !journal.refs.contains_key(reference) {
            transaction.push_str(&format!("delete {reference} {old}\n"));
        }
    }
    for (reference, new) in &journal.refs {
        match journal.previous_refs.get(reference) {
            Some(old) if old == new => {}
            Some(old) => transaction.push_str(&format!("update {reference} {new} {old}\n")),
            None => transaction.push_str(&format!("create {reference} {new}\n")),
        }
    }
    transaction.push_str("prepare\ncommit\n");
    git_run_input(
        Some(path),
        &["update-ref".into(), "--stdin".into()],
        transaction.as_bytes(),
        None,
    )?;
    if let Some(default_ref) = &journal.default_ref {
        git_run(
            Some(path),
            &["symbolic-ref".into(), "HEAD".into(), default_ref.clone()],
            None,
        )?;
    }
    Ok(())
}

fn set_export_default(path: &Path, default_ref: Option<&str>) -> Result<(), String> {
    if let Some(default_ref) = default_ref {
        git_run(
            Some(path),
            &["symbolic-ref".into(), "HEAD".into(), default_ref.to_owned()],
            None,
        )?;
    }
    Ok(())
}

pub(super) fn recover_export_if_present(root: &Path) -> Result<bool, String> {
    if !root.join(GIT_EXPORT_JOURNAL).exists() {
        return Ok(false);
    }
    let _lifecycle_lock = super::acquire_thread_lock(root, "workloom-lifecycle")?;
    recover_git_export(root, false)?;
    Ok(true)
}

pub(super) fn recover_fetch_if_present(root: &Path) -> Result<bool, String> {
    recover_git_fetch_if_present(root)
}

pub(super) fn recover_finalization_if_present(root: &Path) -> Result<bool, String> {
    recover_git_finalization(root, false)
}

pub(super) fn command(cwd: &Path, args: &[String]) -> Result<(), String> {
    if args.first().map(String::as_str) != Some("git") {
        return Err("usage: patchwork migrate git [--source <repository-or-.git>] [--destination .patchwork] [--dry-run|--apply] [--format=json]; or patchwork migrate git --export --destination <new-or-managed-directory> [--update] [--dry-run|--apply] [--format=json]; or patchwork migrate git --fetch --remote <URL-or-path> --thread-prefix <name> [--dry-run|--apply] [--format=json]; or patchwork migrate git --publish --remote <URL-or-path> [--dry-run|--apply] [--format=json]".into());
    }
    if args.iter().any(|argument| argument == "--fetch") {
        return fetch_command(cwd, args);
    }
    if args.iter().any(|argument| argument == "--publish") {
        return publish_command(cwd, args);
    }
    if args.iter().any(|argument| argument == "--export") {
        return export_command(cwd, args);
    }
    let mut source = PathBuf::from(".");
    let mut destination = PathBuf::from(".patchwork");
    let mut apply = false;
    let mut recover = false;
    let mut rollback = false;
    let mut finalize = false;
    let mut expect = None;
    let mut json = false;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--source" => {
                source = PathBuf::from(
                    args.get(index + 1)
                        .ok_or("migrate git --source requires a path")?,
                );
                index += 2;
            }
            "--destination" => {
                destination = PathBuf::from(
                    args.get(index + 1)
                        .ok_or("migrate git --destination requires a path")?,
                );
                index += 2;
            }
            "--apply" => {
                if apply || recover {
                    return Err("migrate git accepts --apply only once".into());
                }
                apply = true;
                index += 1;
            }
            "--dry-run" => {
                if apply || recover {
                    return Err("choose either --dry-run or --apply".into());
                }
                index += 1;
            }
            "--recover" => {
                if recover || apply {
                    return Err("migrate git --recover cannot be combined with --apply".into());
                }
                recover = true;
                index += 1;
            }
            "--rollback" => {
                if rollback || recover {
                    return Err(
                        "migrate git accepts --rollback only once and not with --recover".into(),
                    );
                }
                rollback = true;
                index += 1;
            }
            "--finalize" => {
                if finalize || rollback || recover {
                    return Err("migrate git --finalize cannot be repeated or combined with rollback/recovery".into());
                }
                finalize = true;
                index += 1;
            }
            "--expect" => {
                expect = Some(
                    args.get(index + 1)
                        .ok_or("migrate git --expect requires the source state ID")?
                        .clone(),
                );
                index += 2;
            }
            "--json" | "--format=json" => {
                json = true;
                index += 1;
            }
            other => return Err(format!("unsupported migrate git option '{other}'")),
        }
    }

    if rollback && finalize {
        return Err("migrate git --rollback and --finalize are mutually exclusive".into());
    }
    if recover && (rollback || finalize) {
        return Err(
            "migrate git --recover cannot be combined with rollback or finalization options".into(),
        );
    }
    let source = if source.is_absolute() {
        source
    } else {
        cwd.join(source)
    };
    if recover {
        if expect.is_some() || rollback || finalize {
            return Err(
                "migrate git --recover cannot be combined with rollback or finalization options"
                    .into(),
            );
        }
        let root = match super::repo(&source) {
            Ok(store) => store
                .parent()
                .ok_or("Patchwork repository has no working directory")?
                .to_path_buf(),
            Err(_) => discover_working_directory(&source)?,
        };
        if let Ok(store) = super::repo(&root) {
            if recover_git_finalization(&store, json)? {
                return Ok(());
            }
        }
        return recover_migration(&root, json);
    }
    let root = if finalize {
        match super::repo(&source) {
            Ok(store) => store
                .parent()
                .ok_or("Patchwork repository has no working directory")?
                .to_path_buf(),
            Err(_) => discover_working_directory(&source)?,
        }
    } else {
        discover_working_directory(&source)?
    };
    if rollback {
        return rollback_import(&root, apply, expect.as_deref(), json);
    }
    if finalize {
        if expect.is_some() && !apply {
            return Err("migrate git --expect is only valid with --finalize --apply".into());
        }
        return finalize_import(&root, apply, expect.as_deref(), json);
    }
    if expect.is_some() {
        return Err("migrate git --expect is only valid with --rollback --apply".into());
    }
    let destination = if destination.is_absolute() {
        destination
    } else {
        root.join(destination)
    };
    let destination_parent = destination
        .parent()
        .ok_or("migration destination has no parent directory")?;
    let destination_name = destination
        .file_name()
        .ok_or("migration destination has no directory name")?;
    let destination = normalize_path(destination_parent)?.join(destination_name);
    let expected_destination = root.join(".patchwork");
    if destination != expected_destination {
        return Err(
            "Git migration destination must be the working directory's .patchwork folder".into(),
        );
    }
    let plan = inspect(&root, destination)?;
    if apply {
        if fs::symlink_metadata(&plan.destination).is_ok() {
            return verify_repeat_import(&plan, json);
        }
        if !plan.errors.is_empty() {
            return Err(format!(
                "migration has unsupported content; run the dry run and resolve these items first: {}",
                plan.errors.join("; ")
            ));
        }
        apply_plan(plan, json)
    } else {
        print_report(&plan, "dry-run", json, None);
        Ok(())
    }
}

fn rollback_import(
    root: &Path,
    apply: bool,
    expected_state: Option<&str>,
    json: bool,
) -> Result<(), String> {
    let store = root.join(".patchwork");
    let manifest_path = store.join("imports/git.json");
    if !store.is_dir() || !manifest_path.is_file() {
        return Err("no Git-imported Patchwork store is available to roll back".into());
    }
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).map_err(display)?)
            .map_err(|error| format!("invalid Patchwork Git import record: {error}"))?;
    let source_state_id = manifest["source_state_id"]
        .as_str()
        .ok_or("Git import record has no source state ID")?;
    if source_state_id.len() != 64 || !source_state_id.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("Git import record has an invalid source state ID".into());
    }

    let mut reasons = Vec::new();
    if root.join(MIGRATION_JOURNAL).exists() || root.join(MIGRATION_STAGING).exists() {
        reasons.push("an interrupted Git import must be recovered first".to_owned());
    }
    if let Err(error) = super::verify_root(&store) {
        reasons.push(format!(
            "the imported Patchwork store does not verify: {error}"
        ));
    }
    match current_source_state(root, &manifest) {
        Ok(current) if current == source_state_id => {}
        Ok(_) => reasons.push("the source Git refs or head changed since import".into()),
        Err(error) => reasons.push(format!(
            "the source Git repository cannot be verified: {error}"
        )),
    }
    for path in [
        "seams",
        "checkpoints",
        "worklooms",
        "trial-looms",
        "stitch-checks",
        "stitch-runs",
        "weave-workflows",
        "weave-runs",
        "weave-stitches",
        "loom-policy",
        "checks",
        "check-runs",
    ] {
        if directory_has_files(&store.join(path))? {
            reasons.push(format!("native Patchwork data exists under {path}/"));
        }
    }
    let pending = super::read_pending_changes(&store)?;
    if !pending.entries.is_empty() || !pending.removals.is_empty() {
        reasons.push("pending file changes exist in the imported store".into());
    }
    if !thread_pointers_match_import(&store, &manifest)? {
        reasons.push("one or more imported thread pointers have changed".into());
    }
    if reasons.is_empty() && !apply {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "schema_version": 1,
                    "mode": "rollback-preview",
                    "eligible": true,
                    "source_state_id": source_state_id,
                    "destination": store,
                    "retained_copy": rollback_store_path(root, source_state_id).display().to_string(),
                    "source_git_preserved": true,
                })
            );
        } else {
            println!("Git migration rollback preview");
            println!("  verified source state: {source_state_id}");
            println!(
                "  .patchwork will be moved to: {}",
                rollback_store_path(root, source_state_id).display()
            );
            println!("  .git will remain intact");
            println!("  apply with --rollback --apply --expect {source_state_id}");
        }
        return Ok(());
    }
    if !reasons.is_empty() {
        if json && !apply {
            println!(
                "{}",
                serde_json::json!({
                    "schema_version": 1,
                    "mode": "rollback-preview",
                    "eligible": false,
                    "source_state_id": source_state_id,
                    "reasons": reasons,
                    "source_git_preserved": true,
                })
            );
            return Ok(());
        }
        return Err(format!(
            "Git migration rollback is unsafe: {}",
            reasons.join("; ")
        ));
    }
    if !apply {
        return Ok(());
    }
    if expected_state != Some(source_state_id) {
        return Err(format!(
            "rollback requires --expect {source_state_id} from the latest preview"
        ));
    }
    let retained = rollback_store_path(root, source_state_id);
    if retained.exists() {
        return Err(format!(
            "rollback recovery copy already exists: {}",
            retained.display()
        ));
    }
    fs::rename(&store, &retained).map_err(display)?;
    super::sync_directory(root)?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "schema_version": 1,
                "mode": "rolled-back",
                "source_state_id": source_state_id,
                "retained_copy": retained,
                "source_git_preserved": true,
                "verified": true,
            })
        );
    } else {
        println!("Rolled back Git migration; the original .git repository is active");
        println!("  retained Patchwork recovery copy: {}", retained.display());
    }
    Ok(())
}

fn current_source_state(root: &Path, manifest: &serde_json::Value) -> Result<String, String> {
    let git_directory = PathBuf::from(
        String::from_utf8(git_output(
            root,
            &["rev-parse".into(), "--absolute-git-dir".into()],
        )?)
        .map_err(display)?
        .trim(),
    );
    if manifest["source_git_directory"].as_str() != Some(git_directory.to_string_lossy().as_ref()) {
        return Err("the source Git directory differs from the imported source".into());
    }
    current_git_state(root, &git_directory)
}

fn current_git_state(root: &Path, git_directory: &Path) -> Result<String, String> {
    let git_output = |args: &[String]| -> Result<Vec<u8>, String> {
        let output = git_command()?
            .arg(format!("--git-dir={}", git_directory.display()))
            .arg(format!("--work-tree={}", root.display()))
            .args(args)
            .output()
            .map_err(|error| format!("could not start Git adapter: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "Git adapter command failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(output.stdout)
    };
    let object_format = String::from_utf8(git_output(&[
        "rev-parse".into(),
        "--show-object-format".into(),
    ])?)
    .map_err(display)?
    .trim()
    .to_owned();
    let head = String::from_utf8(git_output(&[
        "rev-parse".into(),
        "--verify".into(),
        "HEAD".into(),
    ])?)
    .map_err(display)
    .ok()
    .map(|text| text.trim().to_owned());
    let current_ref = git_command()?
        .arg(format!("--git-dir={}", git_directory.display()))
        .arg(format!("--work-tree={}", root.display()))
        .args(["symbolic-ref", "--quiet", "HEAD"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| text.trim().to_owned());
    let refs = parse_refs(&git_output(&[
        "for-each-ref".into(),
        "--format=%(refname)%09%(objectname)%09%(objecttype)".into(),
    ])?)?;
    Ok(super::swatch_id(
        "git-migration-source",
        &serde_json::to_vec(&(&object_format, &head, &current_ref, &refs)).map_err(display)?,
    ))
}

fn finalize_import(
    root: &Path,
    apply: bool,
    expected_state: Option<&str>,
    json: bool,
) -> Result<(), String> {
    let store = root.join(".patchwork");
    let manifest_path = store.join("imports/git.json");
    let manifest: serde_json::Value = serde_json::from_slice(
        &fs::read(&manifest_path)
            .map_err(|_| "no Git-imported Patchwork store is available to finalize".to_owned())?,
    )
    .map_err(|error| format!("invalid Patchwork adoption record: {error}"))?;
    let source_state_id = manifest["source_state_id"]
        .as_str()
        .ok_or("Patchwork adoption record has no source state ID")?;
    if source_state_id.len() != 64 || !source_state_id.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("Patchwork adoption record has an invalid source state ID".into());
    }
    if manifest["finalized"].as_bool() == Some(true) {
        return Err("this Patchwork repository has already finalized Git adoption".into());
    }
    let source_git = root.join(".git");
    let metadata = fs::symlink_metadata(&source_git)
        .map_err(|_| "the original .git directory is not present".to_owned())?;
    if !metadata.file_type().is_dir()
        || source_git.join("commondir").exists()
        || source_git.join("objects/info/alternates").exists()
    {
        return Err("finalization currently requires a self-contained .git directory; linked or external Git object directories must remain in place".into());
    }
    let canonical_source = fs::canonicalize(&source_git).map_err(display)?;
    if manifest["source_git_directory"].as_str()
        != Some(canonical_source.to_string_lossy().as_ref())
    {
        return Err("the .git directory differs from the one imported into Patchwork".into());
    }
    if store.join(MIGRATION_JOURNAL).exists()
        || store.join(MIGRATION_STAGING).exists()
        || store.join(GIT_FINALIZATION_JOURNAL).exists()
    {
        return Err(
            "an interrupted migration operation must be recovered before finalization".into(),
        );
    }
    super::verify_root(&store)
        .map_err(|error| format!("the Patchwork store does not verify: {error}"))?;
    match current_source_state(root, &manifest) {
        Ok(current) if current == source_state_id => {},
        Ok(_) => return Err("the source Git state changed after import; re-import or inspect the changes before finalizing".into()),
        Err(error) => return Err(format!("the source Git repository cannot be verified: {error}")),
    }
    let retained = finalization_backup_path(root, source_state_id);
    if retained.exists() {
        return Err(format!(
            "retained source destination already exists: {}",
            retained.display()
        ));
    }
    if !apply {
        if json {
            println!(
                "{}",
                serde_json::json!({"schema_version":1,"mode":"finalize-preview","eligible":true,"source_state_id":source_state_id,"source_directory":source_git,"retained_source_directory":retained,"patchwork_verified":true})
            );
        } else {
            println!("Patchwork adoption finalization preview");
            println!("  verified source state: {source_state_id}");
            println!("  .git will be retained at: {}", retained.display());
            println!("  apply with --finalize --apply --expect {source_state_id}");
        }
        return Ok(());
    }
    if expected_state != Some(source_state_id) {
        return Err(format!(
            "finalization requires --expect {source_state_id} from the latest preview"
        ));
    }
    let _lock = super::acquire_thread_lock(&store, "adoption-finalization")?;
    match current_source_state(root, &manifest) {
        Ok(current) if current == source_state_id => {}
        Ok(_) => {
            return Err("the source Git state changed while finalization was being prepared".into())
        }
        Err(error) => {
            return Err(format!(
                "the source Git repository cannot be verified: {error}"
            ))
        }
    }
    let journal_path = store.join(GIT_FINALIZATION_JOURNAL);
    let journal = GitFinalizationJournal {
        schema_version: 1,
        source_state_id: source_state_id.to_owned(),
        source_git_directory: source_git.display().to_string(),
        retained_source_directory: retained.display().to_string(),
        phase: "intent".into(),
    };
    super::atomic_write(
        &journal_path,
        &serde_json::to_vec(&journal).map_err(display)?,
    )?;
    super::crashpoint("git-finalize-intent");
    complete_git_finalization(&store, &journal_path, journal, json)
}

fn finalization_backup_path(root: &Path, source_state_id: &str) -> PathBuf {
    let repository_name = root
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("repository");
    root.parent().unwrap_or(root).join(format!(
        ".patchwork-{repository_name}-git-source-{}",
        &source_state_id[..12]
    ))
}

fn recover_git_finalization(store: &Path, json: bool) -> Result<bool, String> {
    let journal_path = store.join(GIT_FINALIZATION_JOURNAL);
    if !journal_path.exists() {
        return Ok(false);
    }
    let _lock = super::acquire_thread_lock(store, "adoption-finalization")?;
    let journal: GitFinalizationJournal =
        serde_json::from_slice(&fs::read(&journal_path).map_err(display)?)
            .map_err(|error| format!("invalid Patchwork adoption recovery record: {error}"))?;
    if journal.schema_version != 1
        || journal.source_state_id.len() != 64
        || !journal
            .source_state_id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("Patchwork adoption recovery record has invalid identity".into());
    }
    let root = store
        .parent()
        .ok_or("Patchwork repository has no working directory")?;
    let source = root.join(".git");
    let retained = finalization_backup_path(root, &journal.source_state_id);
    if Path::new(&journal.source_git_directory) != source.as_path()
        || Path::new(&journal.retained_source_directory) != retained.as_path()
    {
        return Err("Patchwork adoption recovery paths do not match this repository".into());
    }
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(store.join("imports/git.json")).map_err(display)?)
            .map_err(|error| format!("invalid Patchwork adoption record: {error}"))?;
    if manifest["source_state_id"].as_str() != Some(journal.source_state_id.as_str()) {
        return Err(
            "Patchwork adoption recovery record does not match imported source state".into(),
        );
    }
    super::verify_root(store).map_err(|error| {
        format!("Patchwork store failed adoption recovery verification: {error}")
    })?;
    complete_git_finalization(store, &journal_path, journal, json)?;
    Ok(true)
}

fn complete_git_finalization(
    store: &Path,
    journal_path: &Path,
    mut journal: GitFinalizationJournal,
    json: bool,
) -> Result<(), String> {
    let root = store
        .parent()
        .ok_or("Patchwork repository has no working directory")?;
    super::verify_root(store)
        .map_err(|error| format!("Patchwork store failed adoption verification: {error}"))?;
    let source = PathBuf::from(&journal.source_git_directory);
    let retained = PathBuf::from(&journal.retained_source_directory);
    match (source.exists(), retained.exists()) {
        (true, false) => fs::rename(&source, &retained).map_err(display)?,
        (false, true) => {}
        (true, true) => return Err(
            "both original and retained source directories exist; recovery needs manual inspection"
                .into(),
        ),
        (false, false) => return Err(
            "neither original nor retained source directory exists; source recovery is required"
                .into(),
        ),
    }
    super::sync_directory(root)?;
    if let Some(parent) = root.parent() {
        super::sync_directory(parent)?;
    }
    super::crashpoint("git-finalize-source-retained");
    let state = current_git_state(root, &retained)?;
    if state != journal.source_state_id {
        return Err("retained source verification failed after finalization move".into());
    }
    let manifest_path = store.join("imports/git.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).map_err(display)?)
            .map_err(|error| format!("invalid Patchwork adoption record: {error}"))?;
    manifest["finalized"] = serde_json::json!(true);
    manifest["retained_source_directory"] = serde_json::json!(retained.display().to_string());
    super::atomic_write(
        &manifest_path,
        &serde_json::to_vec_pretty(&manifest).map_err(display)?,
    )?;
    journal.phase = "manifest-written".into();
    super::atomic_write(
        journal_path,
        &serde_json::to_vec(&journal).map_err(display)?,
    )?;
    super::crashpoint("git-finalize-manifest");
    let event = serde_json::json!({"schema_version":1,"operation":"patchwork-adoption-finalize","source_state_id":journal.source_state_id,"retained_source_directory":retained.display().to_string()});
    let seam_id = super::write_seam_event(store, &event)?;
    super::crashpoint("git-finalize-seam");
    fs::remove_file(journal_path).map_err(display)?;
    super::sync_directory(
        journal_path
            .parent()
            .ok_or("finalization journal has no parent")?,
    )?;
    super::crashpoint("git-finalize-cleanup");
    if json {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"mode":"finalized","source_state_id":journal.source_state_id,"retained_source_directory":retained,"seam_id":seam_id,"verified":true})
        );
    } else {
        println!(
            "Finalized Patchwork adoption; retained source at {}",
            retained.display()
        );
    }
    Ok(())
}

fn thread_pointers_match_import(
    store: &Path,
    manifest: &serde_json::Value,
) -> Result<bool, String> {
    let refs = manifest["refs"]
        .as_array()
        .ok_or("Git import record has no ref mapping list")?;
    let mut expected: BTreeMap<String, String> = refs
        .iter()
        .filter_map(|mapping| {
            Some((
                mapping["thread"].as_str()?.to_owned(),
                mapping["target_revision"].as_str()?.to_owned(),
            ))
        })
        .collect();
    expected.entry("weft".into()).or_default();
    let mut actual = BTreeMap::new();
    for entry in fs::read_dir(store.join("threads")).map_err(display)? {
        let entry = entry.map_err(display)?;
        let value = fs::read_to_string(entry.path()).map_err(display)?;
        actual.insert(
            entry.file_name().to_string_lossy().into_owned(),
            value.trim().to_owned(),
        );
    }
    Ok(actual == expected)
}

fn directory_has_files(path: &Path) -> Result<bool, String> {
    if !path.exists() {
        return Ok(false);
    }
    for item in fs::read_dir(path).map_err(display)? {
        if item
            .map_err(display)?
            .file_type()
            .map_err(display)?
            .is_file()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn rollback_store_path(root: &Path, source_state_id: &str) -> PathBuf {
    let repository_name = root
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("repository");
    root.parent().unwrap_or(root).join(format!(
        ".patchwork-{repository_name}-rollback-{}",
        &source_state_id[..12]
    ))
}

fn verify_repeat_import(plan: &ImportPlan, json: bool) -> Result<(), String> {
    let destination = &plan.destination;
    super::verify_root(destination)
        .map_err(|error| format!("existing Patchwork store failed verification: {error}"))?;
    let manifest_path = destination.join("imports/git.json");
    let bytes = fs::read(&manifest_path)
        .map_err(|error| format!("existing store has no readable Git import record: {error}"))?;
    let manifest: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("existing Git import record is invalid: {error}"))?;
    let matches = manifest["source_git_directory"].as_str()
        == Some(plan.git_directory.to_string_lossy().as_ref())
        && manifest["source_object_format"].as_str() == Some(plan.object_format.as_str())
        && manifest["source_head"].as_str() == plan.head.as_deref()
        && manifest["source_state_id"].as_str() == Some(plan.source_state_id.as_str());
    if !matches {
        return Err(format!(
            "migration destination already exists and does not match this Git source state: {}",
            destination.display()
        ));
    }
    print_report(plan, "already-applied", json, Some(true));
    Ok(())
}

fn discover_working_directory(source: &Path) -> Result<PathBuf, String> {
    let candidate = normalize_path(source)?;
    let working_directory = if candidate.file_name().is_some_and(|name| name == ".git") {
        candidate
            .parent()
            .ok_or("the Git directory has no working-directory parent")?
            .to_path_buf()
    } else {
        let output = git_output(&candidate, &["rev-parse".into(), "--show-toplevel".into()])?;
        PathBuf::from(String::from_utf8(output).map_err(display)?.trim())
    };
    normalize_path(&working_directory)
}

fn inspect(root: &Path, destination: PathBuf) -> Result<ImportPlan, String> {
    git_output(
        root,
        &[
            "fsck".into(),
            "--full".into(),
            "--strict".into(),
            "--no-reflogs".into(),
            "--no-dangling".into(),
            "--no-progress".into(),
        ],
    )
    .map_err(|error| format!("source Git integrity check failed: {error}"))?;
    let git_directory = PathBuf::from(
        String::from_utf8(git_output(
            root,
            &["rev-parse".into(), "--absolute-git-dir".into()],
        )?)
        .map_err(display)?
        .trim(),
    );
    let object_format = String::from_utf8(git_output(
        root,
        &["rev-parse".into(), "--show-object-format".into()],
    )?)
    .map_err(display)?
    .trim()
    .to_owned();
    let hash_bytes = match object_format.as_str() {
        "sha1" => 20,
        "sha256" => 32,
        other => return Err(format!("unsupported Git object format '{other}'")),
    };
    let head = optional_git_text(
        root,
        &["rev-parse".into(), "--verify".into(), "HEAD".into()],
    );
    let current_ref = optional_git_text(
        root,
        &["symbolic-ref".into(), "--quiet".into(), "HEAD".into()],
    );
    let mut warnings = Vec::new();
    if optional_git_text(
        root,
        &["rev-parse".into(), "--is-shallow-repository".into()],
    )
    .as_deref()
        == Some("true")
    {
        warnings.push("source history is shallow; unavailable ancestors cannot be imported".into());
    }
    if optional_git_text(root, &["rev-parse".into(), "--is-bare-repository".into()]).as_deref()
        != Some("true")
    {
        let working_tree_status = git_output(
            root,
            &[
                "status".into(),
                "--porcelain=v1".into(),
                "--untracked-files=all".into(),
                "--".into(),
                ":(top,exclude).patchwork".into(),
            ],
        )?;
        if !working_tree_status.is_empty() {
            warnings.push(
                "Git working tree has staged, unstaged, or untracked changes; migration imports committed refs only and leaves those files in the source".into(),
            );
        }
    }

    let raw_refs = git_output(
        root,
        &[
            "for-each-ref".into(),
            "--format=%(refname)%09%(objectname)%09%(objecttype)".into(),
        ],
    )?;
    let refs = parse_refs(&raw_refs)?;
    let mut errors = refs
        .iter()
        .filter(|(name, _, _)| name.starts_with("refs/replace/"))
        .map(|(name, _, _)| {
            format!(
                "Git replacement ref '{name}' changes object interpretation and cannot be imported safely"
            )
        })
        .collect::<Vec<_>>();
    let graft_path = String::from_utf8(git_output(
        root,
        &[
            "rev-parse".into(),
            "--git-path".into(),
            "info/grafts".into(),
        ],
    )?)
    .map_err(display)?;
    let graft_path = PathBuf::from(graft_path.trim());
    if graft_path.is_file() && fs::metadata(&graft_path).map_err(display)?.len() > 0 {
        errors
            .push("Git info/grafts changes commit parentage and cannot be imported safely".into());
    }
    let source_state_id = super::swatch_id(
        "git-migration-source",
        &serde_json::to_vec(&(&object_format, &head, &current_ref, &refs)).map_err(display)?,
    );
    let mut rev_list_args = vec![
        "rev-list".into(),
        "--all".into(),
        "--topo-order".into(),
        "--reverse".into(),
    ];
    if head.is_some() {
        rev_list_args.push("HEAD".into());
    }
    let commit_ids = output_lines(git_output(root, &rev_list_args)?)?;
    let imported_commit_ids: BTreeSet<_> = commit_ids.iter().map(String::as_str).collect();
    let reflog_commit_ids = output_lines(git_output(
        root,
        &[
            "rev-list".into(),
            "--reflog".into(),
            "--all".into(),
            "--topo-order".into(),
            "--reverse".into(),
        ],
    )?)?;
    let reflog_only_commits: BTreeSet<_> = reflog_commit_ids
        .iter()
        .filter(|id| !imported_commit_ids.contains(id.as_str()))
        .collect();
    if !reflog_only_commits.is_empty() {
        warnings.push(format!(
            "Git reflogs retain {} commit(s) not reachable from refs; migration imports committed refs only and leaves reflog-only history in the source",
            reflog_only_commits.len()
        ));
    }
    let unreachable_commits = output_lines(git_output(
        root,
        &[
            "fsck".into(),
            "--unreachable".into(),
            "--no-reflogs".into(),
            "--no-progress".into(),
        ],
    )?)?
    .into_iter()
    .filter(|line| line.starts_with("unreachable commit "))
    .filter_map(|line| line.split_whitespace().nth(2).map(str::to_owned))
    .filter(|id| !reflog_commit_ids.contains(id))
    .collect::<BTreeSet<_>>();
    if !unreachable_commits.is_empty() {
        warnings.push(format!(
            "Git object database contains {} commit(s) unreachable from refs and reflogs; migration leaves unreachable history in the source",
            unreachable_commits.len()
        ));
    }
    let mut objects_args = vec!["rev-list".into(), "--objects".into(), "--all".into()];
    if head.is_some() {
        objects_args.push("HEAD".into());
    }
    let object_ids = parse_reachable_object_ids(&git_output(root, &objects_args)?, hash_bytes);
    let infos = batch_check(root, &object_ids)?;

    let mut metadata_infos: Vec<_> = infos
        .values()
        .filter(|info| matches!(info.kind.as_str(), "commit" | "tree" | "tag"))
        .cloned()
        .collect();
    metadata_infos.sort_by(|left, right| left.id.cmp(&right.id));
    let mut commits_by_id = BTreeMap::new();
    let mut trees = BTreeMap::new();
    let mut tag_objects = BTreeMap::<String, Vec<u8>>::new();
    with_cat_file_batch(root, &metadata_infos, |info, reader| {
        match info.kind.as_str() {
            "commit" => {
                let bytes = read_object_bytes(reader, info.size)?;
                match parse_commit(&info.id, &bytes) {
                    Ok(commit) => {
                        commits_by_id.insert(info.id.clone(), commit);
                    }
                    Err(error) => errors.push(error),
                }
                Ok(())
            }
            "tree" => {
                match parse_tree(reader, info.size, hash_bytes) {
                    Ok(entries) => {
                        trees.insert(info.id.clone(), entries);
                    }
                    Err(error) => errors.push(format!("tree {}: {error}", info.id)),
                }
                Ok(())
            }
            "tag" => {
                tag_objects.insert(info.id.clone(), read_object_bytes(reader, info.size)?);
                Ok(())
            }
            _ => Ok(()),
        }
    })?;

    let mut commits = Vec::new();
    let mut commit_set = BTreeSet::new();
    for id in commit_ids {
        if !commit_set.insert(id.clone()) {
            continue;
        }
        match commits_by_id.remove(&id) {
            Some(commit) => commits.push(commit),
            None => errors.push(format!(
                "reachable revision object is missing or invalid: {id}"
            )),
        }
    }
    for commit in &commits {
        for parent in &commit.parents {
            if !commit_set.contains(parent) {
                errors.push(format!(
                    "revision {} has unavailable parent {parent} (shallow or incomplete history)",
                    commit.id
                ));
            }
        }
    }

    let mut blob_kinds = BTreeMap::<String, BTreeSet<String>>::new();
    collect_blob_kinds(&trees, &infos, &mut blob_kinds, &mut errors);
    for commit in &commits {
        let paths = flatten_tree(&commit.tree, &trees, &mut errors);
        detect_case_fold_collisions(&paths, &commit.id, &mut errors);
    }
    let refs = map_refs(refs, &infos, &tag_objects, &mut warnings);
    let unsupported_types: BTreeSet<_> = infos
        .values()
        .filter(|info| !matches!(info.kind.as_str(), "commit" | "tree" | "blob" | "tag"))
        .map(|info| info.kind.clone())
        .collect();
    for kind in unsupported_types {
        warnings.push(format!(
            "reachable Git object type '{kind}' is preserved only in the source repository"
        ));
    }

    Ok(ImportPlan {
        root: root.to_path_buf(),
        destination,
        git_directory,
        object_format,
        source_state_id,
        head,
        current_ref,
        infos,
        commits,
        revision_identities: BTreeMap::new(),
        trees,
        refs,
        blob_kinds,
        warnings,
        errors,
    })
}

fn apply_plan(mut plan: ImportPlan, json: bool) -> Result<(), String> {
    apply_plan_with_report(&mut plan, json, true)
}

fn apply_plan_with_report(plan: &mut ImportPlan, json: bool, print: bool) -> Result<(), String> {
    let temporary = plan.root.join(MIGRATION_STAGING);
    let journal_path = plan.root.join(MIGRATION_JOURNAL);
    if journal_path.exists() {
        return Err(
            "an interrupted Git import exists; run 'patchwork migrate git --recover'".into(),
        );
    }
    if temporary.exists() {
        return Err(format!(
            "unmanaged migration workspace already exists: {}",
            temporary.display()
        ));
    }
    let mut journal = MigrationJournal {
        schema_version: 1,
        phase: "building".into(),
        source_git_directory: plan.git_directory.display().to_string(),
        source_head: plan.head.clone(),
        source_state_id: plan.source_state_id.clone(),
        object_format: plan.object_format.clone(),
        temporary_name: MIGRATION_STAGING.into(),
    };
    create_migration_journal(&journal_path, &journal)?;
    super::crashpoint("git-import-intent");
    let result = (|| {
        super::initialize_repository(&temporary)?;
        super::crashpoint("git-import-building");
        populate_repository(plan, &temporary)?;
        if !plan.errors.is_empty() {
            return Err(format!(
                "migration found unrepresentable source paths: {}",
                plan.errors.join("; ")
            ));
        }
        super::verify_root(&temporary)
            .map_err(|error| format!("native migration verification failed: {error}"))?;
        journal.phase = "ready".into();
        super::atomic_write(
            &journal_path,
            &serde_json::to_vec(&journal).map_err(display)?,
        )?;
        super::crashpoint("git-import-ready");
        fs::rename(&temporary, &plan.destination).map_err(display)?;
        super::sync_directory(&plan.root)?;
        super::crashpoint("git-import-published");
        journal.phase = "published".into();
        super::atomic_write(
            &journal_path,
            &serde_json::to_vec(&journal).map_err(display)?,
        )?;
        super::crashpoint("git-import-recorded");
        remove_migration_journal(&plan.root, &journal_path)?;
        Ok(())
    })();
    if let Err(error) = result {
        if journal.phase == "building" {
            let cleanup = remove_staging_and_journal(&plan.root, &temporary, &journal_path);
            if let Err(cleanup_error) = cleanup {
                return Err(format!("{error}; import cleanup failed: {cleanup_error}"));
            }
        }
        return Err(error);
    }
    if print {
        print_report(plan, "applied", json, Some(true));
    }
    Ok(())
}

fn create_migration_journal(path: &Path, journal: &MigrationJournal) -> Result<(), String> {
    let bytes = serde_json::to_vec(journal).map_err(display)?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("cannot create migration journal: {error}"))?;
    file.write_all(&bytes).map_err(display)?;
    file.sync_all().map_err(display)?;
    super::sync_directory(path.parent().ok_or("migration journal has no parent")?)
}

fn remove_migration_journal(root: &Path, path: &Path) -> Result<(), String> {
    if path.exists() {
        fs::remove_file(path).map_err(display)?;
        super::sync_directory(root)?;
    }
    Ok(())
}

fn remove_staging_and_journal(root: &Path, staging: &Path, journal: &Path) -> Result<(), String> {
    if staging.exists() {
        fs::remove_dir_all(staging).map_err(display)?;
    }
    remove_migration_journal(root, journal)
}

fn recover_migration(root: &Path, json: bool) -> Result<(), String> {
    let journal_path = root.join(MIGRATION_JOURNAL);
    let export_journal = root.join(".patchwork").join(GIT_EXPORT_JOURNAL);
    if export_journal.exists() {
        if journal_path.exists() {
            return Err("both Git import and export recovery journals exist; resolve each operation separately".into());
        }
        let store = super::repo(root)?;
        let _lifecycle_lock = super::acquire_thread_lock(&store, "workloom-lifecycle")?;
        return recover_git_export(&store, json);
    }
    if !journal_path.exists() {
        if json {
            println!(
                "{}",
                serde_json::json!({"schema_version":1,"mode":"recovered","action":"none","verified":false})
            );
        } else {
            println!("No interrupted Git import to recover");
        }
        return Ok(());
    }
    let bytes = fs::read(&journal_path).map_err(display)?;
    let mut journal: MigrationJournal = serde_json::from_slice(&bytes)
        .map_err(|error| format!("invalid Git import journal: {error}"))?;
    if journal.schema_version != 1 || journal.temporary_name != MIGRATION_STAGING {
        return Err("unsupported or unsafe Git import journal".into());
    }
    let staging = root.join(MIGRATION_STAGING);
    let destination = root.join(".patchwork");
    let action = match journal.phase.as_str() {
        "building" => {
            if destination.exists() {
                return Err(
                    "Git import journal conflicts with a published .patchwork store".into(),
                );
            }
            remove_staging_and_journal(root, &staging, &journal_path)?;
            "rolled_back_incomplete_build"
        }
        "ready" => {
            if destination.exists() && staging.exists() {
                return Err(
                    "both migration staging and published store exist; refusing to choose one"
                        .into(),
                );
            }
            if destination.exists() {
                super::verify_root(&destination).map_err(|error| {
                    format!("published Patchwork store failed verification: {error}")
                })?;
                verify_journal_manifest(&destination, &journal)?;
            } else {
                if !staging.exists() {
                    return Err(
                        "verified migration staging store is missing; source Git data is intact"
                            .into(),
                    );
                }
                super::verify_root(&staging).map_err(|error| {
                    format!("staged Patchwork store failed verification: {error}")
                })?;
                verify_journal_manifest(&staging, &journal)?;
                fs::rename(&staging, &destination).map_err(display)?;
                super::sync_directory(root)?;
            }
            journal.phase = "published".into();
            super::atomic_write(
                &journal_path,
                &serde_json::to_vec(&journal).map_err(display)?,
            )?;
            remove_migration_journal(root, &journal_path)?;
            "published_verified_store"
        }
        "published" => {
            if !destination.exists() {
                return Err(
                    "published Patchwork store is missing; source Git data is intact".into(),
                );
            }
            super::verify_root(&destination).map_err(|error| {
                format!("published Patchwork store failed verification: {error}")
            })?;
            verify_journal_manifest(&destination, &journal)?;
            remove_migration_journal(root, &journal_path)?;
            "verified_published_store"
        }
        phase => return Err(format!("unknown Git import phase '{phase}'")),
    };
    if json {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"mode":"recovered","action":action,"verified":action != "rolled_back_incomplete_build"})
        );
    } else {
        println!("Git import recovery: {action}");
    }
    Ok(())
}

fn verify_journal_manifest(store: &Path, journal: &MigrationJournal) -> Result<(), String> {
    let bytes = fs::read(store.join("imports/git.json")).map_err(|error| {
        format!("verified Patchwork store has no readable import record: {error}")
    })?;
    let manifest: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Patchwork import record is invalid: {error}"))?;
    let matches = manifest["source_git_directory"].as_str()
        == Some(journal.source_git_directory.as_str())
        && manifest["source_object_format"].as_str() == Some(journal.object_format.as_str())
        && manifest["source_head"].as_str() == journal.source_head.as_deref()
        && manifest["source_state_id"].as_str() == Some(journal.source_state_id.as_str());
    if matches {
        Ok(())
    } else {
        Err("Patchwork store does not match the interrupted Git import journal".into())
    }
}

fn populate_repository(plan: &mut ImportPlan, destination: &Path) -> Result<(), String> {
    let (revision_ids, mappings) = import_commits(plan, destination)?;

    for mapping in &mut plan.refs {
        mapping.target_revision = mapping
            .source_target_revision
            .as_ref()
            .and_then(|source_revision| revision_ids.get(source_revision).cloned());
        if let Some(thread) = &mapping.thread {
            if let Some(revision) = &mapping.target_revision {
                super::atomic_write(
                    &destination.join("threads").join(thread),
                    revision.as_bytes(),
                )?;
            }
        }
    }
    let active_thread = plan
        .current_ref
        .as_ref()
        .and_then(|current| {
            plan.refs
                .iter()
                .find(|mapping| mapping.source_ref == *current)
        })
        .and_then(|mapping| mapping.thread.clone())
        .or_else(|| {
            plan.head
                .as_ref()
                .and_then(|head| revision_ids.get(head))
                .map(|_| "weft".to_owned())
        })
        .unwrap_or_else(|| "weft".into());
    if active_thread == "weft" {
        if let Some(head) = plan.head.as_ref().and_then(|head| revision_ids.get(head)) {
            super::atomic_write(&destination.join("threads/weft"), head.as_bytes())?;
        }
    }
    let active_revision = read_thread_revision(destination, &active_thread)?;
    super::atomic_write(&destination.join("active-thread"), active_thread.as_bytes())?;
    super::write_loom_revision(destination, active_revision.clone())?;

    fs::create_dir_all(destination.join("labels")).map_err(display)?;
    fs::create_dir_all(destination.join("imports")).map_err(display)?;
    for mapping in &plan.refs {
        if let Some(label_id) = &mapping.label_id {
            let annotation = plan
                .infos
                .get(&mapping.source_object_id)
                .filter(|info| info.kind == "tag")
                .and_then(|_| git_object_bytes(&plan.root, &mapping.source_object_id).ok())
                .unwrap_or_default();
            let label = serde_json::json!({
                "schema_version": 1,
                "name": mapping
                    .source_ref
                    .strip_prefix("refs/tags/")
                    .unwrap_or(&mapping.source_ref),
                "source_git_ref": mapping.source_ref,
                "source_object_id": mapping.source_object_id,
                "target_revision": mapping.target_revision,
                "annotation_object_hex": super::hex(&annotation),
            });
            super::atomic_write(
                &destination.join("labels").join(format!("{label_id}.json")),
                &serde_json::to_vec_pretty(&label).map_err(display)?,
            )?;
        }
    }
    let manifest = GitImportManifest {
        schema_version: 1,
        source_working_directory: plan.root.display().to_string(),
        source_git_directory: plan.git_directory.display().to_string(),
        source_object_format: plan.object_format.clone(),
        source_head: plan.head.clone(),
        source_state_id: plan.source_state_id.clone(),
        commits: mappings,
        refs: plan.refs.clone(),
        warnings: plan.warnings.clone(),
    };
    super::atomic_write(
        &destination.join("imports/git.json"),
        &serde_json::to_vec_pretty(&manifest).map_err(display)?,
    )?;
    Ok(())
}

fn import_commits(
    plan: &mut ImportPlan,
    destination: &Path,
) -> Result<(BTreeMap<String, String>, Vec<CommitMapping>), String> {
    let file_ids = import_file_objects(plan, destination)?;
    let mut revision_ids = BTreeMap::<String, String>::new();
    let mut mappings = Vec::new();
    for commit in &plan.commits {
        let paths = flatten_tree(&commit.tree, &plan.trees, &mut plan.errors);
        let mut pattern = Pattern::new();
        for (path, (git_object_id, kind, executable)) in paths {
            let file_id = file_ids
                .get(&(git_object_id.clone(), kind.clone()))
                .cloned()
                .ok_or_else(|| format!("missing imported file object for {path}"))?;
            pattern.insert(
                path,
                Entry {
                    file_id,
                    kind,
                    executable,
                },
            );
        }
        let pattern_id = super::store_pattern_swatch(destination, &pattern)?;
        let parents = commit
            .parents
            .iter()
            .map(|parent| {
                revision_ids
                    .get(parent)
                    .cloned()
                    .ok_or_else(|| format!("parent revision has not been imported: {parent}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let piece_id = super::swatch_id("patch-piece", commit.id.as_bytes());
        let mut revision = Revision {
            format: super::FORMAT,
            id: String::new(),
            piece_id,
            parents,
            pattern_id,
            path_count: pattern.len(),
            message: commit.message.clone(),
            timestamp: commit.timestamp,
            credit: None,
        };
        revision.id = super::swatch_id("revision", &super::revision_identity_bytes(&revision)?);
        let bytes = serde_json::to_vec(&revision).map_err(display)?;
        super::put_swatch_at(destination, &revision.id, &bytes)?;
        revision_ids.insert(commit.id.clone(), revision.id.clone());
        plan.revision_identities.insert(
            revision.id.clone(),
            commit
                .headers
                .iter()
                .filter(|header| {
                    header.starts_with(b"author ") || header.starts_with(b"committer ")
                })
                .map(|header| super::hex(header))
                .collect(),
        );
        mappings.push(CommitMapping {
            source_object_id: commit.id.clone(),
            native_revision: revision.id,
            source_headers_hex: commit
                .headers
                .iter()
                .map(|header| super::hex(header))
                .collect(),
        });
    }

    Ok((revision_ids, mappings))
}

fn import_file_objects(
    plan: &ImportPlan,
    destination: &Path,
) -> Result<BTreeMap<(String, String), String>, String> {
    let mut infos: Vec<_> = plan
        .blob_kinds
        .keys()
        .filter_map(|id| plan.infos.get(id).cloned())
        .collect();
    infos.sort_by(|left, right| left.id.cmp(&right.id));
    let mut object_ids = BTreeMap::<(String, String), String>::new();
    with_cat_file_batch(&plan.root, &infos, |info, reader| {
        let kinds = plan
            .blob_kinds
            .get(&info.id)
            .ok_or_else(|| format!("missing file-kind mapping for source object {}", info.id))?;
        let first_kind = kinds
            .iter()
            .next()
            .ok_or_else(|| format!("no native file kind for source object {}", info.id))?;
        if super::io_fault_matches(Some("git-import-swatch"), "write") {
            return Err(super::injected_io_failure(
                "git-import-swatch",
                "write",
                "injected filesystem write failure",
            ));
        }
        let first_id = super::put_swatch_from_reader(destination, first_kind, reader, info.size)?;
        object_ids.insert((info.id.clone(), first_kind.clone()), first_id.clone());
        if kinds.len() > 1 {
            let path = super::single_swatch_path(destination, &first_id);
            for kind in kinds.iter().skip(1) {
                let mut source = fs::File::open(&path).map_err(display)?;
                let id = super::put_swatch_from_reader(destination, kind, &mut source, info.size)?;
                object_ids.insert((info.id.clone(), kind.clone()), id);
            }
        }
        Ok(())
    })?;
    Ok(object_ids)
}

fn read_thread_revision(root: &Path, thread: &str) -> Result<Option<String>, String> {
    let content = fs::read_to_string(root.join("threads").join(thread)).map_err(display)?;
    let value = content.trim();
    Ok((!value.is_empty()).then(|| value.to_owned()))
}

fn map_refs(
    refs: Vec<(String, String, String)>,
    infos: &BTreeMap<String, ObjectInfo>,
    tags: &BTreeMap<String, Vec<u8>>,
    warnings: &mut Vec<String>,
) -> Vec<RefMapping> {
    let mut used_threads = BTreeSet::from(["weft".to_owned()]);
    let mut output = Vec::new();
    for (name, object_id, object_type) in refs {
        let mut target = object_id.clone();
        let mut followed_tags = BTreeSet::new();
        loop {
            match infos.get(&target).map(|info| info.kind.as_str()) {
                Some("commit") => break,
                Some("tag") if followed_tags.insert(target.clone()) => {
                    let Some(bytes) = tags.get(&target) else {
                        break;
                    };
                    match tag_target(bytes) {
                        Some(next) => target = next,
                        None => break,
                    }
                }
                _ => break,
            }
        }
        let source_target_revision = (infos.get(&target).map(|info| info.kind.as_str())
            == Some("commit"))
        .then(|| target.clone());
        let is_thread_ref = name.starts_with("refs/heads/") || name.starts_with("refs/remotes/");
        let thread = if is_thread_ref && source_target_revision.is_some() {
            let base = thread_name(&name);
            Some(unique_thread_name(base, &name, &mut used_threads))
        } else {
            None
        };
        let is_label_ref = !is_thread_ref;
        let label_id = is_label_ref.then(|| super::swatch_id("label", name.as_bytes()));
        if source_target_revision.is_none() {
            warnings.push(format!(
                "reference '{name}' points to a non-revision or unavailable object; its source identity is retained in imports/git.json"
            ));
        }
        if name.starts_with("refs/remotes/") && name.ends_with("/HEAD") {
            warnings.push(format!(
                "symbolic remote alias '{name}' is retained as a source reference"
            ));
        }
        output.push(RefMapping {
            source_ref: name,
            source_object_id: object_id,
            source_object_type: object_type,
            source_target_revision,
            target_revision: None,
            thread,
            label_id,
        });
    }
    output
}

fn thread_name(ref_name: &str) -> String {
    let name = ref_name
        .strip_prefix("refs/heads/")
        .map(str::to_owned)
        .or_else(|| {
            ref_name
                .strip_prefix("refs/remotes/")
                .map(|rest| format!("remote-{rest}"))
        })
        .unwrap_or_else(|| "imported".into());
    let mut result = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-') {
            result.push(byte as char);
        } else if !result.ends_with('-') {
            result.push('-');
        }
    }
    let result = result.trim_matches(['.', '-']).to_owned();
    let result = if result.is_empty() {
        "imported".into()
    } else {
        result
    };
    result.chars().take(72).collect()
}

fn unique_thread_name(base: String, source: &str, used: &mut BTreeSet<String>) -> String {
    if used.insert(base.clone()) {
        return base;
    }
    let suffix = &super::swatch_id("thread-name", source.as_bytes())[..8];
    let candidate = format!("{}-{suffix}", base.chars().take(86).collect::<String>());
    used.insert(candidate.clone());
    candidate
}

fn parse_refs(bytes: &[u8]) -> Result<Vec<(String, String, String)>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "Git reference names are not UTF-8")?;
    let mut refs = Vec::new();
    for line in text.lines() {
        let mut fields = line.split('\t');
        let name = fields.next().ok_or("malformed Git reference list")?;
        let object_id = fields.next().ok_or("malformed Git reference list")?;
        let object_type = fields.next().ok_or("malformed Git reference list")?;
        if fields.next().is_some() {
            return Err("malformed Git reference list".into());
        }
        refs.push((
            name.to_owned(),
            object_id.to_owned(),
            object_type.to_owned(),
        ));
    }
    Ok(refs)
}

fn parse_reachable_object_ids(bytes: &[u8], hash_bytes: usize) -> Vec<String> {
    let expected = hash_bytes * 2;
    let mut ids = BTreeSet::new();
    for line in bytes.split(|byte| *byte == b'\n') {
        let token = line.split(|byte| *byte == b' ').next().unwrap_or_default();
        if token.len() != expected || !token.iter().all(u8::is_ascii_hexdigit) {
            continue;
        }
        if let Ok(id) = std::str::from_utf8(token) {
            ids.insert(id.to_owned());
        }
    }
    ids.into_iter().collect()
}

fn output_lines(bytes: Vec<u8>) -> Result<Vec<String>, String> {
    String::from_utf8(bytes)
        .map(|output| output.lines().map(str::to_owned).collect())
        .map_err(display)
}

fn batch_check(root: &Path, ids: &[String]) -> Result<BTreeMap<String, ObjectInfo>, String> {
    let mut infos = BTreeMap::new();
    for chunk in ids.chunks(1024) {
        let query = write_query_file(chunk)?;
        let input = fs::File::open(&query)
            .map_err(|error| format!("cannot read migration query {}: {error}", query.display()))?;
        let output = git_command()?
            .arg("-C")
            .arg(root)
            .args(["cat-file", "--batch-check"])
            .stdin(Stdio::from(input))
            .output()
            .map_err(display);
        let _ = fs::remove_file(&query);
        let output = output?;
        if !output.status.success() {
            return Err(format!(
                "git cat-file --batch-check failed: {}",
                display(output.status)
            ));
        }
        for line in String::from_utf8(output.stdout).map_err(display)?.lines() {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() != 3 {
                return Err(format!("Git object is unavailable: {line}"));
            }
            let size = fields[2].parse::<u64>().map_err(display)?;
            infos.insert(
                fields[0].to_owned(),
                ObjectInfo {
                    id: fields[0].to_owned(),
                    kind: fields[1].to_owned(),
                    size,
                },
            );
        }
    }
    Ok(infos)
}

fn with_cat_file_batch(
    root: &Path,
    infos: &[ObjectInfo],
    mut consume: impl FnMut(
        &ObjectInfo,
        &mut BufReader<std::process::ChildStdout>,
    ) -> Result<(), String>,
) -> Result<(), String> {
    for group in batch_groups(infos, 8 * 1024 * 1024) {
        let query =
            write_query_file(&group.iter().map(|info| info.id.clone()).collect::<Vec<_>>())?;
        let input = fs::File::open(&query)
            .map_err(|error| format!("cannot read migration query {}: {error}", query.display()))?;
        let spawn = git_command()?
            .arg("-C")
            .arg(root)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::from(input))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(display);
        let mut child = match spawn {
            Ok(child) => child,
            Err(error) => {
                let _ = fs::remove_file(&query);
                return Err(error);
            }
        };
        let stdout = child
            .stdout
            .take()
            .ok_or("Git object output is unavailable")?;
        let mut reader = BufReader::new(stdout);
        let result = (|| {
            for expected in &group {
                let mut header = String::new();
                reader.read_line(&mut header).map_err(display)?;
                let fields: Vec<_> = header.split_whitespace().collect();
                if fields.len() != 3 || fields[0] != expected.id {
                    return Err(format!("unexpected Git object batch header: {header:?}"));
                }
                if fields[1] != expected.kind
                    || fields[2].parse::<u64>().map_err(display)? != expected.size
                {
                    return Err(format!(
                        "Git object metadata changed while importing {}",
                        expected.id
                    ));
                }
                consume(expected, &mut reader)?;
                let mut separator = [0u8; 1];
                reader.read_exact(&mut separator).map_err(display)?;
                if separator[0] != b'\n' {
                    return Err(format!(
                        "invalid Git object batch delimiter for {}",
                        expected.id
                    ));
                }
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = child.kill();
        }
        drop(reader);
        let status = child.wait().map_err(display)?;
        let _ = fs::remove_file(&query);
        result?;
        if !status.success() {
            return Err(format!("git cat-file --batch failed with {status}"));
        }
    }
    Ok(())
}

fn batch_groups(infos: &[ObjectInfo], max_bytes: u64) -> Vec<Vec<ObjectInfo>> {
    let mut groups = Vec::new();
    let mut current = Vec::new();
    let mut current_size = 0u64;
    for info in infos {
        if !current.is_empty() && current_size.saturating_add(info.size) > max_bytes {
            groups.push(std::mem::take(&mut current));
            current_size = 0;
        }
        current_size = current_size.saturating_add(info.size);
        current.push(info.clone());
    }
    if !current.is_empty() {
        groups.push(current);
    }
    groups
}

fn write_query_file(ids: &[String]) -> Result<PathBuf, String> {
    let path = std::env::temp_dir().join(format!(
        "patchwork-git-query-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(display)?;
    for id in ids {
        writeln!(file, "{id}").map_err(display)?;
    }
    file.sync_all().map_err(display)?;
    Ok(path)
}

fn parse_commit(id: &str, bytes: &[u8]) -> Result<CommitInfo, String> {
    let split = bytes
        .windows(2)
        .position(|window| window == b"\n\n")
        .ok_or_else(|| format!("Git revision {id} has no header/message separator"))?;
    let headers = split_headers(&bytes[..split]);
    let get_header = |name: &[u8]| {
        headers.iter().find_map(|header| {
            header
                .strip_prefix(name)
                .and_then(|rest| rest.strip_prefix(b" "))
        })
    };
    let tree = get_header(b"tree")
        .and_then(|value| std::str::from_utf8(value).ok())
        .ok_or_else(|| format!("Git revision {id} has no valid root pattern identity"))?
        .to_owned();
    let parents = headers
        .iter()
        .filter_map(|header| {
            header
                .strip_prefix(b"parent ")
                .and_then(|value| std::str::from_utf8(value).ok())
                .map(str::to_owned)
        })
        .collect();
    let committer = get_header(b"committer")
        .ok_or_else(|| format!("Git revision {id} has no committer identity"))?;
    let committer_text = std::str::from_utf8(committer)
        .map_err(|_| format!("Git revision {id} has a non-UTF-8 committer header"))?;
    let timestamp = committer_text
        .split_whitespace()
        .rev()
        .nth(1)
        .ok_or_else(|| format!("Git revision {id} has an invalid committer timestamp"))?
        .parse::<u64>()
        .map_err(|_| format!("Git revision {id} has a negative or invalid timestamp"))?;
    let message = std::str::from_utf8(&bytes[split + 2..])
        .map_err(|_| format!("Git revision {id} has a non-UTF-8 message"))?
        .to_owned();
    Ok(CommitInfo {
        id: id.to_owned(),
        tree,
        parents,
        message,
        timestamp,
        headers,
    })
}

fn split_headers(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut headers = Vec::<Vec<u8>>::new();
    for line in bytes.split(|byte| *byte == b'\n') {
        if line.first() == Some(&b' ') {
            if let Some(last) = headers.last_mut() {
                last.push(b'\n');
                last.extend_from_slice(line);
            }
        } else if !line.is_empty() {
            headers.push(line.to_vec());
        }
    }
    headers
}

fn parse_tree(
    reader: &mut impl Read,
    size: u64,
    hash_bytes: usize,
) -> Result<Vec<TreeEntry>, String> {
    let mut remaining = size;
    let mut entries = Vec::new();
    while remaining > 0 {
        let mode = read_until_byte(reader, &mut remaining, b' ')?;
        let name = read_until_byte(reader, &mut remaining, 0)?;
        if remaining < hash_bytes as u64 {
            return Err("truncated source tree object".into());
        }
        let mut raw_id = vec![0u8; hash_bytes];
        reader.read_exact(&mut raw_id).map_err(display)?;
        remaining -= hash_bytes as u64;
        entries.push(TreeEntry {
            mode: String::from_utf8(mode).map_err(display)?,
            name,
            id: super::hex(&raw_id),
        });
    }
    Ok(entries)
}

fn read_until_byte(
    reader: &mut impl Read,
    remaining: &mut u64,
    terminator: u8,
) -> Result<Vec<u8>, String> {
    let mut value = Vec::new();
    while *remaining > 0 {
        let mut byte = [0u8; 1];
        reader.read_exact(&mut byte).map_err(display)?;
        *remaining -= 1;
        if byte[0] == terminator {
            return Ok(value);
        }
        value.push(byte[0]);
    }
    Err("truncated source tree entry".into())
}

fn collect_blob_kinds(
    trees: &BTreeMap<String, Vec<TreeEntry>>,
    infos: &BTreeMap<String, ObjectInfo>,
    blob_kinds: &mut BTreeMap<String, BTreeSet<String>>,
    errors: &mut Vec<String>,
) {
    for entries in trees.values() {
        for entry in entries {
            match entry.mode.as_str() {
                "100644" | "100755" | "120000" => {
                    if infos
                        .get(&entry.id)
                        .map_or(true, |info| info.kind != "blob")
                    {
                        errors.push(format!("Git file object is missing: {}", entry.id));
                        continue;
                    }
                    let kind = if entry.mode == "120000" {
                        "symlink"
                    } else {
                        "file"
                    };
                    blob_kinds
                        .entry(entry.id.clone())
                        .or_default()
                        .insert(kind.into());
                }
                "40000" | "040000" | "160000" => {}
                other => errors.push(format!(
                    "unsupported Git file mode {other} in a reachable pattern"
                )),
            }
        }
    }
}

fn flatten_tree(
    tree_id: &str,
    trees: &BTreeMap<String, Vec<TreeEntry>>,
    errors: &mut Vec<String>,
) -> BTreeMap<String, (String, String, bool)> {
    let mut result = BTreeMap::new();
    let mut pending = vec![(tree_id.to_owned(), String::new())];
    while let Some((current_tree, prefix)) = pending.pop() {
        let Some(entries) = trees.get(&current_tree) else {
            errors.push(format!("Git pattern object is missing: {current_tree}"));
            continue;
        };
        for entry in entries {
            let name = match String::from_utf8(entry.name.clone()) {
                Ok(name) => name,
                Err(_) => {
                    errors.push(format!(
                        "non-UTF-8 repository path in Git pattern {current_tree}"
                    ));
                    continue;
                }
            };
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            if super::validate_repo_path(&path).is_err() {
                errors.push(format!(
                    "Git repository path cannot be represented: {path:?}"
                ));
                continue;
            }
            match entry.mode.as_str() {
                "40000" | "040000" => pending.push((entry.id.clone(), path)),
                "100644" | "100755" | "120000" => {
                    let kind = if entry.mode == "120000" {
                        "symlink"
                    } else {
                        "file"
                    };
                    result.insert(
                        path,
                        (entry.id.clone(), kind.into(), entry.mode == "100755"),
                    );
                }
                "160000" => errors.push(format!(
                    "submodule at '{path}' requires an explicit external reference before migration"
                )),
                other => errors.push(format!("unsupported Git file mode {other} at '{path}'")),
            }
        }
    }
    result
}

fn detect_case_fold_collisions(
    paths: &BTreeMap<String, (String, String, bool)>,
    revision: &str,
    errors: &mut Vec<String>,
) {
    let mut folded_paths = BTreeMap::<String, String>::new();
    for path in paths.keys() {
        let folded = super::portable_path_collision_key(path);
        if let Some(previous) = folded_paths.insert(folded, path.clone()) {
            if previous != *path {
                errors.push(format!(
                    "paths '{previous}' and '{path}' collide under case folding in revision {revision}"
                ));
            }
        }
    }
}

fn tag_target(bytes: &[u8]) -> Option<String> {
    bytes
        .split(|byte| *byte == b'\n')
        .take_while(|line| !line.is_empty())
        .find_map(|line| {
            line.strip_prefix(b"object ")
                .and_then(|value| std::str::from_utf8(value).ok())
                .map(str::to_owned)
        })
}

fn read_object_bytes(reader: &mut impl Read, size: u64) -> Result<Vec<u8>, String> {
    let size = usize::try_from(size).map_err(display)?;
    let mut bytes = vec![0u8; size];
    reader.read_exact(&mut bytes).map_err(display)?;
    Ok(bytes)
}

fn git_object_bytes(root: &Path, id: &str) -> Result<Vec<u8>, String> {
    git_output(root, &["cat-file".into(), "tag".into(), id.into()])
}

fn optional_git_text(root: &Path, args: &[String]) -> Option<String> {
    let output = git_output(root, args).ok()?;
    String::from_utf8(output)
        .ok()
        .map(|text| text.trim().to_owned())
}

fn git_output(root: &Path, args: &[String]) -> Result<Vec<u8>, String> {
    let output = git_command()?
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|error| format!("could not start Git adapter: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Git adapter command failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

fn normalize_path(path: &Path) -> Result<PathBuf, String> {
    fs::canonicalize(path)
        .map_err(|error| format!("cannot resolve migration path {}: {error}", path.display()))
}

fn print_report(plan: &ImportPlan, mode: &str, json: bool, verified: Option<bool>) {
    let thread_count = plan
        .refs
        .iter()
        .filter(|mapping| mapping.thread.is_some())
        .count();
    let label_count = plan
        .refs
        .iter()
        .filter(|mapping| mapping.label_id.is_some())
        .count();
    if json {
        println!(
            "{}",
            serde_json::json!({
                "schema_version": 1,
                "mode": mode,
                "source_working_directory": plan.root,
                "destination": plan.destination,
                "object_format": plan.object_format,
                "revision_count": plan.commits.len(),
                "thread_ref_count": thread_count,
                "label_count": label_count,
                "reachable_object_count": plan.infos.len(),
                "applied": verified.is_some(),
                "verified": verified.unwrap_or(false),
                "errors": plan.errors,
                "warnings": plan.warnings,
                "refs": plan.refs,
            })
        );
    } else {
        println!("Git migration {mode}");
        println!("  source: {}", plan.root.display());
        println!("  destination: {}", plan.destination.display());
        println!("  revisions: {}", plan.commits.len());
        println!("  mapped thread refs: {thread_count}");
        println!("  mapped labels: {label_count}");
        if let Some(verified) = verified {
            println!(
                "  native integrity verification: {}",
                if verified { "passed" } else { "failed" }
            );
        }
        for error in &plan.errors {
            println!("  unsupported: {error}");
        }
        for warning in &plan.warnings {
            println!("  warning: {warning}");
        }
    }
}

fn display(error: impl std::fmt::Display) -> String {
    error.to_string()
}

// Local Git-authoritative coordination. All Git subprocesses in these entry
// points use the executable selected by the trusted host.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BootstrapPreview {
    pub source_state_id: String,
    pub git_branch: String,
    pub git_head: Option<String>,
    pub commits: usize,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CoordinationStatus {
    pub schema_version: u32,
    pub git_branch: String,
    pub git_head: Option<String>,
    pub thread: String,
    pub native_tip: Option<String>,
    pub index_digest: String,
    pub pending_digest: String,
    pub mappings: BTreeMap<String, String>,
}

const COORDINATION_STATE: &str = "adapters/git/client-state.json";
const COMPATIBILITY_REPOSITORY: &str = "adapters/git/compatibility.git";

fn git_position(root: &Path) -> Result<(String, Option<String>), String> {
    let top = optional_git_text(root, &["rev-parse".into(), "--show-toplevel".into()])
        .ok_or("dual coordination requires a Git worktree")?;
    if Path::new(&top).canonicalize().map_err(display)? != root.canonicalize().map_err(display)? {
        return Err("dual coordination requires the worktree root".into());
    }
    let replacements = git_output(
        root,
        &[
            "for-each-ref".into(),
            "--format=%(refname)".into(),
            "refs/replace/".into(),
        ],
    )?;
    if !replacements.is_empty() {
        return Err("Git replacement refs are unsupported in dual mode".into());
    }
    let grafts = git_output(
        root,
        &[
            "rev-parse".into(),
            "--path-format=absolute".into(),
            "--git-path".into(),
            "info/grafts".into(),
        ],
    )?;
    let grafts = Path::new(std::str::from_utf8(&grafts).map_err(display)?.trim());
    if fs::metadata(grafts).is_ok_and(|metadata| metadata.len() > 0) {
        return Err("Git grafts are unsupported in dual mode".into());
    }
    let branch = optional_git_text(
        root,
        &["symbolic-ref".into(), "--quiet".into(), "HEAD".into()],
    )
    .ok_or("dual coordination requires a named Git branch")?;
    if !branch.starts_with("refs/heads/") {
        return Err("dual coordination requires a local Git branch".into());
    }
    let head = optional_git_text(
        root,
        &["rev-parse".into(), "--verify".into(), "HEAD".into()],
    );
    Ok((branch, head))
}

fn index_listing(root: &Path) -> Result<Vec<u8>, String> {
    let flags = git_output(root, &["ls-files".into(), "-v".into(), "-z".into()])?;
    if flags
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .any(|entry| entry[0] != b'H')
    {
        return Err(
            "sparse, assume-unchanged or unmerged Git index entries are unsupported".into(),
        );
    }
    let diff = |visibility: &str| {
        git_output(
            root,
            &[
                "diff".into(),
                "--cached".into(),
                "--raw".into(),
                "--no-renames".into(),
                "--no-ext-diff".into(),
                "--no-textconv".into(),
                visibility.into(),
            ],
        )
    };
    if diff("--ita-visible-in-index")? != diff("--ita-invisible-in-index")? {
        return Err("intent-to-add Git index entries are unsupported".into());
    }
    git_output(root, &["ls-files".into(), "--stage".into(), "-z".into()])
}

// Keep the native store out of Git's index, including for Git invocations
// outside the client. Preserve existing local exclude rules.
fn exclude_native_store(root: &Path) -> Result<(), String> {
    if !git_output(root, &["ls-files".into(), "--".into(), ".patchwork".into()])?.is_empty() {
        return Err(
            "Git already tracks .patchwork; bootstrap would overwrite tracked content".into(),
        );
    }
    let path = git_output(
        root,
        &[
            "rev-parse".into(),
            "--path-format=absolute".into(),
            "--git-path".into(),
            "info/exclude".into(),
        ],
    )?;
    let path = PathBuf::from(std::str::from_utf8(&path).map_err(display)?.trim());
    if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("Git local exclude file must not be a symbolic link".into());
    }
    let common = git_output(
        root,
        &[
            "rev-parse".into(),
            "--path-format=absolute".into(),
            "--git-common-dir".into(),
        ],
    )?;
    let common = Path::new(std::str::from_utf8(&common).map_err(display)?.trim())
        .canonicalize()
        .map_err(display)?;
    let parent = path
        .parent()
        .ok_or("invalid Git exclude path")?
        .canonicalize()
        .map_err(display)?;
    if !parent.starts_with(&common) {
        return Err("Git local exclude path is outside the Git directory".into());
    }
    let existing = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(display(error)),
    };
    let rule = b"/.patchwork/";
    if !existing
        .split(|byte| *byte == b'\n')
        .any(|line| line == rule)
    {
        let mut options = fs::OpenOptions::new();
        options.append(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW);
        }
        let mut file = options.open(&path).map_err(display)?;
        let mut addition = Vec::new();
        if !existing.is_empty() && !existing.ends_with(b"\n") {
            addition.push(b'\n');
        }
        addition.extend_from_slice(b"\n# Product OS VCS client metadata\n/.patchwork/\n");
        file.write_all(&addition).map_err(display)?;
        file.sync_all().map_err(display)?;
    }
    let ignored = git_command()?
        .arg("-C")
        .arg(root)
        .args(["check-ignore", "--no-index", "-q", "--", ".patchwork/"])
        .status()
        .map_err(display)?;
    if !ignored.success() {
        return Err(
            "Git ignore rules prevent excluding .patchwork; resolve them before bootstrap".into(),
        );
    }
    Ok(())
}

fn index_pending(
    root: &Path,
    store: &Path,
    tip: Option<&str>,
) -> Result<(String, super::PendingChanges), String> {
    let listing = index_listing(root)?;
    let digest = super::swatch_id("git-index", &listing);
    let base = tip
        .map(|id| super::pattern_for_revision(store, id))
        .transpose()?
        .unwrap_or_default();
    let mut index = Pattern::new();
    let mut blobs = BTreeMap::<(String, String), String>::new();
    for record in listing
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
    {
        let tab = record
            .iter()
            .position(|byte| *byte == b'\t')
            .ok_or("invalid Git index entry")?;
        let header = std::str::from_utf8(&record[..tab]).map_err(display)?;
        let fields: Vec<_> = header.split(' ').collect();
        let [mode, oid, stage] = fields.as_slice() else {
            return Err("invalid Git index entry".into());
        };
        if *stage != "0" || oid.bytes().all(|byte| byte == b'0') {
            return Err("unmerged and intent-to-add Git index entries are unsupported".into());
        }
        let (kind, executable) = match *mode {
            "100644" => ("file", false),
            "100755" => ("file", true),
            "120000" => ("symlink", false),
            _ => return Err(format!("unsupported Git index mode {mode}")),
        };
        let path =
            std::str::from_utf8(&record[tab + 1..]).map_err(|_| "Git index paths must be UTF-8")?;
        super::validate_repo_path(path)?;
        let key = (oid.to_string(), kind.to_owned());
        let file_id = match blobs.get(&key) {
            Some(id) => id.clone(),
            None => {
                let bytes = git_output(root, &["cat-file".into(), "blob".into(), oid.to_string()])?;
                let id = super::put_swatch(store, kind, &bytes)?;
                blobs.insert(key, id.clone());
                id
            }
        };
        index.insert(
            path.to_owned(),
            Entry {
                file_id,
                kind: kind.into(),
                executable,
            },
        );
    }
    let mut pending = super::PendingChanges::default();
    for (path, entry) in &index {
        if base.get(path) != Some(entry) {
            pending.entries.insert(path.clone(), entry.clone());
        }
    }
    for path in base.keys() {
        if !index.contains_key(path) {
            pending.removals.insert(path.clone());
        }
    }
    // Detect changes during the read before publishing any mutable state.
    if index_listing(root)? != listing {
        return Err("Git index changed while projecting".into());
    }
    Ok((digest, pending))
}

fn check_native_policy(store: &Path, thread: &str) -> Result<(), String> {
    super::ensure_stitch_command_is_read_only("record", &[])?;
    let control = super::workloom_control_root(store)?;
    let directory = store.parent().ok_or("invalid Workloom store")?;
    // The coordinator has no capability token. Repositories requiring one
    // must use an authorized host until scoped coordination is available.
    super::agent_capabilities::authorize_request(&control, directory, None, "record", &[])?;
    super::agent_capabilities::authorize_request(&control, directory, None, "include", &[])?;
    for name in [
        "stitch-checks",
        "weave-stitches",
        "weave-workflows",
        "loom-policy",
    ] {
        if fs::read_dir(store.join(name))
            .map_err(display)?
            .next()
            .is_some()
        {
            return Err(format!(
                "dual coordination with configured {name} requires native policy execution"
            ));
        }
    }
    if super::protected_threads::read(store, thread)?.is_some() {
        return Err("dual coordination cannot bypass protected thread policy".into());
    }
    Ok(())
}

fn state_path(store: &Path) -> PathBuf {
    store.join(COORDINATION_STATE)
}

fn read_state(store: &Path) -> Result<CoordinationStatus, String> {
    let state: CoordinationStatus = serde_json::from_slice(
        &fs::read(state_path(store))
            .map_err(|e| format!("dual repository is not bootstrapped: {e}"))?,
    )
    .map_err(display)?;
    if state.schema_version != 1 {
        return Err("unsupported dual coordination state".into());
    }
    super::validate_thread_name(&state.thread)?;
    Ok(state)
}

fn save_state(store: &Path, state: &CoordinationStatus) -> Result<(), String> {
    super::atomic_write(
        &state_path(store),
        &serde_json::to_vec_pretty(state).map_err(display)?,
    )
}

/// Inspect a Git worktree without changing its refs, index, or files.
pub fn bootstrap_preview(root: &Path, git: &Path) -> Result<BootstrapPreview, String> {
    let _git = trusted_git(git)?;
    let root = root.canonicalize().map_err(display)?;
    let (git_branch, git_head) = git_position(&root)?;
    index_listing(&root)?;
    let plan = inspect(&root, root.join(".patchwork"))?;
    Ok(BootstrapPreview {
        source_state_id: plan.source_state_id,
        git_branch,
        git_head,
        commits: plan.commits.len(),
        warnings: plan.warnings,
        errors: plan.errors,
    })
}

/// Publish a native Workloom and a retained Git object repository alongside
/// the existing Git metadata. Existing Worklooms are never overwritten.
pub fn bootstrap_repository(
    root: &Path,
    git: &Path,
    expected_state: &str,
) -> Result<CoordinationStatus, String> {
    let _git = trusted_git(git)?;
    let root = root.canonicalize().map_err(display)?;
    if fs::symlink_metadata(root.join(".patchwork")).is_ok() {
        return Err("a Patchwork repository already exists; bootstrap will not replace it".into());
    }
    let (branch, head) = git_position(&root)?;
    let mut plan = inspect(&root, root.join(".patchwork"))?;
    if plan.source_state_id != expected_state {
        return Err("Git refs changed since bootstrap preview".into());
    }
    if !plan.errors.is_empty() {
        return Err(format!(
            "unsupported Git history: {}",
            plan.errors.join("; ")
        ));
    }
    index_listing(&root)?;
    exclude_native_store(&root)?;
    let staging = super::workloom::StagingDirectory::new(&root, "bootstrap")?;
    let store = staging.0.join(".patchwork");
    super::initialize_repository(&store)?;
    populate_repository(&mut plan, &store)?;
    if !plan.errors.is_empty() {
        return Err(format!(
            "unsupported Git history: {}",
            plan.errors.join("; ")
        ));
    }
    let thread = super::active_thread(&store)?;
    let native_tip = super::revision_for_thread(&store, &thread)?;
    let (index_digest, pending) = index_pending(&root, &store, native_tip.as_deref())?;
    super::write_pending_changes(&store, &pending)?;
    let pending_digest = super::pending_changes_id(&pending)?;
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(store.join("imports/git.json")).map_err(display)?)
            .map_err(display)?;
    let mut mappings = BTreeMap::new();
    for commit in manifest["commits"]
        .as_array()
        .ok_or("invalid import manifest")?
    {
        mappings.insert(
            commit["source_object_id"]
                .as_str()
                .ok_or("invalid Git mapping")?
                .to_owned(),
            commit["native_revision"]
                .as_str()
                .ok_or("invalid native mapping")?
                .to_owned(),
        );
    }
    let compat = store.join(COMPATIBILITY_REPOSITORY);
    fs::create_dir_all(compat.parent().unwrap()).map_err(display)?;
    let output = git_command()?
        .args(["clone", "--mirror", "--no-local", "--"])
        .arg(&root)
        .arg(&compat)
        .output()
        .map_err(display)?;
    if !output.status.success() {
        return Err(format!(
            "could not retain original Git objects: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let remove_remote = git_command()?
        .arg("--git-dir")
        .arg(&compat)
        .args(["config", "--remove-section", "remote.origin"])
        .output()
        .map_err(display)?;
    if !remove_remote.status.success() {
        return Err("could not detach the retained Git object repository from its source".into());
    }
    for oid in mappings.keys().map(String::as_str).chain(
        plan.refs
            .iter()
            .map(|reference| reference.source_object_id.as_str()),
    ) {
        let output = git_command()?
            .arg("--git-dir")
            .arg(&compat)
            .args(["cat-file", "-e", oid])
            .output()
            .map_err(display)?;
        if !output.status.success() {
            return Err(format!("retained Git repository is missing {oid}"));
        }
    }
    let refs = git_output(
        &root,
        &[
            "for-each-ref".into(),
            "--format=%(refname)%09%(objectname)%09%(objecttype)".into(),
        ],
    )?;
    let current_refs = parse_refs(&refs)?;
    let planned_refs: Vec<_> = plan
        .refs
        .iter()
        .map(|r| {
            (
                r.source_ref.clone(),
                r.source_object_id.clone(),
                r.source_object_type.clone(),
            )
        })
        .collect();
    if git_position(&root)? != (branch.clone(), head.clone())
        || current_refs != planned_refs
        || super::swatch_id("git-index", &index_listing(&root)?) != index_digest
    {
        return Err("Git refs or index changed during bootstrap".into());
    }
    let state = CoordinationStatus {
        schema_version: 1,
        git_branch: branch,
        git_head: head,
        thread,
        native_tip,
        index_digest,
        pending_digest,
        mappings,
    };
    save_state(&store, &state)?;
    super::verify_root(&store)?;
    super::workloom::publish_directory(&store, &root.join(".patchwork"))?;
    super::sync_directory(&root)?;
    Ok(state)
}

/// Read the last verified projection state without invoking Git.
pub fn coordination_status(root: &Path) -> Result<CoordinationStatus, String> {
    let store = root.join(".patchwork");
    read_state(&store)
}

fn validate_native_state(store: &Path, state: &CoordinationStatus) -> Result<(), String> {
    if super::active_thread(store)? != state.thread {
        return Err("active Patchwork thread changed outside the coordinator".into());
    }
    check_native_policy(store, &state.thread)?;
    if super::revision_for_thread(store, &state.thread)? != state.native_tip
        || super::loom_revision(store)? != state.native_tip
    {
        return Err("Patchwork history changed outside the coordinator".into());
    }
    if super::pending_changes_id(&super::read_pending_changes(store)?)? != state.pending_digest {
        return Err("Patchwork pending changes changed outside the coordinator".into());
    }
    Ok(())
}

/// Project the exact Git index after a successful Git staging operation.
/// A repeated call after interruption is safe when the target is already present.
pub fn project_git_index(root: &Path, git: &Path) -> Result<CoordinationStatus, String> {
    let _git = trusted_git(git)?;
    let root = root.canonicalize().map_err(display)?;
    let _gate = super::acquire_repository_gate(&root, true)?;
    let store = root.join(".patchwork");
    super::recover_repo(&store)?;
    let _work = super::acquire_workloom_lock(&store)?;
    let mut state = read_state(&store)?;
    let _thread = super::acquire_thread_lock(&store, &state.thread)?;
    if git_position(&root)? != (state.git_branch.clone(), state.git_head.clone()) {
        return Err("Git HEAD changed outside the coordinator".into());
    }
    let (digest, target) = index_pending(&root, &store, state.native_tip.as_deref())?;
    let target_digest = super::pending_changes_id(&target)?;
    let current = super::pending_changes_id(&super::read_pending_changes(&store)?)?;
    // State may lag a completed native transaction after a crash.
    let mut check = state.clone();
    if current == target_digest {
        check.pending_digest = current.clone();
    }
    validate_native_state(&store, &check)?;
    if current != target_digest {
        let previous = super::read_pending_changes(&store)?;
        let mut pending = super::PendingInclude {
            previous,
            target,
            paths: Vec::new(),
            timestamp: super::unix_time()?,
            event: None,
        };
        pending.paths = pending
            .previous
            .entries
            .keys()
            .chain(pending.previous.removals.iter())
            .chain(pending.target.entries.keys())
            .chain(pending.target.removals.iter())
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        pending.event = Some(super::include_seam_event(&store, &pending)?);
        super::atomic_write(
            &store.join("pending-include.json"),
            &serde_json::to_vec(&pending).map_err(display)?,
        )?;
        super::complete_pending_include(&store, &pending)?;
    }
    state.index_digest = digest;
    state.pending_digest = target_digest;
    save_state(&store, &state)?;
    Ok(state)
}

fn import_commit_tree(root: &Path, store: &Path, head: &str) -> Result<Pattern, String> {
    let listing = git_output(
        root,
        &[
            "ls-tree".into(),
            "-r".into(),
            "-z".into(),
            "--full-tree".into(),
            head.into(),
        ],
    )?;
    let mut pattern = Pattern::new();
    let mut blobs = BTreeMap::<(String, String), String>::new();
    for record in listing
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let tab = record
            .iter()
            .position(|byte| *byte == b'\t')
            .ok_or("invalid Git tree entry")?;
        let header = std::str::from_utf8(&record[..tab]).map_err(display)?;
        let fields: Vec<_> = header.split(' ').collect();
        let [mode, object_type, oid] = fields.as_slice() else {
            return Err("invalid Git tree entry".into());
        };
        let (kind, executable) = match (*mode, *object_type) {
            ("100644", "blob") => ("file", false),
            ("100755", "blob") => ("file", true),
            ("120000", "blob") => ("symlink", false),
            _ => {
                return Err(format!(
                    "unsupported Git tree entry mode {mode} ({object_type})"
                ))
            }
        };
        let path =
            std::str::from_utf8(&record[tab + 1..]).map_err(|_| "Git tree paths must be UTF-8")?;
        super::validate_repo_path(path)?;
        let key = (oid.to_string(), kind.to_owned());
        let file_id = match blobs.get(&key) {
            Some(id) => id.clone(),
            None => {
                let bytes = git_output(root, &["cat-file".into(), "blob".into(), oid.to_string()])?;
                let id = super::put_swatch(store, kind, &bytes)?;
                blobs.insert(key, id.clone());
                id
            }
        };
        pattern.insert(
            path.to_owned(),
            Entry {
                file_id,
                kind: kind.into(),
                executable,
            },
        );
    }
    super::validate_pattern_paths(pattern.keys())?;
    Ok(pattern)
}

fn linear_successors(
    root: &Path,
    start: Option<&str>,
    target: &str,
) -> Result<Vec<String>, String> {
    if !matches!(target.len(), 40 | 64) || !target.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid Git object ID".into());
    }
    let range = match start {
        Some(start) => format!("{start}..{target}"),
        None => target.to_owned(),
    };
    let listing = git_output(
        root,
        &[
            "rev-list".into(),
            "--first-parent".into(),
            "--reverse".into(),
            "--max-count=257".into(),
            range,
        ],
    )?;
    let ids: Vec<String> = std::str::from_utf8(&listing)
        .map_err(display)?
        .lines()
        .map(str::to_owned)
        .collect();
    if ids.len() > 256 {
        return Err("remote history exceeds the 256 commit projection limit".into());
    }
    let mut previous = start.map(str::to_owned);
    for id in &ids {
        let commit = parse_commit(
            id,
            &git_output(root, &["cat-file".into(), "commit".into(), id.clone()])?,
        )?;
        if commit.parents != previous.iter().cloned().collect::<Vec<_>>() {
            return Err("remote history is not a linear successor of coordinated HEAD".into());
        }
        previous = Some(id.clone());
    }
    if previous.as_deref() != Some(target) {
        return Err("target is not a coordinated successor".into());
    }
    Ok(ids)
}

/// Compute the native identity of a linear Git descendant without changing the
/// live Workloom. Used to compare remote histories before a fast-forward.
pub fn preview_git_successor(root: &Path, git: &Path, head: &str) -> Result<String, String> {
    let _git = trusted_git(git)?;
    let root = root.canonicalize().map_err(display)?;
    let state = read_state(&root.join(".patchwork"))?;
    let commits = linear_successors(&root, state.git_head.as_deref(), head)?;
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(display)?
        .as_nanos();
    let scratch = root
        .join(".patchwork/adapters/git")
        .join(format!(".preview-{}-{stamp}", std::process::id()));
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&scratch).map_err(display)?;
    let scratch = Scratch(scratch);
    let mut tip = state.native_tip;
    for id in commits {
        let commit = parse_commit(
            &id,
            &git_output(&root, &["cat-file".into(), "commit".into(), id.clone()])?,
        )?;
        let pattern = import_commit_tree(&root, &scratch.0, &id)?;
        let pattern_id = super::store_pattern_swatch(&scratch.0, &pattern)?;
        let revision = Revision {
            format: super::FORMAT,
            id: String::new(),
            piece_id: super::swatch_id("patch-piece", id.as_bytes()),
            parents: tip.into_iter().collect(),
            pattern_id,
            path_count: pattern.len(),
            message: commit.message,
            timestamp: commit.timestamp,
            credit: None,
        };
        tip = Some(super::swatch_id(
            "revision",
            &super::revision_identity_bytes(&revision)?,
        ));
    }
    tip.ok_or_else(|| "target has no native revision".into())
}

/// Project the actual Git commit, including hook changes, without creating a
/// Git commit or modifying the working tree. Only a single direct child is accepted.
pub fn project_git_commit(root: &Path, git: &Path) -> Result<CoordinationStatus, String> {
    project_git_commit_at(root, git, None)
}

/// Project a completed Git fast-forward one linear commit at a time. Each
/// native pointer is journaled by the same machinery as a local commit.
pub fn project_git_fast_forward(
    root: &Path,
    git: &Path,
    target: &str,
) -> Result<CoordinationStatus, String> {
    let _git = trusted_git(git)?;
    let root = root.canonicalize().map_err(display)?;
    let state = read_state(&root.join(".patchwork"))?;
    let (_, head) = git_position(&root)?;
    if head.as_deref() != Some(target) {
        return Err("Git HEAD does not match the pinned fast-forward".into());
    }
    let commits = linear_successors(&root, state.git_head.as_deref(), target)?;
    for id in commits {
        project_git_commit_at(&root, git, Some(&id))?;
    }
    read_state(&root.join(".patchwork"))
}

fn project_git_commit_at(
    root: &Path,
    git: &Path,
    selected: Option<&str>,
) -> Result<CoordinationStatus, String> {
    let _git = trusted_git(git)?;
    let root = root.canonicalize().map_err(display)?;
    let _gate = super::acquire_repository_gate(&root, true)?;
    let store = root.join(".patchwork");
    super::recover_repo(&store)?;
    let _work = super::acquire_workloom_lock(&store)?;
    let mut state = read_state(&store)?;
    let _thread = super::acquire_thread_lock(&store, &state.thread)?;
    let (branch, head) = git_position(&root)?;
    let actual_head = head.ok_or("Git commit did not create a HEAD")?;
    let head = selected.unwrap_or(&actual_head).to_owned();
    if branch != state.git_branch {
        return Err("Git branch changed during commit".into());
    }
    if state.git_head.as_deref() == Some(&head) {
        validate_native_state(&store, &state)?;
        return Ok(state);
    }
    let commit = parse_commit(
        &head,
        &git_output(&root, &["cat-file".into(), "commit".into(), head.clone()])?,
    )?;
    if commit.parents != state.git_head.iter().cloned().collect::<Vec<_>>() {
        return Err("new Git commit is not the direct single-parent successor".into());
    }
    check_native_policy(&store, &state.thread)?;
    let pattern = import_commit_tree(&root, &store, &head)?;
    let pattern_id = super::store_pattern_swatch(&store, &pattern)?;
    let mut revision = Revision {
        format: super::FORMAT,
        id: String::new(),
        piece_id: super::swatch_id("patch-piece", head.as_bytes()),
        parents: state.native_tip.iter().cloned().collect(),
        pattern_id,
        path_count: pattern.len(),
        message: commit.message,
        timestamp: commit.timestamp,
        credit: None,
    };
    revision.id = super::swatch_id("revision", &super::revision_identity_bytes(&revision)?);
    let target = revision.id.clone();
    super::put_swatch_at(
        &store,
        &target,
        &serde_json::to_vec(&revision).map_err(display)?,
    )?;
    // Retain the exact original Git object before making the native pointer visible.
    let compat = store.join(COMPATIBILITY_REPOSITORY);
    let refname = format!("refs/patchwork/retained/{head}");
    let output = git_command()?
        .arg("--git-dir")
        .arg(&compat)
        .args(["fetch", "--no-tags", "--no-write-fetch-head"])
        .arg(&root)
        .arg(format!("{head}:{refname}"))
        .output()
        .map_err(display)?;
    if !output.status.success() {
        return Err(format!(
            "could not retain Git commit: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let (digest, pending) = index_pending(&root, &store, Some(&target))?;
    let current_tip = super::revision_for_thread(&store, &state.thread)?;
    if current_tip.as_deref() != Some(&target) {
        validate_native_state(&store, &state)?;
        let pending = super::PendingRecord {
            thread: state.thread.clone(),
            revision: target.clone(),
            piece_id: revision.piece_id,
            previous_revision: state.native_tip.clone(),
            pending_changes: super::PendingChanges::default(),
            pending_changes_id: state.pending_digest.clone(),
            message: revision.message,
            seam_kind: "record".into(),
            stitch_runs: Vec::new(),
            resolution_provenance: Vec::new(),
        };
        super::atomic_write(
            &store.join("pending-record.json"),
            &serde_json::to_vec(&pending).map_err(display)?,
        )?;
        super::atomic_write(
            &store.join("threads").join(&state.thread),
            target.as_bytes(),
        )?;
        super::finalize_pending_record(&store, &pending)?;
    } else {
        let current = super::read_pending_changes(&store)?;
        if super::loom_revision(&store)?.as_deref() != Some(&target)
            || (current != super::PendingChanges::default() && current != pending)
        {
            return Err("native commit projection is incomplete; inspect recovery state".into());
        }
    }
    if git_position(&root)? != (branch, Some(actual_head)) {
        return Err("Git HEAD changed while projecting; inspect coordination state".into());
    }
    state.mappings.insert(head.clone(), target.clone());
    state.git_head = Some(head);
    state.native_tip = Some(target);
    // Hooks may have changed the index again after creating the commit. Mirror
    // that actual index against the new commit, preserving staged leftovers.
    let previous = super::read_pending_changes(&store)?;
    if previous != pending {
        let mut include = super::PendingInclude {
            previous,
            target: pending.clone(),
            paths: Vec::new(),
            timestamp: super::unix_time()?,
            event: None,
        };
        include.paths = pending
            .entries
            .keys()
            .chain(pending.removals.iter())
            .cloned()
            .collect();
        include.event = Some(super::include_seam_event(&store, &include)?);
        super::atomic_write(
            &store.join("pending-include.json"),
            &serde_json::to_vec(&include).map_err(display)?,
        )?;
        super::complete_pending_include(&store, &include)?;
    }
    if super::swatch_id("git-index", &index_listing(&root)?) != digest {
        return Err("Git index changed while projecting the commit".into());
    }
    state.index_digest = digest;
    state.pending_digest = super::pending_changes_id(&pending)?;
    save_state(&store, &state)?;
    Ok(state)
}

/// Verify the saved Git and Patchwork state before a coordinated mutation.
pub fn validate_coordination(root: &Path, git: &Path) -> Result<CoordinationStatus, String> {
    let _git = trusted_git(git)?;
    let root = root.canonicalize().map_err(display)?;
    let _gate = super::acquire_repository_gate(&root, false)?;
    let store = root.join(".patchwork");
    let state = read_state(&store)?;
    validate_native_state(&store, &state)?;
    if git_position(&root)? != (state.git_branch.clone(), state.git_head.clone()) {
        return Err("Git HEAD changed outside the coordinator".into());
    }
    if super::swatch_id("git-index", &index_listing(&root)?) != state.index_digest {
        return Err("Git index changed outside the coordinator; run vcs-client sync".into());
    }
    Ok(state)
}
