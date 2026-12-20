//! In-process access to a local Workloom. Capability grants are checked for
//! every operation, including after a handle has been opened.

use super::{agent_capabilities, exchange_peers};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::BTreeSet,
    fs,
    marker::PhantomData,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

/// A handle to one existing Workloom directory. Paths passed to `include` are
/// relative to this directory.
#[derive(Clone)]
pub struct Workloom {
    directory: PathBuf,
    capability: Option<Arc<str>>,
}

/// Full-repository permissions required by a trusted Git coordinator.
#[derive(Clone, Copy, Debug)]
pub enum CoordinatorAction {
    Inspect,
    Stage,
    Commit,
    Push,
    Fetch,
    Pull,
    Recover,
}

impl std::fmt::Debug for Workloom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Workloom")
            .field("directory", &self.directory)
            .finish_non_exhaustive()
    }
}

thread_local! {
    static IDENTITY: RefCell<Option<Identity>> = const { RefCell::new(None) };
}

#[derive(Clone)]
struct Identity {
    actor: String,
    grant: String,
    prefixes: Option<Vec<String>>,
}

// Native operations are synchronous. Keeping this guard on the current
// thread prevents one caller's identity from leaking into another request.
struct IdentityGuard {
    previous: Option<Identity>,
    _thread: PhantomData<Rc<()>>,
}

impl IdentityGuard {
    fn enter(identity: Option<Identity>) -> Self {
        let previous = IDENTITY.with(|slot| slot.replace(identity));
        Self {
            previous,
            _thread: PhantomData,
        }
    }
}

impl Drop for IdentityGuard {
    fn drop(&mut self) {
        IDENTITY.with(|slot| {
            slot.replace(self.previous.take());
        });
    }
}

pub(super) fn identity_actor() -> Option<String> {
    IDENTITY.with(|slot| slot.borrow().as_ref().map(|id| id.actor.clone()))
}

pub(super) fn identity_grant() -> Option<String> {
    IDENTITY.with(|slot| slot.borrow().as_ref().map(|id| id.grant.clone()))
}

pub(super) fn identity_prefixes() -> Option<Vec<String>> {
    IDENTITY.with(|slot| slot.borrow().as_ref().and_then(|id| id.prefixes.clone()))
}

struct Access {
    _gate: Option<fs::File>,
    _identity: IdentityGuard,
    store: PathBuf,
    prefixes: Option<Vec<String>>,
}

// A private sibling workspace keeps incomplete initialization and clones away
// from their destination. Only directories created by this process are removed.
pub(super) struct StagingDirectory(pub(super) PathBuf);

impl StagingDirectory {
    pub(super) fn new(parent: &Path, purpose: &str) -> Result<Self, String> {
        for _ in 0..16 {
            let path = parent.join(format!(
                ".patchwork-{purpose}-{}",
                super::temporary_file_nonce()
            ));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.to_string()),
            }
        }
        Err("could not allocate a private Patchwork staging directory".into())
    }
}

impl Drop for StagingDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Never replace an existing destination, including an empty directory or a
// symlink created after the initial check.
pub(super) fn publish_directory(source: &Path, destination: &Path) -> Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let source =
            CString::new(source.as_os_str().as_bytes()).map_err(|_| "invalid source path")?;
        let destination = CString::new(destination.as_os_str().as_bytes())
            .map_err(|_| "invalid destination path")?;
        // SAFETY: both C strings remain valid for the duration of the syscall.
        let result = unsafe {
            #[cfg(target_os = "macos")]
            {
                libc::renamex_np(source.as_ptr(), destination.as_ptr(), libc::RENAME_EXCL) as i64
            }
            #[cfg(target_os = "linux")]
            {
                libc::syscall(
                    libc::SYS_renameat2,
                    libc::AT_FDCWD,
                    source.as_ptr(),
                    libc::AT_FDCWD,
                    destination.as_ptr(),
                    libc::RENAME_NOREPLACE,
                ) as i64
            }
        };
        if result != 0 {
            return Err(format!(
                "could not publish without replacing destination: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (source, destination);
        Err("atomic no-replace directory publication is unavailable on this platform".into())
    }
}

/// A snapshot of the local Workloom state.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkloomStatus {
    pub thread: String,
    pub loom_revision: Option<String>,
    pub thread_revision: Option<String>,
    pub stale: bool,
    pub pending: Vec<String>,
    pub modified: Vec<String>,
    pub unrecorded: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffFormat {
    Patch,
    Names,
    Quiet,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffResult {
    pub changed: bool,
    pub output: String,
}

/// A named exchange destination configured in the Workloom.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExchangePeer {
    pub name: String,
    pub endpoint: String,
    pub repository: String,
}

/// The observed result of a named-peer exchange.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExchangeReceipt {
    pub thread: String,
    pub previous_tip: Option<String>,
    pub tip: Option<String>,
}

/// A bounded history entry from the current Workloom revision.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RevisionView {
    pub id: String,
    pub piece_id: String,
    pub parents: Vec<String>,
    pub message: String,
    pub timestamp: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SnapshotEntry {
    pub path: String,
    pub swatch_id: String,
    pub kind: String,
    pub executable: bool,
}

/// A consistent view of the recorded pattern and pending changes.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkloomSnapshot {
    pub thread: String,
    pub revision: Option<String>,
    pub entries: Vec<SnapshotEntry>,
    pub pending: Vec<SnapshotEntry>,
    pub removals: Vec<String>,
}

/// Cancellation is observed before an operation starts. Once a native
/// transaction starts it runs to completion, preserving its outcome.
#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum WorkloomOperation {
    Status,
    Snapshot,
    Include {
        paths: Vec<String>,
    },
    Record {
        message: String,
        expected_tip: Option<String>,
    },
    Recover,
    Prefetch {
        peer: String,
        thread: String,
    },
    Publish {
        peer: String,
        thread: String,
        remote_thread: String,
        expected_tip: Option<String>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum WorkloomResult {
    Status(WorkloomStatus),
    Snapshot(WorkloomSnapshot),
    Included,
    Recorded { revision: String },
    Recovered { outcome: String },
    Prefetched(ExchangeReceipt),
    Published(ExchangeReceipt),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum OperationError {
    CancelledBeforeStart,
    Failed {
        message: String,
        outcome_uncertain: bool,
    },
}

impl Workloom {
    /// Retain the authorized actor identity while a synchronous coordinator
    /// projects Git changes. Projection acquires its own repository gate.
    pub fn with_coordinator_identity<T>(
        &self,
        action: CoordinatorAction,
        operation: impl FnOnce() -> T,
    ) -> Result<T, String> {
        self.authorize_coordinator(action)?;
        let (command, args, mutation): (&str, Vec<String>, bool) = match action {
            CoordinatorAction::Inspect => ("status", vec![], false),
            CoordinatorAction::Stage => ("include", vec![], true),
            CoordinatorAction::Commit => ("record", vec![], true),
            CoordinatorAction::Push => ("thread", vec!["exchange".into(), "publish".into()], true),
            CoordinatorAction::Fetch | CoordinatorAction::Pull => {
                ("thread", vec!["exchange".into(), "prefetch".into()], true)
            }
            CoordinatorAction::Recover => ("recover", vec![], true),
        };
        let access = self.access(command, &args, mutation)?;
        if access.prefixes.is_some() {
            return Err("Git coordination requires a full-repository capability grant".into());
        }
        let Access {
            _gate, _identity, ..
        } = access;
        drop(_gate);
        let result = operation();
        drop(_identity);
        Ok(result)
    }

    /// Check native grants before a coordinator operates on Git state. Git
    /// operations can affect arbitrary paths, so path-scoped grants are denied.
    pub fn authorize_coordinator(&self, action: CoordinatorAction) -> Result<(), String> {
        let checks: &[(&str, &[&str], bool)] = match action {
            CoordinatorAction::Inspect => &[("status", &[], false)],
            CoordinatorAction::Stage => &[("include", &[], true)],
            CoordinatorAction::Commit => &[("record", &[], true)],
            CoordinatorAction::Push => &[("thread", &["exchange", "publish"], true)],
            CoordinatorAction::Fetch => &[("thread", &["exchange", "prefetch"], true)],
            CoordinatorAction::Pull => &[
                ("thread", &["exchange", "prefetch"], true),
                ("record", &[], true),
            ],
            CoordinatorAction::Recover => &[("recover", &[], true)],
        };
        for (command, args, mutation) in checks {
            let arguments = args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
            let access = self.access(command, &arguments, *mutation)?;
            if access.prefixes.is_some() {
                return Err("Git coordination requires a full-repository capability grant".into());
            }
        }
        Ok(())
    }

    /// Operations exposed by this facade version. Individual calls still
    /// enforce repository policy and capability grants.
    pub fn supported_operations() -> &'static [&'static str] {
        &[
            "status",
            "snapshot",
            "include",
            "record",
            "threads",
            "history",
            "exchange_peers",
            "prefetch",
            "publish",
            "recover",
        ]
    }

    /// Open the Workloom rooted at `directory`, without searching its parents.
    pub fn open(directory: impl AsRef<Path>) -> Result<Self, String> {
        let directory = directory.as_ref().canonicalize().map_err(super::display)?;
        let handle = Self {
            directory,
            capability: None,
        };
        let _access = handle.access("status", &[], false)?;
        Ok(handle)
    }

    /// Open with a capability token. The token is never included in Debug.
    pub fn open_with_capability(directory: impl AsRef<Path>, token: &str) -> Result<Self, String> {
        let directory = directory.as_ref().canonicalize().map_err(super::display)?;
        let handle = Self {
            directory,
            capability: Some(Arc::from(token)),
        };
        let _access = handle.access("status", &[], false)?;
        Ok(handle)
    }

    /// Initialize a native repository in an existing directory.
    pub fn initialize(directory: impl AsRef<Path>) -> Result<Self, String> {
        let directory = directory.as_ref().canonicalize().map_err(super::display)?;
        if !directory.is_dir() {
            return Err("Workloom directory must be an existing directory".into());
        }
        super::ensure_stitch_command_is_read_only("init", &[])?;
        let staging = StagingDirectory::new(&directory, "init")?;
        let staged_store = staging.0.join(".patchwork");
        super::initialize_repository(&staged_store)?;
        publish_directory(&staged_store, &directory.join(".patchwork"))?;
        super::sync_directory(&directory)?;
        Ok(Self {
            directory,
            capability: None,
        })
    }

    /// Initialize an existing directory or create a single new directory.
    /// Existing files are preserved and an existing Workloom is rejected.
    pub fn initialize_at(directory: impl AsRef<Path>) -> Result<Self, String> {
        let directory = directory.as_ref();
        let created = match fs::create_dir(directory) {
            Ok(()) => true,
            Err(error)
                if error.kind() == std::io::ErrorKind::AlreadyExists && directory.is_dir() =>
            {
                false
            }
            Err(error) => return Err(format!("{}: {error}", directory.display())),
        };
        let result = Self::initialize(directory);
        if result.is_err() && created {
            let _ = fs::remove_dir(directory);
        }
        result
    }

    /// Clone the active committed thread of a local Workloom to a new path.
    /// Pending changes and unrecorded files are deliberately excluded.
    pub fn clone_local(
        source: impl AsRef<Path>,
        destination: impl AsRef<Path>,
    ) -> Result<Self, String> {
        let source = Self::open(source)?;
        let status = source.status()?;
        let access = source.access(
            "thread",
            &["exchange".into(), "prepare".into(), status.thread.clone()],
            false,
        )?;
        let destination = destination.as_ref();
        let parent = destination
            .parent()
            .ok_or("clone destination has no parent")?
            .canonicalize()
            .map_err(super::display)?;
        let name = destination
            .file_name()
            .ok_or("clone destination requires a directory name")?;
        let destination = parent.join(name);
        if fs::symlink_metadata(&destination).is_ok() {
            return Err("clone destination already exists".into());
        }
        let staging = StagingDirectory::new(&parent, "clone")?;
        let tree = staging.0.join("worktree");
        fs::create_dir(&tree).map_err(super::display)?;
        let cloned = Self::initialize(&tree)?;
        let store = cloned.directory.join(".patchwork");
        if status.thread != "weft" {
            super::thread_command_with_output(
                &tree,
                &["create".into(), status.thread.clone()],
                false,
            )?;
        }
        let package = staging.0.join("package");
        super::thread_exchange::export_local_thread(&access.store, &status.thread, &package)?;
        super::thread_exchange::import_local_thread(&store, &package, &status.thread)?;
        if status.thread == "weft" {
            super::sync_workloom(&store, &[], false)?;
        } else {
            super::activate_thread(&store, &status.thread, Some(None), false)?;
        }
        super::sync_directory(&tree)?;
        publish_directory(&tree, &destination)?;
        super::sync_directory(&parent)?;
        Self::open(destination)
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// Execute a typed operation. Errors after a mutation starts are
    /// conservatively marked uncertain until the caller inspects state.
    pub fn perform(
        &self,
        operation: WorkloomOperation,
        cancellation: &Cancellation,
    ) -> Result<WorkloomResult, OperationError> {
        if cancellation.is_cancelled() {
            return Err(OperationError::CancelledBeforeStart);
        }
        let mutation = matches!(
            operation,
            WorkloomOperation::Include { .. }
                | WorkloomOperation::Record { .. }
                | WorkloomOperation::Recover
                | WorkloomOperation::Prefetch { .. }
                | WorkloomOperation::Publish { .. }
        );
        let result = match operation {
            WorkloomOperation::Status => self.status().map(WorkloomResult::Status),
            WorkloomOperation::Snapshot => self.snapshot().map(WorkloomResult::Snapshot),
            WorkloomOperation::Include { paths } => {
                self.include(&paths).map(|()| WorkloomResult::Included)
            }
            WorkloomOperation::Record {
                message,
                expected_tip,
            } => self
                .record(&message, expected_tip.as_deref())
                .map(|revision| WorkloomResult::Recorded { revision }),
            WorkloomOperation::Recover => self
                .recover()
                .map(|outcome| WorkloomResult::Recovered { outcome }),
            WorkloomOperation::Prefetch { peer, thread } => self
                .prefetch(&peer, &thread)
                .map(WorkloomResult::Prefetched),
            WorkloomOperation::Publish {
                peer,
                thread,
                remote_thread,
                expected_tip,
            } => self
                .publish(&peer, &thread, &remote_thread, expected_tip.as_deref())
                .map(WorkloomResult::Published),
        };
        result.map_err(|message| OperationError::Failed {
            message,
            outcome_uncertain: mutation,
        })
    }

    /// Inspect recorded and pending swatch identities without reading file content.
    pub fn snapshot(&self) -> Result<WorkloomSnapshot, String> {
        let access = self.access("status", &[], false)?;
        let _lock = super::acquire_workloom_lock(&access.store)?;
        let allowed = |path: &str| {
            access.prefixes.as_ref().is_none_or(|prefixes| {
                prefixes
                    .iter()
                    .any(|prefix| path == prefix || path.starts_with(&format!("{prefix}/")))
            })
        };
        let entries = |pattern: &super::Pattern| {
            pattern
                .iter()
                .filter(|(path, _)| allowed(path))
                .map(|(path, entry)| SnapshotEntry {
                    path: path.clone(),
                    swatch_id: entry.file_id.clone(),
                    kind: entry.kind.clone(),
                    executable: entry.executable,
                })
                .collect()
        };
        let pattern = super::thread_pattern_for_status(&access.store)?;
        let pending = super::read_pending_changes(&access.store)?;
        Ok(WorkloomSnapshot {
            thread: super::active_thread(&access.store)?,
            revision: super::loom_revision(&access.store)?,
            entries: entries(&pattern),
            pending: entries(&pending.entries),
            removals: pending
                .removals
                .into_iter()
                .filter(|path| allowed(path))
                .collect(),
        })
    }

    /// Recover interrupted native operations under the exclusive repository gate.
    pub fn recover(&self) -> Result<String, String> {
        let access = self.access("recover", &[], true)?;
        super::git_migration::recover_finalization_if_present(&access.store)?;
        let outcome = super::recover_repo_force(&access.store)?;
        super::git_migration::recover_export_if_present(&access.store)?;
        Ok(outcome)
    }

    /// Fetch one configured peer thread into its exchange reference.
    pub fn prefetch(&self, peer: &str, thread: &str) -> Result<ExchangeReceipt, String> {
        super::validate_thread_name(thread)?;
        let _access = self.access(
            "thread",
            &[
                "exchange".into(),
                "prefetch".into(),
                peer.into(),
                thread.into(),
            ],
            true,
        )?;
        let (endpoint, repository) = exchange_peers::library_peer(&self.directory, peer)?;
        let args = vec![
            "--from".into(),
            endpoint,
            "--repository".into(),
            repository,
            "--thread".into(),
            thread.into(),
            "--json".into(),
        ];
        let mut receipt = ExchangeReceipt::default();
        super::thread_exchange::receive_remote_to(
            &self.directory,
            &args,
            Some(peer),
            Some(&mut receipt),
        )?;
        Ok(receipt)
    }

    /// Publish a pinned local thread to a configured peer. A missing expected
    /// tip requires the local thread to be empty.
    pub fn publish(
        &self,
        peer: &str,
        thread: &str,
        remote_thread: &str,
        expected_tip: Option<&str>,
    ) -> Result<ExchangeReceipt, String> {
        super::validate_thread_name(thread)?;
        super::validate_thread_name(remote_thread)?;
        let _access = self.access(
            "thread",
            &["exchange".into(), "publish".into(), thread.into()],
            true,
        )?;
        let (endpoint, repository) = exchange_peers::library_peer(&self.directory, peer)?;
        let args = vec![
            thread.into(),
            "--to".into(),
            endpoint,
            "--repository".into(),
            repository,
            "--as".into(),
            remote_thread.into(),
            "--json".into(),
        ];
        let mut receipt = ExchangeReceipt::default();
        super::thread_exchange::publish_direct(
            &self.directory,
            &args,
            Some(&mut receipt),
            Some(expected_tip),
            None,
        )?;
        Ok(receipt)
    }

    fn verify_peer(&self, peer: &ExchangePeer) -> Result<(), String> {
        let (endpoint, repository) = exchange_peers::library_peer(&self.directory, &peer.name)?;
        if endpoint != peer.endpoint || repository != peer.repository {
            return Err("exchange peer configuration changed".into());
        }
        Ok(())
    }

    /// Inspect a previously resolved peer without changing local exchange state.
    pub fn inspect_peer(
        &self,
        peer: &ExchangePeer,
        thread: &str,
    ) -> Result<(Option<String>, bool, bool), String> {
        let _access = self.access(
            "thread",
            &["exchange".into(), "peer".into(), "list".into()],
            false,
        )?;
        self.verify_peer(peer)?;
        super::thread_exchange::inspect_peer_thread(&peer.endpoint, &peer.repository, thread)
    }

    /// Prefetch from the resolved endpoint into the named exchange reference.
    pub fn prefetch_pinned(
        &self,
        peer: &ExchangePeer,
        thread: &str,
    ) -> Result<ExchangeReceipt, String> {
        super::validate_thread_name(thread)?;
        let _access = self.access(
            "thread",
            &[
                "exchange".into(),
                "prefetch".into(),
                peer.name.clone(),
                thread.into(),
            ],
            true,
        )?;
        self.verify_peer(peer)?;
        let args = vec![
            "--from".into(),
            peer.endpoint.clone(),
            "--repository".into(),
            peer.repository.clone(),
            "--thread".into(),
            thread.into(),
            "--json".into(),
        ];
        let mut receipt = ExchangeReceipt::default();
        super::thread_exchange::receive_remote_to(
            &self.directory,
            &args,
            Some(&peer.name),
            Some(&mut receipt),
        )?;
        Ok(receipt)
    }

    /// Publish only the pinned local tip to the inspected remote tip.
    pub fn publish_pinned(
        &self,
        peer: &ExchangePeer,
        thread: &str,
        remote_thread: &str,
        local_tip: Option<&str>,
        remote_tip: Option<&str>,
    ) -> Result<ExchangeReceipt, String> {
        super::validate_thread_name(thread)?;
        super::validate_thread_name(remote_thread)?;
        let _access = self.access(
            "thread",
            &["exchange".into(), "publish".into(), thread.into()],
            true,
        )?;
        self.verify_peer(peer)?;
        let args = vec![
            thread.into(),
            "--to".into(),
            peer.endpoint.clone(),
            "--repository".into(),
            peer.repository.clone(),
            "--as".into(),
            remote_thread.into(),
            "--json".into(),
        ];
        let mut receipt = ExchangeReceipt::default();
        super::thread_exchange::publish_direct(
            &self.directory,
            &args,
            Some(&mut receipt),
            Some(local_tip),
            Some(remote_tip),
        )?;
        Ok(receipt)
    }

    // Keep authorization identity and the repository gate for the operation.
    fn access(
        &self,
        command: &str,
        arguments: &[String],
        mutation: bool,
    ) -> Result<Access, String> {
        let gate = super::acquire_repository_gate(&self.directory, command == "recover")?;
        let store = super::repo(&self.directory)?;
        if store.parent() != Some(self.directory.as_path()) {
            return Err("expected a Workloom at the supplied directory".into());
        }
        let control_root = super::workloom_control_root(&store)?;
        let authorization = agent_capabilities::authorize_request(
            &control_root,
            &self.directory,
            self.capability.as_deref(),
            command,
            arguments,
        )?;
        let prefixes = authorization.as_ref().and_then(|a| a.path_prefixes.clone());
        // The history view contains full revision messages and ancestry.
        if command == "history" && prefixes.is_some() {
            return Err("path-scoped grants cannot inspect full revision history".into());
        }
        let identity = authorization.map(|a| Identity {
            actor: a.actor_id,
            grant: a.grant_id,
            prefixes: a.path_prefixes,
        });
        if mutation {
            super::ensure_stitch_command_is_read_only(command, arguments)?;
        }
        Ok(Access {
            _gate: gate,
            _identity: IdentityGuard::enter(identity),
            store,
            prefixes,
        })
    }

    /// Inspect the Workloom without emitting CLI output.
    pub fn status(&self) -> Result<WorkloomStatus, String> {
        let access = self.access("status", &[], false)?;
        let status = super::status_report_with_paths(
            &self.directory,
            access.prefixes.as_deref().unwrap_or(&[]),
            false,
            false,
            true,
        )?;
        Ok(WorkloomStatus {
            thread: status.thread,
            loom_revision: status.loom_revision,
            thread_revision: status.thread_revision,
            stale: status.stale,
            pending: status.pending,
            modified: status.modified,
            unrecorded: status.unrecorded,
        })
    }

    /// Git-shaped short status. NUL mode preserves path bytes as UTF-8 text
    /// without quoting and terminates each record with NUL.
    pub fn short_status(
        &self,
        branch: bool,
        untracked: bool,
        all_untracked: bool,
        nul: bool,
    ) -> Result<String, String> {
        let access = self.access("status", &[], false)?;
        let status = super::status_report_with_paths(
            &self.directory,
            access.prefixes.as_deref().unwrap_or(&[]),
            false,
            false,
            untracked,
        )?;
        let mut base = super::thread_pattern_for_status(&access.store)?;
        let mut pending = super::read_pending_changes(&access.store)?;
        if let Some(prefixes) = &access.prefixes {
            base.retain(|path, _| super::path_is_within_filters(path, prefixes));
            pending
                .entries
                .retain(|path, _| super::path_is_within_filters(path, prefixes));
            pending
                .removals
                .retain(|path| super::path_is_within_filters(path, prefixes));
        }
        let mut unrecorded = status.unrecorded;
        if !all_untracked {
            let mut grouped = BTreeSet::new();
            for path in unrecorded {
                let mut displayed = path.clone();
                for (index, _) in path.match_indices('/') {
                    let prefix = &path[..=index];
                    if !base
                        .keys()
                        .chain(pending.entries.keys())
                        .any(|tracked| tracked.starts_with(prefix))
                    {
                        displayed = prefix.to_owned();
                        break;
                    }
                }
                grouped.insert(displayed);
            }
            unrecorded = grouped.into_iter().collect();
        }
        let lines = super::git_compatibility_short_status(
            &self.directory,
            &base,
            &pending,
            &status.pending,
            &status.modified,
            &unrecorded,
            !nul,
        );
        let separator = if nul { '\0' } else { '\n' };
        let mut output = String::new();
        if branch {
            if status.thread_revision.is_none() {
                output.push_str(&format!("## No commits yet on {}", status.thread));
            } else {
                output.push_str(&format!("## {}", status.thread));
            }
            output.push(separator);
        }
        for line in lines {
            output.push_str(&line);
            output.push(separator);
        }
        Ok(output)
    }

    /// Compare the pending index with the recorded tree, or tracked working
    /// files with the pending index. Untracked files are excluded.
    pub fn diff(
        &self,
        pending: bool,
        paths: &[String],
        format: DiffFormat,
    ) -> Result<DiffResult, String> {
        let mut args = Vec::new();
        if pending {
            args.push("--pending".into());
        }
        for path in paths {
            super::validate_repo_path(path)?;
            args.extend(["--path".into(), path.clone()]);
        }
        let access = self.access("diff", &args, false)?;
        let filters = if paths.is_empty() {
            access.prefixes.as_deref().unwrap_or(&[])
        } else {
            paths
        };
        let files = super::diff_files_with_paths_mode(&self.directory, pending, filters, false)?;
        let changed = !files.is_empty();
        let output = match format {
            DiffFormat::Patch => super::render_diff(files, true),
            DiffFormat::Names => files
                .iter()
                .map(|file| format!("{}\n", file.path))
                .collect(),
            DiffFormat::Quiet => String::new(),
        };
        Ok(DiffResult { changed, output })
    }

    /// Include all visible changes in the Workloom.
    pub fn include_all(&self) -> Result<(), String> {
        let _access = self.access("include", &[], true)?;
        let status = super::status_report_with_paths(&self.directory, &[], false, false, true)?;
        let paths: BTreeSet<_> = status
            .pending
            .into_iter()
            .chain(status.modified)
            .chain(status.unrecorded)
            .collect();
        if paths.is_empty() {
            return Ok(());
        }
        super::include_with_feedback(
            &self.directory,
            &paths.into_iter().collect::<Vec<_>>(),
            false,
        )
    }

    /// Include explicit files and directories. Directory expansion follows
    /// native ignore rules and never follows directory symlinks.
    pub fn include_paths(&self, paths: &[String]) -> Result<(), String> {
        if paths.iter().any(|path| path == ".") {
            if paths.len() != 1 {
                return Err("the Workloom root must be selected on its own".into());
            }
            return self.include_all();
        }
        let _access = self.access("include", paths, true)?;
        let mut expanded = BTreeSet::new();
        for path in paths {
            super::validate_repo_path(path)?;
            let full = self.directory.join(path);
            let is_directory =
                fs::symlink_metadata(&full).is_ok_and(|meta| meta.file_type().is_dir());
            if is_directory {
                super::ensure_parent_inside_repo(&self.directory, &full)?;
                let status = super::status_report_with_paths(
                    &self.directory,
                    std::slice::from_ref(path),
                    false,
                    false,
                    true,
                )?;
                expanded.extend(
                    status
                        .pending
                        .into_iter()
                        .chain(status.modified)
                        .chain(status.unrecorded),
                );
            } else {
                expanded.insert(path.clone());
            }
        }
        if expanded.is_empty() {
            return Ok(());
        }
        super::include_with_feedback(
            &self.directory,
            &expanded.into_iter().collect::<Vec<_>>(),
            false,
        )
    }

    /// Remove selected paths from the pending changes without touching files.
    pub fn unstage(&self, paths: &[String]) -> Result<(), String> {
        let access = self.access("exclude", paths, true)?;
        let pending = super::read_pending_changes(&access.store)?;
        let base = super::thread_pattern_for_status(&access.store)?;
        let mut selected = BTreeSet::new();
        for path in paths {
            if path != "." {
                super::validate_repo_path(path)?;
            }
            let matches = |candidate: &str| {
                path == "." || candidate == path || candidate.starts_with(&format!("{path}/"))
            };
            if !base
                .keys()
                .chain(pending.entries.keys())
                .chain(pending.removals.iter())
                .any(|p| matches(p))
            {
                return Err(format!(
                    "pathspec '{path}' did not match any tracked or pending paths"
                ));
            }
            selected.extend(
                pending
                    .entries
                    .keys()
                    .chain(pending.removals.iter())
                    .filter(|p| matches(p))
                    .cloned(),
            );
        }
        if selected.is_empty() {
            return Ok(());
        }
        super::exclude_with_output(
            &self.directory,
            &selected.into_iter().collect::<Vec<_>>(),
            false,
        )
    }

    /// Create a thread at the current tip, with a guard against concurrent movement.
    pub fn create_thread(&self, name: &str, expected_tip: Option<&str>) -> Result<(), String> {
        super::validate_thread_name(name)?;
        let _access = self.access("thread", &["create".into(), name.into()], true)?;
        super::thread_command_with_output(
            &self.directory,
            &[
                "create".into(),
                name.into(),
                "--expect-current-revision".into(),
                expected_tip.unwrap_or("empty").into(),
            ],
            false,
        )
    }

    /// Activate an existing thread only from a clean, current Workloom.
    pub fn activate_thread(&self, name: &str, expected_source: Option<&str>) -> Result<(), String> {
        super::validate_thread_name(name)?;
        let _access = self.access("thread", &["activate".into(), name.into()], true)?;
        super::thread_command_with_output(
            &self.directory,
            &[
                "activate".into(),
                name.into(),
                "--expect-current-revision".into(),
                expected_source.unwrap_or("empty").into(),
            ],
            false,
        )
    }

    /// Include explicit Workloom-relative paths in the pending changes.
    pub fn include(&self, paths: &[String]) -> Result<(), String> {
        let _access = self.access("include", paths, true)?;
        super::include_with_feedback(&self.directory, paths, false)
    }

    /// Record pending changes if the active thread still has `expected_tip`.
    /// `None` requires an empty thread. Returns the new native revision ID.
    pub fn record(&self, message: &str, expected_tip: Option<&str>) -> Result<String, String> {
        let args = vec!["-m".to_owned(), message.to_owned()];
        let access = self.access("record", &args, true)?;
        let store = &access.store;
        // Native check workers currently re-enter the Patchwork CLI through
        // current_exe(). An arbitrary library host cannot dispatch them.
        // Refuse before mutation until the host has a worker transport.
        for name in [
            "stitch-checks",
            "weave-stitches",
            "weave-workflows",
            "loom-policy",
        ] {
            let entries = fs::read_dir(store.join(name)).map_err(super::display)?;
            if entries.into_iter().next().is_some() {
                return Err(
                    "record with configured checks or policies requires the Patchwork CLI".into(),
                );
            }
        }
        super::record_with_output(
            &self.directory,
            message,
            Some(expected_tip.map(str::to_owned)),
            false,
        )
    }

    /// List local thread names and their current revision IDs.
    pub fn threads(&self) -> Result<Vec<(String, Option<String>)>, String> {
        let access = self.access("thread", &["list".into()], false)?;
        let store = &access.store;
        let mut threads = Vec::new();
        for entry in fs::read_dir(store.join("threads")).map_err(super::display)? {
            let entry = entry.map_err(super::display)?;
            if !entry.file_type().map_err(super::display)?.is_file() {
                continue;
            }
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "invalid thread name")?;
            let revision = super::revision_for_thread(store, &name)?;
            threads.push((name, revision));
        }
        threads.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(threads)
    }

    /// Walk revision ancestry from the Workloom's current revision.
    /// The limit must be between 1 and 10,000.
    pub fn history(&self, limit: usize) -> Result<Vec<RevisionView>, String> {
        if !(1..=10_000).contains(&limit) {
            return Err("history limit must be between 1 and 10000".into());
        }
        let access = self.access("history", &[], false)?;
        let store = &access.store;
        let mut pending: Vec<_> = super::revision_pointer(store)?.into_iter().collect();
        let mut visited = BTreeSet::new();
        let mut revisions = Vec::new();
        while let Some(id) = pending.pop() {
            if !visited.insert(id.clone()) {
                continue;
            }
            super::verify_swatch(store, &id, "revision")?;
            let revision: super::Revision =
                serde_json::from_slice(&super::get_swatch(store, &id)?).map_err(super::display)?;
            pending.extend(revision.parents.iter().rev().cloned());
            revisions.push(RevisionView {
                id: revision.id,
                piece_id: revision.piece_id,
                parents: revision.parents,
                message: revision.message,
                timestamp: revision.timestamp,
            });
            if revisions.len() == limit {
                break;
            }
        }
        Ok(revisions)
    }

    /// Inspect configured exchange peers. This performs no network requests.
    pub fn exchange_peers(&self) -> Result<Vec<ExchangePeer>, String> {
        let _access = self.access(
            "thread",
            &["exchange".into(), "peer".into(), "list".into()],
            false,
        )?;
        Ok(exchange_peers::peer_configuration_rows(&self.directory)?
            .into_iter()
            .map(|(name, endpoint, repository)| ExchangePeer {
                name,
                endpoint,
                repository,
            })
            .collect())
    }
}
