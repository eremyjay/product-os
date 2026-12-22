#![recursion_limit = "256"]

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;
mod agent_capabilities;
mod api;
mod exchange_peers;
mod git_migration;
mod git_shim;
mod loom_coordination;
mod protected_threads;
mod stitch_checks;
#[cfg(windows)]
mod stitch_process_windows;
mod swatch_bundle;
mod swatches;
mod thread_exchange;
pub mod workloom;
/// Git-authoritative local coordination for trusted client hosts.
pub mod git_coordination {
    pub use crate::git_migration::{
        bootstrap_preview, bootstrap_repository, coordination_status, preview_git_successor,
        project_git_commit, project_git_fast_forward, project_git_index, validate_coordination,
        BootstrapPreview, CoordinationStatus,
    };
}
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

// Capability tokens are for the current process and must not reach Git hooks
// or SSH transport processes.
fn remove_agent_credentials(command: &mut Command) -> &mut Command {
    for key in [
        "PATCHWORK_CAPABILITY_TOKEN",
        "PATCHWORK_ACTOR_ID",
        "PATCHWORK_RUN_ID",
        "PATCHWORK_AGENT_ACTOR_ID",
        "PATCHWORK_AGENT_CAPABILITY_ID",
        "PATCHWORK_AGENT_PATH_PREFIXES",
    ] {
        command.env_remove(key);
    }
    command
}

const FORMAT: u32 = 7;
const REPOSITORY_FORMAT: u32 = 12;
const LOOM_MARK_VOCABULARY_VERSION: u64 = 6;
const SEAM_LAYOUT_VOCABULARY_VERSION: u64 = 7;
const SEAM_EVENT_VOCABULARY_VERSION: u64 = 8;
const STITCH_STORAGE_VOCABULARY_VERSION: u64 = 9;
const STITCH_RECORD_VOCABULARY_VERSION: u64 = 10;
const PIECE_VOCABULARY_VERSION: u64 = 11;
const NATIVE_VOCABULARY_VERSION: u64 = PIECE_VOCABULARY_VERSION;
const WORKLOOM_STATE_SCHEMA: u32 = 1;
const SWATCH_PACK_THRESHOLD: usize = 64 * 1024;
const EXPERIMENTAL_SWATCH_PACK_THRESHOLDS: [usize; 3] = [4 * 1024, 16 * 1024, 64 * 1024];
const SINGLE_SWATCH_COMPRESSION_MIN_SOURCE_BYTES: usize = 16 * 1024;
const SINGLE_SWATCH_MIN_SAVED_BYTES: usize = 4 * 1024;
const SINGLE_SWATCH_COMPRESSION_MAGIC: &[u8; 8] = b"PWSSWCH\0";
const SINGLE_SWATCH_COMPRESSION_VERSION: u8 = 1;
const SINGLE_SWATCH_COMPRESSION_HEADER: usize = 18;
const MAX_IGNORE_GLOB_INPUT_BYTES: usize = 8 * 1024;
const MAX_IGNORE_GLOB_MATCH_CELLS: usize = 4 * 1024 * 1024;
const MAX_PATCHWORKIGNORE_FILE_BYTES: usize = 1024 * 1024;
const MAX_PATCHWORKIGNORE_TOTAL_BYTES: usize = 4 * 1024 * 1024;
const MAX_PATCHWORKIGNORE_TOTAL_RULES: usize = 32 * 1024;
const MAX_WEAVE_DRAFT_BYTES: usize = 8 * 1024 * 1024;
const MAX_WEAVE_DRAFTS: usize = 128;
const MAX_WEAVE_DRAFT_TEXT_BYTES: usize = 1024 * 1024;
const MAX_WEAVE_DRAFT_TOTAL_TEXT_BYTES: usize = 4 * 1024 * 1024;
const WORKLOOM_RETENTION_SECONDS: u64 = 30 * 24 * 60 * 60;
const TRIAL_LOOM_RETENTION_SECONDS: u64 = 30 * 24 * 60 * 60;
const DIRECT_RESPONSE_OUTPUT_LIMIT: usize = 8 * 1024 * 1024;
const CORE_COMMAND_PEAK_RSS_BUDGET_BYTES: u64 = 512 * 1024 * 1024;
static TEMPORARY_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn temporary_file_nonce() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = TEMPORARY_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("{timestamp}-{sequence}")
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct Entry {
    file_id: String,
    #[serde(default = "regular_kind")]
    kind: String,
    executable: bool,
}
const LOOM_OBSERVATION_SCHEMA: u32 = 2;
const LOOM_OBSERVATION_LIMIT: u64 = 32 * 1024 * 1024;
const WORKLOOM_OBSERVATION_REUSE_MIN_BYTES: u64 = 1024 * 1024;
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct LoomFileStamp {
    byte_length: u64,
    modified_seconds: i64,
    modified_nanoseconds: i64,
    changed_seconds: i64,
    changed_nanoseconds: i64,
    device: u64,
    file: u64,
    #[serde(default)]
    file_high: u64,
    executable: bool,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct LoomPathObservation {
    stamp: LoomFileStamp,
    swatch_id: String,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct LoomObservationCache {
    schema_version: u32,
    paths: BTreeMap<String, LoomPathObservation>,
}
impl Default for LoomObservationCache {
    fn default() -> Self {
        Self {
            schema_version: LOOM_OBSERVATION_SCHEMA,
            paths: BTreeMap::new(),
        }
    }
}
struct StatusPathResult {
    path: String,
    modified: bool,
    observation_update: Option<Option<LoomPathObservation>>,
}
fn regular_kind() -> String {
    "file".into()
}
type Pattern = BTreeMap<String, Entry>;
#[derive(Serialize, Deserialize)]
struct Revision {
    format: u32,
    id: String,
    #[serde(rename = "piece_id", alias = "change_id")]
    piece_id: String,
    parents: Vec<String>,
    pattern_id: String,
    path_count: usize,
    message: String,
    timestamp: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    credit: Option<RevisionCredit>,
}
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
struct RevisionCredit {
    author_name: String,
    author_email: String,
    author_date: String,
    committer_name: String,
    committer_email: String,
    committer_date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    actor_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    run_id: Option<String>,
}
#[derive(Serialize)]
struct RevisionSummary {
    id: String,
    piece_id: String,
    parents: Vec<String>,
    message: String,
    timestamp: u64,
    path_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    credit: Option<RevisionCredit>,
}
#[derive(Serialize, Deserialize, Clone)]
struct PendingSwatchPrune {
    fingerprint: String,
    singles: Vec<String>,
    packs: Vec<String>,
    #[serde(default)]
    new_packs: Vec<String>,
    swatch_count: usize,
    byte_length: u64,
    timestamp: u64,
}
#[derive(Serialize)]
struct SwatchPruneReport {
    preview: bool,
    fingerprint: String,
    unreachable_swatches: usize,
    removable_packs: usize,
    reclaimable_bytes: u64,
    sample: Vec<String>,
    truncated: bool,
}
#[derive(Serialize, Deserialize, Default, PartialEq, Eq, Clone)]
struct PendingChanges {
    entries: Pattern,
    #[serde(default)]
    removals: BTreeSet<String>,
}
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
struct WorkloomState {
    schema_version: u32,
    revision: Option<String>,
    pending_changes: PendingChanges,
}
#[derive(Serialize, Deserialize)]
struct PendingRecord {
    #[serde(default = "default_thread_name")]
    thread: String,
    revision: String,
    #[serde(default, rename = "piece_id", alias = "change_id")]
    piece_id: String,
    previous_revision: Option<String>,
    // Read legacy recovery journals, but new journals store only a digest.
    #[serde(default, skip_serializing)]
    pending_changes: PendingChanges,
    #[serde(default)]
    pending_changes_id: String,
    message: String,
    #[serde(
        default = "default_record_seam_kind",
        rename = "seam_kind",
        alias = "operation"
    )]
    seam_kind: String,
    #[serde(default, rename = "stitch_run_ids", alias = "check_runs")]
    stitch_runs: Vec<String>,
    #[serde(default)]
    resolution_provenance: Vec<WeaveResolutionEvidence>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct WeaveResolutionEvidence {
    path: String,
    scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hunk_id: Option<String>,
    resolution: String,
    base_revision: Option<String>,
    workloom_revision: Option<String>,
    thread_revision: String,
    base_content_id: Option<String>,
    workloom_content_id: Option<String>,
    thread_content_id: Option<String>,
    selected_content_id: Option<String>,
    result_content_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    supplied_content_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct WeaveResolutionDraft {
    schema_version: u32,
    id: String,
    source_thread: String,
    target_thread: String,
    base_revision: Option<String>,
    workloom_revision: Option<String>,
    thread_revision: String,
    conflicts: Vec<WeaveResolutionDraftConflict>,
    path_resolutions: BTreeMap<String, String>,
    hunk_resolutions: BTreeMap<String, BTreeMap<String, String>>,
    created_at: u64,
    updated_at: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct WeaveResolutionDraftConflict {
    path: String,
    hunk_ids: Vec<String>,
}

struct WeaveResolutionSnapshot {
    base_revision: Option<String>,
    workloom_revision: Option<String>,
    thread_revision: String,
    conflicts: Vec<WeaveResolutionDraftConflict>,
}

struct WeaveDraftChoices {
    paths: BTreeMap<String, String>,
    hunks: BTreeMap<String, BTreeMap<String, String>>,
    json: bool,
}

struct WeaveResolutionSources<'a> {
    base_revision: Option<&'a str>,
    workloom_revision: Option<&'a str>,
    thread_revision: &'a str,
    base: Option<&'a Entry>,
    workloom: Option<&'a Entry>,
    thread: Option<&'a Entry>,
}

struct WeaveResolutionChoice {
    scope: String,
    hunk_id: Option<String>,
    resolution: String,
    selected_content_id: Option<String>,
    result_content_id: Option<String>,
    supplied_content_id: Option<String>,
}

fn weave_resolution_evidence(
    path: &str,
    sources: &WeaveResolutionSources<'_>,
    choice: WeaveResolutionChoice,
) -> WeaveResolutionEvidence {
    WeaveResolutionEvidence {
        path: path.into(),
        scope: choice.scope,
        hunk_id: choice.hunk_id,
        resolution: choice.resolution,
        base_revision: sources.base_revision.map(str::to_owned),
        workloom_revision: sources.workloom_revision.map(str::to_owned),
        thread_revision: sources.thread_revision.into(),
        base_content_id: sources.base.map(|entry| entry.file_id.clone()),
        workloom_content_id: sources.workloom.map(|entry| entry.file_id.clone()),
        thread_content_id: sources.thread.map(|entry| entry.file_id.clone()),
        selected_content_id: choice.selected_content_id,
        result_content_id: choice.result_content_id,
        supplied_content_id: choice.supplied_content_id,
    }
}

// Revision IDs are immutable content identities. Keep their canonical identity
// bytes on the original field spelling so renaming the serialized field does
// not change any existing revision ID. Newly stored revision payloads use the
// native `piece_id` spelling; readers accept the legacy spelling above.
#[derive(Serialize)]
struct RevisionIdentity<'a> {
    format: u32,
    id: &'a str,
    #[serde(rename = "change_id")]
    piece_id: &'a str,
    parents: &'a [String],
    pattern_id: &'a str,
    path_count: usize,
    message: &'a str,
    timestamp: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    credit: Option<&'a RevisionCredit>,
}

fn revision_identity_bytes(revision: &Revision) -> Result<Vec<u8>, String> {
    if let Some(credit) = revision.credit.as_ref() {
        validate_revision_credit(credit)?;
    }
    serde_json::to_vec(&RevisionIdentity {
        format: revision.format,
        id: &revision.id,
        piece_id: &revision.piece_id,
        parents: &revision.parents,
        pattern_id: &revision.pattern_id,
        path_count: revision.path_count,
        message: &revision.message,
        timestamp: revision.timestamp,
        credit: revision.credit.as_ref(),
    })
    .map_err(display)
}
struct RevisionRequest<'a> {
    thread: &'a str,
    expected_previous_revision: Option<String>,
    parents: Vec<String>,
    pattern: Pattern,
    pending_changes_id: String,
    message: &'a str,
    operation: &'a str,
    piece_id: Option<&'a str>,
    stitch_runs: Vec<String>,
    resolution_provenance: Vec<WeaveResolutionEvidence>,
}
#[derive(Serialize, Deserialize)]
struct PendingLoomUpdate {
    #[serde(default, rename = "seam_kind", alias = "operation")]
    seam_kind: String,
    #[serde(default)]
    timestamp: u64,
    source: String,
    target: String,
    #[serde(default)]
    source_revision: Option<String>,
    #[serde(default)]
    target_revision: Option<String>,
    #[serde(default)]
    source_pattern: Option<Pattern>,
    #[serde(default)]
    result_pattern: Option<Pattern>,
    #[serde(default)]
    pending_changes: Option<PendingChanges>,
    #[serde(default)]
    #[serde(rename = "recovery_loom_mark", alias = "recovery_checkpoint")]
    recovery_loom_mark: Option<String>,
    #[serde(default, rename = "undo_of_seam_id", alias = "undo_of")]
    undo_of_seam_id: Option<String>,
    #[serde(default, rename = "stitch_run_ids", alias = "check_runs")]
    stitch_runs: Vec<String>,
}
#[derive(Serialize, Deserialize)]
struct PendingInclude {
    previous: PendingChanges,
    target: PendingChanges,
    paths: Vec<String>,
    timestamp: u64,
    #[serde(default)]
    event: Option<serde_json::Value>,
}
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
struct PendingPathState {
    path: String,
    entry: Option<Entry>,
    removed: bool,
}
#[derive(Serialize, Deserialize)]
struct PendingIncludeUndo {
    #[serde(rename = "seam_id", alias = "operation_id")]
    seam_id: String,
    previous: Vec<PendingPathState>,
    target: Vec<PendingPathState>,
    timestamp: u64,
    event: serde_json::Value,
}
#[derive(Serialize, Deserialize)]
struct PendingThreadCreate {
    thread: String,
    revision: Option<String>,
    timestamp: u64,
    #[serde(default)]
    operation_nonce: String,
}
#[derive(Serialize, Deserialize)]
struct PendingThreadCreateUndo {
    #[serde(rename = "seam_id", alias = "operation_id")]
    seam_id: String,
    thread: String,
    revision: Option<String>,
    timestamp: u64,
    event: serde_json::Value,
}
#[derive(Serialize, Deserialize)]
struct PendingMove {
    thread: String,
    source: Option<String>,
    target: Option<String>,
    #[serde(rename = "seam_kind", alias = "operation")]
    seam_kind: String,
    timestamp: u64,
    #[serde(default, rename = "undo_of_seam_id", alias = "undo_of")]
    undo_of_seam_id: Option<String>,
    #[serde(default, rename = "stitch_run_ids", alias = "check_runs")]
    stitch_runs: Vec<String>,
}
#[derive(Serialize, Deserialize, Clone)]
struct LoomMark {
    format: u32,
    id: String,
    thread: String,
    base_revision: Option<String>,
    pattern: Pattern,
    pending_changes: PendingChanges,
    message: String,
    timestamp: u64,
}
#[derive(Serialize, Deserialize)]
struct PendingRestore {
    #[serde(rename = "source_loom_mark", alias = "source_checkpoint")]
    source_loom_mark: String,
    #[serde(rename = "target_loom_mark", alias = "target_checkpoint")]
    target_loom_mark: String,
    timestamp: u64,
    #[serde(default, rename = "undo_of_seam_id", alias = "undo_of")]
    undo_of_seam_id: Option<String>,
    #[serde(default)]
    restore_loom_revision: bool,
    #[serde(default)]
    loom_revision: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct PendingLoomMark {
    #[serde(rename = "loom_mark", alias = "checkpoint")]
    loom_mark: LoomMark,
}
#[derive(Serialize, Deserialize)]
struct PendingLoomMarkUndo {
    #[serde(rename = "loom_mark", alias = "checkpoint")]
    loom_mark: String,
    thread: String,
    #[serde(rename = "undo_of_seam_id", alias = "undo_of")]
    undo_of_seam_id: String,
    timestamp: u64,
}
#[derive(Clone, Serialize, Deserialize)]
struct WorkloomRecord {
    schema_version: u32,
    id: String,
    name: String,
    path: String,
    thread: String,
    #[serde(default)]
    base_revision: Option<String>,
    created_at: u64,
    #[serde(default)]
    task_id: Option<String>,
    #[serde(default)]
    actor_id: Option<String>,
    #[serde(default)]
    archived: bool,
    #[serde(default)]
    archive_path: Option<String>,
    #[serde(default)]
    #[serde(rename = "archive_loom_mark", alias = "archive_checkpoint")]
    archive_loom_mark: Option<String>,
    #[serde(default)]
    archived_at: Option<u64>,
    #[serde(default)]
    pruned: bool,
    #[serde(default)]
    pruned_at: Option<u64>,
    #[serde(
        default,
        rename = "last_workloom_lifecycle_seam_id",
        alias = "last_workloom_lifecycle_operation_id"
    )]
    last_workloom_lifecycle_seam_id: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct PendingWorkloomLifecycle {
    action: String,
    record: WorkloomRecord,
    archive_path: String,
    #[serde(default)]
    #[serde(rename = "loom_mark", alias = "checkpoint")]
    loom_mark: Option<String>,
    #[serde(default)]
    purge_path: Option<String>,
    #[serde(default)]
    expected_fingerprint: Option<String>,
    #[serde(default)]
    #[serde(rename = "discard_unmarked", alias = "discard_uncheckpointed")]
    discard_unmarked: bool,
    #[serde(default, rename = "undo_of_seam_id", alias = "undo_of")]
    undo_of_seam_id: Option<String>,
    timestamp: u64,
}
#[derive(Serialize, Deserialize)]
struct PendingWorkloomCreate {
    record: WorkloomRecord,
    base_revision: Option<String>,
    temporary_path: String,
}
#[derive(Serialize, Deserialize, Clone)]
struct TrialLoomRecord {
    schema_version: u32,
    id: String,
    name: String,
    source_thread: String,
    base_revision: Option<String>,
    thread: String,
    workloom: String,
    path: String,
    #[serde(rename = "base_loom_mark", alias = "base_checkpoint")]
    base_loom_mark: String,
    #[serde(default)]
    #[serde(rename = "discard_loom_mark", alias = "discard_checkpoint")]
    discard_loom_mark: Option<String>,
    status: String,
    promoted_into: Option<String>,
    #[serde(default)]
    task_id: Option<String>,
    #[serde(default)]
    actor_id: Option<String>,
    created_at: u64,
    updated_at: u64,
}
#[derive(Serialize, Deserialize)]
struct PendingTrialLoom {
    action: String,
    record: TrialLoomRecord,
    #[serde(default)]
    target_thread: Option<String>,
    #[serde(default)]
    target_previous_revision: Option<String>,
    #[serde(default)]
    source_revision: Option<String>,
    #[serde(default, rename = "stitch_run_ids")]
    stitch_run_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ci_cd_candidate_pattern_id: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct PendingTrialLoomPrune {
    record: TrialLoomRecord,
    purge_path: String,
    expected_fingerprint: String,
    #[serde(rename = "discard_unmarked", alias = "discard_uncheckpointed")]
    discard_unmarked: bool,
    timestamp: u64,
}
#[derive(Serialize)]
struct Status {
    schema_version: u32,
    repository: &'static str,
    workloom: Option<String>,
    workloom_id: Option<String>,
    task_id: Option<String>,
    actor_id: Option<String>,
    thread: String,
    loom_revision: Option<String>,
    thread_revision: Option<String>,
    stale: bool,
    pending: Vec<String>,
    modified: Vec<String>,
    unrecorded: Vec<String>,
    #[serde(skip)]
    git_short_status: Vec<String>,
}

pub fn run_cli() {
    let args: Vec<String> = env::args().skip(1).collect();
    let response_requested = args.iter().any(|argument| argument == "--response=json");
    if response_requested && args.first().map(String::as_str) != Some("api") {
        let command_args: Vec<_> = args
            .into_iter()
            .filter(|argument| argument != "--response=json")
            .collect();
        let exit_code = run_cli_with_response(&command_args);
        if exit_code != 0 {
            process::exit(exit_code);
        }
        return;
    }
    if let Err(error) = run_with_repository_gate() {
        eprintln!("patchwork: {error}");
        if env::var("PATCHWORK_BENCHMARK_COMPRESSION_METRICS").is_ok_and(|v| v == "on") {
            swatches::emit_compression_metrics();
        }
        process::exit(2);
    }
    report_core_command_rss_budget();
    if env::var("PATCHWORK_BENCHMARK_COMPRESSION_METRICS").is_ok_and(|v| v == "on") {
        swatches::emit_compression_metrics();
    }
}

#[cfg(unix)]
fn report_core_command_rss_budget() {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: getrusage initializes the structure when it succeeds.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return;
    }
    // macOS reports ru_maxrss in bytes; other supported Unix targets report KiB.
    let peak_bytes = unsafe {
        let rss = usage.assume_init().ru_maxrss.max(0) as u64;
        if cfg!(target_os = "macos") {
            rss
        } else {
            rss.saturating_mul(1024)
        }
    };
    if peak_bytes > CORE_COMMAND_PEAK_RSS_BUDGET_BYTES {
        eprintln!(
            "patchwork: resource budget observation: peak command RSS {} MiB exceeds the approved {} MiB target",
            peak_bytes / (1024 * 1024),
            CORE_COMMAND_PEAK_RSS_BUDGET_BYTES / (1024 * 1024)
        );
    }
}

#[cfg(not(unix))]
fn report_core_command_rss_budget() {}

fn run_cli_with_response(args: &[String]) -> i32 {
    let executable = match env::current_exe() {
        Ok(executable) => executable,
        Err(error) => {
            emit_direct_response(
                serde_json::Value::Null,
                error.to_string(),
                false,
                Some((2, "could not locate the Patchwork executable".into())),
            );
            return 2;
        }
    };
    let mut command = Command::new(executable);
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            emit_direct_response(
                serde_json::Value::Null,
                error.to_string(),
                false,
                Some((2, "could not start the Patchwork command".into())),
            );
            return 2;
        }
    };
    let stdout = child.stdout.take().expect("captured Patchwork stdout");
    let stderr = child.stderr.take().expect("captured Patchwork stderr");
    let stdout_reader = std::thread::spawn(move || read_direct_output(stdout));
    let stderr_reader = std::thread::spawn(move || read_direct_output(stderr));
    let status = match child.wait() {
        Ok(status) => status,
        Err(error) => {
            emit_direct_response(
                serde_json::Value::Null,
                error.to_string(),
                false,
                Some((2, "could not wait for the Patchwork command".into())),
            );
            return 2;
        }
    };
    let (stdout, stdout_truncated) = stdout_reader.join().unwrap_or_default();
    let (stderr, stderr_truncated) = stderr_reader.join().unwrap_or_default();
    let stdout_text = String::from_utf8_lossy(&stdout).into_owned();
    let diagnostics = String::from_utf8_lossy(&stderr).into_owned();
    let data = if stdout_text.trim().is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&stdout).unwrap_or_else(|_| serde_json::json!({"text": stdout_text}))
    };
    let exit_code = status.code().unwrap_or(1);
    let error = (!status.success()).then(|| {
        let message = if diagnostics.trim().is_empty() {
            format!("Patchwork command exited with status {status}")
        } else {
            diagnostics.trim().to_owned()
        };
        (exit_code, message)
    });
    emit_direct_response(
        data,
        diagnostics,
        stdout_truncated || stderr_truncated,
        error,
    );
    exit_code
}

fn read_direct_output(mut reader: impl Read) -> (Vec<u8>, bool) {
    let mut output = Vec::new();
    let mut buffer = [0u8; 8192];
    let mut truncated = false;
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                let retained = count.min(DIRECT_RESPONSE_OUTPUT_LIMIT.saturating_sub(output.len()));
                output.extend_from_slice(&buffer[..retained]);
                truncated |= retained < count;
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                truncated = true;
                break;
            }
        }
    }
    (output, truncated)
}

fn emit_direct_response(
    data: serde_json::Value,
    diagnostics: String,
    truncated: bool,
    error: Option<(i32, String)>,
) {
    let error = error.map_or(serde_json::Value::Null, |(exit_code, message)| {
        serde_json::json!({
            "code": "command_failed",
            "message": message,
            "exit_code": exit_code,
            "recovery_hint": serde_json::Value::Null
        })
    });
    let response = serde_json::json!({
        "schema_version": 1,
        "request_id": serde_json::Value::Null,
        "ok": error.is_null(),
        "data": data,
        "authorization": serde_json::Value::Null,
        "diagnostics": diagnostics,
        "truncated": truncated,
        "idempotency_replayed": false,
        "error": error
    });
    println!("{response}");
    let _ = std::io::stdout().flush();
}

fn run_with_repository_gate() -> Result<(), String> {
    let cwd = env::current_dir().map_err(display)?;
    let args: Vec<String> = env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("help");
    if command == "api" {
        return run();
    }
    let exclusive = command == "recover"
        || (command == "swatch"
            && args.get(1).map(String::as_str) == Some("prune")
            && args.iter().any(|argument| argument == "--apply"));
    let _repository_gate = acquire_repository_gate(&cwd, exclusive)?;
    run()
}

fn acquire_repository_gate(cwd: &Path, exclusive: bool) -> Result<Option<fs::File>, String> {
    let mut at = Some(cwd);
    while let Some(path) = at {
        let store = path.join(".patchwork");
        if store.join("format.json").is_file() {
            let locks = store.join("locks");
            fs::create_dir_all(&locks).map_err(display)?;
            let file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(locks.join("repository-access.lock"))
                .map_err(display)?;
            let marker_version = fs::read(store.join("format.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                .and_then(|marker| {
                    marker
                        .get("format_version")
                        .and_then(serde_json::Value::as_u64)
                })
                .unwrap_or_default();
            let vocabulary_version = serde_json::from_slice::<serde_json::Value>(
                &fs::read(store.join("format.json")).unwrap_or_default(),
            )
            .ok()
            .and_then(|marker| marker.get("native_vocabulary_version")?.as_u64())
            .unwrap_or(0);
            let exclusive = exclusive
                || marker_version < u64::from(REPOSITORY_FORMAT)
                || vocabulary_version < NATIVE_VOCABULARY_VERSION
                || store.join("pending-changes.json").exists()
                || store.join("loom-revision").exists()
                || store.join("pending-swatch-prune.json").exists();
            if exclusive {
                lock_file(&file)?;
            } else {
                lock_file_shared(&file)?;
            }
            return Ok(Some(file));
        }
        at = path.parent();
    }
    Ok(None)
}
pub fn run_git_shim() {
    match git_shim::run() {
        Ok(code) => process::exit(code),
        Err(error) => {
            eprintln!("git: {error}");
            process::exit(2);
        }
    }
}
fn run() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let mut command = args.next().unwrap_or_else(|| "help".into());
    let mut rest: Vec<String> = args.collect();
    let api_child = env::var_os("PATCHWORK_API_CHILD").is_some();
    let legacy_operation_response =
        api_child && env::var_os("PATCHWORK_API_LEGACY_OPERATION_OUTPUT").is_some();
    // API request schema v1 keeps accepting the former generic spelling, but
    // translate it before native command dispatch. The native CLI never exposes it.
    if env::var_os("PATCHWORK_API_CHILD").is_some() && command == "check" {
        if rest.first().is_some_and(|action| action == "workflow") {
            command = "weave".into();
            rest[0] = "workflow".into();
        } else {
            command = "stitch".into();
            rest.insert(0, "check".into());
        }
    }
    if api_child && command == "operation" {
        command = "seam".into();
    }
    ensure_stitch_command_is_read_only(&command, &rest)?;
    let cwd = env::current_dir().map_err(display)?;
    if command != "init" && command != "migrate" && command != "recover" {
        if let Ok(store) = repo(&cwd) {
            git_migration::recover_finalization_if_present(&store)?;
            git_migration::recover_fetch_if_present(&store)?;
        }
    }
    match command.as_str() {
        "api" => {
            api::run(&rest);
            Ok(())
        }
        "capability" => agent_capabilities::command(&cwd, &rest),
        "capabilities" => capabilities(&rest),
        "init" => init(&cwd),
        "status" => status_with_paths(
            &cwd,
            rest.iter().any(|a| a == "--json"),
            &resolve_inspection_paths(&rest, false)?,
            rest.iter().any(|a| a == "--fresh"),
        ),
        "diff" => diff_with_paths(
            &cwd,
            rest.iter().any(|a| a == "--pending"),
            rest.iter().any(|a| a == "--json"),
            &resolve_inspection_paths(&rest, true)?,
        ),
        "include" => include(&cwd, &rest),
        "exclude" => exclude(&cwd, &rest),
        "record" => {
            let message = rest
                .windows(2)
                .find(|w| w[0] == "-m" || w[0] == "--message")
                .map(|w| w[1].clone())
                .ok_or("record requires -m <message>")?;
            let expected_tip = expected_revision_guard(&rest, "--expect-thread-tip")?;
            record_with_thread_tip_guard(&cwd, &message, expected_tip)
        }
        "piece" => piece_command(&cwd, &rest),
        "stitch" => stitch_checks::stitch_command(&cwd, &rest),
        "swatch" => swatch_command(&cwd, &rest),
        "__stitch-check-worker" => stitch_checks::worker(&rest),
        "__weave-workflow-worker" => stitch_checks::workflow_worker(&rest),
        "weave" => weave_command(&cwd, &rest),
        "thread" if rest.first().is_some_and(|action| action == "exchange") => {
            thread_exchange::command(&cwd, &rest[1..])
        }
        "thread" if rest.first().is_some_and(|action| action == "rewind") => {
            move_command(&cwd, &rest[1..], "rewind")
        }
        "thread" if rest.first().is_some_and(|action| action == "advance") => {
            move_command(&cwd, &rest[1..], "advance")
        }
        "seam" => seam_command(&cwd, &rest, legacy_operation_response),
        "loom" if rest.first().is_some_and(|action| action == "coordination") => {
            loom_coordination::command(&cwd, &rest[1..])
        }
        "loom" if rest.first().is_some_and(|action| action == "mark") => {
            loom_mark_command(&cwd, &rest[1..])
        }
        "recover" => recover(&cwd),
        "thread" => thread_command(&cwd, &rest),
        "loom" => workloom_command(&cwd, &rest),
        "history" => history(&cwd, &rest),
        "verify" => verify(&cwd),
        "migrate" => git_migration::command(&cwd, &rest),
        "--help=json" | "help-json" => capabilities(&["--json".into()]),
        "help" | "--help" | "-h" => {
            println!("Patchwork\n\nGlobal option: --response=json wraps direct command output in the versioned JSON envelope.\n\nCommands include: api, capability, capabilities, init, status, diff, include, exclude, record, piece show|evolve, stitch check, stitch bind|list|unbind, weave preview|apply|draft|workflow, thread, thread exchange peer add|list|show|remove, thread exchange prefetch|publish, thread exchange prepare|verify|receive|list|serve|discard, loom mark create|list|restore, loom coordination session|event|handoff|context|profile|availability|recommend, loom create|list|sync|archive|restore|prune, loom trial start|list|compare|promote|discard|prune, seam history|undo, swatch prune|bundle, history, migrate git, recover, verify\n\nPortable Loom context is opt-in: use --include-loom-coordination for thread exchange or swatch bundle creation. Swatch bundles can select a native thread with --thread <name>.");
            println!("For agent recovery, add --json to thread advance/rewind or seam undo. Loom marks preserve a Workloom pattern and pending changes for restore.");
            Ok(())
        }
        other => Err(format!("unknown command '{other}'. Run 'patchwork help'.")),
    }
}

fn ensure_stitch_command_is_read_only(command: &str, args: &[String]) -> Result<(), String> {
    if command == "__stitch-check-worker" && env::var_os("PATCHWORK_STITCH_CHECK_WORKER").is_some()
    {
        return Ok(());
    }
    if command == "__weave-workflow-worker"
        && env::var_os("PATCHWORK_WEAVE_WORKFLOW_WORKER").is_some()
    {
        return Ok(());
    }
    if !is_current_stitch_repository() || stitch_command_is_read_only(command, args) {
        return Ok(());
    }
    Err("Patchwork commands that change repository state or start stitches are disabled while a stitch check is running".into())
}

fn is_current_stitch_repository() -> bool {
    if env::var_os("PATCHWORK_STITCH_CHECK").is_none() {
        return false;
    }
    let Some(expected_root) = env::var_os("PATCHWORK_STITCH_CHECK_ROOT") else {
        return true;
    };
    let Ok(cwd) = env::current_dir() else {
        return true;
    };
    let mut at = Some(cwd.as_path());
    while let Some(path) = at {
        if path.join(".patchwork").join("format.json").is_file() {
            return patchwork_stitch_repository_matches(
                &path.join(".patchwork"),
                Path::new(&expected_root),
            );
        }
        at = path.parent();
    }
    false
}

fn patchwork_stitch_repository_matches(current_store: &Path, expected_root: &Path) -> bool {
    match (
        fs::canonicalize(current_store),
        fs::canonicalize(expected_root.join(".patchwork")),
    ) {
        (Ok(current), Ok(expected)) => current == expected,
        _ => true,
    }
}

fn stitch_command_is_read_only(command: &str, args: &[String]) -> bool {
    let action = args.first().map(String::as_str);
    match command {
        "help" | "--help" | "-h" | "--help=json" | "help-json" | "capabilities" | "status"
        | "diff" | "history" | "verify" => true,
        "api" => action == Some("schema") || action == Some("requests"),
        "capability" => action == Some("list"),
        "piece" => action == Some("show"),
        "swatch" if action == Some("bundle") => {
            args.get(1).is_some_and(|action| action == "verify")
                || (args.get(1).is_some_and(|action| action == "create")
                    && args.iter().any(|argument| argument == "--preview"))
        }
        "loom" if action == Some("coordination") => loom_coordination::is_read_only(&args[2..]),
        "stitch" if action == Some("check") => {
            let check_action = args.get(1).map(String::as_str);
            matches!(check_action, Some("list" | "status" | "log" | "history"))
        }
        "weave" if action == Some("workflow") => {
            matches!(
                args.get(1).map(String::as_str),
                Some("list" | "status" | "history")
            )
        }
        "weave" if action == Some("draft") => {
            matches!(args.get(1).map(String::as_str), Some("list" | "show"))
        }
        "stitch" | "thread" | "seam" | "loom" => match (command, action) {
            ("stitch", Some("list"))
            | ("thread", Some("list"))
            | ("seam", Some("history"))
            | ("loom", Some("list")) => true,
            ("loom", Some("mark")) => args.get(1).is_some_and(|action| action == "list"),
            ("loom", Some("trial")) => {
                matches!(args.get(1).map(String::as_str), Some("list" | "compare"))
            }
            ("thread", Some("exchange")) => match args.get(1).map(String::as_str) {
                Some("verify" | "list") => true,
                Some("peer") => {
                    matches!(args.get(2).map(String::as_str), Some("list" | "show"))
                }
                _ => false,
            },
            _ => false,
        },
        _ => false,
    }
}

fn capabilities(args: &[String]) -> Result<(), String> {
    let document = capabilities_document();
    if args.iter().any(|arg| arg == "--json") {
        println!("{}", serde_json::to_string(&document).map_err(display)?);
    } else {
        println!(
            "Patchwork capabilities (schema {})",
            document["schema_version"]
        );
        println!("Native repository format: {}", REPOSITORY_FORMAT);
        for command in document["commands"].as_array().into_iter().flatten() {
            println!("{}", command["name"].as_str().unwrap_or_default());
        }
        println!("Use 'patchwork capabilities --json' for machine-readable details.");
    }
    Ok(())
}

fn capabilities_document() -> serde_json::Value {
    serde_json::json!({
        "schema_version": 1,
        "product": "Patchwork",
        "cli": {
            "canonical_executable": "patchwork",
            "short_alias": "pw",
            "native_vocabulary": {
                "workloom": "isolated task environment",
                "thread": "named line through the Patchwork graph",
                "patch_piece": "stable logical unit that evolves through revisions",
                "record": "save a revision",
                "weave": "combine histories",
                "seam": "recoverable Patchwork mutation history",
                "trial_loom": "reversible trial",
                "loom_mark": "recoverable Workloom pattern and pending changes",
                "swatch_bundle": "portable, verified Patchwork repository and Workloom archive",
                "exchange_peer_tip": "local copy of a thread tip observed from a named exchange peer",
                "patchworkignore": "ignore rules",
                "stitch": "event trigger",
                "thread_exchange": "verified offline package of one thread's reachable history and swatches"
            }
        },
        "repository": {
            "native": true,
            "directory": ".patchwork",
            "format_version": REPOSITORY_FORMAT,
            "storage_backend": "native",
            "swatch_compression": {
                "writer_codec": "mixed",
                "writer_level": null,
                "reader_codecs": ["raw", "zstandard"],
                "canonical_identity": "uncompressed-content",
                "single_swatch_writer_codec": "raw",
                "packed_swatch_writer_codec": "zstandard",
                "selection": "raw single-swatch writes by default; opt-in selective zstandard level 1 requires at least 4 KiB savings; packed swatches use adaptive zstandard"
            }
        },
        "commands": [
            {"name":"api","actions":["schema","dispatch","stream","requests","cancel","resolve"],"status":"implemented","transport":"single JSON request or concurrent newline-delimited JSON stream on stdin; one JSON response per request on stdout","json_output":true},
            {"name":"capability","actions":["issue","list","revoke"],"status":"implemented","json_output":true},
            {"name":"init","status":"implemented","json_output":false},
            {"name":"status","status":"implemented","json_output":true},
            {"name":"diff","status":"implemented","json_output":true},
            {"name":"include","status":"implemented","json_output":false},
            {"name":"exclude","status":"implemented","json_output":false,"preserves_workloom_files":true},
            {"name":"record","status":"implemented","json_output":false,"thread_tip_guard":"--expect-thread-tip <revision-id|empty>"},
            {"name":"piece","actions":["show","evolve"],"status":"implemented","json_output":true,"evolve_thread_tip_guard":"--expect-thread-tip <revision-id|empty>"},
            {"name":"thread","actions":["create","list","activate","advance","rewind","protect","unprotect","exchange prepare","exchange verify","exchange receive","exchange publish","exchange list","exchange peer add","exchange peer list","exchange peer show","exchange peer remove","exchange prefetch","exchange serve","exchange discard"],"status":"implemented","json_output":true,"creation_revision_guard":"--expect-current-revision <revision-id|empty>","activation_revision_guard":"--expect-current-revision <revision-id|empty>","protected_thread_policy":{"required_weave_workflows":"named trusted blocking workflows","thread_protection_fingerprint":"thread list --json returns a stable fingerprint or 'none'","policy_change_guard":"--expect-thread-protection-fingerprint <fingerprint|none>","publication_gate":"record, piece evolve, weave, trial loom promotion, thread advance, and thread rewind","policy_changes":"journaled and recorded in seam history","configuration":"thread protect <name> --require-weave-workflow <name>"}},
            {"name":"weave","actions":["preview","apply","draft create","draft list","draft show","draft resolve","draft apply","draft discard","workflow define","workflow list","workflow run","workflow status","workflow history","workflow recover"],"status":"implemented","json_output":true,"resolution_drafts":{"max_drafts":MAX_WEAVE_DRAFTS,"max_draft_bytes":MAX_WEAVE_DRAFT_BYTES,"max_replacement_text_bytes":MAX_WEAVE_DRAFT_TEXT_BYTES,"max_total_replacement_text_bytes":MAX_WEAVE_DRAFT_TOTAL_TEXT_BYTES,"apply_requires_unchanged_source_target_and_conflicts":true}},
            {"name":"loom","actions":["create","list","sync","archive","restore","prune","trial start","trial list","trial compare","trial promote","trial discard","trial prune"],"status":"implemented","json_output":true,"creation_json":{"returns":["workloom.id","workloom.path","workloom.thread","workloom.base_revision","workloom.task_id","workloom.actor_id"],"includes_available_native_capabilities":true},"creation_thread_tip_guard":"--expect-thread-tip <revision-id|empty>","sync_revision_guards":{"workloom":"--expect-workloom-revision <revision-id|empty>","thread":"--expect-thread-tip <revision-id|empty>"},"trial_start":{"source_thread_tip_guard":"--expect-source-thread-tip <revision-id|empty>"},"trial_promote":{"target_thread_tip_guard":"--expect-target-thread-tip <revision-id|empty>"},"archive_restore":{"preview":"archive|restore <name> --preview [--json]","apply":"archive <name> --apply --expect <fingerprint>; restore <name> --expect <fingerprint>","preview_apply_guard":"fingerprint","retains_full_workloom_directory":true,"journaled_recovery":true},"trial_discard":{"preview":"trial discard <name> --preview [--json]","apply":"trial discard <name> --apply --expect <fingerprint>","preview_apply_guard":"fingerprint","creates_final_loom_mark":true,"retains_workloom":true},"trial_prune":{"preview":"trial prune <name> --preview [--json]","apply":"trial prune <name> --apply --confirm-permanent --expect <fingerprint> [--discard-unmarked]","retention_days":30,"retains_thread_history":true,"retains_recovery_loom_mark":true}},

            {"name":"loom mark","actions":["create","list","restore"],"status":"implemented","json_output":true},
            {"name":"loom coordination","actions":["session start","session list","session show","session finish","session resume","event append","event redact","handoff set","handoff show","handoff redact","context","profile set","profile list","profile show","availability set","availability clear","recommend"],"status":"implemented","json_output":true,"storage":"independently versioned local records","full_transcripts":false,"recommendations":"explainable, advisory only"},
            {"name":"seam","actions":["history","undo"],"status":"implemented","json_output":true},
            {"name":"stitch","actions":["list","bind","unbind","check define","check trust","check untrust","check list","check run","check cancel","check recover","check retry","check status","check log","check log prune","check history"],"status":"implemented","json_output":true,"log_prune":{"preview":"stitch check log prune --before <unix-seconds> --preview [--json]","apply":"stitch check log prune --before <unix-seconds> --apply --expect <fingerprint> [--json]","retains_run_evidence":true,"records_seam":true}},
            {"name":"swatch","actions":["prune","bundle create","bundle verify","bundle restore"],"status":"implemented","json_output":true},
            {"name":"history","status":"implemented","json_output":true},
            {"name":"recover","status":"implemented","json_output":false},
            {"name":"verify","status":"implemented","json_output":false},
            {"name":"migrate git","actions":["import","export","fetch","publish","finalize","rollback","recover"],"status":"implemented","json_output":true,"interface":"Git interoperability boundary"}
        ],
        "features": {
            "immutable_content_addressed_swatches": true,
            "portable_swatch_bundles": true,
            "verified_thread_exchange_preparation": true,
            "thread_exchange_package_reception": true,
            "thread_exchange_protocol_versions": {"offline_package_manifest":1,"peer_delta_manifest":2,"peer_wants_haves_manifest":3,"coordination_manifest":4,"ssh_wire":3},
            "exchange_peer_thread_discovery_over_ssh": true,
            "exchange_peer_tips": true,
            "thread_exchange_publish_prefetch": true,
            "exchange_thread_list_entry_limit": 10000,
            "exchange_thread_list_response_bytes": 1048576,
            "weave_resolution_provenance": true,
            "weave_partial_conflict_publication": false,
            "multi_parent_revision_graph": true,
            "independent_worklooms": true,
            "durable_loom_coordination": true,
            "loom_coordination_explicit_export": true,
            "journaled_recovery_for_supported_mutations": true,
            "isolated_trial_looms": true,
            "local_blocking_and_advisory_checks": true,
            "stitch_check_resource_limits": {
                "cpu_time": {"supported_platforms":"unix","scope":"each process"},
                "memory": {
                    "minimum_mib":64,
                    "maximum_mib":65536,
                    "linux":{"kind":"virtual-memory","scope":"each process","enforcement":"RLIMIT_AS"},
                    "macos":{"kind":"resident-set-size","scope":"active check process tree and four-check fanout","enforcement":"100ms native process sampling with process-group termination","default_process_tree_limit_mib":1024,"aggregate_fanout_limit_mib":4096},
                    "windows":{"kind":"committed-memory","scope":"check process tree","enforcement":"Job Object","minimum_version":"Windows 8"},
                    "other_platforms":"unsupported"
                }
            },
            "local_check_workflow_graphs": true,
            "native_stitch_event_bindings": true,
            "workflow_event_bindings": true,
            "workflow_stitch_events": ["before-record", "before-weave", "before-trial-promote", "before-thread-move", "before-loom-sync", "after-record", "after-weave", "after-trial-promote"],
            "workflow_stitch_modes": {"blocking": ["before-record", "before-weave", "before-trial-promote", "before-thread-move", "before-loom-sync"], "advisory": ["after-record", "after-weave", "after-trial-promote"]},
            "thread_exchange_peers": true,
            "thread_exchange_over_ssh": true,
            "thread_exchange_publish_over_ssh": true,
            "thread_exchange_receive_over_ssh": true,
            "thread_exchange_publish_incremental": true,
            "thread_exchange_receive_incremental": true,
            "thread_exchange_base_relative_incremental": true,
            "thread_exchange_missing_swatch_negotiation": true,
            "thread_exchange_publish_resumable": true,
            "thread_exchange_receive_resumable": true,
            "thread_exchange_transfer_progress": true,
            "thread_exchange_protocol_negotiation": false,
            "thread_exchange_pack_limit_bytes": 4294967296u64,
            "thread_exchange_chunk_limit_bytes": 4194304u64,
            "peer_stitch_checks": false,
            "distributed_thread_updates": false,
            "operating_system_check_sandbox": false
        },
        "release_support": {
            "runtime_verified_platforms": ["macos-arm64"],
            "ci_configured_platforms": ["macos-arm64", "linux-x86_64", "windows-x86_64"],
            "ci_configuration_is_runtime_evidence": false
        },
        "first_release_contract": {
            "status": "frozen-for-v1",
            "platforms": ["macos-arm64"],
            "repository_format_write": 12,
            "repository_format_read_guarantee": [10, 11, 12],
            "older_prototype_format_migration_best_effort": [7, 8, 9],
            "content_schema": 7,
            "workloom_schema": 1,
            "agent_api_request_schema_versions": [1],
            "agent_api_response_schema_versions": [1],
            "swatch_bundle_write_version": 2,
            "swatch_bundle_read_versions": [1, 2],
            "ssh_exchange_wire_protocol_versions": [3],
            "ssh_exchange_requires_exact_protocol_match": true,
            "ssh_exchange_version_negotiation": false,
            "native_cli_stability": "stable-within-v1-major",
            "native_cli_deprecation_minor_releases_before_removal": 1,
            "compatibility_overrides": "security-or-data-integrity-fixes"
        },
        "resource_limits": {
            "api_request_bytes": 1048576,
            "api_stream_workers": 8,
            "api_stream_queue_capacity": 32,
            "api_response_bytes": 8388608,
            "stitch_log_bytes": 4194304,
            "stitch_concurrent_processes": 4,
            "stitch_timeout_seconds": {"default": 300, "maximum": 3600},
            "stitch_cpu_seconds": {"maximum": 3600, "scope": "each-process-on-unix"},
            "stitch_memory_mib": {
                "minimum": 64,
                "maximum": 65536,
                "linux_scope": "each-process",
                "windows_scope": "process-tree",
                "macos_scope": "sampled-process-tree-and-four-check-fanout",
                "macos_sampling_interval_milliseconds": 100,
                "macos_default_process_tree_limit_mib": 1024,
                "other_platforms": "unsupported"
            },
            "core_command_peak_rss_bytes": {
                "target": CORE_COMMAND_PEAK_RSS_BUDGET_BYTES,
                "monitoring": "successful Unix CLI commands report a stderr warning when the process peak exceeds the target",
                "enforcement": false,
                "aggregate_children": false
            },
            "repository_workload_envelope": "approved-targets-not-measured"
        },
        "release_budget_targets": {
            "approval_date": "2026-10-25",
            "platform": "macos-arm64",
            "acceptance_status": "not-measured",
            "paired_regression_percent_max": 25,
            "minimum_alternating_pairs_per_workload": 20,
            "reported_statistics": ["median", "nearest_rank_p95", "range", "child_cpu", "peak_rss", "logical_storage", "allocated_blocks"],
            "core_command_peak_rss_bytes_max": 536870912,
            "blocking_check_process_tree_peak_rss_bytes_max": 1073741824,
            "blocking_check_fanout_peak_rss_bytes_max": 4294967296u64,
            "blocking_check_default_wall_seconds_max": 300,
            "repository_logical_storage_ratio_max": 1.5,
            "materialized_workloom_logical_storage_ratio_max": 1.1,
            "bundle_logical_size_ratio_max": 1.5,
            "thread_exchange_pack_bytes_max": 4294967296u64,
            "remote_exchange_manifest_bytes_max": 16777216u64
        },
        "compatibility": {
            "git": {
                "import": true,
                "export": true,
                "thread_exchange_publish": true,
                "thread_exchange_prefetch": true,
                "command_shim": true
            }
        },
        "agent_api": {
            "request_schema_version": 1,
            "response_schema_version": 1,
            "legacy_piece_command_translation": {"schema_version": 1, "input": "change", "native_command": "piece"},
            "legacy_command_translation": {"schema_version": 1, "input": "check", "native_commands": ["stitch check", "weave workflow"]},
            "legacy_seam_command_translation": {"schema_version": 1, "input": "operation", "native_command": "seam", "legacy_response_shape": "version-1"},
            "json_schema_command": "api schema",
            "request_id_required": true,
            "idempotency_key_supported": true,
            "idempotency_replay": "cached-response-for-matching-request",
            "interrupted_idempotency_outcome": "unknown-and-fail-closed",
            "unknown_outcome_resolution": ["acknowledge-applied", "allow-retry-after-review"],
            "per_key_concurrency": true,
            "explicit_working_directory_required": true,
            "maximum_request_bytes": 1048576,
            "maximum_stdout_bytes": 8388608,
            "maximum_diagnostics_bytes": 8388608,
            "timeout_support": true,
            "default_timeout_ms": 300000,
            "maximum_timeout_ms": 3600000,
            "stitch_run_timeout_recovery": true,
            "client_cancellation": true,
            "cancellation_command": "api cancel <request-id>",
            "persistent_jsonl_stream": true,
            "stream_command": "api stream",
            "stream_max_concurrent_requests": 8,
            "capability_scopes": true,
            "capability_token_required_after_first_grant": true,
            "capability_scope_boundary": "API requests only; not an operating-system security boundary",
            "direct_response_envelope": true,
            "direct_response_option": "--response=json",
            "direct_response_output_limit_bytes": DIRECT_RESPONSE_OUTPUT_LIMIT
        }
    })
}
fn init(cwd: &Path) -> Result<(), String> {
    let dir = cwd.join(".patchwork");
    initialize_repository(&dir)?;
    println!(
        "Initialized native Patchwork repository in {}",
        dir.display()
    );
    Ok(())
}

fn initialize_repository(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        return Err("a .patchwork repository already exists here".into());
    }
    let singles = dir.join("swatches/singles");
    fs::create_dir_all(&singles).map_err(display)?;
    let shard_width = single_swatch_shard_width();
    for shard in 0..16usize.pow(shard_width as u32) {
        fs::create_dir(singles.join(format!("{shard:0shard_width$x}"))).map_err(display)?;
    }
    fs::create_dir_all(dir.join("threads")).map_err(display)?;
    fs::create_dir_all(dir.join("locks")).map_err(display)?;
    fs::create_dir_all(dir.join("seams")).map_err(display)?;
    fs::create_dir_all(dir.join("loom-marks")).map_err(display)?;
    fs::create_dir_all(dir.join("worklooms")).map_err(display)?;
    fs::create_dir_all(dir.join("pending-workloom-creates")).map_err(display)?;
    fs::create_dir_all(dir.join("trial-looms")).map_err(display)?;
    fs::create_dir_all(dir.join("stitch-checks")).map_err(display)?;
    fs::create_dir_all(dir.join("stitch-runs")).map_err(display)?;
    fs::create_dir_all(dir.join("loom-policy")).map_err(display)?;
    fs::create_dir_all(dir.join("weave-workflows")).map_err(display)?;
    fs::create_dir_all(dir.join("weave-runs")).map_err(display)?;
    fs::create_dir_all(dir.join("weave-stitches")).map_err(display)?;
    fs::create_dir_all(dir.join("loom-coordination")).map_err(display)?;
    write_loom_state(
        dir,
        &WorkloomState {
            schema_version: WORKLOOM_STATE_SCHEMA,
            revision: None,
            pending_changes: PendingChanges::default(),
        },
    )?;
    atomic_write(&dir.join("threads/weft"), b"")?;
    atomic_write(&dir.join("active-thread"), b"weft")?;
    sync_directory(&singles)?;
    sync_directory(&dir.join("swatches"))?;
    sync_directory(dir)?;
    if let Some(parent) = dir.parent() {
        sync_directory(parent)?;
    }
    atomic_write_with_io_fault(
        &dir.join("format.json"),
        &serde_json::to_vec_pretty(
            &serde_json::json!({"format_version":REPOSITORY_FORMAT,"native_vocabulary_version":NATIVE_VOCABULARY_VERSION,"loom_state_version":WORKLOOM_STATE_SCHEMA,"swatch_hash":"sha256-domain-v1","swatch_shard_width":shard_width}),
        )
        .map_err(display)?,
        "repository-format",
    )?;
    Ok(())
}
fn repo(cwd: &Path) -> Result<PathBuf, String> {
    let mut at = cwd;
    loop {
        let candidate = at.join(".patchwork");
        if candidate.join("format.json").is_file() {
            let marker: serde_json::Value =
                serde_json::from_slice(&fs::read(candidate.join("format.json")).map_err(display)?)
                    .map_err(display)?;
            let version = marker
                .get("format_version")
                .and_then(serde_json::Value::as_u64)
                .ok_or("invalid Patchwork format marker")?;
            if !(7..=11).contains(&version) && version != u64::from(REPOSITORY_FORMAT) {
                return Err(format!("unsupported Patchwork repository format {version}; this build supports {REPOSITORY_FORMAT}"));
            }
            if version < u64::from(REPOSITORY_FORMAT) {
                migrate_workloom_state(&candidate, marker.clone())?;
            } else {
                let state_version = marker
                    .get("loom_state_version")
                    .and_then(serde_json::Value::as_u64)
                    .ok_or("Patchwork format marker is missing the Workloom state version")?;
                if state_version != u64::from(WORKLOOM_STATE_SCHEMA) {
                    return Err(format!(
                        "unsupported Workloom state schema {state_version}; this build supports {WORKLOOM_STATE_SCHEMA}"
                    ));
                }
                if !candidate.join("loom-state.json").is_file() {
                    return Err("Workloom state file is missing; restore it from a Patchwork swatch bundle before continuing".into());
                }
                if candidate.join("pending-changes.json").exists()
                    || candidate.join("loom-revision").exists()
                {
                    migrate_workloom_state(&candidate, marker.clone())?;
                }
            }
            let marker: serde_json::Value =
                serde_json::from_slice(&fs::read(candidate.join("format.json")).map_err(display)?)
                    .map_err(display)?;
            let vocabulary_version = marker
                .get("native_vocabulary_version")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            if vocabulary_version < 2 {
                migrate_trial_loom_layout(&candidate)?;
            }
            if vocabulary_version < LOOM_MARK_VOCABULARY_VERSION {
                migrate_loom_mark_layout(&candidate)?;
                migrate_loom_mark_journal_paths(&candidate)?;
                migrate_loom_mark_record_fields(&candidate)?;
                let mut upgraded_marker = serde_json::from_slice::<serde_json::Value>(
                    &fs::read(candidate.join("format.json")).map_err(display)?,
                )
                .map_err(display)?;
                upgraded_marker["native_vocabulary_version"] =
                    serde_json::json!(LOOM_MARK_VOCABULARY_VERSION);
                atomic_write(
                    &candidate.join("format.json"),
                    &serde_json::to_vec_pretty(&upgraded_marker).map_err(display)?,
                )?;
            }
            if vocabulary_version < SEAM_LAYOUT_VOCABULARY_VERSION {
                migrate_seam_layout(&candidate)?;
            }
            if vocabulary_version < SEAM_EVENT_VOCABULARY_VERSION {
                migrate_seam_event_vocabulary(&candidate)?;
            }
            if vocabulary_version < STITCH_STORAGE_VOCABULARY_VERSION {
                migrate_stitch_storage_layout(&candidate)?;
            }
            if vocabulary_version < STITCH_RECORD_VOCABULARY_VERSION {
                migrate_stitch_record_vocabulary(&candidate)?;
            }
            if vocabulary_version < PIECE_VOCABULARY_VERSION {
                migrate_piece_vocabulary(&candidate)?;
            }
            ensure_workloom_shared_state(&candidate)?;
            return Ok(candidate);
        }
        at = at.parent().ok_or("not inside a Patchwork repository")?;
    }
}

fn seams_path(root: &Path) -> PathBuf {
    root.join("seams")
}

fn migrate_workloom_state(root: &Path, mut marker: serde_json::Value) -> Result<(), String> {
    let state_path = root.join("loom-state.json");
    let state_was_present = state_path.is_file();
    let state = if state_was_present {
        let state: WorkloomState =
            serde_json::from_slice(&fs::read(&state_path).map_err(display)?).map_err(display)?;
        if state.schema_version != WORKLOOM_STATE_SCHEMA {
            return Err(format!(
                "unsupported Workloom state schema {}; this build supports {}",
                state.schema_version, WORKLOOM_STATE_SCHEMA
            ));
        }
        state
    } else {
        legacy_workloom_state(root)?
    };

    let version = marker["format_version"].as_u64().unwrap_or_default();
    if !state_was_present {
        write_loom_state(root, &state)?;
        crashpoint("loom-state-migration-state");
    }
    if state_was_present
        && (root.join("pending-changes.json").exists() || root.join("loom-revision").exists())
    {
        let legacy = legacy_workloom_state(root)?;
        if legacy != state {
            return Err("Workloom state migration found divergent legacy metadata; preserve this Workloom and resolve its pending state before upgrading".into());
        }
    }
    if version < u64::from(REPOSITORY_FORMAT)
        || marker["loom_state_version"].as_u64() != Some(u64::from(WORKLOOM_STATE_SCHEMA))
    {
        marker["format_version"] = serde_json::json!(REPOSITORY_FORMAT);
        marker["loom_state_version"] = serde_json::json!(WORKLOOM_STATE_SCHEMA);
        atomic_write(
            &root.join("format.json"),
            &serde_json::to_vec_pretty(&marker).map_err(display)?,
        )?;
        crashpoint("loom-state-migration-format");
    }

    let mut removed = false;
    for legacy_name in ["pending-changes.json", "loom-revision"] {
        let path = root.join(legacy_name);
        match fs::remove_file(&path) {
            Ok(()) => removed = true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(display(error)),
        }
    }
    if removed {
        sync_directory(root)?;
        crashpoint("loom-state-migration-legacy-cleanup");
    }
    Ok(())
}

fn migrate_seam_layout(root: &Path) -> Result<(), String> {
    let control = if root.join("workloom.json").is_file() {
        workloom_control_root(root)?
    } else {
        fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
    };
    let control_marker: serde_json::Value =
        serde_json::from_slice(&fs::read(control.join("format.json")).map_err(display)?)
            .map_err(display)?;
    if control_marker["format_version"]
        .as_u64()
        .unwrap_or_default()
        < u64::from(REPOSITORY_FORMAT)
    {
        migrate_workloom_state(&control, control_marker)?;
    }
    let legacy = control.join("operations");
    let native = control.join("seams");
    let legacy_metadata = fs::symlink_metadata(&legacy);
    let native_metadata = fs::symlink_metadata(&native);
    match (legacy_metadata, native_metadata) {
        (Ok(_), Ok(_)) => {
            return Err(format!(
                "both transitional mutation history and seam storage exist at '{}' and '{}'; preserve both and resolve the layout before continuing",
                legacy.display(), native.display()
            ));
        }
        (Ok(metadata), Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            if !metadata.is_dir() || metadata.file_type().is_symlink() {
                return Err(format!(
                    "transitional mutation history '{}' is not a regular directory; preserve it and resolve the layout before continuing",
                    legacy.display()
                ));
            }
            fs::rename(&legacy, &native).map_err(display)?;
            sync_directory(&control)?;
            crashpoint("seam-layout-collection-moved");
        }
        (Ok(_), Err(error)) => return Err(display(error)),
        (Err(error), Err(native_error))
            if error.kind() == std::io::ErrorKind::NotFound
                && native_error.kind() == std::io::ErrorKind::NotFound =>
        {
            fs::create_dir(&native).map_err(display)?;
            sync_directory(&control)?;
            crashpoint("seam-layout-collection-created");
        }
        (Err(error), _) if error.kind() == std::io::ErrorKind::NotFound => {
            let metadata = fs::symlink_metadata(&native).map_err(display)?;
            if !metadata.is_dir() || metadata.file_type().is_symlink() {
                return Err(format!(
                    "native seam storage '{}' is not a regular directory",
                    native.display()
                ));
            }
        }
        (Err(error), _) => return Err(display(error)),
    }

    if root != control {
        repair_workloom_seam_link(root, &control)?;
    }
    update_native_vocabulary_marker(&control, SEAM_LAYOUT_VOCABULARY_VERSION)?;
    crashpoint("seam-layout-vocabulary-marker");
    if root != control {
        update_native_vocabulary_marker(root, SEAM_LAYOUT_VOCABULARY_VERSION)?;
    }
    Ok(())
}

fn migrate_seam_event_vocabulary(root: &Path) -> Result<(), String> {
    let control = if root.join("workloom.json").is_file() {
        workloom_control_root(root)?
    } else {
        fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
    };
    migrate_seam_vocabulary_records(&control, true)?;
    if root != control {
        migrate_seam_vocabulary_records(root, false)?;
    }
    update_native_vocabulary_marker(&control, SEAM_EVENT_VOCABULARY_VERSION)?;
    crashpoint("seam-event-vocabulary-marker");
    if root != control {
        update_native_vocabulary_marker(root, SEAM_EVENT_VOCABULARY_VERSION)?;
    }
    Ok(())
}

fn migrate_stitch_storage_layout(root: &Path) -> Result<(), String> {
    let control = if root.join("workloom.json").is_file() {
        workloom_control_root(root)?
    } else {
        fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
    };
    migrate_control_stitch_collections(&control)?;
    if root != control {
        migrate_workloom_stitch_links(root, &control)?;
        // A legacy overlay may have held private copies of shared definitions.
        // Merge them first, then split the migrated workflow collections again.
        migrate_control_stitch_collections(&control)?;
    }
    update_native_vocabulary_marker(&control, STITCH_STORAGE_VOCABULARY_VERSION)?;
    crashpoint("stitch-storage-vocabulary-marker");
    if root != control {
        update_native_vocabulary_marker(root, STITCH_STORAGE_VOCABULARY_VERSION)?;
    }
    Ok(())
}

fn migrate_stitch_record_vocabulary(root: &Path) -> Result<(), String> {
    let control = if root.join("workloom.json").is_file() {
        workloom_control_root(root)?
    } else {
        fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
    };
    for directory in [
        "stitch-checks",
        "stitch-runs",
        "weave-workflows",
        "weave-stitches",
        "weave-runs",
        "seams",
    ] {
        migrate_stitch_record_directory(&control.join(directory), directory)?;
    }
    for name in ["pending-record.json", "pending-move.json"] {
        migrate_stitch_record_file(&control.join(name), None)?;
    }
    if root != control {
        for name in ["pending-record.json", "pending-move.json"] {
            migrate_stitch_record_file(&root.join(name), None)?;
        }
    }
    update_native_vocabulary_marker(&control, STITCH_RECORD_VOCABULARY_VERSION)?;
    crashpoint("stitch-record-vocabulary-marker");
    if root != control {
        update_native_vocabulary_marker(root, STITCH_RECORD_VOCABULARY_VERSION)?;
    }
    Ok(())
}

fn migrate_piece_vocabulary(root: &Path) -> Result<(), String> {
    let control = if root.join("workloom.json").is_file() {
        workloom_control_root(root)?
    } else {
        fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
    };
    for directory in [&control, root] {
        let path = directory.join("pending-record.json");
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(display(error)),
        };
        let mut record: serde_json::Value = serde_json::from_slice(&bytes).map_err(display)?;
        if rename_piece_fields(&mut record)? {
            atomic_write(&path, &serde_json::to_vec_pretty(&record).map_err(display)?)?;
            crashpoint("piece-vocabulary-pending-record");
        }
    }
    update_native_vocabulary_marker(&control, PIECE_VOCABULARY_VERSION)?;
    crashpoint("piece-vocabulary-marker");
    if root != control {
        update_native_vocabulary_marker(root, PIECE_VOCABULARY_VERSION)?;
    }
    Ok(())
}

fn rename_piece_fields(value: &mut serde_json::Value) -> Result<bool, String> {
    let mut changed = false;
    match value {
        serde_json::Value::Object(object) => {
            for (legacy, native) in [
                ("change_id", "piece_id"),
                ("parent_change_ids", "parent_piece_ids"),
            ] {
                if object.contains_key(legacy) && object.contains_key(native) {
                    return Err(format!(
                        "both legacy and native patch-piece fields '{legacy}' and '{native}' exist"
                    ));
                }
                if let Some(value) = object.remove(legacy) {
                    object.insert(native.into(), value);
                    changed = true;
                }
            }
            for child in object.values_mut() {
                changed |= rename_piece_fields(child)?;
            }
        }
        serde_json::Value::Array(values) => {
            for child in values {
                changed |= rename_piece_fields(child)?;
            }
        }
        _ => {}
    }
    Ok(changed)
}

fn migrate_stitch_record_directory(directory: &Path, collection: &str) -> Result<(), String> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(display(error)),
    };
    for entry in entries {
        let entry = entry.map_err(display)?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path).map_err(display)?;
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "Patchwork metadata collection '{}' contains a symbolic link at '{}'",
                collection,
                path.display()
            ));
        }
        if metadata.is_dir() {
            migrate_stitch_record_directory(&path, collection)?;
        } else if metadata.is_file()
            && path
                .extension()
                .is_some_and(|extension| extension == "json")
        {
            migrate_stitch_record_file(&path, Some(collection))?;
        }
    }
    Ok(())
}

fn migrate_stitch_record_file(path: &Path, collection: Option<&str>) -> Result<(), String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(display(error)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(format!(
            "Patchwork metadata record '{}' is not a regular file",
            path.display()
        ));
    }
    let mut record: serde_json::Value =
        serde_json::from_slice(&fs::read(path).map_err(display)?).map_err(display)?;
    let original = record.clone();
    rename_stitch_record_fields(&mut record, collection)?;
    if record != original {
        atomic_write(path, &serde_json::to_vec_pretty(&record).map_err(display)?)?;
        crashpoint("stitch-record-vocabulary-record");
    }
    Ok(())
}

fn rename_stitch_record_fields(
    value: &mut serde_json::Value,
    collection: Option<&str>,
) -> Result<(), String> {
    const FIELD_NAMES: &[(&str, &str)] = &[
        ("definition_id", "stitch_check_id"),
        ("check_name", "stitch_check_name"),
        ("check_run_id", "stitch_run_id"),
        ("check_runs", "stitch_run_ids"),
        ("run_id", "stitch_run_id"),
        ("workflow_id", "weave_workflow_id"),
        ("workflow_run_id", "weave_run_id"),
        ("workflow_name", "weave_workflow_name"),
        ("workflow_step", "weave_step_name"),
        ("retry_of", "retry_stitch_run_id"),
    ];
    match value {
        serde_json::Value::Array(values) => {
            for value in values {
                rename_stitch_record_fields(value, collection)?;
            }
        }
        serde_json::Value::Object(object) => {
            for value in object.values_mut() {
                rename_stitch_record_fields(value, collection)?;
            }
            let collection_id = match collection {
                Some("stitch-runs") => Some(("id", "stitch_run_id")),
                Some("weave-runs") => Some(("id", "weave_run_id")),
                Some("stitch-checks") => Some(("definition_id", "stitch_check_id")),
                Some("weave-workflows") | Some("weave-stitches") => {
                    Some(("workflow_id", "weave_workflow_id"))
                }
                _ => None,
            };
            let mut renamed = serde_json::Map::new();
            for (key, value) in std::mem::take(object) {
                let replacement = FIELD_NAMES
                    .iter()
                    .find_map(|(legacy, native)| (*legacy == key).then_some(*native))
                    .or_else(|| {
                        collection_id.and_then(|(legacy, native)| (legacy == key).then_some(native))
                    })
                    .or_else(|| {
                        (collection == Some("weave-workflows") && key == "check")
                            .then_some("stitch_check")
                    })
                    .or_else(|| {
                        (collection == Some("seams") && key == "check")
                            .then_some("stitch_check_name")
                    })
                    .or_else(|| {
                        (collection == Some("seams") && key == "checks").then_some("stitch_checks")
                    })
                    .unwrap_or(&key)
                    .to_owned();
                if let Some(existing) = renamed.get(&replacement) {
                    if existing != &value {
                        return Err(format!(
                            "Patchwork {} record contains conflicting legacy and native values for '{}'",
                            collection.unwrap_or("journal"),
                            replacement
                        ));
                    }
                } else {
                    renamed.insert(replacement, value);
                }
            }
            *object = renamed;
        }
        _ => {}
    }
    Ok(())
}

fn migrate_control_stitch_collections(root: &Path) -> Result<(), String> {
    let directories = [
        ("checks", "stitch-checks"),
        ("check-runs", "stitch-runs"),
        ("local-policy", "loom-policy"),
        ("stitch-checks/workflows", "weave-workflows"),
        ("stitch-checks/workflow-stitches", "weave-stitches"),
        ("stitch-runs/workflows", "weave-runs"),
        (
            "loom-policy/trusted-checks",
            "loom-policy/trusted-stitch-checks",
        ),
    ];
    for (index, (legacy, native)) in directories.into_iter().enumerate() {
        migrate_patchwork_directory(root, legacy, native, index)?;
    }
    for (index, (legacy, native)) in [
        (
            "stitch-checks/pending-policy.json",
            "stitch-checks/pending-stitch-policy.json",
        ),
        (
            "stitch-checks/pending-log-prune.json",
            "stitch-checks/pending-stitch-log-prune.json",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        migrate_patchwork_file(root, legacy, native, index)?;
    }
    migrate_stitch_run_log_paths(root)?;
    Ok(())
}

fn migrate_stitch_run_log_paths(root: &Path) -> Result<(), String> {
    for directory in ["stitch-runs", "weave-runs"] {
        let runs = root.join(directory);
        let entries = match fs::read_dir(&runs) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(display(error)),
        };
        for entry in entries {
            let entry = entry.map_err(display)?;
            let metadata = fs::symlink_metadata(entry.path()).map_err(display)?;
            if metadata.file_type().is_symlink() {
                return Err(format!(
                    "stitch-run storage contains a symbolic link at '{}'",
                    entry.path().display()
                ));
            }
            if !metadata.is_file()
                || entry
                    .path()
                    .extension()
                    .map_or(true, |extension| extension != "json")
            {
                continue;
            }
            let path = entry.path();
            let mut record: serde_json::Value =
                serde_json::from_slice(&fs::read(&path).map_err(display)?).map_err(display)?;
            let Some(log_path) = record.get("log_path").and_then(serde_json::Value::as_str) else {
                continue;
            };
            if let Some(suffix) = log_path.strip_prefix("check-runs/") {
                record["log_path"] = serde_json::Value::String(format!("stitch-runs/{suffix}"));
                atomic_write(&path, &serde_json::to_vec_pretty(&record).map_err(display)?)?;
            }
        }
    }
    Ok(())
}

fn migrate_patchwork_directory(
    root: &Path,
    legacy: &str,
    native: &str,
    index: usize,
) -> Result<(), String> {
    let source = root.join(legacy);
    let destination = root.join(native);
    match fs::symlink_metadata(&source) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(format!(
                "legacy Patchwork collection '{}' is a symbolic link; refusing to follow it",
                source.display()
            ));
        }
        Ok(metadata) if !metadata.is_dir() => {
            return Err(format!(
                "legacy Patchwork collection '{}' is not a directory",
                source.display()
            ));
        }
        Ok(_) => match fs::symlink_metadata(&destination) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::rename(&source, &destination).map_err(display)?;
                sync_directory(destination.parent().ok_or("invalid Patchwork collection")?)?;
                crashpoint(&format!("stitch-storage-directory-{index}-moved"));
            }
            Err(error) => return Err(display(error)),
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(format!(
                    "native Patchwork collection '{}' is not a regular directory",
                    destination.display()
                ));
            }
            Ok(_) => {
                combine_legacy_workloom_directory(&source, &destination)?;
                fs::remove_dir(&source).map_err(display)?;
                sync_directory(source.parent().ok_or("invalid Patchwork collection")?)?;
                crashpoint(&format!("stitch-storage-directory-{index}-merged"));
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match fs::symlink_metadata(&destination) {
                Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                    return Err(format!(
                        "native Patchwork collection '{}' is not a regular directory",
                        destination.display()
                    ));
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    fs::create_dir_all(&destination).map_err(display)?;
                    sync_directory(destination.parent().ok_or("invalid Patchwork collection")?)?;
                }
                Err(error) => return Err(display(error)),
            }
        }
        Err(error) => return Err(display(error)),
    }
    Ok(())
}

fn migrate_patchwork_file(
    root: &Path,
    legacy: &str,
    native: &str,
    index: usize,
) -> Result<(), String> {
    let source = root.join(legacy);
    let destination = root.join(native);
    match fs::symlink_metadata(&source) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            return Err(format!(
                "legacy Patchwork journal '{}' is not a regular file",
                source.display()
            ));
        }
        Ok(_) => match fs::symlink_metadata(&destination) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::rename(&source, &destination).map_err(display)?;
                sync_directory(destination.parent().ok_or("invalid Patchwork journal")?)?;
                crashpoint(&format!("stitch-storage-journal-{index}-moved"));
            }
            Err(error) => return Err(display(error)),
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
                return Err(format!(
                    "native Patchwork journal '{}' is not a regular file",
                    destination.display()
                ));
            }
            Ok(_)
                if fs::read(&source).map_err(display)?
                    == fs::read(&destination).map_err(display)? =>
            {
                fs::remove_file(&source).map_err(display)?;
                sync_directory(source.parent().ok_or("invalid Patchwork journal")?)?;
            }
            Ok(_) => {
                return Err(format!(
                    "Patchwork journal migration conflicts at '{}'; both copies were preserved",
                    destination.display()
                ));
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(display(error)),
    }
    Ok(())
}

fn migrate_workloom_stitch_links(root: &Path, control: &Path) -> Result<(), String> {
    for (legacy, native) in [
        ("checks", "stitch-checks"),
        ("check-runs", "stitch-runs"),
        ("local-policy", "loom-policy"),
    ] {
        let local = root.join(legacy);
        match fs::symlink_metadata(&local) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                let target = resolve_directory_link(&local)?;
                let expected_legacy = control.join(legacy);
                let expected_native = control.join(native);
                if target != expected_legacy && target != expected_native {
                    return Err(format!(
                        "legacy Workloom shared-state link '{}' points outside the Patchwork store",
                        local.display()
                    ));
                }
                fs::remove_file(&local).map_err(display)?;
                sync_directory(root)?;
                crashpoint("stitch-storage-workloom-link-repaired");
            }
            Ok(metadata) if metadata.is_dir() => {
                combine_legacy_workloom_directory(&local, &control.join(native))?;
                fs::remove_dir(&local).map_err(display)?;
                sync_directory(root)?;
                crashpoint("stitch-storage-workloom-link-repaired");
            }
            Ok(_) => {
                return Err(format!(
                    "legacy Workloom shared-state path '{}' is not a directory or valid link",
                    local.display()
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(display(error)),
        }
    }
    Ok(())
}

fn resolve_directory_link(link: &Path) -> Result<PathBuf, String> {
    let target = fs::read_link(link).map_err(display)?;
    let target = if target.is_absolute() {
        target
    } else {
        fs::canonicalize(link.parent().ok_or("invalid Workloom shared-state link")?)
            .map_err(display)?
            .join(target)
    };
    let parent = target
        .parent()
        .ok_or("invalid Workloom shared-state target")?;
    Ok(fs::canonicalize(parent).map_err(display)?.join(
        target
            .file_name()
            .ok_or("invalid Workloom shared-state target")?,
    ))
}

fn migrate_seam_vocabulary_records(root: &Path, migrate_registry: bool) -> Result<(), String> {
    let mut paths = vec![
        root.join("workloom.json"),
        root.join("pending-record.json"),
        root.join("pending-include.json"),
        root.join("pending-include-undo.json"),
        root.join("pending-thread-create.json"),
        root.join("pending-thread-create-undo.json"),
        root.join("pending-loom-update.json"),
        root.join("pending-move.json"),
        root.join("pending-restore.json"),
        root.join("pending-loom-mark.json"),
        root.join("pending-loom-mark-undo.json"),
        root.join("pending-loom-mark-restore.json"),
        root.join("pending-workloom-create.json"),
        root.join("pending-workloom-lifecycle.json"),
        root.join("pending-trial-loom.json"),
        root.join("pending-trial-loom-prune.json"),
        root.join("checks/pending-log-prune.json"),
        root.join("checks/pending-policy.json"),
        root.join("capabilities/pending-issue.json"),
        root.join("capabilities/pending-revocation.json"),
    ];
    let worklooms = root.join("worklooms");
    let worklooms_metadata = if migrate_registry {
        match fs::symlink_metadata(&worklooms) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err("cannot migrate symlinked Workloom registry".into())
            }
            Ok(metadata) => Some(metadata),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(display(error)),
        }
    } else {
        None
    };
    if worklooms_metadata.is_some_and(|metadata| metadata.file_type().is_dir()) {
        paths.extend(
            fs::read_dir(worklooms)
                .map_err(display)?
                .map(|entry| entry.map(|entry| entry.path()).map_err(display))
                .collect::<Result<Vec<_>, _>>()?,
        );
    }
    let pending_creates = root.join("pending-workloom-creates");
    let pending_creates_metadata = if migrate_registry {
        match fs::symlink_metadata(&pending_creates) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err("cannot migrate symlinked pending Workloom records".into())
            }
            Ok(metadata) => Some(metadata),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(display(error)),
        }
    } else {
        None
    };
    if pending_creates_metadata.is_some_and(|metadata| metadata.file_type().is_dir()) {
        paths.extend(
            fs::read_dir(pending_creates)
                .map_err(display)?
                .map(|entry| entry.map(|entry| entry.path()).map_err(display))
                .collect::<Result<Vec<_>, _>>()?,
        );
    }
    for path in paths {
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(display(error)),
        };
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "cannot migrate symlinked Patchwork record '{}'",
                path.display()
            ));
        }
        if !metadata.file_type().is_file() {
            continue;
        }
        let bytes = fs::read(&path).map_err(display)?;
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).map_err(display)?;
        canonicalize_seam_vocabulary_fields(&mut value);
        let canonical = serde_json::to_vec_pretty(&value).map_err(display)?;
        if canonical != bytes {
            atomic_write(&path, &canonical)?;
        }
    }
    Ok(())
}

fn canonicalize_seam_vocabulary_fields(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                canonicalize_seam_vocabulary_fields(item);
            }
        }
        serde_json::Value::Object(_) => {
            for (from, to) in [
                ("operation_id", "seam_id"),
                ("operation", "seam_kind"),
                ("undo_of", "undo_of_seam_id"),
                ("operations", "seams"),
                (
                    "last_workloom_lifecycle_operation_id",
                    "last_workloom_lifecycle_seam_id",
                ),
            ] {
                rename_json_field(value, from, to);
            }
            if let Some(object) = value.as_object_mut() {
                for child in object.values_mut() {
                    canonicalize_seam_vocabulary_fields(child);
                }
            }
        }
        _ => {}
    }
}

fn repair_workloom_seam_link(root: &Path, control: &Path) -> Result<(), String> {
    let legacy = root.join("operations");
    match fs::symlink_metadata(&legacy) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            let target = fs::read_link(&legacy).map_err(display)?;
            let expected = control.join("operations");
            let target = if target.is_absolute() {
                target
            } else {
                root.join(target)
            };
            let target_parent = target
                .parent()
                .and_then(|parent| fs::canonicalize(parent).ok());
            let expected_parent = fs::canonicalize(control).ok();
            if target.file_name() != expected.file_name()
                || target_parent.is_none()
                || target_parent != expected_parent
            {
                return Err(format!(
                    "transitional Workloom history link '{}' points to '{}', outside its Patchwork store at '{}'; refusing to replace it",
                    legacy.display(), target.display(), expected.display()
                ));
            }
            fs::remove_file(&legacy).map_err(display)?;
            sync_directory(root)?;
        }
        Ok(_) => {
            return Err(format!(
                "transitional Workloom history path '{}' is not a verified shared link; preserve it and resolve the layout before continuing",
                legacy.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(display(error)),
    }

    let native = root.join("seams");
    let expected = fs::canonicalize(control.join("seams")).map_err(display)?;
    match fs::symlink_metadata(&native) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            if fs::canonicalize(&native).map_err(display)? != expected {
                return Err(format!(
                    "Workloom seam link '{}' points outside its Patchwork store; refusing to replace it",
                    native.display()
                ));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            create_dir_symlink(&expected, &native)?;
            sync_directory(root)?;
            crashpoint("seam-layout-workloom-link");
        }
        Ok(_) => {
            return Err(format!(
                "Workloom seam path '{}' is not a shared directory link; preserve it and resolve the layout before continuing",
                native.display()
            ));
        }
        Err(error) => return Err(display(error)),
    }
    Ok(())
}

fn update_native_vocabulary_marker(root: &Path, version: u64) -> Result<(), String> {
    let path = root.join("format.json");
    let mut marker: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).map_err(display)?).map_err(display)?;
    let current = marker
        .get("native_vocabulary_version")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or_default();
    if current < version {
        marker["native_vocabulary_version"] = serde_json::json!(version);
        atomic_write(&path, &serde_json::to_vec_pretty(&marker).map_err(display)?)?;
    }
    Ok(())
}

fn legacy_workloom_state(root: &Path) -> Result<WorkloomState, String> {
    let pending_path = root.join("pending-changes.json");
    let pending_changes = if pending_path.is_file() {
        serde_json::from_slice(&fs::read(pending_path).map_err(display)?).map_err(display)?
    } else {
        PendingChanges::default()
    };
    let revision_path = root.join("loom-revision");
    let revision = if revision_path.is_file() {
        let value = fs::read_to_string(revision_path).map_err(display)?;
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_owned())
    } else {
        revision_pointer(root).ok().flatten()
    };
    Ok(WorkloomState {
        schema_version: WORKLOOM_STATE_SCHEMA,
        revision,
        pending_changes,
    })
}

fn ensure_workloom_shared_state(root: &Path) -> Result<(), String> {
    if !root.join("workloom.json").is_file() {
        return Ok(());
    }
    let control = workloom_control_root(root)?;
    let names = [
        "seams",
        "stitch-checks",
        "stitch-runs",
        "loom-policy",
        "weave-workflows",
        "weave-runs",
        "weave-stitches",
        "loom-coordination",
    ];
    if names.iter().all(|name| {
        let local = root.join(name);
        let shared = control.join(name);
        fs::symlink_metadata(&local).is_ok_and(|metadata| metadata.file_type().is_symlink())
            && fs::canonicalize(&local).ok() == fs::canonicalize(&shared).ok()
    }) {
        return Ok(());
    }

    let _layout_lock = acquire_thread_lock(root, "workloom-shared-state")?;
    for name in names {
        let shared = control.join(name);
        fs::create_dir_all(&shared).map_err(display)?;
        let local = root.join(name);
        match fs::symlink_metadata(&local) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                create_dir_symlink(&fs::canonicalize(&shared).map_err(display)?, &local)?;
                sync_directory(root)?;
            }
            Err(error) => return Err(display(error)),
            Ok(metadata) if metadata.file_type().is_symlink() => {
                let actual = fs::canonicalize(&local).map_err(display)?;
                let expected = fs::canonicalize(&shared).map_err(display)?;
                if actual != expected {
                    return Err(format!(
                        "Workloom shared-state link '{}' points outside the Patchwork store; refusing to replace it",
                        local.display()
                    ));
                }
            }
            Ok(metadata) if metadata.is_dir() => {
                combine_legacy_workloom_directory(&local, &shared)?;
                fs::remove_dir(&local).map_err(display)?;
                sync_directory(root)?;
                create_dir_symlink(&fs::canonicalize(&shared).map_err(display)?, &local)?;
                sync_directory(root)?;
            }
            Ok(_) => {
                return Err(format!(
                    "Workloom shared-state path '{}' is not a directory or valid link; refusing to replace it",
                    local.display()
                ));
            }
        }
    }
    Ok(())
}

fn combine_legacy_workloom_directory(source: &Path, destination: &Path) -> Result<(), String> {
    let mut entries = fs::read_dir(source)
        .map_err(display)?
        .map(|entry| entry.map_err(display))
        .collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let source_path = entry.path();
        let name = entry.file_name();
        let destination_path = destination.join(&name);
        let source_metadata = fs::symlink_metadata(&source_path).map_err(display)?;
        if source_metadata.file_type().is_symlink() {
            return Err(format!(
                "legacy Workloom shared state contains a symlink at '{}'; refusing to follow or replace it",
                source_path.display()
            ));
        }
        if source_metadata.is_dir() {
            match fs::symlink_metadata(&destination_path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    fs::create_dir(&destination_path).map_err(display)?;
                }
                Err(error) => return Err(display(error)),
                Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
                Ok(_) => {
                    return Err(format!(
                        "legacy Workloom state conflicts at '{}'; both copies were preserved",
                        destination_path.display()
                    ));
                }
            }
            combine_legacy_workloom_directory(&source_path, &destination_path)?;
            fs::remove_dir(&source_path).map_err(display)?;
            sync_directory(destination)?;
            continue;
        }
        if !source_metadata.is_file() {
            return Err(format!(
                "legacy Workloom shared state contains a special file at '{}'; refusing to replace it",
                source_path.display()
            ));
        }
        let source_bytes = fs::read(&source_path).map_err(display)?;
        match fs::symlink_metadata(&destination_path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                atomic_write(&destination_path, &source_bytes)?;
                fs::remove_file(&source_path).map_err(display)?;
                sync_directory(source)?;
            }
            Err(error) => return Err(display(error)),
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
                if fs::read(&destination_path).map_err(display)? != source_bytes {
                    return Err(format!(
                        "legacy Workloom state conflicts at '{}'; both copies were preserved",
                        destination_path.display()
                    ));
                }
                fs::remove_file(&source_path).map_err(display)?;
                sync_directory(source)?;
            }
            Ok(_) => {
                return Err(format!(
                    "legacy Workloom state conflicts at '{}'; both copies were preserved",
                    destination_path.display()
                ));
            }
        }
    }
    Ok(())
}

fn migrate_trial_loom_layout(root: &Path) -> Result<(), String> {
    let old_records = root.join("experiments");
    let new_records = root.join("trial-looms");
    let had_old_records = fs::symlink_metadata(&old_records).is_ok();
    let has_new_records = fs::symlink_metadata(&new_records).is_ok();

    if had_old_records && !has_new_records {
        if let Err(error) = fs::rename(&old_records, &new_records) {
            if old_records.exists() || !new_records.exists() {
                return Err(display(error));
            }
        }
        sync_directory(root)?;
    } else if had_old_records && has_new_records {
        let old_is_link = fs::symlink_metadata(&old_records)
            .map_err(display)?
            .file_type()
            .is_symlink();
        let old_target = fs::read_link(&old_records).ok();
        if old_is_link && old_target.as_deref() == Some(Path::new("trial-looms")) {
            // Compatibility alias created by this migration.
        } else {
            return Err(format!(
                "both legacy and native trial loom storage exist at '{}' and '{}'; preserve both and resolve the layout before continuing",
                old_records.display(),
                new_records.display()
            ));
        }
    }

    let old_journal = root.join("pending-experiment.json");
    let new_journal = root.join("pending-trial-loom.json");
    if old_journal.exists() && !new_journal.exists() {
        if let Err(error) = fs::rename(&old_journal, &new_journal) {
            if old_journal.exists() || !new_journal.exists() {
                return Err(display(error));
            }
        }
        sync_directory(root)?;
    } else if old_journal.exists() && new_journal.exists() {
        return Err(format!(
            "both legacy and native trial loom recovery journals exist: '{}' and '{}'",
            old_journal.display(),
            new_journal.display()
        ));
    }

    if had_old_records && !old_records.exists() {
        if let Err(error) = create_dir_symlink(Path::new("trial-looms"), &old_records) {
            let is_expected_alias = fs::symlink_metadata(&old_records)
                .is_ok_and(|metadata| metadata.file_type().is_symlink())
                && fs::read_link(&old_records).ok().as_deref() == Some(Path::new("trial-looms"));
            if !is_expected_alias {
                return Err(error);
            }
        }
        sync_directory(root)?;
    }
    Ok(())
}

fn migrate_loom_mark_layout(root: &Path) -> Result<(), String> {
    let legacy = root.join("checkpoints");
    let native = root.join("loom-marks");
    let legacy_exists = fs::symlink_metadata(&legacy).is_ok();
    let native_exists = fs::symlink_metadata(&native).is_ok();
    if legacy_exists && !native_exists {
        fs::rename(&legacy, &native).map_err(display)?;
        sync_directory(root)?;
    } else if legacy_exists {
        let metadata = fs::symlink_metadata(&legacy).map_err(display)?;
        if !metadata.file_type().is_symlink()
            || fs::read_link(&legacy).ok().as_deref() != Some(Path::new("loom-marks"))
        {
            return Err(format!(
                "both legacy saved-state data and native loom marks exist at '{}' and '{}'; preserve both and resolve the layout before continuing",
                legacy.display(), native.display()
            ));
        }
    } else if !native_exists {
        fs::create_dir(&native).map_err(display)?;
        sync_directory(root)?;
    }
    if !legacy.exists() {
        create_dir_symlink(Path::new("loom-marks"), &legacy)?;
        sync_directory(root)?;
    }
    Ok(())
}

fn migrate_loom_mark_record_fields(root: &Path) -> Result<(), String> {
    let mut paths = Vec::new();
    for collection in ["worklooms", "trial-looms"] {
        let directory = root.join(collection);
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries {
            let entry = entry.map_err(display)?;
            if entry.file_type().map_err(display)?.is_file()
                && entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "json")
            {
                paths.push(entry.path());
            }
        }
    }
    for entry in fs::read_dir(root).map_err(display)? {
        let entry = entry.map_err(display)?;
        if entry.file_type().map_err(display)?.is_file()
            && entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with("pending-") && name.ends_with(".json"))
        {
            paths.push(entry.path());
        }
    }
    paths.sort();
    paths.dedup();
    for path in paths {
        let bytes = fs::read(&path).map_err(display)?;
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| {
            format!(
                "cannot migrate loom-mark fields in '{}': {}",
                path.display(),
                display(error)
            )
        })?;
        if rename_legacy_loom_mark_fields(&mut value)? {
            atomic_write(&path, &serde_json::to_vec_pretty(&value).map_err(display)?)?;
            crashpoint("loom-mark-field-migration-record");
        }
    }
    Ok(())
}

fn migrate_loom_mark_journal_paths(root: &Path) -> Result<(), String> {
    for (legacy, native) in [
        ("pending-checkpoint.json", "pending-loom-mark.json"),
        (
            "pending-checkpoint-undo.json",
            "pending-loom-mark-undo.json",
        ),
        ("pending-restore.json", "pending-loom-mark-restore.json"),
    ] {
        let old = root.join(legacy);
        let new = root.join(native);
        match (old.exists(), new.exists()) {
            (true, true) => {
                return Err(format!(
                    "both legacy and native loom-mark recovery journals exist: '{}' and '{}'",
                    old.display(),
                    new.display()
                ));
            }
            (true, false) => {
                fs::rename(&old, &new).map_err(display)?;
                sync_directory(root)?;
                crashpoint("loom-mark-journal-migration");
            }
            (false, _) => {}
        }
    }
    Ok(())
}

fn rename_legacy_loom_mark_fields(value: &mut serde_json::Value) -> Result<bool, String> {
    const FIELD_NAMES: [(&str, &str); 8] = [
        ("recovery_checkpoint", "recovery_loom_mark"),
        ("source_checkpoint", "source_loom_mark"),
        ("target_checkpoint", "target_loom_mark"),
        ("archive_checkpoint", "archive_loom_mark"),
        ("base_checkpoint", "base_loom_mark"),
        ("discard_checkpoint", "discard_loom_mark"),
        ("discard_uncheckpointed", "discard_unmarked"),
        ("checkpoint", "loom_mark"),
    ];
    let mut changed = false;
    match value {
        serde_json::Value::Object(object) => {
            for (legacy, native) in FIELD_NAMES {
                if object.contains_key(legacy) && object.contains_key(native) {
                    return Err(format!(
                        "both legacy and native loom-mark fields '{legacy}' and '{native}' exist"
                    ));
                }
                if let Some(value) = object.remove(legacy) {
                    object.insert(native.into(), value);
                    changed = true;
                }
            }
            for child in object.values_mut() {
                changed |= rename_legacy_loom_mark_fields(child)?;
            }
        }
        serde_json::Value::Array(values) => {
            for child in values {
                changed |= rename_legacy_loom_mark_fields(child)?;
            }
        }
        _ => {}
    }
    Ok(changed)
}

fn swatch_id(kind: &str, bytes: &[u8]) -> String {
    let mut hash = new_swatch_hasher(kind);
    hash.update(bytes);
    hex(&hash.finalize())
}

fn new_swatch_pack_threshold() -> Result<usize, String> {
    match env::var("PATCHWORK_EXPERIMENTAL_SWATCH_PACK_THRESHOLD_BYTES") {
        Ok(value) => parse_new_swatch_pack_threshold(Some(&value)),
        Err(env::VarError::NotPresent) => Ok(SWATCH_PACK_THRESHOLD),
        Err(error) => Err(error.to_string()),
    }
}

fn parse_new_swatch_pack_threshold(value: Option<&str>) -> Result<usize, String> {
    let Some(value) = value else {
        return Ok(SWATCH_PACK_THRESHOLD);
    };
    let threshold = value.parse::<usize>().map_err(|_| {
        "PATCHWORK_EXPERIMENTAL_SWATCH_PACK_THRESHOLD_BYTES must be 4096, 16384, or 65536"
            .to_owned()
    })?;
    if EXPERIMENTAL_SWATCH_PACK_THRESHOLDS.contains(&threshold) {
        Ok(threshold)
    } else {
        Err(
            "PATCHWORK_EXPERIMENTAL_SWATCH_PACK_THRESHOLD_BYTES must be 4096, 16384, or 65536"
                .to_owned(),
        )
    }
}
fn new_swatch_hasher(kind: &str) -> Sha256 {
    let mut hash = Sha256::new();
    hash.update(b"patchwork-object\0v1\0");
    hash.update(kind.as_bytes());
    hash.update([0]);
    hash
}
fn encode_pattern_swatch(pattern: &Pattern) -> Result<Vec<u8>, String> {
    validate_pattern_paths(pattern.keys())?;
    let mut bytes = b"PWT\x01".to_vec();
    bytes.extend_from_slice(&u32::try_from(pattern.len()).map_err(display)?.to_le_bytes());
    let mut previous = Vec::new();
    for (path, entry) in pattern {
        let path = path.as_bytes();
        let shared = previous
            .iter()
            .zip(path)
            .take_while(|(left, right)| left == right)
            .count();
        let suffix = &path[shared..];
        bytes.extend_from_slice(&u32::try_from(shared).map_err(display)?.to_le_bytes());
        bytes.extend_from_slice(&u32::try_from(suffix.len()).map_err(display)?.to_le_bytes());
        bytes.extend_from_slice(suffix);
        let kind = match entry.kind.as_str() {
            "file" => 0,
            "symlink" => 1,
            other => {
                return Err(format!(
                    "unsupported pattern entry type '{other}' at {path:?}"
                ))
            }
        };
        bytes.push(kind);
        bytes.push(u8::from(entry.executable));
        bytes.extend_from_slice(&decode_hex_32(&entry.file_id)?);
        previous = path.to_vec();
    }
    Ok(bytes)
}

fn decode_pattern_swatch(bytes: &[u8]) -> Result<Pattern, String> {
    if bytes.len() < 8 || &bytes[..4] != b"PWT\x01" {
        return Err("invalid Patchwork pattern swatch header".into());
    }
    let count = u32::from_le_bytes(bytes[4..8].try_into().map_err(display)?) as usize;
    let mut cursor = 8;
    let mut previous = Vec::new();
    let mut pattern = Pattern::new();
    for _ in 0..count {
        let shared = take_pattern_u32(bytes, &mut cursor)? as usize;
        let suffix_len = take_pattern_u32(bytes, &mut cursor)? as usize;
        if shared > previous.len() {
            return Err("invalid Patchwork pattern path prefix".into());
        }
        let suffix = take_pattern_bytes(bytes, &mut cursor, suffix_len)?;
        let mut path_bytes = previous[..shared].to_vec();
        path_bytes.extend_from_slice(suffix);
        let canonical_shared = previous
            .iter()
            .zip(&path_bytes)
            .take_while(|(left, right)| left == right)
            .count();
        if shared != canonical_shared || path_bytes <= previous {
            return Err("non-canonical Patchwork pattern path order or prefix".into());
        }
        let path = String::from_utf8(path_bytes.clone()).map_err(display)?;
        validate_stored_repo_path(&path)?;
        let kind = match take_pattern_bytes(bytes, &mut cursor, 1)?[0] {
            0 => "file",
            1 => "symlink",
            _ => return Err("invalid Patchwork pattern entry kind".into()),
        };
        let executable = match take_pattern_bytes(bytes, &mut cursor, 1)?[0] {
            0 => false,
            1 => true,
            _ => return Err("invalid Patchwork pattern executable flag".into()),
        };
        let file_id = hex(take_pattern_bytes(bytes, &mut cursor, 32)?);
        if pattern
            .insert(
                path.clone(),
                Entry {
                    file_id,
                    kind: kind.into(),
                    executable,
                },
            )
            .is_some()
        {
            return Err(format!("duplicate path in Patchwork pattern: {path}"));
        }
        previous = path_bytes;
    }
    if cursor != bytes.len() {
        return Err("trailing data in Patchwork pattern swatch".into());
    }
    Ok(pattern)
}

pub(crate) fn portable_path_collision_key(path: &str) -> String {
    path.nfc().flat_map(char::to_lowercase).nfc().collect()
}

fn validate_pattern_paths<'a>(paths: impl IntoIterator<Item = &'a String>) -> Result<(), String> {
    let mut portable_paths = BTreeMap::<String, String>::new();
    for path in paths {
        validate_repo_path(path)?;
        let key = portable_path_collision_key(path);
        if let Some(previous) = portable_paths.insert(key, path.clone()) {
            if previous != *path {
                return Err(format!(
                    "Patchwork paths '{previous}' and '{path}' collide under portable case and Unicode normalization"
                ));
            }
        }
    }
    Ok(())
}

fn take_pattern_u32(bytes: &[u8], cursor: &mut usize) -> Result<u32, String> {
    let value = take_pattern_bytes(bytes, cursor, 4)?;
    Ok(u32::from_le_bytes(value.try_into().map_err(display)?))
}

fn take_pattern_bytes<'a>(
    bytes: &'a [u8],
    cursor: &mut usize,
    len: usize,
) -> Result<&'a [u8], String> {
    let end = cursor
        .checked_add(len)
        .filter(|end| *end <= bytes.len())
        .ok_or("truncated Patchwork pattern swatch")?;
    let value = &bytes[*cursor..end];
    *cursor = end;
    Ok(value)
}

fn decode_hex_32(value: &str) -> Result<[u8; 32], String> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("invalid swatch ID in Patchwork pattern".into());
    }
    let mut result = [0u8; 32];
    for (index, byte) in result.iter_mut().enumerate() {
        let pair = &value[index * 2..index * 2 + 2];
        *byte = u8::from_str_radix(pair, 16).map_err(display)?;
    }
    Ok(result)
}

fn pattern_swatch_id(pattern: &Pattern) -> Result<String, String> {
    Ok(swatch_id("pattern", &encode_pattern_swatch(pattern)?))
}

fn store_pattern_swatch(root: &Path, pattern: &Pattern) -> Result<String, String> {
    put_swatch(root, "pattern", &encode_pattern_swatch(pattern)?)
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn encode_single_swatch_payload(kind: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let raw = env::var("PATCHWORK_SWATCH_COMPRESSION").is_ok_and(|value| value == "off");
    let benchmark_full =
        env::var("PATCHWORK_BENCHMARK_FULL_SWATCH_COMPRESSION").is_ok_and(|value| value == "on");
    let selective =
        env::var("PATCHWORK_EXPERIMENTAL_SWATCH_COMPRESSION").is_ok_and(|value| value == "on");
    encode_single_swatch_payload_with_policy(kind, bytes, !raw && benchmark_full, !raw && selective)
}

fn encode_single_swatch_payload_with_policy(
    kind: &str,
    bytes: &[u8],
    full: bool,
    selective: bool,
) -> Result<Vec<u8>, String> {
    let kind_code = match kind {
        "file" => 1,
        "symlink" => 2,
        _ => return Ok(bytes.to_vec()),
    };
    if !full && !selective {
        return Ok(bytes.to_vec());
    }
    if !full && bytes.len() < SINGLE_SWATCH_COMPRESSION_MIN_SOURCE_BYTES {
        return Ok(bytes.to_vec());
    }
    let started = Instant::now();
    let compressed = zstd::bulk::compress(bytes, 1).map_err(display)?;
    if compressed.len()
        + SINGLE_SWATCH_COMPRESSION_HEADER
        + if full {
            0
        } else {
            SINGLE_SWATCH_MIN_SAVED_BYTES
        }
        >= bytes.len()
    {
        swatches::record_compression(
            bytes.len(),
            compressed.len(),
            false,
            started.elapsed().as_nanos().min(u64::MAX as u128) as u64,
        );
        return Ok(bytes.to_vec());
    }
    swatches::record_compression(
        bytes.len(),
        compressed.len(),
        true,
        started.elapsed().as_nanos().min(u64::MAX as u128) as u64,
    );
    let mut stored = Vec::with_capacity(SINGLE_SWATCH_COMPRESSION_HEADER + compressed.len());
    stored.extend_from_slice(SINGLE_SWATCH_COMPRESSION_MAGIC);
    stored.push(SINGLE_SWATCH_COMPRESSION_VERSION);
    stored.push(kind_code);
    stored.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    stored.extend_from_slice(&compressed);
    Ok(stored)
}

fn decode_single_swatch_payload(id: &str, stored: &[u8]) -> Result<(Vec<u8>, bool), String> {
    if stored.len() < SINGLE_SWATCH_COMPRESSION_HEADER
        || !stored.starts_with(SINGLE_SWATCH_COMPRESSION_MAGIC)
    {
        return Ok((stored.to_vec(), false));
    }
    // A legacy raw file can start with the envelope marker. Its content ID
    // disambiguates it without changing any historical swatch bytes.
    if swatch_id("file", stored) == id || swatch_id("symlink", stored) == id {
        return Ok((stored.to_vec(), false));
    }
    if stored[8] != SINGLE_SWATCH_COMPRESSION_VERSION {
        return Err("unsupported compressed single-swatch version".into());
    }
    let kind = match stored[9] {
        1 => "file",
        2 => "symlink",
        _ => return Err("compressed single swatch has an unknown kind".into()),
    };
    let raw_length = u64::from_le_bytes(
        stored[10..18]
            .try_into()
            .map_err(|_| "compressed single swatch has an invalid length")?,
    );
    let raw_length = usize::try_from(raw_length).map_err(display)?;
    if raw_length >= SWATCH_PACK_THRESHOLD {
        return Err("compressed single swatch exceeds the single-swatch size limit".into());
    }
    let started = Instant::now();
    let bytes = zstd::bulk::decompress(&stored[SINGLE_SWATCH_COMPRESSION_HEADER..], raw_length)
        .map_err(display)?;
    swatches::record_decompression(
        raw_length,
        stored.len() - SINGLE_SWATCH_COMPRESSION_HEADER,
        started.elapsed().as_nanos().min(u64::MAX as u128) as u64,
    );
    if bytes.len() != raw_length || swatch_id(kind, &bytes) != id {
        return Err(format!("compressed single swatch hash mismatch: {id}"));
    }
    Ok((bytes, true))
}

struct SwatchStoreBatch<'a> {
    repository: &'a Path,
    singles: SwatchBatch<'a>,
    packed: Option<swatches::Writer>,
}

impl<'a> SwatchStoreBatch<'a> {
    fn new(repository: &'a Path) -> Self {
        Self {
            repository,
            singles: SwatchBatch::new(repository),
            packed: None,
        }
    }

    fn put(&mut self, kind: &str, bytes: &[u8]) -> Result<String, String> {
        if matches!(kind, "file" | "symlink") && bytes.len() >= new_swatch_pack_threshold()? {
            if self.packed.is_none() {
                self.packed = Some(swatches::Writer::new(self.repository)?);
            }
            return self
                .packed
                .as_mut()
                .expect("packed swatch writer initialized")
                .put(kind, bytes);
        }
        self.singles.put(kind, bytes)
    }

    fn finish(self) -> Result<(), String> {
        self.singles.finish()?;
        if let Some(packed) = self.packed {
            packed.finish()?;
        }
        Ok(())
    }
}

fn put_swatch(repo: &Path, kind: &str, bytes: &[u8]) -> Result<String, String> {
    let mut batch = SwatchStoreBatch::new(repo);
    let id = batch.put(kind, bytes)?;
    batch.finish()?;
    Ok(id)
}

struct SwatchBatch<'a> {
    repository: &'a Path,
    touched_shards: BTreeSet<PathBuf>,
    pending: Vec<PendingSwatch>,
    sync_singles_root: bool,
}

struct PendingSwatch {
    temporary: PathBuf,
    destination: PathBuf,
}

impl<'a> SwatchBatch<'a> {
    fn new(repository: &'a Path) -> Self {
        Self {
            repository,
            touched_shards: BTreeSet::new(),
            pending: Vec::new(),
            sync_singles_root: !swatch_shards_were_precreated(repository),
        }
    }

    fn put(&mut self, kind: &str, bytes: &[u8]) -> Result<String, String> {
        let id = swatch_id(kind, bytes);
        self.put_at(kind, &id, bytes)?;
        Ok(id)
    }

    fn put_at(&mut self, kind: &str, id: &str, bytes: &[u8]) -> Result<(), String> {
        if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("invalid swatch ID for batched publication".into());
        }
        if find_single_swatch_path(self.repository, id).is_some() {
            return Ok(());
        }
        let swatches = self.repository.join("swatches/singles");
        fs::create_dir_all(&swatches).map_err(display)?;
        let destination = single_swatch_path(self.repository, id);
        let shard = destination
            .parent()
            .ok_or("single swatch has no shard")?
            .to_path_buf();
        match fs::create_dir(&shard) {
            Ok(()) => self.sync_singles_root = true,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(display(error)),
        }
        let temporary = swatches.join(format!(
            ".swatch-{}-{}",
            process::id(),
            temporary_file_nonce()
        ));
        let raw_compression =
            env::var("PATCHWORK_SWATCH_COMPRESSION").is_ok_and(|value| value == "off");
        let stored = if !raw_compression {
            encode_single_swatch_payload(kind, bytes)?
        } else {
            bytes.to_vec()
        };
        let result = (|| {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .map_err(display)?;
            if io_fault_matches(Some("swatch-include"), "write") {
                let partial_length = stored.len() / 2;
                file.write_all(&stored[..partial_length]).map_err(display)?;
                file.flush().map_err(display)?;
                return Err(injected_io_failure(
                    "swatch-include",
                    "write",
                    "injected swatch write failure",
                ));
            }
            file.write_all(&stored).map_err(display)?;
            drop(file);
            self.pending.push(PendingSwatch {
                temporary: temporary.clone(),
                destination,
            });
            self.touched_shards.insert(shard);
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    fn finish(mut self) -> Result<(), String> {
        if !self.pending.is_empty() {
            let configured_workers = match env::var("PATCHWORK_SWATCH_SYNC_WORKERS") {
                Ok(value) => Some(value),
                Err(env::VarError::NotPresent) => None,
                Err(error) => return Err(display(error)),
            };
            let workers =
                swatch_sync_worker_count(configured_workers.as_deref(), self.pending.len())?;
            let chunk_size = self.pending.len().div_ceil(workers);
            std::thread::scope(|scope| -> Result<(), String> {
                let mut handles = Vec::new();
                let entries: Vec<_> = self
                    .pending
                    .iter()
                    .map(|entry| entry.temporary.clone())
                    .collect();
                for chunk in entries.chunks(chunk_size) {
                    let paths = chunk.to_vec();
                    handles.push(scope.spawn(move || -> Result<(), String> {
                        for path in paths {
                            let file = fs::OpenOptions::new()
                                .write(true)
                                .open(path)
                                .map_err(display)?;
                            if io_fault_matches(Some("swatch-include"), "file-sync") {
                                return Err(injected_io_failure(
                                    "swatch-include",
                                    "file-sync",
                                    "injected swatch file-sync failure",
                                ));
                            }
                            let sync_started = Instant::now();
                            let sync_result = file.sync_all();
                            trace_durability_sync("swatch-file", sync_started.elapsed());
                            sync_result.map_err(display)?;
                            crashpoint("include-swatch-written");
                        }
                        Ok(())
                    }));
                }
                for handle in handles {
                    handle
                        .join()
                        .map_err(|_| "swatch durability worker panicked".to_owned())??;
                }
                Ok(())
            })?;
            for entry in &self.pending {
                fs::rename(&entry.temporary, &entry.destination).map_err(display)?;
            }
            self.pending.clear();
        }
        if !self.touched_shards.is_empty() {
            let shards: Vec<_> = std::mem::take(&mut self.touched_shards)
                .into_iter()
                .collect();
            sync_swatch_shards_bounded(&shards)?;
            if self.sync_singles_root {
                sync_directory(&self.repository.join("swatches/singles"))?;
            }
        }
        Ok(())
    }
}

fn swatch_sync_worker_count(
    configured: Option<&str>,
    pending_swatches: usize,
) -> Result<usize, String> {
    let requested = match configured {
        Some(value) => value
            .parse::<usize>()
            .ok()
            .filter(|workers| (1..=32).contains(workers))
            .ok_or_else(|| "PATCHWORK_SWATCH_SYNC_WORKERS must be between 1 and 32".to_owned())?,
        None => 32,
    };
    Ok(requested.min(pending_swatches.max(1)))
}

impl Drop for SwatchBatch<'_> {
    fn drop(&mut self) {
        for entry in &self.pending {
            let _ = fs::remove_file(&entry.temporary);
        }
    }
}

fn put_swatch_at(repo: &Path, id: &str, bytes: &[u8]) -> Result<(), String> {
    if find_single_swatch_path(repo, id).is_some() {
        return Ok(());
    }
    let path = single_swatch_path(repo, id);
    if !path.exists() {
        fs::create_dir_all(path.parent().unwrap()).map_err(display)?;
        atomic_write(&path, bytes)?;
    }
    Ok(())
}

fn put_swatch_from_reader(
    repo: &Path,
    kind: &str,
    reader: &mut impl Read,
    size: u64,
) -> Result<String, String> {
    let swatches = repo.join("swatches/singles");
    fs::create_dir_all(&swatches).map_err(display)?;
    let temporary = swatches.join(format!(
        ".import-{}-{}",
        process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(display)?;
        let mut hash = Sha256::new();
        hash.update(b"patchwork-object\0v1\0");
        hash.update(kind.as_bytes());
        hash.update([0]);
        let mut remaining = size;
        let mut buffer = [0u8; 128 * 1024];
        while remaining > 0 {
            let capacity = usize::try_from(remaining.min(buffer.len() as u64)).map_err(display)?;
            let count = reader.read(&mut buffer[..capacity]).map_err(display)?;
            if count == 0 {
                return Err("source swatch ended before its declared size".into());
            }
            file.write_all(&buffer[..count]).map_err(display)?;
            hash.update(&buffer[..count]);
            remaining -= count as u64;
        }
        file.sync_all().map_err(display)?;
        drop(file);
        let id = hex(&hash.finalize());
        if let Some(existing) = find_single_swatch_path(repo, &id) {
            if single_swatch_id(kind, &existing, &id)? != id {
                return Err(format!("existing swatch has invalid content: {id}"));
            }
            fs::remove_file(&temporary).map_err(display)?;
            return Ok(id);
        }
        let destination = single_swatch_path(repo, &id);
        let shard = destination.parent().ok_or("single swatch has no shard")?;
        let created_shard = match fs::create_dir(shard) {
            Ok(()) => true,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(error) => return Err(display(error)),
        };
        if created_shard {
            sync_directory(&swatches)?;
        }
        if destination.exists() {
            if single_swatch_id(kind, &destination, &id)? != id {
                return Err(format!("existing swatch has invalid content: {id}"));
            }
            fs::remove_file(&temporary).map_err(display)?;
        } else {
            fs::rename(&temporary, &destination).map_err(display)?;
            sync_directory(shard)?;
        }
        Ok(id)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn get_swatch(repo: &Path, id: &str) -> Result<Vec<u8>, String> {
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("invalid swatch ID: {id}"));
    }
    if let Some(individual) = find_single_swatch_path(repo, id) {
        let stored = fs::read(individual).map_err(display)?;
        return decode_single_swatch_payload(id, &stored).map(|(bytes, _)| bytes);
    }
    let legacy = repo.join("objects").join(&id[..2]).join(&id[2..]);
    if legacy.is_file() {
        return fs::read(legacy).map_err(display);
    }
    swatches::read_swatch(repo, id)?.ok_or_else(|| format!("file swatch not found: {id}"))
}

pub(crate) fn single_swatch_path(repo: &Path, id: &str) -> PathBuf {
    single_swatch_path_with_width(repo, id, single_swatch_shard_width())
}

fn single_swatch_path_with_width(repo: &Path, id: &str, width: usize) -> PathBuf {
    repo.join("swatches/singles")
        .join(&id[..width])
        .join(&id[width..])
}

fn single_swatch_shard_width() -> usize {
    match std::env::var("PATCHWORK_EXPERIMENTAL_SWATCH_SHARD_WIDTH").as_deref() {
        Ok("2") => 2,
        _ => 1,
    }
}

fn swatch_shards_were_precreated(repository: &Path) -> bool {
    // Benchmark-only control: exercise the conservative publication path so
    // durability optimizations can be compared against the same source build.
    if std::env::var_os("PATCHWORK_EXPERIMENTAL_SYNC_SWATCH_COLLECTION")
        .is_some_and(|value| value == "always")
    {
        return false;
    }
    let Ok(marker) = fs::read(repository.join("format.json")) else {
        return false;
    };
    let Ok(marker): Result<serde_json::Value, _> = serde_json::from_slice(&marker) else {
        return false;
    };
    marker["swatch_shard_width"].as_u64() == Some(single_swatch_shard_width() as u64)
}

fn find_single_swatch_path(repo: &Path, id: &str) -> Option<PathBuf> {
    find_single_swatch_path_with_width(repo, id, single_swatch_shard_width())
}

fn find_single_swatch_path_with_width(
    repo: &Path,
    id: &str,
    preferred_width: usize,
) -> Option<PathBuf> {
    let preferred = single_swatch_path_with_width(repo, id, preferred_width);
    if preferred.is_file() {
        return Some(preferred);
    }
    let alternate_width = if preferred_width == 1 { 2 } else { 1 };
    let alternate = single_swatch_path_with_width(repo, id, alternate_width);
    alternate.is_file().then_some(alternate)
}
fn read_workloom_state(repo: &Path) -> Result<WorkloomState, String> {
    let path = repo.join("loom-state.json");
    if !path.is_file() {
        return legacy_workloom_state(repo);
    }
    let state: WorkloomState =
        serde_json::from_slice(&fs::read(path).map_err(display)?).map_err(display)?;
    if state.schema_version != WORKLOOM_STATE_SCHEMA {
        return Err(format!(
            "unsupported Workloom state schema {}; this build supports {}",
            state.schema_version, WORKLOOM_STATE_SCHEMA
        ));
    }
    if state
        .revision
        .as_deref()
        .is_some_and(|id| id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err("Workloom state contains an invalid revision ID".into());
    }
    Ok(state)
}
fn write_loom_state(repo: &Path, state: &WorkloomState) -> Result<(), String> {
    if state.schema_version != WORKLOOM_STATE_SCHEMA {
        return Err("cannot write an unsupported Workloom state schema".into());
    }
    atomic_write(
        &repo.join("loom-state.json"),
        &serde_json::to_vec(state).map_err(display)?,
    )
}
fn write_loom_state_with_io_fault(
    repo: &Path,
    state: &WorkloomState,
    fault_prefix: &str,
) -> Result<(), String> {
    if state.schema_version != WORKLOOM_STATE_SCHEMA {
        return Err("cannot write an unsupported Workloom state schema".into());
    }
    atomic_write_with_io_fault(
        &repo.join("loom-state.json"),
        &serde_json::to_vec(state).map_err(display)?,
        fault_prefix,
    )
}
fn set_workloom_state(
    repo: &Path,
    revision: Option<String>,
    pending_changes: PendingChanges,
) -> Result<(), String> {
    write_loom_state(
        repo,
        &WorkloomState {
            schema_version: WORKLOOM_STATE_SCHEMA,
            revision,
            pending_changes,
        },
    )
}
fn write_loom_revision(repo: &Path, revision: Option<String>) -> Result<(), String> {
    let mut state = read_workloom_state(repo)?;
    state.revision = revision;
    write_loom_state(repo, &state)
}
fn read_pending_changes(repo: &Path) -> Result<PendingChanges, String> {
    Ok(read_workloom_state(repo)?.pending_changes)
}
fn pending_changes_id(pending: &PendingChanges) -> Result<String, String> {
    Ok(swatch_id(
        "pending-changes",
        &serde_json::to_vec(pending).map_err(display)?,
    ))
}
fn write_pending_changes(repo: &Path, pending: &PendingChanges) -> Result<(), String> {
    let mut state = read_workloom_state(repo)?;
    state.pending_changes = pending.clone();
    write_loom_state(repo, &state)
}
fn revision_pointer(repo: &Path) -> Result<Option<String>, String> {
    revision_for_thread(repo, &active_thread(repo)?)
}
fn default_thread_name() -> String {
    "weft".into()
}
fn default_record_seam_kind() -> String {
    "record".into()
}
fn active_thread(repo: &Path) -> Result<String, String> {
    let value = fs::read_to_string(repo.join("active-thread")).map_err(display)?;
    let name = value.trim().to_owned();
    validate_thread_name(&name)?;
    Ok(name)
}
fn revision_for_thread(repo: &Path, thread: &str) -> Result<Option<String>, String> {
    validate_thread_name(thread)?;
    let value = fs::read_to_string(repo.join("threads").join(thread)).map_err(display)?;
    let value = value.trim();
    Ok((!value.is_empty()).then(|| value.to_string()))
}
fn validate_thread_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 96
        || name == "."
        || name == ".."
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
    {
        return Err(format!(
            "invalid thread name '{name}'; use 1-96 ASCII letters, digits, '.', '_' or '-'"
        ));
    }
    Ok(())
}

struct ThreadLock {
    _file: fs::File,
}

fn acquire_thread_lock(root: &Path, thread: &str) -> Result<ThreadLock, String> {
    validate_thread_name(thread)?;
    let locks = root.join("locks");
    fs::create_dir_all(&locks).map_err(display)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(locks.join(format!("{thread}.lock")))
        .map_err(display)?;
    lock_file(&file)?;
    Ok(ThreadLock { _file: file })
}

fn acquire_thread_locks(root: &Path, threads: &[&str]) -> Result<Vec<ThreadLock>, String> {
    let ordered: BTreeSet<_> = threads.iter().copied().collect();
    ordered
        .into_iter()
        .map(|thread| acquire_thread_lock(root, thread))
        .collect()
}

fn acquire_file_lock(path: &Path) -> Result<ThreadLock, String> {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(display)?;
    lock_file(&file)?;
    Ok(ThreadLock { _file: file })
}

fn try_acquire_workloom_create_lock(root: &Path, id: &str) -> Result<Option<ThreadLock>, String> {
    validate_thread_name(id)?;
    let locks = root.join("locks");
    fs::create_dir_all(&locks).map_err(display)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(locks.join(format!("workloom-create-{id}.lock")))
        .map_err(display)?;
    if try_lock_file(&file)? {
        Ok(Some(ThreadLock { _file: file }))
    } else {
        Ok(None)
    }
}

fn acquire_workloom_lock(root: &Path) -> Result<ThreadLock, String> {
    let instance = if root.join("workloom.json").is_file() {
        let record: WorkloomRecord =
            serde_json::from_slice(&fs::read(root.join("workloom.json")).map_err(display)?)
                .map_err(display)?;
        record.id
    } else {
        "primary".into()
    };
    acquire_thread_lock(root, &format!("workloom-{instance}"))
}

#[cfg(unix)]
fn lock_file(file: &fs::File) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    loop {
        // flock locks are released by the kernel when the owning process exits.
        let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
        if result == 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return Err(display(error));
    }
}

#[cfg(unix)]
fn try_lock_file(file: &fs::File) -> Result<bool, String> {
    use std::os::fd::AsRawFd;
    let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if result == 0 {
        return Ok(true);
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::EWOULDBLOCK) {
        Ok(false)
    } else if error.raw_os_error() == Some(libc::EINTR) {
        try_lock_file(file)
    } else {
        Err(display(error))
    }
}

#[cfg(unix)]
fn lock_file_shared(file: &fs::File) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    loop {
        let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH) };
        if result == 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return Err(display(error));
    }
}

#[cfg(windows)]
fn lock_file(file: &fs::File) -> Result<(), String> {
    lock_windows_file(file, true)
}

#[cfg(windows)]
fn lock_file_shared(file: &fs::File) -> Result<(), String> {
    lock_windows_file(file, false)
}

#[cfg(windows)]
fn lock_windows_file(file: &fs::File, exclusive: bool) -> Result<(), String> {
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
            if exclusive { 0x0000_0002 } else { 0 },
            0,
            1,
            0,
            &mut overlapped,
        )
    };
    if result != 0 {
        Ok(())
    } else {
        Err(display(std::io::Error::last_os_error()))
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
            0x0000_0003,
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
fn lock_file(_: &fs::File) -> Result<(), String> {
    Err("Patchwork thread locks are unsupported on this platform".into())
}

#[cfg(not(any(unix, windows)))]
fn lock_file_shared(_: &fs::File) -> Result<(), String> {
    Err("Patchwork repository locks are unsupported on this platform".into())
}

#[cfg(not(any(unix, windows)))]
fn try_lock_file(_: &fs::File) -> Result<bool, String> {
    Err("Patchwork repository locks are unsupported on this platform".into())
}

fn validate_repo_path(path: &str) -> Result<(), String> {
    validate_stored_repo_path(path)?;
    for component in path.split('/') {
        if component.ends_with(['.', ' '])
            || component.chars().any(|character| {
                character <= '\u{1f}'
                    || matches!(character, '<' | '>' | ':' | '"' | '|' | '?' | '*')
            })
        {
            return Err(format!(
                "Patchwork path component is not portable across supported filesystems: {component}"
            ));
        }
        let device_stem = component
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end_matches(['.', ' ']);
        let uppercase = device_stem.to_ascii_uppercase();
        let reserved_device = matches!(uppercase.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ["COM", "LPT"].iter().any(|prefix| {
                uppercase.strip_prefix(prefix).is_some_and(|suffix| {
                    suffix.len() == 1 && matches!(suffix.as_bytes()[0], b'1'..=b'9')
                })
            });
        if reserved_device {
            return Err(format!(
                "Patchwork path component is a reserved device name: {component}"
            ));
        }
    }
    Ok(())
}

fn validate_stored_repo_path(path: &str) -> Result<(), String> {
    let parsed = Path::new(path);
    if path.is_empty()
        || parsed.is_absolute()
        || path.contains('\\')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        || parsed
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
        || path
            .split('/')
            .any(|part| part == ".patchwork" || part == ".git")
    {
        return Err(format!("invalid Patchwork pattern path: {path}"));
    }
    Ok(())
}

fn portable_repo_path(root: &Path, path: &Path) -> Result<String, String> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| "path is outside the Patchwork Workloom".to_owned())?;
    let mut components = Vec::new();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return Err("Patchwork paths must be relative and portable".into());
        };
        let name = name
            .to_str()
            .ok_or_else(|| "Patchwork paths must contain only valid UTF-8".to_owned())?;
        if name.contains('\\') {
            return Err("Patchwork paths cannot contain backslashes".into());
        }
        components.push(name);
    }
    let portable = components.join("/");
    validate_repo_path(&portable)?;
    Ok(portable)
}

fn resolve_inspection_paths(args: &[String], allow_pending: bool) -> Result<Vec<String>, String> {
    let mut requested = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--path" => {
                let value = args
                    .get(index + 1)
                    .ok_or("--path requires a repository-relative path prefix")?;
                let prefix = value.trim_end_matches('/');
                validate_repo_path(prefix)?;
                requested.push(prefix.to_owned());
                index += 2;
            }
            "--pending" if allow_pending => index += 1,
            "--json" => index += 1,
            _ => index += 1,
        }
    }
    let scoped = match env::var("PATCHWORK_AGENT_PATH_PREFIXES") {
        Ok(encoded) => Some(
            serde_json::from_str::<Vec<String>>(&encoded)
                .map_err(|_| "agent path capability context is invalid".to_owned())?,
        ),
        Err(_) => None,
    };
    let Some(scoped) = scoped else {
        return Ok(requested);
    };
    if requested.is_empty() {
        return Ok(scoped);
    }
    for prefix in &requested {
        if !scoped
            .iter()
            .any(|allowed| prefix == allowed || prefix.starts_with(&format!("{allowed}/")))
        {
            return Err(format!(
                "agent capability does not allow inspection path '{prefix}'"
            ));
        }
    }
    Ok(requested)
}

fn path_is_within_filters(path: &str, filters: &[String]) -> bool {
    filters.is_empty()
        || filters
            .iter()
            .any(|prefix| path == prefix || path.starts_with(&format!("{prefix}/")))
}

fn thread_command(cwd: &Path, args: &[String]) -> Result<(), String> {
    thread_command_with_output(cwd, args, true)
}

fn thread_command_with_output(cwd: &Path, args: &[String], announce: bool) -> Result<(), String> {
    let action = args
        .first()
        .map(String::as_str)
        .ok_or("thread requires create, list, activate, protect, or unprotect")?;
    let root = repo(cwd)?;
    recover_repo(&root)?;
    let _workloom_lock = if matches!(action, "create" | "activate") {
        Some(acquire_workloom_lock(&root)?)
    } else {
        None
    };
    match action {
        "create" => {
            let name = args.get(1).ok_or("thread create requires a name")?;
            validate_thread_name(name)?;
            let expected_count = args
                .iter()
                .filter(|argument| argument.as_str() == "--expect-current-revision")
                .count();
            if expected_count > 1 {
                return Err("--expect-current-revision may be supplied only once".into());
            }
            let expected = if expected_count == 0 {
                None
            } else {
                let value = option_value(args, "--expect-current-revision")
                    .filter(|value| !value.starts_with("--"))
                    .ok_or("--expect-current-revision requires <revision-id|empty>")?;
                Some(if value == "empty" {
                    None
                } else {
                    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                        return Err(
                            "--expect-current-revision requires a 64-character revision ID or 'empty'".into(),
                        );
                    }
                    Some(value.to_ascii_lowercase())
                })
            };
            let _lifecycle_lock = acquire_thread_lock(&root, "workloom-lifecycle")?;
            let path = root.join("threads").join(name);
            if path.exists() {
                return Err(format!("thread '{name}' already exists"));
            }
            let source_thread = active_thread(&root)?;
            let _thread_lock = acquire_thread_lock(&root, &source_thread)?;
            let current_revision = revision_for_thread(&root, &source_thread)?;
            if expected
                .as_ref()
                .is_some_and(|expected| expected != &current_revision)
            {
                return Err(
                    "active thread tip did not match --expect-current-revision; no thread was created".into(),
                );
            }
            let pending = PendingThreadCreate {
                thread: name.clone(),
                revision: current_revision,
                timestamp: unix_time()?,
                operation_nonce: format!(
                    "{}-{}",
                    process::id(),
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_err(display)?
                        .as_nanos()
                ),
            };
            atomic_write_with_io_fault(
                &root.join("pending-thread-create.json"),
                &serde_json::to_vec(&pending).map_err(display)?,
                "thread-create-intent",
            )?;
            crashpoint("thread-create-intent");
            complete_pending_thread_create(&root, &pending)?;
            if announce {
                println!(
                    "Created thread {name} at {}",
                    pending.revision.as_deref().unwrap_or("<empty>")
                );
            }
            Ok(())
        }
        "list" => {
            let active = active_thread(&root)?;
            let mut threads = Vec::new();
            for item in fs::read_dir(root.join("threads")).map_err(display)? {
                let item = item.map_err(display)?;
                if !item.file_type().map_err(display)?.is_file() {
                    continue;
                }
                let name = item.file_name().to_string_lossy().into_owned();
                let policy = protected_threads::read(&root, &name)?;
                let thread_protection_fingerprint =
                    protected_threads::thread_protection_fingerprint(policy.as_ref())?;
                threads.push(serde_json::json!({"name":name,"revision":revision_for_thread(&root,&name)?,"active":name==active,"protected":policy.is_some(),"thread_protection_fingerprint":thread_protection_fingerprint,"required_weave_workflows":policy.map(|policy| policy.required_weave_workflows).unwrap_or_default()}));
            }
            threads.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
            if args.iter().any(|a| a == "--json") {
                println!(
                    "{}",
                    serde_json::json!({"schema_version":1,"threads":threads})
                );
            } else {
                for thread in threads {
                    let marker = if thread["active"] == true { "*" } else { " " };
                    println!(
                        "{marker} {} {}",
                        thread["name"].as_str().unwrap_or(""),
                        thread["revision"].as_str().unwrap_or("<empty>")
                    );
                }
            }
            Ok(())
        }
        "activate" => {
            let target = args.get(1).ok_or("thread activate requires a name")?;
            validate_thread_name(target)?;
            if !root.join("threads").join(target).is_file() {
                return Err(format!("unknown thread '{target}'"));
            }
            let expected_count = args
                .iter()
                .filter(|argument| argument.as_str() == "--expect-current-revision")
                .count();
            if expected_count > 1 {
                return Err("--expect-current-revision may be supplied only once".into());
            }
            let expected = if expected_count == 0 {
                None
            } else {
                let value = option_value(args, "--expect-current-revision")
                    .filter(|value| !value.starts_with("--"))
                    .ok_or("--expect-current-revision requires <revision-id|empty>")?;
                Some(if value == "empty" {
                    None
                } else {
                    Some(value.to_owned())
                })
            };
            activate_thread(&root, target, expected, announce)
        }
        "protect" => protected_threads::command(&root, &args[1..], true),
        "unprotect" => protected_threads::command(&root, &args[1..], false),
        _ => Err(format!("unknown thread action '{action}'")),
    }
}

fn complete_pending_thread_create(
    root: &Path,
    pending: &PendingThreadCreate,
) -> Result<(), String> {
    validate_thread_name(&pending.thread)?;
    let path = root.join("threads").join(&pending.thread);
    if path.exists() {
        let current = revision_for_thread(root, &pending.thread)?;
        if current != pending.revision {
            return Err(format!(
                "thread creation recovery stopped: '{}' has unexpected revision {}",
                pending.thread,
                current.as_deref().unwrap_or("<empty>")
            ));
        }
    } else {
        atomic_write_with_io_fault(
            &path,
            pending.revision.as_deref().unwrap_or_default().as_bytes(),
            "thread-create-pointer",
        )?;
        crashpoint("thread-create-pointer");
    }
    let mut event = serde_json::json!({
        "schema_version": 1,
        "operation": "thread-create",
        "thread": pending.thread,
        "revision": pending.revision,
        "timestamp": pending.timestamp,
        "operation_nonce": pending.operation_nonce,
    });
    add_workloom_identity(root, &mut event)?;
    write_seam_event_with_io_fault(root, &event, "thread-create-seam")?;
    crashpoint("thread-create-event");
    let journal = root.join("pending-thread-create.json");
    if journal.exists() {
        fs::remove_file(journal).map_err(display)?;
    }
    crashpoint("thread-create-cleanup");
    Ok(())
}

fn workloom_command(cwd: &Path, args: &[String]) -> Result<(), String> {
    if args.first().is_some_and(|action| action == "trial") {
        return trial_loom_command(cwd, &args[1..]);
    }
    workloom_command_inner(cwd, args, true)
}

fn workloom_command_inner(cwd: &Path, args: &[String], recover_first: bool) -> Result<(), String> {
    let action = args
        .first()
        .map(String::as_str)
        .ok_or("loom requires create, list, sync, archive, restore, prune, or trial")?;
    let root = repo(cwd)?;
    if recover_first {
        recover_repo(&root)?;
    }
    let _trial_loom_lock = if recover_first && matches!(action, "archive" | "restore" | "prune") {
        Some(acquire_thread_lock(&root, "trial-loom-lifecycle")?)
    } else {
        None
    };
    let _lifecycle_lock = if recover_first && matches!(action, "archive" | "restore" | "prune") {
        Some(acquire_thread_lock(&root, "workloom-lifecycle")?)
    } else {
        None
    };
    let _instance_lock = if recover_first && action == "sync" {
        Some(acquire_workloom_lock(&root)?)
    } else {
        None
    };
    match action {
        "sync" => sync_workloom(&root, &args[1..], true),
        "archive" => {
            let name = args.get(1).ok_or("loom archive requires a Workloom name")?;
            let control_root = workloom_control_root(&root)?;
            let preview = args.iter().any(|arg| arg == "--preview");
            let apply = args.iter().any(|arg| arg == "--apply");
            let expect_count = args.iter().filter(|arg| arg.as_str() == "--expect").count();
            let expected_fingerprint = option_value(args, "--expect");
            if expect_count > 1 || (expect_count == 1 && expected_fingerprint.is_none()) {
                return Err("loom archive --expect requires one fingerprint value".into());
            }
            if preview == apply {
                return Err("loom archive requires exactly one of --preview or --apply".into());
            }
            if preview {
                if expected_fingerprint.is_some() {
                    return Err("loom archive preview does not accept --expect".into());
                }
                preview_workloom_archive(
                    &control_root,
                    name,
                    args.iter().any(|arg| arg == "--json"),
                )
            } else {
                let expected_fingerprint = expected_fingerprint.ok_or(
                    "loom archive --apply requires the preview fingerprint via --expect <fingerprint>",
                )?;
                archive_workloom(&control_root, name, expected_fingerprint)
            }
        }
        "restore" => {
            let name = args.get(1).ok_or("loom restore requires a Workloom name")?;
            let control_root = workloom_control_root(&root)?;
            let expect_count = args.iter().filter(|arg| arg.as_str() == "--expect").count();
            let expected_fingerprint = option_value(args, "--expect");
            if expect_count > 1 || (expect_count == 1 && expected_fingerprint.is_none()) {
                return Err("loom restore --expect requires one fingerprint value".into());
            }
            let preview = args.iter().any(|arg| arg == "--preview");
            if preview && expected_fingerprint.is_some() {
                return Err("loom restore preview does not accept --expect".into());
            }
            restore_archived_workloom(
                &control_root,
                name,
                preview,
                args.iter().any(|arg| arg == "--json"),
                expected_fingerprint,
            )
        }
        "prune" => {
            let name = args.get(1).ok_or("loom prune requires a Workloom name")?;
            let control_root = workloom_control_root(&root)?;
            let preview = args.iter().any(|arg| arg == "--preview");
            let apply = args.iter().any(|arg| arg == "--apply");
            if preview == apply {
                return Err("loom prune requires exactly one of --preview or --apply".into());
            }
            prune_workloom(
                &control_root,
                name,
                preview,
                args.iter().any(|arg| arg == "--json"),
                args.iter().any(|arg| arg == "--confirm-permanent"),
                args.iter().any(|arg| arg == "--discard-unmarked"),
                args.windows(2)
                    .find(|pair| pair[0] == "--expect")
                    .map(|pair| pair[1].as_str()),
            )
        }
        "create" => {
            let control_root = workloom_control_root(&root)?;
            let lifecycle_lock = if recover_first {
                Some(acquire_thread_lock(&control_root, "workloom-lifecycle")?)
            } else {
                None
            };
            let options = &args[1..];
            validate_workloom_create_options(options)?;
            let name = unique_option_value(options, "--name")?
                .ok_or("loom create requires --name <name>")?;
            validate_thread_name(name)?;
            let path_arg = unique_option_value(options, "--path")?
                .ok_or("loom create requires --path <directory>")?;
            let task_id = identity_option(options, "--task-id")?;
            let actor_id = identity_option(options, "--actor-id")?;
            let json_output = options.iter().any(|option| option == "--json");
            let expected_thread_tip = expected_revision_guard(options, "--expect-thread-tip")?;
            let thread = unique_option_value(options, "--from-thread")?
                .map(str::to_owned)
                .unwrap_or(active_thread(&root)?);
            validate_thread_name(&thread)?;
            if !root.join("threads").join(&thread).is_file() {
                return Err(format!("unknown thread '{thread}'"));
            }
            let (thread_revision, thread_tip_matches_guard) = {
                let _thread_lock = acquire_thread_lock(&root, &thread)?;
                let current = revision_for_thread(&root, &thread)?;
                let matches = expected_thread_tip
                    .as_ref()
                    .map_or(true, |expected| expected == &current);
                (current, matches)
            };
            let record_path = root.join("worklooms").join(format!("{name}.json"));
            let destination = new_workloom_destination(cwd, path_arg)?;
            for (_, pending) in pending_workloom_creates(&control_root)? {
                if pending.record.name == name
                    || pending.record.path == destination.display().to_string()
                {
                    return Err(format!(
                        "Workloom name or destination is reserved by an active creation: {name}"
                    ));
                }
            }
            let source_root = fs::canonicalize(root.parent().ok_or("invalid repository path")?)
                .map_err(display)?;
            if destination.starts_with(&source_root) {
                return Err(
                    "Workloom destination must be outside the source repository directory".into(),
                );
            }

            if record_path.exists() {
                let existing: WorkloomRecord =
                    serde_json::from_slice(&fs::read(&record_path).map_err(display)?)
                        .map_err(display)?;
                let same_creation = existing.name == name
                    && existing.thread == thread
                    && existing.path == destination.display().to_string()
                    && existing.task_id == task_id
                    && existing.actor_id == actor_id;
                if same_creation
                    && expected_thread_tip
                        .as_ref()
                        .is_some_and(|expected| expected != &existing.base_revision)
                {
                    return Err("existing Workloom base did not match --expect-thread-tip".into());
                }
                if same_creation {
                    if existing.archived || existing.pruned {
                        return Err(format!(
                            "Workloom '{name}' already exists in archived or pruned state"
                        ));
                    }
                    validate_workloom_directory(Path::new(&existing.path), &existing.id)?;
                    print_workloom_create_result(&existing, json_output)?;
                    return Ok(());
                }
                return Err(format!("workloom '{name}' already exists"));
            }
            if !thread_tip_matches_guard {
                return Err(
                    "thread tip did not match --expect-thread-tip; Workloom was not created".into(),
                );
            }
            match fs::symlink_metadata(&destination) {
                Ok(metadata) => {
                    if !metadata.is_dir() || metadata.file_type().is_symlink() {
                        return Err(format!(
                            "Workloom destination already exists and is not a regular directory: {}",
                            destination.display()
                        ));
                    }
                    let manifest_path = destination.join(".patchwork/workloom.json");
                    if manifest_path.is_file() {
                        let existing: WorkloomRecord =
                            serde_json::from_slice(&fs::read(&manifest_path).map_err(display)?)
                                .map_err(display)?;
                        let same_creation = existing.name == name
                            && existing.thread == thread
                            && existing.path == destination.display().to_string()
                            && existing.task_id == task_id
                            && existing.actor_id == actor_id;
                        if same_creation
                            && expected_thread_tip
                                .as_ref()
                                .is_some_and(|expected| expected != &existing.base_revision)
                        {
                            return Err(
                                "existing Workloom base did not match --expect-thread-tip".into()
                            );
                        }
                        if same_creation && !existing.archived && !existing.pruned {
                            validate_workloom_directory(&destination, &existing.id)?;
                            atomic_write(
                                &record_path,
                                &serde_json::to_vec_pretty(&existing).map_err(display)?,
                            )?;
                            print_workloom_create_result(&existing, json_output)?;
                            return Ok(());
                        }
                    }
                    return Err(format!(
                        "workloom destination already exists: {}",
                        destination.display()
                    ));
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(display(error)),
            }

            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(display)?;
            let timestamp = now.as_secs();
            let id = swatch_id(
                "workloom",
                format!("{name}\0{}\0{}", destination.display(), now.as_nanos()).as_bytes(),
            );
            let parent = destination.parent().ok_or("workloom path has no parent")?;
            let record = WorkloomRecord {
                schema_version: 1,
                id: id.clone(),
                name: name.into(),
                path: destination.display().to_string(),
                thread: thread.clone(),
                base_revision: thread_revision.clone(),
                created_at: timestamp,
                task_id: task_id.clone(),
                actor_id: actor_id.clone(),
                archived: false,
                archive_path: None,
                archive_loom_mark: None,
                archived_at: None,
                pruned: false,
                pruned_at: None,
                last_workloom_lifecycle_seam_id: None,
            };
            let temporary_path = parent
                .join(format!(".patchwork-workloom-{id}.tmp"))
                .display()
                .to_string();
            let pending = PendingWorkloomCreate {
                record,
                base_revision: thread_revision,
                temporary_path,
            };
            fs::create_dir_all(control_root.join("pending-workloom-creates")).map_err(display)?;
            let _create_lock = acquire_thread_lock(
                &control_root,
                &format!("workloom-create-{}", pending.record.id),
            )?;
            atomic_write_with_io_fault(
                &workloom_create_journal_path(&control_root, &pending.record.id),
                &serde_json::to_vec(&pending).map_err(display)?,
                "workloom-create-intent",
            )?;
            crashpoint("loom-create-intent");
            drop(lifecycle_lock);
            prepare_pending_workloom_create(&control_root, &pending)?;
            if recover_first {
                let _publish_lock = acquire_thread_lock(&control_root, "workloom-lifecycle")?;
                publish_pending_workloom_create(&control_root, &pending)?;
            } else {
                publish_pending_workloom_create(&control_root, &pending)?;
            }
            print_workloom_create_result(&pending.record, json_output)?;
            Ok(())
        }
        "list" => {
            let mut worklooms = Vec::new();
            for item in fs::read_dir(root.join("worklooms")).map_err(display)? {
                let item = item.map_err(display)?;
                if !item.file_type().map_err(display)?.is_file() {
                    continue;
                }
                let record: WorkloomRecord =
                    serde_json::from_slice(&fs::read(item.path()).map_err(display)?)
                        .map_err(display)?;
                worklooms.push(record);
            }
            worklooms.sort_by(|a, b| a.name.cmp(&b.name));
            if args.iter().any(|arg| arg == "--json") {
                println!(
                    "{}",
                    serde_json::json!({"schema_version":1,"worklooms":worklooms})
                );
            } else if worklooms.is_empty() {
                println!("No worklooms");
            } else {
                for workloom in worklooms {
                    let status = if workloom.pruned {
                        "pruned"
                    } else if workloom.archived {
                        "archived"
                    } else {
                        "active"
                    };
                    let path = workloom.archive_path.as_deref().unwrap_or(&workloom.path);
                    println!(
                        "{} {} {} ({})",
                        workloom.name, status, path, workloom.thread
                    );
                }
            }
            Ok(())
        }
        _ => Err(format!("unknown workloom action '{action}'")),
    }
}

fn validate_workloom_create_options(args: &[String]) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    let mut cursor = 0;
    while cursor < args.len() {
        let option = args[cursor].as_str();
        if !matches!(
            option,
            "--name"
                | "--path"
                | "--from-thread"
                | "--expect-thread-tip"
                | "--task-id"
                | "--actor-id"
                | "--json"
        ) {
            return Err(format!("unsupported loom create option '{option}'"));
        }
        if !seen.insert(option) {
            return Err(format!("loom create accepts '{option}' only once"));
        }
        if option == "--json" {
            cursor += 1;
            continue;
        }
        let value = args
            .get(cursor + 1)
            .filter(|value| !value.starts_with("--"))
            .ok_or_else(|| format!("loom create requires a value after '{option}'"))?;
        if value.is_empty() {
            return Err(format!("loom create value for '{option}' cannot be empty"));
        }
        cursor += 2;
    }
    Ok(())
}

fn print_workloom_create_result(record: &WorkloomRecord, json_output: bool) -> Result<(), String> {
    if json_output {
        let capabilities = capabilities_document();
        println!(
            "{}",
            serde_json::to_string(&serde_json::json!({
                "schema_version": 1,
                "workloom": {
                    "id": record.id,
                    "name": record.name,
                    "path": record.path,
                    "thread": record.thread,
                    "base_revision": record.base_revision,
                    "task_id": record.task_id,
                    "actor_id": record.actor_id
                },
                "capabilities": {
                    "commands": capabilities["commands"],
                    "features": capabilities["features"]
                }
            }))
            .map_err(display)?
        );
    } else {
        println!(
            "Created Workloom {} at {} on thread {}",
            record.name, record.path, record.thread
        );
    }
    Ok(())
}

fn expected_revision_guard(
    args: &[String],
    option: &str,
) -> Result<Option<Option<String>>, String> {
    let count = args
        .iter()
        .filter(|argument| argument.as_str() == option)
        .count();
    if count > 1 {
        return Err(format!("{option} may be supplied only once"));
    }
    if count == 0 {
        return Ok(None);
    }
    let value = option_value(args, option)
        .filter(|value| !value.starts_with("--"))
        .ok_or_else(|| format!("{option} requires <revision-id|empty>"))?;
    if value == "empty" {
        Ok(Some(None))
    } else if value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(Some(Some(value.to_ascii_lowercase())))
    } else {
        Err(format!(
            "{option} requires a 64-character revision ID or 'empty'"
        ))
    }
}

fn unique_option_value<'a>(args: &'a [String], option: &'a str) -> Result<Option<&'a str>, String> {
    let mut values = option_values(args, option);
    let value = values.next();
    if values.next().is_some() {
        return Err(format!("option '{option}' may be provided only once"));
    }
    Ok(value)
}

fn identity_option(args: &[String], option: &str) -> Result<Option<String>, String> {
    let Some(value) = unique_option_value(args, option)? else {
        return Ok(None);
    };
    if value.len() > 256 || value.trim() != value || value.chars().any(char::is_control) {
        return Err(format!(
            "{option} must be 1-256 bytes without surrounding whitespace or control characters"
        ));
    }
    Ok(Some(value.to_owned()))
}

fn trial_loom_command(cwd: &Path, args: &[String]) -> Result<(), String> {
    let action = args
        .first()
        .map(String::as_str)
        .ok_or("loom trial requires start, list, compare, promote, discard, or prune")?;
    let root = repo(cwd)?;
    recover_repo(&root)?;
    let _trial_loom_lifecycle_lock = if matches!(action, "start" | "promote" | "discard" | "prune")
    {
        Some(acquire_thread_lock(&root, "trial-loom-lifecycle")?)
    } else {
        None
    };
    let _workloom_lifecycle_lock = if matches!(action, "start" | "promote" | "discard" | "prune") {
        Some(acquire_thread_lock(&root, "workloom-lifecycle")?)
    } else {
        None
    };
    match action {
        "start" => {
            let name =
                option_value(args, "--name").ok_or("trial loom start requires --name <name>")?;
            let expected_source_tip = expected_revision_guard(args, "--expect-source-thread-tip")?;
            validate_thread_name(name)?;
            let workloom = format!("trial-loom-{name}");
            validate_thread_name(&workloom)?;
            let source_thread = option_value(args, "--from-thread")
                .map(str::to_owned)
                .unwrap_or(active_thread(&root)?);
            validate_thread_name(&source_thread)?;
            let path_arg = option_value(args, "--path")
                .ok_or("trial loom start requires --path <directory>")?;
            let record_path = root.join("trial-looms").join(format!("{name}.json"));
            if record_path.exists() {
                return Err(format!("trial loom '{name}' already exists"));
            }
            let thread_path = root.join("threads").join(&workloom);
            if thread_path.exists() {
                return Err(format!("trial loom thread '{workloom}' already exists"));
            }
            let source_revision = {
                let _source_lock = acquire_thread_lock(&root, &source_thread)?;
                let revision = revision_for_thread(&root, &source_thread)?;
                if expected_source_tip
                    .as_ref()
                    .is_some_and(|expected| expected != &revision)
                {
                    return Err(format!(
                        "source thread '{source_thread}' revision did not match --expect-source-thread-tip"
                    ));
                }
                revision
            };
            if !root.join("threads").join(&source_thread).is_file() {
                return Err(format!("unknown thread '{source_thread}'"));
            }
            let now = unix_time()?;
            let identity = read_workloom_context(&root)?;
            let destination = new_workloom_destination(cwd, path_arg)?;
            if destination.exists() {
                return Err(format!(
                    "Workloom destination already exists: {}",
                    destination.display()
                ));
            }
            let source_root = fs::canonicalize(root.parent().ok_or("invalid repository path")?)
                .map_err(display)?;
            if destination.starts_with(&source_root) {
                return Err(
                    "Workloom destination must be outside the source repository directory".into(),
                );
            }
            let record = TrialLoomRecord {
                schema_version: 1,
                id: swatch_id("trial-loom", format!("{name}\0{now}").as_bytes()),
                name: name.into(),
                source_thread,
                base_revision: source_revision,
                thread: workloom,
                workloom: format!("trial-loom-{name}"),
                path: destination.display().to_string(),
                base_loom_mark: String::new(),
                discard_loom_mark: None,
                status: "active".into(),
                promoted_into: None,
                task_id: identity.as_ref().and_then(|record| record.task_id.clone()),
                actor_id: identity.as_ref().and_then(|record| record.actor_id.clone()),
                created_at: now,
                updated_at: now,
            };
            let pending = PendingTrialLoom {
                action: "start".into(),
                record,
                target_thread: None,
                target_previous_revision: None,
                source_revision: None,
                stitch_run_ids: Vec::new(),
                ci_cd_candidate_pattern_id: None,
            };
            write_pending_trial_loom(&root, &pending)?;
            crashpoint("trial-loom-start-intent");
            complete_pending_trial_loom(&root, &pending)?;
            let record = read_trial_loom_record(&root, name)?;
            println!("Started trial loom {name} in {}", record.path);
            Ok(())
        }
        "list" => {
            let records = read_trial_loom_records(&root)?;
            if args.iter().any(|arg| arg == "--json") {
                println!(
                    "{}",
                    serde_json::json!({"schema_version":1,"trial_looms":records})
                );
            } else if records.is_empty() {
                println!("No trial looms");
            } else {
                for record in records {
                    println!("{} {} ({})", record.name, record.status, record.path);
                }
            }
            Ok(())
        }
        "compare" => {
            let name = args.get(1).ok_or("trial loom compare requires a name")?;
            let record = read_trial_loom_record(&root, name)?;
            let workloom_root = repo(Path::new(&record.path))?;
            let (current, pending) = capture_loom(&workloom_root)?;
            let base = record
                .base_revision
                .as_deref()
                .map(|id| pattern_for_revision(&root, id))
                .transpose()?
                .unwrap_or_default();
            let paths: BTreeSet<_> = base.keys().chain(current.keys()).cloned().collect();
            let changes: Vec<_> = paths
                .into_iter()
                .filter(|path| base.get(path) != current.get(path))
                .collect();
            if args.iter().any(|arg| arg == "--json") {
                println!(
                    "{}",
                    serde_json::json!({"schema_version":1,"name":record.name,"base_revision":record.base_revision,"thread_revision":revision_for_thread(&root,&record.thread)?,"changes":changes,"pending":pending.entries.keys().chain(pending.removals.iter()).collect::<BTreeSet<_>>()})
                );
            } else if changes.is_empty() {
                println!("Trial loom {} matches its base", record.name);
            } else {
                println!("Trial loom {} changes:", record.name);
                for path in changes {
                    println!("  {path}");
                }
            }
            Ok(())
        }
        "promote" => {
            let name = args.get(1).ok_or("trial loom promote requires a name")?;
            let target = option_value(args, "--into-thread")
                .ok_or("trial loom promote requires --into-thread <thread>")?;
            let expected_target_tip = expected_revision_guard(args, "--expect-target-thread-tip")?;
            validate_thread_name(target)?;
            let mut record = read_trial_loom_record(&root, name)?;
            if record.status != "active" {
                return Err(format!("trial loom '{name}' is {}", record.status));
            }
            if !root.join("threads").join(target).is_file() {
                return Err(format!("unknown target thread '{target}'"));
            }
            if target == record.thread {
                return Err("cannot promote a trial loom into its own thread".into());
            }
            if revision_for_thread(&root, &record.thread)?.is_none() {
                return Err(format!(
                    "trial loom '{name}' has no recorded changes to promote"
                ));
            }
            let workloom_root = repo(Path::new(&record.path))?;
            ensure_clean_loom(&workloom_root)?;
            let source_revision = revision_for_thread(&root, &record.thread)?;
            let target_previous_revision = {
                let _target_lock = acquire_thread_lock(&root, target)?;
                let revision = revision_for_thread(&root, target)?;
                if expected_target_tip
                    .as_ref()
                    .is_some_and(|expected| expected != &revision)
                {
                    return Err(format!(
                        "target thread '{target}' revision did not match --expect-target-thread-tip"
                    ));
                }
                revision
            };
            let trial_revision = source_revision
                .as_deref()
                .ok_or_else(|| format!("trial loom '{name}' has no recorded changes to promote"))?;
            let trial_pattern = pattern_for_revision(&root, trial_revision)?;
            let stitch_run_ids = stitch_checks::run_blocking_checks(
                &root,
                &trial_pattern,
                target_previous_revision.clone(),
                "before-trial-promote",
                target,
                Some(trial_revision),
            )?;
            record.status = "promoted".into();
            record.promoted_into = Some(target.into());
            record.updated_at = unix_time()?;
            let pending = PendingTrialLoom {
                action: "promote".into(),
                record,
                target_thread: Some(target.into()),
                target_previous_revision,
                source_revision,
                stitch_run_ids,
                ci_cd_candidate_pattern_id: stitch_checks::managed_trial_candidate()?,
            };
            write_pending_trial_loom(&root, &pending)?;
            crashpoint("trial-loom-promote-intent");
            complete_pending_trial_loom(&root, &pending)?;
            match revision_for_thread(&root, target).and_then(|revision| {
                let revision = revision
                    .ok_or_else(|| "promoted thread has no published revision".to_owned())?;
                let pattern = pattern_for_revision(&root, &revision)?;
                Ok((revision, pattern))
            }) {
                Ok((revision, pattern)) => stitch_checks::run_advisory_checks(
                    &root,
                    &pattern,
                    &revision,
                    "after-trial-promote",
                ),
                Err(error) => {
                    eprintln!("patchwork: could not prepare after-trial-promote stitches: {error}")
                }
            }
            println!("Promoted trial loom {name} into thread {target}");
            Ok(())
        }
        "discard" => {
            let name = args.get(1).ok_or("trial loom discard requires a name")?;
            let preview = args.iter().any(|argument| argument == "--preview");
            let apply = args.iter().any(|argument| argument == "--apply");
            if preview == apply {
                return Err(
                    "loom trial discard requires exactly one of --preview or --apply".into(),
                );
            }
            let expected = unique_option_value(args, "--expect")?;
            let json = args.iter().any(|argument| argument == "--json");
            if preview {
                if expected.is_some() {
                    return Err("loom trial discard --preview does not accept --expect".into());
                }
                let value = trial_loom_discard_preview_value(&root, name)?;
                if json {
                    println!("{}", value);
                } else {
                    print_trial_loom_discard_preview(&value);
                }
                Ok(())
            } else {
                let expected = expected.ok_or(
                    "loom trial discard --apply requires --expect <fingerprint> from a preview",
                )?;
                discard_trial_loom(&root, name, expected, json)
            }
        }
        "prune" => {
            let name = args.get(1).ok_or("trial loom prune requires a name")?;
            let preview = args.iter().any(|argument| argument == "--preview");
            let apply = args.iter().any(|argument| argument == "--apply");
            if preview == apply {
                return Err("loom trial prune requires exactly one of --preview or --apply".into());
            }
            let expected = unique_option_value(args, "--expect")?;
            let confirm = args
                .iter()
                .any(|argument| argument == "--confirm-permanent");
            let discard_unmarked = args.iter().any(|argument| argument == "--discard-unmarked");
            let json = args.iter().any(|argument| argument == "--json");
            if preview {
                if expected.is_some() || confirm || discard_unmarked {
                    return Err("loom trial prune --preview accepts only --json".into());
                }
                let value = trial_loom_prune_preview_value(&root, name)?;
                if json {
                    println!("{value}");
                } else {
                    print_trial_loom_prune_preview(&value);
                }
                Ok(())
            } else {
                let expected = expected.ok_or(
                    "loom trial prune --apply requires --expect <fingerprint> from a preview",
                )?;
                prune_trial_loom(&root, name, expected, confirm, discard_unmarked, json)
            }
        }
        _ => Err(format!("unknown loom trial action '{action}'")),
    }
}

fn option_value<'a>(args: &'a [String], option: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|pair| pair[0] == option)
        .map(|pair| pair[1].as_str())
}

fn trial_loom_discard_preview_value(root: &Path, name: &str) -> Result<serde_json::Value, String> {
    let record = read_trial_loom_record(root, name)?;
    if record.status != "active" {
        return Err(format!("trial loom '{name}' is {}", record.status));
    }
    let workloom_root = repo(Path::new(&record.path))?;
    let _instance_lock = acquire_workloom_lock(&workloom_root)?;
    trial_loom_discard_preview_value_locked(root, &record, &workloom_root)
}

fn trial_loom_discard_preview_value_locked(
    root: &Path,
    record: &TrialLoomRecord,
    workloom_root: &Path,
) -> Result<serde_json::Value, String> {
    let base_pattern = record
        .base_revision
        .as_deref()
        .map(|id| pattern_for_revision(root, id))
        .transpose()?
        .unwrap_or_default();
    let (current_pattern, _) = capture_workloom_pattern(workloom_root, &base_pattern, false)?;
    let pending = read_pending_changes(workloom_root)?;
    let changed_paths = describe_pattern_changes(&base_pattern, &current_pattern);
    let pending_paths: BTreeSet<_> = pending
        .entries
        .keys()
        .chain(pending.removals.iter())
        .cloned()
        .collect();
    let mut retained_swatches: BTreeSet<String> = current_pattern
        .values()
        .map(|entry| entry.file_id.clone())
        .collect();
    retained_swatches.extend(pending.entries.values().map(|entry| entry.file_id.clone()));
    let changed_swatches: BTreeSet<String> = current_pattern
        .iter()
        .filter(|(path, entry)| base_pattern.get(*path) != Some(*entry))
        .map(|(_, entry)| entry.file_id.clone())
        .collect();
    let mut all_files = BTreeSet::new();
    let workloom_path = Path::new(&record.path);
    collect_files(workloom_path, workloom_path, &mut all_files)?;
    let files_outside_loom_mark: Vec<_> = all_files
        .difference(&current_pattern.keys().cloned().collect())
        .cloned()
        .collect();
    let thread_revision = revision_for_thread(root, &record.thread)?;
    let current_workloom_revision = loom_revision(workloom_root)?;
    let current_pattern_id = pattern_swatch_id(&current_pattern)?;
    let current_pending_id = pending_changes_id(&pending)?;
    let fingerprint_payload = serde_json::to_vec(&serde_json::json!({
        "trial_loom_id": record.id,
        "base_revision": record.base_revision,
        "base_loom_mark": record.base_loom_mark,
        "thread_revision": thread_revision,
        "workloom_revision": current_workloom_revision,
        "pattern_id": current_pattern_id,
        "pending_changes_id": current_pending_id,
        "files_outside_loom_mark": files_outside_loom_mark,
    }))
    .map_err(display)?;
    let fingerprint = swatch_id("trial-loom-discard-preview", &fingerprint_payload);
    Ok(serde_json::json!({
        "schema_version": 1,
        "trial_loom": record.name,
        "trial_loom_id": record.id,
        "status": record.status,
        "path": record.path,
        "base_revision": record.base_revision,
        "thread_revision": thread_revision,
        "workloom_revision": current_workloom_revision,
        "base_loom_mark": record.base_loom_mark,
        "changed_paths": changed_paths,
        "pending_change_paths": pending_paths,
        "files_outside_loom_mark": files_outside_loom_mark,
        "changed_file_swatches": changed_swatches,
        "loom_mark_file_swatches": retained_swatches,
        "final_loom_mark_on_apply": true,
        "workloom_retained": true,
        "fingerprint": fingerprint,
        "ready": true,
    }))
}

fn print_trial_loom_discard_preview(preview: &serde_json::Value) {
    println!("Discard preview for trial loom {}:", preview["trial_loom"]);
    for (label, key) in [
        ("changed paths", "changed_paths"),
        ("pending paths", "pending_change_paths"),
        (
            "files outside the final loom mark",
            "files_outside_loom_mark",
        ),
        ("changed file swatches", "changed_file_swatches"),
    ] {
        let items = preview[key].as_array().cloned().unwrap_or_default();
        if items.is_empty() {
            println!("  {label}: none");
        } else {
            let values = items
                .iter()
                .map(|item| {
                    item.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| item["path"].as_str().unwrap_or("").to_owned())
                })
                .collect::<Vec<_>>();
            println!("  {label}: {}", values.join(", "));
        }
    }
    println!("  base loom mark: {}", preview["base_loom_mark"]);
    println!(
        "  distinct file swatches retained by final loom mark: {}",
        preview["loom_mark_file_swatches"]
            .as_array()
            .map(Vec::len)
            .unwrap_or_default()
    );
    println!("  apply creates a final loom mark and retains the Workloom");
    println!("  fingerprint: {}", preview["fingerprint"]);
}

fn discard_trial_loom(root: &Path, name: &str, expected: &str, json: bool) -> Result<(), String> {
    let mut record = read_trial_loom_record(root, name)?;
    if record.status != "active" {
        return Err(format!("trial loom '{name}' is {}", record.status));
    }
    let workloom_root = repo(Path::new(&record.path))?;
    let _instance_lock = acquire_workloom_lock(&workloom_root)?;
    let preview = trial_loom_discard_preview_value_locked(root, &record, &workloom_root)?;
    let fingerprint = preview["fingerprint"]
        .as_str()
        .ok_or("trial loom discard preview has no fingerprint")?;
    if expected != fingerprint {
        return Err(
            "trial loom changed since discard preview; run loom trial discard --preview again"
                .into(),
        );
    }
    record.status = "discarded".into();
    record.updated_at = unix_time()?;
    let pending = PendingTrialLoom {
        action: "discard".into(),
        record,
        target_thread: None,
        target_previous_revision: None,
        source_revision: None,
        stitch_run_ids: Vec::new(),
        ci_cd_candidate_pattern_id: None,
    };
    write_pending_trial_loom(root, &pending)?;
    crashpoint("trial-loom-discard-intent");
    complete_pending_trial_loom_with_workloom_lock(root, &pending)?;
    let loom_mark = read_trial_loom_mark(root, name, "pre-discard")?
        .ok_or_else(|| format!("missing recovery loom mark for trial loom '{name}'"))?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "schema_version": 1,
                "trial_loom": name,
                "status": "discarded",
                "loom_mark": loom_mark.id,
                "path": pending.record.path,
                "workloom_retained": true,
                "fingerprint": fingerprint,
            })
        );
    } else {
        println!(
            "Discarded trial loom {name}; retained loom mark {} and Workloom {}",
            loom_mark.id, pending.record.path
        );
    }
    Ok(())
}

fn trial_loom_prune_preview_value(root: &Path, name: &str) -> Result<serde_json::Value, String> {
    let record = read_trial_loom_record(root, name)?;
    if record.status != "discarded" {
        return Err(format!(
            "trial loom '{name}' must be discarded before pruning"
        ));
    }
    let workloom_root = repo(Path::new(&record.path))?;
    let _instance_lock = acquire_workloom_lock(&workloom_root)?;
    trial_loom_prune_preview_value_locked(root, &record)
}

fn trial_loom_prune_preview_value_locked(
    root: &Path,
    record: &TrialLoomRecord,
) -> Result<serde_json::Value, String> {
    let loom_mark = read_trial_loom_mark(root, &record.name, "pre-discard")?.ok_or_else(|| {
        format!(
            "trial loom '{}' has no discard recovery loom mark",
            record.name
        )
    })?;
    if loom_mark.thread != record.thread {
        return Err(format!(
            "trial loom '{}' recovery loom mark points to an unexpected thread",
            record.name
        ));
    }
    let workloom_record = read_workloom_record(root, &record.workloom)?;
    if workloom_record.path != record.path || workloom_record.pruned {
        return Err(format!(
            "trial loom '{}' Workloom record does not match its path",
            record.name
        ));
    }
    validate_workloom_directory(Path::new(&record.path), &workloom_record.id)?;
    let (content_fingerprint, current_pattern, current_pending) =
        workloom_fingerprint(Path::new(&record.path))?;
    let changed_paths: Vec<_> = current_pattern
        .keys()
        .chain(loom_mark.pattern.keys())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|path| current_pattern.get(path) != loom_mark.pattern.get(path))
        .collect();
    let pending_changed = current_pending != loom_mark.pending_changes;
    let mut files = BTreeSet::new();
    collect_files(Path::new(&record.path), Path::new(&record.path), &mut files)?;
    let files_outside_loom_mark: Vec<_> = files
        .difference(&loom_mark.pattern.keys().cloned().collect())
        .cloned()
        .collect();
    let eligible_at = record
        .updated_at
        .saturating_add(TRIAL_LOOM_RETENTION_SECONDS);
    let now = unix_time()?;
    let retention_elapsed = now >= eligible_at;
    let fingerprint_payload = serde_json::to_vec(&serde_json::json!({
        "trial_loom_id": record.id,
        "discarded_at": record.updated_at,
        "loom_mark": loom_mark.id,
        "content_fingerprint": content_fingerprint,
        "changed_paths": changed_paths,
        "pending_changed": pending_changed,
        "files_outside_loom_mark": files_outside_loom_mark,
    }))
    .map_err(display)?;
    let fingerprint = swatch_id("trial-loom-prune-preview", &fingerprint_payload);
    Ok(serde_json::json!({
        "schema_version": 1,
        "trial_loom": record.name,
        "trial_loom_id": record.id,
        "path": record.path,
        "status": record.status,
        "discarded_at": record.updated_at,
        "retention_days": 30,
        "eligible_at": eligible_at,
        "retention_elapsed": retention_elapsed,
        "loom_mark": loom_mark.id,
        "unmarked_paths": changed_paths,
        "pending_changes_differ": pending_changed,
        "files_outside_loom_mark": files_outside_loom_mark,
        "thread_history_retained": true,
        "loom_mark_retained": true,
        "fingerprint": fingerprint,
        "ready": retention_elapsed && changed_paths.is_empty() && !pending_changed,
        "ready_with_explicit_discard": retention_elapsed,
    }))
}

fn print_trial_loom_prune_preview(preview: &serde_json::Value) {
    println!("Prune preview for trial loom {}:", preview["trial_loom"]);
    println!("  retention elapsed: {}", preview["retention_elapsed"]);
    println!("  recovery loom mark: {}", preview["loom_mark"]);
    println!(
        "  unmarked paths: {}",
        preview["unmarked_paths"]
            .as_array()
            .map(Vec::len)
            .unwrap_or_default()
    );
    println!(
        "  pending changes differ: {}",
        preview["pending_changes_differ"]
    );
    println!(
        "  files outside loom mark: {}",
        preview["files_outside_loom_mark"]
            .as_array()
            .map(Vec::len)
            .unwrap_or_default()
    );
    println!("  thread history and loom mark are retained");
    println!("  preview fingerprint: {}", preview["fingerprint"]);
}

fn trial_loom_purge_path(record: &TrialLoomRecord) -> Result<String, String> {
    let parent = Path::new(&record.path)
        .parent()
        .ok_or("trial loom Workloom path has no parent directory")?;
    Ok(parent
        .join(".patchwork-trial-loom-purge")
        .join(&record.id)
        .display()
        .to_string())
}

fn prune_trial_loom(
    root: &Path,
    name: &str,
    expected: &str,
    confirm_permanent: bool,
    discard_unmarked: bool,
    json: bool,
) -> Result<(), String> {
    let mut record = read_trial_loom_record(root, name)?;
    if record.status != "discarded" {
        return Err(format!(
            "trial loom '{name}' must be discarded before pruning"
        ));
    }
    if !confirm_permanent {
        return Err("permanent trial loom pruning requires --confirm-permanent".into());
    }
    let workloom_root = repo(Path::new(&record.path))?;
    let instance_lock = acquire_workloom_lock(&workloom_root)?;
    let preview = trial_loom_prune_preview_value_locked(root, &record)?;
    if preview["fingerprint"].as_str() != Some(expected) {
        return Err(
            "trial loom changed since preview; run loom trial prune --preview again".into(),
        );
    }
    if preview["retention_elapsed"] != true {
        return Err(format!(
            "trial loom retention ends at {}; pruning is not yet eligible",
            preview["eligible_at"]
        ));
    }
    let unmarked = preview["unmarked_paths"]
        .as_array()
        .is_some_and(|paths| !paths.is_empty())
        || preview["pending_changes_differ"] == true;
    if unmarked && !discard_unmarked {
        return Err("prune would discard state not represented by the recovery loom mark; review --preview and pass --discard-unmarked to proceed".into());
    }
    let purge_path = trial_loom_purge_path(&record)?;
    if Path::new(&purge_path).exists() {
        return Err(format!(
            "trial loom prune recovery path already exists: {purge_path}"
        ));
    }
    let fingerprint = expected.to_owned();
    record.discard_loom_mark = Some(
        preview["loom_mark"]
            .as_str()
            .ok_or("trial loom prune preview has no recovery loom mark")?
            .to_owned(),
    );
    let timestamp = unix_time()?;
    let pending = PendingTrialLoomPrune {
        record: record.clone(),
        purge_path,
        expected_fingerprint: fingerprint.clone(),
        discard_unmarked,
        timestamp,
    };
    record.status = "pruned".into();
    drop(instance_lock);
    atomic_write_with_io_fault(
        &root.join("pending-trial-loom-prune.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
        "trial-loom-prune-intent",
    )?;
    crashpoint("trial-loom-prune-intent");
    complete_pending_trial_loom_prune(root, &pending)?;
    if json {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"trial_loom":name,"status":"pruned","loom_mark":preview["loom_mark"],"thread_history_retained":true,"fingerprint":fingerprint})
        );
    } else {
        println!(
            "Permanently pruned trial loom {name}; thread history and recovery loom mark remain"
        );
    }
    Ok(())
}

fn complete_pending_trial_loom_prune(
    root: &Path,
    pending: &PendingTrialLoomPrune,
) -> Result<(), String> {
    let record = &pending.record;
    let workloom_path = PathBuf::from(&record.path);
    let purge_path = PathBuf::from(&pending.purge_path);
    if record.status != "discarded" || pending.purge_path != trial_loom_purge_path(record)? {
        return Err("trial loom prune journal does not match the discarded loom identity".into());
    }
    let workloom_record = read_workloom_record(root, &record.workloom)?;
    if workloom_record.path != record.path {
        return Err("trial loom Workloom record does not match its path".into());
    }
    let _instance_lock = acquire_thread_lock(root, &format!("workloom-{}", workloom_record.id))?;
    if workloom_path.exists() && !purge_path.exists() {
        if workloom_record.pruned {
            return Err("trial loom Workloom record does not match its path".into());
        }
        validate_workloom_directory(&workloom_path, &workloom_record.id)?;
        let preview = trial_loom_prune_preview_value_locked(root, record)?;
        if preview["fingerprint"].as_str() != Some(pending.expected_fingerprint.as_str()) {
            return Err("trial loom changed after prune preview; files were left intact. Run loom trial prune --preview again".into());
        }
        if preview["retention_elapsed"] != true {
            return Err(
                "trial loom prune recovery stopped because its retention window has not elapsed"
                    .into(),
            );
        }
        let has_unmarked = preview["unmarked_paths"]
            .as_array()
            .is_some_and(|paths| !paths.is_empty())
            || preview["pending_changes_differ"] == true;
        if has_unmarked && !pending.discard_unmarked {
            return Err(
                "trial loom prune recovery stopped because unmarked state was not acknowledged"
                    .into(),
            );
        }
        if let Some(parent) = purge_path.parent() {
            match fs::symlink_metadata(parent) {
                Ok(metadata) if !metadata.is_dir() || metadata.file_type().is_symlink() => {
                    return Err(format!(
                        "trial loom purge location is not a regular directory: {}",
                        parent.display()
                    ));
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    fs::create_dir_all(parent).map_err(display)?
                }
                Err(error) => return Err(display(error)),
            }
        }
        fs::rename(&workloom_path, &purge_path).map_err(display)?;
        crashpoint("trial-loom-prune-move");
    } else if workloom_path.exists() && purge_path.exists() {
        return Err("trial loom prune recovery found both the Workloom and purge directory".into());
    }
    if purge_path.exists() {
        if let Some(parent) = purge_path.parent() {
            let parent_metadata = fs::symlink_metadata(parent).map_err(display)?;
            if !parent_metadata.is_dir() || parent_metadata.file_type().is_symlink() {
                return Err("trial loom purge parent is not a regular directory".into());
            }
        }
        let metadata = fs::symlink_metadata(&purge_path).map_err(display)?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err("trial loom purge path is not a regular directory".into());
        }
        let retained_identity = purge_path.join(".patchwork/workloom.json");
        if retained_identity.exists() {
            validate_workloom_directory(&purge_path, &workloom_record.id)?;
        }
        fs::remove_dir_all(&purge_path).map_err(display)?;
        crashpoint("trial-loom-prune-delete");
    }
    let mut tombstone = record.clone();
    tombstone.status = "pruned".into();
    tombstone.updated_at = pending.timestamp;
    write_trial_loom_record(root, &tombstone)?;
    crashpoint("trial-loom-prune-record");
    let mut workloom_record = read_workloom_record(root, &record.workloom)?;
    if workloom_record.path != record.path {
        return Err("trial loom Workloom record changed during pruning".into());
    }
    workloom_record.pruned = true;
    workloom_record.pruned_at = Some(pending.timestamp);
    workloom_record.archive_loom_mark = Some(
        tombstone
            .discard_loom_mark
            .clone()
            .ok_or("discarded trial loom has no recovery loom mark")?,
    );
    write_workloom_record(root, &workloom_record)?;
    crashpoint("trial-loom-prune-workloom-record");
    record_trial_loom_event(root, "trial-loom-prune", &tombstone)?;
    crashpoint("trial-loom-prune-event");
    let journal = root.join("pending-trial-loom-prune.json");
    if journal.exists() {
        fs::remove_file(journal).map_err(display)?;
    }
    crashpoint("trial-loom-prune-cleanup");
    Ok(())
}

fn option_values<'a>(args: &'a [String], option: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    args.windows(2)
        .filter(move |pair| pair[0] == option)
        .map(|pair| pair[1].as_str())
}

fn unix_time() -> Result<u64, String> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(display)?
        .as_secs())
}

fn capture_revision_credit(timestamp: u64) -> Result<RevisionCredit, String> {
    fn configured(name: &str) -> Option<String> {
        std::env::var(name).ok().and_then(|value| {
            let value = value.trim();
            (!value.is_empty() && !value.chars().any(char::is_control)).then(|| value.to_owned())
        })
    }

    let author_name = configured("PATCHWORK_AUTHOR_NAME")
        .or_else(|| configured("USER"))
        .or_else(|| configured("USERNAME"))
        .unwrap_or_else(|| "Patchwork".into());
    let author_email = configured("PATCHWORK_AUTHOR_EMAIL")
        .unwrap_or_else(|| format!("{}@localhost", author_name.replace(' ', ".")));
    let committer_name =
        configured("PATCHWORK_COMMITTER_NAME").unwrap_or_else(|| author_name.clone());
    let committer_email =
        configured("PATCHWORK_COMMITTER_EMAIL").unwrap_or_else(|| author_email.clone());
    let date = format!("@{timestamp} +0000");
    let author_date = configured("PATCHWORK_AUTHOR_DATE").unwrap_or_else(|| date.clone());
    let committer_date = configured("PATCHWORK_COMMITTER_DATE").unwrap_or_else(|| date.clone());
    let credit = RevisionCredit {
        author_name,
        author_email,
        author_date,
        committer_name,
        committer_email,
        committer_date,
        actor_id: workloom::identity_actor().or_else(|| configured("PATCHWORK_ACTOR_ID")),
        run_id: configured("PATCHWORK_RUN_ID"),
    };
    validate_revision_credit(&credit)?;
    Ok(credit)
}

fn validate_revision_credit(credit: &RevisionCredit) -> Result<(), String> {
    fn valid_date(value: &str) -> bool {
        let Some((timestamp, timezone)) = value
            .strip_prefix('@')
            .and_then(|value| value.rsplit_once(' '))
        else {
            return false;
        };
        if timestamp.parse::<i64>().is_err() || timezone.len() != 5 {
            return false;
        }
        let bytes = timezone.as_bytes();
        if !matches!(bytes[0], b'+' | b'-') || !bytes[1..].iter().all(u8::is_ascii_digit) {
            return false;
        }
        let hours = (bytes[1] - b'0') * 10 + bytes[2] - b'0';
        let minutes = (bytes[3] - b'0') * 10 + bytes[4] - b'0';
        hours < 24 && minutes < 60
    }
    for (label, value) in [
        ("author name", credit.author_name.as_str()),
        ("author email", credit.author_email.as_str()),
        ("committer name", credit.committer_name.as_str()),
        ("committer email", credit.committer_email.as_str()),
    ] {
        if value.trim().is_empty() || value.chars().any(char::is_control) {
            return Err(format!("revision credit has an invalid {label}"));
        }
    }
    if !valid_date(&credit.author_date) || !valid_date(&credit.committer_date) {
        return Err("revision credit dates must use @unix-seconds ±HHMM".into());
    }
    for (label, value) in [("actor ID", &credit.actor_id), ("run ID", &credit.run_id)] {
        if value
            .as_ref()
            .is_some_and(|value| value.trim().is_empty() || value.chars().any(char::is_control))
        {
            return Err(format!("revision credit has an invalid {label}"));
        }
    }
    Ok(())
}

fn new_workloom_destination(cwd: &Path, path: &str) -> Result<PathBuf, String> {
    let requested = Path::new(path);
    let requested = if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        cwd.join(requested)
    };
    let name = requested
        .file_name()
        .ok_or("workloom path must name a new directory")?;
    let parent = requested
        .parent()
        .ok_or("workloom path has no parent directory")?;
    fs::create_dir_all(parent).map_err(display)?;
    Ok(fs::canonicalize(parent).map_err(display)?.join(name))
}

fn workloom_control_root(root: &Path) -> Result<PathBuf, String> {
    let registry = fs::canonicalize(root.join("worklooms")).map_err(display)?;
    let control = registry.parent().ok_or("invalid Workloom registry path")?;
    if !control.join("format.json").is_file() {
        return Err("could not locate the Patchwork control store for this Workloom".into());
    }
    Ok(control.to_path_buf())
}

fn read_workloom_context(root: &Path) -> Result<Option<WorkloomRecord>, String> {
    match fs::read(root.join("workloom.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(display),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(display(error)),
    }
}

fn add_workloom_identity(root: &Path, event: &mut serde_json::Value) -> Result<(), String> {
    let record = read_workloom_context(root)?;
    event["workloom"] = serde_json::json!(record.as_ref().map(|record| record.name.clone()));
    event["workloom_id"] = serde_json::json!(record.as_ref().map(|record| record.id.clone()));
    event["task_id"] = serde_json::json!(record.as_ref().and_then(|record| record.task_id.clone()));
    event["actor_id"] = serde_json::json!(workloom::identity_actor()
        .or_else(|| env::var("PATCHWORK_AGENT_ACTOR_ID").ok())
        .or_else(|| record.as_ref().and_then(|record| record.actor_id.clone())));
    if let Some(grant_id) =
        workloom::identity_grant().or_else(|| env::var("PATCHWORK_AGENT_CAPABILITY_ID").ok())
    {
        event["capability_grant_id"] = serde_json::json!(grant_id);
    }
    Ok(())
}

fn enforce_agent_path_scope(path: &str) -> Result<(), String> {
    let prefixes: Vec<String> = if let Some(prefixes) = workloom::identity_prefixes() {
        prefixes
    } else if let Ok(encoded) = env::var("PATCHWORK_AGENT_PATH_PREFIXES") {
        serde_json::from_str(&encoded)
            .map_err(|_| "agent path capability context is invalid".to_owned())?
    } else {
        return Ok(());
    };
    validate_repo_path(path)?;
    if prefixes
        .iter()
        .any(|prefix| path == prefix || path.starts_with(&format!("{prefix}/")))
    {
        Ok(())
    } else {
        Err(format!("agent capability does not allow path '{path}'"))
    }
}

fn canonical_seam_event_bytes(event: &serde_json::Value) -> Result<Vec<u8>, String> {
    let mut event = event.clone();
    rename_json_field(&mut event, "operation", "seam_kind");
    rename_json_field(&mut event, "undo_of", "undo_of_seam_id");
    if event.get("schema_version").is_some() {
        event["schema_version"] = serde_json::json!(2);
    }
    serde_json::to_vec(&event).map_err(display)
}

fn seam_event_id(event: &serde_json::Value) -> Result<String, String> {
    Ok(swatch_id("seam", &canonical_seam_event_bytes(event)?))
}

fn write_seam_event(root: &Path, event: &serde_json::Value) -> Result<String, String> {
    let bytes = canonical_seam_event_bytes(event)?;
    let id = swatch_id("seam", &bytes);
    atomic_write(&seams_path(root).join(format!("{id}.json")), &bytes)?;
    Ok(id)
}

fn write_seam_event_with_io_fault(
    root: &Path,
    event: &serde_json::Value,
    fault_point: &str,
) -> Result<String, String> {
    let bytes = canonical_seam_event_bytes(event)?;
    let id = swatch_id("seam", &bytes);
    atomic_write_with_io_fault(
        &seams_path(root).join(format!("{id}.json")),
        &bytes,
        fault_point,
    )?;
    Ok(id)
}

fn normalize_seam_event(mut event: serde_json::Value) -> serde_json::Value {
    rename_json_field(&mut event, "seam_kind", "operation");
    rename_json_field(&mut event, "undo_of_seam_id", "undo_of");
    event
}

fn read_seam_event(path: &Path) -> Result<serde_json::Value, String> {
    let bytes = fs::read(path).map_err(display)?;
    let event = serde_json::from_slice(&bytes).map_err(display)?;
    Ok(normalize_seam_event(event))
}

fn read_workloom_record(root: &Path, name: &str) -> Result<WorkloomRecord, String> {
    validate_thread_name(name)?;
    serde_json::from_slice(
        &fs::read(root.join("worklooms").join(format!("{name}.json"))).map_err(display)?,
    )
    .map_err(display)
}

fn write_workloom_record(root: &Path, record: &WorkloomRecord) -> Result<(), String> {
    atomic_write(
        &root.join("worklooms").join(format!("{}.json", record.name)),
        &serde_json::to_vec_pretty(record).map_err(display)?,
    )
}

fn preview_workloom_archive(root: &Path, name: &str, json: bool) -> Result<(), String> {
    let record = read_workloom_record(root, name)?;
    if record.pruned {
        return Err(format!("Workloom '{name}' has been pruned"));
    }
    if record.archived {
        return Err(format!("Workloom '{name}' is already archived"));
    }
    let workloom_root = repo(Path::new(&record.path))?;
    let _instance_lock = acquire_workloom_lock(&workloom_root)?;
    let base = thread_pattern(&workloom_root)?;
    let (current, _) = capture_workloom_pattern(&workloom_root, &base, false)?;
    let changed: Vec<_> = base
        .keys()
        .chain(current.keys())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|path| base.get(path) != current.get(path))
        .collect();
    let pending = read_pending_changes(&workloom_root)?;
    let pending_paths: BTreeSet<_> = pending
        .entries
        .keys()
        .chain(pending.removals.iter())
        .cloned()
        .collect();
    let mut all_files = BTreeSet::new();
    collect_files(
        Path::new(&record.path),
        Path::new(&record.path),
        &mut all_files,
    )?;
    let excluded_files: Vec<_> = all_files
        .difference(&current.keys().cloned().collect())
        .cloned()
        .collect();
    let archive_path = archive_path_for(&record)?;
    let archive_path_exists = path_entry_exists(Path::new(&archive_path))?;
    let fingerprint = workloom_lifecycle_preview_fingerprint(
        "archive",
        &record,
        Path::new(&record.path),
        Path::new(&archive_path),
    )?;
    let preview = serde_json::json!({
        "schema_version": 1,
        "workloom": &record.name,
        "workloom_id": &record.id,
        "path": &record.path,
        "archive_path": archive_path,
        "thread": record.thread,
        "changed_paths": changed,
        "pending_change_paths": pending_paths,
        "files_outside_loom_mark": excluded_files,
        "directory_retained": true,
        "fingerprint": fingerprint,
        "ready": !archive_path_exists,
    });
    if json {
        println!("{}", preview);
    } else {
        println!("Archive preview for Workloom {}:", record.name);
        println!("  current path: {}", record.path);
        println!("  archive path: {archive_path}");
        println!("  changed paths: {}", changed.len());
        println!("  pending change paths: {}", pending_paths.len());
        println!(
            "  files not captured by the loom mark: {}",
            excluded_files.len()
        );
        println!("  files remain recoverable in the archived directory");
    }
    Ok(())
}

fn path_entry_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(display(error)),
    }
}

fn workloom_fingerprint(path: &Path) -> Result<(String, Pattern, PendingChanges), String> {
    let workloom_root = repo(path)?;
    let mut paths = BTreeSet::new();
    collect_files(path, path, &mut paths)?;
    let mut pattern = Pattern::new();
    for relative in paths {
        let full = path.join(&relative);
        if let Some((bytes, kind, executable)) = read_loom_entry(&full)? {
            pattern.insert(
                relative,
                Entry {
                    file_id: swatch_id(&kind, &bytes),
                    kind,
                    executable,
                },
            );
        }
    }
    let pending = read_pending_changes(&workloom_root)?;
    let active = active_thread(&workloom_root)?;
    let revision = loom_revision(&workloom_root)?;
    let bytes = serde_json::to_vec(&serde_json::json!({
        "pattern": &pattern,
        "pending": &pending,
        "active_thread": active,
        "revision": revision,
    }))
    .map_err(display)?;
    Ok((
        swatch_id("workloom-state", &bytes),
        pattern,
        read_pending_changes(&workloom_root)?,
    ))
}

fn workloom_lifecycle_preview_fingerprint(
    action: &str,
    record: &WorkloomRecord,
    source: &Path,
    destination: &Path,
) -> Result<String, String> {
    let (state_fingerprint, _, _) = workloom_fingerprint(source)?;
    let bytes = serde_json::to_vec(&serde_json::json!({
        "action": action,
        "workloom_id": record.id,
        "path": record.path,
        "archive_path": archive_path_for(record)?,
        "lifecycle_seam_id": record.last_workloom_lifecycle_seam_id,
        "archived": record.archived,
        "archive_loom_mark": record.archive_loom_mark,
        "archived_at": record.archived_at,
        "source_state_fingerprint": state_fingerprint,
        "source_exists": path_entry_exists(source)?,
        "destination_exists": path_entry_exists(destination)?,
    }))
    .map_err(display)?;
    Ok(swatch_id("workloom-lifecycle-preview", &bytes))
}

fn prune_workloom(
    root: &Path,
    name: &str,
    preview: bool,
    json: bool,
    confirm_permanent: bool,
    discard_unmarked: bool,
    expected_fingerprint: Option<&str>,
) -> Result<(), String> {
    let record = read_workloom_record(root, name)?;
    if record.pruned {
        return Err(format!("Workloom '{name}' has already been pruned"));
    }
    if !record.archived {
        return Err(format!(
            "Workloom '{name}' must be archived before it can be pruned"
        ));
    }
    let archived_at = record
        .archived_at
        .ok_or("archived Workloom has no archive timestamp")?;
    let archive_path = record
        .archive_path
        .clone()
        .ok_or("archived Workloom has no archive path")?;
    if archive_path != archive_path_for(&record)? {
        return Err("archived Workloom path does not match its identity".into());
    }
    let loom_mark_id = record
        .archive_loom_mark
        .clone()
        .ok_or("archived Workloom has no recovery loom mark")?;
    let loom_mark = read_loom_mark(root, &loom_mark_id)?;
    let archive_root = Path::new(&archive_path);
    validate_workloom_directory(archive_root, &record.id)?;
    let _instance_lock = acquire_thread_lock(root, &format!("workloom-{}", record.id))?;
    let (fingerprint, current_pattern, current_pending) = workloom_fingerprint(archive_root)?;
    let changed_paths: Vec<_> = current_pattern
        .keys()
        .chain(loom_mark.pattern.keys())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|path| current_pattern.get(path) != loom_mark.pattern.get(path))
        .collect();
    let pending_changed = current_pending != loom_mark.pending_changes;
    let unmarked: Vec<_> = changed_paths.clone();
    let eligible_at = archived_at.saturating_add(WORKLOOM_RETENTION_SECONDS);
    let now = unix_time()?;
    let retention_elapsed = now >= eligible_at;
    let expected = fingerprint.clone();
    if preview {
        let value = serde_json::json!({
            "schema_version": 1, "workloom": record.name, "workloom_id": record.id,
            "archive_path": archive_path, "loom_mark": loom_mark_id,
            "archived_at": archived_at, "retention_days": 30, "eligible_at": eligible_at,
            "retention_elapsed": retention_elapsed, "unmarked_paths": unmarked,
            "pending_changes_differ": pending_changed, "fingerprint": fingerprint,
            "requires_discard_unmarked": !changed_paths.is_empty() || pending_changed,
            "ready": retention_elapsed && changed_paths.is_empty() && !pending_changed,
            "ready_with_explicit_discard": retention_elapsed,
        });
        if json {
            println!("{}", value);
        } else {
            println!("Prune preview for Workloom {}:", record.name);
            println!("  retention elapsed: {retention_elapsed}");
            println!("  loom mark: {loom_mark_id}");
            println!("  unmarked paths: {}", changed_paths.len());
            println!("  pending changes differ: {pending_changed}");
            println!("  preview fingerprint: {fingerprint}");
            println!(
                "  ready without discarding unmarked state: {}",
                retention_elapsed && changed_paths.is_empty() && !pending_changed
            );
            println!("  ready with explicit discard acknowledgement: {retention_elapsed}");
        }
        return Ok(());
    }
    if !confirm_permanent {
        return Err("permanent pruning requires --confirm-permanent".into());
    }
    if !retention_elapsed {
        return Err(format!(
            "Workloom retention ends at {eligible_at}; pruning is not yet eligible"
        ));
    }
    if (!changed_paths.is_empty() || pending_changed) && !discard_unmarked {
        return Err("prune would discard state not represented by the archive loom mark; review --preview and pass --discard-unmarked to proceed".into());
    }
    // The fingerprint is supplied explicitly so a preview is tied to the exact archived state.
    let expected_arg = expected_fingerprint
        .ok_or("pruning requires the preview fingerprint via --expect <fingerprint>")?;
    if expected_arg != expected {
        return Err("Workloom changed since preview; run loom prune --preview again".into());
    }
    let purge_path = purge_path_for(&record)?;
    if Path::new(&purge_path).exists() {
        return Err(format!(
            "Workloom prune recovery path already exists: {purge_path}"
        ));
    }
    let pending = PendingWorkloomLifecycle {
        action: "prune".into(),
        record,
        archive_path,
        loom_mark: Some(loom_mark_id.clone()),
        purge_path: Some(purge_path),
        expected_fingerprint: Some(expected),
        discard_unmarked,
        undo_of_seam_id: None,
        timestamp: now,
    };
    drop(_instance_lock);
    atomic_write_with_io_fault(
        &root.join("pending-workloom-lifecycle.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
        "workloom-prune-intent",
    )?;
    crashpoint("workloom-prune-intent");
    complete_pending_workloom_lifecycle(root, &pending)?;
    println!(
        "Permanently pruned Workloom {name}; recovery loom mark {loom_mark_id} remains available"
    );
    Ok(())
}

fn purge_path_for(record: &WorkloomRecord) -> Result<String, String> {
    let parent = Path::new(&record.path)
        .parent()
        .ok_or("Workloom path has no parent directory")?;
    Ok(parent
        .join(".patchwork-loom-purge")
        .join(&record.id)
        .display()
        .to_string())
}

fn archive_path_for(record: &WorkloomRecord) -> Result<String, String> {
    let path = Path::new(&record.path);
    let parent = path
        .parent()
        .ok_or("Workloom path has no parent directory")?;
    let archive_parent = parent.join(".patchwork-loom-archive");
    if let Ok(metadata) = fs::symlink_metadata(&archive_parent) {
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(format!(
                "Workloom archive location is not a regular directory: {}",
                archive_parent.display()
            ));
        }
    }
    Ok(archive_parent.join(&record.id).display().to_string())
}

fn archive_workloom(root: &Path, name: &str, expected_fingerprint: &str) -> Result<(), String> {
    let record = read_workloom_record(root, name)?;
    if record.pruned {
        return Err(format!("Workloom '{name}' has been pruned"));
    }
    if record.archived {
        return Err(format!("Workloom '{name}' is already archived"));
    }
    validate_workloom_directory(Path::new(&record.path), &record.id)?;
    let archive_path = archive_path_for(&record)?;
    if path_entry_exists(Path::new(&archive_path))? {
        return Err(format!(
            "Workloom archive destination already exists: {archive_path}"
        ));
    }
    let workloom_root = repo(Path::new(&record.path))?;
    let instance_lock = acquire_workloom_lock(&workloom_root)?;
    let current_fingerprint = workloom_lifecycle_preview_fingerprint(
        "archive",
        &record,
        Path::new(&record.path),
        Path::new(&archive_path),
    )?;
    if current_fingerprint != expected_fingerprint {
        return Err("Workloom changed since preview; run loom archive --preview again".into());
    }
    let pending = PendingWorkloomLifecycle {
        action: "archive".into(),
        record,
        archive_path,
        loom_mark: None,
        purge_path: None,
        expected_fingerprint: Some(expected_fingerprint.into()),
        discard_unmarked: false,
        undo_of_seam_id: None,
        timestamp: unix_time()?,
    };
    atomic_write(
        &root.join("pending-workloom-lifecycle.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
    )?;
    drop(instance_lock);
    crashpoint("workloom-archive-intent");
    complete_pending_workloom_lifecycle(root, &pending)?;
    println!("Archived Workloom {name}; its files and loom mark remain recoverable");
    Ok(())
}

fn restore_archived_workloom(
    root: &Path,
    name: &str,
    preview: bool,
    json: bool,
    expected_fingerprint: Option<&str>,
) -> Result<(), String> {
    let record = read_workloom_record(root, name)?;
    if record.pruned {
        return Err(format!(
            "Workloom '{name}' was pruned; restore its loom mark into a new Workloom"
        ));
    }
    if !record.archived {
        return Err(format!("Workloom '{name}' is not archived"));
    }
    let archive_path = record
        .archive_path
        .as_deref()
        .ok_or("archived Workloom has no archive path")?
        .to_owned();
    if archive_path != archive_path_for(&record)? {
        return Err("archived Workloom path does not match its identity".into());
    }
    let loom_mark = record
        .archive_loom_mark
        .as_deref()
        .ok_or("archived Workloom has no recovery loom mark")?;
    read_loom_mark(root, loom_mark)?;
    let destination_exists = path_entry_exists(Path::new(&record.path))?;
    if preview {
        let archived_root = repo(Path::new(&archive_path))?;
        let _instance_lock = acquire_workloom_lock(&archived_root)?;
        validate_workloom_directory(Path::new(&archive_path), &record.id)?;
        let fingerprint = workloom_lifecycle_preview_fingerprint(
            "restore",
            &record,
            Path::new(&archive_path),
            Path::new(&record.path),
        )?;
        let value = serde_json::json!({
            "schema_version": 1,
            "workloom": record.name,
            "workloom_id": record.id,
            "path": record.path,
            "archive_path": archive_path,
            "destination_available": !destination_exists,
            "loom_mark": record.archive_loom_mark,
            "fingerprint": fingerprint,
            "ready": !destination_exists && Path::new(&archive_path).exists(),
        });
        if json {
            println!("{}", value);
        } else {
            println!("Restore preview for Workloom {}:", record.name);
            println!("  archived path: {archive_path}");
            println!("  destination: {}", record.path);
            println!("  destination available: {}", !destination_exists);
        }
        return Ok(());
    }
    if destination_exists {
        return Err(format!(
            "Workloom restore destination already exists: {}",
            record.path
        ));
    }
    let expected_fingerprint = expected_fingerprint
        .ok_or("Workloom restore requires the preview fingerprint via --expect <fingerprint>")?;
    let archived_root = repo(Path::new(&archive_path))?;
    let instance_lock = acquire_workloom_lock(&archived_root)?;
    let current_fingerprint = workloom_lifecycle_preview_fingerprint(
        "restore",
        &record,
        Path::new(&archive_path),
        Path::new(&record.path),
    )?;
    if current_fingerprint != expected_fingerprint {
        return Err("Workloom changed since preview; run loom restore --preview again".into());
    }
    let pending = PendingWorkloomLifecycle {
        action: "restore".into(),
        record,
        archive_path,
        loom_mark: None,
        purge_path: None,
        expected_fingerprint: Some(expected_fingerprint.into()),
        discard_unmarked: false,
        undo_of_seam_id: None,
        timestamp: unix_time()?,
    };
    atomic_write(
        &root.join("pending-workloom-lifecycle.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
    )?;
    drop(instance_lock);
    crashpoint("workloom-restore-intent");
    complete_pending_workloom_lifecycle(root, &pending)?;
    println!("Restored Workloom {name}");
    Ok(())
}

fn write_trial_loom_record(root: &Path, record: &TrialLoomRecord) -> Result<(), String> {
    atomic_write(
        &root
            .join("trial-looms")
            .join(format!("{}.json", record.name)),
        &serde_json::to_vec_pretty(record).map_err(display)?,
    )
}

fn write_trial_loom_record_with_io_fault(
    root: &Path,
    record: &TrialLoomRecord,
    crash_prefix: &str,
) -> Result<(), String> {
    atomic_write_with_io_fault(
        &root
            .join("trial-looms")
            .join(format!("{}.json", record.name)),
        &serde_json::to_vec_pretty(record).map_err(display)?,
        crash_prefix,
    )
}

fn read_trial_loom_record(root: &Path, name: &str) -> Result<TrialLoomRecord, String> {
    validate_thread_name(name)?;
    serde_json::from_slice(
        &fs::read(root.join("trial-looms").join(format!("{name}.json"))).map_err(display)?,
    )
    .map_err(display)
}

fn read_trial_loom_records(root: &Path) -> Result<Vec<TrialLoomRecord>, String> {
    let mut records = Vec::new();
    for entry in fs::read_dir(root.join("trial-looms")).map_err(display)? {
        let entry = entry.map_err(display)?;
        if entry.file_type().map_err(display)?.is_file() {
            records.push(
                serde_json::from_slice(&fs::read(entry.path()).map_err(display)?)
                    .map_err(display)?,
            );
        }
    }
    records.sort_by(|a: &TrialLoomRecord, b| a.name.cmp(&b.name));
    Ok(records)
}

fn record_trial_loom_event(
    root: &Path,
    operation: &str,
    record: &TrialLoomRecord,
) -> Result<(), String> {
    record_trial_loom_event_with_stitches(root, operation, record, &[])
}

fn record_trial_loom_event_with_stitches(
    root: &Path,
    operation: &str,
    record: &TrialLoomRecord,
    stitch_run_ids: &[String],
) -> Result<(), String> {
    let event = serde_json::json!({
        "schema_version":1,
        "operation":operation,
        "trial_loom_id":record.id,
        "name":record.name,
        "thread":record.thread,
        "status":record.status,
        "base_loom_mark":record.base_loom_mark,
        "discard_loom_mark":record.discard_loom_mark,
        "task_id":record.task_id,
        "actor_id":record.actor_id,
        "timestamp":record.updated_at,
        "stitch_run_ids":stitch_run_ids
    });
    let result = if operation == "trial-loom-start" {
        write_seam_event_with_io_fault(root, &event, "trial-loom-start-event")
    } else {
        write_seam_event(root, &event)
    };
    result.map(|_| ())
}

fn write_pending_trial_loom(root: &Path, pending: &PendingTrialLoom) -> Result<(), String> {
    atomic_write_with_io_fault(
        &root.join("pending-trial-loom.json"),
        &serde_json::to_vec(pending).map_err(display)?,
        "trial-loom-intent",
    )
}

fn read_trial_loom_mark(
    root: &Path,
    name: &str,
    purpose: &str,
) -> Result<Option<LoomMark>, String> {
    let messages = match purpose {
        "base" => vec![
            format!("trial loom base {name}"),
            format!("experiment base {name}"),
        ],
        "pre-discard" => vec![
            format!("pre-discard trial loom {name}"),
            format!("pre-discard experiment {name}"),
        ],
        _ => return Err(format!("unknown trial-loom mark purpose '{purpose}'")),
    };
    if purpose == "pre-discard" {
        if let Some(loom_mark_id) = read_trial_loom_record(root, name)
            .ok()
            .and_then(|record| record.discard_loom_mark)
        {
            return read_loom_mark(root, &loom_mark_id).map(Some);
        }
    }
    for entry in fs::read_dir(root.join("loom-marks")).map_err(display)? {
        let entry = entry.map_err(display)?;
        if !entry.file_type().map_err(display)?.is_file() {
            continue;
        }
        let loom_mark: LoomMark =
            serde_json::from_slice(&fs::read(entry.path()).map_err(display)?).map_err(display)?;
        if messages.contains(&loom_mark.message) {
            return Ok(Some(loom_mark));
        }
    }
    Ok(None)
}

fn complete_pending_trial_loom(root: &Path, pending: &PendingTrialLoom) -> Result<(), String> {
    complete_pending_trial_loom_inner(root, pending, false)
}

fn complete_pending_trial_loom_with_workloom_lock(
    root: &Path,
    pending: &PendingTrialLoom,
) -> Result<(), String> {
    complete_pending_trial_loom_inner(root, pending, true)
}

fn complete_pending_trial_loom_inner(
    root: &Path,
    pending: &PendingTrialLoom,
    workloom_lock_held: bool,
) -> Result<(), String> {
    let mut record = pending.record.clone();
    let repository_path = root.parent().ok_or("invalid repository path")?;
    let journal = root.join("pending-trial-loom.json");
    match pending.action.as_str() {
        "start" => {
            let thread_path = root.join("threads").join(&record.thread);
            if thread_path.exists() {
                let existing = revision_for_thread(root, &record.thread)?;
                if existing != record.base_revision {
                    return Err(format!(
                        "trial loom recovery stopped: thread '{}' has an unexpected revision",
                        record.thread
                    ));
                }
            } else {
                atomic_write_with_io_fault(
                    &thread_path,
                    record
                        .base_revision
                        .as_deref()
                        .unwrap_or_default()
                        .as_bytes(),
                    "trial-loom-start-thread",
                )?;
            }
            crashpoint("trial-loom-start-thread");

            let loom_args = vec![
                "create".to_owned(),
                "--name".to_owned(),
                record.workloom.clone(),
                "--from-thread".to_owned(),
                record.thread.clone(),
                "--path".to_owned(),
                record.path.clone(),
            ];
            let mut loom_args = loom_args;
            if let Some(task_id) = record.task_id.as_ref() {
                loom_args.extend(["--task-id".into(), task_id.clone()]);
            }
            if let Some(actor_id) = record.actor_id.as_ref() {
                loom_args.extend(["--actor-id".into(), actor_id.clone()]);
            }
            workloom_command_inner(repository_path, &loom_args, false)?;
            crashpoint("trial-loom-start-workloom");

            let workloom_root = repo(Path::new(&record.path))?;
            let _instance_lock = acquire_workloom_lock(&workloom_root)?;
            if recovery_journal_present(&workloom_root)? {
                recover_repo_locked(&workloom_root, true)?;
            }
            let loom_mark = match read_trial_loom_mark(root, &record.name, "base")? {
                Some(loom_mark)
                    if loom_mark.thread == record.thread
                        && loom_mark.base_revision == record.base_revision =>
                {
                    loom_mark
                }
                _ => create_loom_mark(&workloom_root, &format!("trial loom base {}", record.name))?,
            };
            crashpoint("trial-loom-start-loom-mark");
            record.base_loom_mark = loom_mark.id;
            write_trial_loom_record_with_io_fault(root, &record, "trial-loom-start-record")?;
            crashpoint("trial-loom-start-record");
            record_trial_loom_event(root, "trial-loom-start", &record)?;
            crashpoint("trial-loom-start-event");
        }
        "promote" => {
            let target = pending
                .target_thread
                .as_deref()
                .ok_or("trial loom promotion journal has no target thread")?;
            let source_revision = pending
                .source_revision
                .as_deref()
                .ok_or("trial loom promotion journal has no source revision")?;
            if !root.join("threads").join(target).is_file() {
                return Err(format!(
                    "trial loom recovery stopped: target thread '{target}' is missing"
                ));
            }
            let current_target = revision_for_thread(root, target)?;
            let promoted_revision = if current_target == pending.target_previous_revision {
                let workloom_root = repo(Path::new(&record.path))?;
                let _instance_lock = acquire_workloom_lock(&workloom_root)?;
                ensure_clean_loom(&workloom_root)?;
                activate_thread(&workloom_root, target, None, false)?;
                let weave_args = vec![
                    "--from-thread".to_owned(),
                    record.thread.clone(),
                    "--expected-from-revision".to_owned(),
                    source_revision.to_owned(),
                    "--expected-target-revision".to_owned(),
                    pending
                        .target_previous_revision
                        .as_deref()
                        .unwrap_or("empty")
                        .to_owned(),
                ];
                if let Err(error) = weave_command_inner(
                    Path::new(&record.path),
                    &weave_args,
                    false,
                    pending.ci_cd_candidate_pattern_id.as_deref(),
                ) {
                    let observed_target = revision_for_thread(root, target)?;
                    let promotion_published = match observed_target.as_deref() {
                        Some(revision) => is_weave_in_history(
                            root,
                            revision,
                            pending.target_previous_revision.as_deref(),
                            source_revision,
                        )?,
                        None => false,
                    };
                    if !promotion_published {
                        fs::remove_file(&journal).map_err(display)?;
                        sync_directory(root)?;
                    }
                    return Err(error);
                }
                crashpoint("trial-loom-promote-weave");
                revision_for_thread(root, target)?
            } else {
                let already_promoted = match current_target.as_deref() {
                    Some(revision) => is_weave_in_history(
                        root,
                        revision,
                        pending.target_previous_revision.as_deref(),
                        source_revision,
                    )?,
                    None => false,
                };
                if !already_promoted {
                    fs::remove_file(&journal).map_err(display)?;
                    sync_directory(root)?;
                    return Err(format!(
                        "target thread '{target}' advanced after promotion was prepared; the trial loom remains active"
                    ));
                }
                current_target
            };
            let promoted_revision = promoted_revision
                .ok_or("trial loom recovery stopped: target thread has no revision")?;
            if promoted_revision != source_revision
                && !is_weave_in_history(
                    root,
                    &promoted_revision,
                    pending.target_previous_revision.as_deref(),
                    source_revision,
                )?
            {
                return Err(format!(
                    "trial loom recovery stopped: target thread '{target}' advanced unexpectedly"
                ));
            }
            write_trial_loom_record(root, &record)?;
            crashpoint("trial-loom-promote-record");
            record_trial_loom_event_with_stitches(
                root,
                "trial-loom-promote",
                &record,
                &pending.stitch_run_ids,
            )?;
            crashpoint("trial-loom-promote-event");
        }
        "discard" => {
            let workloom_root = repo(Path::new(&record.path))?;
            let _instance_lock = if workloom_lock_held {
                None
            } else {
                Some(acquire_workloom_lock(&workloom_root)?)
            };
            let loom_mark = match read_trial_loom_mark(root, &record.name, "pre-discard")? {
                Some(loom_mark)
                    if loom_mark.thread == record.thread
                        && loom_mark_matches_current_workloom(&workloom_root, &loom_mark)? =>
                {
                    loom_mark
                }
                _ => create_loom_mark(
                    &workloom_root,
                    &format!("pre-discard trial loom {}", record.name),
                )?,
            };
            crashpoint("trial-loom-discard-loom-mark");
            record.base_loom_mark = if record.base_loom_mark.is_empty() {
                loom_mark.id.clone()
            } else {
                record.base_loom_mark
            };
            record.discard_loom_mark = Some(loom_mark.id.clone());
            write_trial_loom_record(root, &record)?;
            crashpoint("trial-loom-discard-record");
            record_trial_loom_event(root, "trial-loom-discard", &record)?;
            crashpoint("trial-loom-discard-event");
        }
        action => return Err(format!("unknown trial loom recovery action '{action}'")),
    }
    if journal.exists() {
        fs::remove_file(journal).map_err(display)?;
    }
    crashpoint("trial-loom-cleanup");
    Ok(())
}

fn complete_pending_workloom_create(
    root: &Path,
    pending: &PendingWorkloomCreate,
) -> Result<(), String> {
    prepare_pending_workloom_create(root, pending)?;
    publish_pending_workloom_create(root, pending)
}

fn workloom_create_journal_path(root: &Path, id: &str) -> PathBuf {
    root.join("pending-workloom-creates")
        .join(format!("{id}.json"))
}

fn pending_workloom_creates(root: &Path) -> Result<Vec<(PathBuf, PendingWorkloomCreate)>, String> {
    let mut pending = Vec::new();
    let legacy = root.join("pending-workloom-create.json");
    if legacy.is_file() {
        pending.push((
            legacy.clone(),
            serde_json::from_slice(&fs::read(&legacy).map_err(display)?).map_err(display)?,
        ));
    }
    let directory = root.join("pending-workloom-creates");
    if directory.is_dir() {
        for entry in fs::read_dir(directory).map_err(display)? {
            let entry = entry.map_err(display)?;
            if !entry.file_type().map_err(display)?.is_file()
                || entry.path().extension().and_then(|value| value.to_str()) != Some("json")
            {
                continue;
            }
            let path = entry.path();
            let journal: PendingWorkloomCreate =
                serde_json::from_slice(&fs::read(&path).map_err(display)?).map_err(display)?;
            let expected = format!("{}.json", journal.record.id);
            if path.file_name().and_then(|value| value.to_str()) != Some(expected.as_str()) {
                return Err(format!(
                    "Workloom creation journal filename does not match its identifier: {}",
                    path.display()
                ));
            }
            pending.push((path, journal));
        }
    }
    Ok(pending)
}

fn prepare_pending_workloom_create(
    root: &Path,
    pending: &PendingWorkloomCreate,
) -> Result<(), String> {
    let record = &pending.record;
    let destination = PathBuf::from(&record.path);
    let temporary = PathBuf::from(&pending.temporary_path);
    let parent = destination
        .parent()
        .ok_or("Workloom path has no parent directory")?;
    if temporary.parent() != Some(parent) {
        return Err("Workloom creation journal has an invalid temporary path".into());
    }

    let destination_present = match fs::symlink_metadata(&destination) {
        Ok(metadata) => {
            if !metadata.is_dir() || metadata.file_type().is_symlink() {
                return Err(format!(
                    "Workloom creation destination is not a regular directory: {}",
                    destination.display()
                ));
            }
            validate_workloom_directory(&destination, &record.id)?;
            true
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(display(error)),
    };
    let temporary_metadata = match fs::symlink_metadata(&temporary) {
        Ok(metadata) => Some(metadata),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(display(error)),
    };
    if let Some(metadata) = temporary_metadata {
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(format!(
                "Workloom creation temporary path is not a regular directory: {}",
                temporary.display()
            ));
        }
        fs::remove_dir_all(&temporary).map_err(display)?;
        sync_directory(parent)?;
    }

    if !destination_present {
        fs::create_dir_all(parent).map_err(display)?;
        fs::create_dir(&temporary).map_err(display)?;
        crashpoint("loom-create-directory");
        let overlay = temporary.join(".patchwork");
        fs::create_dir(&overlay).map_err(display)?;
        fs::copy(root.join("format.json"), overlay.join("format.json")).map_err(display)?;
        for shared in [
            "swatches",
            "threads",
            "locks",
            "seams",
            "loom-marks",
            "worklooms",
            "trial-looms",
            "stitch-checks",
            "stitch-runs",
            "loom-policy",
            "weave-workflows",
            "weave-runs",
            "weave-stitches",
        ] {
            let target = fs::canonicalize(root.join(shared)).map_err(display)?;
            create_dir_symlink(&target, &overlay.join(shared))?;
        }
        if root.join("objects").is_dir() {
            let target = fs::canonicalize(root.join("objects")).map_err(display)?;
            create_dir_symlink(&target, &overlay.join("objects"))?;
        }
        let initial_metadata = [
            (
                overlay.join("active-thread"),
                record.thread.as_bytes().to_vec(),
            ),
            (
                overlay.join("loom-state.json"),
                serde_json::to_vec(&WorkloomState {
                    schema_version: WORKLOOM_STATE_SCHEMA,
                    revision: pending.base_revision.clone(),
                    pending_changes: PendingChanges::default(),
                })
                .map_err(display)?,
            ),
            (
                overlay.join("workloom.json"),
                serde_json::to_vec_pretty(record).map_err(display)?,
            ),
        ];
        atomic_write_set(&initial_metadata, "loom-create-metadata")?;
        crashpoint("loom-create-metadata");
        let pattern = pending
            .base_revision
            .as_deref()
            .map(|id| pattern_for_workloom_seed(root, id))
            .transpose()?
            .unwrap_or_default();
        materialize_workloom_pattern(&overlay, &pattern, root.parent())?;
        crashpoint("loom-create-materialized");
        match fs::symlink_metadata(&destination) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(format!(
                    "Workloom destination appeared during creation: {}",
                    destination.display()
                ))
            }
            Err(error) => return Err(display(error)),
        }
        fs::rename(&temporary, &destination).map_err(display)?;
        sync_directory(parent)?;
        crashpoint("loom-create-publish");
    }

    Ok(())
}

fn publish_pending_workloom_create(
    root: &Path,
    pending: &PendingWorkloomCreate,
) -> Result<(), String> {
    let record = &pending.record;
    let destination = PathBuf::from(&record.path);
    validate_workloom_directory(&destination, &record.id)?;
    write_workloom_record(root, record)?;
    crashpoint("loom-create-registry");
    let event = serde_json::json!({
        "schema_version": 1,
        "operation": "loom-create",
        "workloom_id": record.id,
        "workloom": record.name,
        "thread": record.thread,
        "task_id": record.task_id,
        "actor_id": record.actor_id,
        "path": record.path,
        "base_revision": pending.base_revision,
        "timestamp": record.created_at,
    });
    write_seam_event(root, &event)?;
    crashpoint("loom-create-event");
    let journal = workloom_create_journal_path(root, &record.id);
    if journal.exists() {
        fs::remove_file(journal).map_err(display)?;
    }
    crashpoint("loom-create-cleanup");
    Ok(())
}

fn complete_pending_workloom_lifecycle(
    root: &Path,
    pending: &PendingWorkloomLifecycle,
) -> Result<(), String> {
    if pending.action == "prune" {
        return complete_pending_workloom_prune(root, pending);
    }
    let mut record = pending.record.clone();
    let original_path = PathBuf::from(&record.path);
    let archived_path = PathBuf::from(&pending.archive_path);
    let (source, destination) = match pending.action.as_str() {
        "archive" => (&original_path, &archived_path),
        "restore" => (&archived_path, &original_path),
        action => return Err(format!("unknown Workloom lifecycle action '{action}'")),
    };

    let source_exists = path_entry_exists(source)?;
    let destination_exists = path_entry_exists(destination)?;
    let instance_path = if source_exists {
        source
    } else if destination_exists {
        destination
    } else {
        return Err(format!(
            "Workloom lifecycle recovery found neither source nor destination for {}",
            record.name
        ));
    };
    validate_workloom_directory(instance_path, &record.id)?;
    let instance_root = repo(instance_path)?;
    let _instance_lock = acquire_workloom_lock(&instance_root)?;
    // Workloom-local journals live beside its files, not in the shared store.
    // Finish them before moving the directory so their recovery records remain discoverable.
    recover_repo_locked(&instance_root, false)?;

    if pending.expected_fingerprint.is_some() && source_exists && destination_exists {
        let journal = root.join("pending-workloom-lifecycle.json");
        fs::remove_file(journal).map_err(display)?;
        sync_directory(root)?;
        let message = if pending.action == "archive" {
            format!(
                "Workloom archive destination already exists: {}",
                destination.display()
            )
        } else {
            format!(
                "Workloom restore destination already exists: {}",
                destination.display()
            )
        };
        return Err(message);
    }

    if let Some(expected_fingerprint) = pending.expected_fingerprint.as_deref() {
        if source_exists && !destination_exists {
            let actual_fingerprint = workloom_lifecycle_preview_fingerprint(
                &pending.action,
                &record,
                source,
                destination,
            )?;
            if actual_fingerprint != expected_fingerprint {
                let journal = root.join("pending-workloom-lifecycle.json");
                fs::remove_file(journal).map_err(display)?;
                sync_directory(root)?;
                let message = if pending.action == "archive" {
                    "Workloom changed since preview; run loom archive --preview again"
                } else {
                    "Workloom changed since preview; run loom restore --preview again"
                };
                return Err(message.into());
            }
        }
    }

    if pending.action == "archive" && pending.undo_of_seam_id.is_some() {
        let loom_mark_id = pending
            .loom_mark
            .as_deref()
            .ok_or("Workloom archive undo has no recovery loom mark")?;
        let loom_mark = read_loom_mark(root, loom_mark_id)?;
        let (pattern, pending_changes) = capture_loom(&instance_root)?;
        if pattern != loom_mark.pattern || pending_changes != loom_mark.pending_changes {
            return Err(
                "Workloom changed while preparing the archive undo; preview and retry".into(),
            );
        }
    }

    let mut loom_mark = pending.loom_mark.clone();
    if pending.action == "archive" && loom_mark.is_none() {
        let message = format!("archive Workloom {}", record.id);
        loom_mark = find_loom_mark_by_message(root, &message)?.map(|saved_mark| saved_mark.id);
        if loom_mark.is_none() && source_exists {
            validate_workloom_directory(source, &record.id)?;
            let workloom_root = repo(source)?;
            let saved = create_loom_mark(&workloom_root, &message)?;
            loom_mark = Some(saved.id);
        }
        let Some(loom_mark_id) = loom_mark.as_ref() else {
            return Err("Workloom archive recovery cannot find its loom mark or directory".into());
        };
        read_loom_mark(root, loom_mark_id)?;
        let updated = PendingWorkloomLifecycle {
            action: pending.action.clone(),
            record: record.clone(),
            archive_path: pending.archive_path.clone(),
            loom_mark: loom_mark.clone(),
            purge_path: pending.purge_path.clone(),
            expected_fingerprint: pending.expected_fingerprint.clone(),
            discard_unmarked: pending.discard_unmarked,
            undo_of_seam_id: pending.undo_of_seam_id.clone(),
            timestamp: pending.timestamp,
        };
        atomic_write(
            &root.join("pending-workloom-lifecycle.json"),
            &serde_json::to_vec(&updated).map_err(display)?,
        )?;
        crashpoint("workloom-archive-loom-mark");
    }

    match (source_exists, destination_exists) {
        (true, false) => {
            validate_workloom_directory(source, &record.id)?;
            if pending.action == "restore" {
                if let Some(parent) = destination.parent() {
                    fs::create_dir_all(parent).map_err(display)?;
                }
            } else if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent).map_err(display)?;
            }
            fs::rename(source, destination).map_err(display)?;
            crashpoint(if pending.action == "archive" {
                "workloom-archive-move"
            } else {
                "workloom-restore-move"
            });
        }
        (false, true) => validate_workloom_directory(destination, &record.id)?,
        (true, true) => {
            return Err(format!(
                "Workloom lifecycle recovery found both source and destination: {} and {}",
                source.display(),
                destination.display()
            ));
        }
        (false, false) => {
            return Err(format!(
                "Workloom lifecycle recovery found neither source nor destination for {}",
                record.name
            ));
        }
    }

    if pending.action == "archive" {
        record.archived = true;
        record.archive_path = Some(pending.archive_path.clone());
        record.archive_loom_mark = loom_mark;
        record.archived_at = Some(pending.timestamp);
    } else {
        record.archived = false;
        record.archive_path = None;
        record.archived_at = None;
    }
    let event = serde_json::json!({
        "schema_version": 1,
        "operation": if pending.action == "archive" { "loom-archive" } else { "loom-restore" },
        "workloom": record.name,
        "workloom_id": record.id,
        "path": record.path,
        "archive_path": if record.archived { Some(&pending.archive_path) } else { None },
        "loom_mark": &record.archive_loom_mark,
        "task_id": &record.task_id,
        "actor_id": &record.actor_id,
        "timestamp": pending.timestamp,
        "undo_of": &pending.undo_of_seam_id,
    });
    let operation_id = seam_event_id(&event)?;
    record.last_workloom_lifecycle_seam_id = Some(operation_id.clone());
    let manifest_path = destination.join(".patchwork/workloom.json");
    atomic_write(
        &manifest_path,
        &serde_json::to_vec_pretty(&record).map_err(display)?,
    )?;
    write_workloom_record(root, &record)?;
    crashpoint("workloom-lifecycle-record");
    write_seam_event(root, &event)?;
    crashpoint("workloom-lifecycle-event");
    let journal = root.join("pending-workloom-lifecycle.json");
    if journal.exists() {
        fs::remove_file(journal).map_err(display)?;
    }
    crashpoint("workloom-lifecycle-cleanup");
    Ok(())
}

fn complete_pending_workloom_prune(
    root: &Path,
    pending: &PendingWorkloomLifecycle,
) -> Result<(), String> {
    let record = &pending.record;
    let archive_path = PathBuf::from(&pending.archive_path);
    let purge_path = PathBuf::from(
        pending
            .purge_path
            .as_deref()
            .ok_or("Workloom prune journal has no purge path")?,
    );
    if pending.archive_path != archive_path_for(record)?
        || pending.purge_path.as_deref() != Some(purge_path_for(record)?.as_str())
    {
        return Err("Workloom prune journal paths do not match the Workloom identity".into());
    }
    let _instance_lock = acquire_thread_lock(root, &format!("workloom-{}", record.id))?;
    if archive_path.exists() && !purge_path.exists() {
        validate_workloom_directory(&archive_path, &record.id)?;
        let (fingerprint, current_pattern, current_pending) = workloom_fingerprint(&archive_path)?;
        let expected = pending
            .expected_fingerprint
            .as_deref()
            .ok_or("Workloom prune journal has no preview fingerprint")?;
        if fingerprint != expected {
            let journal = root.join("pending-workloom-lifecycle.json");
            if journal.exists() {
                fs::remove_file(journal).map_err(display)?;
            }
            return Err("Workloom changed after prune preview; archive was left intact. Run loom prune --preview again".into());
        }
        let loom_mark = read_loom_mark(
            root,
            pending
                .loom_mark
                .as_deref()
                .ok_or("Workloom prune journal has no loom mark")?,
        )?;
        let paths_differ = current_pattern
            .keys()
            .chain(loom_mark.pattern.keys())
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .any(|path| current_pattern.get(&path) != loom_mark.pattern.get(&path));
        if (paths_differ || current_pending != loom_mark.pending_changes)
            && !pending.discard_unmarked
        {
            return Err("Workloom prune journal would discard unmarked state without explicit authorization".into());
        }
        if let Some(parent) = purge_path.parent() {
            if let Ok(meta) = fs::symlink_metadata(parent) {
                if !meta.is_dir() || meta.file_type().is_symlink() {
                    return Err(format!(
                        "Workloom purge location is not a regular directory: {}",
                        parent.display()
                    ));
                }
            } else {
                fs::create_dir_all(parent).map_err(display)?;
            }
        }
        fs::rename(&archive_path, &purge_path).map_err(display)?;
        crashpoint("workloom-prune-move");
    } else if archive_path.exists() && purge_path.exists() {
        return Err("Workloom prune recovery found both the archive and purge directory".into());
    }
    if purge_path.exists() {
        fs::remove_dir_all(&purge_path).map_err(display)?;
        crashpoint("workloom-prune-delete");
    }
    let mut tombstone = record.clone();
    tombstone.archived = false;
    tombstone.pruned = true;
    tombstone.pruned_at = Some(pending.timestamp);
    tombstone.archive_loom_mark = pending.loom_mark.clone().or(tombstone.archive_loom_mark);
    write_workloom_record(root, &tombstone)?;
    crashpoint("workloom-prune-record");
    let event = serde_json::json!({
        "schema_version": 1, "operation": "loom-prune", "workloom": tombstone.name,
        "workloom_id": tombstone.id, "loom_mark": tombstone.archive_loom_mark,
        "task_id": tombstone.task_id, "actor_id": tombstone.actor_id,
        "timestamp": pending.timestamp,
    });
    write_seam_event(root, &event)?;
    crashpoint("workloom-prune-event");
    let journal = root.join("pending-workloom-lifecycle.json");
    if journal.exists() {
        fs::remove_file(journal).map_err(display)?;
    }
    crashpoint("workloom-prune-cleanup");
    Ok(())
}

fn find_loom_mark_by_message(root: &Path, message: &str) -> Result<Option<LoomMark>, String> {
    for entry in fs::read_dir(root.join("loom-marks")).map_err(display)? {
        let entry = entry.map_err(display)?;
        if !entry.file_type().map_err(display)?.is_file() {
            continue;
        }
        let entry_path = entry.path();
        let Some(id) = entry_path
            .file_stem()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
        else {
            continue;
        };
        let loom_mark = read_loom_mark(root, &id)?;
        if loom_mark.message == message {
            return Ok(Some(loom_mark));
        }
    }
    Ok(None)
}

fn validate_workloom_directory(path: &Path, id: &str) -> Result<(), String> {
    let metadata_path = path.join(".patchwork/workloom.json");
    let record: WorkloomRecord = serde_json::from_slice(
        &fs::read(&metadata_path)
            .map_err(|error| format!("invalid Workloom directory {}: {error}", path.display()))?,
    )
    .map_err(display)?;
    if record.id != id {
        return Err(format!(
            "Workloom directory {} has identity {}, expected {id}",
            path.display(),
            record.id
        ));
    }
    let canonical = fs::canonicalize(path).map_err(display)?;
    let parent = fs::canonicalize(
        path.parent()
            .ok_or("Workloom path has no parent directory")?,
    )
    .map_err(display)?;
    let expected = parent.join(path.file_name().ok_or("invalid Workloom directory name")?);
    if canonical != expected {
        return Err(format!(
            "Workloom directory {} resolves to unexpected location {}",
            path.display(),
            canonical.display()
        ));
    }
    Ok(())
}

fn is_weave_in_history(
    root: &Path,
    revision_pointer: &str,
    previous_target: Option<&str>,
    source: &str,
) -> Result<bool, String> {
    let mut pending = vec![revision_pointer.to_owned()];
    let mut visited = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id.clone()) {
            continue;
        }
        let revision: Revision =
            serde_json::from_slice(&get_swatch(root, &id)?).map_err(display)?;
        if revision.parents.iter().any(|parent| parent == source)
            && previous_target.map_or(true, |target| {
                revision.parents.iter().any(|parent| parent == target)
            })
        {
            return Ok(true);
        }
        pending.extend(revision.parents);
    }
    Ok(false)
}

fn loom_mark_matches_current_workloom(root: &Path, loom_mark: &LoomMark) -> Result<bool, String> {
    let (pattern, pending_changes) = capture_loom(root)?;
    Ok(pattern == loom_mark.pattern && pending_changes == loom_mark.pending_changes)
}

#[cfg(unix)]
fn create_dir_symlink(target: &Path, link: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, link).map_err(display)
}
#[cfg(windows)]
fn create_dir_symlink(target: &Path, link: &Path) -> Result<(), String> {
    std::os::windows::fs::symlink_dir(target, link).map_err(display)
}
#[cfg(not(any(unix, windows)))]
fn create_dir_symlink(_: &Path, _: &Path) -> Result<(), String> {
    Err("Patchwork Worklooms require directory symlink support".into())
}

fn activate_thread(
    root: &Path,
    target: &str,
    expected_source_revision: Option<Option<String>>,
    announce: bool,
) -> Result<(), String> {
    activate_thread_with_context(root, target, expected_source_revision, None, None, announce)
}

fn activate_thread_with_context(
    root: &Path,
    target: &str,
    expected_source_revision: Option<Option<String>>,
    expected_target_revision: Option<Option<String>>,
    undo_of: Option<String>,
    announce: bool,
) -> Result<(), String> {
    let is_undo = undo_of.is_some();
    let source = active_thread(root)?;
    let _thread_locks = acquire_thread_locks(root, &[&source, target])?;
    let source_revision = revision_for_thread(root, &source)?;
    if let Some(expected) = expected_source_revision {
        if expected != source_revision {
            return Err(format!(
                "thread revision changed: expected {}, found {}",
                expected.as_deref().unwrap_or("<empty>"),
                source_revision.as_deref().unwrap_or("<empty>")
            ));
        }
    }
    if source == target {
        return Ok(());
    }
    ensure_clean_loom(root)?;
    // Validate target swatches before writing a loom update journal or touching files.
    let target_revision = revision_for_thread(root, target)?;
    if let Some(expected) = expected_target_revision {
        if expected != target_revision {
            return Err(format!(
                "target thread revision changed: expected {}, found {}",
                expected.as_deref().unwrap_or("<empty>"),
                target_revision.as_deref().unwrap_or("<empty>")
            ));
        }
    }
    if let Some(id) = &target_revision {
        verify_revision_pattern(root, id)?;
    }
    let pending = PendingLoomUpdate {
        seam_kind: "thread-activate".into(),
        timestamp: unix_time()?,
        source,
        target: target.into(),
        source_revision,
        target_revision,
        source_pattern: None,
        result_pattern: None,
        pending_changes: None,
        recovery_loom_mark: None,
        undo_of_seam_id: undo_of,
        stitch_runs: Vec::new(),
    };
    atomic_write_with_io_fault(
        &root.join("pending-loom-update.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
        "loom-update-intent",
    )?;
    crashpoint("loom-update-intent");
    complete_pending_loom_update(root, &pending)?;
    if !is_undo && announce {
        println!("Activated thread {target}");
    }
    Ok(())
}
fn sync_workloom(root: &Path, args: &[String], announce: bool) -> Result<(), String> {
    let preview = args.iter().any(|arg| arg == "--preview");
    let expected_workloom_revision = expected_revision_guard(args, "--expect-workloom-revision")?;
    let expected_thread_tip = expected_revision_guard(args, "--expect-thread-tip")?;
    let thread = active_thread(root)?;
    let _thread_lock = acquire_thread_lock(root, &thread)?;
    let source_revision = loom_revision(root)?;
    let target_revision = revision_for_thread(root, &thread)?;
    if expected_workloom_revision
        .as_ref()
        .is_some_and(|expected| expected != &source_revision)
    {
        return Err(
            "Workloom revision did not match --expect-workloom-revision; sync was not applied"
                .into(),
        );
    }
    if expected_thread_tip
        .as_ref()
        .is_some_and(|expected| expected != &target_revision)
    {
        return Err("thread tip did not match --expect-thread-tip; sync was not applied".into());
    }
    if source_revision == target_revision {
        if preview {
            println!(
                "{}",
                serde_json::json!({"schema_version":1,"thread":thread,"source_revision":source_revision,"target_revision":target_revision,"base_revision":source_revision,"conflicts":Vec::<String>::new(),"text_weaves":Vec::<String>::new(),"ready":true})
            );
            return Ok(());
        }
        if announce {
            println!("Workloom is current on thread {thread}");
        }
        return Ok(());
    }
    let source_pattern = source_revision
        .as_deref()
        .map(|id| pattern_for_revision(root, id))
        .transpose()?
        .unwrap_or_default();
    let target_pattern = target_revision
        .as_deref()
        .map(|id| pattern_for_revision(root, id))
        .transpose()?
        .unwrap_or_default();
    let base_revision = match (source_revision.as_deref(), target_revision.as_deref()) {
        (Some(source), Some(target)) if is_ancestor(root, source, target)? => Some(source.into()),
        (Some(source), Some(target)) if is_ancestor(root, target, source)? => Some(target.into()),
        (Some(source), Some(target)) => weave_base(root, source, target)?,
        _ => None,
    };
    let base_pattern = base_revision
        .as_deref()
        .map(|id| pattern_for_revision(root, id))
        .transpose()?
        .unwrap_or_default();
    let local_pending = read_pending_changes(root)?;
    let included_pattern = pattern_with_pending_changes(&source_pattern, &local_pending);
    let (local_pattern, transient_file_ids) =
        capture_workloom_pattern(root, &source_pattern, false)?;
    let mut preview_swatch_batch = None;
    let (weaved_files, file_conflicts, file_text_weaves) = weave_patterns(
        root,
        &base_pattern,
        &local_pattern,
        &target_pattern,
        false,
        &transient_file_ids,
        &mut preview_swatch_batch,
    )?;
    let (weaved_included, included_conflicts, included_text_weaves) = weave_patterns(
        root,
        &base_pattern,
        &included_pattern,
        &target_pattern,
        false,
        &BTreeMap::new(),
        &mut preview_swatch_batch,
    )?;
    let conflicts: BTreeSet<_> = file_conflicts
        .iter()
        .chain(included_conflicts.iter())
        .cloned()
        .collect();
    let text_weaves: BTreeSet<_> = file_text_weaves
        .iter()
        .chain(included_text_weaves.iter())
        .cloned()
        .collect();
    let conflict_details: Vec<_> = conflicts
        .iter()
        .map(|path| {
            let mut affected = Vec::new();
            if file_conflicts.contains(path) {
                affected.push("workloom-files");
            }
            if included_conflicts.contains(path) {
                affected.push("included-changes");
            }
            serde_json::json!({
                "path": path,
                "base": base_pattern.get(path),
                "workloom": local_pattern.get(path),
                "included": included_pattern.get(path),
                "thread": target_pattern.get(path),
                "affected": affected,
            })
        })
        .collect();
    if preview {
        println!(
            "{}",
            serde_json::json!({
                "schema_version": 1,
                "thread": thread,
                "source_revision": source_revision,
                "target_revision": target_revision,
                "base_revision": base_revision,
                "workloom_pattern_id": pattern_swatch_id(&weaved_files)?,
                "included_pattern_id": pattern_swatch_id(&weaved_included)?,
                "conflicts": conflict_details,
                "text_weaves": text_weaves,
                "ready": conflicts.is_empty(),
            })
        );
        return Ok(());
    }
    if conflicts.is_empty() && option_values(args, "--resolve").next().is_some() {
        return Err("--resolve was supplied but Workloom sync has no conflicts".into());
    }
    let mut choices = BTreeMap::new();
    for value in option_values(args, "--resolve") {
        let (path, choice) = value
            .split_once('=')
            .ok_or("--resolve requires <path>=workloom|thread")?;
        validate_repo_path(path)?;
        if !conflicts.contains(path) {
            return Err(format!("'{path}' is not a conflicting Workloom path"));
        }
        if !matches!(choice, "workloom" | "thread") {
            return Err(format!(
                "unsupported resolution '{choice}' for '{path}'; choose workloom or thread"
            ));
        }
        if choices.insert(path.to_owned(), choice).is_some() {
            return Err(format!("'{path}' has more than one resolution"));
        }
    }
    let unresolved: Vec<_> = conflicts
        .iter()
        .filter(|path| !choices.contains_key(*path))
        .cloned()
        .collect();
    if !unresolved.is_empty() {
        return Err(format!(
            "Workloom sync has conflicts in: {} (preview with 'pw loom sync --preview' and resolve each using --resolve <path>=workloom|thread; neither side was changed)",
            unresolved.join(", ")
        ));
    }
    let (persisted_local_pattern, _) = capture_workloom_pattern(root, &source_pattern, true)?;
    if persisted_local_pattern != local_pattern || read_pending_changes(root)? != local_pending {
        return Err("Workloom changed during sync; preview and retry".into());
    }
    let mut sync_swatch_batch = Some(SwatchStoreBatch::new(root));
    let (mut weaved_files, file_conflicts_after, _) = weave_patterns(
        root,
        &base_pattern,
        &persisted_local_pattern,
        &target_pattern,
        true,
        &BTreeMap::new(),
        &mut sync_swatch_batch,
    )?;
    let (mut weaved_included, included_conflicts_after, _) = weave_patterns(
        root,
        &base_pattern,
        &included_pattern,
        &target_pattern,
        true,
        &BTreeMap::new(),
        &mut sync_swatch_batch,
    )?;
    if file_conflicts_after != file_conflicts || included_conflicts_after != included_conflicts {
        return Err("Workloom changed during sync; preview and retry".into());
    }
    for (path, choice) in choices {
        if file_conflicts.contains(&path) {
            set_pattern_entry(
                &mut weaved_files,
                &path,
                if choice == "workloom" {
                    &local_pattern
                } else {
                    &target_pattern
                },
            );
        }
        if included_conflicts.contains(&path) {
            set_pattern_entry(
                &mut weaved_included,
                &path,
                if choice == "workloom" {
                    &included_pattern
                } else {
                    &target_pattern
                },
            );
        }
    }
    let reconciled_pending = pending_changes_between(&target_pattern, &weaved_included);
    if let Some(sync_swatch_batch) = sync_swatch_batch {
        sync_swatch_batch.finish()?;
    }
    let sync_candidate = pattern_with_pending_changes(&weaved_files, &reconciled_pending);
    let stitch_runs = stitch_checks::run_blocking_checks(
        root,
        &sync_candidate,
        target_revision.clone(),
        "before-loom-sync",
        &thread,
        source_revision.as_deref(),
    )?;
    let recovery_loom_mark = create_loom_mark(root, "safety before Workloom sync")?;
    let pending = PendingLoomUpdate {
        seam_kind: "loom-sync".into(),
        timestamp: unix_time()?,
        source: thread.clone(),
        target: thread.clone(),
        source_revision,
        target_revision,
        source_pattern: Some(persisted_local_pattern),
        result_pattern: Some(weaved_files),
        pending_changes: Some(reconciled_pending),
        recovery_loom_mark: Some(recovery_loom_mark.id),
        undo_of_seam_id: None,
        stitch_runs,
    };
    atomic_write_with_io_fault(
        &root.join("pending-loom-update.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
        "loom-update-intent",
    )?;
    crashpoint("loom-update-intent");
    complete_pending_loom_update(root, &pending)?;
    if announce {
        println!("Reconciled Workloom with thread {thread}; local changes are preserved");
    }
    Ok(())
}
fn capture_workloom_pattern(
    root: &Path,
    base: &Pattern,
    persist_file_ids: bool,
) -> Result<(Pattern, BTreeMap<String, Vec<u8>>), String> {
    let pending = read_pending_changes(root)?;
    let loom_root = root.parent().ok_or("invalid repository path")?;
    let mut ignores = IgnoreMatcher::new(loom_root)?;
    let mut paths = BTreeSet::new();
    collect_visible_files(loom_root, loom_root, &mut paths, &mut ignores)?;
    let tracked: BTreeSet<_> = base.keys().chain(pending.entries.keys()).cloned().collect();
    add_existing_tracked_files(loom_root, &tracked, &mut paths);
    let mut pattern = Pattern::new();
    let mut transient_file_ids = BTreeMap::new();
    let mut swatch_batch = persist_file_ids.then(|| SwatchStoreBatch::new(root));
    for path in paths {
        validate_repo_path(&path)?;
        if let Some((bytes, kind, executable)) = read_loom_entry(&loom_root.join(&path))? {
            let file_id = if persist_file_ids {
                swatch_batch
                    .as_mut()
                    .expect("persistent capture has a swatch batch")
                    .put(&kind, &bytes)?
            } else {
                let id = swatch_id(&kind, &bytes);
                transient_file_ids.insert(id.clone(), bytes);
                id
            };
            pattern.insert(
                path,
                Entry {
                    file_id,
                    kind,
                    executable,
                },
            );
        }
    }
    if let Some(swatch_batch) = swatch_batch {
        swatch_batch.finish()?;
    }
    Ok((pattern, transient_file_ids))
}

fn pattern_with_pending_changes(base: &Pattern, pending: &PendingChanges) -> Pattern {
    let mut pattern = base.clone();
    for path in &pending.removals {
        pattern.remove(path);
    }
    pattern.extend(pending.entries.clone());
    pattern
}

fn pending_changes_between(base: &Pattern, target: &Pattern) -> PendingChanges {
    let paths: BTreeSet<_> = base.keys().chain(target.keys()).cloned().collect();
    let mut pending = PendingChanges::default();
    for path in paths {
        if base.get(&path) == target.get(&path) {
            continue;
        }
        if let Some(entry) = target.get(&path) {
            pending.entries.insert(path, entry.clone());
        } else {
            pending.removals.insert(path);
        }
    }
    pending
}

fn set_pattern_entry(pattern: &mut Pattern, path: &str, source: &Pattern) {
    if let Some(entry) = source.get(path) {
        pattern.insert(path.into(), entry.clone());
    } else {
        pattern.remove(path);
    }
}
fn ensure_clean_loom(root: &Path) -> Result<(), String> {
    let pending = read_pending_changes(root)?;
    if !pending.entries.is_empty() || !pending.removals.is_empty() {
        return Err("cannot activate a thread with pending changes".into());
    }
    let loom_root = root.parent().ok_or("invalid repository path")?;
    let pattern = thread_pattern(root)?;
    for (path, expected) in &pattern {
        let actual = read_loom_entry(&loom_root.join(path))?
            .ok_or_else(|| format!("cannot activate threads: tracked file is missing: {path}"))?;
        if swatch_id(&actual.1, &actual.0) != expected.file_id
            || actual.1 != expected.kind
            || actual.2 != expected.executable
        {
            return Err(format!(
                "cannot activate threads with pending changes: {path}"
            ));
        }
    }
    let mut files = BTreeSet::new();
    let mut ignores = IgnoreMatcher::new(loom_root)?;
    collect_visible_files(loom_root, loom_root, &mut files, &mut ignores)?;
    for path in pattern.keys() {
        files.remove(path);
    }
    if let Some(path) = files.first() {
        return Err(format!(
            "cannot activate threads with unrecorded file: {path}"
        ));
    }
    Ok(())
}
fn pattern_for_thread(root: &Path, thread: &str) -> Result<Pattern, String> {
    match revision_for_thread(root, thread)? {
        Some(id) => pattern_for_revision(root, &id),
        None => Ok(Pattern::new()),
    }
}
fn pattern_for_revision(root: &Path, id: &str) -> Result<Pattern, String> {
    revision_and_pattern(root, id).map(|(_, pattern)| pattern)
}

fn pattern_for_workloom_seed(root: &Path, id: &str) -> Result<Pattern, String> {
    verify_swatch(root, id, "revision")?;
    let revision: Revision = serde_json::from_slice(&get_swatch(root, id)?).map_err(display)?;
    let bytes = get_swatch(root, &revision.pattern_id)?;
    if swatch_id("pattern", &bytes) != revision.pattern_id {
        return Err(format!("pattern hash mismatch: {}", revision.pattern_id));
    }
    let pattern = decode_pattern_swatch(&bytes)?;
    if pattern.len() != revision.path_count {
        return Err(format!("revision path count mismatch: {id}"));
    }
    for path in pattern.keys() {
        validate_stored_repo_path(path)?;
    }
    Ok(pattern)
}
fn revision_parents(root: &Path, id: &str) -> Result<Vec<String>, String> {
    verify_swatch(root, id, "revision")?;
    let revision: Revision = serde_json::from_slice(&get_swatch(root, id)?).map_err(display)?;
    Ok(revision.parents)
}
fn ancestor_distances(root: &Path, start: &str) -> Result<BTreeMap<String, usize>, String> {
    let mut distances = BTreeMap::new();
    let mut queue = vec![(start.to_owned(), 0usize)];
    while let Some((id, distance)) = queue.pop() {
        if distances.get(&id).is_some_and(|known| *known <= distance) {
            continue;
        }
        distances.insert(id.clone(), distance);
        for parent in revision_parents(root, &id)? {
            queue.push((parent, distance + 1));
        }
    }
    Ok(distances)
}
fn weave_base(
    root: &Path,
    workloom_side: &str,
    thread_side: &str,
) -> Result<Option<String>, String> {
    let workloom_ancestors = ancestor_distances(root, workloom_side)?;
    let thread_ancestors = ancestor_distances(root, thread_side)?;
    Ok(workloom_ancestors
        .iter()
        .filter_map(|(id, workloom_distance)| {
            thread_ancestors
                .get(id)
                .map(|thread_distance| (id, workloom_distance + thread_distance))
        })
        .min_by(|(left_id, left_distance), (right_id, right_distance)| {
            left_distance
                .cmp(right_distance)
                .then_with(|| left_id.cmp(right_id))
        })
        .map(|(id, _)| id.clone()))
}
fn weave_patterns(
    root: &Path,
    base: &Pattern,
    workloom_side: &Pattern,
    thread_side: &Pattern,
    persist_text: bool,
    transient_file_ids: &BTreeMap<String, Vec<u8>>,
    swatch_batch: &mut Option<SwatchStoreBatch<'_>>,
) -> Result<(Pattern, Vec<String>, Vec<String>), String> {
    let paths: BTreeSet<_> = base
        .keys()
        .chain(workloom_side.keys())
        .chain(thread_side.keys())
        .cloned()
        .collect();
    let mut woven = Pattern::new();
    let mut conflicts = Vec::new();
    let mut text_weaves = Vec::new();
    for path in paths {
        let base_entry = base.get(&path);
        let workloom_entry = workloom_side.get(&path);
        let thread_entry = thread_side.get(&path);
        let result = if workloom_entry == thread_entry {
            workloom_entry.cloned()
        } else if workloom_entry == base_entry {
            thread_entry.cloned()
        } else if thread_entry == base_entry {
            workloom_entry.cloned()
        } else if let Some(weaved) = weave_text_entries(
            root,
            base_entry,
            workloom_entry,
            thread_entry,
            persist_text,
            transient_file_ids,
            swatch_batch,
        )? {
            text_weaves.push(path.clone());
            Some(weaved)
        } else {
            conflicts.push(path.clone());
            continue;
        };
        if let Some(entry) = result {
            woven.insert(path, entry);
        }
    }
    Ok((woven, conflicts, text_weaves))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TextEdit {
    start: usize,
    end: usize,
    replacement: Vec<String>,
}

#[derive(Clone, Serialize)]
struct TextConflictHunk {
    id: String,
    base_lines: [usize; 2],
    base: String,
    workloom: String,
    thread: String,
}

fn weave_text_entries(
    root: &Path,
    base: Option<&Entry>,
    workloom_side: Option<&Entry>,
    thread_side: Option<&Entry>,
    persist: bool,
    transient_file_ids: &BTreeMap<String, Vec<u8>>,
    swatch_batch: &mut Option<SwatchStoreBatch<'_>>,
) -> Result<Option<Entry>, String> {
    let (Some(base), Some(workloom_side), Some(thread_side)) = (base, workloom_side, thread_side)
    else {
        return Ok(None);
    };
    if base.kind != "file"
        || workloom_side.kind != "file"
        || thread_side.kind != "file"
        || base.executable != workloom_side.executable
        || base.executable != thread_side.executable
    {
        return Ok(None);
    }
    let base_bytes = read_swatch_or_transient(root, &base.file_id, transient_file_ids)?;
    let workloom_bytes =
        read_swatch_or_transient(root, &workloom_side.file_id, transient_file_ids)?;
    let thread_bytes = read_swatch_or_transient(root, &thread_side.file_id, transient_file_ids)?;
    let Some(weaved) = weave_text_bytes(&base_bytes, &workloom_bytes, &thread_bytes) else {
        return Ok(None);
    };
    let file_id = if persist {
        swatch_batch
            .as_mut()
            .ok_or("weave output swatch batch is missing")?
            .put("file", &weaved)?
    } else {
        swatch_id("file", &weaved)
    };
    Ok(Some(Entry {
        file_id,
        kind: "file".into(),
        executable: base.executable,
    }))
}

fn read_swatch_or_transient(
    root: &Path,
    id: &str,
    transient_file_ids: &BTreeMap<String, Vec<u8>>,
) -> Result<Vec<u8>, String> {
    transient_file_ids
        .get(id)
        .cloned()
        .map(Ok)
        .unwrap_or_else(|| get_swatch(root, id))
}

const MAX_TEXT_EDIT_WORK: usize = 4_000_000;

fn weave_text_bytes(base: &[u8], workloom_side: &[u8], thread_side: &[u8]) -> Option<Vec<u8>> {
    let base = std::str::from_utf8(base).ok()?;
    let workloom_side = std::str::from_utf8(workloom_side).ok()?;
    let thread_side = std::str::from_utf8(thread_side).ok()?;
    if base.contains('\0') || workloom_side.contains('\0') || thread_side.contains('\0') {
        return None;
    }
    let base: Vec<String> = base.split_inclusive('\n').map(str::to_owned).collect();
    let workloom_side: Vec<String> = workloom_side
        .split_inclusive('\n')
        .map(str::to_owned)
        .collect();
    let thread_side: Vec<String> = thread_side
        .split_inclusive('\n')
        .map(str::to_owned)
        .collect();
    let mut edits = line_edits(&base, &workloom_side, MAX_TEXT_EDIT_WORK)?;
    let thread_edits = line_edits(&base, &thread_side, MAX_TEXT_EDIT_WORK)?;
    for thread_edit in thread_edits {
        let mut duplicate = false;
        for workloom_edit in &edits {
            if workloom_edit == &thread_edit {
                duplicate = true;
                break;
            }
            if text_edits_overlap(workloom_edit, &thread_edit) {
                return None;
            }
        }
        if !duplicate {
            edits.push(thread_edit);
        }
    }
    edits.sort_by(|left, right| left.start.cmp(&right.start).then(left.end.cmp(&right.end)));
    let mut weaved = Vec::new();
    let mut cursor = 0;
    for edit in edits {
        if edit.start < cursor || edit.end > base.len() {
            return None;
        }
        weaved.extend(base[cursor..edit.start].iter().cloned());
        weaved.extend(edit.replacement);
        cursor = edit.end;
    }
    weaved.extend(base[cursor..].iter().cloned());
    Some(weaved.concat().into_bytes())
}

fn line_edits<T: AsRef<str> + Eq>(
    base: &[T],
    side: &[T],
    max_cells: usize,
) -> Option<Vec<TextEdit>> {
    let prefix = base
        .iter()
        .zip(side)
        .take_while(|(base_line, side_line)| base_line == side_line)
        .count();
    let remaining_base = &base[prefix..];
    let remaining_side = &side[prefix..];
    let shared_suffix = remaining_base
        .iter()
        .rev()
        .zip(remaining_side.iter().rev())
        .take_while(|(base_line, side_line)| base_line == side_line)
        .count();
    let base_core = &remaining_base[..remaining_base.len() - shared_suffix];
    let side_core = &remaining_side[..remaining_side.len() - shared_suffix];
    if base_core.is_empty() && side_core.is_empty() {
        return Some(Vec::new());
    }

    // Myers' shortest-edit search keeps sparse changes in long files cheap. Store
    // each diagonal frontier compactly so memory follows the edit distance rather
    // than the product of the file lengths. Bound both frontier storage and work;
    // a pathological diff still falls back to a path conflict.
    fn frontier_value(frontier: &[isize], depth: usize, diagonal: isize) -> isize {
        let slot = ((diagonal + depth as isize) / 2) as usize;
        frontier.get(slot).copied().unwrap_or(-1)
    }

    let max_depth = base_core.len().checked_add(side_core.len())?;
    let mut frontier_history: Vec<Vec<isize>> = Vec::new();
    let mut stored_frontier_cells = 0usize;
    let mut work = 0usize;
    let mut found_depth = None;
    for depth in 0..=max_depth {
        let frontier_len = depth.checked_mul(2)?.checked_add(1)?;
        if stored_frontier_cells.checked_add(frontier_len)? > max_cells {
            return None;
        }
        let mut frontier = Vec::with_capacity(frontier_len);
        if depth == 0 {
            let mut base_index = 0usize;
            let mut side_index = 0usize;
            while base_index < base_core.len()
                && side_index < side_core.len()
                && base_core[base_index] == side_core[side_index]
            {
                work = work.checked_add(1)?;
                if work > max_cells {
                    return None;
                }
                base_index += 1;
                side_index += 1;
            }
            frontier.push(base_index as isize);
            if base_index == base_core.len() && side_index == side_core.len() {
                found_depth = Some(depth);
            }
        } else {
            let previous = frontier_history.last()?;
            let previous_depth = depth - 1;
            for diagonal in (-(depth as isize)..=depth as isize).step_by(2) {
                work = work.checked_add(1)?;
                if work > max_cells {
                    return None;
                }
                let mut base_index = if diagonal == -(depth as isize)
                    || (diagonal != depth as isize
                        && frontier_value(previous, previous_depth, diagonal - 1)
                            < frontier_value(previous, previous_depth, diagonal + 1))
                {
                    frontier_value(previous, previous_depth, diagonal + 1)
                } else {
                    frontier_value(previous, previous_depth, diagonal - 1) + 1
                };
                if base_index < 0 {
                    base_index = 0;
                }
                let mut side_index = base_index - diagonal;
                while base_index < base_core.len() as isize
                    && side_index >= 0
                    && side_index < side_core.len() as isize
                    && base_core[base_index as usize] == side_core[side_index as usize]
                {
                    work = work.checked_add(1)?;
                    if work > max_cells {
                        return None;
                    }
                    base_index += 1;
                    side_index += 1;
                }
                frontier.push(base_index);
                if base_index >= base_core.len() as isize && side_index >= side_core.len() as isize
                {
                    found_depth = Some(depth);
                    break;
                }
            }
        }
        stored_frontier_cells = stored_frontier_cells.checked_add(frontier.len())?;
        frontier_history.push(frontier);
        if found_depth.is_some() {
            break;
        }
    }
    let found_depth = found_depth?;
    let (mut base_index, mut side_index) = (base_core.len() as isize, side_core.len() as isize);
    let mut matches = Vec::new();
    for depth in (1..=found_depth).rev() {
        let previous = &frontier_history[depth - 1];
        let previous_depth = depth - 1;
        let diagonal = base_index - side_index;
        let previous_diagonal = if diagonal == -(depth as isize)
            || (diagonal != depth as isize
                && frontier_value(previous, previous_depth, diagonal - 1)
                    < frontier_value(previous, previous_depth, diagonal + 1))
        {
            diagonal + 1
        } else {
            diagonal - 1
        };
        let previous_base = frontier_value(previous, previous_depth, previous_diagonal);
        let previous_side = previous_base - previous_diagonal;
        while base_index > previous_base && side_index > previous_side {
            matches.push(((base_index - 1) as usize, (side_index - 1) as usize));
            base_index -= 1;
            side_index -= 1;
        }
        base_index = previous_base;
        side_index = previous_side;
    }
    while base_index > 0 && side_index > 0 {
        matches.push(((base_index - 1) as usize, (side_index - 1) as usize));
        base_index -= 1;
        side_index -= 1;
    }
    matches.reverse();
    let mut edits = Vec::new();
    let (mut base_cursor, mut side_cursor) = (0, 0);
    for (base_match, side_match) in matches {
        if base_cursor < base_match || side_cursor < side_match {
            edits.push(TextEdit {
                start: prefix + base_cursor,
                end: prefix + base_match,
                replacement: side_core[side_cursor..side_match]
                    .iter()
                    .map(|line| line.as_ref().to_owned())
                    .collect(),
            });
        }
        base_cursor = base_match + 1;
        side_cursor = side_match + 1;
    }
    if base_cursor < base_core.len() || side_cursor < side_core.len() {
        edits.push(TextEdit {
            start: prefix + base_cursor,
            end: prefix + base_core.len(),
            replacement: side_core[side_cursor..]
                .iter()
                .map(|line| line.as_ref().to_owned())
                .collect(),
        });
    }
    Some(edits)
}

fn text_edits_overlap(left: &TextEdit, right: &TextEdit) -> bool {
    match (left.start == left.end, right.start == right.end) {
        (true, true) => left.start == right.start,
        (true, false) => left.start > right.start && left.start < right.end,
        (false, true) => right.start > left.start && right.start < left.end,
        (false, false) => left.start < right.end && right.start < left.end,
    }
}

fn text_edit_in_span(edit: &TextEdit, start: usize, end: usize) -> bool {
    if edit.start == edit.end {
        if start == end {
            edit.start == start
        } else {
            edit.start >= start && edit.start < end
        }
    } else {
        edit.start >= start && edit.end <= end
    }
}

fn text_conflict_hunks(
    root: &Path,
    base: Option<&Entry>,
    workloom_side: Option<&Entry>,
    thread_side: Option<&Entry>,
) -> Result<Option<Vec<TextConflictHunk>>, String> {
    let (Some(base_entry), Some(workloom_entry), Some(thread_entry)) =
        (base, workloom_side, thread_side)
    else {
        return Ok(None);
    };
    if [base_entry, workloom_entry, thread_entry]
        .iter()
        .any(|entry| entry.kind != "file")
        || base_entry.executable != workloom_entry.executable
        || base_entry.executable != thread_entry.executable
    {
        return Ok(None);
    }
    let base_bytes = get_swatch(root, &base_entry.file_id)?;
    let workloom_bytes = get_swatch(root, &workloom_entry.file_id)?;
    let thread_bytes = get_swatch(root, &thread_entry.file_id)?;
    let (Some(base_text), Some(workloom_text), Some(thread_text)) = (
        std::str::from_utf8(&base_bytes).ok(),
        std::str::from_utf8(&workloom_bytes).ok(),
        std::str::from_utf8(&thread_bytes).ok(),
    ) else {
        return Ok(None);
    };
    if base_text.contains('\0') || workloom_text.contains('\0') || thread_text.contains('\0') {
        return Ok(None);
    }
    let base_lines: Vec<String> = base_text.split_inclusive('\n').map(str::to_owned).collect();
    let workloom_lines: Vec<String> = workloom_text
        .split_inclusive('\n')
        .map(str::to_owned)
        .collect();
    let thread_lines: Vec<String> = thread_text
        .split_inclusive('\n')
        .map(str::to_owned)
        .collect();
    let Some(workloom_edits) = line_edits(&base_lines, &workloom_lines, MAX_TEXT_EDIT_WORK) else {
        return Ok(None);
    };
    let Some(thread_edits) = line_edits(&base_lines, &thread_lines, MAX_TEXT_EDIT_WORK) else {
        return Ok(None);
    };

    let mut visited_workloom = BTreeSet::new();
    let mut visited_thread = BTreeSet::new();
    let mut spans = Vec::new();
    for workloom_index in 0..workloom_edits.len() {
        if visited_workloom.contains(&workloom_index)
            || !thread_edits
                .iter()
                .any(|edit| text_edits_overlap(&workloom_edits[workloom_index], edit))
        {
            continue;
        }
        let mut workloom_group = BTreeSet::from([workloom_index]);
        let mut thread_group = BTreeSet::new();
        loop {
            let old_lengths = (workloom_group.len(), thread_group.len());
            for (index, edit) in thread_edits.iter().enumerate() {
                if workloom_group
                    .iter()
                    .any(|work_index| text_edits_overlap(&workloom_edits[*work_index], edit))
                {
                    thread_group.insert(index);
                }
            }
            for (index, edit) in workloom_edits.iter().enumerate() {
                if thread_group
                    .iter()
                    .any(|thread_index| text_edits_overlap(edit, &thread_edits[*thread_index]))
                {
                    workloom_group.insert(index);
                }
            }
            if old_lengths == (workloom_group.len(), thread_group.len()) {
                break;
            }
        }
        visited_workloom.extend(workloom_group.iter().copied());
        visited_thread.extend(thread_group.iter().copied());
        let start = workloom_group
            .iter()
            .map(|index| workloom_edits[*index].start)
            .chain(thread_group.iter().map(|index| thread_edits[*index].start))
            .min()
            .unwrap_or_default();
        let end = workloom_group
            .iter()
            .map(|index| workloom_edits[*index].end)
            .chain(thread_group.iter().map(|index| thread_edits[*index].end))
            .max()
            .unwrap_or(start);
        spans.push((start, end));
    }
    spans.sort_unstable();
    let mut hunks = Vec::new();
    for (start, end) in spans {
        let workloom = render_edit_region(&base_lines, start, end, &workloom_edits)
            .ok_or("could not construct Workloom hunk alternative")?;
        let thread = render_edit_region(&base_lines, start, end, &thread_edits)
            .ok_or("could not construct thread hunk alternative")?;
        let base = base_lines[start..end].concat();
        let identity =
            serde_json::to_vec(&(start, end, &base, &workloom, &thread)).map_err(display)?;
        hunks.push(TextConflictHunk {
            id: format!("hunk-{}", &swatch_id("weave-hunk", &identity)[..16]),
            base_lines: [start, end],
            base,
            workloom,
            thread,
        });
    }
    Ok((!hunks.is_empty()).then_some(hunks))
}

fn render_edit_region(
    base: &[String],
    start: usize,
    end: usize,
    edits: &[TextEdit],
) -> Option<String> {
    let mut selected: Vec<_> = edits
        .iter()
        .filter(|edit| text_edit_in_span(edit, start, end))
        .collect();
    selected.sort_by(|left, right| left.start.cmp(&right.start).then(left.end.cmp(&right.end)));
    let mut cursor = start;
    let mut lines = Vec::new();
    for edit in selected {
        if edit.start < cursor || edit.end > end {
            return None;
        }
        lines.extend(base[cursor..edit.start].iter().cloned());
        lines.extend(edit.replacement.iter().cloned());
        cursor = edit.end;
    }
    lines.extend(base[cursor..end].iter().cloned());
    Some(lines.concat())
}

fn weave_text_with_hunk_choices(
    root: &Path,
    base: &Entry,
    workloom_side: &Entry,
    thread_side: &Entry,
    choices: &BTreeMap<String, String>,
) -> Result<Option<Vec<u8>>, String> {
    let (Some(hunks), Some(base_text), Some(workloom_text), Some(thread_text)) = (
        text_conflict_hunks(root, Some(base), Some(workloom_side), Some(thread_side))?,
        std::str::from_utf8(&get_swatch(root, &base.file_id)?)
            .ok()
            .map(str::to_owned),
        std::str::from_utf8(&get_swatch(root, &workloom_side.file_id)?)
            .ok()
            .map(str::to_owned),
        std::str::from_utf8(&get_swatch(root, &thread_side.file_id)?)
            .ok()
            .map(str::to_owned),
    ) else {
        return Ok(None);
    };
    let base_lines: Vec<String> = base_text.split_inclusive('\n').map(str::to_owned).collect();
    let workloom_lines: Vec<String> = workloom_text
        .split_inclusive('\n')
        .map(str::to_owned)
        .collect();
    let thread_lines: Vec<String> = thread_text
        .split_inclusive('\n')
        .map(str::to_owned)
        .collect();
    let (Some(workloom_edits), Some(thread_edits)) = (
        line_edits(&base_lines, &workloom_lines, MAX_TEXT_EDIT_WORK),
        line_edits(&base_lines, &thread_lines, MAX_TEXT_EDIT_WORK),
    ) else {
        return Ok(None);
    };
    if hunks.iter().any(|hunk| !choices.contains_key(&hunk.id)) {
        return Ok(None);
    }
    let conflicted_spans: Vec<_> = hunks
        .iter()
        .map(|hunk| (hunk.base_lines[0], hunk.base_lines[1]))
        .collect();
    let mut edits: Vec<TextEdit> = workloom_edits
        .iter()
        .chain(thread_edits.iter())
        .filter(|edit| {
            !conflicted_spans
                .iter()
                .any(|(start, end)| text_edit_in_span(edit, *start, *end))
        })
        .cloned()
        .collect();
    for hunk in &hunks {
        let choice = choices[&hunk.id].as_str();
        if let Some(text) = choice.strip_prefix("text:") {
            edits.push(TextEdit {
                start: hunk.base_lines[0],
                end: hunk.base_lines[1],
                replacement: text.split_inclusive('\n').map(str::to_owned).collect(),
            });
            continue;
        }
        let selected = match choice {
            "base" => continue,
            "workloom" => &workloom_edits,
            "thread" => &thread_edits,
            _ => {
                return Err(format!(
                    "unsupported hunk choice '{choice}' for {}",
                    hunk.id
                ))
            }
        };
        edits.extend(
            selected
                .iter()
                .filter(|edit| text_edit_in_span(edit, hunk.base_lines[0], hunk.base_lines[1]))
                .cloned(),
        );
    }
    edits.sort_by(|left, right| left.start.cmp(&right.start).then(left.end.cmp(&right.end)));
    let mut unique = Vec::new();
    for edit in edits {
        if unique.last() == Some(&edit) {
            continue;
        }
        if unique
            .last()
            .is_some_and(|previous: &TextEdit| text_edits_overlap(previous, &edit))
        {
            return Ok(None);
        }
        unique.push(edit);
    }
    let mut weaved = Vec::new();
    let mut cursor = 0;
    for edit in unique {
        if edit.start < cursor || edit.end > base_lines.len() {
            return Ok(None);
        }
        weaved.extend(base_lines[cursor..edit.start].iter().cloned());
        weaved.extend(edit.replacement);
        cursor = edit.end;
    }
    weaved.extend(base_lines[cursor..].iter().cloned());
    Ok(Some(weaved.concat().into_bytes()))
}
fn verify_revision_pattern(root: &Path, id: &str) -> Result<(), String> {
    revision_and_pattern(root, id).map(|_| ())
}

fn revision_and_pattern(root: &Path, id: &str) -> Result<(Revision, Pattern), String> {
    verify_swatch(root, id, "revision")?;
    let revision: Revision = serde_json::from_slice(&get_swatch(root, id)?).map_err(display)?;
    let pattern = read_pattern_swatch(root, &revision.pattern_id)?;
    if pattern.len() != revision.path_count {
        return Err(format!("revision path count mismatch: {id}"));
    }
    Ok((revision, pattern))
}

fn read_pattern_swatch(root: &Path, id: &str) -> Result<Pattern, String> {
    let bytes = get_swatch(root, id)?;
    if swatch_id("pattern", &bytes) != id {
        return Err(format!("pattern hash mismatch: {id}"));
    }
    let pattern = decode_pattern_swatch(&bytes)?;
    for path in pattern.keys() {
        validate_repo_path(path)?;
    }
    for entry in pattern.values() {
        verify_swatch(root, &entry.file_id, &entry.kind)?;
    }
    Ok(pattern)
}

fn complete_pending_loom_update(root: &Path, pending: &PendingLoomUpdate) -> Result<(), String> {
    apply_loom_update(root, pending)?;
    let operation = if pending.seam_kind.is_empty() {
        if pending.source == pending.target {
            "loom-sync"
        } else {
            "thread-activate"
        }
    } else {
        pending.seam_kind.as_str()
    };
    if operation == "loom-sync" {
        crashpoint("loom-update-sync");
    }
    atomic_write(&root.join("active-thread"), pending.target.as_bytes())?;
    crashpoint("loom-update-active");
    let mut event = serde_json::json!({
        "schema_version": 1,
        "operation": operation,
        "source_thread": pending.source,
        "target_thread": pending.target,
        "source_revision": pending.source_revision,
        "target_revision": pending.target_revision,
        "timestamp": pending.timestamp,
    });
    if let Some(undo_of) = pending.undo_of_seam_id.as_deref() {
        event["undo_of"] = serde_json::json!(undo_of);
    }
    if operation == "loom-sync" {
        let result_pattern = pending
            .result_pattern
            .as_ref()
            .ok_or("Workloom sync journal has no result pattern")?;
        let result_pending = pending
            .pending_changes
            .as_ref()
            .ok_or("Workloom sync journal has no pending changes")?;
        event["recovery_loom_mark"] = serde_json::json!(pending.recovery_loom_mark);
        event["result_pattern_id"] = serde_json::json!(pattern_swatch_id(result_pattern)?);
        event["result_pending_changes_id"] = serde_json::json!(pending_changes_id(result_pending)?);
        event["stitch_run_ids"] = serde_json::json!(pending.stitch_runs);
    }
    add_workloom_identity(root, &mut event)?;
    write_seam_event(root, &event)?;
    crashpoint("loom-update-seam");
    let journal = root.join("pending-loom-update.json");
    if journal.exists() {
        fs::remove_file(journal).map_err(display)?;
    }
    crashpoint("loom-update-cleanup");
    Ok(())
}

fn apply_loom_update(root: &Path, pending: &PendingLoomUpdate) -> Result<(), String> {
    let old = if let Some(pattern) = pending.source_pattern.as_ref() {
        pattern.clone()
    } else if let Some(id) = pending.source_revision.as_deref() {
        pattern_for_revision(root, id)?
    } else if !root.join("loom-state.json").exists() && !root.join("loom-revision").exists() {
        pattern_for_thread(root, &pending.source)?
    } else {
        Pattern::new()
    };
    let target_revision = pending
        .target_revision
        .clone()
        .or(revision_for_thread(root, &pending.target)?);
    let new = if let Some(pattern) = pending.result_pattern.as_ref() {
        pattern.clone()
    } else {
        target_revision
            .as_deref()
            .map(|id| pattern_for_revision(root, id))
            .transpose()?
            .unwrap_or_default()
    };
    apply_pattern(root, &old, &new)?;
    let pending_changes = pending
        .pending_changes
        .clone()
        .unwrap_or(read_pending_changes(root)?);
    set_workloom_state(root, target_revision, pending_changes)?;
    crashpoint("loom-update-state");
    Ok(())
}
fn apply_pattern(root: &Path, old: &Pattern, new: &Pattern) -> Result<(), String> {
    apply_pattern_with_io_fault(root, old, new, None)
}

fn apply_pattern_with_io_fault(
    root: &Path,
    old: &Pattern,
    new: &Pattern,
    entry_io_fault: Option<&str>,
) -> Result<(), String> {
    let loom_root = root.parent().ok_or("invalid repository path")?;
    for (path, entry) in old {
        let replacement = new.get(path);
        let replacement_needs_removal = replacement.map_or(true, |replacement| {
            replacement.kind != entry.kind || cfg!(windows)
        });
        if replacement != Some(entry) && replacement_needs_removal {
            let full = loom_root.join(path);
            match fs::remove_file(&full) {
                Ok(()) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    // During restore replay, the target shape may already have replaced
                    // this path or one of its parents with the opposite file/directory kind.
                }
                Err(_error)
                    if fs::symlink_metadata(&full)
                        .map(|metadata| metadata.file_type().is_dir())
                        .unwrap_or(false) =>
                {
                    // Some platforms report a generic permission error when removing a directory
                    // through the file-removal API. Keep the directory as a parent for new paths.
                }
                Err(error) => return Err(display(error)),
            }
            remove_empty_parents(loom_root, full.parent());
            crashpoint("loom-update-remove");
        }
    }
    for (path, entry) in new {
        validate_repo_path(path)?;
        if old.get(path) == Some(entry) {
            continue;
        }
        let full = loom_root.join(path);
        if !old.contains_key(path) {
            if let Some(actual) = read_loom_entry(&full)? {
                if actual.1 != entry.kind
                    || swatch_id(&actual.1, &actual.0) != entry.file_id
                    || actual.2 != entry.executable
                {
                    return Err(format!(
                        "loom update stopped to protect an unrecorded file: {path}"
                    ));
                }
                continue;
            }
        }
        create_safe_parents(loom_root, Path::new(path))?;
        let bytes = get_swatch(root, &entry.file_id)?;
        if entry.kind == "symlink" {
            if let Some(fault_name) = entry_io_fault {
                atomic_symlink_with_io_fault(&full, &bytes, fault_name)?;
            } else {
                atomic_symlink(&full, &bytes)?;
            }
        } else if entry.kind == "file" {
            if let Some(fault_name) = entry_io_fault {
                atomic_write_with_io_fault(&full, &bytes, fault_name)?;
            } else {
                atomic_write(&full, &bytes)?;
            }
            if set_executable(&full, entry.executable)? {
                fs::File::open(&full)
                    .map_err(display)?
                    .sync_all()
                    .map_err(display)?;
            }
        } else {
            return Err(format!(
                "unsupported pattern entry type '{}' at {path}",
                entry.kind
            ));
        }
        crashpoint("loom-update-write");
    }
    Ok(())
}
fn materialize_workloom_pattern(
    root: &Path,
    pattern: &Pattern,
    source_workloom: Option<&Path>,
) -> Result<(), String> {
    let loom_root = root.parent().ok_or("invalid Workloom path")?;
    let trace_durability = env::var_os("PATCHWORK_TRACE_DURABILITY").is_some();
    let mut directories = BTreeSet::from([loom_root.to_path_buf()]);
    let mut single_files = Vec::new();
    let mut files_to_sync = Vec::new();
    let source_workloom = if workloom_source_reuse_enabled()? {
        source_workloom.and_then(|path| fs::canonicalize(path).ok())
    } else {
        None
    };
    let mut source_observations = LoomObservationCache::default();
    let mut source_observations_loaded = false;
    let mut source_files = Vec::new();
    let mut packed_reader: Option<swatches::WorkloomSwatchReader> = None;
    for (path, entry) in pattern {
        validate_repo_path(path)?;
        let full = loom_root.join(path);
        create_safe_parents(loom_root, Path::new(path))?;
        let mut parent = full.parent();
        while let Some(directory) = parent {
            directories.insert(directory.to_path_buf());
            if directory == loom_root {
                break;
            }
            parent = directory.parent();
        }
        let legacy_path = root
            .join("swatches/singles")
            .join(&entry.file_id[..2])
            .join(&entry.file_id[2..]);
        let legacy_swatch_path = root
            .join("objects")
            .join(&entry.file_id[..2])
            .join(&entry.file_id[2..]);
        let swatch_path = find_single_swatch_path(root, &entry.file_id).unwrap_or_else(|| {
            if legacy_path.is_file() {
                legacy_path
            } else {
                legacy_swatch_path
            }
        });
        if entry.kind == "symlink" {
            let bytes = get_swatch(root, &entry.file_id)?;
            if swatch_id("symlink", &bytes) != entry.file_id {
                return Err(format!(
                    "symlink swatch hash mismatch while creating Workloom: {path}"
                ));
            }
            atomic_symlink(&full, &bytes)?;
        } else if entry.kind == "file" {
            if swatch_path.is_file() {
                single_files.push(SingleWorkloomFile {
                    id: entry.file_id.clone(),
                    source: swatch_path,
                    destination: full,
                    executable: entry.executable,
                });
            } else {
                if let Some(source_workloom_path) = source_workloom.as_ref() {
                    if !source_observations_loaded {
                        source_observations =
                            read_loom_observations(&source_workloom_path.join(".patchwork"));
                        source_observations_loaded = true;
                    }
                    source_files.push(SourceWorkloomFile {
                        relative_path: path.to_owned(),
                        file_id: entry.file_id.clone(),
                        destination: full,
                        executable: entry.executable,
                        observation: source_observations.paths.get(path).cloned(),
                    });
                    continue;
                }
                if packed_reader.is_none() {
                    packed_reader = Some(swatches::WorkloomSwatchReader::new(root)?);
                }
                if !packed_reader
                    .as_mut()
                    .expect("packed reader initialized")
                    .copy_to_workloom_file(&entry.file_id, &full, false)?
                {
                    return Err(format!("file swatch not found: {}", entry.file_id));
                }
                set_executable(&full, entry.executable)?;
                files_to_sync.push(full);
            }
        } else {
            return Err(format!(
                "unsupported pattern entry type '{}' at {path}",
                entry.kind
            ));
        }
    }
    if let Some(source_workloom) = source_workloom {
        let materialized = materialize_workloom_source_files(&source_workloom, &source_files)?;
        for (file, used_source) in source_files.iter().zip(materialized) {
            if used_source {
                files_to_sync.push(file.destination.clone());
                continue;
            }
            if packed_reader.is_none() {
                packed_reader = Some(swatches::WorkloomSwatchReader::new(root)?);
            }
            if !packed_reader
                .as_mut()
                .expect("packed reader initialized")
                .copy_to_workloom_file(&file.file_id, &file.destination, false)?
            {
                return Err(format!("file swatch not found: {}", file.relative_path));
            }
            set_executable(&file.destination, file.executable)?;
            files_to_sync.push(file.destination.clone());
        }
    }
    files_to_sync.extend(materialize_single_workloom_files(
        &single_files,
        trace_durability,
    )?);
    if io_fault_matches(Some("loom-create-materialize"), "file-sync") {
        return Err(injected_io_failure(
            "loom-create-materialize",
            "file-sync",
            "injected filesystem file-sync failure",
        ));
    }
    sync_workloom_files(&files_to_sync, trace_durability)?;
    for directory in directories.iter().rev() {
        if io_fault_matches(Some("loom-create-materialize"), "parent-sync") {
            return Err(injected_post_publication_io_failure(
                "loom-create-materialize",
                "parent-sync",
            ));
        }
        sync_directory(directory)?;
    }
    Ok(())
}

fn workloom_source_reuse_enabled() -> Result<bool, String> {
    match env::var("PATCHWORK_EXPERIMENTAL_LOOM_SOURCE_REUSE") {
        Ok(value) => parse_workloom_source_reuse_setting(Some(&value)),
        Err(env::VarError::NotPresent) => parse_workloom_source_reuse_setting(None),
        Err(error) => Err(error.to_string()),
    }
}

fn parse_workloom_source_reuse_setting(value: Option<&str>) -> Result<bool, String> {
    match value {
        None | Some("on") => Ok(true),
        Some("off") => Ok(false),
        Some(_) => Err("PATCHWORK_EXPERIMENTAL_LOOM_SOURCE_REUSE must be 'on' or 'off'".to_owned()),
    }
}

struct SourceWorkloomFile {
    relative_path: String,
    file_id: String,
    destination: PathBuf,
    executable: bool,
    observation: Option<LoomPathObservation>,
}

fn materialize_workloom_source_files(
    source_root: &Path,
    files: &[SourceWorkloomFile],
) -> Result<Vec<bool>, String> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let workers = workloom_materialization_worker_count(files.len(), 8)?;
    if workers == 1 {
        return files
            .iter()
            .map(|file| materialize_workloom_source_file(source_root, file))
            .collect();
    }
    let chunk_size = files.len().div_ceil(workers);
    std::thread::scope(|scope| -> Result<Vec<bool>, String> {
        let handles = files
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .map(|file| materialize_workloom_source_file(source_root, file))
                        .collect::<Result<Vec<_>, _>>()
                })
            })
            .collect::<Vec<_>>();
        let mut results = Vec::with_capacity(files.len());
        for handle in handles {
            results.extend(
                handle
                    .join()
                    .map_err(|_| "Workloom source materialization worker panicked".to_owned())??,
            );
        }
        Ok(results)
    })
}

fn materialize_workloom_source_file(
    source_root: &Path,
    file: &SourceWorkloomFile,
) -> Result<bool, String> {
    let source = source_root.join(&file.relative_path);
    let source_metadata = match fs::symlink_metadata(&source) {
        Ok(metadata) if metadata.file_type().is_file() => metadata,
        Ok(_) => return Ok(false),
        Err(_) => return Ok(false),
    };
    let source = match fs::canonicalize(&source) {
        Ok(path) if path.starts_with(source_root) => path,
        _ => return Ok(false),
    };
    let source_stamp = loom_file_stamp(&source, &source_metadata);
    let cached_source_is_verified = file.observation.as_ref().is_some_and(|observation| {
        observation.stamp.byte_length >= WORKLOOM_OBSERVATION_REUSE_MIN_BYTES
            && source_stamp.as_ref() == Some(&observation.stamp)
            && observation.swatch_id == file.file_id
            && observation.stamp.executable == file.executable
    });
    if clone_or_copy_file(&source, &file.destination).is_err() {
        let _ = fs::remove_file(&file.destination);
        return Ok(false);
    }
    if cached_source_is_verified {
        let unchanged = fs::symlink_metadata(&source)
            .ok()
            .filter(|metadata| metadata.file_type().is_file())
            .and_then(|metadata| loom_file_stamp(&source, &metadata))
            == source_stamp;
        if unchanged {
            set_executable(&file.destination, file.executable)?;
            return Ok(true);
        }
    }
    let copied_id = fs::File::open(&file.destination)
        .map_err(display)
        .and_then(|copy| swatch_id_reader("file", copy));
    if !matches!(copied_id, Ok(ref actual) if actual == &file.file_id) {
        let _ = fs::remove_file(&file.destination);
        return Ok(false);
    }
    set_executable(&file.destination, file.executable)?;
    Ok(true)
}

struct SingleWorkloomFile {
    id: String,
    source: PathBuf,
    destination: PathBuf,
    executable: bool,
}

fn materialize_single_workloom_file(
    file: &SingleWorkloomFile,
    trace_durability: bool,
) -> Result<Option<PathBuf>, String> {
    let verify_started = Instant::now();
    let stored = fs::read(&file.source).map_err(display)?;
    let (payload, compressed) = decode_single_swatch_payload(&file.id, &stored)?;
    if swatch_id("file", &payload) != file.id {
        return Err(format!(
            "file swatch hash mismatch while creating Workloom: {}",
            file.destination.display()
        ));
    }
    trace_workloom_materialization(trace_durability, "swatch-verify", verify_started.elapsed());
    let clone_started = Instant::now();
    if io_fault_matches(Some("loom-create-materialize"), "write") {
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file.destination)
            .map_err(display)?;
        let partial_length = payload.len() / 2;
        output
            .write_all(&payload[..partial_length])
            .map_err(display)?;
        output.flush().map_err(display)?;
        return Err(injected_io_failure(
            "loom-create-materialize",
            "write",
            "injected filesystem write failure",
        ));
    }
    if compressed {
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file.destination)
            .map_err(display)?;
        output.write_all(&payload).map_err(display)?;
        drop(output);
        set_executable(&file.destination, file.executable)?;
        trace_workloom_materialization(trace_durability, "inflate", clone_started.elapsed());
        crashpoint("loom-create-materialize-file");
        return Ok(Some(file.destination.clone()));
    }
    let cloned = clone_or_copy_file(&file.source, &file.destination)?;
    trace_workloom_materialization(
        trace_durability,
        if cloned { "clone" } else { "copy" },
        clone_started.elapsed(),
    );
    let mode_changed = set_executable(&file.destination, file.executable)?;
    crashpoint("loom-create-materialize-file");
    Ok((!cloned || mode_changed).then(|| file.destination.clone()))
}

fn materialize_single_workloom_files(
    files: &[SingleWorkloomFile],
    trace_durability: bool,
) -> Result<Vec<PathBuf>, String> {
    if files.len() < 128 {
        return files
            .iter()
            .map(|file| materialize_single_workloom_file(file, trace_durability))
            .collect::<Result<Vec<_>, _>>()
            .map(|paths| paths.into_iter().flatten().collect());
    }
    // Larger Worklooms benefit from parallel copies. Keep medium workloads at
    // two workers to avoid spending extra CPU before latency is material.
    let default_worker_cap = if files.len() >= 4_096 { 4 } else { 2 };
    let workers = workloom_materialization_worker_count(files.len(), default_worker_cap)?;
    if workers == 1 {
        return files
            .iter()
            .map(|file| materialize_single_workloom_file(file, trace_durability))
            .collect::<Result<Vec<_>, _>>()
            .map(|paths| paths.into_iter().flatten().collect());
    }
    let chunk_size = files.len().div_ceil(workers);
    std::thread::scope(|scope| -> Result<Vec<PathBuf>, String> {
        let handles = files
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || -> Result<Vec<PathBuf>, String> {
                    chunk
                        .iter()
                        .map(|file| materialize_single_workloom_file(file, trace_durability))
                        .collect::<Result<Vec<_>, _>>()
                        .map(|paths| paths.into_iter().flatten().collect())
                })
            })
            .collect::<Vec<_>>();
        let mut synced = Vec::new();
        for handle in handles {
            synced.extend(
                handle
                    .join()
                    .map_err(|_| "Workloom materialization worker panicked".to_owned())??,
            );
        }
        Ok(synced)
    })
}

fn workloom_materialization_worker_count(
    file_count: usize,
    default_worker_cap: usize,
) -> Result<usize, String> {
    let default_limit = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .clamp(1, default_worker_cap);
    let limit = match env::var("PATCHWORK_EXPERIMENTAL_LOOM_MATERIALIZATION_WORKERS") {
        Ok(value) => value
            .parse::<usize>()
            .ok()
            .filter(|workers| (1..=8).contains(workers))
            .ok_or_else(|| {
                "PATCHWORK_EXPERIMENTAL_LOOM_MATERIALIZATION_WORKERS must be an integer from 1 to 8"
                    .to_owned()
            })?,
        Err(env::VarError::NotPresent) => default_limit,
        Err(error) => return Err(error.to_string()),
    };
    Ok(limit.min(file_count))
}

fn sync_workloom_files(paths: &[PathBuf], trace_durability: bool) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    let workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .clamp(1, 8)
        .min(paths.len());
    let chunk_size = paths.len().div_ceil(workers);
    std::thread::scope(|scope| -> Result<(), String> {
        let mut handles = Vec::new();
        for chunk in paths.chunks(chunk_size) {
            let files: Vec<_> = chunk.to_vec();
            handles.push(scope.spawn(move || -> Result<(), String> {
                for path in files {
                    let started = Instant::now();
                    fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&path)
                        .map_err(display)?
                        .sync_all()
                        .map_err(display)?;
                    trace_durability_sync_if(trace_durability, "workloom-file", started.elapsed());
                }
                Ok(())
            }));
        }
        for handle in handles {
            handle
                .join()
                .map_err(|_| "Workloom file durability worker panicked".to_owned())??;
        }
        Ok(())
    })
}

fn sync_swatch_shards_bounded(paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    let workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .clamp(1, 8)
        .min(paths.len());
    let chunk_size = paths.len().div_ceil(workers);
    std::thread::scope(|scope| -> Result<(), String> {
        let mut handles = Vec::new();
        for chunk in paths.chunks(chunk_size) {
            let directories = chunk.to_vec();
            handles.push(scope.spawn(move || -> Result<(), String> {
                for directory in directories {
                    if io_fault_matches(Some("swatch-include"), "parent-sync") {
                        return Err(injected_post_publication_io_failure(
                            "swatch-include",
                            "parent-sync",
                        ));
                    }
                    sync_directory(&directory)?;
                    crashpoint("include-swatch-shard-synced");
                }
                Ok(())
            }));
        }
        for handle in handles {
            handle
                .join()
                .map_err(|_| "directory durability worker panicked".to_owned())??;
        }
        Ok(())
    })
}

fn single_swatch_id(kind: &str, path: &Path, id: &str) -> Result<String, String> {
    let stored = fs::read(path).map_err(display)?;
    let (bytes, _) = decode_single_swatch_payload(id, &stored)?;
    Ok(swatch_id(kind, &bytes))
}

fn clone_or_copy_file(source: &Path, destination: &Path) -> Result<bool, String> {
    let cloned = try_clone_file(source, destination)?;
    if !cloned {
        fs::copy(source, destination).map_err(display)?;
    }
    Ok(cloned)
}

#[cfg(target_os = "macos")]
fn try_clone_file(source: &Path, destination: &Path) -> Result<bool, String> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    extern "C" {
        fn clonefile(
            source: *const libc::c_char,
            destination: *const libc::c_char,
            flags: u32,
        ) -> libc::c_int;
    }
    let source = CString::new(source.as_os_str().as_bytes()).map_err(display)?;
    let destination = CString::new(destination.as_os_str().as_bytes()).map_err(display)?;
    let result = unsafe { clonefile(source.as_ptr(), destination.as_ptr(), 0) };
    if result == 0 {
        Ok(true)
    } else {
        let _ = fs::remove_file(Path::new(std::ffi::OsStr::from_bytes(
            destination.as_bytes(),
        )));
        Ok(false)
    }
}

#[cfg(target_os = "linux")]
fn try_clone_file(source: &Path, destination: &Path) -> Result<bool, String> {
    use std::os::fd::AsRawFd;
    const FICLONE: libc::c_ulong = 0x4004_9409;
    let source_file = fs::File::open(source).map_err(display)?;
    let destination_file = match fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(destination)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(display(error))
        }
        Err(error) => return Err(display(error)),
    };
    let result = unsafe {
        libc::ioctl(
            destination_file.as_raw_fd(),
            FICLONE,
            source_file.as_raw_fd(),
        )
    };
    drop(destination_file);
    if result == 0 {
        Ok(true)
    } else {
        fs::remove_file(destination).map_err(display)?;
        Ok(false)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn try_clone_file(_: &Path, _: &Path) -> Result<bool, String> {
    Ok(false)
}

fn sync_directory(path: &Path) -> Result<(), String> {
    let directory = fs::File::open(path).map_err(display)?;
    let started = Instant::now();
    let result = directory.sync_all();
    trace_durability_sync(durability_directory_kind(path), started.elapsed());
    result.map_err(display)
}

fn durability_directory_kind(path: &Path) -> &'static str {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let parent = path
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .unwrap_or("");
    match name {
        ".patchwork" => "directory-patchwork-root",
        "threads" => "directory-threads",
        "seams" => "directory-seams",
        "loom-marks" => "directory-loom_marks",
        "trial-looms" => "directory-trial-looms",
        "worklooms" => "directory-worklooms",
        "checks" => "directory-checks",
        "capabilities" => "directory-capabilities",
        "swatches" => "directory-swatches",
        "singles" if parent == "swatches" => "directory-swatch-singles",
        "packs" if parent == "swatches" => "directory-swatch-packs",
        _ if parent == "singles" => "directory-swatch-shard",
        _ => "directory-other",
    }
}

fn trace_durability_sync(kind: &str, elapsed: std::time::Duration) {
    trace_durability_sync_if(
        env::var_os("PATCHWORK_TRACE_DURABILITY").is_some(),
        kind,
        elapsed,
    );
}
fn trace_durability_sync_if(enabled: bool, kind: &str, elapsed: std::time::Duration) {
    if enabled {
        eprintln!(
            "patchwork durability_sync kind={kind} elapsed_ns={}",
            elapsed.as_nanos()
        );
    }
}
fn trace_workloom_materialization(enabled: bool, kind: &str, elapsed: std::time::Duration) {
    if enabled {
        eprintln!(
            "patchwork materialization kind={kind} elapsed_ns={}",
            elapsed.as_nanos()
        );
    }
}
fn create_safe_parents(root: &Path, relative: &Path) -> Result<(), String> {
    let mut current = root.to_path_buf();
    for part in relative.parent().unwrap_or(Path::new("")).components() {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                return Err(format!(
                    "loom update path traverses a non-directory: {}",
                    current.display()
                ))
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current).map_err(display)?;
                if let Some(parent) = current.parent() {
                    sync_directory(parent)?;
                }
            }
            Err(error) => return Err(display(error)),
        }
    }
    Ok(())
}
fn remove_empty_parents(root: &Path, mut at: Option<&Path>) {
    while let Some(path) = at {
        if path == root {
            break;
        }
        if fs::remove_dir(path).is_err() {
            break;
        }
        at = path.parent();
    }
}
#[cfg(unix)]
fn atomic_symlink(path: &Path, target: &[u8]) -> Result<(), String> {
    atomic_symlink_internal(path, target, None)
}
#[cfg(unix)]
fn atomic_symlink_with_io_fault(
    path: &Path,
    target: &[u8],
    fault_prefix: &str,
) -> Result<(), String> {
    atomic_symlink_internal(path, target, Some(fault_prefix))
}
#[cfg(unix)]
fn atomic_symlink_internal(
    path: &Path,
    target: &[u8],
    fault_prefix: Option<&str>,
) -> Result<(), String> {
    use std::{
        ffi::OsString,
        os::unix::{ffi::OsStringExt, fs::symlink},
    };
    let parent = path.parent().ok_or("symlink has no parent")?;
    let temp = parent.join(format!(
        ".patchwork-link-{}-{}",
        process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    symlink(OsString::from_vec(target.to_vec()), &temp).map_err(display)?;
    let result = (|| {
        if io_fault_matches(fault_prefix, "before-publish") {
            return Err(format!(
                "injected filesystem failure at {}-before-publish",
                fault_prefix.unwrap()
            ));
        }
        fs::rename(&temp, path).map_err(display)?;
        if io_fault_matches(fault_prefix, "parent-sync") {
            return Err(injected_post_publication_io_failure(
                fault_prefix.unwrap(),
                "parent-sync",
            ));
        }
        sync_directory(parent)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}
#[cfg(not(unix))]
fn atomic_symlink(_: &Path, _: &[u8]) -> Result<(), String> {
    Err("symlink updates are not supported on this platform yet".into())
}
#[cfg(not(unix))]
fn atomic_symlink_with_io_fault(_: &Path, _: &[u8], _: &str) -> Result<(), String> {
    Err("symlink updates are not supported on this platform yet".into())
}
#[cfg(unix)]
fn set_executable(path: &Path, executable: bool) -> Result<bool, String> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(path).map_err(display)?.permissions();
    let desired = if executable { 0o755 } else { 0o644 };
    if permissions.mode() & 0o777 == desired {
        return Ok(false);
    }
    permissions.set_mode(desired);
    fs::set_permissions(path, permissions).map_err(display)?;
    Ok(true)
}
#[cfg(not(unix))]
fn set_executable(_: &Path, _: bool) -> Result<bool, String> {
    Ok(false)
}
fn thread_pattern(repo: &Path) -> Result<Pattern, String> {
    let Some(id) = loom_revision(repo)? else {
        return Ok(Pattern::new());
    };
    pattern_for_revision(repo, &id)
}
fn thread_pattern_for_status(repo: &Path) -> Result<Pattern, String> {
    let Some(id) = loom_revision(repo)? else {
        return Ok(Pattern::new());
    };
    revision_pattern_metadata(repo, &id)
}
fn thread_pattern_for_record(repo: &Path) -> Result<Pattern, String> {
    let Some(id) = loom_revision(repo)? else {
        return Ok(Pattern::new());
    };
    let pattern = revision_pattern_metadata(repo, &id)?;
    let referenced_swatches = pattern
        .values()
        .map(|entry| (entry.file_id.clone(), entry.kind.clone()))
        .collect::<Vec<_>>();
    swatches::ensure_pattern_swatches_present(repo, &referenced_swatches)?;
    Ok(pattern)
}
fn revision_pattern_metadata(root: &Path, id: &str) -> Result<Pattern, String> {
    verify_swatch(root, id, "revision")?;
    let revision: Revision = serde_json::from_slice(&get_swatch(root, id)?).map_err(display)?;
    let bytes = get_swatch(root, &revision.pattern_id)?;
    if swatch_id("pattern", &bytes) != revision.pattern_id {
        return Err(format!("pattern hash mismatch: {}", revision.pattern_id));
    }
    let pattern = decode_pattern_swatch(&bytes)?;
    if pattern.len() != revision.path_count {
        return Err(format!("revision path count mismatch: {id}"));
    }
    for path in pattern.keys() {
        validate_repo_path(path)?;
    }
    Ok(pattern)
}
fn loom_revision(repo: &Path) -> Result<Option<String>, String> {
    Ok(read_workloom_state(repo)?.revision)
}
fn include(cwd: &Path, paths: &[String]) -> Result<(), String> {
    include_with_feedback(cwd, paths, true)
}

fn exclude(cwd: &Path, paths: &[String]) -> Result<(), String> {
    exclude_with_output(cwd, paths, true)
}

fn exclude_with_output(cwd: &Path, paths: &[String], announce: bool) -> Result<(), String> {
    if paths.is_empty() {
        return Err("exclude requires one or more pending-change paths".into());
    }
    let root = repo(cwd)?;
    recover_repo(&root)?;
    let _workloom_lock = acquire_workloom_lock(&root)?;
    let mut target = read_pending_changes(&root)?;
    let previous = target.clone();
    let mut excluded = BTreeSet::new();
    for value in paths {
        let path = Path::new(value);
        if path.is_absolute() {
            return Err("exclude paths must be relative to the Workloom".into());
        }
        let normalized = path.to_string_lossy().replace('\\', "/");
        validate_repo_path(&normalized).map_err(|error| format!("{error}: {value}"))?;
        enforce_agent_path_scope(&normalized)?;
        if target.entries.remove(&normalized).is_some() || target.removals.remove(&normalized) {
            excluded.insert(normalized);
        }
    }
    if excluded.is_empty() {
        if announce {
            println!("No matching pending changes");
        }
        return Ok(());
    }
    let mut pending = PendingInclude {
        previous,
        target,
        paths: excluded.into_iter().collect(),
        timestamp: unix_time()?,
        event: None,
    };
    pending.event = Some(pending_path_change_seam_event(&root, "exclude", &pending)?);
    atomic_write_with_io_fault(
        &root.join("pending-include.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
        "exclude-intent",
    )?;
    crashpoint("include-intent");
    complete_pending_include(&root, &pending)
}

fn include_with_feedback(cwd: &Path, paths: &[String], report_pending: bool) -> Result<(), String> {
    if paths.is_empty() {
        return Err("include requires one or more paths".into());
    }
    let root = repo(cwd)?;
    recover_repo(&root)?;
    let _workloom_lock = acquire_workloom_lock(&root)?;
    let loom_root = root.parent().ok_or("invalid repository path")?;
    let mut pending = read_pending_changes(&root)?;
    let previous = pending.clone();
    let pack_threshold = new_swatch_pack_threshold()?;
    let mut included_paths = BTreeSet::new();
    let mut observation_updates = BTreeMap::new();
    let mut single_swatches = SwatchBatch::new(&root);
    let mut packed_swatches = None;
    let fragment_storage_enabled =
        env::var("PATCHWORK_EXPERIMENTAL_FRAGMENT_STORAGE").as_deref() == Ok("1");
    let small_fragment_storage_enabled =
        env::var("PATCHWORK_EXPERIMENTAL_SMALL_FILE_FRAGMENTS").as_deref() == Ok("1");
    for value in paths {
        let path = Path::new(value);
        if path.is_absolute() {
            return Err("include paths must be relative to the Workloom".into());
        }
        let full = loom_root.join(path);
        let normalized = path.to_string_lossy().replace('\\', "/");
        included_paths.insert(normalized.clone());
        validate_repo_path(&normalized).map_err(|error| format!("{error}: {value}"))?;
        enforce_agent_path_scope(&normalized)?;
        ensure_parent_inside_repo(loom_root, &full)?;
        let streamed_entry = if fragment_storage_enabled || small_fragment_storage_enabled {
            match fs::symlink_metadata(&full) {
                Ok(metadata)
                    if metadata.is_file()
                        && ((fragment_storage_enabled
                            && metadata.len() >= (2 * SWATCH_PACK_THRESHOLD) as u64)
                            || (small_fragment_storage_enabled
                                && metadata.len() >= 4 * 1024
                                && metadata.len() < SWATCH_PACK_THRESHOLD as u64)) =>
                {
                    let mut source = fs::File::open(&full).map_err(display)?;
                    let small_file = metadata.len() < SWATCH_PACK_THRESHOLD as u64;
                    if !small_file
                        && swatches::file_reader_sample_compresses_well(
                            &mut source,
                            metadata.len(),
                        )?
                    {
                        None
                    } else {
                        if packed_swatches.is_none() {
                            packed_swatches = Some(swatches::Writer::new(&root)?);
                        }
                        let writer = packed_swatches
                            .as_mut()
                            .expect("packed swatches initialized");
                        let file_id = if small_file {
                            writer.put_small_fragmented_reader(&mut source, metadata.len())?
                        } else {
                            writer.put_fragmented_reader(&mut source, metadata.len())?
                        };
                        Some(Entry {
                            file_id,
                            kind: "file".into(),
                            executable: is_executable_metadata(&metadata),
                        })
                    }
                }
                Ok(_) => None,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(display(error)),
            }
        } else {
            None
        };
        let mut observation = None;
        let entry = if let Some(entry) = streamed_entry {
            entry
        } else {
            let content = read_loom_entry_with_stamp(&full)?;
            if content.is_none() {
                if pending.entries.remove(&normalized).is_some()
                    || thread_pattern(&root)?.contains_key(&normalized)
                {
                    pending.removals.insert(normalized.clone());
                    if report_pending {
                        println!("pending deletion {normalized}");
                    }
                    continue;
                }
                return Err(format!("not a regular file or tracked path: {value}"));
            }
            let (bytes, kind, executable, stamp) = content.expect("file entry checked above");
            let file_id = if bytes.len() >= pack_threshold {
                if packed_swatches.is_none() {
                    packed_swatches = Some(swatches::Writer::new(&root)?);
                }
                packed_swatches
                    .as_mut()
                    .expect("packed swatches initialized")
                    .put(&kind, &bytes)?
            } else {
                single_swatches.put(&kind, &bytes)?
            };
            if kind == "file" {
                observation = stamp.map(|stamp| LoomPathObservation {
                    stamp,
                    swatch_id: file_id.clone(),
                });
            }
            Entry {
                file_id,
                kind,
                executable,
            }
        };
        pending.entries.insert(normalized.clone(), entry);
        pending.removals.remove(&normalized);
        if let Some(observation) = observation {
            observation_updates.insert(normalized.clone(), observation);
        }
        if report_pending {
            println!("pending {normalized}");
        }
    }
    single_swatches.finish()?;
    if let Some(packed_swatches) = packed_swatches {
        packed_swatches.finish()?;
    }
    update_loom_observations(&root, observation_updates);
    if pending == previous {
        return Ok(());
    }
    let mut pending = PendingInclude {
        previous,
        target: pending,
        paths: included_paths.into_iter().collect(),
        timestamp: unix_time()?,
        event: None,
    };
    pending.event = Some(include_seam_event(&root, &pending)?);
    atomic_write_with_io_fault(
        &root.join("pending-include.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
        "include-intent",
    )?;
    crashpoint("include-intent");
    complete_pending_include(&root, &pending)
}

fn complete_pending_include(root: &Path, pending: &PendingInclude) -> Result<(), String> {
    let current = read_pending_changes(root)?;
    if current == pending.previous {
        write_pending_changes(root, &pending.target)?;
        crashpoint("include-state");
    } else if current != pending.target {
        return Err(
            "include recovery stopped: pending changes differ from both saved states".into(),
        );
    }
    let event = match &pending.event {
        Some(event) => event.clone(),
        None => include_seam_event(root, pending)?,
    };
    write_seam_event(root, &event)?;
    crashpoint("include-event");
    let journal = root.join("pending-include.json");
    if journal.exists() {
        fs::remove_file(journal).map_err(display)?;
    }
    crashpoint("include-cleanup");
    Ok(())
}

fn include_seam_event(root: &Path, pending: &PendingInclude) -> Result<serde_json::Value, String> {
    pending_path_change_seam_event(root, "include", pending)
}

fn pending_path_change_seam_event(
    root: &Path,
    seam_kind: &str,
    pending: &PendingInclude,
) -> Result<serde_json::Value, String> {
    let mut event = serde_json::json!({
        "schema_version": 1,
        "operation": seam_kind,
        "paths": pending.paths,
        "previous_path_states": pending_path_states(&pending.previous, &pending.paths),
        "target_path_states": pending_path_states(&pending.target, &pending.paths),
        "previous_pending_id": pending_changes_id(&pending.previous)?,
        "pending_id": pending_changes_id(&pending.target)?,
        "timestamp": pending.timestamp,
    });
    add_workloom_identity(root, &mut event)?;
    Ok(event)
}

fn pending_path_states(pending: &PendingChanges, paths: &[String]) -> Vec<PendingPathState> {
    paths
        .iter()
        .map(|path| PendingPathState {
            path: path.clone(),
            entry: pending.entries.get(path).cloned(),
            removed: pending.removals.contains(path),
        })
        .collect()
}

fn restore_pending_path_states(
    pending: &mut PendingChanges,
    states: &[PendingPathState],
) -> Result<(), String> {
    for state in states {
        validate_repo_path(&state.path)?;
        if state.entry.is_some() && state.removed {
            return Err(format!(
                "pending path state is both present and removed: {}",
                state.path
            ));
        }
        pending.entries.remove(&state.path);
        pending.removals.remove(&state.path);
        if let Some(entry) = &state.entry {
            pending.entries.insert(state.path.clone(), entry.clone());
        }
        if state.removed {
            pending.removals.insert(state.path.clone());
        }
    }
    Ok(())
}

fn complete_pending_include_undo(root: &Path, pending: &PendingIncludeUndo) -> Result<(), String> {
    let current = read_pending_changes(root)?;
    let current_states = pending_path_states(
        &current,
        &pending
            .target
            .iter()
            .map(|state| state.path.clone())
            .collect::<Vec<_>>(),
    );
    if current_states == pending.target {
        let mut restored = current;
        restore_pending_path_states(&mut restored, &pending.previous)?;
        write_pending_changes(root, &restored)?;
        crashpoint("include-undo-state");
    } else if current_states != pending.previous {
        return Err(
            "include undo recovery stopped: pending paths changed since the operation".into(),
        );
    }
    let event = pending.event.clone();
    write_seam_event(root, &event)?;
    crashpoint("include-undo-event");
    let journal = root.join("pending-include-undo.json");
    if journal.exists() {
        fs::remove_file(journal).map_err(display)?;
    }
    crashpoint("include-undo-cleanup");
    Ok(())
}

fn include_undo_seam_event(
    root: &Path,
    pending: &PendingIncludeUndo,
    seam_kind: &str,
) -> Result<serde_json::Value, String> {
    let mut event = serde_json::json!({
        "schema_version": 1,
        "operation": format!("undo-{seam_kind}"),
        "undo_of": pending.seam_id,
        "timestamp": pending.timestamp,
    });
    add_workloom_identity(root, &mut event)?;
    Ok(event)
}

fn ensure_parent_inside_repo(root: &Path, path: &Path) -> Result<(), String> {
    let canonical_root = fs::canonicalize(root).map_err(display)?;
    let mut existing = path.parent().ok_or("path has no parent")?;
    while !existing.exists() {
        existing = existing.parent().ok_or("path has no existing ancestor")?;
    }
    let canonical_existing = fs::canonicalize(existing).map_err(display)?;
    if !canonical_existing.starts_with(&canonical_root) {
        return Err("path resolves outside the Patchwork repository".into());
    }
    Ok(())
}
#[cfg(unix)]
fn loom_file_stamp(_: &Path, metadata: &fs::Metadata) -> Option<LoomFileStamp> {
    use std::os::unix::fs::MetadataExt;
    Some(LoomFileStamp {
        byte_length: metadata.len(),
        modified_seconds: metadata.mtime(),
        modified_nanoseconds: metadata.mtime_nsec(),
        changed_seconds: metadata.ctime(),
        changed_nanoseconds: metadata.ctime_nsec(),
        device: metadata.dev(),
        file: metadata.ino(),
        file_high: 0,
        executable: is_executable_metadata(metadata),
    })
}

#[cfg(windows)]
fn loom_file_stamp(path: &Path, metadata: &fs::Metadata) -> Option<LoomFileStamp> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FileBasicInfo, FileIdInfo, GetFileInformationByHandleEx,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_BASIC_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO,
        FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    if !metadata.is_file() {
        return None;
    }
    let mut wide_path: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide_path.push(0);
    // Open the directory entry itself so symlink/reparse targets are never cached.
    let handle = unsafe {
        CreateFileW(
            wide_path.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    struct Handle(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }
    let handle = Handle(handle);
    let mut basic = FILE_BASIC_INFO::default();
    let mut id = FILE_ID_INFO::default();
    let basic_ok = unsafe {
        GetFileInformationByHandleEx(
            handle.0,
            FileBasicInfo,
            (&mut basic as *mut FILE_BASIC_INFO).cast(),
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    let id_ok = unsafe {
        GetFileInformationByHandleEx(
            handle.0,
            FileIdInfo,
            (&mut id as *mut FILE_ID_INFO).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if basic_ok == 0 || id_ok == 0 || basic.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return None;
    }
    let file_low = u64::from_le_bytes(id.FileId.Identifier[..8].try_into().ok()?);
    let file_high = u64::from_le_bytes(id.FileId.Identifier[8..].try_into().ok()?);
    let (modified_seconds, modified_nanoseconds) = windows_filetime_parts(basic.LastWriteTime);
    let (changed_seconds, changed_nanoseconds) = windows_filetime_parts(basic.ChangeTime);
    Some(LoomFileStamp {
        byte_length: metadata.len(),
        modified_seconds,
        modified_nanoseconds,
        changed_seconds,
        changed_nanoseconds,
        device: id.VolumeSerialNumber,
        file: file_low,
        file_high,
        executable: false,
    })
}

#[cfg(windows)]
fn windows_filetime_parts(filetime_ticks: i64) -> (i64, i64) {
    const WINDOWS_TO_UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
    const TICKS_PER_SECOND: i64 = 10_000_000;
    let unix_ticks = filetime_ticks.saturating_sub(WINDOWS_TO_UNIX_EPOCH_TICKS);
    (
        unix_ticks.div_euclid(TICKS_PER_SECOND),
        unix_ticks.rem_euclid(TICKS_PER_SECOND) * 100,
    )
}

#[cfg(not(any(unix, windows)))]
fn loom_file_stamp(_: &Path, _: &fs::Metadata) -> Option<LoomFileStamp> {
    None
}

fn status_path_result(
    loom_root: &Path,
    relative_path: &str,
    expected: Option<&Entry>,
    cached: Option<&LoomPathObservation>,
    force_content_read: bool,
) -> StatusPathResult {
    let path = loom_root.join(relative_path);
    let remove_cached = || StatusPathResult {
        path: relative_path.to_owned(),
        modified: true,
        observation_update: Some(None),
    };
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return StatusPathResult {
                path: relative_path.to_owned(),
                modified: expected.is_some(),
                observation_update: Some(None),
            };
        }
        Err(_) => return remove_cached(),
    };
    let Some(expected) = expected else {
        return remove_cached();
    };
    if metadata.file_type().is_symlink() {
        let target = match fs::read_link(&path) {
            Ok(target) => target,
            Err(_) => return remove_cached(),
        };
        let file_id = swatch_id("symlink", &path_bytes(&target));
        return StatusPathResult {
            path: relative_path.to_owned(),
            modified: expected.file_id != file_id
                || expected.kind != "symlink"
                || expected.executable,
            observation_update: Some(None),
        };
    }
    if !metadata.is_file() {
        return remove_cached();
    }
    let stamp = loom_file_stamp(&path, &metadata);
    if !force_content_read {
        if let (Some(stamp), Some(cached)) = (stamp.as_ref(), cached) {
            if &cached.stamp == stamp {
                return StatusPathResult {
                    path: relative_path.to_owned(),
                    modified: expected.file_id != cached.swatch_id
                        || expected.kind != "file"
                        || expected.executable != stamp.executable,
                    observation_update: None,
                };
            }
        }
    }
    let file = match fs::File::open(&path) {
        Ok(file) => file,
        Err(_) => return remove_cached(),
    };
    let file_id = match swatch_id_reader("file", file) {
        Ok(id) => id,
        Err(_) => return remove_cached(),
    };
    let after = match fs::symlink_metadata(&path) {
        Ok(after) if after.is_file() && !after.file_type().is_symlink() => after,
        _ => return remove_cached(),
    };
    if stamp != loom_file_stamp(&path, &after) {
        return remove_cached();
    }
    let observation = stamp.map(|stamp| LoomPathObservation {
        stamp,
        swatch_id: file_id.clone(),
    });
    StatusPathResult {
        path: relative_path.to_owned(),
        modified: expected.file_id != file_id
            || expected.kind != "file"
            || expected.executable != is_executable_metadata(&metadata),
        observation_update: Some(observation),
    }
}

fn status_mismatches_in_chunk(
    loom_root: &Path,
    entries: &[(String, Option<Entry>)],
    observations: &BTreeMap<String, LoomPathObservation>,
    force_content_read: bool,
) -> Vec<StatusPathResult> {
    entries
        .iter()
        .map(|(path, expected)| {
            status_path_result(
                loom_root,
                path,
                expected.as_ref(),
                observations.get(path),
                force_content_read,
            )
        })
        .collect()
}

fn read_loom_observations(root: &Path) -> LoomObservationCache {
    let path = root.join("loom-observations.zst");
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata)
            if metadata.file_type().is_file() && metadata.len() <= LOOM_OBSERVATION_LIMIT =>
        {
            metadata
        }
        _ => return LoomObservationCache::default(),
    };
    if metadata.len() > LOOM_OBSERVATION_LIMIT {
        return LoomObservationCache::default();
    }
    let file = match fs::File::open(&path) {
        Ok(file) => file,
        Err(_) => return LoomObservationCache::default(),
    };
    match file.metadata() {
        Ok(metadata) if metadata.is_file() && metadata.len() <= LOOM_OBSERVATION_LIMIT => {}
        _ => return LoomObservationCache::default(),
    }
    let mut bytes = Vec::new();
    let bounded_file = file.take(LOOM_OBSERVATION_LIMIT + 1);
    let decoder = match zstd::stream::read::Decoder::new(bounded_file) {
        Ok(decoder) => decoder,
        Err(_) => return LoomObservationCache::default(),
    };
    if decoder
        .take(LOOM_OBSERVATION_LIMIT + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > LOOM_OBSERVATION_LIMIT
    {
        return LoomObservationCache::default();
    }
    let mut cache: LoomObservationCache =
        match serde_json::from_slice::<LoomObservationCache>(&bytes) {
            Ok(cache) if cache.schema_version == LOOM_OBSERVATION_SCHEMA => cache,
            _ => return LoomObservationCache::default(),
        };
    cache.paths.retain(|path, observation| {
        validate_repo_path(path).is_ok()
            && observation.swatch_id.len() == 64
            && observation
                .swatch_id
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
    });
    cache
}

fn status_mismatches(
    root: &Path,
    loom_root: &Path,
    tracked: &BTreeSet<String>,
    base: &Pattern,
    pending_changes: &PendingChanges,
    force_content_read: bool,
    prune_observations: bool,
) -> Result<Vec<String>, String> {
    let mut observations = read_loom_observations(root);
    let mut observations_changed = false;
    if prune_observations {
        let previous_count = observations.paths.len();
        observations.paths.retain(|path, _| tracked.contains(path));
        observations_changed = observations.paths.len() != previous_count;
    }
    let entries: Vec<_> = tracked
        .iter()
        .map(|path| {
            let expected = if pending_changes.removals.contains(path) {
                None
            } else {
                pending_changes
                    .entries
                    .get(path)
                    .or_else(|| base.get(path))
                    .cloned()
            };
            (path.clone(), expected)
        })
        .collect();
    if entries.len() < 128 {
        let results = status_mismatches_in_chunk(
            loom_root,
            &entries,
            &observations.paths,
            force_content_read,
        );
        return finish_status_observations(root, observations, results, observations_changed);
    }
    let workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .clamp(1, 8)
        .min(entries.len());
    let results = if workers == 1 {
        status_mismatches_in_chunk(loom_root, &entries, &observations.paths, force_content_read)
    } else {
        let chunk_size = entries.len().div_ceil(workers);
        std::thread::scope(|scope| -> Result<Vec<StatusPathResult>, String> {
            let mut handles = Vec::new();
            for chunk in entries.chunks(chunk_size) {
                let known = &observations.paths;
                handles.push(scope.spawn(move || {
                    status_mismatches_in_chunk(loom_root, chunk, known, force_content_read)
                }));
            }
            let mut results = Vec::new();
            for handle in handles {
                results.extend(
                    handle
                        .join()
                        .map_err(|_| "status file-check worker panicked".to_owned())?,
                );
            }
            Ok(results)
        })?
    };
    finish_status_observations(root, observations, results, observations_changed)
}

fn finish_status_observations(
    root: &Path,
    mut current: LoomObservationCache,
    results: Vec<StatusPathResult>,
    mut observations_changed: bool,
) -> Result<Vec<String>, String> {
    let mut modified = Vec::new();
    for result in results {
        if result.modified {
            modified.push(result.path.clone());
        }
        if let Some(observation) = result.observation_update {
            match observation {
                Some(observation) => {
                    if current.paths.get(&result.path) != Some(&observation) {
                        current.paths.insert(result.path, observation);
                        observations_changed = true;
                    }
                }
                None => {
                    if current.paths.remove(&result.path).is_some() {
                        observations_changed = true;
                    }
                }
            }
        }
    }
    if observations_changed {
        write_loom_observations(root, &current);
    }
    modified.sort();
    Ok(modified)
}

fn swatch_id_reader(kind: &str, mut reader: impl std::io::Read) -> Result<String, String> {
    let mut hash = new_swatch_hasher(kind);
    let mut buffer = [0u8; 64 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => hash.update(&buffer[..count]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(display(error)),
        }
    }
    Ok(hex(&hash.finalize()))
}

fn read_loom_entry(path: &Path) -> Result<Option<(Vec<u8>, String, bool)>, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(display(error)),
    };
    read_loom_entry_with_metadata(path, &metadata)
}

fn read_loom_entry_with_metadata(
    path: &Path,
    metadata: &fs::Metadata,
) -> Result<Option<(Vec<u8>, String, bool)>, String> {
    if metadata.file_type().is_symlink() {
        let target = fs::read_link(path).map_err(display)?;
        return Ok(Some((path_bytes(&target), "symlink".into(), false)));
    }
    if metadata.is_file() {
        return Ok(Some((
            fs::read(path).map_err(display)?,
            "file".into(),
            is_executable_metadata(metadata),
        )));
    }
    Err(format!("unsupported filesystem entry: {}", path.display()))
}

fn read_loom_entry_with_stamp(path: &Path) -> Result<Option<LoomEntryObservation>, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(display(error)),
    };
    // Include eagerly records stamps only for files large enough to benefit from
    // Workloom source reuse. Status fills observations for smaller files when it
    // next scans them, avoiding a full cache rewrite for every small-file edit.
    let cache_eligible = metadata.is_file()
        && !metadata.file_type().is_symlink()
        && metadata.len() >= WORKLOOM_OBSERVATION_REUSE_MIN_BYTES;
    let before = cache_eligible
        .then(|| loom_file_stamp(path, &metadata))
        .flatten();
    let Some((bytes, kind, executable)) = read_loom_entry_with_metadata(path, &metadata)? else {
        return Ok(None);
    };
    let stamp = if kind == "file" && cache_eligible {
        let after = fs::symlink_metadata(path)
            .ok()
            .filter(|metadata| metadata.is_file() && !metadata.file_type().is_symlink())
            .and_then(|metadata| loom_file_stamp(path, &metadata));
        before.filter(|before| after.as_ref() == Some(before))
    } else {
        None
    };
    Ok(Some((bytes, kind, executable, stamp)))
}

type LoomEntryObservation = (Vec<u8>, String, bool, Option<LoomFileStamp>);

fn update_loom_observations(root: &Path, updates: BTreeMap<String, LoomPathObservation>) {
    if updates.is_empty() {
        return;
    }
    let mut observations = read_loom_observations(root);
    let mut changed = false;
    for (path, observation) in updates {
        if observations.paths.get(&path) != Some(&observation) {
            observations.paths.insert(path, observation);
            changed = true;
        }
    }
    if !changed {
        return;
    }
    write_loom_observations(root, &observations);
}

fn write_loom_observations(root: &Path, observations: &LoomObservationCache) {
    if let Ok(bytes) = serde_json::to_vec(observations) {
        if let Ok(compressed) = zstd::stream::encode_all(bytes.as_slice(), 1) {
            if compressed.len() as u64 <= LOOM_OBSERVATION_LIMIT {
                // This cache is disposable; a torn write is rejected on read and rebuilt by status.
                let _ = fs::write(root.join("loom-observations.zst"), compressed);
            }
        }
    }
}
#[cfg(unix)]
fn path_bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}
#[cfg(not(unix))]
fn path_bytes(path: &Path) -> Vec<u8> {
    path.to_string_lossy().as_bytes().to_vec()
}
fn status(cwd: &Path, json: bool) -> Result<(), String> {
    status_with_paths(cwd, json, &resolve_inspection_paths(&[], false)?, false)
}

fn status_with_paths(
    cwd: &Path,
    json: bool,
    path_filters: &[String],
    force_content_read: bool,
) -> Result<(), String> {
    let output = status_report_with_paths(cwd, path_filters, force_content_read, false, true)?;
    if json {
        println!("{}", serde_json::to_string(&output).map_err(display)?);
    } else if output.pending.is_empty()
        && output.modified.is_empty()
        && output.unrecorded.is_empty()
    {
        if let (Some(name), Some(id)) = (&output.workloom, &output.workloom_id) {
            println!("Workloom {name} ({id})");
        }
        if output.stale {
            println!("On thread {}\nWorkloom clean; thread advanced elsewhere. Run 'patchwork loom sync'.", output.thread);
        } else {
            println!("On thread {}\nWorkloom clean", output.thread);
        }
    } else {
        if let (Some(name), Some(id)) = (&output.workloom, &output.workloom_id) {
            println!("Workloom {name} ({id})");
        }
        println!("On thread {}", output.thread);
        for path in &output.pending {
            println!("  pending: {path}");
        }
        for path in &output.modified {
            println!("  modified: {path}");
        }
        for path in &output.unrecorded {
            println!("  unrecorded: {path}");
        }
    }
    Ok(())
}

fn status_report_with_paths(
    cwd: &Path,
    path_filters: &[String],
    force_content_read: bool,
    include_git_short_status: bool,
    include_untracked: bool,
) -> Result<Status, String> {
    status_report_with_paths_format(
        cwd,
        path_filters,
        force_content_read,
        include_git_short_status,
        include_untracked,
        true,
    )
}

fn status_report_with_paths_format(
    cwd: &Path,
    path_filters: &[String],
    force_content_read: bool,
    include_git_short_status: bool,
    include_untracked: bool,
    quote_paths: bool,
) -> Result<Status, String> {
    let root = repo(cwd)?;
    let loom_root = root.parent().unwrap();
    let workloom_record = read_workloom_context(&root)?;
    let mut pending_changes = read_pending_changes(&root)?;
    let mut base = thread_pattern_for_status(&root)?;
    if !path_filters.is_empty() {
        pending_changes
            .entries
            .retain(|path, _| path_is_within_filters(path, path_filters));
        pending_changes
            .removals
            .retain(|path| path_is_within_filters(path, path_filters));
        base.retain(|path, _| path_is_within_filters(path, path_filters));
    }
    let mut unrecorded = BTreeSet::new();
    if include_untracked {
        let mut ignores = IgnoreMatcher::new(loom_root)?;
        collect_visible_files_filtered(
            loom_root,
            loom_root,
            &mut unrecorded,
            &mut ignores,
            path_filters,
        )?;
    }
    let mut pending = Vec::new();
    for (path, entry) in &pending_changes.entries {
        if base.get(path) != Some(entry) {
            pending.push(path.clone());
        }
    }
    pending.extend(pending_changes.removals.iter().cloned());
    pending.sort();
    let tracked: BTreeSet<_> = base
        .keys()
        .chain(pending_changes.entries.keys())
        .cloned()
        .collect();
    let modified = status_mismatches(
        &root,
        loom_root,
        &tracked,
        &base,
        &pending_changes,
        force_content_read,
        path_filters.is_empty(),
    )?;
    for path in &tracked {
        unrecorded.remove(path);
    }
    let unrecorded: Vec<_> = if path_filters.is_empty() {
        unrecorded.into_iter().collect()
    } else {
        unrecorded
            .into_iter()
            .filter(|path| path_is_within_filters(path, path_filters))
            .collect()
    };
    let thread = active_thread(&root)?;
    let current_revision = loom_revision(&root)?;
    let thread_revision = revision_for_thread(&root, &thread)?;
    let stale = current_revision != thread_revision;
    let git_short_status = if include_git_short_status {
        git_compatibility_short_status(
            loom_root,
            &base,
            &pending_changes,
            &pending,
            &modified,
            &unrecorded,
            quote_paths,
        )
    } else {
        Vec::new()
    };
    Ok(Status {
        schema_version: 1,
        repository: ".patchwork",
        workloom: workloom_record.as_ref().map(|record| record.name.clone()),
        workloom_id: workloom_record.as_ref().map(|record| record.id.clone()),
        task_id: workloom_record
            .as_ref()
            .and_then(|record| record.task_id.clone()),
        actor_id: workloom_record
            .as_ref()
            .and_then(|record| record.actor_id.clone()),
        thread,
        loom_revision: current_revision,
        thread_revision,
        stale,
        pending,
        modified,
        unrecorded,
        git_short_status,
    })
}

fn git_compatibility_short_status(
    loom_root: &Path,
    base: &Pattern,
    pending_changes: &PendingChanges,
    pending: &[String],
    modified: &[String],
    unrecorded: &[String],
    quote_paths: bool,
) -> Vec<String> {
    let mut states = BTreeMap::<String, (char, char)>::new();
    for path in pending {
        let index_state = if pending_changes.removals.contains(path)
            && !pending_changes.entries.contains_key(path)
        {
            'D'
        } else if base.contains_key(path) {
            'M'
        } else {
            'A'
        };
        states.entry(path.clone()).or_insert((' ', ' ')).0 = index_state;
    }
    for path in modified {
        let expected_exists = !pending_changes.removals.contains(path)
            && (pending_changes.entries.contains_key(path) || base.contains_key(path));
        let current_exists = match fs::symlink_metadata(loom_root.join(path)) {
            Ok(_) => true,
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
        };
        let workloom_state = if !expected_exists {
            if current_exists {
                'A'
            } else {
                ' '
            }
        } else if current_exists {
            'M'
        } else {
            'D'
        };
        states.entry(path.clone()).or_insert((' ', ' ')).1 = workloom_state;
    }
    let mut lines: Vec<_> = states
        .into_iter()
        .filter_map(|(path, (index, workloom))| {
            let path = if quote_paths {
                git_compatibility_quote_path(&path)
            } else {
                path
            };
            (index != ' ' || workloom != ' ').then(|| format!("{index}{workloom} {path}"))
        })
        .collect();
    lines.extend(unrecorded.iter().map(|path| {
        format!(
            "?? {}",
            if quote_paths {
                git_compatibility_quote_path(path)
            } else {
                path.clone()
            }
        )
    }));
    lines
}

fn git_compatibility_quote_path(path: &str) -> String {
    if !path
        .bytes()
        .any(|byte| byte == b' ' || byte == b'"' || byte == b'\\' || !byte.is_ascii_graphic())
    {
        return path.to_owned();
    }
    let mut quoted = String::from("\"");
    for byte in path.bytes() {
        match byte {
            b' ' => quoted.push(' '),
            b'\"' => quoted.push_str("\\\""),
            b'\\' => quoted.push_str("\\\\"),
            b'\t' => quoted.push_str("\\t"),
            b'\n' => quoted.push_str("\\n"),
            b'\r' => quoted.push_str("\\r"),
            0x00..=0x1f | 0x7f..=0xff => {
                quoted.push_str(&format!("\\{:03o}", byte));
            }
            _ => quoted.push(char::from(byte)),
        }
    }
    quoted.push('"');
    quoted
}
#[derive(Serialize)]
struct DiffFile {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    old_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    swatch_similarity: Option<u8>,
    change: String,
    old: Option<String>,
    new: Option<String>,
    old_swatch_id: Option<String>,
    new_swatch_id: Option<String>,
    binary: bool,
    old_mode: Option<&'static str>,
    new_mode: Option<&'static str>,
}
#[cfg(test)]
fn diff_files(cwd: &Path, pending: bool) -> Result<Vec<DiffFile>, String> {
    diff_files_with_paths(cwd, pending, &[])
}

fn diff_files_with_paths(
    cwd: &Path,
    pending: bool,
    path_filters: &[String],
) -> Result<Vec<DiffFile>, String> {
    diff_files_with_paths_mode(cwd, pending, path_filters, true)
}

fn diff_files_with_paths_mode(
    cwd: &Path,
    pending: bool,
    path_filters: &[String],
    include_untracked: bool,
) -> Result<Vec<DiffFile>, String> {
    let root = repo(cwd)?;
    let loom_root = root.parent().unwrap();
    let base = thread_pattern(&root)?;
    let pending_state = read_pending_changes(&root)?;
    let mut before = base.clone();
    let mut after = base;
    if pending {
        for path in &pending_state.removals {
            after.remove(path);
        }
        after.extend(pending_state.entries.clone());
    } else {
        for path in &pending_state.removals {
            after.remove(path);
        }
        after.extend(pending_state.entries.clone());
        before = after.clone();
        if !path_filters.is_empty() {
            before.retain(|path, _| path_is_within_filters(path, path_filters));
            after.retain(|path, _| path_is_within_filters(path, path_filters));
        }
        let mut files = BTreeSet::new();
        let mut ignores = IgnoreMatcher::new(loom_root)?;
        collect_visible_files_filtered(
            loom_root,
            loom_root,
            &mut files,
            &mut ignores,
            path_filters,
        )?;
        if !path_filters.is_empty() {
            files.retain(|path| path_is_within_filters(path, path_filters));
        }
        let tracked: BTreeSet<_> = before.keys().chain(after.keys()).cloned().collect();
        add_existing_tracked_files(loom_root, &tracked, &mut files);
        if !include_untracked {
            files.retain(|path| before.contains_key(path));
        }
        for path in before
            .keys()
            .chain(after.keys())
            .chain(files.iter())
            .cloned()
            .collect::<BTreeSet<_>>()
        {
            if path == ".patchwork"
                || (ignores.is_ignored(&path)?
                    && !before.contains_key(&path)
                    && !after.contains_key(&path))
            {
                continue;
            }
            if files.contains(&path) {
                let full = loom_root.join(&path);
                let (bytes, kind, executable) = read_loom_entry(&full)?
                    .ok_or_else(|| format!("loom entry disappeared: {path}"))?;
                let file_id = swatch_id(&kind, &bytes);
                after.insert(
                    path,
                    Entry {
                        file_id,
                        kind,
                        executable,
                    },
                );
            } else if after.contains_key(&path) {
                after.remove(&path);
            }
        }
    }
    if !path_filters.is_empty() {
        before.retain(|path, _| path_is_within_filters(path, path_filters));
        after.retain(|path, _| path_is_within_filters(path, path_filters));
    }
    let paths: BTreeSet<_> = before.keys().chain(after.keys()).cloned().collect();
    let mut files_out = Vec::new();
    for path in paths {
        let old = before.get(&path);
        let new = after.get(&path);
        if old == new {
            continue;
        }
        let old_text = old
            .map(|e| get_swatch(&root, &e.file_id))
            .transpose()?
            .and_then(|b| String::from_utf8(b).ok());
        let new_text = if let Some(entry) = new {
            let working = if !pending {
                read_loom_entry(&loom_root.join(&path))
                    .ok()
                    .flatten()
                    .map(|(bytes, _, _)| bytes)
                    .filter(|b| swatch_id(&entry.kind, b) == entry.file_id)
            } else {
                None
            };
            let bytes = match working {
                Some(bytes) => Some(bytes),
                None => Some(get_swatch(&root, &entry.file_id)?),
            };
            bytes.and_then(|b| String::from_utf8(b).ok())
        } else {
            None
        };
        let change = if old.is_none() {
            "added"
        } else if new.is_none() {
            "deleted"
        } else {
            "modified"
        }
        .to_string();
        files_out.push(DiffFile {
            path,
            old_path: None,
            swatch_similarity: None,
            change,
            binary: ((old.is_some() && old_text.is_none())
                || (new.is_some() && new_text.is_none()))
                && old.map(|entry| entry.file_id.as_str())
                    != new.map(|entry| entry.file_id.as_str()),
            old: old_text,
            new: new_text,
            old_swatch_id: old.map(|entry| entry.file_id.clone()),
            new_swatch_id: new.map(|entry| entry.file_id.clone()),
            old_mode: old.map(entry_mode),
            new_mode: new.map(entry_mode),
        });
    }
    Ok(detect_exact_renames(
        files_out,
        &before,
        &after,
        path_filters.is_empty(),
    ))
}

pub(crate) fn diff_names(cwd: &Path, pending: bool) -> Result<(), String> {
    for file in diff_files_with_paths(cwd, pending, &[])? {
        println!("{}", file.path);
    }
    Ok(())
}

pub(crate) fn diff_is_changed(cwd: &Path, pending: bool) -> Result<bool, String> {
    Ok(!diff_files_with_paths(cwd, pending, &[])?.is_empty())
}

pub(crate) fn diff_check(cwd: &Path, pending: bool) -> Result<bool, String> {
    let files = diff_files_with_paths(cwd, pending, &[])?;
    let mut found_errors = false;
    for file in files {
        if file.binary
            || file.old.as_deref().is_some_and(|text| text.contains('\0'))
            || file.new.as_deref().is_some_and(|text| text.contains('\0'))
        {
            continue;
        }
        let old = file.old.as_deref().unwrap_or_default();
        let Some(new) = file.new.as_deref() else {
            continue;
        };
        const MAX_CHECK_LINES: usize = 1_000_000;
        const MAX_CHECK_CELLS: usize = 1_000_000;
        if old.split_inclusive('\n').count() > MAX_CHECK_LINES
            || new.split_inclusive('\n').count() > MAX_CHECK_LINES
        {
            return Err(format!(
                "diff check line count exceeds its limit for {}",
                file.path
            ));
        }
        // Keep line vectors borrowed from the existing diff strings; only changed
        // replacement lines are copied into the bounded edit result.
        let old_lines = old.split_inclusive('\n').collect::<Vec<_>>();
        let new_lines = new.split_inclusive('\n').collect::<Vec<_>>();
        let edits = line_edits(&old_lines, &new_lines, MAX_CHECK_CELLS).ok_or_else(|| {
            format!(
                "diff check line comparison exceeds its limit for {}",
                file.path
            )
        })?;
        let mut line_delta = 0isize;
        for edit in edits {
            let first_new_line = (edit.start as isize + line_delta).max(0) as usize;
            for (offset, line) in edit.replacement.iter().enumerate() {
                let without_newline = line.strip_suffix('\n').unwrap_or(line);
                let without_crlf = without_newline
                    .strip_suffix('\r')
                    .unwrap_or(without_newline);
                if without_crlf.ends_with(' ') || without_crlf.ends_with('\t') {
                    println!(
                        "{}:{}: trailing whitespace.",
                        file.path,
                        first_new_line + offset + 1
                    );
                    found_errors = true;
                }
            }
            line_delta += edit.replacement.len() as isize - (edit.end - edit.start) as isize;
        }
    }
    Ok(found_errors)
}

fn detect_exact_renames(
    mut files: Vec<DiffFile>,
    before: &Pattern,
    after: &Pattern,
    allow_similarity: bool,
) -> Vec<DiffFile> {
    let mut before_counts = BTreeMap::<String, usize>::new();
    let mut after_counts = BTreeMap::<String, usize>::new();
    for entry in before.values() {
        *before_counts.entry(entry.file_id.clone()).or_default() += 1;
    }
    for entry in after.values() {
        *after_counts.entry(entry.file_id.clone()).or_default() += 1;
    }
    let mut removed_by_swatch = BTreeMap::<String, Vec<usize>>::new();
    let mut added_by_swatch = BTreeMap::<String, Vec<usize>>::new();
    for (index, file) in files.iter().enumerate() {
        match file.change.as_str() {
            "deleted" => {
                if let Some(swatch_id) = file.old_swatch_id.as_deref() {
                    removed_by_swatch
                        .entry(swatch_id.to_owned())
                        .or_default()
                        .push(index);
                }
            }
            "added" => {
                if let Some(swatch_id) = file.new_swatch_id.as_deref() {
                    added_by_swatch
                        .entry(swatch_id.to_owned())
                        .or_default()
                        .push(index);
                }
            }
            _ => {}
        }
    }

    let mut consumed = BTreeSet::new();
    for (swatch_id, removed) in &removed_by_swatch {
        let Some(added) = added_by_swatch.get(swatch_id) else {
            continue;
        };
        // Only infer a move when the content has exactly one removed and one
        // added path. Duplicate content can be a copy, so guessing would lose
        // the distinction between a move and an independent addition/removal.
        if removed.len() != 1
            || added.len() != 1
            || before_counts.get(swatch_id).copied() != Some(1)
            || after_counts.get(swatch_id).copied() != Some(1)
        {
            continue;
        }
        let old_index = removed[0];
        let new_index = added[0];
        let old_path = files[old_index].path.clone();
        files[new_index].change = "renamed".into();
        files[new_index].old_path = Some(old_path);
        files[new_index].swatch_similarity = Some(100);
        files[new_index].old = files[old_index].old.take();
        files[new_index].old_swatch_id = files[old_index].old_swatch_id.take();
        files[new_index].old_mode = files[old_index].old_mode;
        files[new_index].binary = false;
        consumed.insert(old_index);
    }

    if allow_similarity {
        detect_similar_text_renames(
            &mut files,
            &mut consumed,
            before,
            after,
            &before_counts,
            &after_counts,
        );
    }

    let mut result = files
        .into_iter()
        .enumerate()
        .filter_map(|(index, file)| (!consumed.contains(&index)).then_some(file))
        .collect::<Vec<_>>();
    // The original ordering is by path. A rename is represented at its new
    // path, so sorting again keeps the JSON and text interfaces deterministic.
    result.sort_by(|left, right| left.path.cmp(&right.path));
    result
}

fn detect_similar_text_renames(
    files: &mut [DiffFile],
    consumed: &mut BTreeSet<usize>,
    before: &Pattern,
    after: &Pattern,
    before_counts: &BTreeMap<String, usize>,
    after_counts: &BTreeMap<String, usize>,
) {
    const MAX_FILES_PER_SIDE: usize = 64;
    const MAX_FILE_BYTES: usize = 256 * 1024;
    const MAX_TOTAL_BYTES: usize = 4 * 1024 * 1024;
    const MAX_LINES_PER_FILE: usize = 4096;
    const MIN_SIMILARITY: u8 = 66;
    const MIN_BEST_MARGIN: u8 = 10;

    let eligible = |index: usize, change: &str, entries: &[DiffFile]| {
        !consumed.contains(&index) && entries[index].change == change && !entries[index].binary
    };
    let removed = (0..files.len())
        .filter(|&index| eligible(index, "deleted", files))
        .collect::<Vec<_>>();
    let added = (0..files.len())
        .filter(|&index| eligible(index, "added", files))
        .collect::<Vec<_>>();
    if removed.is_empty()
        || added.is_empty()
        || removed.len() > MAX_FILES_PER_SIDE
        || added.len() > MAX_FILES_PER_SIDE
    {
        return;
    }

    let mut total_bytes = 0usize;
    let mut removed_lines = Vec::with_capacity(removed.len());
    for &index in &removed {
        let Some(content) = files[index].old.as_deref() else {
            return;
        };
        if content.len() > MAX_FILE_BYTES
            || content.as_bytes().contains(&0)
            || !same_regular_file_kind(before, &files[index].path)
        {
            removed_lines.push(None);
            continue;
        }
        total_bytes = total_bytes.saturating_add(content.len());
        removed_lines.push(rename_line_signature(content, MAX_LINES_PER_FILE));
    }

    let mut added_lines = Vec::with_capacity(added.len());
    for &index in &added {
        let Some(content) = files[index].new.as_deref() else {
            return;
        };
        if content.len() > MAX_FILE_BYTES
            || content.as_bytes().contains(&0)
            || !same_regular_file_kind(after, &files[index].path)
        {
            added_lines.push(None);
            continue;
        }
        total_bytes = total_bytes.saturating_add(content.len());
        added_lines.push(rename_line_signature(content, MAX_LINES_PER_FILE));
    }
    if total_bytes > MAX_TOTAL_BYTES {
        return;
    }

    let mut scores = vec![vec![None; added.len()]; removed.len()];
    for (removed_position, old_lines) in removed_lines.iter().enumerate() {
        let Some(old_lines) = old_lines else {
            continue;
        };
        let old_id = files[removed[removed_position]]
            .old_swatch_id
            .as_deref()
            .unwrap_or_default();
        if before_counts.get(old_id).copied() != Some(1)
            || after_counts.get(old_id).copied().unwrap_or_default() != 0
        {
            continue;
        }
        for (added_position, new_lines) in added_lines.iter().enumerate() {
            let Some(new_lines) = new_lines else {
                continue;
            };
            let new_id = files[added[added_position]]
                .new_swatch_id
                .as_deref()
                .unwrap_or_default();
            if before_counts.get(new_id).copied().unwrap_or_default() != 0
                || after_counts.get(new_id).copied() != Some(1)
            {
                continue;
            }
            let old_bytes = files[removed[removed_position]]
                .old
                .as_deref()
                .unwrap_or_default()
                .len();
            let new_bytes = files[added[added_position]]
                .new
                .as_deref()
                .unwrap_or_default()
                .len();
            let largest = old_bytes.max(new_bytes);
            if largest == 0 || old_bytes.min(new_bytes) * 2 < largest {
                continue;
            }
            let score = line_similarity_score(old_lines, new_lines);
            if score >= MIN_SIMILARITY {
                scores[removed_position][added_position] = Some(score);
            }
        }
    }

    let best_added = scores
        .iter()
        .map(|row| unique_similarity_choice(row, MIN_SIMILARITY, MIN_BEST_MARGIN))
        .collect::<Vec<_>>();
    let mut best_removed = vec![None; added.len()];
    for added_position in 0..added.len() {
        let column = scores
            .iter()
            .map(|row| row[added_position])
            .collect::<Vec<_>>();
        best_removed[added_position] =
            unique_similarity_choice(&column, MIN_SIMILARITY, MIN_BEST_MARGIN);
    }

    for (removed_position, choice) in best_added.iter().enumerate() {
        let Some((added_position, score)) = choice else {
            continue;
        };
        if best_removed[*added_position].map(|(position, _)| position) != Some(removed_position) {
            continue;
        }
        let old_index = removed[removed_position];
        let new_index = added[*added_position];
        let old_path = files[old_index].path.clone();
        files[new_index].change = "renamed".into();
        files[new_index].old_path = Some(old_path);
        files[new_index].swatch_similarity = Some(*score);
        files[new_index].old = files[old_index].old.take();
        files[new_index].old_swatch_id = files[old_index].old_swatch_id.take();
        files[new_index].old_mode = files[old_index].old_mode;
        files[new_index].binary = false;
        consumed.insert(old_index);
    }
}

fn same_regular_file_kind(pattern: &Pattern, path: &str) -> bool {
    pattern.get(path).is_some_and(|entry| entry.kind == "file")
}

fn rename_line_signature(content: &str, max_lines: usize) -> Option<Vec<&str>> {
    let mut lines = content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    if lines.len() < 4 || lines.len() > max_lines {
        return None;
    }
    lines.sort_unstable();
    Some(lines)
}

fn line_similarity_score(left: &[&str], right: &[&str]) -> u8 {
    let (mut left_index, mut right_index, mut common) = (0, 0, 0usize);
    while left_index < left.len() && right_index < right.len() {
        match left[left_index].cmp(right[right_index]) {
            std::cmp::Ordering::Less => left_index += 1,
            std::cmp::Ordering::Greater => right_index += 1,
            std::cmp::Ordering::Equal => {
                common += 1;
                left_index += 1;
                right_index += 1;
            }
        }
    }
    ((common * 200) / (left.len() + right.len())).min(100) as u8
}

fn unique_similarity_choice(
    scores: &[Option<u8>],
    minimum: u8,
    minimum_margin: u8,
) -> Option<(usize, u8)> {
    let mut best = None;
    let mut second = 0;
    let mut tied = false;
    for (index, score) in scores
        .iter()
        .enumerate()
        .filter_map(|(index, score)| score.map(|score| (index, score)))
    {
        match best {
            None => best = Some((index, score)),
            Some((_, best_score)) if score > best_score => {
                second = best_score;
                best = Some((index, score));
                tied = false;
            }
            Some((_, best_score)) if score == best_score => tied = true,
            Some(_) if score > second => second = score,
            Some(_) => {}
        }
    }
    let (index, score) = best?;
    (score >= minimum && !tied && score.saturating_sub(second) >= minimum_margin)
        .then_some((index, score))
}
fn diff_with_paths(
    cwd: &Path,
    pending: bool,
    json: bool,
    path_filters: &[String],
) -> Result<(), String> {
    diff_with_style_and_paths(cwd, pending, json, false, path_filters)
}

fn diff_with_style(
    cwd: &Path,
    pending: bool,
    json: bool,
    shim_compatibility_style: bool,
) -> Result<(), String> {
    diff_with_style_and_paths(cwd, pending, json, shim_compatibility_style, &[])
}

fn diff_with_style_and_paths(
    cwd: &Path,
    pending: bool,
    json: bool,
    shim_compatibility_style: bool,
    path_filters: &[String],
) -> Result<(), String> {
    let files_out = diff_files_with_paths(cwd, pending, path_filters)?;
    if json {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"pending":pending,"files":files_out})
        );
        return Ok(());
    }
    print!("{}", render_diff(files_out, shim_compatibility_style));
    Ok(())
}

macro_rules! diff_line {
    ($out:expr, $($arg:tt)*) => {{
        use std::fmt::Write as _;
        writeln!($out, $($arg)*).expect("writing to String");
    }};
}
macro_rules! diff_text {
    ($out:expr, $($arg:tt)*) => {{
        use std::fmt::Write as _;
        write!($out, $($arg)*).expect("writing to String");
    }};
}

fn render_diff(files_out: Vec<DiffFile>, shim_compatibility_style: bool) -> String {
    let mut output = String::new();
    let out = &mut output;
    for file in files_out {
        let old_path = file.old_path.as_deref().unwrap_or(&file.path);
        let path_a = if shim_compatibility_style {
            git_diff_path(&format!("a/{old_path}"))
        } else {
            quote_patch_path(&format!("a/{old_path}"))
        };
        let path_b = if shim_compatibility_style {
            git_diff_path(&format!("b/{}", file.path))
        } else {
            quote_patch_path(&format!("b/{}", file.path))
        };
        if shim_compatibility_style {
            diff_line!(out, "diff --git {path_a} {path_b}");
        } else {
            diff_line!(out, "diff --patchwork {path_a} {path_b}");
        }
        if let Some(old_path) = &file.old_path {
            if let Some(similarity) = file.swatch_similarity {
                if shim_compatibility_style {
                    diff_line!(out, "similarity index {similarity}%");
                } else if similarity < 100 {
                    diff_line!(out, "swatch similarity {similarity}%");
                }
            }
            if shim_compatibility_style {
                diff_line!(out, "rename from {}", quote_patch_path(old_path));
                diff_line!(out, "rename to {}", quote_patch_path(&file.path));
            } else {
                diff_line!(out, "path moved from {}", quote_patch_path(old_path));
                diff_line!(out, "path moved to {}", quote_patch_path(&file.path));
            }
        }
        let (old_text, new_text) = (file.old.as_deref(), file.new.as_deref());
        if file.binary {
            if shim_compatibility_style {
                diff_line!(out, "Binary files {path_a} and {path_b} differ");
            } else {
                diff_line!(out, "Binary swatches differ: {path_a} and {path_b}");
            }
            continue;
        }
        match (file.old_mode, file.new_mode) {
            (None, Some(new_mode)) if shim_compatibility_style => {
                diff_line!(out, "new file mode {new_mode}")
            }
            (None, Some(new_mode)) => diff_line!(out, "new path permissions {new_mode}"),
            (Some(old_mode), None) if shim_compatibility_style => {
                diff_line!(out, "deleted file mode {old_mode}")
            }
            (Some(old_mode), None) => diff_line!(out, "removed path permissions {old_mode}"),
            (Some(old_mode), Some(new_mode)) if old_mode != new_mode => {
                if shim_compatibility_style {
                    diff_line!(out, "old mode {old_mode}");
                    diff_line!(out, "new mode {new_mode}");
                } else {
                    diff_line!(out, "prior path permissions {old_mode}");
                    diff_line!(out, "new path permissions {new_mode}");
                }
            }
            _ => {}
        }
        if shim_compatibility_style && file.old != file.new {
            let old_id = git_blob_abbreviation(file.old.as_deref());
            let new_id = git_blob_abbreviation(file.new.as_deref());
            if let Some(mode) = file.old_mode.filter(|mode| Some(*mode) == file.new_mode) {
                diff_line!(out, "index {old_id}..{new_id} {mode}");
            } else {
                diff_line!(out, "index {old_id}..{new_id}");
            }
        }
        let old_header = if old_text.is_some() {
            &path_a
        } else {
            "/dev/null"
        };
        let new_header = if new_text.is_some() {
            &path_b
        } else {
            "/dev/null"
        };
        print_unified_file(
            out,
            old_text.unwrap_or(""),
            new_text.unwrap_or(""),
            old_header,
            new_header,
            shim_compatibility_style,
        );
    }
    output
}

fn git_blob_abbreviation(content: Option<&str>) -> String {
    let Some(content) = content else {
        return "0000000".into();
    };
    let mut hash = sha1::Sha1::new();
    hash.update(format!("blob {}\0", content.len()).as_bytes());
    hash.update(content.as_bytes());
    format!("{:x}", hash.finalize())[..7].to_owned()
}

fn git_diff_path(path: &str) -> String {
    if path
        .bytes()
        .any(|b| b == b'"' || b == b'\\' || b < 0x20 || b >= 0x7f)
    {
        git_compatibility_quote_path(path)
    } else {
        path.to_owned()
    }
}

fn entry_mode(entry: &Entry) -> &'static str {
    match (entry.kind.as_str(), entry.executable) {
        ("symlink", _) => "120000",
        (_, true) => "100755",
        _ => "100644",
    }
}

fn quote_patch_path(path: &str) -> String {
    if !path
        .bytes()
        .any(|byte| byte.is_ascii_whitespace() || byte == b'\\' || byte == b'"' || byte < 0x20)
    {
        return path.to_owned();
    }
    let mut quoted = String::from("\"");
    for character in path.chars() {
        match character {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\t' => quoted.push_str("\\t"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            character if character.is_control() => {
                use std::fmt::Write;
                let _ = write!(quoted, "\\{:03o}", character as u32);
            }
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

fn print_unified_file(
    out: &mut String,
    old: &str,
    new: &str,
    path_a: &str,
    path_b: &str,
    git_style: bool,
) {
    if old.as_bytes().contains(&0) || new.as_bytes().contains(&0) {
        diff_line!(out, "Binary swatches differ: {path_a} and {path_b}");
        return;
    }
    const MAX_DIFF_CELLS: usize = 4_000_000;
    const CONTEXT: usize = 3;
    let old_lines: Vec<String> = old.split_inclusive('\n').map(str::to_owned).collect();
    let new_lines: Vec<String> = new.split_inclusive('\n').map(str::to_owned).collect();
    let Some(edits) = line_edits(&old_lines, &new_lines, MAX_DIFF_CELLS) else {
        diff_line!(
            out,
            "Text diff omitted: line comparison exceeds the configured limit"
        );
        return;
    };
    if edits.is_empty() {
        return;
    }

    let suffix_a = if git_style && path_a.contains(' ') {
        "\t"
    } else {
        ""
    };
    let suffix_b = if git_style && path_b.contains(' ') {
        "\t"
    } else {
        ""
    };
    diff_line!(out, "--- {path_a}{suffix_a}");
    diff_line!(out, "+++ {path_b}{suffix_b}");
    let mut groups: Vec<(usize, usize, usize)> = Vec::new();
    for edit in &edits {
        let start = edit.start.saturating_sub(CONTEXT);
        let end = edit.end.saturating_add(CONTEXT).min(old_lines.len());
        if let Some(last) = groups.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                last.2 += 1;
                continue;
            }
        }
        groups.push((start, end, 1));
    }

    let mut edit_index = 0;
    let mut prior_delta: isize = 0;
    for (base_start, base_end, edit_count) in groups {
        let group_start_index = edit_index;
        edit_index += edit_count;
        let group_edits = &edits[group_start_index..edit_index];
        let delta: isize = group_edits
            .iter()
            .map(|edit| edit.replacement.len() as isize - (edit.end - edit.start) as isize)
            .sum();
        let old_count = base_end - base_start;
        let new_count = (old_count as isize + delta) as usize;
        let new_start = (base_start as isize + prior_delta).max(0) as usize;
        let old_header_start = if old_count == 0 {
            base_start
        } else {
            base_start + 1
        };
        let new_header_start = if new_count == 0 {
            new_start
        } else {
            new_start + 1
        };
        if git_style {
            let old_range = if old_count == 1 {
                old_header_start.to_string()
            } else {
                format!("{old_header_start},{old_count}")
            };
            let new_range = if new_count == 1 {
                new_header_start.to_string()
            } else {
                format!("{new_header_start},{new_count}")
            };
            diff_line!(out, "@@ -{old_range} +{new_range} @@");
        } else {
            diff_line!(
                out,
                "@@ -{old_header_start},{old_count} +{new_header_start},{new_count} @@"
            );
        }

        let mut old_cursor = base_start;
        for edit in group_edits {
            for line in &old_lines[old_cursor..edit.start] {
                print_patch_line(out, ' ', line);
            }
            for line in &old_lines[edit.start..edit.end] {
                print_patch_line(out, '-', line);
            }
            for line in &edit.replacement {
                print_patch_line(out, '+', line);
            }
            old_cursor = edit.end;
        }
        for line in &old_lines[old_cursor..base_end] {
            print_patch_line(out, ' ', line);
        }
        prior_delta += delta;
    }
}

fn print_patch_line(out: &mut String, prefix: char, line: &str) {
    diff_text!(out, "{prefix}{line}");
    if !line.ends_with('\n') {
        diff_line!(out, "\n\\ No newline at end of file");
    }
}
fn collect_files(root: &Path, at: &Path, out: &mut BTreeSet<String>) -> Result<(), String> {
    for item in fs::read_dir(at).map_err(display)? {
        let item = item.map_err(display)?;
        let path = item.path();
        if path == root.join(".patchwork") || path == root.join(".git") {
            continue;
        }
        let kind = item.file_type().map_err(display)?;
        if kind.is_dir() {
            collect_files(root, &path, out)?;
        } else if kind.is_file() || kind.is_symlink() {
            out.insert(portable_repo_path(root, &path)?);
        }
    }
    Ok(())
}

fn collect_visible_files(
    root: &Path,
    at: &Path,
    out: &mut BTreeSet<String>,
    ignores: &mut IgnoreMatcher,
) -> Result<(), String> {
    collect_visible_files_filtered(root, at, out, ignores, &[])
}

fn collect_visible_files_filtered(
    root: &Path,
    at: &Path,
    out: &mut BTreeSet<String>,
    ignores: &mut IgnoreMatcher,
    path_filters: &[String],
) -> Result<(), String> {
    collect_visible_files_filtered_inner(root, at, out, ignores, path_filters)?;
    validate_pattern_paths(out.iter())
}

fn collect_visible_files_filtered_inner(
    root: &Path,
    at: &Path,
    out: &mut BTreeSet<String>,
    ignores: &mut IgnoreMatcher,
    path_filters: &[String],
) -> Result<(), String> {
    for item in fs::read_dir(at).map_err(display)? {
        let item = item.map_err(display)?;
        let path = item.path();
        if path == root.join(".patchwork") || path == root.join(".git") {
            continue;
        }
        let relative = portable_repo_path(root, &path)?;
        let kind = item.file_type().map_err(display)?;
        if kind.is_dir() {
            if !ignores.is_ignored(&relative)?
                && directory_may_contain_filtered_path(&relative, path_filters)
            {
                collect_visible_files_filtered_inner(root, &path, out, ignores, path_filters)?;
            }
        } else if (kind.is_file() || kind.is_symlink()) && !ignores.is_ignored(&relative)? {
            out.insert(relative);
        }
    }
    Ok(())
}

fn directory_may_contain_filtered_path(directory: &str, filters: &[String]) -> bool {
    filters.is_empty()
        || filters.iter().any(|prefix| {
            prefix == directory
                || prefix.starts_with(&format!("{directory}/"))
                || directory.starts_with(&format!("{prefix}/"))
        })
}

fn add_existing_tracked_files(root: &Path, tracked: &BTreeSet<String>, out: &mut BTreeSet<String>) {
    for path in tracked {
        if fs::symlink_metadata(root.join(path)).is_ok() {
            out.insert(path.clone());
        }
    }
}

#[cfg(test)]
fn is_ignored(root: &Path, path: &str) -> bool {
    IgnoreMatcher::new(root).unwrap().is_ignored(path).unwrap()
}

#[derive(Clone, Debug)]
struct IgnoreRule {
    base: Arc<str>,
    pattern: Arc<str>,
    negated: bool,
    directory_only: bool,
    anchored: bool,
}

#[derive(Debug)]
struct IgnoreMatcher {
    root: PathBuf,
    root_rules: Vec<IgnoreRule>,
    nested_rules: BTreeMap<String, Vec<IgnoreRule>>,
    active_rules: Vec<IgnoreRule>,
    loaded_file_bytes: usize,
    loaded_rule_count: usize,
}

impl IgnoreMatcher {
    fn new(root: &Path) -> Result<Self, String> {
        Self::with_global_ignore(root, global_patchworkignore_path().as_deref())
    }

    fn with_global_ignore(root: &Path, global_path: Option<&Path>) -> Result<Self, String> {
        let mut matcher = Self {
            root: root.to_path_buf(),
            root_rules: Vec::new(),
            nested_rules: BTreeMap::new(),
            active_rules: Vec::new(),
            loaded_file_bytes: 0,
            loaded_rule_count: 0,
        };
        if let Some(path) = global_path {
            let rules = matcher.read_ignore_file(path, "")?;
            matcher.root_rules.extend(rules);
        }
        let rules = matcher.read_ignore_file(&root.join(".patchworkignore"), "")?;
        matcher.root_rules.extend(rules);
        Ok(matcher)
    }

    fn is_ignored(&mut self, path: &str) -> Result<bool, String> {
        let components: Vec<_> = path.split('/').collect();
        if components.is_empty() || components.iter().any(|component| component.is_empty()) {
            return Ok(false);
        }
        // Keep one reusable rule stack per matcher. Status walks may inspect
        // thousands of paths against the same ignore files; cloning rule
        // strings for every path made that scan allocate in proportion to
        // paths × rules. Arc-backed rule text keeps stack refreshes cheap, and
        // the retained capacity is bounded by rules on the deepest path.
        self.active_rules.clear();
        self.active_rules.extend(self.root_rules.iter().cloned());
        let mut directory = String::new();
        for component in components.iter().take(components.len().saturating_sub(1)) {
            if !directory.is_empty() {
                directory.push('/');
            }
            directory.push_str(component);
            if apply_ignore_rules(&self.active_rules, &directory, true)? {
                // A child cannot be re-included while its parent directory stays
                // ignored, matching the safe traversal behavior of common ignore
                // systems.
                return Ok(true);
            }
            self.load_nested_rules(&directory)?;
        }
        let is_directory = fs::symlink_metadata(self.root.join(path))
            .map(|metadata| metadata.file_type().is_dir())
            .unwrap_or(false);
        apply_ignore_rules(&self.active_rules, path, is_directory)
    }

    fn load_nested_rules(&mut self, directory: &str) -> Result<(), String> {
        if !self.nested_rules.contains_key(directory) {
            let path = self.root.join(directory).join(".patchworkignore");
            let parsed = self.read_ignore_file(&path, directory)?;
            self.nested_rules.insert(directory.to_owned(), parsed);
        }
        if let Some(rules) = self.nested_rules.get(directory) {
            self.active_rules.extend(rules.iter().cloned());
        }
        Ok(())
    }

    fn read_ignore_file(&mut self, path: &Path, base: &str) -> Result<Vec<IgnoreRule>, String> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Vec::new());
            }
            Err(error) => {
                return Err(format!(
                    "cannot read Patchwork ignore file {}: {}",
                    path.display(),
                    display(error)
                ));
            }
        };
        let mut contents = Vec::new();
        file.take((MAX_PATCHWORKIGNORE_FILE_BYTES + 1) as u64)
            .read_to_end(&mut contents)
            .map_err(|error| {
                format!(
                    "cannot read Patchwork ignore file {}: {}",
                    path.display(),
                    display(error)
                )
            })?;
        if contents.len() > MAX_PATCHWORKIGNORE_FILE_BYTES {
            return Err(format!(
                "Patchwork ignore file {} exceeds the {}-byte limit",
                path.display(),
                MAX_PATCHWORKIGNORE_FILE_BYTES
            ));
        }
        let next_total_bytes = self
            .loaded_file_bytes
            .checked_add(contents.len())
            .filter(|bytes| *bytes <= MAX_PATCHWORKIGNORE_TOTAL_BYTES)
            .ok_or_else(|| {
                format!(
                    "Patchwork ignore files exceed the {}-byte total limit",
                    MAX_PATCHWORKIGNORE_TOTAL_BYTES
                )
            })?;
        let contents = String::from_utf8(contents).map_err(|error| {
            format!(
                "Patchwork ignore file {} is not valid UTF-8: {}",
                path.display(),
                error
            )
        })?;
        let remaining_rules = MAX_PATCHWORKIGNORE_TOTAL_RULES - self.loaded_rule_count;
        let rules = parse_ignore_rules(&contents, base, remaining_rules)
            .map_err(|error| format!("Patchwork ignore file {}: {error}", path.display()))?;
        self.loaded_file_bytes = next_total_bytes;
        self.loaded_rule_count += rules.len();
        Ok(rules)
    }
}

fn global_patchworkignore_path() -> Option<PathBuf> {
    let config_directory = env::var_os("PATCHWORK_CONFIG_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            #[cfg(windows)]
            {
                env::var_os("APPDATA")
                    .filter(|path| !path.is_empty())
                    .map(PathBuf::from)
                    .map(|path| path.join("Patchwork"))
                    .or_else(|| {
                        env::var_os("USERPROFILE")
                            .filter(|path| !path.is_empty())
                            .map(PathBuf::from)
                            .map(|path| path.join("AppData/Roaming/Patchwork"))
                    })
            }
            #[cfg(not(windows))]
            {
                env::var_os("XDG_CONFIG_HOME")
                    .filter(|path| !path.is_empty())
                    .map(PathBuf::from)
                    .map(|path| path.join("patchwork"))
                    .or_else(|| {
                        env::var_os("HOME")
                            .filter(|path| !path.is_empty())
                            .map(PathBuf::from)
                            .map(|path| path.join(".config/patchwork"))
                    })
            }
        })?;
    Some(config_directory.join(".patchworkignore"))
}

fn parse_ignore_rules(
    contents: &str,
    base: &str,
    max_rules: usize,
) -> Result<Vec<IgnoreRule>, String> {
    let mut rules = Vec::new();
    let base: Arc<str> = Arc::from(base);
    for raw in contents.lines() {
        let mut line = raw;
        while line.ends_with(' ') {
            let index = line.len() - 1;
            if !is_escaped(line.as_bytes(), index) {
                line = &line[..index];
            } else {
                break;
            }
        }
        if line.is_empty() || (line.starts_with('#') && !is_escaped(line.as_bytes(), 0)) {
            continue;
        }
        let (negated, pattern) = if let Some(pattern) = line.strip_prefix('!') {
            (true, pattern)
        } else {
            (false, line)
        };
        if pattern.is_empty() {
            continue;
        }
        let directory_only =
            pattern.ends_with('/') && !is_escaped(pattern.as_bytes(), pattern.len() - 1);
        let pattern = if directory_only {
            &pattern[..pattern.len() - 1]
        } else {
            pattern
        };
        let anchored = pattern.starts_with('/');
        let pattern = if anchored { &pattern[1..] } else { pattern };
        if pattern.is_empty() {
            continue;
        }
        if rules.len() >= max_rules {
            return Err(format!(
                "ignore rules exceed the {MAX_PATCHWORKIGNORE_TOTAL_RULES}-rule total limit"
            ));
        }
        rules.push(IgnoreRule {
            base: base.clone(),
            pattern: Arc::from(pattern),
            negated,
            directory_only,
            anchored,
        });
    }
    Ok(rules)
}

fn is_escaped(bytes: &[u8], index: usize) -> bool {
    let mut backslashes = 0;
    let mut cursor = index;
    while cursor > 0 && bytes[cursor - 1] == b'\\' {
        backslashes += 1;
        cursor -= 1;
    }
    backslashes % 2 == 1
}

fn apply_ignore_rules(
    rules: &[IgnoreRule],
    path: &str,
    is_directory: bool,
) -> Result<bool, String> {
    let mut ignored = false;
    for rule in rules {
        let relative = if rule.base.is_empty() {
            path
        } else if let Some(relative) = path
            .strip_prefix(&*rule.base)
            .and_then(|p| p.strip_prefix('/'))
        {
            relative
        } else {
            continue;
        };
        if relative.is_empty() || (rule.directory_only && !is_directory) {
            continue;
        }
        let has_slash = rule.pattern.contains('/');
        let matches = if rule.anchored || has_slash {
            glob_match(&rule.pattern, relative)?
        } else {
            let mut matched = false;
            for component in relative.split('/') {
                if glob_match(&rule.pattern, component)? {
                    matched = true;
                    break;
                }
            }
            matched
        };
        if matches {
            ignored = !rule.negated;
        }
    }
    Ok(ignored)
}

fn glob_match(pattern: &str, value: &str) -> Result<bool, String> {
    fn matches(
        pattern: &[u8],
        value: &[u8],
        pattern_index: usize,
        value_index: usize,
        memo: &mut [i8],
        columns: usize,
    ) -> bool {
        let slot = pattern_index * columns + value_index;
        if memo[slot] != -1 {
            return memo[slot] == 1;
        }
        let result = if pattern_index == pattern.len() {
            value_index == value.len()
        } else {
            match pattern[pattern_index] {
                b'*' => {
                    let double = pattern.get(pattern_index + 1) == Some(&b'*');
                    let after_stars = pattern_index + if double { 2 } else { 1 };
                    let globstar = double
                        && (pattern_index == 0 || pattern[pattern_index - 1] == b'/')
                        && (after_stars == pattern.len() || pattern[after_stars] == b'/');
                    if globstar {
                        let after_globstar = if pattern.get(after_stars) == Some(&b'/') {
                            after_stars + 1
                        } else {
                            after_stars
                        };
                        matches(pattern, value, after_globstar, value_index, memo, columns)
                            || (value_index < value.len()
                                && matches(
                                    pattern,
                                    value,
                                    pattern_index,
                                    value_index + 1,
                                    memo,
                                    columns,
                                ))
                    } else {
                        matches(pattern, value, after_stars, value_index, memo, columns)
                            || (value_index < value.len()
                                && value[value_index] != b'/'
                                && matches(
                                    pattern,
                                    value,
                                    pattern_index,
                                    value_index + 1,
                                    memo,
                                    columns,
                                ))
                    }
                }
                b'?' => {
                    value_index < value.len()
                        && value[value_index] != b'/'
                        && matches(
                            pattern,
                            value,
                            pattern_index + 1,
                            value_index + 1,
                            memo,
                            columns,
                        )
                }
                b'[' => {
                    if let Some((matched, next_index)) = match_character_class(
                        pattern,
                        pattern_index,
                        value.get(value_index).copied(),
                    ) {
                        matched
                            && matches(pattern, value, next_index, value_index + 1, memo, columns)
                    } else {
                        value.get(value_index) == Some(&b'[')
                            && matches(
                                pattern,
                                value,
                                pattern_index + 1,
                                value_index + 1,
                                memo,
                                columns,
                            )
                    }
                }
                b'\\' if pattern_index + 1 < pattern.len() => {
                    value.get(value_index) == pattern.get(pattern_index + 1)
                        && matches(
                            pattern,
                            value,
                            pattern_index + 2,
                            value_index + 1,
                            memo,
                            columns,
                        )
                }
                literal => {
                    value.get(value_index) == Some(&literal)
                        && matches(
                            pattern,
                            value,
                            pattern_index + 1,
                            value_index + 1,
                            memo,
                            columns,
                        )
                }
            }
        };
        memo[slot] = i8::from(result);
        result
    }

    let pattern = pattern.as_bytes();
    let value = value.as_bytes();
    if pattern.len().saturating_add(value.len()) > MAX_IGNORE_GLOB_INPUT_BYTES {
        return Err(format!(
            "ignore pattern/path pair exceeds the {}-byte matching limit",
            MAX_IGNORE_GLOB_INPUT_BYTES
        ));
    }
    let columns = value.len() + 1;
    let cells = (pattern.len() + 1)
        .checked_mul(columns)
        .filter(|cells| *cells <= MAX_IGNORE_GLOB_MATCH_CELLS)
        .ok_or_else(|| {
            format!(
                "ignore pattern/path pair exceeds the {}-cell matching limit",
                MAX_IGNORE_GLOB_MATCH_CELLS
            )
        })?;
    let mut memo = Vec::new();
    memo.try_reserve_exact(cells)
        .map_err(|error| format!("cannot allocate bounded ignore matcher: {error}"))?;
    memo.resize(cells, -1);
    Ok(matches(pattern, value, 0, 0, &mut memo, columns))
}

fn match_character_class(pattern: &[u8], start: usize, value: Option<u8>) -> Option<(bool, usize)> {
    let value = value?;
    if value == b'/' {
        return Some((false, start + 1));
    }
    let mut index = start + 1;
    let negated = pattern
        .get(index)
        .is_some_and(|byte| *byte == b'!' || *byte == b'^');
    if negated {
        index += 1;
    }
    let mut matched = false;
    let mut has_member = false;
    if pattern.get(index) == Some(&b']') {
        matched = value == b']';
        has_member = true;
        index += 1;
    }
    while index < pattern.len() && pattern[index] != b']' {
        let first = if pattern[index] == b'\\' && index + 1 < pattern.len() {
            index += 1;
            pattern[index]
        } else {
            pattern[index]
        };
        index += 1;
        if pattern.get(index) == Some(&b'-')
            && pattern.get(index + 1).is_some_and(|byte| *byte != b']')
        {
            index += 1;
            let last = pattern[index];
            index += 1;
            matched |= (first..=last).contains(&value);
        } else {
            matched |= first == value;
        }
        has_member = true;
    }
    if index == pattern.len() || !has_member {
        return None;
    }
    Some((if negated { !matched } else { matched }, index + 1))
}
fn record(cwd: &Path, message: &str) -> Result<(), String> {
    record_with_thread_tip_guard(cwd, message, None)
}

fn record_with_thread_tip_guard(
    cwd: &Path,
    message: &str,
    expected_thread_tip: Option<Option<String>>,
) -> Result<(), String> {
    record_with_output(cwd, message, expected_thread_tip, true).map(|_| ())
}

fn record_with_output(
    cwd: &Path,
    message: &str,
    expected_thread_tip: Option<Option<String>>,
    announce: bool,
) -> Result<String, String> {
    let root = repo(cwd)?;
    recover_repo(&root)?;
    let _workloom_lock = acquire_workloom_lock(&root)?;
    let thread = active_thread(&root)?;
    let previous_revision = revision_for_thread(&root, &thread)?;
    if expected_thread_tip
        .as_ref()
        .is_some_and(|expected| expected != &previous_revision)
    {
        return Err(
            "thread tip did not match --expect-thread-tip; pending changes are preserved".into(),
        );
    }
    let mut pattern = thread_pattern_for_record(&root)?;
    let mut pending = read_pending_changes(&root)?;
    if pending.entries.is_empty() && pending.removals.is_empty() {
        return Err("no pending changes; use 'patchwork include <path>'".into());
    }
    for path in pending.entries.keys().chain(pending.removals.iter()) {
        enforce_agent_path_scope(path)?;
    }
    for path in &pending.removals {
        pattern.remove(path);
    }
    let pending_changes_id = pending_changes_id(&pending)?;
    pattern.append(&mut pending.entries);
    let stitch_runs = stitch_checks::run_blocking_checks(
        &root,
        &pattern,
        previous_revision.clone(),
        "before-record",
        &thread,
        None,
    )?;
    let request = RevisionRequest {
        thread: &thread,
        expected_previous_revision: previous_revision.clone(),
        parents: previous_revision.into_iter().collect(),
        pattern,
        pending_changes_id,
        message,
        operation: "record",
        piece_id: None,
        stitch_runs: stitch_runs.clone(),
        resolution_provenance: Vec::new(),
    };
    let thread_locks = acquire_thread_locks(&root, &[&thread])?;
    record_revision_with_locks_output(&root, request, thread_locks, announce)?;
    let revision = revision_for_thread(&root, &thread)?.ok_or("recorded revision is missing")?;
    stitch_checks::run_advisory_checks_for_revision(&root, &revision, "after-record");
    Ok(revision)
}

fn piece_command(cwd: &Path, args: &[String]) -> Result<(), String> {
    let action = args
        .first()
        .map(String::as_str)
        .ok_or("piece requires show or evolve")?;
    let root = repo(cwd)?;
    recover_repo(&root)?;
    let _workloom_lock = if action == "evolve" {
        Some(acquire_workloom_lock(&root)?)
    } else {
        None
    };
    match action {
        "show" => {
            let piece_id = args.get(1).ok_or("piece show requires a piece ID")?;
            validate_piece_id(piece_id)?;
            let revisions = piece_revisions(&root, piece_id)?;
            if revisions.is_empty() {
                return Err(format!("unknown or unreachable patch piece '{piece_id}'"));
            }
            let mut revision_views = Vec::new();
            for revision in &revisions {
                let parent_pattern = revision
                    .parents
                    .first()
                    .map(|parent| pattern_for_revision(&root, parent))
                    .transpose()?
                    .unwrap_or_default();
                let pattern = pattern_for_revision(&root, &revision.id)?;
                let files = piece_diff_files(&root, &parent_pattern, &pattern)?;
                let (operations, run_ids) = piece_seams(&root, &revision.id)?;
                let task_id = operations
                    .iter()
                    .find_map(|event| event["task_id"].as_str().map(str::to_owned));
                let actor_id = operations
                    .iter()
                    .find_map(|event| event["actor_id"].as_str().map(str::to_owned));
                let parent_piece_ids = revision
                    .parents
                    .iter()
                    .map(|parent| {
                        let parent_revision: Revision =
                            serde_json::from_slice(&get_swatch(&root, parent)?).map_err(display)?;
                        Ok(parent_revision.piece_id)
                    })
                    .collect::<Result<Vec<String>, String>>()?;
                let checks = stitch_checks::piece_evidence(
                    &root,
                    &run_ids,
                    &revision.id,
                    &revision.pattern_id,
                )?;
                let mut seams = operations;
                for seam in &mut seams {
                    canonicalize_seam_json(seam);
                }
                revision_views.push(serde_json::json!({
                    "revision": revision,
                    "intent": revision.message,
                    "task_id": task_id,
                    "actor_id": actor_id,
                    "parent_piece_ids": parent_piece_ids,
                    "files": files,
                    "stitch_checks": checks,
                    "seams": seams,
                }));
            }
            if args.iter().any(|arg| arg == "--json") {
                println!(
                    "{}",
                    serde_json::json!({"schema_version":2,"piece_id":piece_id.to_ascii_lowercase(),"revisions":revision_views})
                );
            } else {
                println!("Patch piece {}", piece_id.to_ascii_lowercase());
                for view in revision_views {
                    let revision = &view["revision"];
                    println!(
                        "  {} {}\n      intent: {}\n      task: {}  actor: {}",
                        revision["id"],
                        revision["timestamp"],
                        view["intent"],
                        view["task_id"].as_str().unwrap_or("unspecified"),
                        view["actor_id"].as_str().unwrap_or("unspecified")
                    );
                    for file in view["files"].as_array().into_iter().flatten() {
                        println!(
                            "      {}: {}",
                            file["change"].as_str().unwrap_or("changed"),
                            file["path"].as_str().unwrap_or("")
                        );
                    }
                    for evidence in view["stitch_checks"].as_array().into_iter().flatten() {
                        println!(
                            "      check {}: {}{}",
                            evidence["stitch_check_name"].as_str().unwrap_or("unknown"),
                            evidence["status"].as_str().unwrap_or("unknown"),
                            if evidence["evidence_stale"] == true {
                                " (stale)"
                            } else {
                                ""
                            }
                        );
                    }
                }
            }
            Ok(())
        }
        "evolve" => {
            let expected_thread_tip = expected_revision_guard(args, "--expect-thread-tip")?;
            let piece_id = args.get(1).ok_or("piece evolve requires a piece ID")?;
            validate_piece_id(piece_id)?;
            let message = args
                .windows(2)
                .find(|window| window[0] == "-m" || window[0] == "--message")
                .map(|window| window[1].clone())
                .ok_or("piece evolve requires -m <message>")?;
            let thread = active_thread(&root)?;
            let previous_revision = revision_for_thread(&root, &thread)?;
            if expected_thread_tip
                .as_ref()
                .is_some_and(|expected| expected != &previous_revision)
            {
                return Err(
                    "thread tip did not match --expect-thread-tip; pending changes are preserved"
                        .into(),
                );
            }
            let current_id = previous_revision
                .as_deref()
                .ok_or("cannot evolve a patch piece on an empty thread")?;
            let current: Revision =
                serde_json::from_slice(&get_swatch(&root, current_id)?).map_err(display)?;
            if current.piece_id != piece_id.to_ascii_lowercase() {
                return Err(format!(
                    "patch piece '{piece_id}' is not the active thread revision; evolve only the current piece"
                ));
            }
            let mut pattern = thread_pattern_for_record(&root)?;
            let mut pending_changes = read_pending_changes(&root)?;
            if pending_changes.entries.is_empty() && pending_changes.removals.is_empty() {
                return Err("no pending changes to evolve".into());
            }
            for path in &pending_changes.removals {
                pattern.remove(path);
            }
            let pending_changes_id = pending_changes_id(&pending_changes)?;
            pattern.append(&mut pending_changes.entries);
            let stitch_runs = stitch_checks::run_blocking_checks(
                &root,
                &pattern,
                previous_revision.clone(),
                "before-record",
                &thread,
                None,
            )?;
            record_revision(
                &root,
                RevisionRequest {
                    thread: &thread,
                    expected_previous_revision: previous_revision.clone(),
                    parents: previous_revision.into_iter().collect(),
                    pattern,
                    pending_changes_id,
                    message: &message,
                    operation: "evolve",
                    piece_id: Some(piece_id),
                    stitch_runs: stitch_runs.clone(),
                    resolution_provenance: Vec::new(),
                },
            )?;
            if let Some(revision) = revision_for_thread(&root, &thread)? {
                stitch_checks::run_advisory_checks_for_revision(&root, &revision, "after-record");
            }
            Ok(())
        }
        _ => Err(format!("unknown piece action '{action}'")),
    }
}

fn piece_seams(
    root: &Path,
    revision: &str,
) -> Result<(Vec<serde_json::Value>, Vec<String>), String> {
    let mut operations = Vec::new();
    let mut run_ids = BTreeSet::new();
    for entry in fs::read_dir(seams_path(root)).map_err(display)? {
        let entry = entry.map_err(display)?;
        if !entry.file_type().map_err(display)?.is_file() {
            continue;
        }
        let operation = read_seam_event(&entry.path())?;
        if operation["revision"].as_str() == Some(revision) {
            if let Some(ids) = operation["stitch_run_ids"].as_array() {
                run_ids.extend(
                    ids.iter()
                        .filter_map(|value| value.as_str().map(str::to_owned)),
                );
            }
            operations.push(operation);
        }
    }
    operations.sort_by(|a, b| a["operation"].as_str().cmp(&b["operation"].as_str()));
    Ok((operations, run_ids.into_iter().collect()))
}

fn piece_diff_files(
    root: &Path,
    before: &Pattern,
    after: &Pattern,
) -> Result<Vec<DiffFile>, String> {
    let paths: BTreeSet<_> = before.keys().chain(after.keys()).cloned().collect();
    let mut files = Vec::new();
    for path in paths {
        let old = before.get(&path);
        let new = after.get(&path);
        if old == new {
            continue;
        }
        let old_bytes = old
            .map(|entry| get_swatch(root, &entry.file_id))
            .transpose()?;
        let new_bytes = new
            .map(|entry| get_swatch(root, &entry.file_id))
            .transpose()?;
        let old_text = old_bytes
            .as_deref()
            .and_then(|bytes| String::from_utf8(bytes.to_vec()).ok());
        let new_text = new_bytes
            .as_deref()
            .and_then(|bytes| String::from_utf8(bytes.to_vec()).ok());
        files.push(DiffFile {
            change: if old.is_none() {
                "added"
            } else if new.is_none() {
                "deleted"
            } else {
                "modified"
            }
            .into(),
            old_path: None,
            swatch_similarity: None,
            binary: (old.is_some() && old_text.is_none()) || (new.is_some() && new_text.is_none()),
            old: old_text,
            new: new_text,
            old_swatch_id: old.map(|entry| entry.file_id.clone()),
            new_swatch_id: new.map(|entry| entry.file_id.clone()),
            old_mode: old.map(entry_mode),
            new_mode: new.map(entry_mode),
            path,
        });
    }
    Ok(detect_exact_renames(files, before, after, true))
}

fn validate_piece_id(piece_id: &str) -> Result<(), String> {
    if piece_id.len() != 64 || !piece_id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("invalid change ID: {piece_id}"));
    }
    Ok(())
}

fn piece_revisions(root: &Path, piece_id: &str) -> Result<Vec<Revision>, String> {
    let target = piece_id.to_ascii_lowercase();
    let mut pending = Vec::new();
    for entry in fs::read_dir(root.join("threads")).map_err(display)? {
        let entry = entry.map_err(display)?;
        if !entry.file_type().map_err(display)?.is_file() {
            continue;
        }
        let revision_pointer = fs::read_to_string(entry.path()).map_err(display)?;
        let revision_pointer = revision_pointer.trim();
        if !revision_pointer.is_empty() {
            pending.push(revision_pointer.to_owned());
        }
    }
    // Operation history keeps revisions inspectable even after a thread rewinds
    // away from them, and therefore acts as a durable recovery root.
    for entry in fs::read_dir(seams_path(root)).map_err(display)? {
        let entry = entry.map_err(display)?;
        if !entry.file_type().map_err(display)?.is_file() {
            continue;
        }
        let operation = read_seam_event(&entry.path())?;
        if operation
            .get("piece_id")
            .or_else(|| operation.get("change_id"))
            .and_then(serde_json::Value::as_str)
            == Some(target.as_str())
        {
            if let Some(revision) = operation["revision"].as_str() {
                pending.push(revision.to_owned());
            }
        }
    }
    let mut visited = BTreeSet::new();
    let mut revisions = Vec::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id.clone()) {
            continue;
        }
        let revision: Revision =
            serde_json::from_slice(&get_swatch(root, &id)?).map_err(display)?;
        pending.extend(revision.parents.iter().cloned());
        if revision.piece_id == target {
            revisions.push(revision);
        }
    }
    revisions.sort_by(|a, b| (a.timestamp, &a.id).cmp(&(b.timestamp, &b.id)));
    Ok(revisions)
}

fn weave_resolution_draft_command(cwd: &Path, args: &[String]) -> Result<(), String> {
    let action = args
        .first()
        .map(String::as_str)
        .ok_or("weave draft requires create, list, show, resolve, apply, or discard")?;
    match action {
        "create" => create_weave_resolution_draft(cwd, &args[1..]),
        "list" => list_weave_resolution_drafts(cwd, &args[1..]),
        "show" => show_weave_resolution_draft(cwd, &args[1..]),
        "resolve" => resolve_weave_resolution_draft(cwd, &args[1..]),
        "apply" => apply_weave_resolution_draft(cwd, &args[1..]),
        "discard" => discard_weave_resolution_draft(cwd, &args[1..]),
        _ => Err("weave draft requires create, list, show, resolve, apply, or discard".into()),
    }
}

fn weave_drafts_root(root: &Path) -> PathBuf {
    root.join("weave-drafts")
}

fn ensure_weave_drafts_dir(root: &Path, create: bool) -> Result<PathBuf, String> {
    let directory = weave_drafts_root(root);
    match fs::symlink_metadata(&directory) {
        Ok(metadata) if metadata.file_type().is_dir() => Ok(directory),
        Ok(_) => Err("weave draft storage is not a regular directory".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && create => {
            fs::create_dir(&directory).map_err(display)?;
            Ok(directory)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(directory),
        Err(error) => Err(display(error)),
    }
}

fn validate_weave_draft_id(id: &str) -> Result<(), String> {
    if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("invalid weave draft ID '{id}'"));
    }
    Ok(())
}

fn read_weave_resolution_draft(root: &Path, id: &str) -> Result<WeaveResolutionDraft, String> {
    validate_weave_draft_id(id)?;
    let path = ensure_weave_drafts_dir(root, false)?.join(format!("{id}.json"));
    let metadata = fs::symlink_metadata(&path)
        .map_err(|error| format!("cannot read weave draft '{id}': {}", display(error)))?;
    if !metadata.file_type().is_file() {
        return Err(format!("weave draft '{id}' is not a regular file"));
    }
    if metadata.len() > MAX_WEAVE_DRAFT_BYTES as u64 {
        return Err(format!(
            "weave draft '{id}' exceeds the {} MiB limit",
            MAX_WEAVE_DRAFT_BYTES / 1024 / 1024
        ));
    }
    let draft: WeaveResolutionDraft = serde_json::from_slice(&fs::read(path).map_err(display)?)
        .map_err(|error| format!("invalid weave draft '{id}': {error}"))?;
    validate_weave_resolution_draft(&draft)?;
    if draft.schema_version != 1 || draft.id != id {
        return Err(format!(
            "weave draft '{id}' has invalid version or identity"
        ));
    }
    Ok(draft)
}

fn validate_weave_resolution_draft(draft: &WeaveResolutionDraft) -> Result<(), String> {
    validate_weave_draft_id(&draft.id)?;
    if draft.schema_version != 1 || draft.conflicts.is_empty() {
        return Err(format!(
            "weave draft '{}' has invalid schema or no conflicts",
            draft.id
        ));
    }
    validate_thread_name(&draft.source_thread)?;
    validate_thread_name(&draft.target_thread)?;
    if draft.source_thread == draft.target_thread
        || draft.thread_revision.len() != 64
        || !draft
            .thread_revision
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || draft
            .workloom_revision
            .as_ref()
            .is_some_and(|id| id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        || draft
            .base_revision
            .as_ref()
            .is_some_and(|id| id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err(format!(
            "weave draft '{}' has invalid revision metadata",
            draft.id
        ));
    }
    let mut previous_path: Option<&str> = None;
    let mut paths = BTreeSet::new();
    for conflict in &draft.conflicts {
        validate_repo_path(&conflict.path)?;
        if previous_path.is_some_and(|previous| previous >= conflict.path.as_str())
            || !paths.insert(conflict.path.as_str())
        {
            return Err(format!(
                "weave draft '{}' has unordered conflicts",
                draft.id
            ));
        }
        previous_path = Some(&conflict.path);
        let mut hunk_ids = BTreeSet::new();
        if conflict
            .hunk_ids
            .iter()
            .any(|hunk| hunk.is_empty() || hunk.contains(':') || !hunk_ids.insert(hunk.as_str()))
        {
            return Err(format!("weave draft '{}' has an invalid hunk ID", draft.id));
        }
    }
    for (path, choice) in &draft.path_resolutions {
        if !paths.contains(path.as_str())
            || !matches!(choice.as_str(), "base" | "workloom" | "thread")
        {
            return Err(format!(
                "weave draft '{}' has an invalid path resolution",
                draft.id
            ));
        }
        if draft.hunk_resolutions.contains_key(path) {
            return Err(format!(
                "weave draft '{}' resolves '{path}' by path and hunk",
                draft.id
            ));
        }
    }
    let mut total_text_bytes = 0usize;
    for (path, choices) in &draft.hunk_resolutions {
        let conflict = draft
            .conflicts
            .iter()
            .find(|conflict| conflict.path == *path)
            .ok_or_else(|| format!("weave draft '{}' resolves a non-conflicting path", draft.id))?;
        if choices.keys().any(|id| !conflict.hunk_ids.contains(id)) {
            return Err(format!(
                "weave draft '{}' has an unknown hunk resolution",
                draft.id
            ));
        }
        for choice in choices.values() {
            if !matches!(choice.as_str(), "base" | "workloom" | "thread")
                && !choice.starts_with("text:")
            {
                return Err(format!(
                    "weave draft '{}' has an invalid hunk choice",
                    draft.id
                ));
            }
            if choice
                .strip_prefix("text:")
                .is_some_and(|text| text.len() > MAX_WEAVE_DRAFT_TEXT_BYTES)
            {
                return Err(format!(
                    "weave draft '{}' contains replacement text over the 1 MiB limit",
                    draft.id
                ));
            }
            if let Some(text) = choice.strip_prefix("text:") {
                total_text_bytes = total_text_bytes.saturating_add(text.len());
                if total_text_bytes > MAX_WEAVE_DRAFT_TOTAL_TEXT_BYTES {
                    return Err(format!(
                        "weave draft '{}' exceeds the 4 MiB aggregate replacement text limit",
                        draft.id
                    ));
                }
            }
        }
    }
    Ok(())
}

fn write_weave_resolution_draft(root: &Path, draft: &WeaveResolutionDraft) -> Result<(), String> {
    validate_weave_resolution_draft(draft)?;
    let bytes = serde_json::to_vec(draft).map_err(display)?;
    if bytes.len() > MAX_WEAVE_DRAFT_BYTES {
        return Err("weave resolution draft exceeds the 8 MiB limit".into());
    }
    let directory = ensure_weave_drafts_dir(root, true)?;
    atomic_write(&directory.join(format!("{}.json", draft.id)), &bytes)
}

fn weave_resolution_snapshot(
    root: &Path,
    source_thread: &str,
    target_thread: &str,
) -> Result<WeaveResolutionSnapshot, String> {
    validate_thread_name(source_thread)?;
    validate_thread_name(target_thread)?;
    if source_thread == target_thread {
        return Err("cannot weave a thread into itself".into());
    }
    ensure_clean_loom(root)?;
    let workloom_revision = revision_for_thread(root, target_thread)?;
    let thread_revision = revision_for_thread(root, source_thread)?
        .ok_or_else(|| format!("thread '{source_thread}' has no revision to weave"))?;
    let workloom_pattern = workloom_revision
        .as_deref()
        .map(|id| pattern_for_revision(root, id))
        .transpose()?
        .unwrap_or_default();
    let thread_pattern = pattern_for_revision(root, &thread_revision)?;
    let base_revision = workloom_revision
        .as_deref()
        .map(|id| weave_base(root, id, &thread_revision))
        .transpose()?
        .flatten();
    let base_pattern = base_revision
        .as_deref()
        .map(|id| pattern_for_revision(root, id))
        .transpose()?
        .unwrap_or_default();
    let mut no_batch = None;
    let (_, conflicts, _) = weave_patterns(
        root,
        &base_pattern,
        &workloom_pattern,
        &thread_pattern,
        false,
        &BTreeMap::new(),
        &mut no_batch,
    )?;
    let mut draft_conflicts = Vec::with_capacity(conflicts.len());
    for path in conflicts {
        let hunk_ids = text_conflict_hunks(
            root,
            base_pattern.get(&path),
            workloom_pattern.get(&path),
            thread_pattern.get(&path),
        )?
        .unwrap_or_default()
        .into_iter()
        .map(|hunk| hunk.id)
        .collect();
        draft_conflicts.push(WeaveResolutionDraftConflict { path, hunk_ids });
    }
    Ok(WeaveResolutionSnapshot {
        base_revision,
        workloom_revision,
        thread_revision,
        conflicts: draft_conflicts,
    })
}

fn weave_drafts_lock(root: &Path) -> Result<ThreadLock, String> {
    acquire_file_lock(&root.join("locks").join("weave-drafts.lock"))
}

fn weave_draft_summary(root: &Path, draft: &WeaveResolutionDraft) -> serde_json::Value {
    let current_source = revision_for_thread(root, &draft.source_thread)
        .ok()
        .flatten();
    let current_target = revision_for_thread(root, &draft.target_thread)
        .ok()
        .flatten();
    let active = active_thread(root).ok();
    let mut remaining = Vec::new();
    for conflict in &draft.conflicts {
        if draft.path_resolutions.contains_key(&conflict.path) {
            continue;
        }
        let selected = draft.hunk_resolutions.get(&conflict.path);
        if conflict.hunk_ids.is_empty() {
            remaining.push(serde_json::json!({"path":conflict.path,"remaining_hunks":[]}));
        } else {
            let missing: Vec<_> = conflict
                .hunk_ids
                .iter()
                .filter(|id| !selected.is_some_and(|choices| choices.contains_key(*id)))
                .cloned()
                .collect();
            if !missing.is_empty() {
                remaining.push(serde_json::json!({"path":conflict.path,"remaining_hunks":missing}));
            }
        }
    }
    serde_json::json!({
        "schema_version": draft.schema_version,
        "id": draft.id,
        "source_thread": draft.source_thread,
        "target_thread": draft.target_thread,
        "base_revision": draft.base_revision,
        "workloom_revision": draft.workloom_revision,
        "thread_revision": draft.thread_revision,
        "conflicts": draft.conflicts,
        "path_resolution_count": draft.path_resolutions.len(),
        "hunk_resolution_count": draft.hunk_resolutions.values().map(BTreeMap::len).sum::<usize>(),
        "remaining": remaining,
        "ready": remaining.is_empty(),
        "stale": current_source.as_deref() != Some(draft.thread_revision.as_str())
            || current_target != draft.workloom_revision
            || active.as_deref() != Some(draft.target_thread.as_str()),
        "created_at": draft.created_at,
        "updated_at": draft.updated_at
    })
}

fn weave_draft_choice_summary(choice: &str) -> serde_json::Value {
    if let Some(text) = choice.strip_prefix("text:") {
        serde_json::json!({"kind":"text","content_id":swatch_id("file", text.as_bytes())})
    } else {
        serde_json::json!({"kind":"side","side":choice})
    }
}

fn print_weave_draft(draft: &WeaveResolutionDraft, root: &Path, json: bool) -> Result<(), String> {
    let mut summary = weave_draft_summary(root, draft);
    if json {
        let paths: Vec<_> = draft
            .path_resolutions
            .iter()
            .map(|(path, choice)| {
                serde_json::json!({"path":path,"choice":weave_draft_choice_summary(choice)})
            })
            .collect();
        let hunks: Vec<_> = draft
            .hunk_resolutions
            .iter()
            .flat_map(|(path, choices)| {
                choices.iter().map(move |(hunk_id, choice)| {
                    serde_json::json!({"path":path,"hunk_id":hunk_id,"choice":weave_draft_choice_summary(choice)})
                })
            })
            .collect();
        summary["path_resolutions"] = serde_json::json!(paths);
        summary["hunk_resolutions"] = serde_json::json!(hunks);
        println!("{}", serde_json::to_string(&summary).map_err(display)?);
    } else {
        println!(
            "Weave draft {} for {} -> {} ({} conflicts, {} path and {} hunk decisions, {} unresolved)",
            draft.id,
            draft.source_thread,
            draft.target_thread,
            draft.conflicts.len(),
            draft.path_resolutions.len(),
            draft.hunk_resolutions.values().map(BTreeMap::len).sum::<usize>(),
            summary["remaining"].as_array().map(Vec::len).unwrap_or(0)
        );
        if summary["stale"] == true {
            println!("This draft is stale; preview and create a new draft before applying it");
        }
    }
    Ok(())
}

fn create_weave_resolution_draft(cwd: &Path, args: &[String]) -> Result<(), String> {
    let mut source = None;
    let mut json = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--from-thread" => {
                if source.is_some() {
                    return Err("weave draft create accepts --from-thread only once".into());
                }
                source = Some(
                    args.get(index + 1)
                        .filter(|value| !value.starts_with('-'))
                        .ok_or("weave draft create --from-thread requires a thread name")?
                        .clone(),
                );
                index += 2;
            }
            "--json" => {
                json = true;
                index += 1;
            }
            option => return Err(format!("unsupported weave draft create option '{option}'")),
        }
    }
    let source = source.ok_or("weave draft create requires --from-thread <name>")?;
    let root = repo(cwd)?;
    recover_repo(&root)?;
    let _draft_lock = weave_drafts_lock(&root)?;
    let _workloom_lock = acquire_workloom_lock(&root)?;
    let target = active_thread(&root)?;
    let _thread_locks = acquire_thread_locks(&root, &[&source, &target])?;
    let snapshot = weave_resolution_snapshot(&root, &source, &target)?;
    if snapshot.conflicts.is_empty() {
        return Err("weave draft cannot be created because the preview has no conflicts".into());
    }
    let draft_dir = weave_drafts_root(&root);
    let count = if draft_dir.is_dir() {
        fs::read_dir(&draft_dir)
            .map_err(display)?
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "json")
            })
            .count()
    } else {
        0
    };
    if count >= MAX_WEAVE_DRAFTS {
        return Err(format!("weave draft limit of {MAX_WEAVE_DRAFTS} reached"));
    }
    let nonce = temporary_file_nonce();
    let id = swatch_id(
        "weave-resolution-draft",
        format!("{nonce}:{source}:{target}").as_bytes(),
    );
    let now = unix_time()?;
    let draft = WeaveResolutionDraft {
        schema_version: 1,
        id,
        source_thread: source,
        target_thread: target,
        base_revision: snapshot.base_revision,
        workloom_revision: snapshot.workloom_revision,
        thread_revision: snapshot.thread_revision,
        conflicts: snapshot.conflicts,
        path_resolutions: BTreeMap::new(),
        hunk_resolutions: BTreeMap::new(),
        created_at: now,
        updated_at: now,
    };
    write_weave_resolution_draft(&root, &draft)?;
    print_weave_draft(&draft, &root, json)
}

fn list_weave_resolution_drafts(cwd: &Path, args: &[String]) -> Result<(), String> {
    let json = match args {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => return Err("weave draft list accepts only --json".into()),
    };
    let root = repo(cwd)?;
    recover_repo(&root)?;
    let _draft_lock = weave_drafts_lock(&root)?;
    let directory = ensure_weave_drafts_dir(&root, false)?;
    let mut drafts = Vec::new();
    if directory.is_dir() {
        for entry in fs::read_dir(&directory).map_err(display)? {
            let entry = entry.map_err(display)?;
            if entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                let id = entry
                    .path()
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .ok_or("invalid weave draft filename")?
                    .to_owned();
                let draft = read_weave_resolution_draft(&root, &id)?;
                drafts.push(weave_draft_summary(&root, &draft));
            }
        }
    }
    drafts.sort_by(|left, right| left["id"].as_str().cmp(&right["id"].as_str()));
    if json {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"drafts":drafts})
        );
    } else if drafts.is_empty() {
        println!("No weave resolution drafts");
    } else {
        for draft in drafts {
            println!(
                "{} {} -> {}{}",
                draft["id"].as_str().unwrap_or(""),
                draft["source_thread"].as_str().unwrap_or(""),
                draft["target_thread"].as_str().unwrap_or(""),
                if draft["stale"] == true {
                    " [stale]"
                } else {
                    ""
                }
            );
        }
    }
    Ok(())
}

fn show_weave_resolution_draft(cwd: &Path, args: &[String]) -> Result<(), String> {
    let id = args.first().ok_or("weave draft show requires a draft ID")?;
    let json = match &args[1..] {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => return Err("weave draft show accepts only <draft-id> [--json]".into()),
    };
    let root = repo(cwd)?;
    recover_repo(&root)?;
    let _draft_lock = weave_drafts_lock(&root)?;
    let draft = read_weave_resolution_draft(&root, id)?;
    print_weave_draft(&draft, &root, json)
}

fn parse_weave_draft_choices(args: &[String]) -> Result<WeaveDraftChoices, String> {
    let mut paths = BTreeMap::new();
    let mut hunks = BTreeMap::<String, BTreeMap<String, String>>::new();
    let mut json = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--resolve" => {
                let value = args
                    .get(index + 1)
                    .ok_or("weave draft resolve --resolve requires <path>=base|workloom|thread")?;
                let (path, choice) = value
                    .split_once('=')
                    .ok_or("weave draft --resolve requires <path>=base|workloom|thread")?;
                validate_repo_path(path)?;
                if !matches!(choice, "base" | "workloom" | "thread") {
                    return Err(format!("unsupported path resolution '{choice}'"));
                }
                if paths.insert(path.to_owned(), choice.to_owned()).is_some() {
                    return Err(format!("duplicate path resolution for '{path}'"));
                }
                index += 2;
            }
            "--resolve-hunk" => {
                let value = args.get(index + 1).ok_or(
                    "weave draft resolve --resolve-hunk requires <path>=<hunk-id>:side|text:<replacement>",
                )?;
                let (path, resolution) = value.split_once('=').ok_or(
                    "weave draft --resolve-hunk requires <path>=<hunk-id>:side|text:<replacement>",
                )?;
                let (hunk_id, choice) = resolution.split_once(':').ok_or(
                    "weave draft --resolve-hunk requires <path>=<hunk-id>:side|text:<replacement>",
                )?;
                validate_repo_path(path)?;
                if hunk_id.is_empty() {
                    return Err("weave draft hunk ID cannot be empty".into());
                }
                if !matches!(choice, "base" | "workloom" | "thread") && !choice.starts_with("text:")
                {
                    return Err(format!("unsupported hunk resolution '{choice}'"));
                }
                if choice
                    .strip_prefix("text:")
                    .is_some_and(|text| text.len() > MAX_WEAVE_DRAFT_TEXT_BYTES)
                {
                    return Err("weave draft replacement text exceeds the 1 MiB limit".into());
                }
                if hunks
                    .entry(path.to_owned())
                    .or_default()
                    .insert(hunk_id.to_owned(), choice.to_owned())
                    .is_some()
                {
                    return Err(format!("duplicate hunk resolution for '{path}:{hunk_id}'"));
                }
                index += 2;
            }
            "--json" => {
                json = true;
                index += 1;
            }
            option => return Err(format!("unsupported weave draft resolve option '{option}'")),
        }
    }
    if paths.is_empty() && hunks.is_empty() {
        return Err("weave draft resolve requires at least one --resolve or --resolve-hunk".into());
    }
    Ok(WeaveDraftChoices { paths, hunks, json })
}

fn ensure_weave_draft_current(root: &Path, draft: &WeaveResolutionDraft) -> Result<(), String> {
    if active_thread(root)? != draft.target_thread {
        return Err(format!(
            "weave draft '{}' targets thread '{}'; activate that thread before continuing",
            draft.id, draft.target_thread
        ));
    }
    let snapshot = weave_resolution_snapshot(root, &draft.source_thread, &draft.target_thread)?;
    if snapshot.thread_revision != draft.thread_revision
        || snapshot.workloom_revision != draft.workloom_revision
        || snapshot.base_revision != draft.base_revision
        || snapshot.conflicts != draft.conflicts
    {
        return Err(format!(
            "weave draft '{}' is stale because its inputs or conflicts changed; preview and create a new draft",
            draft.id
        ));
    }
    Ok(())
}

fn resolve_weave_resolution_draft(cwd: &Path, args: &[String]) -> Result<(), String> {
    let id = args
        .first()
        .ok_or("weave draft resolve requires a draft ID")?;
    let choices = parse_weave_draft_choices(&args[1..])?;
    let root = repo(cwd)?;
    recover_repo(&root)?;
    let _draft_lock = weave_drafts_lock(&root)?;
    let _workloom_lock = acquire_workloom_lock(&root)?;
    let mut draft = read_weave_resolution_draft(&root, id)?;
    let _thread_locks = acquire_thread_locks(&root, &[&draft.source_thread, &draft.target_thread])?;
    ensure_weave_draft_current(&root, &draft)?;
    for (path, choice) in choices.paths {
        if !draft.conflicts.iter().any(|conflict| conflict.path == path) {
            return Err(format!("'{path}' is not a conflict in draft '{id}'"));
        }
        draft.hunk_resolutions.remove(&path);
        draft.path_resolutions.insert(path, choice);
    }
    for (path, choices) in choices.hunks {
        let conflict = draft
            .conflicts
            .iter()
            .find(|conflict| conflict.path == path)
            .ok_or_else(|| format!("'{path}' is not a conflict in draft '{id}'"))?;
        for hunk_id in choices.keys() {
            if !conflict.hunk_ids.contains(hunk_id) {
                return Err(format!("unknown or stale hunk '{hunk_id}' for '{path}'"));
            }
        }
        draft.path_resolutions.remove(&path);
        draft
            .hunk_resolutions
            .entry(path)
            .or_default()
            .extend(choices);
    }
    draft.updated_at = unix_time()?;
    write_weave_resolution_draft(&root, &draft)?;
    print_weave_draft(&draft, &root, choices.json)
}

fn apply_weave_resolution_draft(cwd: &Path, args: &[String]) -> Result<(), String> {
    let id = args
        .first()
        .ok_or("weave draft apply requires a draft ID")?;
    if args.len() != 1 {
        return Err("weave draft apply accepts only a draft ID".into());
    }
    let root = repo(cwd)?;
    recover_repo(&root)?;
    let _draft_lock = weave_drafts_lock(&root)?;
    let command_args = {
        let _workloom_lock = acquire_workloom_lock(&root)?;
        let draft = read_weave_resolution_draft(&root, id)?;
        let _thread_locks =
            acquire_thread_locks(&root, &[&draft.source_thread, &draft.target_thread])?;
        ensure_weave_draft_current(&root, &draft)?;
        let summary = weave_draft_summary(&root, &draft);
        let remaining = summary["remaining"].as_array().cloned().unwrap_or_default();
        if !remaining.is_empty() {
            return Err(format!(
                "weave draft '{id}' still has unresolved conflicts: {}",
                remaining
                    .iter()
                    .filter_map(|item| item["path"].as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let mut command_args = vec![
            "--from-thread".to_owned(),
            draft.source_thread.clone(),
            "--expected-from-revision".to_owned(),
            draft.thread_revision.clone(),
            "--expected-target-revision".to_owned(),
            draft
                .workloom_revision
                .clone()
                .unwrap_or_else(|| "empty".into()),
        ];
        for (path, choice) in &draft.path_resolutions {
            command_args.push("--resolve".into());
            command_args.push(format!("{path}={choice}"));
        }
        for (path, choices) in &draft.hunk_resolutions {
            for (hunk_id, choice) in choices {
                command_args.push("--resolve-hunk".into());
                command_args.push(format!("{path}={hunk_id}:{choice}"));
            }
        }
        command_args
    };
    weave_command_inner(cwd, &command_args, true, None)?;
    let path = weave_drafts_root(&root).join(format!("{id}.json"));
    fs::remove_file(&path).map_err(display)?;
    sync_directory(&weave_drafts_root(&root))?;
    Ok(())
}

fn discard_weave_resolution_draft(cwd: &Path, args: &[String]) -> Result<(), String> {
    let id = args
        .first()
        .ok_or("weave draft discard requires a draft ID")?;
    let json = match &args[1..] {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => return Err("weave draft discard accepts only <draft-id> [--json]".into()),
    };
    let root = repo(cwd)?;
    recover_repo(&root)?;
    let _draft_lock = weave_drafts_lock(&root)?;
    let path =
        weave_drafts_root(&root).join(format!("{}.json", validate_weave_draft_id(id).map(|_| id)?));
    read_weave_resolution_draft(&root, id)?;
    fs::remove_file(&path).map_err(display)?;
    sync_directory(&weave_drafts_root(&root))?;
    if json {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"discarded":true,"draft_id":id})
        );
    } else {
        println!("Discarded weave draft {id}");
    }
    Ok(())
}

fn weave_command(cwd: &Path, args: &[String]) -> Result<(), String> {
    weave_command_inner(cwd, args, true, None)
}

fn weave_command_inner(
    cwd: &Path,
    args: &[String],
    recover_first: bool,
    expected_candidate: Option<&str>,
) -> Result<(), String> {
    if args.first().is_some_and(|arg| arg == "draft") {
        return weave_resolution_draft_command(cwd, &args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "workflow") {
        return stitch_checks::weave_workflow_command(cwd, &args[1..]);
    }
    let preview = args.first().is_some_and(|arg| arg == "preview");
    let args = if preview { &args[1..] } else { args };
    let source = args
        .windows(2)
        .find(|pair| pair[0] == "--from-thread")
        .map(|pair| pair[1].as_str())
        .ok_or("weave requires --from-thread <name>")?;
    validate_thread_name(source)?;
    let root = repo(cwd)?;
    if recover_first {
        recover_repo(&root)?;
    }
    let _workloom_lock = if recover_first {
        Some(acquire_workloom_lock(&root)?)
    } else {
        None
    };
    let target = active_thread(&root)?;
    if source == target {
        return Err("cannot weave a thread into itself".into());
    }
    let workloom_side = revision_for_thread(&root, &target)?;
    let expected_target_count = args
        .iter()
        .filter(|argument| argument.as_str() == "--expected-target-revision")
        .count();
    if expected_target_count > 1 {
        return Err("--expected-target-revision may be supplied only once".into());
    }
    if expected_target_count == 1 {
        let expected = option_value(args, "--expected-target-revision")
            .filter(|value| !value.starts_with("--"))
            .ok_or("--expected-target-revision requires <revision-id|empty>")?;
        let expected = (expected != "empty").then_some(expected);
        if expected != workloom_side.as_deref() {
            return Err(format!(
                "target thread '{target}' changed before the weave: expected {}, found {}",
                expected.unwrap_or("<empty>"),
                workloom_side.as_deref().unwrap_or("<empty>")
            ));
        }
    }
    ensure_clean_loom(&root)?;
    let thread_side = revision_for_thread(&root, source)?;
    let thread_side =
        thread_side.ok_or_else(|| format!("thread '{source}' has no revision to weave"))?;
    if option_value(args, "--expected-from-revision")
        .is_some_and(|expected| expected != thread_side)
    {
        return Err(format!(
            "source thread '{source}' advanced before the weave; expected {}",
            option_value(args, "--expected-from-revision").unwrap_or_default()
        ));
    }
    if workloom_side.as_deref() == Some(&thread_side) {
        println!("Already up to date");
        return Ok(());
    }
    let workloom_pattern = workloom_side
        .as_deref()
        .map(|id| pattern_for_revision(&root, id))
        .transpose()?
        .unwrap_or_default();
    let thread_pattern = pattern_for_revision(&root, &thread_side)?;
    let base_id = workloom_side
        .as_deref()
        .map(|id| weave_base(&root, id, &thread_side))
        .transpose()?
        .flatten();
    let base_pattern = base_id
        .as_deref()
        .map(|id| pattern_for_revision(&root, id))
        .transpose()?
        .unwrap_or_default();
    let mut weave_swatch_batch = (!preview).then(|| SwatchStoreBatch::new(&root));
    let (mut woven, conflicts, text_weaves) = weave_patterns(
        &root,
        &base_pattern,
        &workloom_pattern,
        &thread_pattern,
        !preview,
        &BTreeMap::new(),
        &mut weave_swatch_batch,
    )?;
    let mut text_conflicts = BTreeMap::new();
    for path in &conflicts {
        if let Some(hunks) = text_conflict_hunks(
            &root,
            base_pattern.get(path),
            workloom_pattern.get(path),
            thread_pattern.get(path),
        )? {
            text_conflicts.insert(path.clone(), hunks);
        }
    }
    if preview {
        let conflict_details: Vec<_> = conflicts
            .iter()
            .map(|path| {
                serde_json::json!({
                    "path": path,
                    "base": base_pattern.get(path),
                    "workloom": workloom_pattern.get(path),
                    "thread": thread_pattern.get(path),
                    "text_hunks": text_conflicts.get(path),
                })
            })
            .collect();
        if args.iter().any(|arg| arg == "--json") {
            println!(
                "{}",
                serde_json::json!({
                    "schema_version": 1,
                    "source_thread": source,
                    "target_thread": target,
                    "base_revision": base_id,
                    "workloom_revision": workloom_side,
                    "thread_revision": thread_side,
                    "conflicts": conflict_details,
                    "text_weaves": text_weaves,
                    "ready": conflicts.is_empty(),
                })
            );
        } else if conflicts.is_empty() {
            println!("Weave preview is ready: thread {source} can be woven into {target}");
            if !text_weaves.is_empty() {
                println!(
                    "  non-overlapping text edits auto-weave in: {}",
                    text_weaves.join(", ")
                );
            }
        } else {
            println!("Weave preview found conflicts:");
            for path in conflicts {
                println!("  {path}");
            }
            if !text_weaves.is_empty() {
                println!(
                    "  non-overlapping text edits auto-weave in: {}",
                    text_weaves.join(", ")
                );
            }
            println!("Resolve text hunks with --resolve-hunk <path>=<hunk-id>:base|workloom|thread|text:<replacement> and pass both --expected-from-revision <thread_revision> and --expected-target-revision <workloom_revision> from this preview; choose a whole path with --resolve <path>=base|workloom|thread");
        }
        return Ok(());
    }
    let hunk_arguments: Vec<_> = option_values(args, "--resolve-hunk").collect();
    let path_resolution_arguments: Vec<_> = option_values(args, "--resolve").collect();
    let has_resolution = !hunk_arguments.is_empty() || !path_resolution_arguments.is_empty();
    if has_resolution && option_value(args, "--expected-from-revision").is_none() {
        return Err(
            "conflict resolution requires --expected-from-revision from the weave preview".into(),
        );
    }
    if has_resolution && option_value(args, "--expected-target-revision").is_none() {
        return Err(
            "conflict resolution requires --expected-target-revision from the weave preview".into(),
        );
    }
    if conflicts.is_empty()
        && (option_values(args, "--resolve").next().is_some() || !hunk_arguments.is_empty())
    {
        return Err("a weave resolution was supplied but the preview has no conflicts".into());
    }
    let mut hunk_choices: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut pending_hunk_text = BTreeMap::new();
    let mut resolution_provenance = Vec::new();
    for value in hunk_arguments {
        let (path, resolution) = value.split_once('=').ok_or(
            "--resolve-hunk requires <path>=<hunk-id>:base|workloom|thread|text:<replacement>",
        )?;
        let (hunk_id, choice) = resolution.split_once(':').ok_or(
            "--resolve-hunk requires <path>=<hunk-id>:base|workloom|thread|text:<replacement>",
        )?;
        validate_repo_path(path)?;
        if !conflicts.iter().any(|conflict| conflict == path) {
            return Err(format!("'{path}' is not a conflicting path"));
        }
        let hunks = text_conflicts.get(path).ok_or_else(|| {
            format!("'{path}' has no resolvable text hunks; use --resolve for the whole path")
        })?;
        if !hunks.iter().any(|hunk| hunk.id == hunk_id) {
            return Err(format!("unknown or stale hunk '{hunk_id}' for '{path}'"));
        }
        if !matches!(choice, "base" | "workloom" | "thread") && !choice.starts_with("text:") {
            return Err(format!(
                "unsupported hunk resolution '{choice}'; choose base, workloom, thread, or text:<replacement>"
            ));
        }
        if hunk_choices
            .entry(path.to_owned())
            .or_default()
            .insert(hunk_id.to_owned(), choice.to_owned())
            .is_some()
        {
            return Err(format!(
                "hunk '{hunk_id}' for '{path}' has more than one resolution"
            ));
        }
    }
    if !conflicts.is_empty() {
        let mut choices = BTreeMap::new();
        for value in path_resolution_arguments {
            let (path, choice) = value
                .split_once('=')
                .ok_or("--resolve requires <path>=base|workloom|thread")?;
            validate_repo_path(path)?;
            if !conflicts.iter().any(|conflict| conflict == path) {
                return Err(format!("'{path}' is not a conflicting path"));
            }
            if !matches!(choice, "base" | "workloom" | "thread") {
                return Err(format!(
                    "unsupported resolution '{choice}' for '{path}'; choose base, workloom, or thread"
                ));
            }
            if choices.insert(path.to_owned(), choice).is_some() {
                return Err(format!("'{path}' has more than one resolution"));
            }
        }
        for (path, selected_hunks) in &hunk_choices {
            if choices.contains_key(path) {
                return Err(format!(
                    "'{path}' cannot use both hunk and whole-path resolutions"
                ));
            }
            let unresolved_hunks: Vec<_> = text_conflicts[path]
                .iter()
                .filter(|hunk| !selected_hunks.contains_key(&hunk.id))
                .map(|hunk| hunk.id.clone())
                .collect();
            if !unresolved_hunks.is_empty() {
                return Err(format!(
                    "text conflict in '{path}' still has unresolved hunks: {}",
                    unresolved_hunks.join(", ")
                ));
            }
            let base = base_pattern
                .get(path)
                .ok_or("text conflict has no base entry")?;
            let workloom = workloom_pattern
                .get(path)
                .ok_or("text conflict has no Workloom entry")?;
            let thread = thread_pattern
                .get(path)
                .ok_or("text conflict has no thread entry")?;
            let bytes =
                weave_text_with_hunk_choices(&root, base, workloom, thread, selected_hunks)?
                    .ok_or_else(|| {
                        format!("could not apply hunk resolutions for '{path}'; preview again")
                    })?;
            let result_content_id = swatch_id("file", &bytes);
            let entry = Entry {
                file_id: result_content_id.clone(),
                kind: "file".into(),
                executable: base.executable,
            };
            for (hunk_id, choice) in selected_hunks {
                let hunk = text_conflicts[path]
                    .iter()
                    .find(|hunk| hunk.id == *hunk_id)
                    .ok_or_else(|| {
                        format!("resolved hunk '{hunk_id}' disappeared; preview again")
                    })?;
                let replacement = if let Some(replacement) = choice.strip_prefix("text:") {
                    replacement
                } else {
                    match choice.as_str() {
                        "base" => &hunk.base,
                        "workloom" => &hunk.workloom,
                        "thread" => &hunk.thread,
                        _ => return Err(format!("unsupported hunk resolution '{choice}'")),
                    }
                };
                let selected_content_id = swatch_id("file", replacement.as_bytes());
                let supplied_content_id = choice
                    .starts_with("text:")
                    .then(|| selected_content_id.clone());
                let sources = WeaveResolutionSources {
                    base_revision: base_id.as_deref(),
                    workloom_revision: workloom_side.as_deref(),
                    thread_revision: &thread_side,
                    base: Some(base),
                    workloom: Some(workloom),
                    thread: Some(thread),
                };
                resolution_provenance.push(weave_resolution_evidence(
                    path,
                    &sources,
                    WeaveResolutionChoice {
                        scope: "hunk".into(),
                        hunk_id: Some(hunk_id.clone()),
                        resolution: if choice.starts_with("text:") {
                            "text".into()
                        } else {
                            choice.clone()
                        },
                        selected_content_id: Some(selected_content_id),
                        result_content_id: Some(result_content_id.clone()),
                        supplied_content_id,
                    },
                ));
            }
            pending_hunk_text.insert(path.clone(), bytes);
            woven.insert(path.clone(), entry);
        }
        let unresolved: Vec<_> = conflicts
            .iter()
            .filter(|path| !choices.contains_key(*path) && !hunk_choices.contains_key(*path))
            .cloned()
            .collect();
        if !unresolved.is_empty() {
            return Err(format!(
                "weave has conflicts in: {} (preview with 'patchwork weave preview --from-thread {source} --json'; resolve each text hunk with --resolve-hunk or each remaining path with --resolve; neither thread was changed)",
                unresolved.join(", ")
            ));
        }
        for (path, choice) in choices {
            let selected = match choice {
                "base" => base_pattern.get(&path),
                "workloom" => workloom_pattern.get(&path),
                "thread" => thread_pattern.get(&path),
                _ => unreachable!("resolution choices validated above"),
            };
            let selected_content_id = selected.map(|entry| entry.file_id.clone());
            let sources = WeaveResolutionSources {
                base_revision: base_id.as_deref(),
                workloom_revision: workloom_side.as_deref(),
                thread_revision: &thread_side,
                base: base_pattern.get(&path),
                workloom: workloom_pattern.get(&path),
                thread: thread_pattern.get(&path),
            };
            resolution_provenance.push(weave_resolution_evidence(
                &path,
                &sources,
                WeaveResolutionChoice {
                    scope: "path".into(),
                    hunk_id: None,
                    resolution: choice.into(),
                    selected_content_id: selected_content_id.clone(),
                    result_content_id: selected_content_id,
                    supplied_content_id: None,
                },
            ));
            woven.remove(&path);
            if let Some(entry) = selected {
                woven.insert(path, entry.clone());
            }
        }
    }
    for (path, bytes) in pending_hunk_text {
        let file_id = weave_swatch_batch
            .as_mut()
            .ok_or("weave output swatch batch is missing")?
            .put("file", &bytes)?;
        if let Some(entry) = woven.get_mut(&path) {
            entry.file_id = file_id;
        }
    }
    if let Some(weave_swatch_batch) = weave_swatch_batch {
        weave_swatch_batch.finish()?;
    }
    if let Some(expected) = expected_candidate {
        if pattern_swatch_id(&woven)? != expected {
            return Err("CI/CD trial promotion produced a different weave candidate".into());
        }
    }
    let stitch_runs = stitch_checks::run_blocking_checks(
        &root,
        &woven,
        workloom_side.clone(),
        "before-weave",
        &target,
        Some(&thread_side),
    )?;
    let mut parents = Vec::new();
    if let Some(workloom_parent) = workloom_side.as_ref() {
        parents.push(workloom_parent.clone());
    }
    parents.push(thread_side.clone());
    let message = format!("Weave thread {source} into {target}");
    let thread_locks = acquire_thread_locks(&root, &[source, &target])?;
    if revision_for_thread(&root, source)?.as_deref() != Some(thread_side.as_str()) {
        return Err(format!(
            "source thread '{source}' advanced while the weave was being prepared"
        ));
    }
    if revision_for_thread(&root, &target)? != workloom_side {
        return Err(format!(
            "target thread '{target}' advanced while the weave was being prepared"
        ));
    }
    record_revision_with_locks(
        &root,
        RevisionRequest {
            thread: &target,
            expected_previous_revision: workloom_side.clone(),
            parents,
            pattern: woven,
            pending_changes_id: pending_changes_id(&PendingChanges::default())?,
            message: &message,
            operation: "weave",
            piece_id: None,
            stitch_runs,
            resolution_provenance,
        },
        thread_locks,
    )?;
    if let Some(revision) = revision_for_thread(&root, &target)? {
        let pattern = pattern_for_revision(&root, &revision)?;
        stitch_checks::run_advisory_checks(&root, &pattern, &revision, "after-weave");
    }
    Ok(())
}

fn move_command(cwd: &Path, args: &[String], operation: &str) -> Result<(), String> {
    let target = args
        .windows(2)
        .find(|pair| pair[0] == "--to")
        .map(|pair| pair[1].as_str())
        .ok_or_else(|| format!("{operation} requires --to <revision-id>"))?;
    let root = repo(cwd)?;
    recover_repo(&root)?;
    let _workloom_lock = acquire_workloom_lock(&root)?;
    let thread = active_thread(&root)?;
    let _thread_lock = acquire_thread_lock(&root, &thread)?;
    ensure_clean_loom(&root)?;
    let source = revision_for_thread(&root, &thread)?;
    let expected_option_count = args
        .iter()
        .filter(|argument| argument.as_str() == "--expect-current-revision")
        .count();
    if expected_option_count > 1 {
        return Err("--expect-current-revision may be supplied only once".into());
    }
    if expected_option_count == 1 {
        let expected = option_value(args, "--expect-current-revision")
            .filter(|value| !value.starts_with("--"))
            .ok_or("--expect-current-revision requires <revision-id|empty>")?;
        let expected = if expected == "empty" {
            None
        } else {
            Some(expected)
        };
        if expected != source.as_deref() {
            return Err(format!(
                "thread revision changed: expected {}, found {}",
                expected.unwrap_or("<empty>"),
                source.as_deref().unwrap_or("<empty>")
            ));
        }
    }
    if loom_revision(&root)? != source {
        return Err(format!(
            "thread '{thread}' advanced beyond this Workloom's current revision; run 'patchwork loom sync' first"
        ));
    }
    let target_pattern = pattern_for_revision(&root, target)?;
    if source.as_deref() == Some(target) {
        if args.iter().any(|argument| argument == "--json") {
            println!(
                "{}",
                serde_json::json!({
                    "schema_version": 2,
                    "seam_kind": operation,
                    "thread": thread,
                    "source_revision": source,
                    "target_revision": target,
                    "displaced_revision": serde_json::Value::Null,
                    "seam_id": serde_json::Value::Null,
                    "recovery_handle": serde_json::Value::Null,
                    "no_op": true,
                })
            );
        } else {
            println!("Thread {thread} is already at {target}");
        }
        return Ok(());
    }
    let allowed = match operation {
        "rewind" => source
            .as_deref()
            .map(|source| is_ancestor(&root, target, source))
            .transpose()?
            .unwrap_or(false),
        "advance" => match source.as_deref() {
            Some(source) => is_ancestor(&root, source, target)?,
            None => true,
        },
        _ => return Err(format!("unsupported thread move '{operation}'")),
    };
    if !allowed {
        return Err(match operation {
            "rewind" => "rewind target must be an ancestor of the active thread revision".into(),
            _ => "advance target must descend from the active thread revision".into(),
        });
    }
    let mut stitch_runs = stitch_checks::run_blocking_checks(
        &root,
        &target_pattern,
        source.clone(),
        "before-thread-move",
        &thread,
        Some(target),
    )?;
    stitch_runs.extend(protected_threads::run_required_workflows(
        &root,
        &thread,
        &target_pattern,
        source.clone(),
    )?);
    let pending = PendingMove {
        thread: thread.clone(),
        source,
        target: Some(target.into()),
        seam_kind: operation.into(),
        timestamp: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(display)?
            .as_secs(),
        undo_of_seam_id: None,
        stitch_runs,
    };
    atomic_write_with_io_fault(
        &root.join("pending-move.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
        "thread-move-intent",
    )?;
    crashpoint("move-intent");
    let operation_id = complete_pending_move(&root, &pending)?;
    if args.iter().any(|argument| argument == "--json") {
        println!(
            "{}",
            serde_json::json!({
                "schema_version": 2,
                "seam_kind": operation,
                "thread": thread,
                "source_revision": pending.source,
                "target_revision": pending.target,
                "displaced_revision": pending.source,
                "seam_id": operation_id,
                "recovery_handle": {
                    "seam_id": operation_id,
                    "command": ["seam", "undo", operation_id],
                },
                "no_op": false,
            })
        );
    } else {
        println!(
            "{} thread {thread} to {target}",
            operation.replace('-', " ")
        );
    }
    Ok(())
}

fn complete_pending_move(root: &Path, pending: &PendingMove) -> Result<String, String> {
    let current = revision_for_thread(root, &pending.thread)?;
    if current != pending.source && current != pending.target {
        return Err(format!(
            "recovery stopped: thread '{}' is at an unexpected revision",
            pending.thread
        ));
    }
    let source_pattern = pending
        .source
        .as_deref()
        .map(|id| pattern_for_revision(root, id))
        .transpose()?
        .unwrap_or_default();
    let target_pattern = pending
        .target
        .as_deref()
        .map(|id| pattern_for_revision(root, id))
        .transpose()?
        .unwrap_or_default();
    apply_pattern(root, &source_pattern, &target_pattern)?;
    if current != pending.target {
        atomic_write_with_io_fault(
            &root.join("threads").join(&pending.thread),
            pending.target.as_deref().unwrap_or_default().as_bytes(),
            "thread-move-pointer",
        )?;
    }
    if active_thread(root).ok().as_deref() == Some(&pending.thread) {
        write_loom_revision(root, pending.target.clone())?;
    }
    if let Some(target_revision) = pending.target.as_deref() {
        stitch_checks::bind_runs_to_revision(root, &pending.stitch_runs, target_revision)?;
    }
    crashpoint("move-revision");
    let mut event = serde_json::json!({
        "schema_version": 1,
        "operation": pending.seam_kind,
        "thread": pending.thread,
        "source_revision": pending.source,
        "target_revision": pending.target,
        "timestamp": pending.timestamp,
        "undo_of": pending.undo_of_seam_id,
        "stitch_run_ids": pending.stitch_runs,
    });
    add_workloom_identity(root, &mut event)?;
    let seam_id = write_seam_event_with_io_fault(root, &event, "thread-move-seam")?;
    crashpoint("move-record");
    let journal = root.join("pending-move.json");
    if journal.exists() {
        fs::remove_file(journal).map_err(display)?;
    }
    crashpoint("move-cleanup");
    Ok(seam_id)
}

fn is_ancestor(root: &Path, candidate: &str, descendant: &str) -> Result<bool, String> {
    Ok(ancestor_distances(root, descendant)?.contains_key(candidate))
}

fn rename_json_field(value: &mut serde_json::Value, from: &str, to: &str) {
    if let Some(object) = value.as_object_mut() {
        if let Some(value) = object.remove(from) {
            object.entry(to.to_owned()).or_insert(value);
        }
    }
}

fn canonicalize_seam_json(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                canonicalize_seam_json(item);
            }
        }
        serde_json::Value::Object(_) => {
            for (from, to) in [
                ("operation_id", "seam_id"),
                ("operation", "seam_kind"),
                ("undo_of", "undo_of_seam_id"),
                ("source_operation", "source_seam_kind"),
                ("inverse_operation", "inverse_seam"),
                ("operations", "seams"),
                ("source_checkpoint", "source_loom_mark"),
                ("target_checkpoint", "target_loom_mark"),
                ("change_id", "piece_id"),
                ("parent_change_ids", "parent_piece_ids"),
            ] {
                rename_json_field(value, from, to);
            }
            if let Some(object) = value.as_object_mut() {
                if let Some(command) = object
                    .get_mut("command")
                    .and_then(serde_json::Value::as_array_mut)
                {
                    if command.first().and_then(serde_json::Value::as_str) == Some("operation") {
                        command[0] = serde_json::json!("seam");
                    }
                }
                if object.contains_key("schema_version") {
                    object.insert("schema_version".into(), serde_json::json!(2));
                }
                for child in object.values_mut() {
                    canonicalize_seam_json(child);
                }
            }
        }
        _ => {}
    }
}

fn seam_command(cwd: &Path, args: &[String], legacy_output: bool) -> Result<(), String> {
    let root = repo(cwd)?;
    recover_repo(&root)?;
    match args.first().map(String::as_str) {
        Some("undo") => {
            let id = args.get(1).ok_or(if legacy_output {
                "operation undo requires an operation ID"
            } else {
                "seam undo requires a seam ID"
            })?;
            if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(if legacy_output {
                    format!("invalid operation ID: {id}")
                } else {
                    format!("invalid seam ID: {id}")
                });
            }
            let operation_path = seams_path(&root).join(format!("{id}.json"));
            let operation = read_seam_event(&operation_path)?;
            let kind = operation["operation"].as_str().unwrap_or_default();
            let _lifecycle_lock = if matches!(kind, "loom-archive" | "loom-restore") {
                Some(acquire_thread_lock(&root, "workloom-lifecycle")?)
            } else {
                None
            };
            let _workloom_lock = acquire_workloom_lock(&root)?;
            let flags = &args[2..];
            if flags.len() > 2
                || flags
                    .iter()
                    .any(|argument| !matches!(argument.as_str(), "--json" | "--preview"))
                || flags.iter().collect::<BTreeSet<_>>().len() != flags.len()
            {
                return Err(
                    "seam undo accepts a seam ID and optional --preview and --json flags".into(),
                );
            }
            return undo_seam_with_options(
                &root,
                id,
                flags.iter().any(|argument| argument == "--json"),
                flags.iter().any(|argument| argument == "--preview"),
                legacy_output,
            )
            .map_err(|error| {
                if legacy_output {
                    error
                } else {
                    error
                        .replace("operations", "seams")
                        .replace("operation", "seam")
                }
            });
        }
        Some("history") => {}
        _ => return Err(if legacy_output {
            "operation supports 'history [--json]' and 'undo <operation-id> [--preview] [--json]'"
        } else {
            "seam supports 'history [--json]' and 'undo <seam-id> [--preview] [--json]'"
        }
        .into()),
    }
    let mut operations = Vec::new();
    for item in fs::read_dir(seams_path(&root)).map_err(display)? {
        let item = item.map_err(display)?;
        if !item.file_type().map_err(display)?.is_file() {
            continue;
        }
        let mut operation = read_seam_event(&item.path())?;
        if operation.get("timestamp").is_none() {
            if let Some(revision_id) = operation.get("revision").and_then(|v| v.as_str()) {
                if let Ok(revision_bytes) = get_swatch(&root, revision_id) {
                    if let Ok(revision) = serde_json::from_slice::<Revision>(&revision_bytes) {
                        operation["timestamp"] = serde_json::json!(revision.timestamp);
                    }
                }
            }
        }
        operation[if legacy_output {
            "operation_id"
        } else {
            "seam_id"
        }] = serde_json::json!(item
            .path()
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default());
        operations.push(operation);
    }
    let id_field = if legacy_output {
        "operation_id"
    } else {
        "seam_id"
    };
    let kind_field = if legacy_output {
        "operation"
    } else {
        "seam_kind"
    };
    if !legacy_output {
        for seam in &mut operations {
            rename_json_field(seam, "operation", "seam_kind");
            rename_json_field(seam, "undo_of", "undo_of_seam_id");
        }
    }
    operations.sort_by(|a, b| {
        a["timestamp"]
            .as_u64()
            .cmp(&b["timestamp"].as_u64())
            .then_with(|| a[id_field].as_str().cmp(&b[id_field].as_str()))
    });
    if args.iter().any(|arg| arg == "--json") {
        let (schema_version, collection) = if legacy_output {
            (1, "operations")
        } else {
            (2, "seams")
        };
        let mut response = serde_json::json!({"schema_version":schema_version});
        response[collection] = serde_json::Value::Array(operations);
        println!("{}", response);
    } else if operations.is_empty() {
        println!(
            "{}",
            if legacy_output {
                "No recorded operations"
            } else {
                "No recorded seams"
            }
        );
    } else {
        for operation in operations {
            println!(
                "{} {} {} -> {}",
                operation[id_field].as_str().unwrap_or(""),
                operation[kind_field].as_str().unwrap_or(if legacy_output {
                    "operation"
                } else {
                    "seam"
                }),
                operation["source_revision"]
                    .as_str()
                    .or_else(|| operation["source_loom_mark"].as_str())
                    .or_else(|| operation["source_checkpoint"].as_str())
                    .or_else(|| operation["revision"].as_str())
                    .unwrap_or("<empty>"),
                operation["target_revision"]
                    .as_str()
                    .or_else(|| operation["target_loom_mark"].as_str())
                    .or_else(|| operation["target_checkpoint"].as_str())
                    .or_else(|| operation["loom_mark"].as_str())
                    .or_else(|| operation["loom_mark"].as_str())
                    .or_else(|| operation["revision"].as_str())
                    .unwrap_or("")
            );
        }
    }
    Ok(())
}

fn seam_ids(root: &Path) -> Result<BTreeSet<String>, String> {
    fs::read_dir(seams_path(root))
        .map_err(display)?
        .map(|item| {
            let item = item.map_err(display)?;
            if !item.file_type().map_err(display)?.is_file() {
                return Ok(None);
            }
            Ok(item
                .path()
                .file_stem()
                .and_then(|name| name.to_str())
                .map(str::to_owned))
        })
        .filter_map(|item| match item {
            Ok(Some(id)) => Some(Ok(id)),
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        })
        .collect()
}

fn print_seam_undo_json(
    root: &Path,
    operation_id: &str,
    prior_operation_ids: &BTreeSet<String>,
    legacy_output: bool,
) -> Result<(), String> {
    let mut inverse = None;
    for item in fs::read_dir(seams_path(root)).map_err(display)? {
        let item = item.map_err(display)?;
        if !item.file_type().map_err(display)?.is_file() {
            continue;
        }
        let path = item.path();
        let inverse_id = path
            .file_stem()
            .and_then(|name| name.to_str())
            .ok_or("invalid operation filename")?
            .to_owned();
        if prior_operation_ids.contains(&inverse_id) {
            continue;
        }
        let event = read_seam_event(&path)?;
        if event["undo_of"].as_str() == Some(operation_id) {
            if inverse.is_some() {
                return Err(format!(
                    "operation {operation_id} produced multiple inverse events"
                ));
            }
            inverse = Some((inverse_id, event));
        }
    }
    let (inverse_id, inverse_event) = inverse
        .ok_or_else(|| format!("undo of operation {operation_id} completed without an event"))?;
    let inverse_kind = inverse_event["operation"].as_str().unwrap_or_default();
    let recovery_handle = if matches!(
        inverse_kind,
        "undo"
            | "rewind"
            | "advance"
            | "thread-activate"
            | "loom_mark-restore"
            | "undo-loom_mark-restore"
            | "loom-mark-restore"
            | "undo-loom-mark-restore"
            | "loom-archive"
            | "loom-restore"
    ) {
        serde_json::json!({
            "operation_id": inverse_id,
            "command": [
                if legacy_output { "operation" } else { "seam" },
                "undo",
                inverse_id
            ],
        })
    } else {
        serde_json::Value::Null
    };
    let mut response = serde_json::json!({
        "schema_version": 1,
        "operation": "undo",
        "undo_of": operation_id,
        "operation_id": inverse_id,
        "inverse_operation": inverse_event,
        "recovery_handle": recovery_handle,
        "no_op": false,
    });
    if !legacy_output {
        canonicalize_seam_json(&mut response);
    }
    println!("{}", response);
    Ok(())
}

#[cfg(test)]
fn undo_seam(root: &Path, id: &str, json: bool) -> Result<(), String> {
    undo_seam_with_options(root, id, json, false, true)
}

fn preview_seam_undo(
    root: &Path,
    id: &str,
    operation: &serde_json::Value,
    kind: &str,
) -> Result<serde_json::Value, String> {
    let already_undone = || -> Result<bool, String> {
        for item in fs::read_dir(seams_path(root)).map_err(display)? {
            let item = item.map_err(display)?;
            if !item.file_type().map_err(display)?.is_file() {
                continue;
            }
            let event = read_seam_event(&item.path())?;
            if event["undo_of"].as_str() == Some(id) {
                return Ok(true);
            }
        }
        Ok(false)
    };
    if already_undone()? {
        return Err(format!("operation {id} has already been undone"));
    }

    let mut preview = serde_json::json!({
        "schema_version": 1,
        "operation": "undo-preview",
        "operation_id": id,
        "source_operation": kind,
        "ready": true,
        "affected_paths": [],
        "filesystem_changes": [],
        "pending_changes_replaced": [],
        "recovery_handle": {"command": ["seam", "undo", id, "--json"]},
    });

    match kind {
        "record" | "evolve" | "weave" | "rewind" | "advance" | "undo" => {
            let thread = operation["thread"]
                .as_str()
                .ok_or("operation record has no thread")?;
            if active_thread(root)? != thread {
                return Err(format!(
                    "activate thread '{thread}' before undoing this operation"
                ));
            }
            let _thread_lock = acquire_thread_lock(root, thread)?;
            ensure_clean_loom(root)?;
            let current = revision_for_thread(root, thread)?;
            let (source, target) = match kind {
                "record" | "evolve" | "weave" => {
                    let revision = operation["revision"]
                        .as_str()
                        .ok_or("revision operation has no revision ID")?;
                    if current.as_deref() != Some(revision) {
                        return Err(
                            "operation is stale: its revision is not the active thread revision"
                                .into(),
                        );
                    }
                    (
                        Some(revision.to_owned()),
                        revision_parents(root, revision)?.into_iter().next(),
                    )
                }
                _ => {
                    let source = operation["target_revision"].as_str().map(str::to_owned);
                    let target = operation["source_revision"].as_str().map(str::to_owned);
                    if current != source {
                        return Err(
                            "operation is stale: its target is not the active thread revision"
                                .into(),
                        );
                    }
                    (source, target)
                }
            };
            if let Some(target) = target.as_deref() {
                pattern_for_revision(root, target)?;
            }
            let source_pattern = source
                .as_deref()
                .map(|revision| pattern_for_revision(root, revision))
                .transpose()?
                .unwrap_or_default();
            let target_pattern = target
                .as_deref()
                .map(|revision| pattern_for_revision(root, revision))
                .transpose()?
                .unwrap_or_default();
            preview["thread"] = serde_json::json!(thread);
            preview["source_revision"] = serde_json::json!(source);
            preview["target_revision"] = serde_json::json!(target);
            preview["thread_pointer_changes"] = serde_json::json!(source != target);
            preview["filesystem_changes"] =
                serde_json::json!(describe_pattern_changes(&source_pattern, &target_pattern));
        }
        "include" | "exclude" => {
            if operation["workloom_id"].as_str()
                != read_workloom_context(root)?
                    .map(|record| record.id)
                    .as_deref()
            {
                return Err(
                    "activate the Workloom that changed these pending paths before undoing the seam"
                        .into(),
                );
            }
            let previous: Vec<PendingPathState> =
                serde_json::from_value(operation.get("previous_path_states").cloned().ok_or(
                    "pending-path seam predates path-state recovery and cannot be undone",
                )?)
                .map_err(display)?;
            let target: Vec<PendingPathState> =
                serde_json::from_value(operation.get("target_path_states").cloned().ok_or(
                    "pending-path seam predates path-state recovery and cannot be undone",
                )?)
                .map_err(display)?;
            if previous.is_empty() || previous.len() != target.len() {
                return Err("pending-path seam has incomplete recovery data".into());
            }
            let paths = target
                .iter()
                .map(|state| state.path.clone())
                .collect::<Vec<_>>();
            if pending_path_states(&read_pending_changes(root)?, &paths) != target {
                return Err(
                    "operation is stale: pending paths have changed since the operation".into(),
                );
            }
            preview["affected_paths"] = serde_json::json!(paths);
            preview["pending_changes_replaced"] = serde_json::json!(paths);
            preview["pending_paths_restored"] = serde_json::json!(paths.len());
        }
        "thread-activate" => {
            let source = operation["source_thread"]
                .as_str()
                .ok_or("thread activation operation has no source thread")?;
            let target = operation["target_thread"]
                .as_str()
                .ok_or("thread activation operation has no target thread")?;
            if active_thread(root)? != target {
                return Err("operation is stale: the active thread has changed".into());
            }
            if operation["workloom_id"].as_str()
                != read_workloom_context(root)?
                    .map(|record| record.id)
                    .as_deref()
            {
                return Err("activate the Workloom that performed this thread activation".into());
            }
            let _thread_locks = acquire_thread_locks(root, &[source, target])?;
            ensure_clean_loom(root)?;
            let expected_source = operation["source_revision"].as_str().map(str::to_owned);
            let expected_target = operation["target_revision"].as_str().map(str::to_owned);
            if revision_for_thread(root, source)? != expected_source
                || revision_for_thread(root, target)? != expected_target
            {
                return Err("operation is stale: one of its thread tips has changed".into());
            }
            let from_pattern = expected_target
                .as_deref()
                .map(|revision| pattern_for_revision(root, revision))
                .transpose()?
                .unwrap_or_default();
            let to_pattern = expected_source
                .as_deref()
                .map(|revision| pattern_for_revision(root, revision))
                .transpose()?
                .unwrap_or_default();
            preview["active_thread_transition"] = serde_json::json!({"from":target,"to":source});
            preview["filesystem_changes"] =
                serde_json::json!(describe_pattern_changes(&from_pattern, &to_pattern));
        }
        "thread-create" => {
            let thread = operation["thread"]
                .as_str()
                .ok_or("thread creation operation has no thread")?;
            validate_thread_name(thread)?;
            if operation["workloom_id"].as_str()
                != read_workloom_context(root)?
                    .map(|record| record.id)
                    .as_deref()
            {
                return Err("run this undo from the Workloom that created the thread".into());
            }
            let _lifecycle_lock = acquire_thread_lock(root, "workloom-lifecycle")?;
            let _thread_lock = acquire_thread_lock(root, thread)?;
            if revision_for_thread(root, thread)?
                != operation["revision"].as_str().map(str::to_owned)
            {
                return Err("operation is stale: the thread pointer changed after creation".into());
            }
            ensure_thread_has_no_references(root, thread, id)?;
            preview["thread_removed"] = serde_json::json!(thread);
        }
        "loom-mark-restore"
        | "undo-loom-mark-restore"
        | "loom_mark-restore"
        | "undo-loom_mark-restore" => {
            let thread = operation["thread"]
                .as_str()
                .ok_or("loom-mark restore operation has no thread")?;
            if active_thread(root)? != thread {
                return Err(format!(
                    "activate thread '{thread}' before undoing this operation"
                ));
            }
            let loom_mark = operation["source_loom_mark"]
                .as_str()
                .or_else(|| operation["source_checkpoint"].as_str())
                .ok_or("loom-mark restore operation has no recovery loom mark")?;
            let restore = loom_mark_restore_preview_value(root, loom_mark)?;
            preview["filesystem_changes"] = restore["changes"].clone();
            preview["pending_changes_replaced"] = restore["pending_changes_replaced"].clone();
            preview["loom_mark_restore"] = restore;
            preview["thread"] = serde_json::json!(thread);
        }
        "loom-sync" => {
            let thread = operation["target_thread"]
                .as_str()
                .ok_or("Workloom sync operation has no target thread")?;
            if active_thread(root)? != thread {
                return Err(format!(
                    "activate thread '{thread}' before undoing this Workloom sync"
                ));
            }
            if operation["workloom_id"].as_str()
                != read_workloom_context(root)?
                    .map(|record| record.id)
                    .as_deref()
            {
                return Err(
                    "activate the Workloom that performed this sync before undoing it".into(),
                );
            }
            let _thread_lock = acquire_thread_lock(root, thread)?;
            let recovery_loom_mark = operation["recovery_loom_mark"]
                .as_str()
                .or_else(|| operation["recovery_checkpoint"].as_str())
                .ok_or("Workloom sync operation has no recovery loom mark")?;
            let loom_mark = read_loom_mark(root, recovery_loom_mark)?;
            if loom_mark.thread != thread {
                return Err("Workloom sync recovery loom mark belongs to another thread".into());
            }
            let expected_revision = operation["target_revision"].as_str().map(str::to_owned);
            if loom_revision(root)? != expected_revision
                || revision_for_thread(root, thread)? != expected_revision
            {
                return Err(
                    "operation is stale: the Workloom has moved since synchronization".into(),
                );
            }
            let (pattern, pending) = capture_loom(root)?;
            if Some(pattern_swatch_id(&pattern)?.as_str())
                != operation["result_pattern_id"].as_str()
                || Some(pending_changes_id(&pending)?.as_str())
                    != operation["result_pending_changes_id"].as_str()
            {
                return Err("operation is stale: Workloom files or pending changes differ from the sync result".into());
            }
            let restore = loom_mark_restore_preview_value(root, recovery_loom_mark)?;
            preview["filesystem_changes"] = restore["changes"].clone();
            preview["pending_changes_replaced"] = restore["pending_changes_replaced"].clone();
            preview["loom_mark_restore"] = restore;
            preview["thread"] = serde_json::json!(thread);
        }
        "loom-mark-create" | "loom_mark-create" => {
            let thread = operation["thread"]
                .as_str()
                .ok_or("operation record has no thread")?;
            if active_thread(root)? != thread {
                return Err(format!(
                    "activate thread '{thread}' before undoing this operation"
                ));
            }
            let _thread_lock = acquire_thread_lock(root, thread)?;
            ensure_clean_loom(root)?;
            let loom_mark = operation["loom_mark"]
                .as_str()
                .or_else(|| operation["loom_mark"].as_str())
                .ok_or("loom-mark creation operation has no loom-mark ID")?;
            let saved = read_loom_mark(root, loom_mark)?;
            if saved.thread != thread {
                return Err(format!(
                    "activate thread '{}' before undoing its loom-mark creation",
                    saved.thread
                ));
            }
            for item in fs::read_dir(seams_path(root)).map_err(display)? {
                let item = item.map_err(display)?;
                if !item.file_type().map_err(display)?.is_file()
                    || item.path().file_stem().and_then(|name| name.to_str()) == Some(id)
                {
                    continue;
                }
                let event = read_seam_event(&item.path())?;
                if [
                    "loom_mark",
                    "source_loom_mark",
                    "target_loom_mark",
                    "recovery_loom_mark",
                    "loom_mark",
                    "source_checkpoint",
                    "target_checkpoint",
                    "recovery_checkpoint",
                ]
                .iter()
                .any(|field| event[*field].as_str() == Some(loom_mark))
                {
                    return Err(format!(
                        "loom mark {loom_mark} is referenced by another seam"
                    ));
                }
            }
            for item in fs::read_dir(root.join("worklooms")).map_err(display)? {
                let item = item.map_err(display)?;
                if item.file_type().map_err(display)?.is_file() {
                    let record: serde_json::Value =
                        serde_json::from_slice(&fs::read(item.path()).map_err(display)?)
                            .map_err(display)?;
                    if record["archive_loom_mark"]
                        .as_str()
                        .or_else(|| record["archive_checkpoint"].as_str())
                        == Some(loom_mark)
                    {
                        return Err(format!("loom mark {loom_mark} is retained by a Workloom"));
                    }
                }
            }
            for item in fs::read_dir(root.join("trial-looms")).map_err(display)? {
                let item = item.map_err(display)?;
                if item.file_type().map_err(display)?.is_file() {
                    let record: serde_json::Value =
                        serde_json::from_slice(&fs::read(item.path()).map_err(display)?)
                            .map_err(display)?;
                    if record["base_loom_mark"]
                        .as_str()
                        .or_else(|| record["base_checkpoint"].as_str())
                        == Some(loom_mark)
                        || record["discard_loom_mark"]
                            .as_str()
                            .or_else(|| record["discard_checkpoint"].as_str())
                            == Some(loom_mark)
                    {
                        return Err(format!("loom mark {loom_mark} is retained by a trial loom"));
                    }
                }
            }
            preview["loom_mark_removed"] = serde_json::json!(loom_mark);
            preview["swatches_retained"] = serde_json::json!(true);
        }
        "loom-archive" | "loom-restore" => {
            let name = operation["workloom"]
                .as_str()
                .ok_or("Workloom lifecycle operation has no Workloom name")?;
            let record = read_workloom_record(root, name)?;
            if operation["workloom_id"].as_str() != Some(record.id.as_str())
                || operation["path"].as_str() != Some(record.path.as_str())
                || record.last_workloom_lifecycle_seam_id.as_deref() != Some(id)
            {
                return Err("operation is stale: the Workloom lifecycle state has moved".into());
            }
            if record.pruned {
                return Err("operation is stale: the Workloom has been permanently pruned".into());
            }
            let archive_path = archive_path_for(&record)?;
            match kind {
                "loom-archive" => {
                    if !record.archived
                        || operation["archive_path"].as_str() != Some(archive_path.as_str())
                        || operation["loom_mark"]
                            .as_str()
                            .or_else(|| operation["loom_mark"].as_str())
                            != record.archive_loom_mark.as_deref()
                        || operation["timestamp"].as_u64() != record.archived_at
                    {
                        return Err("operation is stale: the Workloom archive state differs".into());
                    }
                    validate_workloom_directory(Path::new(&archive_path), &record.id)?;
                    let loom_mark = record
                        .archive_loom_mark
                        .as_deref()
                        .ok_or("archived Workloom has no recovery loom mark")?;
                    read_loom_mark(root, loom_mark)?;
                    preview["lifecycle_transition"] =
                        serde_json::json!({"from":"archived","to":"available"});
                    preview["workloom_path"] = serde_json::json!(record.path);
                    preview["archive_path"] = serde_json::json!(archive_path);
                    preview["loom_mark"] = serde_json::json!(loom_mark);
                }
                "loom-restore" => {
                    if record.archived
                        || operation["archive_path"].as_str().is_some()
                        || operation["loom_mark"]
                            .as_str()
                            .or_else(|| operation["loom_mark"].as_str())
                            != record.archive_loom_mark.as_deref()
                    {
                        return Err("operation is stale: the Workloom restore state differs".into());
                    }
                    validate_workloom_directory(Path::new(&record.path), &record.id)?;
                    let loom_mark = record
                        .archive_loom_mark
                        .as_deref()
                        .ok_or("restored Workloom has no recovery loom mark")?;
                    read_loom_mark(root, loom_mark)?;
                    preview["lifecycle_transition"] =
                        serde_json::json!({"from":"available","to":"archived"});
                    preview["workloom_path"] = serde_json::json!(record.path);
                    preview["archive_path"] = serde_json::json!(archive_path);
                    preview["loom_mark"] = serde_json::json!(loom_mark);
                }
                _ => unreachable!(),
            }
        }
        _ => {
            return Err(format!(
                "operation type '{kind}' cannot be previewed for undo yet"
            ))
        }
    }
    Ok(preview)
}

fn print_seam_undo_preview(preview: &serde_json::Value, legacy_output: bool) {
    println!(
        "Undo preview for {} {} ({}): ready",
        if legacy_output { "operation" } else { "seam" },
        preview[if legacy_output {
            "operation_id"
        } else {
            "seam_id"
        }]
        .as_str()
        .unwrap_or("<unknown>"),
        preview[if legacy_output {
            "source_operation"
        } else {
            "source_seam_kind"
        }]
        .as_str()
        .unwrap_or(if legacy_output { "operation" } else { "seam" })
    );
    for path in preview["affected_paths"].as_array().into_iter().flatten() {
        println!("  pending path: {path}");
    }
    if let Some(paths) = preview["filesystem_changes"].as_array() {
        for change in paths {
            println!(
                "  filesystem {} {}",
                change["change"].as_str().unwrap_or("change"),
                change["path"]
            );
        }
    }
    if let Some(paths) = preview["pending_changes_replaced"].as_array() {
        if !paths.is_empty() {
            println!(
                "  pending changes replaced: {}",
                paths
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    println!(
        "Apply with: seam undo {}",
        preview[if legacy_output {
            "operation_id"
        } else {
            "seam_id"
        }]
    );
}

fn undo_seam_with_options(
    root: &Path,
    id: &str,
    json: bool,
    preview: bool,
    legacy_output: bool,
) -> Result<(), String> {
    if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("invalid operation ID: {id}"));
    }
    let path = seams_path(root).join(format!("{id}.json"));
    let operation = read_seam_event(&path)?;
    let kind = operation["operation"]
        .as_str()
        .ok_or("operation record has no operation type")?;
    if (json || preview)
        && !matches!(
            kind,
            "record"
                | "evolve"
                | "weave"
                | "rewind"
                | "advance"
                | "undo"
                | "include"
                | "exclude"
                | "thread-activate"
                | "thread-create"
                | "loom-sync"
                | "loom-archive"
                | "loom-restore"
                | "loom_mark-create"
                | "loom_mark-restore"
                | "undo-loom_mark-restore"
                | "loom-mark-create"
                | "loom-mark-restore"
                | "undo-loom-mark-restore"
        )
    {
        return Err("seam undo does not support this seam kind yet".into());
    }
    if preview {
        let mut value = preview_seam_undo(root, id, &operation, kind)?;
        if !legacy_output {
            canonicalize_seam_json(&mut value);
        }
        if json {
            println!("{value}");
        } else {
            print_seam_undo_preview(&value, legacy_output);
        }
        return Ok(());
    }
    let prior_operation_ids = if json {
        seam_ids(root)?
    } else {
        BTreeSet::new()
    };
    if matches!(kind, "include" | "exclude") {
        undo_pending_path_seam(root, id, &operation, kind, json, legacy_output)?;
        return if json {
            print_seam_undo_json(root, id, &prior_operation_ids, legacy_output)
        } else {
            Ok(())
        };
    }
    if kind == "thread-create" {
        undo_thread_create_seam(root, id, &operation, json)?;
        return if json {
            print_seam_undo_json(root, id, &prior_operation_ids, legacy_output)
        } else {
            Ok(())
        };
    }
    if kind == "thread-activate" {
        let source = operation["source_thread"]
            .as_str()
            .ok_or("thread activation operation has no source thread")?;
        let target = operation["target_thread"]
            .as_str()
            .ok_or("thread activation operation has no target thread")?;
        if active_thread(root)? != target {
            return Err("operation is stale: the active thread has changed".into());
        }
        if operation["workloom_id"].as_str()
            != read_workloom_context(root)?
                .map(|record| record.id)
                .as_deref()
        {
            return Err("activate the Workloom that performed this thread activation".into());
        }
        if active_thread(root)? != target {
            return Err("operation is stale: the active thread has changed".into());
        }
        activate_thread_with_context(
            root,
            source,
            Some(operation["target_revision"].as_str().map(str::to_owned)),
            Some(operation["source_revision"].as_str().map(str::to_owned)),
            Some(id.to_owned()),
            false,
        )?;
        return if json {
            print_seam_undo_json(root, id, &prior_operation_ids, legacy_output)
        } else {
            Ok(())
        };
    }
    if kind == "loom-sync" {
        undo_loom_sync_seam(root, id, &operation, json, legacy_output)?;
        return if json {
            print_seam_undo_json(root, id, &prior_operation_ids, legacy_output)
        } else {
            Ok(())
        };
    }
    if matches!(kind, "loom-archive" | "loom-restore") {
        undo_workloom_lifecycle_seam(root, id, &operation, kind, json, legacy_output)?;
        return if json {
            print_seam_undo_json(root, id, &prior_operation_ids, legacy_output)
        } else {
            Ok(())
        };
    }
    if matches!(
        kind,
        "loom-mark-restore"
            | "undo-loom-mark-restore"
            | "loom_mark-restore"
            | "undo-loom_mark-restore"
    ) {
        let thread = operation["thread"]
            .as_str()
            .ok_or("loom-mark restore operation has no thread")?;
        if active_thread(root)? != thread {
            return Err(format!(
                "activate thread '{thread}' before undoing this operation"
            ));
        }
        let loom_mark = operation["source_loom_mark"]
            .as_str()
            .or_else(|| operation["source_checkpoint"].as_str())
            .ok_or("loom-mark restore operation has no recovery loom mark")?;
        restore_loom_mark(root, loom_mark, Some(id.into()), json)?;
        return if json {
            print_seam_undo_json(root, id, &prior_operation_ids, legacy_output)
        } else {
            Ok(())
        };
    }

    let thread = operation["thread"]
        .as_str()
        .ok_or("operation record has no thread")?;
    if active_thread(root)? != thread {
        return Err(format!(
            "activate thread '{thread}' before undoing this operation"
        ));
    }
    let _thread_lock = acquire_thread_lock(root, thread)?;
    ensure_clean_loom(root)?;
    let current = revision_for_thread(root, thread)?;
    if matches!(kind, "loom-mark-create" | "loom_mark-create") {
        let loom_mark = operation["loom_mark"]
            .as_str()
            .or_else(|| operation["loom_mark"].as_str())
            .ok_or("loom-mark creation operation has no loom-mark ID")?;
        undo_loom_mark_creation(root, loom_mark, thread, id, json)?;
        return if json {
            print_seam_undo_json(root, id, &prior_operation_ids, legacy_output)
        } else {
            Ok(())
        };
    }
    let (source, target) = match kind {
        "record" | "evolve" | "weave" => {
            let revision = operation["revision"]
                .as_str()
                .ok_or("revision operation has no revision ID")?;
            if current.as_deref() != Some(revision) {
                return Err(
                    "operation is stale: its revision is not the active thread revision".into(),
                );
            }
            let parent = revision_parents(root, revision)?.into_iter().next();
            (Some(revision.into()), parent)
        }
        "rewind" | "advance" | "undo" => {
            let source = operation["target_revision"].as_str().map(str::to_owned);
            let target = operation["source_revision"].as_str().map(str::to_owned);
            if current != source {
                return Err(
                    "operation is stale: its target is not the active thread revision".into(),
                );
            }
            (source, target)
        }
        _ => return Err(format!("seam kind '{kind}' cannot be undone yet")),
    };
    if let Some(target) = target.as_deref() {
        pattern_for_revision(root, target)?;
    }
    let pending = PendingMove {
        thread: thread.into(),
        source,
        target: target.clone(),
        seam_kind: "undo".into(),
        timestamp: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(display)?
            .as_secs(),
        undo_of_seam_id: Some(id.into()),
        stitch_runs: Vec::new(),
    };
    atomic_write(
        &root.join("pending-move.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
    )?;
    crashpoint("move-intent");
    let undo_operation_id = complete_pending_move(root, &pending)?;
    if json {
        let mut response = serde_json::json!({
            "schema_version": 1,
            "operation": "undo",
            "thread": thread,
            "source_revision": pending.source,
            "target_revision": pending.target,
            "displaced_revision": pending.source,
            "operation_id": undo_operation_id,
            "undo_of": id,
            "recovery_handle": {
                "operation_id": undo_operation_id,
                "command": ["operation", "undo", undo_operation_id],
            },
            "no_op": false,
        });
        if !legacy_output {
            canonicalize_seam_json(&mut response);
        }
        println!("{}", response);
    } else {
        println!(
            "Undid {} {id}; thread {thread} now points to {}",
            if legacy_output { "operation" } else { "seam" },
            target.as_deref().unwrap_or("<empty>")
        );
    }
    Ok(())
}

fn undo_workloom_lifecycle_seam(
    root: &Path,
    operation_id: &str,
    operation: &serde_json::Value,
    kind: &str,
    json: bool,
    legacy_output: bool,
) -> Result<(), String> {
    preview_seam_undo(root, operation_id, operation, kind)?;
    let name = operation["workloom"]
        .as_str()
        .ok_or("Workloom lifecycle operation has no Workloom name")?;
    let record = read_workloom_record(root, name)?;
    let archive_path = archive_path_for(&record)?;
    let (action, loom_mark) = match kind {
        "loom-archive" => ("restore", None),
        "loom-restore" => {
            let workloom_root = repo(Path::new(&record.path))?;
            let active_workloom = read_workloom_context(root)?.map(|context| context.id);
            let _instance_lock = if active_workloom.as_deref() == Some(record.id.as_str()) {
                None
            } else {
                Some(acquire_workloom_lock(&workloom_root)?)
            };
            let saved = create_loom_mark(
                &workloom_root,
                &format!("undo Workloom restore {}", record.id),
            )?;
            ("archive", Some(saved.id))
        }
        _ => return Err(format!("operation type '{kind}' cannot be undone yet")),
    };
    let pending = PendingWorkloomLifecycle {
        action: action.into(),
        record,
        archive_path,
        loom_mark,
        purge_path: None,
        expected_fingerprint: None,
        discard_unmarked: false,
        undo_of_seam_id: Some(operation_id.into()),
        timestamp: unix_time()?,
    };
    atomic_write(
        &root.join("pending-workloom-lifecycle.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
    )?;
    crashpoint("workloom-lifecycle-undo-intent");
    complete_pending_workloom_lifecycle(root, &pending)?;
    if !json {
        println!(
            "Undid Workloom lifecycle {} {operation_id}",
            if legacy_output { "operation" } else { "seam" }
        );
    }
    Ok(())
}

fn undo_loom_sync_seam(
    root: &Path,
    operation_id: &str,
    operation: &serde_json::Value,
    json: bool,
    legacy_output: bool,
) -> Result<(), String> {
    for item in fs::read_dir(seams_path(root)).map_err(display)? {
        let item = item.map_err(display)?;
        if !item.file_type().map_err(display)?.is_file() {
            continue;
        }
        let prior = read_seam_event(&item.path())?;
        if prior["undo_of"].as_str() == Some(operation_id) {
            return Err(format!("operation {operation_id} has already been undone"));
        }
    }
    let thread = operation["target_thread"]
        .as_str()
        .ok_or("Workloom sync operation has no target thread")?;
    if active_thread(root)? != thread {
        return Err(format!(
            "activate thread '{thread}' before undoing this Workloom sync"
        ));
    }
    let expected_workloom_id = operation["workloom_id"].as_str();
    let current_workloom_id = read_workloom_context(root)?.map(|record| record.id);
    if expected_workloom_id != current_workloom_id.as_deref() {
        return Err("activate the Workloom that performed this sync before undoing it".into());
    }
    let _thread_lock = acquire_thread_lock(root, thread)?;
    let recovery_loom_mark = operation["recovery_loom_mark"]
        .as_str()
        .or_else(|| operation["recovery_checkpoint"].as_str())
        .ok_or("Workloom sync operation has no recovery loom mark")?;
    let loom_mark = read_loom_mark(root, recovery_loom_mark)?;
    if loom_mark.thread != thread {
        return Err("Workloom sync recovery loom mark belongs to another thread".into());
    }
    let expected_revision = operation["target_revision"].as_str().map(str::to_owned);
    if loom_revision(root)? != expected_revision
        || revision_for_thread(root, thread)? != expected_revision
    {
        return Err("operation is stale: the Workloom has moved since synchronization".into());
    }
    let (current_pattern, current_pending) = capture_loom(root)?;
    let current_pattern_id = pattern_swatch_id(&current_pattern)?;
    let current_pending_id = pending_changes_id(&current_pending)?;
    if Some(current_pattern_id.as_str()) != operation["result_pattern_id"].as_str()
        || Some(current_pending_id.as_str()) != operation["result_pending_changes_id"].as_str()
    {
        return Err(
            "operation is stale: Workloom files or pending changes differ from the sync result"
                .into(),
        );
    }
    restore_loom_mark_with_workloom_revision(
        root,
        recovery_loom_mark,
        Some(operation_id.into()),
        Some(operation["source_revision"].as_str().map(str::to_owned)),
        json,
    )?;
    if !json {
        println!(
            "Undid Workloom sync {} {operation_id}",
            if legacy_output { "operation" } else { "seam" }
        );
    }
    Ok(())
}

fn undo_pending_path_seam(
    root: &Path,
    id: &str,
    operation: &serde_json::Value,
    seam_kind: &str,
    json: bool,
    legacy_output: bool,
) -> Result<(), String> {
    for item in fs::read_dir(seams_path(root)).map_err(display)? {
        let item = item.map_err(display)?;
        if !item.file_type().map_err(display)?.is_file() {
            continue;
        }
        let event = read_seam_event(&item.path())?;
        if event["undo_of"].as_str() == Some(id) {
            return Err(format!("operation {id} has already been undone"));
        }
    }
    let expected_workloom_id = operation["workloom_id"].as_str();
    let current_workloom_id = read_workloom_context(root)?.map(|record| record.id);
    if expected_workloom_id != current_workloom_id.as_deref() {
        return Err(
            "activate the Workloom that changed these pending paths before undoing the seam".into(),
        );
    }
    let previous: Vec<PendingPathState> = serde_json::from_value(
        operation
            .get("previous_path_states")
            .cloned()
            .ok_or("pending-path seam predates path-state recovery and cannot be undone")?,
    )
    .map_err(display)?;
    let target: Vec<PendingPathState> = serde_json::from_value(
        operation
            .get("target_path_states")
            .cloned()
            .ok_or("pending-path seam predates path-state recovery and cannot be undone")?,
    )
    .map_err(display)?;
    if previous.is_empty() || previous.len() != target.len() {
        return Err("pending-path seam has incomplete recovery data".into());
    }
    let current = read_pending_changes(root)?;
    let paths = target
        .iter()
        .map(|state| state.path.clone())
        .collect::<Vec<_>>();
    if pending_path_states(&current, &paths) != target {
        return Err("operation is stale: pending paths have changed since the operation".into());
    }
    let mut pending = PendingIncludeUndo {
        seam_id: id.into(),
        previous,
        target,
        timestamp: unix_time()?,
        event: serde_json::Value::Null,
    };
    pending.event = include_undo_seam_event(root, &pending, seam_kind)?;
    atomic_write(
        &root.join("pending-include-undo.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
    )?;
    crashpoint("include-undo-intent");
    complete_pending_include_undo(root, &pending)?;
    if !json {
        println!(
            "Undid {seam_kind} {} {id}; restored {} pending paths",
            if legacy_output { "operation" } else { "seam" },
            paths.len()
        );
    }
    Ok(())
}

fn undo_thread_create_seam(
    root: &Path,
    id: &str,
    operation: &serde_json::Value,
    json: bool,
) -> Result<(), String> {
    let thread = operation["thread"]
        .as_str()
        .ok_or("thread creation operation has no thread name")?;
    validate_thread_name(thread)?;
    let expected_workloom_id = operation["workloom_id"].as_str();
    let current_workloom_id = read_workloom_context(root)?.map(|record| record.id);
    if expected_workloom_id != current_workloom_id.as_deref() {
        return Err("run this undo from the Workloom that created the thread".into());
    }
    let _lifecycle_lock = acquire_thread_lock(root, "workloom-lifecycle")?;
    let _thread_lock = acquire_thread_lock(root, thread)?;
    for item in fs::read_dir(seams_path(root)).map_err(display)? {
        let item = item.map_err(display)?;
        if !item.file_type().map_err(display)?.is_file() {
            continue;
        }
        let operation_path = item.path();
        if operation_path.file_stem().and_then(|name| name.to_str()) == Some(id) {
            continue;
        }
        let event = read_seam_event(&operation_path)?;
        if event["undo_of"].as_str() == Some(id) {
            return Err(format!("operation {id} has already been undone"));
        }
    }
    let revision = operation["revision"].as_str().map(str::to_owned);
    if revision_for_thread(root, thread)? != revision {
        return Err("operation is stale: the thread pointer changed after creation".into());
    }
    ensure_thread_has_no_references(root, thread, id)?;
    let mut event = serde_json::json!({
        "schema_version": 1,
        "operation": "undo-thread-create",
        "undo_of": id,
        "thread": thread,
        "revision": revision,
        "timestamp": unix_time()?,
    });
    add_workloom_identity(root, &mut event)?;
    let pending = PendingThreadCreateUndo {
        seam_id: id.into(),
        thread: thread.into(),
        revision,
        timestamp: unix_time()?,
        event,
    };
    atomic_write(
        &root.join("pending-thread-create-undo.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
    )?;
    crashpoint("thread-create-undo-intent");
    complete_pending_thread_create_undo(root, &pending)?;
    if !json {
        println!("Undid creation of thread {thread}");
    }
    Ok(())
}

fn ensure_thread_has_no_references(
    root: &Path,
    thread: &str,
    creation_operation_id: &str,
) -> Result<(), String> {
    if active_thread(root)? == thread {
        return Err(format!("thread '{thread}' is active in this Workloom"));
    }
    for item in fs::read_dir(root.join("worklooms")).map_err(display)? {
        let item = item.map_err(display)?;
        if !item.file_type().map_err(display)?.is_file() {
            continue;
        }
        let record: WorkloomRecord =
            serde_json::from_slice(&fs::read(item.path()).map_err(display)?).map_err(display)?;
        if record.thread == thread {
            return Err(format!(
                "thread '{thread}' is still used by Workloom '{}'",
                record.name
            ));
        }
    }
    for trial_loom in read_trial_loom_records(root)? {
        if trial_loom.thread == thread || trial_loom.source_thread == thread {
            return Err(format!(
                "thread '{thread}' is still used by trial loom '{}'",
                trial_loom.name
            ));
        }
    }
    if let Ok(entries) = fs::read_dir(root.join("loom-marks")) {
        for item in entries {
            let item = item.map_err(display)?;
            if !item.file_type().map_err(display)?.is_file() {
                continue;
            }
            let id = item
                .path()
                .file_stem()
                .and_then(|name| name.to_str())
                .ok_or("invalid loom-mark filename")?
                .to_owned();
            if read_loom_mark(root, &id)?.thread == thread {
                return Err(format!(
                    "thread '{thread}' is still referenced by loom mark {id}"
                ));
            }
        }
    }
    for item in fs::read_dir(seams_path(root)).map_err(display)? {
        let item = item.map_err(display)?;
        if !item.file_type().map_err(display)?.is_file() {
            continue;
        }
        if item.path().file_stem().and_then(|name| name.to_str()) == Some(creation_operation_id) {
            continue;
        }
        let event = read_seam_event(&item.path())?;
        let references_thread = [
            "thread",
            "source",
            "target",
            "source_thread",
            "target_thread",
        ]
        .iter()
        .any(|field| event[*field].as_str() == Some(thread));
        if references_thread
            && !matches!(
                event["operation"].as_str(),
                Some("thread-create" | "undo-thread-create")
            )
        {
            return Err(format!(
                "thread '{thread}' is referenced by another operation"
            ));
        }
    }
    Ok(())
}

fn complete_pending_thread_create_undo(
    root: &Path,
    pending: &PendingThreadCreateUndo,
) -> Result<(), String> {
    let thread_path = root.join("threads").join(&pending.thread);
    if thread_path.exists() {
        let current = revision_for_thread(root, &pending.thread)?;
        if current != pending.revision {
            return Err(format!(
                "thread creation undo stopped: '{}' now points to {}",
                pending.thread,
                current.as_deref().unwrap_or("<empty>")
            ));
        }
        fs::remove_file(&thread_path).map_err(display)?;
        sync_directory(thread_path.parent().ok_or("thread path has no parent")?)?;
        crashpoint("thread-create-undo-pointer");
    }
    write_seam_event(root, &pending.event)?;
    crashpoint("thread-create-undo-event");
    let journal = root.join("pending-thread-create-undo.json");
    if journal.exists() {
        fs::remove_file(journal).map_err(display)?;
    }
    crashpoint("thread-create-undo-cleanup");
    Ok(())
}

fn loom_mark_command(cwd: &Path, args: &[String]) -> Result<(), String> {
    let action = args
        .first()
        .map(String::as_str)
        .ok_or("loom mark requires create, list, or restore")?;
    let root = repo(cwd)?;
    recover_repo(&root)?;
    let _workloom_lock = if matches!(action, "create" | "restore") {
        Some(acquire_workloom_lock(&root)?)
    } else {
        None
    };
    match action {
        "create" => {
            let message = args
                .windows(2)
                .find(|pair| pair[0] == "-m" || pair[0] == "--message")
                .map(|pair| pair[1].clone())
                .unwrap_or_else(|| "manual loom mark".into());
            let loom_mark = create_loom_mark(&root, &message)?;
            println!("Created loom mark {}\n{message}", loom_mark.id);
            Ok(())
        }
        "list" => {
            let mut loom_marks = Vec::new();
            fs::create_dir_all(root.join("loom-marks")).map_err(display)?;
            for item in fs::read_dir(root.join("loom-marks")).map_err(display)? {
                let item = item.map_err(display)?;
                if !item.file_type().map_err(display)?.is_file() {
                    continue;
                }
                let id = item
                    .path()
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .ok_or("invalid loom mark filename")?
                    .to_owned();
                let loom_mark = read_loom_mark(&root, &id)?;
                loom_marks.push(loom_mark);
            }
            loom_marks.sort_by(|a, b| a.timestamp.cmp(&b.timestamp).then_with(|| a.id.cmp(&b.id)));
            if args.iter().any(|arg| arg == "--json") {
                println!(
                    "{}",
                    serde_json::json!({"schema_version":1,"loom_marks":loom_marks})
                );
            } else if loom_marks.is_empty() {
                println!("No loom marks");
            } else {
                for loom_mark in loom_marks {
                    println!(
                        "{} {}\n    {}",
                        loom_mark.id, loom_mark.timestamp, loom_mark.message
                    );
                }
            }
            Ok(())
        }
        "restore" => {
            let id = args.get(1).ok_or("loom mark restore requires an ID")?;
            if args.iter().any(|arg| arg == "--preview") {
                if args
                    .iter()
                    .skip(2)
                    .any(|arg| !matches!(arg.as_str(), "--preview" | "--json"))
                {
                    return Err(
                        "loom mark restore preview accepts only --preview and --json".into(),
                    );
                }
                preview_loom_mark_restore(&root, id, args.iter().any(|arg| arg == "--json"))
            } else {
                if args.len() != 4 || args[2] != "--expect" {
                    return Err(
                        "loom mark restore requires --expect <fingerprint> from a fresh preview"
                            .into(),
                    );
                }
                let expected = args[3].as_str();
                let current = loom_mark_restore_preview_value(&root, id)?;
                if current["fingerprint"].as_str() != Some(expected) {
                    return Err(
                        "loom mark restore preview is stale; no changes were applied".into(),
                    );
                }
                restore_loom_mark(&root, id, None, false)
            }
        }
        _ => Err(format!("unknown loom-mark action '{action}'")),
    }
}

fn undo_loom_mark_creation(
    root: &Path,
    loom_mark: &str,
    thread: &str,
    operation_id: &str,
    json: bool,
) -> Result<(), String> {
    for item in fs::read_dir(seams_path(root)).map_err(display)? {
        let item = item.map_err(display)?;
        if !item.file_type().map_err(display)?.is_file() {
            continue;
        }
        let value = read_seam_event(&item.path())?;
        if matches!(
            value["operation"].as_str(),
            Some("undo-loom-mark-create" | "undo-loom_mark-create")
        ) && value["undo_of"] == operation_id
        {
            return Err(format!(
                "loom-mark creation {operation_id} has already been undone"
            ));
        }
    }
    let loom_mark = read_loom_mark(root, loom_mark)?;
    if loom_mark.thread != thread {
        return Err(format!(
            "activate thread '{}' before undoing its loom-mark creation",
            loom_mark.thread
        ));
    }
    for item in fs::read_dir(seams_path(root)).map_err(display)? {
        let item = item.map_err(display)?;
        if !item.file_type().map_err(display)?.is_file() {
            continue;
        }
        let other_id = item
            .path()
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        let value = read_seam_event(&item.path())?;
        if other_id != operation_id
            && [
                "loom_mark",
                "source_loom_mark",
                "target_loom_mark",
                "recovery_loom_mark",
                "loom_mark",
                "source_checkpoint",
                "target_checkpoint",
                "recovery_checkpoint",
            ]
            .iter()
            .any(|field| value[*field].as_str() == Some(&loom_mark.id))
        {
            return Err(format!(
                "loom mark {} is referenced by seam {}; undo that dependent seam first",
                loom_mark.id, other_id
            ));
        }
    }
    for item in fs::read_dir(root.join("worklooms")).map_err(display)? {
        let item = item.map_err(display)?;
        if !item.file_type().map_err(display)?.is_file() {
            continue;
        }
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(item.path()).map_err(display)?).map_err(display)?;
        if value["archive_loom_mark"]
            .as_str()
            .or_else(|| value["archive_checkpoint"].as_str())
            == Some(&loom_mark.id)
        {
            return Err(format!(
                "loom mark {} is retained by Workloom '{}'",
                loom_mark.id,
                value["name"].as_str().unwrap_or("unknown")
            ));
        }
    }
    for item in fs::read_dir(root.join("trial-looms")).map_err(display)? {
        let item = item.map_err(display)?;
        if !item.file_type().map_err(display)?.is_file() {
            continue;
        }
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(item.path()).map_err(display)?).map_err(display)?;
        if value["base_loom_mark"]
            .as_str()
            .or_else(|| value["base_checkpoint"].as_str())
            == Some(&loom_mark.id)
            || value["discard_loom_mark"]
                .as_str()
                .or_else(|| value["discard_checkpoint"].as_str())
                == Some(&loom_mark.id)
        {
            return Err(format!(
                "loom mark {} is retained by trial loom '{}'",
                loom_mark.id,
                value["name"].as_str().unwrap_or("unknown")
            ));
        }
    }
    let pending = PendingLoomMarkUndo {
        loom_mark: loom_mark.id,
        thread: thread.into(),
        undo_of_seam_id: operation_id.into(),
        timestamp: unix_time()?,
    };
    atomic_write(
        &root.join("pending-loom-mark-undo.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
    )?;
    crashpoint("loom-mark-undo-intent");
    complete_pending_loom_mark_undo(root, &pending)?;
    if !json {
        println!(
            "Undid loom-mark creation {}; its content-addressed swatches remain stored",
            pending.loom_mark
        );
    }
    Ok(())
}

fn complete_pending_loom_mark_undo(
    root: &Path,
    pending: &PendingLoomMarkUndo,
) -> Result<(), String> {
    let path = root
        .join("loom-marks")
        .join(format!("{}.json", pending.loom_mark));
    if path.exists() {
        fs::remove_file(path).map_err(display)?;
    }
    crashpoint("loom-mark-undo-delete");
    let mut event = serde_json::json!({
        "schema_version": 1,
        "operation": "undo-loom-mark-create",
        "loom_mark": pending.loom_mark,
        "thread": pending.thread,
        "timestamp": pending.timestamp,
        "undo_of": pending.undo_of_seam_id,
    });
    add_workloom_identity(root, &mut event)?;
    write_seam_event(root, &event)?;
    crashpoint("loom-mark-undo-event");
    let journal = root.join("pending-loom-mark-undo.json");
    if journal.exists() {
        fs::remove_file(journal).map_err(display)?;
    }
    crashpoint("loom-mark-undo-cleanup");
    Ok(())
}

fn preview_loom_mark_restore(root: &Path, id: &str, json: bool) -> Result<(), String> {
    let preview = loom_mark_restore_preview_value(root, id)?;
    if json {
        println!("{}", preview);
    } else {
        println!("Restore preview for loom mark {id}:");
        let changes = preview["changes"].as_array().unwrap();
        if changes.is_empty() {
            println!("  filesystem: no changes");
        }
        for change in changes {
            println!(
                "  {} {}",
                change["change"].as_str().unwrap_or("change"),
                change["path"]
            );
        }
        let pending_changes_replaced = preview["pending_changes_replaced"].as_array().unwrap();
        if pending_changes_replaced.is_empty() {
            println!("  pending changes: unchanged");
        } else {
            let paths = pending_changes_replaced
                .iter()
                .filter_map(serde_json::Value::as_str)
                .collect::<Vec<_>>();
            println!("  pending changes replaced: {}", paths.join(", "));
        }
        println!("  apply creates a safety loom mark first");
        println!(
            "Apply with: pw loom mark restore {id} --expect {}",
            preview["fingerprint"].as_str().unwrap_or("<fingerprint>")
        );
    }
    Ok(())
}

fn loom_mark_restore_preview_value(root: &Path, id: &str) -> Result<serde_json::Value, String> {
    let target = read_loom_mark(root, id)?;
    let base = thread_pattern(root)?;
    let (current, _) = capture_workloom_pattern(root, &base, false)?;
    let changes = describe_pattern_changes(&current, &target.pattern);
    let current_pending = read_pending_changes(root)?;
    let pending_paths: BTreeSet<_> = current_pending
        .entries
        .keys()
        .chain(current_pending.removals.iter())
        .cloned()
        .collect();
    let target_pending = &target.pending_changes;
    let target_pending_paths: BTreeSet<_> = target_pending
        .entries
        .keys()
        .chain(target_pending.removals.iter())
        .cloned()
        .collect();
    let pending_changes_replaced: Vec<_> = pending_paths
        .union(&target_pending_paths)
        .filter(|path| {
            current_pending.entries.get(*path) != target_pending.entries.get(*path)
                || current_pending.removals.contains(*path)
                    != target_pending.removals.contains(*path)
        })
        .cloned()
        .collect();
    let active_thread = active_thread(root)?;
    Ok(serde_json::json!({
        "schema_version": 1,
        "loom_mark": id,
        "loom_mark_thread": target.thread,
        "loom_mark_revision": target.base_revision,
        "active_thread": active_thread,
        "thread_pointer_unchanged": true,
        "changes": changes,
        "pending_changes_replaced": pending_changes_replaced,
        "safety_loom_mark_created_on_apply": true,
        "fingerprint": loom_mark_restore_preview_fingerprint(
            id,
            &current,
            &current_pending,
            &active_thread,
            &loom_revision(root)?,
        )?,
        "ready": true,
    }))
}

fn loom_mark_restore_preview_fingerprint(
    loom_mark: &str,
    current_pattern: &Pattern,
    current_pending: &PendingChanges,
    active_thread: &str,
    workloom_revision: &Option<String>,
) -> Result<String, String> {
    let bytes = serde_json::to_vec(&serde_json::json!({
        "loom_mark": loom_mark,
        "pattern": current_pattern,
        "pending": current_pending,
        "active_thread": active_thread,
        "workloom_revision": workloom_revision,
    }))
    .map_err(display)?;
    Ok(swatch_id("loom-mark-restore-preview", &bytes))
}

fn describe_pattern_changes(before: &Pattern, after: &Pattern) -> Vec<serde_json::Value> {
    let paths: BTreeSet<_> = before.keys().chain(after.keys()).cloned().collect();
    paths
        .into_iter()
        .filter_map(|path| {
            let old = before.get(&path);
            let new = after.get(&path);
            (old != new).then(|| {
                serde_json::json!({
                    "path": path,
                    "change": match (old, new) {
                        (None, Some(_)) => "restore",
                        (Some(_), None) => "remove",
                        (Some(_), Some(_)) => "replace",
                        (None, None) => unreachable!(),
                    }
                })
            })
        })
        .collect()
}

fn restore_loom_mark(
    root: &Path,
    id: &str,
    undo_of: Option<String>,
    json: bool,
) -> Result<(), String> {
    restore_loom_mark_with_workloom_revision(root, id, undo_of, None, json)
}

fn restore_loom_mark_with_workloom_revision(
    root: &Path,
    id: &str,
    undo_of: Option<String>,
    restore_loom_revision: Option<Option<String>>,
    json: bool,
) -> Result<(), String> {
    read_loom_mark(root, id)?;
    let safety = create_loom_mark(root, &format!("safety before restoring {id}"))?;
    let pending = PendingRestore {
        source_loom_mark: safety.id.clone(),
        target_loom_mark: id.into(),
        timestamp: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(display)?
            .as_secs(),
        undo_of_seam_id: undo_of,
        restore_loom_revision: restore_loom_revision.is_some(),
        loom_revision: restore_loom_revision.flatten(),
    };
    atomic_write(
        &root.join("pending-loom-mark-restore.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
    )?;
    crashpoint("restore-intent");
    complete_pending_restore(root, &pending)?;
    if !json {
        println!("Restored loom mark {} (safety loom mark {})", id, safety.id);
    }
    Ok(())
}

fn create_loom_mark(root: &Path, message: &str) -> Result<LoomMark, String> {
    let (pattern, pending) = capture_loom(root)?;
    let mut loom_mark = LoomMark {
        format: FORMAT,
        id: String::new(),
        thread: active_thread(root)?,
        base_revision: revision_pointer(root)?,
        pattern,
        pending_changes: pending,
        message: message.into(),
        timestamp: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(display)?
            .as_secs(),
    };
    let canonical = serde_json::to_vec(&loom_mark).map_err(display)?;
    loom_mark.id = swatch_id("loom-mark", &canonical);
    let pending = PendingLoomMark { loom_mark };
    atomic_write_with_io_fault(
        &root.join("pending-loom-mark.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
        "loom-mark-intent",
    )?;
    crashpoint("loom-mark-intent");
    complete_pending_loom_mark(root, &pending)?;
    Ok(pending.loom_mark.clone())
}

fn capture_loom(root: &Path) -> Result<(Pattern, PendingChanges), String> {
    let loom_root = root.parent().ok_or("invalid repository path")?;
    let base = thread_pattern(root)?;
    let pending = read_pending_changes(root)?;
    let tracked: BTreeSet<_> = base.keys().chain(pending.entries.keys()).cloned().collect();
    let mut paths = BTreeSet::new();
    let mut ignores = IgnoreMatcher::new(loom_root)?;
    collect_visible_files(loom_root, loom_root, &mut paths, &mut ignores)?;
    add_existing_tracked_files(loom_root, &tracked, &mut paths);
    let mut pattern = Pattern::new();
    let mut swatch_batch = SwatchStoreBatch::new(root);
    for path in paths {
        validate_repo_path(&path)?;
        if let Some((bytes, kind, executable)) = read_loom_entry(&loom_root.join(&path))? {
            let file_id = swatch_batch.put(&kind, &bytes)?;
            pattern.insert(
                path,
                Entry {
                    file_id,
                    kind,
                    executable,
                },
            );
        }
    }
    swatch_batch.finish()?;
    Ok((pattern, pending))
}

fn complete_pending_loom_mark(root: &Path, pending: &PendingLoomMark) -> Result<(), String> {
    let loom_mark = &pending.loom_mark;
    let path = root
        .join("loom-marks")
        .join(format!("{}.json", loom_mark.id));
    atomic_write_with_io_fault(
        &path,
        &serde_json::to_vec(&loom_mark).map_err(display)?,
        "loom-mark-record",
    )?;
    crashpoint("loom-mark-record");
    let mut event = serde_json::json!({
        "schema_version": 1,
        "operation": "loom-mark-create",
        "loom_mark": loom_mark.id,
        "thread": loom_mark.thread,
        "message": loom_mark.message,
        "timestamp": loom_mark.timestamp,
    });
    add_workloom_identity(root, &mut event)?;
    write_seam_event_with_io_fault(root, &event, "loom-mark-seam")?;
    crashpoint("loom-mark-seam");
    let journal = root.join("pending-loom-mark.json");
    if journal.exists() {
        fs::remove_file(journal).map_err(display)?;
    }
    crashpoint("loom-mark-cleanup");
    Ok(())
}

fn read_loom_mark(root: &Path, id: &str) -> Result<LoomMark, String> {
    if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("invalid loom-mark ID: {id}"));
    }
    let path = root.join("loom-marks").join(format!("{id}.json"));
    let mut loom_mark: LoomMark =
        serde_json::from_slice(&fs::read(path).map_err(display)?).map_err(display)?;
    if loom_mark.format != FORMAT || loom_mark.id != id {
        return Err(format!("invalid loom-mark metadata: {id}"));
    }
    loom_mark.id.clear();
    let canonical_bytes = serde_json::to_vec(&loom_mark).map_err(display)?;
    let canonical_id = swatch_id("loom-mark", &canonical_bytes);
    let legacy_canonical_id = swatch_id("loom_mark", &canonical_bytes);
    loom_mark.id = id.into();
    if canonical_id != id && legacy_canonical_id != id {
        return Err(format!("loom-mark hash mismatch: {id}"));
    }
    validate_thread_name(&loom_mark.thread)?;
    if let Some(base) = &loom_mark.base_revision {
        verify_revision_pattern(root, base)?;
    }
    for (path, entry) in &loom_mark.pattern {
        validate_repo_path(path)?;
        verify_swatch(root, &entry.file_id, &entry.kind)?;
    }
    for (path, entry) in &loom_mark.pending_changes.entries {
        validate_repo_path(path)?;
        verify_swatch(root, &entry.file_id, &entry.kind)?;
    }
    for path in &loom_mark.pending_changes.removals {
        validate_repo_path(path)?;
    }
    Ok(loom_mark)
}

fn complete_pending_restore(root: &Path, pending: &PendingRestore) -> Result<(), String> {
    let source = read_loom_mark(root, &pending.source_loom_mark)?;
    let target = read_loom_mark(root, &pending.target_loom_mark)?;
    apply_pattern_with_io_fault(
        root,
        &source.pattern,
        &target.pattern,
        Some("loom-mark-restore-entry"),
    )?;
    let mut state = read_workloom_state(root)?;
    state.pending_changes = target.pending_changes.clone();
    if pending.restore_loom_revision {
        state.revision = pending.loom_revision.clone();
    }
    write_loom_state_with_io_fault(root, &state, "loom-mark-restore-pending")?;
    crashpoint("restore-pending-changes");
    if pending.restore_loom_revision {
        crashpoint("restore-loom-state");
    }
    let mut event = serde_json::json!({
        "schema_version": 1,
        "operation": if pending.undo_of_seam_id.is_some() {
            "undo-loom-mark-restore"
        } else {
            "loom-mark-restore"
        },
        "source_loom_mark": pending.source_loom_mark,
        "target_loom_mark": pending.target_loom_mark,
        "thread": target.thread,
        "timestamp": pending.timestamp,
        "undo_of": pending.undo_of_seam_id,
    });
    add_workloom_identity(root, &mut event)?;
    write_seam_event_with_io_fault(root, &event, "loom-mark-restore-seam")?;
    crashpoint("restore-record");
    let journal = root.join("pending-loom-mark-restore.json");
    if journal.exists() {
        fs::remove_file(journal).map_err(display)?;
    }
    crashpoint("restore-cleanup");
    Ok(())
}

fn record_revision(root: &Path, request: RevisionRequest<'_>) -> Result<(), String> {
    let thread_locks = acquire_thread_locks(root, &[request.thread])?;
    record_revision_with_locks(root, request, thread_locks)
}

fn record_revision_with_locks(
    root: &Path,
    request: RevisionRequest<'_>,
    thread_locks: Vec<ThreadLock>,
) -> Result<(), String> {
    record_revision_with_locks_output(root, request, thread_locks, true)
}

fn record_revision_with_locks_output(
    root: &Path,
    request: RevisionRequest<'_>,
    _thread_locks: Vec<ThreadLock>,
    announce: bool,
) -> Result<(), String> {
    let RevisionRequest {
        thread,
        expected_previous_revision,
        parents,
        pattern,
        pending_changes_id,
        message,
        operation,
        piece_id,
        mut stitch_runs,
        resolution_provenance,
    } = request;
    let previous_revision = revision_for_thread(root, thread)?;
    if previous_revision != expected_previous_revision {
        return Err(
            "thread revision changed before recording; pending changes are preserved".into(),
        );
    }
    if loom_revision(root)? != previous_revision {
        return Err(format!(
            "thread '{thread}' advanced beyond this Workloom's current revision; run 'patchwork loom sync' before recording"
        ));
    }
    stitch_runs.extend(protected_threads::run_required_workflows(
        root,
        thread,
        &pattern,
        previous_revision.clone(),
    )?);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(display)?;
    let timestamp = now.as_secs();
    let piece_id = if let Some(piece_id) = piece_id {
        validate_piece_id(piece_id)?;
        let previous = previous_revision
            .as_deref()
            .ok_or("cannot evolve a change on an empty thread")?;
        let previous_revision: Revision =
            serde_json::from_slice(&get_swatch(root, previous)?).map_err(display)?;
        if previous_revision.piece_id != piece_id.to_ascii_lowercase() {
            return Err(format!(
                "patch piece '{piece_id}' is no longer the active thread revision"
            ));
        }
        piece_id.to_ascii_lowercase()
    } else {
        swatch_id(
            "patch-piece",
            format!("{thread}\0{timestamp}\0{}\0{message}", now.as_nanos()).as_bytes(),
        )
    };
    let pattern_bytes = encode_pattern_swatch(&pattern)?;
    let pattern_id = swatch_id("pattern", &pattern_bytes);
    let path_count = pattern.len();
    let mut revision = Revision {
        format: FORMAT,
        id: String::new(),
        piece_id,
        parents,
        pattern_id: pattern_id.clone(),
        path_count,
        message: message.into(),
        timestamp,
        credit: Some(capture_revision_credit(timestamp)?),
    };
    let canonical = revision_identity_bytes(&revision)?;
    revision.id = swatch_id("revision", &canonical);
    let bytes = serde_json::to_vec(&revision).map_err(display)?;
    let id = revision.id.clone();
    let mut swatches = SwatchBatch::new(root);
    swatches.put("pattern", &pattern_bytes)?;
    swatches.put_at("revision", &id, &bytes)?;
    swatches.finish()?;
    crashpoint("after-swatch");
    let pending = PendingRecord {
        thread: thread.to_owned(),
        revision: id.clone(),
        piece_id: revision.piece_id.clone(),
        previous_revision,
        pending_changes: PendingChanges::default(),
        pending_changes_id,
        message: message.into(),
        seam_kind: operation.into(),
        stitch_runs,
        resolution_provenance,
    };
    atomic_write_with_io_fault(
        &root.join("pending-record.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
        "record-intent",
    )?;
    crashpoint("after-intent");
    if revision_for_thread(root, thread)? != pending.previous_revision {
        return Err("thread revision changed before record; pending work is preserved".into());
    }
    atomic_write_with_io_fault(
        &root.join("threads").join(thread),
        id.as_bytes(),
        "record-pointer",
    )?;
    crashpoint("after-revision");
    // The operation-specific recovery pass already completed before this record began.
    // Finish only this journal while its thread lock is held instead of sweeping unrelated
    // repository journals after publishing the pointer.
    finalize_pending_record(root, &pending)?;
    if announce {
        println!("created {} revision {id}\n{message}", operation);
    }
    Ok(())
}

fn finalize_pending_record(root: &Path, pending: &PendingRecord) -> Result<(), String> {
    if revision_for_thread(root, &pending.thread)? != Some(pending.revision.clone()) {
        return Err(format!(
            "record finalization stopped: thread '{}' does not point to revision {}",
            pending.thread, pending.revision
        ));
    }
    let pending_path = root.join("pending-record.json");
    let operation_path = seams_path(root).join(format!("{}.json", pending.revision));
    let current_changes = read_pending_changes(root)?;
    let changes_match = if pending.pending_changes_id.is_empty() {
        current_changes == pending.pending_changes
    } else {
        pending_changes_id(&current_changes)? == pending.pending_changes_id
    };
    if !changes_match && current_changes != PendingChanges::default() {
        return Err("recovery stopped: pending change set changed after interrupted record".into());
    }
    let mut operation_event = serde_json::json!({
        "schema_version":1,
        "operation":pending.seam_kind,
        "thread":pending.thread,
        "revision":pending.revision,
        "piece_id":pending.piece_id,
        "stitch_run_ids":pending.stitch_runs,
        "message":pending.message
    });
    if !pending.resolution_provenance.is_empty() {
        operation_event["resolution_provenance"] =
            serde_json::to_value(&pending.resolution_provenance).map_err(display)?;
    }
    add_workloom_identity(root, &mut operation_event)?;
    atomic_write_with_io_fault(
        &operation_path,
        &canonical_seam_event_bytes(&operation_event)?,
        "record-seam",
    )?;
    crashpoint("after-seam");
    stitch_checks::bind_runs_to_revision(root, &pending.stitch_runs, &pending.revision)?;
    if pending.seam_kind == "weave" {
        let old_pattern = pending
            .previous_revision
            .as_deref()
            .map(|id| pattern_for_revision(root, id))
            .transpose()?
            .unwrap_or_default();
        let new_pattern = pattern_for_revision(root, &pending.revision)?;
        apply_pattern_with_io_fault(root, &old_pattern, &new_pattern, Some("weave-materialize"))?;
    }
    let mut final_state = read_workloom_state(root)?;
    if active_thread(root).ok().as_deref() == Some(&pending.thread) {
        final_state.revision = Some(pending.revision.clone());
    }
    if changes_match {
        final_state.pending_changes = PendingChanges::default();
    }
    atomic_write_set(
        &[(
            root.join("loom-state.json"),
            serde_json::to_vec(&final_state).map_err(display)?,
        )],
        "record-final-metadata",
    )?;
    crashpoint("after-pending-change-clear");
    fs::remove_file(pending_path).map_err(display)?;
    crashpoint("after-cleanup");
    Ok(())
}

fn recover(cwd: &Path) -> Result<(), String> {
    let root = repo(cwd)?;
    git_migration::recover_finalization_if_present(&root)?;
    let outcome = recover_repo_force(&root)?;
    println!("{outcome}");
    git_migration::recover_export_if_present(&root)?;
    Ok(())
}
fn recover_repo(root: &Path) -> Result<String, String> {
    recover_repo_with_force(root, false)
}
fn recover_repo_force(root: &Path) -> Result<String, String> {
    recover_repo_with_force(root, true)
}
fn recover_repo_with_force(root: &Path, force: bool) -> Result<String, String> {
    let fetch_recovered = git_migration::recover_fetch_if_present(root)?;
    let mut outcomes = Vec::new();
    if fetch_recovered {
        outcomes.push("completed interrupted Git fetch".to_owned());
    }
    // Normal commands avoid shared lifecycle locks when no durable intent is present. The
    // operation-specific lock protects each journal's publication and the state it mutates.
    if force || recovery_journal_present(root)? {
        let _trial_loom_lock = acquire_thread_lock(root, "trial-loom-lifecycle")?;
        let lock_thread = if root.join("pending-record.json").exists() {
            let pending: PendingRecord = serde_json::from_slice(
                &fs::read(root.join("pending-record.json")).map_err(display)?,
            )
            .map_err(display)?;
            Some(pending.thread)
        } else if root.join("pending-move.json").exists() {
            let pending: PendingMove =
                serde_json::from_slice(&fs::read(root.join("pending-move.json")).map_err(display)?)
                    .map_err(display)?;
            Some(pending.thread)
        } else if root.join("pending-thread-create.json").exists() {
            let pending: PendingThreadCreate = serde_json::from_slice(
                &fs::read(root.join("pending-thread-create.json")).map_err(display)?,
            )
            .map_err(display)?;
            Some(pending.thread)
        } else if root.join("pending-thread-create-undo.json").exists() {
            let pending: PendingThreadCreateUndo = serde_json::from_slice(
                &fs::read(root.join("pending-thread-create-undo.json")).map_err(display)?,
            )
            .map_err(display)?;
            Some(pending.thread)
        } else {
            thread_exchange::pending_thread(root)?
        };
        let _thread_lock = lock_thread
            .as_deref()
            .map(|thread| acquire_thread_lock(root, thread))
            .transpose()?;
        let _workloom_lock = acquire_thread_lock(root, "workloom-lifecycle")?;
        let outcome = recover_repo_locked(root, true)?;
        if outcome != "No interrupted Patchwork operation to recover" {
            outcomes.push(outcome);
        }
    }
    let control_root = workloom_control_root(root)?;
    if fs::canonicalize(&control_root).map_err(display)?
        != fs::canonicalize(root).map_err(display)?
        && (force || recovery_journal_present(&control_root)?)
    {
        let _trial_loom_lock = acquire_thread_lock(&control_root, "trial-loom-lifecycle")?;
        let _workloom_lock = acquire_thread_lock(&control_root, "workloom-lifecycle")?;
        let outcome = recover_repo_locked(&control_root, true)?;
        if outcome != "No interrupted Patchwork operation to recover" {
            outcomes.push(outcome);
        }
    }
    if outcomes.is_empty() {
        Ok("No interrupted Patchwork operation to recover".into())
    } else {
        Ok(outcomes.join("; "))
    }
}

fn recovery_journal_present(root: &Path) -> Result<bool, String> {
    for path in [
        "pending-record.json",
        "pending-include.json",
        "pending-include-undo.json",
        "pending-thread-create.json",
        "pending-thread-create-undo.json",
        "pending-thread-exchange-receive.json",
        "pending-loom-update.json",
        "pending-move.json",
        "pending-loom-mark.json",
        "pending-loom-mark-undo.json",
        "pending-loom-mark-restore.json",
        "pending-workloom-create.json",
        "pending-workloom-lifecycle.json",
        "pending-trial-loom.json",
        "pending-trial-loom-prune.json",
        "pending-swatch-prune.json",
        "stitch-checks/pending-stitch-log-prune.json",
        "capabilities/pending-issue.json",
        "capabilities/pending-revocation.json",
        "stitch-checks/pending-stitch-policy.json",
        "loom-policy/pending-thread-policy.json",
    ] {
        match fs::symlink_metadata(root.join(path)) {
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(display(error)),
        }
    }
    let workloom_creates = root.join("pending-workloom-creates");
    if workloom_creates.is_dir()
        && fs::read_dir(workloom_creates)
            .map_err(display)?
            .next()
            .transpose()
            .map_err(display)?
            .is_some()
    {
        return Ok(true);
    }
    Ok(false)
}

fn recover_repo_locked(root: &Path, recover_trial_looms: bool) -> Result<String, String> {
    let pending_path = root.join("pending-record.json");
    let mut outcomes = Vec::new();
    if thread_exchange::recover_pending(root)? {
        outcomes.push("completed interrupted thread exchange receive".to_string());
    }
    if recover_swatch_prune(root)? {
        outcomes.push("completed interrupted swatch pruning".to_string());
    }
    if discard_unpublished_swatch_preparations(root)? > 0 {
        outcomes.push("discarded unpublished swatch preparations".to_string());
    }
    if agent_capabilities::recover_pending_changes(root)? {
        outcomes.push("completed interrupted capability policy change".to_string());
    }
    if stitch_checks::recover_pending_policy(root)? {
        outcomes.push("completed interrupted check policy change".to_string());
    }
    if protected_threads::recover(root)? {
        outcomes.push("completed interrupted protected-thread policy change".to_string());
    }
    if stitch_checks::recover_log_prune(root)? {
        outcomes.push("completed interrupted stitch check log pruning".to_string());
    }
    if pending_path.exists() {
        let pending: PendingRecord =
            serde_json::from_slice(&fs::read(&pending_path).map_err(display)?).map_err(display)?;
        let current = revision_for_thread(root, &pending.thread)?;
        let operation_path = seams_path(root).join(format!("{}.json", pending.revision));
        if current == Some(pending.revision.clone()) {
            finalize_pending_record(root, &pending)?;
            outcomes.push("completed interrupted record".to_string());
        } else if current == pending.previous_revision {
            fs::remove_file(&pending_path).map_err(display)?;
            if operation_path.exists() {
                fs::remove_file(&operation_path).map_err(display)?;
            }
            outcomes.push(
                "rolled back incomplete record intent; pending changes are preserved".to_string(),
            );
        } else {
            return Err(format!(
                "recovery stopped: thread '{}' changed unexpectedly (pending {}, current {})",
                pending.thread,
                pending.revision,
                current.unwrap_or_else(|| "<empty>".into())
            ));
        }
    }
    let pending_include_path = root.join("pending-include.json");
    if pending_include_path.exists() {
        let pending: PendingInclude =
            serde_json::from_slice(&fs::read(&pending_include_path).map_err(display)?)
                .map_err(display)?;
        complete_pending_include(root, &pending)?;
        outcomes.push("completed interrupted include".to_string());
    }
    let pending_include_undo_path = root.join("pending-include-undo.json");
    if pending_include_undo_path.exists() {
        let pending: PendingIncludeUndo =
            serde_json::from_slice(&fs::read(&pending_include_undo_path).map_err(display)?)
                .map_err(display)?;
        complete_pending_include_undo(root, &pending)?;
        outcomes.push(format!(
            "completed interrupted undo of include operation {}",
            pending.seam_id
        ));
    }
    let pending_thread_create_path = root.join("pending-thread-create.json");
    if pending_thread_create_path.exists() {
        let pending: PendingThreadCreate =
            serde_json::from_slice(&fs::read(&pending_thread_create_path).map_err(display)?)
                .map_err(display)?;
        complete_pending_thread_create(root, &pending)?;
        outcomes.push(format!(
            "completed interrupted thread creation for {}",
            pending.thread
        ));
    }
    let pending_thread_create_undo_path = root.join("pending-thread-create-undo.json");
    if pending_thread_create_undo_path.exists() {
        let pending: PendingThreadCreateUndo =
            serde_json::from_slice(&fs::read(&pending_thread_create_undo_path).map_err(display)?)
                .map_err(display)?;
        complete_pending_thread_create_undo(root, &pending)?;
        outcomes.push(format!(
            "completed interrupted undo of thread creation for {}",
            pending.thread
        ));
    }
    let pending_loom_path = root.join("pending-loom-update.json");
    if pending_loom_path.exists() {
        let pending: PendingLoomUpdate =
            serde_json::from_slice(&fs::read(&pending_loom_path).map_err(display)?)
                .map_err(display)?;
        complete_pending_loom_update(root, &pending)?;
        outcomes.push(if pending.source == pending.target {
            format!(
                "completed interrupted Workloom reconciliation on thread {}",
                pending.target
            )
        } else {
            format!(
                "completed interrupted Workloom move to thread {}",
                pending.target
            )
        });
    }
    let move_path = root.join("pending-move.json");
    if move_path.exists() {
        let pending: PendingMove =
            serde_json::from_slice(&fs::read(&move_path).map_err(display)?).map_err(display)?;
        complete_pending_move(root, &pending)?;
        outcomes.push(format!(
            "completed interrupted {} to {}",
            pending.seam_kind,
            pending.target.as_deref().unwrap_or("<empty>")
        ));
    }
    let loom_mark_path = root.join("pending-loom-mark.json");
    if loom_mark_path.exists() {
        let pending: PendingLoomMark =
            serde_json::from_slice(&fs::read(&loom_mark_path).map_err(display)?)
                .map_err(display)?;
        complete_pending_loom_mark(root, &pending)?;
        outcomes.push(format!(
            "completed interrupted loom mark {}",
            pending.loom_mark.id
        ));
    }
    let loom_mark_undo_path = root.join("pending-loom-mark-undo.json");
    if loom_mark_undo_path.exists() {
        let pending: PendingLoomMarkUndo =
            serde_json::from_slice(&fs::read(&loom_mark_undo_path).map_err(display)?)
                .map_err(display)?;
        complete_pending_loom_mark_undo(root, &pending)?;
        outcomes.push(format!(
            "completed interrupted loom-mark undo for {}",
            pending.loom_mark
        ));
    }
    let restore_path = root.join("pending-loom-mark-restore.json");
    if restore_path.exists() {
        let pending: PendingRestore =
            serde_json::from_slice(&fs::read(&restore_path).map_err(display)?).map_err(display)?;
        complete_pending_restore(root, &pending)?;
        outcomes.push(format!(
            "completed interrupted loom-mark restore to {}",
            pending.target_loom_mark
        ));
    }
    let workloom_create_path = root.join("pending-workloom-create.json");
    if workloom_create_path.exists() {
        let pending: PendingWorkloomCreate =
            serde_json::from_slice(&fs::read(&workloom_create_path).map_err(display)?)
                .map_err(display)?;
        complete_pending_workloom_create(root, &pending)?;
        fs::remove_file(&workloom_create_path).map_err(display)?;
        outcomes.push(format!(
            "completed interrupted Workloom creation for {}",
            pending.record.name
        ));
    }
    for (journal_path, pending) in pending_workloom_creates(root)? {
        if journal_path == workloom_create_path {
            continue;
        }
        let _create_lock = match try_acquire_workloom_create_lock(root, &pending.record.id)? {
            Some(lock) => lock,
            None => continue,
        };
        complete_pending_workloom_create(root, &pending)?;
        outcomes.push(format!(
            "completed interrupted Workloom creation for {}",
            pending.record.name
        ));
    }
    let workloom_lifecycle_path = root.join("pending-workloom-lifecycle.json");
    if workloom_lifecycle_path.exists() {
        let pending: PendingWorkloomLifecycle =
            serde_json::from_slice(&fs::read(&workloom_lifecycle_path).map_err(display)?)
                .map_err(display)?;
        complete_pending_workloom_lifecycle(root, &pending)?;
        outcomes.push(format!(
            "completed interrupted Workloom {} for {}",
            pending.action, pending.record.name
        ));
    }
    let trial_loom_path = root.join("pending-trial-loom.json");
    if recover_trial_looms && trial_loom_path.exists() {
        let pending: PendingTrialLoom =
            serde_json::from_slice(&fs::read(&trial_loom_path).map_err(display)?)
                .map_err(display)?;
        complete_pending_trial_loom(root, &pending)?;
        outcomes.push(format!(
            "completed interrupted trial loom {} ({})",
            pending.action, pending.record.name
        ));
    }
    let trial_loom_prune_path = root.join("pending-trial-loom-prune.json");
    if recover_trial_looms && trial_loom_prune_path.exists() {
        let pending: PendingTrialLoomPrune =
            serde_json::from_slice(&fs::read(&trial_loom_prune_path).map_err(display)?)
                .map_err(display)?;
        complete_pending_trial_loom_prune(root, &pending)?;
        outcomes.push(format!(
            "completed interrupted trial loom prune for {}",
            pending.record.name
        ));
    }
    if outcomes.is_empty() {
        Ok("No interrupted Patchwork operation to recover".into())
    } else {
        Ok(outcomes.join("; "))
    }
}
fn history(cwd: &Path, args: &[String]) -> Result<(), String> {
    let root = repo(cwd)?;
    let json = args.iter().any(|arg| arg == "--json");
    let summary = args.iter().any(|arg| arg == "--summary");
    let path_scoped = env::var_os("PATCHWORK_AGENT_PATH_PREFIXES").is_some()
        || args.iter().any(|arg| arg == "--path");
    let mut limit = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--json" | "--summary" => index += 1,
            "--path" => {
                if args.get(index + 1).is_none() {
                    return Err("--path requires a repository-relative path prefix".into());
                }
                index += 2;
            }
            "--limit" => {
                let value = args
                    .get(index + 1)
                    .ok_or("history --limit requires a positive integer")?;
                let parsed = value
                    .parse::<usize>()
                    .map_err(|_| "history --limit requires a positive integer")?;
                if parsed == 0 || limit.replace(parsed).is_some() {
                    return Err("history accepts one positive --limit value".into());
                }
                index += 2;
            }
            other => return Err(format!("unsupported history option '{other}'")),
        }
    }
    let limit = limit.or_else(|| summary.then_some(50));
    if path_scoped {
        if !json || !summary {
            return Err("path-scoped history requires --summary --json".into());
        }
        let filters = resolve_inspection_paths(args, false)?;
        return scoped_history(&root, &filters, limit);
    }
    let mut pending: Vec<String> = revision_pointer(&root)?.into_iter().collect();
    let mut visited = BTreeSet::new();
    if summary {
        let mut revisions = Vec::<RevisionSummary>::new();
        while let Some(id) = pending.pop() {
            if !visited.insert(id.clone()) {
                continue;
            }
            let revision: Revision =
                serde_json::from_slice(&get_swatch(&root, &id)?).map_err(display)?;
            pending.extend(revision.parents.iter().rev().cloned());
            revisions.push(RevisionSummary {
                id: revision.id,
                piece_id: revision.piece_id,
                parents: revision.parents,
                message: revision.message,
                timestamp: revision.timestamp,
                path_count: revision.path_count,
                credit: revision.credit,
            });
            if limit.is_some_and(|limit| revisions.len() >= limit) {
                break;
            }
        }
        let truncated = pending.iter().any(|id| !visited.contains(id));
        if json {
            println!(
                "{}",
                serde_json::json!({"schema_version":1,"view":"summary","revisions":revisions,"truncated":truncated})
            );
        } else if revisions.is_empty() {
            println!("No revisions yet");
        } else {
            for revision in revisions {
                println!(
                    "{} change={} {} paths={}\n    {}",
                    revision.id,
                    revision.piece_id,
                    revision.timestamp,
                    revision.path_count,
                    revision.message
                );
            }
            if truncated {
                println!("Additional revisions omitted; increase --limit to include more");
            }
        }
        return Ok(());
    }
    let mut revisions = Vec::<Revision>::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id.clone()) {
            continue;
        }
        let revision: Revision =
            serde_json::from_slice(&get_swatch(&root, &id)?).map_err(display)?;
        pending.extend(revision.parents.iter().rev().cloned());
        revisions.push(revision);
        if limit.is_some_and(|limit| revisions.len() >= limit) {
            break;
        }
    }
    if json {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"revisions":revisions,"truncated":pending.iter().any(|id| !visited.contains(id))})
        );
    } else if revisions.is_empty() {
        println!("No revisions yet");
    } else {
        for r in revisions {
            println!("{} {}\n    {}", r.id, r.timestamp, r.message);
        }
        if pending.iter().any(|id| !visited.contains(id)) {
            println!("Additional revisions omitted; increase --limit to include more");
        }
    }
    Ok(())
}

fn scoped_history(root: &Path, filters: &[String], limit: Option<usize>) -> Result<(), String> {
    let mut pending: Vec<String> = revision_pointer(root)?.into_iter().collect();
    let mut visited = BTreeSet::new();
    let mut revisions = Vec::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id.clone()) {
            continue;
        }
        let (revision, pattern) = revision_and_pattern(root, &id)?;
        let parent_patterns = revision
            .parents
            .iter()
            .map(|parent| revision_pattern_metadata(root, parent))
            .collect::<Result<Vec<_>, _>>()?;
        let mut changed_paths = BTreeSet::new();
        for path in pattern
            .keys()
            .chain(parent_patterns.iter().flat_map(|parent| parent.keys()))
        {
            if !path_is_within_filters(path, filters) {
                continue;
            }
            if parent_patterns.is_empty()
                || parent_patterns
                    .iter()
                    .any(|parent| parent.get(path) != pattern.get(path))
            {
                changed_paths.insert(path.clone());
            }
        }
        pending.extend(revision.parents.iter().rev().cloned());
        if !changed_paths.is_empty() {
            revisions.push(serde_json::json!({
                "id": revision.id,
                "piece_id": revision.piece_id,
                "parents": revision.parents,
                "timestamp": revision.timestamp,
                "paths": changed_paths,
            }));
        }
        if limit.is_some_and(|limit| revisions.len() >= limit) {
            break;
        }
    }
    let truncated = pending.iter().any(|id| !visited.contains(id));
    println!(
        "{}",
        serde_json::json!({
            "schema_version": 1,
            "view": "path-scoped-summary",
            "revisions": revisions,
            "truncated": truncated,
        })
    );
    Ok(())
}

fn swatch_command(cwd: &Path, args: &[String]) -> Result<(), String> {
    if args.first().map(String::as_str) == Some("bundle") {
        return swatch_bundle::command(cwd, &args[1..]);
    }
    if args.first().map(String::as_str) != Some("prune") {
        return Err("swatch supports prune and bundle actions".into());
    }
    let root = repo(cwd)?;
    recover_repo(&root)?;
    let preview = args.iter().any(|argument| argument == "--preview");
    let apply = args.iter().any(|argument| argument == "--apply");
    if preview == apply {
        return Err("swatch prune requires exactly one of --preview or --apply".into());
    }
    let expected = args
        .windows(2)
        .find(|pair| pair[0] == "--expect")
        .map(|pair| pair[1].as_str());
    if preview && expected.is_some() {
        return Err("swatch prune --preview does not accept --expect".into());
    }
    if apply && expected.is_none() {
        return Err("swatch prune --apply requires --expect <fingerprint> from a preview".into());
    }
    let json = args.iter().any(|argument| argument == "--json");
    let report = prune_swatches(&root, apply, expected)?;
    if json {
        println!("{}", serde_json::to_string(&report).map_err(display)?);
    } else if report.preview {
        println!(
            "Swatch prune preview: {} unreachable swatches in {} packs; {} bytes reclaimable. Fingerprint: {}",
            report.unreachable_swatches,
            report.removable_packs,
            report.reclaimable_bytes,
            report.fingerprint
        );
    } else {
        println!(
            "Pruned {} unreachable swatches from {} packs; {} bytes reclaimed. Fingerprint: {}",
            report.unreachable_swatches,
            report.removable_packs,
            report.reclaimable_bytes,
            report.fingerprint
        );
    }
    Ok(())
}

fn prune_swatches(
    root: &Path,
    apply: bool,
    expected: Option<&str>,
) -> Result<SwatchPruneReport, String> {
    verify_root(root)?;
    let plan = build_swatch_prune_plan(root)?;
    if let Some(expected) = expected {
        if expected != plan.fingerprint {
            return Err(
                "Patchwork swatches changed since preview; run swatch prune --preview again".into(),
            );
        }
    }
    let report = SwatchPruneReport {
        preview: !apply,
        fingerprint: plan.fingerprint.clone(),
        unreachable_swatches: plan.swatch_count,
        removable_packs: plan.packs.len() + plan.mixed_packs.len(),
        reclaimable_bytes: plan.byte_length,
        sample: plan
            .singles
            .iter()
            .chain(plan.packs.iter().flat_map(|pack| pack.entries.iter()))
            .chain(plan.mixed_dead_swatches.iter())
            .take(32)
            .cloned()
            .collect(),
        truncated: plan.swatch_count > 32,
    };
    if !apply {
        return Ok(report);
    }
    let mut new_packs = Vec::new();
    if !plan.mixed_live_swatches.is_empty() {
        new_packs.push(prepare_swatch_consolidation(
            root,
            &plan.mixed_live_swatches,
        )?);
    }
    let pending = PendingSwatchPrune {
        fingerprint: plan.fingerprint,
        singles: plan.singles,
        packs: plan
            .packs
            .iter()
            .chain(plan.mixed_packs.iter())
            .map(|pack| pack.id.clone())
            .collect(),
        new_packs,
        swatch_count: plan.swatch_count,
        byte_length: plan.byte_length,
        timestamp: unix_time()?,
    };
    atomic_write_with_io_fault(
        &root.join("pending-swatch-prune.json"),
        &serde_json::to_vec(&pending).map_err(display)?,
        "swatch-prune-intent",
    )?;
    crashpoint("swatch-prune-intent");
    complete_swatch_prune(root, &pending)?;
    Ok(report)
}

struct SwatchPrunePlan {
    fingerprint: String,
    singles: Vec<String>,
    packs: Vec<swatches::PackSummary>,
    mixed_packs: Vec<swatches::PackSummary>,
    mixed_live_swatches: Vec<String>,
    mixed_dead_swatches: Vec<String>,
    swatch_count: usize,
    byte_length: u64,
}

fn build_swatch_prune_plan(root: &Path) -> Result<SwatchPrunePlan, String> {
    let mut singles = Vec::new();
    let singles_root = root.join("swatches/singles");
    if singles_root.is_dir() {
        for shard in fs::read_dir(&singles_root).map_err(display)? {
            let shard = shard.map_err(display)?;
            if !shard.file_type().map_err(display)?.is_dir() {
                continue;
            }
            let shard_name = shard.file_name().to_string_lossy().into_owned();
            if !matches!(shard_name.len(), 1 | 2)
                || !shard_name.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return Err(format!("invalid swatch shard name: {shard_name}"));
            }
            for item in fs::read_dir(shard.path()).map_err(display)? {
                let item = item.map_err(display)?;
                if !item.file_type().map_err(display)?.is_file() {
                    continue;
                }
                let name = item.file_name().to_string_lossy().into_owned();
                if name.len() != 64 - shard_name.len()
                    || !name.bytes().all(|byte| byte.is_ascii_hexdigit())
                {
                    return Err(format!("invalid swatch filename: {name}"));
                }
                singles.push(format!("{shard_name}{name}"));
            }
        }
    }
    singles.sort();
    let packs = swatches::pack_inventory(root)?;
    let mut available: BTreeSet<String> = singles.iter().cloned().collect();
    for pack in &packs {
        available.extend(pack.entries.iter().cloned());
    }

    let mut roots = BTreeSet::new();
    let mut workloom_paths = BTreeSet::new();
    collect_metadata_references(root, &mut roots, &mut workloom_paths)?;
    for workloom_path in workloom_paths {
        let overlay = workloom_path.join(".patchwork");
        if overlay.is_dir() && fs::canonicalize(&overlay).ok() != fs::canonicalize(root).ok() {
            collect_metadata_references(&overlay, &mut roots, &mut BTreeSet::new())?;
        }
    }
    for item in fs::read_dir(root.join("threads")).map_err(display)? {
        let item = item.map_err(display)?;
        if item.file_type().map_err(display)?.is_file() {
            let value = fs::read_to_string(item.path()).map_err(display)?;
            let value = value.trim();
            if value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                roots.insert(value.to_owned());
            }
        }
    }
    roots.extend(exchange_peers::all_exchange_tips(root)?);

    let mut live = BTreeSet::new();
    let mut pending: Vec<String> = roots
        .into_iter()
        .filter(|id| available.contains(id))
        .collect();
    while let Some(id) = pending.pop() {
        if !live.insert(id.clone()) {
            continue;
        }
        match swatch_kind_for_trace(root, &id)? {
            Some(kind) if kind == "revision" => {
                let bytes = get_swatch(root, &id)?;
                let mut revision: Revision = serde_json::from_slice(&bytes)
                    .map_err(|error| format!("invalid revision swatch {id}: {error}"))?;
                let embedded_id = revision.id.clone();
                revision.id.clear();
                if embedded_id != id
                    || revision.format != FORMAT
                    || swatch_id("revision", &revision_identity_bytes(&revision)?) != id
                {
                    return Err(format!("revision hash mismatch: {id}"));
                }
                pending.extend(revision.parents);
                pending.push(revision.pattern_id);
            }
            Some(kind) if kind == "pattern" => {
                let bytes = get_swatch(root, &id)?;
                if swatch_id("pattern", &bytes) != id {
                    return Err(format!("pattern hash mismatch: {id}"));
                }
                let pattern = decode_pattern_swatch(&bytes)?;
                pending.extend(pattern.into_values().map(|entry| entry.file_id));
            }
            Some(kind) if kind == "file-fragment-list-v1" => {
                pending.extend(swatches::file_fragment_ids(root, &id)?);
            }
            Some(_) | None => {}
        }
    }

    let orphan_singles: Vec<String> = singles
        .into_iter()
        .filter(|id| !live.contains(id))
        .collect();
    let orphan_packs: Vec<swatches::PackSummary> = packs
        .iter()
        .filter(|pack| pack.entries.iter().all(|id| !live.contains(id)))
        .cloned()
        .collect();
    let mixed_packs: Vec<swatches::PackSummary> = packs
        .iter()
        .filter(|pack| {
            pack.entries.iter().any(|id| live.contains(id))
                && pack.entries.iter().any(|id| !live.contains(id))
        })
        .cloned()
        .collect();
    let mixed_live_swatches: Vec<String> = mixed_packs
        .iter()
        .flat_map(|pack| pack.entries.iter())
        .filter(|id| live.contains(*id))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mixed_dead_swatches: Vec<String> = mixed_packs
        .iter()
        .flat_map(|pack| pack.entries.iter())
        .filter(|id| !live.contains(*id))
        .cloned()
        .collect();
    let mixed_dead_count = mixed_packs
        .iter()
        .map(|pack| pack.entries.iter().filter(|id| !live.contains(*id)).count())
        .sum::<usize>();
    let swatch_count = orphan_singles.len()
        + orphan_packs
            .iter()
            .map(|pack| pack.entries.len())
            .sum::<usize>()
        + mixed_dead_count;
    let single_bytes = orphan_singles.iter().try_fold(0u64, |total, id| {
        let size = fs::metadata(
            find_single_swatch_path(root, id).ok_or_else(|| format!("missing swatch: {id}"))?,
        )
        .map_err(display)?
        .len();
        total
            .checked_add(size)
            .ok_or_else(|| "swatch size total overflow".to_owned())
    })?;
    let old_pack_bytes =
        orphan_packs
            .iter()
            .chain(mixed_packs.iter())
            .try_fold(0u64, |total, pack| {
                total
                    .checked_add(pack.byte_length)
                    .ok_or_else(|| "swatch size total overflow".to_owned())
            })?;
    let replacement_bytes = if mixed_live_swatches.is_empty() {
        0
    } else {
        let (replacement_id, replacement_size) =
            swatches::consolidated_pack_size(root, &mixed_live_swatches)?;
        if packs.iter().any(|pack| pack.id == replacement_id) {
            0
        } else {
            replacement_size
        }
    };
    let byte_length = single_bytes
        .checked_add(old_pack_bytes)
        .and_then(|total| total.checked_sub(replacement_bytes))
        .ok_or_else(|| "swatch size total overflow".to_owned())?;
    let fingerprint_payload = serde_json::to_vec(&serde_json::json!({
        "singles": &orphan_singles,
        "packs": orphan_packs.iter().map(|pack| (&pack.id, &pack.entries, pack.byte_length)).collect::<Vec<_>>(),
        "mixed_packs": mixed_packs.iter().map(|pack| (&pack.id, &pack.entries, pack.byte_length)).collect::<Vec<_>>(),
        "mixed_live_swatches": &mixed_live_swatches,
        "mixed_dead_swatches": &mixed_dead_swatches,
    }))
    .map_err(display)?;
    let fingerprint = swatch_id("swatch-prune-plan", &fingerprint_payload);
    Ok(SwatchPrunePlan {
        fingerprint,
        singles: orphan_singles,
        packs: orphan_packs,
        mixed_packs,
        mixed_live_swatches,
        mixed_dead_swatches,
        swatch_count,
        byte_length,
    })
}

fn prepare_swatch_consolidation(root: &Path, ids: &[String]) -> Result<String, String> {
    let mut writer = swatches::Writer::new_prepared(root)?;
    for id in ids {
        writer.copy_existing(id)?;
    }
    writer.finish_prepared()
}

fn swatch_kind_for_trace(root: &Path, id: &str) -> Result<Option<String>, String> {
    if let Some(kind) = swatches::packed_swatch_kind(root, id)? {
        return Ok(Some(kind));
    }
    let mut paths = Vec::new();
    if let Some(path) = find_single_swatch_path(root, id) {
        paths.push(path);
    }
    paths.push(root.join("objects").join(&id[..2]).join(&id[2..]));
    for path in paths {
        let metadata = match fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() => metadata,
            Ok(_) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(display(error)),
        };
        let mut header = [0u8; 4];
        let mut file = fs::File::open(&path).map_err(display)?;
        let count = file.read(&mut header).map_err(display)?;
        if count == 4 && &header == b"PWT\x01" {
            return Ok(Some("pattern".into()));
        }
        if count > 0 && header[0] == b'{' && metadata.len() <= 1024 * 1024 {
            let bytes = fs::read(&path).map_err(display)?;
            if serde_json::from_slice::<Revision>(&bytes).is_ok() {
                return Ok(Some("revision".into()));
            }
        }
        return Ok(Some("file".into()));
    }
    Ok(None)
}

fn collect_metadata_references(
    root: &Path,
    swatch_ids: &mut BTreeSet<String>,
    workloom_paths: &mut BTreeSet<PathBuf>,
) -> Result<(), String> {
    let mut directories = vec![root.to_path_buf()];
    while let Some(directory) = directories.pop() {
        for item in fs::read_dir(&directory).map_err(display)? {
            let item = item.map_err(display)?;
            let file_type = item.file_type().map_err(display)?;
            let name = item.file_name();
            if file_type.is_dir() {
                if matches!(name.to_str(), Some("swatches" | "objects" | "locks")) {
                    continue;
                }
                directories.push(item.path());
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            let path = item.path();
            if name == "threads" {
                continue;
            }
            if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
                if name == "loom-state.json" {
                    let state = read_workloom_state(&directory)?;
                    if let Some(revision) = state.revision {
                        swatch_ids.insert(revision);
                    }
                    collect_json_swatch_ids(
                        &serde_json::to_value(state.pending_changes).map_err(display)?,
                        swatch_ids,
                    );
                }
                continue;
            }
            let bytes = fs::read(&path).map_err(display)?;
            let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| {
                format!(
                    "cannot safely prune swatches: invalid metadata {}: {error}",
                    path.display()
                )
            })?;
            collect_json_swatch_ids(&value, swatch_ids);
            if path
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name == "worklooms")
            {
                if let Ok(record) = serde_json::from_value::<WorkloomRecord>(value.clone()) {
                    workloom_paths.insert(PathBuf::from(record.path));
                    if let Some(archive_path) = record.archive_path {
                        workloom_paths.insert(PathBuf::from(archive_path));
                    }
                }
            }
        }
    }
    Ok(())
}

fn collect_json_swatch_ids(value: &serde_json::Value, ids: &mut BTreeSet<String>) {
    match value {
        serde_json::Value::String(value)
            if value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
        {
            ids.insert(value.clone());
        }
        serde_json::Value::Array(values) => {
            for value in values {
                collect_json_swatch_ids(value, ids);
            }
        }
        serde_json::Value::Object(values) => {
            for value in values.values() {
                collect_json_swatch_ids(value, ids);
            }
        }
        _ => {}
    }
}

fn recover_swatch_prune(root: &Path) -> Result<bool, String> {
    let path = root.join("pending-swatch-prune.json");
    if !path.exists() {
        return Ok(false);
    }
    let pending: PendingSwatchPrune =
        serde_json::from_slice(&fs::read(&path).map_err(display)?).map_err(display)?;
    complete_swatch_prune(root, &pending)?;
    Ok(true)
}

fn discard_unpublished_swatch_preparations(root: &Path) -> Result<usize, String> {
    let swatches = root.join("swatches");
    if !swatches.is_dir() {
        return Ok(0);
    }
    let mut removed = 0;
    for item in fs::read_dir(&swatches).map_err(display)? {
        let item = item.map_err(display)?;
        let name = item.file_name();
        let name = name.to_string_lossy();
        if (name.starts_with(".swatch-prepared-") || name.starts_with(".swatch-preparing-"))
            && name.ends_with(".tmp")
        {
            fs::remove_file(item.path()).map_err(display)?;
            removed += 1;
        }
    }
    if removed > 0 {
        sync_directory(&swatches)?;
    }
    Ok(removed)
}

fn complete_swatch_prune(root: &Path, pending: &PendingSwatchPrune) -> Result<(), String> {
    for pack_id in &pending.new_packs {
        swatches::publish_prepared_pack(root, pack_id)?;
        crashpoint("swatch-prune-replacement-published");
    }
    for pack_id in &pending.packs {
        swatches::remove_pack_from_map(root, pack_id)?;
        crashpoint("swatch-prune-pack-unmapped");
        let path = root.join("swatches").join(format!("{pack_id}.pws"));
        match fs::remove_file(&path) {
            Ok(()) => sync_directory(path.parent().ok_or("swatch pack has no parent")?)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(display(error)),
        }
        crashpoint("swatch-prune-pack-removed");
    }
    let mut synced_shards = BTreeSet::new();
    for id in &pending.singles {
        let Some(path) = find_single_swatch_path(root, id) else {
            continue;
        };
        match fs::remove_file(&path) {
            Ok(()) => {
                synced_shards.insert(
                    path.parent()
                        .ok_or("single swatch has no shard")?
                        .to_path_buf(),
                );
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(display(error)),
        }
    }
    for shard in synced_shards {
        sync_directory(&shard)?;
    }
    crashpoint("swatch-prune-singles-removed");
    let event = serde_json::json!({
        "schema_version":1,
        "operation":"swatch-prune",
        "fingerprint":pending.fingerprint,
        "swatch_count":pending.swatch_count,
        "pack_count":pending.packs.len(),
        "byte_length":pending.byte_length,
        "timestamp":pending.timestamp
    });
    write_seam_event(root, &event)?;
    crashpoint("swatch-prune-seam-written");
    let path = root.join("pending-swatch-prune.json");
    fs::remove_file(&path).map_err(display)?;
    sync_directory(root)?;
    Ok(())
}

fn verify(cwd: &Path) -> Result<(), String> {
    let root = repo(cwd)?;
    let checked = verify_root(&root)?;
    println!(
        "Verified {checked} individual Patchwork records, packed swatches, threads, and pending changes"
    );
    Ok(())
}

fn verify_root(root: &Path) -> Result<usize, String> {
    for journal in [
        "pending-record.json",
        "pending-include.json",
        "pending-include-undo.json",
        "pending-thread-create.json",
        "pending-thread-create-undo.json",
        "pending-loom-update.json",
        "pending-move.json",
        "pending-loom-mark.json",
        "pending-loom-mark-undo.json",
        "stitch-checks/pending-stitch-policy.json",
        "pending-loom-mark-restore.json",
        "pending-workloom-lifecycle.json",
        "pending-trial-loom.json",
        "pending-swatch-prune.json",
        "adapters/git/export-journal.json",
    ] {
        if root.join(journal).exists() {
            return Err(format!(
                "interrupted operation found in {journal}; run 'patchwork recover' first"
            ));
        }
    }
    let control_root = workloom_control_root(root)?;
    if fs::canonicalize(&control_root).map_err(display)?
        != fs::canonicalize(root).map_err(display)?
        && control_root
            .join("pending-workloom-lifecycle.json")
            .exists()
    {
        return Err(
            "interrupted Workloom archive or restore found in the shared Patchwork store; run 'patchwork recover' first".into(),
        );
    }
    let mut checked = 0usize;
    checked += loom_coordination::verify(&control_root)?;
    let draft_directory = ensure_weave_drafts_dir(root, false)?;
    if draft_directory.is_dir() {
        let mut draft_count = 0usize;
        for entry in fs::read_dir(&draft_directory).map_err(display)? {
            let entry = entry.map_err(display)?;
            if entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                let id = entry
                    .path()
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .ok_or("invalid weave draft filename")?
                    .to_owned();
                read_weave_resolution_draft(root, &id)?;
                draft_count += 1;
            }
        }
        if draft_count > MAX_WEAVE_DRAFTS {
            return Err(format!(
                "weave draft storage exceeds the {MAX_WEAVE_DRAFTS}-draft limit"
            ));
        }
        checked += draft_count;
    }
    for single_root in [root.join("swatches/singles"), root.join("objects")] {
        if !single_root.is_dir() {
            continue;
        }
        for shard in fs::read_dir(&single_root).map_err(display)? {
            let shard = shard.map_err(display)?;
            if !shard.file_type().map_err(display)?.is_dir() {
                continue;
            }
            for item in fs::read_dir(shard.path()).map_err(display)? {
                let item = item.map_err(display)?;
                let id = format!(
                    "{}{}",
                    shard.file_name().to_string_lossy(),
                    item.file_name().to_string_lossy()
                );
                let stored = fs::read(item.path()).map_err(display)?;
                if id.len() != 64 {
                    return Err(format!("invalid swatch path: {id}"));
                }
                let (bytes, _) = decode_single_swatch_payload(&id, &stored)?;
                let is_revision = if let Ok(mut r) = serde_json::from_slice::<Revision>(&bytes) {
                    let embedded_id = r.id.clone();
                    r.id.clear();
                    embedded_id == id
                        && r.format == FORMAT
                        && swatch_id("revision", &revision_identity_bytes(&r).map_err(display)?)
                            == id
                } else {
                    false
                };
                let is_pattern =
                    decode_pattern_swatch(&bytes).is_ok() && swatch_id("pattern", &bytes) == id;
                if !is_revision
                    && !is_pattern
                    && swatch_id("file", &bytes) != id
                    && swatch_id("symlink", &bytes) != id
                {
                    return Err(format!("swatch hash mismatch: {id}"));
                }
                checked += 1;
            }
        }
    }
    checked += swatches::verify_packs(root)?;
    let mut pending = Vec::new();
    for item in fs::read_dir(root.join("threads")).map_err(display)? {
        let item = item.map_err(display)?;
        let value = fs::read_to_string(item.path()).map_err(display)?;
        if !value.trim().is_empty() {
            pending.push(value.trim().to_owned());
        }
    }
    pending.extend(exchange_peers::all_exchange_tips(root)?);
    if let Some(revision) = loom_revision(root)? {
        pending.push(revision);
    }
    for (path, entry) in read_pending_changes(root)?.entries {
        validate_repo_path(&path)?;
        verify_swatch(root, &entry.file_id, &entry.kind)?;
        let _ = path;
    }
    for item in fs::read_dir(root.join("loom-marks")).map_err(display)? {
        let item = item.map_err(display)?;
        if !item.file_type().map_err(display)?.is_file() {
            continue;
        }
        let loom_mark_path = item.path();
        let id = loom_mark_path
            .file_stem()
            .and_then(|name| name.to_str())
            .ok_or("invalid loom-mark filename")?
            .to_owned();
        read_loom_mark(root, &id)?;
    }
    stitch_checks::verify(root)?;
    let mut visited = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id.clone()) {
            continue;
        }
        let bytes = get_swatch(root, &id)?;
        let mut revision: Revision = serde_json::from_slice(&bytes)
            .map_err(|_| format!("thread points to non-revision swatch: {id}"))?;
        if revision.format != FORMAT || revision.id != id {
            return Err(format!("invalid revision metadata: {id}"));
        }
        let canonical_id = {
            revision.id.clear();
            swatch_id(
                "revision",
                &revision_identity_bytes(&revision).map_err(display)?,
            )
        };
        if canonical_id != id {
            return Err(format!("revision hash mismatch: {id}"));
        }
        let pattern = read_pattern_swatch(root, &revision.pattern_id)?;
        if pattern.len() != revision.path_count {
            return Err(format!("revision path count mismatch: {id}"));
        }
        pending.extend(revision.parents);
    }
    Ok(checked)
}
fn verify_swatch(repo: &Path, id: &str, kind: &str) -> Result<(), String> {
    if (kind == "file" || kind == "symlink") && swatches::verify_packed_swatch(repo, id, kind)? {
        return Ok(());
    }
    let bytes = get_swatch(repo, id)?;
    if kind == "pattern" {
        if swatch_id("pattern", &bytes) != id {
            return Err(format!("pattern hash mismatch: {id}"));
        }
        let pattern = decode_pattern_swatch(&bytes)?;
        for (path, entry) in &pattern {
            validate_repo_path(path)?;
            verify_swatch(repo, &entry.file_id, &entry.kind)?;
        }
        return Ok(());
    }
    if kind == "file" || kind == "symlink" {
        if swatch_id(kind, &bytes) != id {
            return Err(format!("file hash mismatch: {id}"));
        }
        return Ok(());
    }
    let mut revision: Revision = serde_json::from_slice(&bytes).map_err(display)?;
    if revision.id != id || revision.format != FORMAT {
        return Err(format!("invalid revision metadata: {id}"));
    }
    revision.id.clear();
    if swatch_id(
        "revision",
        &revision_identity_bytes(&revision).map_err(display)?,
    ) != id
    {
        return Err(format!("revision hash mismatch: {id}"));
    }
    Ok(())
}
fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    atomic_write_internal(path, bytes, None)
}

fn atomic_write_set(entries: &[(PathBuf, Vec<u8>)], crash_prefix: &str) -> Result<(), String> {
    if entries.is_empty() {
        return Ok(());
    }
    let mut destinations = BTreeSet::new();
    let mut staged: Vec<(PathBuf, PathBuf, bool)> = Vec::with_capacity(entries.len());
    let result = (|| {
        for (destination, bytes) in entries {
            if !destinations.insert(destination.clone()) {
                return Err(format!(
                    "atomic metadata set contains duplicate destination: {}",
                    destination.display()
                ));
            }
            let parent = destination.parent().ok_or("path has no parent")?;
            fs::create_dir_all(parent).map_err(display)?;
            let temporary =
                parent.join(format!(".tmp-{}-{}", process::id(), temporary_file_nonce()));
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .map_err(display)?;
            staged.push((temporary.clone(), destination.clone(), false));
            if io_fault_matches(Some(crash_prefix), "write") {
                let partial_length = bytes.len() / 2;
                file.write_all(&bytes[..partial_length]).map_err(display)?;
                file.flush().map_err(display)?;
                return Err(injected_io_failure(
                    crash_prefix,
                    "write",
                    "injected filesystem write failure",
                ));
            }
            file.write_all(bytes).map_err(display)?;
            if io_fault_matches(Some(crash_prefix), "file-sync") {
                return Err(injected_io_failure(
                    crash_prefix,
                    "file-sync",
                    "injected filesystem file-sync failure",
                ));
            }
            let sync_started = Instant::now();
            let sync_result = file.sync_all();
            trace_durability_sync("atomic-file", sync_started.elapsed());
            sync_result.map_err(display)?;
        }

        let mut parents = BTreeSet::new();
        for (index, (temporary, destination, published)) in staged.iter_mut().enumerate() {
            fs::rename(&*temporary, &*destination).map_err(display)?;
            *published = true;
            parents.insert(
                destination
                    .parent()
                    .ok_or("path has no parent")?
                    .to_path_buf(),
            );
            crashpoint(&format!("{crash_prefix}-published-{}", index + 1));
        }
        for parent in parents {
            if io_fault_matches(Some(crash_prefix), "parent-sync") {
                return Err(injected_post_publication_io_failure(
                    crash_prefix,
                    "parent-sync",
                ));
            }
            sync_directory(&parent)?;
        }
        crashpoint(&format!("{crash_prefix}-directory-sync"));
        Ok(())
    })();
    if result.is_err() {
        for (temporary, _, published) in staged {
            if !published {
                let _ = fs::remove_file(temporary);
            }
        }
    }
    result
}

fn atomic_write_with_io_fault(path: &Path, bytes: &[u8], fault_prefix: &str) -> Result<(), String> {
    atomic_write_internal(path, bytes, Some(fault_prefix))
}

fn atomic_write_internal(
    path: &Path,
    bytes: &[u8],
    fault_prefix: Option<&str>,
) -> Result<(), String> {
    let parent = path.parent().ok_or("path has no parent")?;
    fs::create_dir_all(parent).map_err(display)?;
    let temp = parent.join(format!(".tmp-{}-{}", process::id(), temporary_file_nonce()));
    let mut created_temp = false;
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(display)?;
        created_temp = true;
        if io_fault_matches(fault_prefix, "write") {
            let partial_length = bytes.len() / 2;
            file.write_all(&bytes[..partial_length]).map_err(display)?;
            file.flush().map_err(display)?;
            return Err(injected_io_failure(
                fault_prefix.unwrap(),
                "write",
                "injected filesystem write failure",
            ));
        }
        file.write_all(bytes).map_err(display)?;
        if io_fault_matches(fault_prefix, "file-sync") {
            return Err(injected_io_failure(
                fault_prefix.unwrap(),
                "file-sync",
                "injected filesystem file-sync failure",
            ));
        }
        let sync_started = Instant::now();
        let sync_result = file.sync_all();
        trace_durability_sync("atomic-file", sync_started.elapsed());
        sync_result.map_err(display)?;
        if io_fault_matches(fault_prefix, "before-publish") {
            return Err(format!(
                "injected filesystem failure at {}-before-publish",
                fault_prefix.unwrap()
            ));
        }
        fs::rename(&temp, path).map_err(display)?;
        if io_fault_matches(fault_prefix, "parent-sync") {
            return Err(injected_post_publication_io_failure(
                fault_prefix.unwrap(),
                "parent-sync",
            ));
        }
        sync_directory(parent)?;
        Ok(())
    })();
    if result.is_err() && created_temp {
        // A failed write or rename must not leave an abandoned temporary file.
        // If the rename already succeeded, this path no longer exists; the
        // published destination remains available for journal recovery.
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(unix)]
fn injected_storage_full_error() -> std::io::Error {
    std::io::Error::from_raw_os_error(libc::ENOSPC)
}

#[cfg(windows)]
fn injected_storage_full_error() -> std::io::Error {
    std::io::Error::from_raw_os_error(112)
}

#[cfg(not(any(unix, windows)))]
fn injected_storage_full_error() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Other, "simulated storage exhaustion")
}

fn injected_io_failure(prefix: &str, boundary: &str, default_message: &str) -> String {
    if env::var("PATCHWORK_IO_FAIL_KIND").ok().as_deref() == Some("storage-full") {
        format!(
            "injected filesystem storage-full failure at {prefix}-{boundary}: {}",
            display(injected_storage_full_error())
        )
    } else {
        format!("{default_message} at {prefix}-{boundary}")
    }
}

fn injected_post_publication_io_failure(prefix: &str, boundary: &str) -> String {
    if env::var("PATCHWORK_IO_FAIL_KIND").ok().as_deref() == Some("storage-full") {
        format!(
            "injected filesystem storage-full failure at {prefix}-{boundary} after publication: {}",
            display(injected_storage_full_error())
        )
    } else {
        format!("injected filesystem failure at {prefix}-{boundary} after publication")
    }
}

fn io_fault_matches(prefix: Option<&str>, boundary: &str) -> bool {
    prefix.is_some_and(|prefix| {
        env::var("PATCHWORK_IO_FAIL_AT").ok().as_deref() == Some(&format!("{prefix}-{boundary}"))
    })
}

#[cfg(debug_assertions)]
fn crashpoint(name: &str) {
    if env::var("PATCHWORK_CRASH_AT").ok().as_deref() == Some(name) {
        process::exit(86);
    }
}
#[cfg(not(debug_assertions))]
fn crashpoint(_: &str) {}
#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    fs::metadata(path)
        .map(|metadata| is_executable_metadata(&metadata))
        .unwrap_or(false)
}
#[cfg(not(unix))]
fn is_executable(_: &Path) -> bool {
    false
}
#[cfg(unix)]
fn is_executable_metadata(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}
#[cfg(not(unix))]
fn is_executable_metadata(_: &fs::Metadata) -> bool {
    false
}
fn display(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weave_draft_bounds_aggregate_replacement_text_before_serializing() {
        let hunk_ids: Vec<_> = (0..5).map(|index| format!("hunk-{index}")).collect();
        let hunk_choices = hunk_ids
            .iter()
            .map(|id| {
                (
                    id.clone(),
                    format!("text:{}", "x".repeat(MAX_WEAVE_DRAFT_TEXT_BYTES)),
                )
            })
            .collect();
        let draft = WeaveResolutionDraft {
            schema_version: 1,
            id: "a".repeat(64),
            source_thread: "source".into(),
            target_thread: "target".into(),
            base_revision: None,
            workloom_revision: None,
            thread_revision: "b".repeat(64),
            conflicts: vec![WeaveResolutionDraftConflict {
                path: "file.txt".into(),
                hunk_ids,
            }],
            path_resolutions: BTreeMap::new(),
            hunk_resolutions: BTreeMap::from([("file.txt".into(), hunk_choices)]),
            created_at: 1,
            updated_at: 1,
        };
        assert!(validate_weave_resolution_draft(&draft)
            .unwrap_err()
            .contains("aggregate replacement text limit"));
    }

    fn put_single_swatch_with_candidate_compression(
        root: &Path,
        kind: &str,
        bytes: &[u8],
    ) -> String {
        let id = swatch_id(kind, bytes);
        let path = single_swatch_path(root, &id);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        atomic_write(
            &path,
            &encode_single_swatch_payload_with_policy(kind, bytes, true, false).unwrap(),
        )
        .unwrap();
        id
    }

    #[test]
    fn default_single_swatch_writes_remain_raw() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let bytes = b"text that is highly compressible\n".repeat(1024);
        let id = put_swatch(&root, "file", &bytes).unwrap();
        let stored = fs::read(find_single_swatch_path(&root, &id).unwrap()).unwrap();

        assert_eq!(stored, bytes);
        assert_eq!(swatch_id("file", &bytes), id);
        assert_eq!(get_swatch(&root, &id).unwrap(), bytes);
    }

    #[test]
    fn eligible_single_swatches_compress_without_changing_content_identity() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let bytes = b"agent-authored source line\n".repeat(1024);
        let id = put_single_swatch_with_candidate_compression(&root, "file", &bytes);
        let stored = fs::read(find_single_swatch_path(&root, &id).unwrap()).unwrap();

        assert!(stored.starts_with(SINGLE_SWATCH_COMPRESSION_MAGIC));
        assert!(stored.len() < bytes.len() / 2);
        assert_eq!(swatch_id("file", &bytes), id);
        assert_eq!(get_swatch(&root, &id).unwrap(), bytes);
        verify_swatch(&root, &id, "file").unwrap();
        assert_eq!(verify_root(&root).unwrap(), 1);
    }

    #[test]
    fn incompressible_small_single_swatches_remain_raw() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let mut state = 0x9e37_79b9_u32;
        let bytes = (0..4096)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect::<Vec<_>>();
        let id = put_single_swatch_with_candidate_compression(&root, "file", &bytes);
        let stored = fs::read(find_single_swatch_path(&root, &id).unwrap()).unwrap();

        assert_eq!(stored, bytes);
        assert_eq!(get_swatch(&root, &id).unwrap(), bytes);
        verify_swatch(&root, &id, "file").unwrap();
    }

    #[test]
    fn small_compressible_swatches_use_the_smaller_zstandard_envelope() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let bytes = b"short repeated text\n".repeat(200);
        assert!(bytes.len() <= SINGLE_SWATCH_MIN_SAVED_BYTES);
        let id = put_single_swatch_with_candidate_compression(&root, "file", &bytes);
        let stored = fs::read(find_single_swatch_path(&root, &id).unwrap()).unwrap();

        assert!(stored.starts_with(SINGLE_SWATCH_COMPRESSION_MAGIC));
        assert!(stored.len() < bytes.len());
        assert_eq!(get_swatch(&root, &id).unwrap(), bytes);
    }

    #[test]
    fn corrupt_compressed_single_swatch_fails_integrity_checks() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let bytes = b"repeatable payload\n".repeat(1024);
        let id = put_single_swatch_with_candidate_compression(&root, "file", &bytes);
        let path = find_single_swatch_path(&root, &id).unwrap();
        let mut stored = fs::read(&path).unwrap();
        assert!(stored.starts_with(SINGLE_SWATCH_COMPRESSION_MAGIC));
        *stored.last_mut().unwrap() ^= 0x80;
        fs::write(path, stored).unwrap();

        assert!(get_swatch(&root, &id).is_err());
        assert!(verify_root(&root).is_err());
    }

    #[test]
    fn raw_single_swatches_from_format_eleven_migrate_and_remain_readable() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let bytes = b"legacy raw file payload\n".repeat(128);
        let id = swatch_id("file", &bytes);
        put_swatch_at(&root, &id, &bytes).unwrap();
        let marker_path = root.join("format.json");
        let mut marker: serde_json::Value =
            serde_json::from_slice(&fs::read(&marker_path).unwrap()).unwrap();
        marker["format_version"] = serde_json::json!(11);
        fs::write(&marker_path, serde_json::to_vec_pretty(&marker).unwrap()).unwrap();

        assert_eq!(repo(directory.path()).unwrap(), root);

        let upgraded: serde_json::Value =
            serde_json::from_slice(&fs::read(&marker_path).unwrap()).unwrap();
        assert_eq!(upgraded["format_version"], 12);
        assert_eq!(
            fs::read(find_single_swatch_path(&root, &id).unwrap()).unwrap(),
            bytes
        );
        assert_eq!(get_swatch(&root, &id).unwrap(), bytes);
        verify_swatch(&root, &id, "file").unwrap();
    }

    #[test]
    fn patch_piece_vocabulary_migrates_pending_record_and_is_restart_safe() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let mut marker: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("format.json")).unwrap()).unwrap();
        marker["native_vocabulary_version"] = serde_json::json!(10);
        atomic_write(
            &root.join("format.json"),
            &serde_json::to_vec_pretty(&marker).unwrap(),
        )
        .unwrap();
        let pending_path = root.join("pending-record.json");
        atomic_write(
            &pending_path,
            br#"{"thread":"weft","revision":"revision-id","change_id":"piece-id","previous_revision":null,"pending_changes":{"entries":{},"removals":[]},"pending_changes_id":"pending-id","message":"saved","operation":"record","check_runs":[]}"#,
        )
        .unwrap();

        migrate_piece_vocabulary(&root).unwrap();
        migrate_piece_vocabulary(&root).unwrap();

        let migrated: serde_json::Value =
            serde_json::from_slice(&fs::read(&pending_path).unwrap()).unwrap();
        assert_eq!(migrated["piece_id"], "piece-id");
        assert!(migrated.get("change_id").is_none());
        assert_eq!(
            migrated["pending_changes"]["entries"],
            serde_json::json!({})
        );
        let marker: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("format.json")).unwrap()).unwrap();
        assert_eq!(
            marker["native_vocabulary_version"],
            PIECE_VOCABULARY_VERSION
        );
    }

    #[test]
    fn legacy_revision_field_keeps_its_identity_and_reads_as_a_patch_piece() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let mut revision = Revision {
            format: FORMAT,
            id: String::new(),
            piece_id: "legacy-piece-id".into(),
            parents: Vec::new(),
            pattern_id: "pattern-id".into(),
            path_count: 0,
            message: "legacy revision".into(),
            timestamp: 1,
            credit: None,
        };
        assert_eq!(
            revision_identity_bytes(&revision).unwrap(),
            format!(
                r#"{{"format":{},"id":"","change_id":"legacy-piece-id","parents":[],"pattern_id":"pattern-id","path_count":0,"message":"legacy revision","timestamp":1}}"#,
                FORMAT
            )
            .as_bytes()
        );
        revision.id = swatch_id("revision", &revision_identity_bytes(&revision).unwrap());
        let id = revision.id.clone();
        let mut legacy = serde_json::to_value(&revision).unwrap();
        let piece_id = legacy.as_object_mut().unwrap().remove("piece_id").unwrap();
        legacy["change_id"] = piece_id;
        put_swatch_at(&root, &id, &serde_json::to_vec(&legacy).unwrap()).unwrap();

        verify_swatch(&root, &id, "revision").unwrap();
        let decoded: Revision = serde_json::from_value(legacy).unwrap();
        assert_eq!(decoded.id, id);
        assert_eq!(decoded.piece_id, "legacy-piece-id");
    }

    #[test]
    fn initialized_swatch_shard_fanout_avoids_only_redundant_parent_sync() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();

        let width = single_swatch_shard_width();
        let singles = root.join("swatches/singles");
        assert!(swatch_shards_were_precreated(&root));
        for shard in 0..16usize.pow(width as u32) {
            assert!(singles.join(format!("{shard:0width$x}")).is_dir());
        }
        assert!(!SwatchBatch::new(&root).sync_singles_root);

        let content = b"fresh shard content";
        let file_id = swatch_id("file", content);
        let missing_shard = singles.join(&file_id[..width]);
        fs::remove_dir(missing_shard).unwrap();
        let mut batch = SwatchBatch::new(&root);
        batch.put("file", content).unwrap();
        assert!(batch.sync_singles_root);
        drop(batch);

        let format_path = root.join("format.json");
        let mut marker: serde_json::Value =
            serde_json::from_slice(&fs::read(&format_path).unwrap()).unwrap();
        marker.as_object_mut().unwrap().remove("swatch_shard_width");
        fs::write(&format_path, serde_json::to_vec(&marker).unwrap()).unwrap();
        assert!(!swatch_shards_were_precreated(&root));
        assert!(SwatchBatch::new(&root).sync_singles_root);
    }

    #[test]
    fn swatch_sync_worker_count_stays_bounded_and_can_be_profiled() {
        assert_eq!(swatch_sync_worker_count(None, 12).unwrap(), 12);
        assert_eq!(swatch_sync_worker_count(None, 40).unwrap(), 32);
        assert_eq!(swatch_sync_worker_count(None, 5).unwrap(), 5);
        assert_eq!(swatch_sync_worker_count(Some("16"), 12).unwrap(), 12);
        assert_eq!(swatch_sync_worker_count(Some("32"), 5).unwrap(), 5);
        assert!(swatch_sync_worker_count(Some("0"), 12).is_err());
        assert!(swatch_sync_worker_count(Some("33"), 12).is_err());
        assert!(swatch_sync_worker_count(Some("many"), 12).is_err());
    }

    #[test]
    fn experimental_swatch_pack_threshold_accepts_only_supported_sizes() {
        assert_eq!(parse_new_swatch_pack_threshold(None).unwrap(), 64 * 1024);
        assert_eq!(
            parse_new_swatch_pack_threshold(Some("4096")).unwrap(),
            4 * 1024
        );
        assert_eq!(
            parse_new_swatch_pack_threshold(Some("16384")).unwrap(),
            16 * 1024
        );
        assert_eq!(
            parse_new_swatch_pack_threshold(Some("65536")).unwrap(),
            64 * 1024
        );
        assert!(parse_new_swatch_pack_threshold(Some("1000")).is_err());
        assert!(parse_new_swatch_pack_threshold(Some("invalid")).is_err());
    }

    #[test]
    fn workloom_source_reuse_setting_defaults_on_and_accepts_explicit_modes() {
        assert!(parse_workloom_source_reuse_setting(None).unwrap());
        assert!(parse_workloom_source_reuse_setting(Some("on")).unwrap());
        assert!(!parse_workloom_source_reuse_setting(Some("off")).unwrap());
        assert!(parse_workloom_source_reuse_setting(Some("enabled")).is_err());
    }

    #[test]
    fn durability_trace_groups_directories_by_patchwork_role() {
        assert_eq!(
            durability_directory_kind(Path::new(".patchwork/threads")),
            "directory-threads"
        );
        assert_eq!(
            durability_directory_kind(Path::new(".patchwork/seams")),
            "directory-seams"
        );
        assert_eq!(
            durability_directory_kind(Path::new(".patchwork/swatches/packs")),
            "directory-swatch-packs"
        );
        assert_eq!(
            durability_directory_kind(Path::new(".patchwork/swatches/singles/ab")),
            "directory-swatch-shard"
        );
        assert_eq!(
            durability_directory_kind(Path::new(".patchwork")),
            "directory-patchwork-root"
        );
    }

    #[test]
    fn native_command_inventory_uses_patchwork_vocabulary() {
        let document = capabilities_document();
        let vocabulary = document["cli"]["native_vocabulary"].as_object().unwrap();
        assert_eq!(
            vocabulary.get("workloom").and_then(|name| name.as_str()),
            Some("isolated task environment"),
            "Workloom is the canonical name for an isolated task environment"
        );
        for competing_name in ["workthread", "workthreads", "worktree", "checkout"] {
            assert!(
                !vocabulary.contains_key(competing_name),
                "non-canonical isolated-environment name in native vocabulary: {competing_name}"
            );
        }
        for native_name in [
            "workloom",
            "thread",
            "record",
            "weave",
            "trial_loom",
            "loom_mark",
            "patchworkignore",
            "stitch",
        ] {
            assert!(
                vocabulary.contains_key(native_name),
                "missing {native_name}"
            );
        }
        let commands = document["commands"].as_array().unwrap();
        assert!(!commands.iter().any(|command| command["name"] == "check"));
        assert!(commands.iter().any(|command| command["name"] == "piece"));
        assert!(!commands.iter().any(|command| command["name"] == "change"));
        assert!(commands.iter().any(|command| command["name"] == "seam"));
        assert!(!commands
            .iter()
            .any(|command| command["name"] == "operation"));
        assert!(commands
            .iter()
            .any(|command| command["name"] == "loom mark"));
        let swatch_command = commands
            .iter()
            .find(|command| command["name"] == "swatch")
            .expect("swatch commands are available");
        assert!(swatch_command["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|action| action == "bundle create"));
        assert!(!commands.iter().any(|command| command["name"] == "backup"));
        let git_boundary = commands
            .iter()
            .find(|command| command["name"] == "migrate git")
            .expect("Git interoperability is explicitly scoped");
        assert_eq!(git_boundary["interface"], "Git interoperability boundary");

        let reserved = [
            "change",
            "changes",
            "branch",
            "branches",
            "commit",
            "commits",
            "worktree",
            "worktrees",
            "checkout",
            "merge",
            "rebase",
            "rebases",
            "stash",
            "stashes",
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
            "remote",
            "remotes",
            "clone",
            "clones",
            "fetch",
            "fetches",
            "pull",
            "pulls",
            "push",
            "pushes",
            "upstream",
            "upstreams",
            "tracking",
            "reset",
            "resets",
            "cherry-pick",
            "fast-forward",
        ];
        for command in commands {
            if command["name"] == "migrate git" {
                continue;
            }
            let native_name = command["name"]
                .as_str()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let name_tokens = native_name
                .split(|character: char| !character.is_ascii_alphanumeric())
                .collect::<Vec<_>>();
            for term in reserved {
                let contains_term = if term.contains('-') {
                    name_tokens
                        .windows(2)
                        .any(|pair| format!("{}-{}", pair[0], pair[1]) == term)
                } else {
                    name_tokens.contains(&term)
                };
                assert!(
                    !contains_term,
                    "Git-derived native command token '{term}' in: {native_name}"
                );
            }
            for action in command["actions"].as_array().into_iter().flatten() {
                let native_action = action.as_str().unwrap_or_default().to_ascii_lowercase();
                let action_tokens = native_action
                    .split(|character: char| !character.is_ascii_alphanumeric())
                    .collect::<Vec<_>>();
                for term in reserved {
                    let contains_term = if term.contains('-') {
                        action_tokens
                            .windows(2)
                            .any(|pair| format!("{}-{}", pair[0], pair[1]) == term)
                    } else {
                        action_tokens.contains(&term)
                    };
                    assert!(
                        !contains_term,
                        "Git-derived native action token '{term}' in: {native_action}"
                    );
                }
            }
        }
    }

    #[test]
    fn capabilities_report_stitch_check_resource_limit_semantics() {
        let capabilities = capabilities_document();
        let limits = &capabilities["features"]["stitch_check_resource_limits"];
        assert_eq!(
            capabilities["features"]["thread_exchange_protocol_versions"]
                ["offline_package_manifest"],
            1
        );
        assert_eq!(
            capabilities["features"]["thread_exchange_protocol_versions"]["peer_delta_manifest"],
            2
        );
        assert_eq!(
            capabilities["features"]["thread_exchange_protocol_versions"]
                ["peer_wants_haves_manifest"],
            3
        );
        assert_eq!(
            capabilities["features"]["thread_exchange_protocol_versions"]["coordination_manifest"],
            4
        );
        assert_eq!(
            capabilities["features"]["thread_exchange_missing_swatch_negotiation"],
            true
        );
        assert_eq!(
            capabilities["features"]["thread_exchange_protocol_versions"]["ssh_wire"],
            3
        );
        assert_eq!(
            capabilities["features"]["exchange_peer_thread_discovery_over_ssh"],
            true
        );
        assert_eq!(
            capabilities["features"]["exchange_thread_list_entry_limit"],
            10_000
        );
        assert_eq!(
            capabilities["features"]["exchange_thread_list_response_bytes"],
            1_048_576
        );
        assert_eq!(limits["cpu_time"]["supported_platforms"], "unix");
        assert_eq!(limits["cpu_time"]["scope"], "each process");
        assert_eq!(limits["memory"]["minimum_mib"], 64);
        assert_eq!(limits["memory"]["maximum_mib"], 65_536);
        assert_eq!(limits["memory"]["linux"]["kind"], "virtual-memory");
        assert_eq!(limits["memory"]["linux"]["scope"], "each process");
        assert_eq!(limits["memory"]["linux"]["enforcement"], "RLIMIT_AS");
        assert_eq!(limits["memory"]["macos"]["kind"], "resident-set-size");
        assert_eq!(
            limits["memory"]["macos"]["default_process_tree_limit_mib"],
            1024
        );
        assert_eq!(
            limits["memory"]["macos"]["aggregate_fanout_limit_mib"],
            4096
        );
        assert_eq!(limits["memory"]["windows"]["kind"], "committed-memory");
        assert_eq!(limits["memory"]["windows"]["scope"], "check process tree");
        assert_eq!(limits["memory"]["windows"]["enforcement"], "Job Object");
        assert_eq!(limits["memory"]["windows"]["minimum_version"], "Windows 8");
        assert_eq!(limits["memory"]["other_platforms"], "unsupported");
        assert!(capabilities["features"]["thread_exchange_over_ssh"]
            .as_bool()
            .unwrap());
        assert!(capabilities["features"]["thread_exchange_publish_over_ssh"]
            .as_bool()
            .unwrap());
        assert!(capabilities["features"]["thread_exchange_receive_over_ssh"]
            .as_bool()
            .unwrap());
        assert!(
            capabilities["features"]["thread_exchange_publish_incremental"]
                .as_bool()
                .unwrap()
        );
        assert!(
            capabilities["features"]["thread_exchange_receive_incremental"]
                .as_bool()
                .unwrap()
        );
        assert!(
            capabilities["features"]["thread_exchange_base_relative_incremental"]
                .as_bool()
                .unwrap()
        );
        assert!(
            capabilities["features"]["thread_exchange_missing_swatch_negotiation"]
                .as_bool()
                .unwrap()
        );
        assert!(
            capabilities["features"]["thread_exchange_publish_resumable"]
                .as_bool()
                .unwrap()
        );
        assert!(
            capabilities["features"]["thread_exchange_receive_resumable"]
                .as_bool()
                .unwrap()
        );
        assert_eq!(
            capabilities["features"]["thread_exchange_chunk_limit_bytes"],
            4 * 1024 * 1024
        );
        assert!(
            capabilities["features"]["thread_exchange_transfer_progress"]
                .as_bool()
                .unwrap()
        );
        assert!(
            !capabilities["features"]["thread_exchange_protocol_negotiation"]
                .as_bool()
                .unwrap()
        );
        assert!(!capabilities["features"]["peer_stitch_checks"]
            .as_bool()
            .unwrap());
        assert!(capabilities["features"]["weave_resolution_provenance"]
            .as_bool()
            .unwrap());
        assert!(
            !capabilities["features"]["weave_partial_conflict_publication"]
                .as_bool()
                .unwrap()
        );
        assert_eq!(
            capabilities["repository"]["swatch_compression"]["writer_codec"],
            "mixed"
        );
        assert_eq!(
            capabilities["repository"]["swatch_compression"]["single_swatch_writer_codec"],
            "raw"
        );
        assert_eq!(
            capabilities["repository"]["swatch_compression"]["packed_swatch_writer_codec"],
            "zstandard"
        );
        assert_eq!(
            capabilities["repository"]["swatch_compression"]["writer_level"],
            serde_json::Value::Null
        );
        assert_eq!(
            capabilities["release_support"]["runtime_verified_platforms"][0],
            "macos-arm64"
        );
        let contract = &capabilities["first_release_contract"];
        assert_eq!(contract["status"], "frozen-for-v1");
        assert_eq!(contract["platforms"][0], "macos-arm64");
        assert_eq!(
            contract["repository_format_read_guarantee"],
            serde_json::json!([10, 11, 12])
        );
        assert_eq!(contract["repository_format_write"], 12);
        assert_eq!(
            contract["agent_api_request_schema_versions"],
            serde_json::json!([1])
        );
        assert_eq!(
            contract["swatch_bundle_read_versions"],
            serde_json::json!([1, 2])
        );
        assert_eq!(
            contract["ssh_exchange_wire_protocol_versions"],
            serde_json::json!([3])
        );
        assert_eq!(contract["ssh_exchange_version_negotiation"], false);
        assert!(
            !capabilities["release_support"]["ci_configuration_is_runtime_evidence"]
                .as_bool()
                .unwrap()
        );
        assert_eq!(
            capabilities["resource_limits"]["api_request_bytes"],
            1_048_576
        );
        assert_eq!(
            capabilities["resource_limits"]["stitch_timeout_seconds"]["maximum"],
            3_600
        );
        assert_eq!(
            capabilities["resource_limits"]["repository_workload_envelope"],
            "approved-targets-not-measured"
        );
        let budgets = &capabilities["release_budget_targets"];
        assert_eq!(budgets["platform"], "macos-arm64");
        assert_eq!(budgets["acceptance_status"], "not-measured");
        assert_eq!(budgets["paired_regression_percent_max"], 25);
        assert_eq!(budgets["minimum_alternating_pairs_per_workload"], 20);
        assert_eq!(budgets["core_command_peak_rss_bytes_max"], 536_870_912u64);
        assert_eq!(
            budgets["blocking_check_process_tree_peak_rss_bytes_max"],
            1_073_741_824u64
        );
        assert_eq!(
            budgets["blocking_check_fanout_peak_rss_bytes_max"],
            4_294_967_296u64
        );
        assert_eq!(budgets["repository_logical_storage_ratio_max"], 1.5);
        assert_eq!(
            budgets["materialized_workloom_logical_storage_ratio_max"],
            1.1
        );
        assert_eq!(budgets["bundle_logical_size_ratio_max"], 1.5);
        assert_eq!(
            capabilities["resource_limits"]["core_command_peak_rss_bytes"]["target"],
            536_870_912u64
        );
        assert_eq!(
            capabilities["resource_limits"]["core_command_peak_rss_bytes"]["enforcement"],
            false
        );
    }

    #[test]
    fn native_persisted_record_fields_use_patchwork_vocabulary() {
        let revision = Revision {
            format: FORMAT,
            id: "swatch-id".into(),
            piece_id: "change-id".into(),
            parents: Vec::new(),
            pattern_id: "pattern-id".into(),
            path_count: 0,
            message: String::new(),
            timestamp: 0,
            credit: None,
        };
        let loom_mark = LoomMark {
            format: FORMAT,
            id: "loom_mark-id".into(),
            thread: "weft".into(),
            base_revision: None,
            pattern: Pattern::new(),
            pending_changes: PendingChanges::default(),
            message: String::new(),
            timestamp: 0,
        };
        let workloom = WorkloomRecord {
            schema_version: 1,
            id: "workloom-id".into(),
            name: "task".into(),
            path: String::new(),
            thread: "weft".into(),
            base_revision: None,
            created_at: 0,
            task_id: None,
            actor_id: None,
            archived: false,
            archive_path: None,
            archive_loom_mark: None,
            archived_at: None,
            pruned: false,
            pruned_at: None,
            last_workloom_lifecycle_seam_id: None,
        };
        let trial_loom = TrialLoomRecord {
            schema_version: 1,
            id: "trial-loom-id".into(),
            name: "trial".into(),
            source_thread: "weft".into(),
            base_revision: None,
            thread: "trial-weft".into(),
            workloom: "task".into(),
            path: String::new(),
            base_loom_mark: "loom_mark-id".into(),
            discard_loom_mark: Some("discard-loom_mark-id".into()),
            status: "active".into(),
            promoted_into: None,
            task_id: None,
            actor_id: None,
            created_at: 0,
            updated_at: 0,
        };
        let pending_record = PendingRecord {
            thread: "weft".into(),
            revision: "revision-id".into(),
            piece_id: "change-id".into(),
            previous_revision: None,
            pending_changes: PendingChanges::default(),
            pending_changes_id: "pending-id".into(),
            message: String::new(),
            seam_kind: "record".into(),
            stitch_runs: Vec::new(),
            resolution_provenance: Vec::new(),
        };
        let pending_loom_update = PendingLoomUpdate {
            seam_kind: "loom-sync".into(),
            timestamp: 0,
            source: "weft".into(),
            target: "weft".into(),
            source_revision: None,
            target_revision: None,
            source_pattern: None,
            result_pattern: None,
            pending_changes: None,
            recovery_loom_mark: None,
            undo_of_seam_id: None,
            stitch_runs: Vec::new(),
        };
        let pending_include = PendingInclude {
            previous: PendingChanges::default(),
            target: PendingChanges::default(),
            paths: Vec::new(),
            timestamp: 0,
            event: None,
        };
        let pending_path_state = PendingPathState {
            path: "sample.txt".into(),
            entry: None,
            removed: false,
        };
        let pending_include_undo = PendingIncludeUndo {
            seam_id: "seam-id".into(),
            previous: vec![pending_path_state.clone()],
            target: vec![pending_path_state],
            timestamp: 0,
            event: serde_json::Value::Null,
        };
        let pending_thread_create = PendingThreadCreate {
            thread: "sample".into(),
            revision: None,
            timestamp: 0,
            operation_nonce: "nonce".into(),
        };
        let pending_thread_create_undo = PendingThreadCreateUndo {
            seam_id: "seam-id".into(),
            thread: "sample".into(),
            revision: None,
            timestamp: 0,
            event: serde_json::Value::Null,
        };
        let pending_move = PendingMove {
            thread: "sample".into(),
            source: None,
            target: None,
            seam_kind: "thread-advance".into(),
            timestamp: 0,
            undo_of_seam_id: None,
            stitch_runs: Vec::new(),
        };
        let pending_restore = PendingRestore {
            source_loom_mark: "source".into(),
            target_loom_mark: "target".into(),
            timestamp: 0,
            undo_of_seam_id: None,
            restore_loom_revision: false,
            loom_revision: None,
        };
        let pending_loom_mark = PendingLoomMark {
            loom_mark: LoomMark {
                format: FORMAT,
                id: "loom_mark-id".into(),
                thread: "weft".into(),
                base_revision: None,
                pattern: Pattern::new(),
                pending_changes: PendingChanges::default(),
                message: String::new(),
                timestamp: 0,
            },
        };
        let pending_loom_mark_undo = PendingLoomMarkUndo {
            loom_mark: "loom_mark-id".into(),
            thread: "weft".into(),
            undo_of_seam_id: "seam-id".into(),
            timestamp: 0,
        };
        let pending_workloom_lifecycle = PendingWorkloomLifecycle {
            action: "loom-archive".into(),
            record: workloom.clone(),
            archive_path: String::new(),
            loom_mark: None,
            purge_path: None,
            expected_fingerprint: None,
            discard_unmarked: false,
            undo_of_seam_id: None,
            timestamp: 0,
        };
        let pending_workloom_create = PendingWorkloomCreate {
            record: workloom.clone(),
            base_revision: None,
            temporary_path: String::new(),
        };
        let pending_trial_loom = PendingTrialLoom {
            action: "trial-loom-start".into(),
            record: trial_loom.clone(),
            target_thread: None,
            target_previous_revision: None,
            source_revision: None,
            stitch_run_ids: Vec::new(),
            ci_cd_candidate_pattern_id: None,
        };
        let pending_trial_loom_prune = PendingTrialLoomPrune {
            record: trial_loom.clone(),
            purge_path: String::new(),
            expected_fingerprint: String::new(),
            discard_unmarked: false,
            timestamp: 0,
        };

        let records = [
            serde_json::to_value(revision).unwrap(),
            serde_json::to_value(loom_mark).unwrap(),
            serde_json::to_value(workloom).unwrap(),
            serde_json::to_value(trial_loom).unwrap(),
            serde_json::to_value(pending_record).unwrap(),
            serde_json::to_value(PendingChanges::default()).unwrap(),
            serde_json::to_value(pending_loom_update).unwrap(),
            serde_json::to_value(pending_include).unwrap(),
            serde_json::to_value(pending_include_undo).unwrap(),
            serde_json::to_value(pending_thread_create).unwrap(),
            serde_json::to_value(pending_thread_create_undo).unwrap(),
            serde_json::to_value(pending_move).unwrap(),
            serde_json::to_value(pending_restore).unwrap(),
            serde_json::to_value(pending_loom_mark).unwrap(),
            serde_json::to_value(pending_loom_mark_undo).unwrap(),
            serde_json::to_value(pending_workloom_lifecycle).unwrap(),
            serde_json::to_value(pending_workloom_create).unwrap(),
            serde_json::to_value(pending_trial_loom).unwrap(),
            serde_json::to_value(pending_trial_loom_prune).unwrap(),
        ];
        assert!(records[0].get("piece_id").is_some());
        assert!(records[0].get("change_id").is_none());
        assert!(records[4].get("piece_id").is_some());
        assert!(records[4].get("change_id").is_none());
        for (record_index, legacy, native) in [
            (2, "archive_checkpoint", "archive_loom_mark"),
            (3, "base_checkpoint", "base_loom_mark"),
            (3, "discard_checkpoint", "discard_loom_mark"),
            (6, "recovery_checkpoint", "recovery_loom_mark"),
            (12, "source_checkpoint", "source_loom_mark"),
            (12, "target_checkpoint", "target_loom_mark"),
            (13, "checkpoint", "loom_mark"),
            (14, "checkpoint", "loom_mark"),
            (15, "checkpoint", "loom_mark"),
        ] {
            assert!(
                records[record_index].get(native).is_some(),
                "missing {native}"
            );
            assert!(
                records[record_index].get(legacy).is_none(),
                "legacy field {legacy} was serialized"
            );
        }
        let legacy_restore: PendingRestore = serde_json::from_value(serde_json::json!({
            "source_loom_mark": "source",
            "target_loom_mark": "target",
            "timestamp": 1
        }))
        .unwrap();
        let rewritten_restore = serde_json::to_value(legacy_restore).unwrap();
        assert_eq!(rewritten_restore["source_loom_mark"], "source");
        assert_eq!(rewritten_restore["target_loom_mark"], "target");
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
            "rebases",
            "stash",
            "stashes",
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
        for record in &records {
            assert!(record.get("change_id").is_none());
            assert!(record.get("parent_change_ids").is_none());
            for field in record.as_object().unwrap().keys() {
                let tokens = field
                    .split(|character: char| !character.is_ascii_alphanumeric())
                    .map(str::to_ascii_lowercase)
                    .collect::<Vec<_>>();
                for term in reserved {
                    let contains_term = if term.contains('-') {
                        tokens
                            .windows(2)
                            .any(|pair| format!("{}-{}", pair[0], pair[1]) == term)
                    } else {
                        tokens.iter().any(|token| token == term)
                    };
                    assert!(
                        !contains_term,
                        "Git-derived native persisted field: {field}"
                    );
                }
            }
        }
    }

    fn store_revision_for_test(root: &Path, pattern: Pattern) -> String {
        let pattern_bytes = encode_pattern_swatch(&pattern).unwrap();
        let pattern_id = put_swatch(root, "pattern", &pattern_bytes).unwrap();
        let mut revision = Revision {
            format: FORMAT,
            id: String::new(),
            piece_id: "test-change".into(),
            parents: Vec::new(),
            pattern_id,
            path_count: pattern.len(),
            message: "test root".into(),
            timestamp: 1,
            credit: None,
        };
        revision.id = swatch_id("revision", &revision_identity_bytes(&revision).unwrap());
        let id = revision.id.clone();
        put_swatch_at(root, &id, &serde_json::to_vec(&revision).unwrap()).unwrap();
        atomic_write(&root.join("threads/weft"), id.as_bytes()).unwrap();
        id
    }

    #[test]
    fn swatch_prune_preserves_thread_graph_and_mixed_live_packs() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();

        let live_single = put_swatch(&root, "file", b"live single").unwrap();
        let live_workloom = put_swatch(&root, "file", b"live Workloom pending content").unwrap();
        let dead_single = put_swatch(&root, "file", b"orphan single").unwrap();
        let mut mixed = swatches::Writer::new(&root).unwrap();
        let noisy_bytes = |seed: u32| {
            let mut state = seed;
            (0..100_000)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    state as u8
                })
                .collect::<Vec<_>>()
        };
        let live_packed = mixed.put("file", &noisy_bytes(0x1234_5678)).unwrap();
        let dead_packed = mixed.put("file", &noisy_bytes(0x8765_4321)).unwrap();
        mixed.finish().unwrap();
        let mut dead_pack = swatches::Writer::new(&root).unwrap();
        let dead_pack_entry = dead_pack.put("file", &vec![b'p'; 100_000]).unwrap();
        dead_pack.finish().unwrap();

        let pattern = BTreeMap::from([
            (
                "live-packed.bin".into(),
                Entry {
                    file_id: live_packed.clone(),
                    kind: "file".into(),
                    executable: false,
                },
            ),
            (
                "live-single.txt".into(),
                Entry {
                    file_id: live_single.clone(),
                    kind: "file".into(),
                    executable: false,
                },
            ),
        ]);
        let revision = store_revision_for_test(&root, pattern);
        let external_workloom = directory.path().join("external-workloom");
        let external_overlay = external_workloom.join(".patchwork");
        fs::create_dir_all(&external_overlay).unwrap();
        atomic_write(
            &external_overlay.join("loom-state.json"),
            &serde_json::to_vec(&WorkloomState {
                schema_version: WORKLOOM_STATE_SCHEMA,
                revision: None,
                pending_changes: PendingChanges {
                    entries: BTreeMap::from([(
                        "pending.txt".into(),
                        Entry {
                            file_id: live_workloom.clone(),
                            kind: "file".into(),
                            executable: false,
                        },
                    )]),
                    removals: BTreeSet::new(),
                },
            })
            .unwrap(),
        )
        .unwrap();
        let workloom_record = WorkloomRecord {
            schema_version: 1,
            id: "external-test-workloom".into(),
            name: "external".into(),
            path: external_workloom.to_string_lossy().into_owned(),
            thread: "weft".into(),
            base_revision: None,
            created_at: 1,
            task_id: None,
            actor_id: None,
            archived: false,
            archive_path: None,
            archive_loom_mark: None,
            archived_at: None,
            pruned: false,
            pruned_at: None,
            last_workloom_lifecycle_seam_id: None,
        };
        atomic_write(
            &root.join("worklooms/external.json"),
            &serde_json::to_vec(&workloom_record).unwrap(),
        )
        .unwrap();
        assert!(
            verify_root(&root).is_ok(),
            "test graph should verify: {revision}"
        );
        let swatch_bytes = || {
            let packed = swatches::pack_inventory(&root)
                .unwrap()
                .iter()
                .map(|pack| pack.byte_length)
                .sum::<u64>();
            let singles = root.join("swatches/singles");
            let mut total = packed;
            for shard in fs::read_dir(singles).unwrap() {
                for item in fs::read_dir(shard.unwrap().path()).unwrap() {
                    total += item.unwrap().metadata().unwrap().len();
                }
            }
            total
        };
        let bytes_before = swatch_bytes();

        let preview = prune_swatches(&root, false, None).unwrap();
        assert_eq!(preview.unreachable_swatches, 3);
        assert_eq!(preview.removable_packs, 2);
        assert!(single_swatch_path(&root, &dead_single).exists());
        assert!(swatches::pack_inventory(&root)
            .unwrap()
            .iter()
            .any(|pack| pack.entries.contains(&dead_packed)));

        assert!(prune_swatches(&root, true, Some("stale-fingerprint")).is_err());
        let applied = prune_swatches(&root, true, Some(&preview.fingerprint)).unwrap();
        assert!(!applied.preview);
        assert!(find_single_swatch_path(&root, &dead_single).is_none());
        assert!(get_swatch(&root, &live_single).is_ok());
        assert!(get_swatch(&root, &live_workloom).is_ok());
        assert!(get_swatch(&root, &live_packed).is_ok());
        assert!(get_swatch(&root, &dead_packed).is_err());
        assert_eq!(
            preview.reclaimable_bytes,
            bytes_before - swatch_bytes(),
            "preview should report the exact packed and individual swatch bytes reclaimed"
        );
        assert!(preview.reclaimable_bytes > 90_000);
        let remaining_packs = swatches::pack_inventory(&root).unwrap();
        assert_eq!(remaining_packs.len(), 1);
        assert!(!remaining_packs[0].entries.contains(&dead_packed));
        assert!(remaining_packs[0].entries.contains(&live_packed));
        assert!(!remaining_packs[0].entries.contains(&dead_pack_entry));
        assert!(verify_root(&root).is_ok());
    }

    #[test]
    fn swatch_prune_keeps_referenced_fragments_and_removes_unreferenced_fragments() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let make_bytes = |seed: u32| {
            let mut state = seed;
            (0..1024 * 1024)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    state as u8
                })
                .collect::<Vec<_>>()
        };
        let live_bytes = make_bytes(0x1234_5678);
        let dead_bytes = make_bytes(0x8765_4321);
        let live_id = swatch_id("file", &live_bytes);
        let dead_id = swatch_id("file", &dead_bytes);
        let mut live_writer = swatches::Writer::new(&root).unwrap();
        live_writer
            .put_fragmented_file(&live_id, &live_bytes)
            .unwrap();
        live_writer.finish().unwrap();
        let mut dead_writer = swatches::Writer::new(&root).unwrap();
        dead_writer
            .put_fragmented_file(&dead_id, &dead_bytes)
            .unwrap();
        dead_writer.finish().unwrap();
        let live_fragments = swatches::file_fragment_ids(&root, &live_id).unwrap();
        let dead_fragments = swatches::file_fragment_ids(&root, &dead_id).unwrap();
        let pattern = BTreeMap::from([(
            "fragmented.bin".into(),
            Entry {
                file_id: live_id.clone(),
                kind: "file".into(),
                executable: false,
            },
        )]);
        store_revision_for_test(&root, pattern);
        verify_root(&root).unwrap();

        let preview = prune_swatches(&root, false, None).unwrap();
        assert!(preview.unreachable_swatches > dead_fragments.len());
        prune_swatches(&root, true, Some(&preview.fingerprint)).unwrap();
        assert_eq!(get_swatch(&root, &live_id).unwrap(), live_bytes);
        assert!(get_swatch(&root, &dead_id).is_err());
        for fragment_id in live_fragments {
            assert!(get_swatch(&root, &fragment_id).is_ok());
        }
        for fragment_id in dead_fragments {
            assert!(get_swatch(&root, &fragment_id).is_err());
        }
        verify_root(&root).unwrap();
    }

    #[test]
    fn swatch_prune_recovery_replays_deletions_idempotently() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let orphan = put_swatch(&root, "file", b"recovery orphan").unwrap();
        let mut orphan_pack = swatches::Writer::new(&root).unwrap();
        let packed_orphan = orphan_pack.put("file", &vec![b'r'; 100_000]).unwrap();
        orphan_pack.finish().unwrap();
        let plan = build_swatch_prune_plan(&root).unwrap();
        let pending = PendingSwatchPrune {
            fingerprint: plan.fingerprint,
            singles: plan.singles,
            packs: plan.packs.iter().map(|pack| pack.id.clone()).collect(),
            new_packs: Vec::new(),
            swatch_count: plan.swatch_count,
            byte_length: plan.byte_length,
            timestamp: 1,
        };
        let pack_id = plan.packs[0].id.clone();
        atomic_write(
            &root.join("pending-swatch-prune.json"),
            &serde_json::to_vec(&pending).unwrap(),
        )
        .unwrap();
        // Model a crash after the map transaction but before pack removal.
        swatches::remove_pack_from_map(&root, &pack_id).unwrap();
        assert!(recover_swatch_prune(&root).unwrap());
        assert!(!recover_swatch_prune(&root).unwrap());
        assert!(find_single_swatch_path(&root, &orphan).is_none());
        assert!(get_swatch(&root, &packed_orphan).is_err());
        assert!(swatches::pack_inventory(&root).unwrap().is_empty());
        assert!(verify_root(&root).is_ok());
    }

    #[test]
    fn swatch_prune_recovery_finishes_consolidation_before_removing_mixed_pack() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let mut writer = swatches::Writer::new(&root).unwrap();
        let live = writer.put("file", &vec![b'l'; 100_000]).unwrap();
        let dead = writer.put("file", &vec![b'd'; 100_000]).unwrap();
        writer.finish().unwrap();
        store_revision_for_test(
            &root,
            BTreeMap::from([(
                "live.bin".into(),
                Entry {
                    file_id: live.clone(),
                    kind: "file".into(),
                    executable: false,
                },
            )]),
        );

        let plan = build_swatch_prune_plan(&root).unwrap();
        assert_eq!(plan.mixed_dead_swatches, vec![dead.clone()]);
        let new_pack = prepare_swatch_consolidation(&root, &plan.mixed_live_swatches).unwrap();
        let pending = PendingSwatchPrune {
            fingerprint: plan.fingerprint,
            singles: plan.singles,
            packs: plan
                .packs
                .iter()
                .chain(plan.mixed_packs.iter())
                .map(|pack| pack.id.clone())
                .collect(),
            new_packs: vec![new_pack.clone()],
            swatch_count: plan.swatch_count,
            byte_length: plan.byte_length,
            timestamp: 1,
        };
        atomic_write(
            &root.join("pending-swatch-prune.json"),
            &serde_json::to_vec(&pending).unwrap(),
        )
        .unwrap();
        swatches::publish_prepared_pack(&root, &new_pack).unwrap();
        assert!(root
            .join("swatches")
            .join(format!("{}.pws", pending.packs[0]))
            .exists());

        assert!(recover_swatch_prune(&root).unwrap());
        assert!(!recover_swatch_prune(&root).unwrap());
        assert!(get_swatch(&root, &live).is_ok());
        assert!(get_swatch(&root, &dead).is_err());
        let packs = swatches::pack_inventory(&root).unwrap();
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0].id, new_pack);
        assert!(verify_root(&root).is_ok());
    }

    #[test]
    fn recovery_discards_unpublished_swatch_preparations_without_a_journal() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let prepared = root
            .join("swatches")
            .join(format!(".swatch-prepared-{}.tmp", "a".repeat(64)));
        fs::write(&prepared, b"unpublished preparation").unwrap();

        let outcome = recover_repo_locked(&root, false).unwrap();
        assert!(outcome.contains("discarded unpublished swatch preparations"));
        assert!(!prepared.exists());
        assert!(verify_root(&root).is_ok());
    }

    #[test]
    fn atomic_write_cleans_temporary_file_when_publication_fails() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("destination");
        fs::create_dir(&destination).unwrap();

        assert!(atomic_write(&destination, b"payload").is_err());
        let entries: Vec<_> = fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![std::ffi::OsString::from("destination")]);
        assert!(destination.is_dir());
    }

    #[test]
    fn atomic_write_faults_preserve_prepublication_state_and_report_postpublication_state() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("state.json");
        fs::write(&destination, b"old-state").unwrap();
        let previous_fault = env::var_os("PATCHWORK_IO_FAIL_AT");

        for boundary in ["write", "file-sync", "before-publish"] {
            env::set_var("PATCHWORK_IO_FAIL_AT", format!("atomic-unit-{boundary}"));
            let result = atomic_write_with_io_fault(&destination, b"new-state", "atomic-unit");
            match &previous_fault {
                Some(value) => env::set_var("PATCHWORK_IO_FAIL_AT", value),
                None => env::remove_var("PATCHWORK_IO_FAIL_AT"),
            }
            assert!(result.is_err(), "{boundary}");
            assert_eq!(fs::read(&destination).unwrap(), b"old-state", "{boundary}");
            let leftovers = fs::read_dir(directory.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().starts_with(".tmp-"))
                .count();
            assert_eq!(leftovers, 0, "temporary file after {boundary}");
        }

        let published_destination = directory.path().join("published.json");
        env::set_var("PATCHWORK_IO_FAIL_AT", "atomic-unit-parent-sync");
        let result =
            atomic_write_with_io_fault(&published_destination, b"new-state", "atomic-unit");
        match previous_fault {
            Some(value) => env::set_var("PATCHWORK_IO_FAIL_AT", value),
            None => env::remove_var("PATCHWORK_IO_FAIL_AT"),
        }
        assert!(result
            .unwrap_err()
            .contains("atomic-unit-parent-sync after publication"));
        assert_eq!(fs::read(&published_destination).unwrap(), b"new-state");
        let leftovers = fs::read_dir(directory.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(".tmp-"))
            .count();
        assert_eq!(leftovers, 0);
    }

    #[cfg(unix)]
    #[test]
    fn portable_paths_reject_lossy_utf8_aliases() {
        use std::os::unix::ffi::OsStringExt;

        let root = Path::new("/patchwork/workloom");
        let invalid = PathBuf::from(std::ffi::OsString::from_vec(
            b"/patchwork/workloom/invalid-\xff.txt".to_vec(),
        ));
        let lossy_alias = PathBuf::from("/patchwork/workloom/invalid-�.txt");
        assert_eq!(invalid.to_string_lossy(), lossy_alias.to_string_lossy());
        assert!(portable_repo_path(root, &invalid)
            .unwrap_err()
            .contains("valid UTF-8"));
        assert_eq!(
            portable_repo_path(root, &lossy_alias).unwrap(),
            "invalid-�.txt"
        );
        assert!(portable_repo_path(root, &root.join("with\\backslash"))
            .unwrap_err()
            .contains("backslashes"));
    }

    #[test]
    fn portable_paths_reject_noncanonical_and_windows_incompatible_components() {
        for path in ["a//b", "a/./b", "a/../b"] {
            assert!(
                validate_repo_path(path).is_err(),
                "non-canonical path should be rejected: {path}"
            );
        }
        for path in [
            "trailing.",
            "trailing ",
            "colon:name",
            "question?mark",
            "control\u{1f}byte",
        ] {
            assert!(
                validate_repo_path(path).is_err(),
                "filesystem-incompatible path should be rejected: {path:?}"
            );
        }
        for path in ["CON", "con.txt", "AUX.data", "COM1", "LPT9.log"] {
            assert!(
                validate_repo_path(path).is_err(),
                "reserved device path should be rejected: {path}"
            );
        }
        for path in ["conifer.txt", "COM0", "LPT10", "ordinary/name.txt"] {
            assert!(
                validate_repo_path(path).is_ok(),
                "portable path should remain accepted: {path}"
            );
        }
    }

    #[test]
    fn portable_patterns_reject_case_and_unicode_normalization_collisions() {
        let cases = [
            vec!["Readme.md".to_owned(), "README.md".to_owned()],
            vec!["café.txt".to_owned(), "cafe\u{301}.txt".to_owned()],
        ];
        for paths in cases {
            let mut pattern = Pattern::new();
            for path in paths {
                pattern.insert(
                    path,
                    Entry {
                        file_id: "00".repeat(32),
                        kind: "file".into(),
                        executable: false,
                    },
                );
            }
            assert!(encode_pattern_swatch(&pattern)
                .unwrap_err()
                .contains("collide under portable case and Unicode normalization"));
        }
    }

    #[test]
    fn streaming_swatch_ids_match_buffered_ids_across_read_boundaries() {
        for bytes in [Vec::new(), vec![0, 1, 255], vec![0xA5; 128 * 1024 + 17]] {
            let expected = swatch_id("file", &bytes);
            let actual = swatch_id_reader("file", std::io::Cursor::new(bytes)).unwrap();
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn swatch_ids_are_domain_separated() {
        assert_ne!(swatch_id("file", b"same"), swatch_id("revision", b"same"));
    }

    #[test]
    fn large_file_swatch_uses_packed_collection_and_reuses_identity() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let bytes = vec![b'x'; SWATCH_PACK_THRESHOLD];

        let first_id = put_swatch(&root, "file", &bytes).unwrap();
        assert!(find_single_swatch_path(&root, &first_id).is_none());
        assert_eq!(
            swatches::packed_swatch_kind(&root, &first_id)
                .unwrap()
                .as_deref(),
            Some("file")
        );
        assert_eq!(get_swatch(&root, &first_id).unwrap(), bytes);

        let second_id = put_swatch(&root, "file", &bytes).unwrap();
        assert_eq!(second_id, first_id);
        let packs = fs::read_dir(root.join("swatches"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "pws")
            })
            .count();
        assert_eq!(packs, 1);
    }

    #[test]
    fn swatch_store_batch_packs_multiple_large_payloads_together() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let first = vec![b'a'; SWATCH_PACK_THRESHOLD];
        let second = vec![b'b'; SWATCH_PACK_THRESHOLD + 1];
        let small = b"small swatch";
        let mut batch = SwatchStoreBatch::new(&root);
        let first_id = batch.put("file", &first).unwrap();
        let second_id = batch.put("file", &second).unwrap();
        let small_id = batch.put("file", small).unwrap();
        batch.finish().unwrap();

        assert_eq!(get_swatch(&root, &first_id).unwrap(), first);
        assert_eq!(get_swatch(&root, &second_id).unwrap(), second);
        assert_eq!(get_swatch(&root, &small_id).unwrap(), small);
        assert!(find_single_swatch_path(&root, &first_id).is_none());
        assert!(find_single_swatch_path(&root, &second_id).is_none());
        assert!(find_single_swatch_path(&root, &small_id).is_some());
        assert!(swatches::packed_swatch_kind(&root, &first_id)
            .unwrap()
            .is_some());
        assert!(swatches::packed_swatch_kind(&root, &second_id)
            .unwrap()
            .is_some());
        let pack_count = fs::read_dir(root.join("swatches"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "pws")
            })
            .count();
        assert_eq!(pack_count, 1);
    }

    #[test]
    fn loom_capture_batches_large_file_swatches_into_one_pack() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let first = vec![b'a'; SWATCH_PACK_THRESHOLD];
        let second = vec![b'b'; SWATCH_PACK_THRESHOLD + 7];
        fs::write(project.path().join("first.bin"), &first).unwrap();
        fs::write(project.path().join("second.bin"), &second).unwrap();

        let (pattern, pending) = capture_loom(&root).unwrap();
        assert!(pending.entries.is_empty());
        assert_eq!(pattern.len(), 2);
        let first_id = &pattern["first.bin"].file_id;
        let second_id = &pattern["second.bin"].file_id;
        assert_eq!(get_swatch(&root, first_id).unwrap(), first);
        assert_eq!(get_swatch(&root, second_id).unwrap(), second);
        let pack_count = fs::read_dir(root.join("swatches"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "pws")
            })
            .count();
        assert_eq!(pack_count, 1);
    }

    #[test]
    fn weave_batches_large_text_outputs_into_one_pack() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(".patchwork");
        initialize_repository(&root).unwrap();
        let text = |left: &str, right: &str| {
            let mut lines = (0..8_000)
                .map(|index| format!("line {index:05}: shared text payload\n"))
                .collect::<Vec<_>>();
            lines[100] = format!("{left}\n");
            lines[7_900] = format!("{right}\n");
            lines.concat().into_bytes()
        };
        let mut swatches = SwatchStoreBatch::new(&root);
        let mut base = Pattern::new();
        let mut workloom = Pattern::new();
        let mut thread = Pattern::new();
        for path in ["first.rs", "second.rs"] {
            for (pattern, bytes) in [
                (&mut base, text("base left", "base right")),
                (&mut workloom, text("workloom left", "base right")),
                (&mut thread, text("base left", "thread right")),
            ] {
                let file_id = swatches.put("file", &bytes).unwrap();
                pattern.insert(
                    path.into(),
                    Entry {
                        file_id,
                        kind: "file".into(),
                        executable: false,
                    },
                );
            }
        }
        swatches.finish().unwrap();

        let mut output_swatch_batch = Some(SwatchStoreBatch::new(&root));
        let (woven, conflicts, text_weaves) = weave_patterns(
            &root,
            &base,
            &workloom,
            &thread,
            true,
            &BTreeMap::new(),
            &mut output_swatch_batch,
        )
        .unwrap();
        output_swatch_batch.unwrap().finish().unwrap();
        assert!(conflicts.is_empty());
        assert_eq!(text_weaves.len(), 2);
        for path in ["first.rs", "second.rs"] {
            let bytes = get_swatch(&root, &woven[path].file_id).unwrap();
            let text = String::from_utf8(bytes).unwrap();
            assert!(text.contains("workloom left"));
            assert!(text.contains("thread right"));
        }
        let pack_count = fs::read_dir(root.join("swatches"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "pws")
            })
            .count();
        assert_eq!(pack_count, 2);
    }

    #[test]
    fn compact_pattern_swatches_round_trip_and_reduce_path_metadata() {
        let pattern: Pattern = (0..500)
            .map(|index| {
                let path = format!("src/shared/module/item-{index:04}.rs");
                (
                    path,
                    Entry {
                        file_id: swatch_id("file", format!("content {index}").as_bytes()),
                        kind: "file".into(),
                        executable: false,
                    },
                )
            })
            .collect();
        let compact = encode_pattern_swatch(&pattern).unwrap();
        let expanded = serde_json::to_vec(&pattern).unwrap();
        assert_eq!(decode_pattern_swatch(&compact).unwrap(), pattern);
        assert!(compact.len() < expanded.len() / 2);
        assert!(decode_pattern_swatch(&compact[..7]).is_err());
    }
    #[test]
    fn workloom_file_edits_do_not_mutate_shared_file_swatches() {
        let dir = tempfile::tempdir().unwrap();
        let repository = dir.path().join(".patchwork");
        let workloom = dir.path().join("worker");
        fs::create_dir_all(&repository).unwrap();
        fs::create_dir_all(&workloom).unwrap();
        let overlay = workloom.join(".patchwork");
        fs::create_dir_all(&overlay).unwrap();
        fs::create_dir_all(repository.join("swatches/singles")).unwrap();
        create_dir_symlink(&repository.join("swatches"), &overlay.join("swatches")).unwrap();
        let original = b"immutable shared content\n";
        let file_id = put_swatch(&repository, "file", original).unwrap();
        let pattern = Pattern::from([(
            "src/lib.rs".into(),
            Entry {
                file_id: file_id.clone(),
                kind: "file".into(),
                executable: false,
            },
        )]);

        materialize_workloom_pattern(&overlay, &pattern, None).unwrap();
        fs::write(workloom.join("src/lib.rs"), b"workloom edit\n").unwrap();

        assert_eq!(get_swatch(&repository, &file_id).unwrap(), original);
        assert_eq!(
            single_swatch_id("file", &single_swatch_path(&repository, &file_id), &file_id).unwrap(),
            file_id
        );
    }

    #[test]
    fn workloom_creation_reuses_a_verified_current_file_when_fragment_swatches_are_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let repository = dir.path().join("project/.patchwork");
        let source_workloom = dir.path().join("project");
        let workloom = dir.path().join("worker");
        let overlay = workloom.join(".patchwork");
        initialize_repository(&repository).unwrap();
        fs::create_dir_all(source_workloom.join("src")).unwrap();
        fs::create_dir_all(&overlay).unwrap();
        create_dir_symlink(&repository.join("swatches"), &overlay.join("swatches")).unwrap();

        let bytes = (0usize..16 * 1024)
            .map(|index| (index.wrapping_mul(37) >> 3) as u8)
            .collect::<Vec<_>>();
        let source_file = source_workloom.join("src/lib.rs");
        fs::write(&source_file, &bytes).unwrap();
        let file_id = swatch_id("file", &bytes);
        {
            let mut writer = swatches::Writer::new(&repository).unwrap();
            writer
                .put_small_fragmented_reader(&mut std::io::Cursor::new(&bytes), bytes.len() as u64)
                .unwrap();
            writer.finish().unwrap();
        }
        let pack = fs::read_dir(repository.join("swatches"))
            .unwrap()
            .map(Result::unwrap)
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|extension| extension == "pws"))
            .unwrap();
        fs::remove_file(pack).unwrap();

        let pattern = Pattern::from([(
            "src/lib.rs".into(),
            Entry {
                file_id,
                kind: "file".into(),
                executable: false,
            },
        )]);
        materialize_workloom_pattern(&overlay, &pattern, Some(&source_workloom)).unwrap();
        let materialized = workloom.join("src/lib.rs");
        assert_eq!(fs::read(&materialized).unwrap(), bytes);
        fs::write(&materialized, b"isolated Workloom edit\n").unwrap();
        assert_eq!(fs::read(source_file).unwrap(), bytes);
    }

    #[test]
    fn workloom_creation_falls_back_to_swatch_when_source_file_identity_differs() {
        let dir = tempfile::tempdir().unwrap();
        let repository = dir.path().join("project/.patchwork");
        let source_workloom = dir.path().join("project");
        let workloom = dir.path().join("worker");
        let overlay = workloom.join(".patchwork");
        initialize_repository(&repository).unwrap();
        fs::create_dir_all(source_workloom.join("src")).unwrap();
        fs::create_dir_all(&overlay).unwrap();
        create_dir_symlink(&repository.join("swatches"), &overlay.join("swatches")).unwrap();

        let expected = (0usize..16 * 1024)
            .map(|index| (index.wrapping_mul(37) >> 3) as u8)
            .collect::<Vec<_>>();
        let stale_source = b"stale Workloom content\n";
        let source_file = source_workloom.join("src/lib.rs");
        fs::write(&source_file, stale_source).unwrap();
        let file_id = swatch_id("file", &expected);
        {
            let mut writer = swatches::Writer::new(&repository).unwrap();
            writer
                .put_small_fragmented_reader(
                    &mut std::io::Cursor::new(&expected),
                    expected.len() as u64,
                )
                .unwrap();
            writer.finish().unwrap();
        }

        let pattern = Pattern::from([(
            "src/lib.rs".into(),
            Entry {
                file_id,
                kind: "file".into(),
                executable: false,
            },
        )]);
        materialize_workloom_pattern(&overlay, &pattern, Some(&source_workloom)).unwrap();

        assert_eq!(fs::read(workloom.join("src/lib.rs")).unwrap(), expected);
        assert_eq!(fs::read(source_file).unwrap(), stale_source);
    }

    #[test]
    fn workloom_source_reuse_uses_matching_large_file_observations_and_rejects_stale_ones() {
        let dir = tempfile::tempdir().unwrap();
        let source_root = fs::canonicalize(dir.path()).unwrap().join("project");
        let source_file = source_root.join("src/module.rs");
        let matching_destination = dir.path().join("matching/module.rs");
        let stale_destination = dir.path().join("stale/module.rs");
        fs::create_dir_all(source_file.parent().unwrap()).unwrap();
        fs::create_dir_all(matching_destination.parent().unwrap()).unwrap();
        fs::create_dir_all(stale_destination.parent().unwrap()).unwrap();
        let bytes = vec![b'p'; 1024 * 1024];
        fs::write(&source_file, &bytes).unwrap();
        let file_id = swatch_id("file", &bytes);
        let metadata = fs::symlink_metadata(&source_file).unwrap();
        let observation = LoomPathObservation {
            stamp: loom_file_stamp(&source_file, &metadata).unwrap(),
            swatch_id: file_id.clone(),
        };
        let matching = SourceWorkloomFile {
            relative_path: "src/module.rs".into(),
            file_id: file_id.clone(),
            destination: matching_destination.clone(),
            executable: false,
            observation: Some(observation.clone()),
        };
        assert!(materialize_workloom_source_file(&source_root, &matching).unwrap());
        assert_eq!(fs::read(&matching_destination).unwrap(), bytes);

        fs::write(&source_file, b"changed source content\n").unwrap();
        let stale = SourceWorkloomFile {
            relative_path: "src/module.rs".into(),
            file_id,
            destination: stale_destination.clone(),
            executable: false,
            observation: Some(observation),
        };
        assert!(!materialize_workloom_source_file(&source_root, &stale).unwrap());
        assert!(!stale_destination.exists());
    }

    #[test]
    fn workloom_creation_does_not_reuse_a_source_symlink_outside_the_workloom() {
        let dir = tempfile::tempdir().unwrap();
        let repository = dir.path().join("project/.patchwork");
        let source_workloom = dir.path().join("project");
        let workloom = dir.path().join("worker");
        let overlay = workloom.join(".patchwork");
        let outside = dir.path().join("outside");
        initialize_repository(&repository).unwrap();
        fs::create_dir_all(source_workloom.join("src")).unwrap();
        fs::create_dir_all(&overlay).unwrap();
        create_dir_symlink(&repository.join("swatches"), &overlay.join("swatches")).unwrap();

        let expected = b"canonical swatch payload\n".repeat(1024);
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("lib.rs"), &expected).unwrap();
        fs::remove_dir(source_workloom.join("src")).unwrap();
        create_dir_symlink(&outside, &source_workloom.join("src")).unwrap();
        let file_id = put_swatch(&repository, "file", &expected).unwrap();
        let pattern = Pattern::from([(
            "src/lib.rs".into(),
            Entry {
                file_id,
                kind: "file".into(),
                executable: false,
            },
        )]);

        materialize_workloom_pattern(&overlay, &pattern, Some(&source_workloom)).unwrap();

        assert_eq!(fs::read(workloom.join("src/lib.rs")).unwrap(), expected);
        assert!(fs::symlink_metadata(workloom.join("src/lib.rs"))
            .unwrap()
            .file_type()
            .is_file());
    }

    #[test]
    fn large_workloom_materialization_verifies_and_copies_every_swatch() {
        let dir = tempfile::tempdir().unwrap();
        let repository = dir.path().join(".patchwork");
        let workloom = dir.path().join("worker");
        let overlay = workloom.join(".patchwork");
        initialize_repository(&repository).unwrap();
        fs::create_dir_all(&overlay).unwrap();
        create_dir_symlink(&repository.join("swatches"), &overlay.join("swatches")).unwrap();

        let mut pattern = Pattern::new();
        let mut expected = Vec::new();
        for index in 0..160 {
            let path = format!("src/modules/module-{index:03}.rs");
            let bytes = format!("module {index}\n").into_bytes();
            let file_id = put_swatch(&repository, "file", &bytes).unwrap();
            pattern.insert(
                path.clone(),
                Entry {
                    file_id,
                    kind: "file".into(),
                    executable: false,
                },
            );
            expected.push((path, bytes));
        }

        materialize_workloom_pattern(&overlay, &pattern, None).unwrap();

        for (path, bytes) in expected {
            assert_eq!(fs::read(workloom.join(path)).unwrap(), bytes);
        }
    }

    #[test]
    fn compressed_single_swatch_materializes_into_a_workloom() {
        let dir = tempfile::tempdir().unwrap();
        let repository = dir.path().join(".patchwork");
        let workloom = dir.path().join("worker");
        let overlay = workloom.join(".patchwork");
        initialize_repository(&repository).unwrap();
        fs::create_dir_all(&overlay).unwrap();
        create_dir_symlink(&repository.join("swatches"), &overlay.join("swatches")).unwrap();

        let bytes = b"agent-authored source line\n".repeat(1024);
        let id = put_single_swatch_with_candidate_compression(&repository, "file", &bytes);
        assert!(fs::read(single_swatch_path(&repository, &id))
            .unwrap()
            .starts_with(SINGLE_SWATCH_COMPRESSION_MAGIC));
        let mut pattern = Pattern::new();
        pattern.insert(
            "src/lib.rs".into(),
            Entry {
                file_id: id,
                kind: "file".into(),
                executable: false,
            },
        );

        materialize_workloom_pattern(&overlay, &pattern, None).unwrap();

        assert_eq!(fs::read(workloom.join("src/lib.rs")).unwrap(), bytes);
    }

    #[test]
    fn line_weave_combines_disjoint_edits_and_preserves_overlapping_conflicts() {
        let base = b"one\nbase two\nthree\nbase four\n";
        let workloom_side = b"agent one\nbase two\nthree\nbase four\n";
        let thread_side = b"one\nbase two\nthree\nweft four\n";
        assert_eq!(
            weave_text_bytes(base, workloom_side, thread_side).as_deref(),
            Some(&b"agent one\nbase two\nthree\nweft four\n"[..])
        );
        assert_eq!(
            weave_text_bytes(b"base\n", b"workloom_side\n", b"thread_side\n"),
            None
        );
        assert_eq!(
            weave_text_bytes(
                b"one\nbase two\nthree\n",
                b"one\nagent two\nthree\n",
                b"one\nbase two\ninserted\nthree\n",
            )
            .as_deref(),
            Some(&b"one\nagent two\ninserted\nthree\n"[..])
        );
        assert_eq!(
            weave_text_bytes(b"base\n", b"same\n", b"same\n"),
            Some(b"same\n".to_vec())
        );
        assert_eq!(
            weave_text_bytes(b"a\0b", b"a\0workloom", b"a\0thread"),
            None
        );
        let lines = vec!["line\n".to_owned(); 8];
        assert_eq!(line_edits(&lines, &lines, 16), Some(Vec::new()));
        let unrelated = (0..8)
            .map(|line| format!("different {line}\n"))
            .collect::<Vec<_>>();
        assert!(line_edits(&lines, &unrelated, 16).is_none());
    }

    #[test]
    fn line_weave_trims_large_identical_prefixes_and_suffixes_before_budgeting() {
        let base = (0..10_000)
            .map(|line| format!("line {line}\n"))
            .collect::<Vec<_>>();
        let mut prefixed = base.clone();
        prefixed.insert(0, "new first line\n".into());
        let prefix_edits = line_edits(&base, &prefixed, 16).unwrap();
        assert_eq!(prefix_edits.len(), 1);
        assert_eq!(prefix_edits[0].start, 0);
        assert_eq!(prefix_edits[0].end, 0);
        assert_eq!(prefix_edits[0].replacement, ["new first line\n"]);

        let mut suffixed = base.clone();
        suffixed.push("new last line\n".into());
        let suffix_edits = line_edits(&base, &suffixed, 16).unwrap();
        assert_eq!(suffix_edits.len(), 1);
        assert_eq!(suffix_edits[0].start, base.len());
        assert_eq!(suffix_edits[0].end, base.len());
        assert_eq!(suffix_edits[0].replacement, ["new last line\n"]);

        let left = weave_text_bytes(
            &base.concat().into_bytes(),
            &prefixed.concat().into_bytes(),
            &suffixed.concat().into_bytes(),
        )
        .unwrap();
        let mut expected = String::from("new first line\n");
        expected.push_str(&base.concat());
        expected.push_str("new last line\n");
        assert_eq!(left, expected.into_bytes());
    }

    #[test]
    fn line_edits_find_sparse_changes_far_apart_in_a_large_file() {
        let base = (0..10_000)
            .map(|line| format!("line {line}\n"))
            .collect::<Vec<_>>();
        let mut workloom_side = base.clone();
        workloom_side[1_000] = "workloom first edit\n".into();
        workloom_side[8_000] = "workloom second edit\n".into();
        let mut thread_side = base.clone();
        thread_side[5_000] = "thread edit\n".into();

        let edits = line_edits(&base, &workloom_side, 100_000).unwrap();
        assert_eq!(edits.len(), 2);
        let woven = weave_text_bytes(
            base.concat().as_bytes(),
            workloom_side.concat().as_bytes(),
            thread_side.concat().as_bytes(),
        )
        .unwrap();
        let mut expected = workloom_side;
        expected[5_000] = "thread edit\n".into();
        assert_eq!(woven, expected.concat().into_bytes());
    }

    #[test]
    fn bounded_line_edits_reconstruct_all_short_binary_line_sequences() {
        let alphabet = ["a\n", "b\n"];
        let mut sequences = vec![Vec::new()];
        for _ in 0..4 {
            let previous = sequences.clone();
            for prefix in previous {
                if prefix.len() < 4 {
                    for line in alphabet {
                        let mut sequence = prefix.clone();
                        sequence.push(line.to_owned());
                        sequences.push(sequence);
                    }
                }
            }
        }
        sequences.sort();
        sequences.dedup();
        for base in &sequences {
            for side in &sequences {
                let edits = line_edits(base, side, 10_000).unwrap();
                let mut reconstructed = Vec::new();
                let mut cursor = 0;
                for edit in edits {
                    assert!(edit.start >= cursor);
                    reconstructed.extend(base[cursor..edit.start].iter().cloned());
                    reconstructed.extend(edit.replacement);
                    cursor = edit.end;
                }
                reconstructed.extend(base[cursor..].iter().cloned());
                assert_eq!(&reconstructed, side, "base={base:?}, side={side:?}");
            }
        }
    }
    #[test]
    fn repository_flow_on_sample_codebase() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/main.rs"), "fn main() {}\n").unwrap();
        init(dir.path()).unwrap();
        include(dir.path(), &["src/main.rs".into()]).unwrap();
        record(dir.path(), "initial sample app").unwrap();
        assert!(revision_pointer(&repo(dir.path()).unwrap())
            .unwrap()
            .is_some());
        verify(dir.path()).unwrap();
        fs::write(
            dir.path().join("src/main.rs"),
            "fn main() { println!(\"hi\"); }\n",
        )
        .unwrap();
        let root = repo(dir.path()).unwrap();
        let pending = thread_pattern(&root).unwrap();
        assert_ne!(
            swatch_id("file", &fs::read(dir.path().join("src/main.rs")).unwrap()),
            pending["src/main.rs"].file_id
        );
    }
    #[test]
    fn included_deletion_updates_diff_status_and_revision_pattern() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("file.txt"), "before\n").unwrap();
        init(dir.path()).unwrap();
        include(dir.path(), &["file.txt".into()]).unwrap();
        record(dir.path(), "add file").unwrap();
        fs::remove_file(dir.path().join("file.txt")).unwrap();
        include(dir.path(), &["file.txt".into()]).unwrap();
        let pending = read_pending_changes(&repo(dir.path()).unwrap()).unwrap();
        assert!(pending.removals.contains("file.txt"));
        assert_eq!(diff_files(dir.path(), true).unwrap()[0].change, "deleted");
        record(dir.path(), "remove file").unwrap();
        assert!(!thread_pattern(&repo(dir.path()).unwrap())
            .unwrap()
            .contains_key("file.txt"));
        verify(dir.path()).unwrap();
    }
    #[test]
    fn evolving_patch_piece_keeps_its_identity_and_new_record_gets_another() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("file.txt"), "first\n").unwrap();
        init(dir.path()).unwrap();
        include(dir.path(), &["file.txt".into()]).unwrap();
        record(dir.path(), "initial change").unwrap();
        let root = repo(dir.path()).unwrap();
        let first_id = revision_pointer(&root).unwrap().unwrap();
        let first: Revision =
            serde_json::from_slice(&get_swatch(&root, &first_id).unwrap()).unwrap();

        fs::write(dir.path().join("file.txt"), "evolved\n").unwrap();
        include(dir.path(), &["file.txt".into()]).unwrap();
        piece_command(
            dir.path(),
            &[
                "evolve".into(),
                first.piece_id.clone(),
                "-m".into(),
                "evolved change".into(),
            ],
        )
        .unwrap();
        let evolved_id = revision_pointer(&root).unwrap().unwrap();
        let evolved: Revision =
            serde_json::from_slice(&get_swatch(&root, &evolved_id).unwrap()).unwrap();
        assert_ne!(first.id, evolved.id);
        assert_eq!(evolved.piece_id, first.piece_id);
        assert_eq!(evolved.parents, vec![first.id.clone()]);
        assert_eq!(piece_revisions(&root, &first.piece_id).unwrap().len(), 2);
        piece_command(
            dir.path(),
            &["show".into(), first.piece_id.clone(), "--json".into()],
        )
        .unwrap();

        undo_seam(&root, &evolved.id, false).unwrap();
        assert_eq!(
            revision_pointer(&root).unwrap().as_deref(),
            Some(first.id.as_str())
        );
        assert_eq!(piece_revisions(&root, &first.piece_id).unwrap().len(), 2);

        fs::write(dir.path().join("file.txt"), "next change\n").unwrap();
        include(dir.path(), &["file.txt".into()]).unwrap();
        record(dir.path(), "separate change").unwrap();
        let new_revision = revision_pointer(&root).unwrap().unwrap();
        let new_revision: Revision =
            serde_json::from_slice(&get_swatch(&root, &new_revision).unwrap()).unwrap();
        assert_ne!(new_revision.piece_id, first.piece_id);
        verify(dir.path()).unwrap();
    }

    #[test]
    fn stale_piece_evolution_preserves_pending_changes() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("file.txt"), "first\n").unwrap();
        init(dir.path()).unwrap();
        include(dir.path(), &["file.txt".into()]).unwrap();
        record(dir.path(), "initial change").unwrap();
        let root = repo(dir.path()).unwrap();
        let first_id = revision_pointer(&root).unwrap().unwrap();
        let first: Revision =
            serde_json::from_slice(&get_swatch(&root, &first_id).unwrap()).unwrap();

        fs::write(dir.path().join("file.txt"), "next change\n").unwrap();
        include(dir.path(), &["file.txt".into()]).unwrap();
        record(dir.path(), "separate change").unwrap();
        fs::write(
            dir.path().join("file.txt"),
            "pending after separate change\n",
        )
        .unwrap();
        include(dir.path(), &["file.txt".into()]).unwrap();
        let result = piece_command(
            dir.path(),
            &[
                "evolve".into(),
                first.piece_id,
                "-m".into(),
                "stale evolution".into(),
            ],
        );
        assert!(result.is_err());
        assert!(!read_pending_changes(&root).unwrap().entries.is_empty());
    }

    #[test]
    fn verify_fails_when_a_referenced_file_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("file.txt"),
            vec![b'x'; SWATCH_PACK_THRESHOLD],
        )
        .unwrap();
        init(dir.path()).unwrap();
        include(dir.path(), &["file.txt".into()]).unwrap();
        record(dir.path(), "add file").unwrap();
        thread_pattern(&repo(dir.path()).unwrap())
            .unwrap()
            .remove("file.txt")
            .unwrap();
        let root = repo(dir.path()).unwrap();
        for pack in fs::read_dir(root.join("swatches")).unwrap() {
            let pack = pack.unwrap();
            if pack
                .path()
                .extension()
                .is_some_and(|extension| extension == "pws")
            {
                fs::remove_file(pack.path()).unwrap();
            }
        }
        assert!(verify(dir.path()).is_err());
    }

    #[test]
    fn record_reuses_unchanged_swatch_metadata_and_keeps_presence_guard() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("base.txt"), "base content\n").unwrap();
        init(dir.path()).unwrap();
        include(dir.path(), &["base.txt".into()]).unwrap();
        record(dir.path(), "base revision").unwrap();
        let root = repo(dir.path()).unwrap();
        let base_id = swatch_id("file", b"base content\n");
        let base_swatch = single_swatch_path(&root, &base_id);
        assert!(base_swatch.is_file());

        fs::write(&base_swatch, b"corrupt bytes\n").unwrap();
        fs::write(dir.path().join("next.txt"), "next content\n").unwrap();
        include(dir.path(), &["next.txt".into()]).unwrap();
        record(dir.path(), "record beside damaged content").unwrap();
        assert!(verify_root(&root).is_err());

        let missing = tempfile::tempdir().unwrap();
        fs::write(missing.path().join("base.txt"), "base content\n").unwrap();
        init(missing.path()).unwrap();
        include(missing.path(), &["base.txt".into()]).unwrap();
        record(missing.path(), "base revision").unwrap();
        let missing_root = repo(missing.path()).unwrap();
        fs::remove_file(single_swatch_path(&missing_root, &base_id)).unwrap();
        fs::write(missing.path().join("next.txt"), "next content\n").unwrap();
        include(missing.path(), &["next.txt".into()]).unwrap();
        let result = record(missing.path(), "refuse a missing reference");
        assert!(result.is_err());
        assert!(!read_pending_changes(&missing_root)
            .unwrap()
            .entries
            .is_empty());
    }

    #[test]
    fn verify_checks_the_workloom_state_revision_pointer() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("file.txt"), "tracked\n").unwrap();
        init(dir.path()).unwrap();
        include(dir.path(), &["file.txt".into()]).unwrap();
        record(dir.path(), "add file").unwrap();
        let root = repo(dir.path()).unwrap();
        let mut state = read_workloom_state(&root).unwrap();
        state.revision = Some("0".repeat(64));
        write_loom_state(&root, &state).unwrap();

        let error = verify_root(&root).unwrap_err();
        assert!(error.contains("file swatch not found"), "{error}");
    }
    #[test]
    fn loom_diff_is_separate_from_pending_diff() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("file.txt"), "first\n").unwrap();
        init(dir.path()).unwrap();
        include(dir.path(), &["file.txt".into()]).unwrap();
        record(dir.path(), "add file").unwrap();
        fs::write(dir.path().join("file.txt"), "second\n").unwrap();
        let pending = diff_files(dir.path(), true).unwrap();
        let unpending = diff_files(dir.path(), false).unwrap();
        assert!(pending.is_empty());
        assert_eq!(unpending.len(), 1);
        assert_eq!(unpending[0].change, "modified");
        assert_ne!(
            swatch_id("file", b"first\n"),
            swatch_id("file", b"second\n")
        );
    }
    fn write_pending_for_test(dir: &Path, advance_revision: bool) -> String {
        let root = repo(dir).unwrap();
        let pending = read_pending_changes(&root).unwrap();
        let mut pattern = thread_pattern(&root).unwrap();
        pattern.extend(pending.entries.clone());
        let mut revision = Revision {
            format: FORMAT,
            id: String::new(),
            piece_id: swatch_id("patch-piece", b"interrupted"),
            parents: revision_pointer(&root).unwrap().into_iter().collect(),
            pattern_id: store_pattern_swatch(&root, &pattern).unwrap(),
            path_count: pattern.len(),
            message: "interrupted".into(),
            timestamp: 42,
            credit: None,
        };
        revision.id = swatch_id("revision", &revision_identity_bytes(&revision).unwrap());
        let id = revision.id.clone();
        put_swatch_at(&root, &id, &serde_json::to_vec(&revision).unwrap()).unwrap();
        let pending = PendingRecord {
            thread: "weft".into(),
            revision: id.clone(),
            piece_id: revision.piece_id.clone(),
            previous_revision: revision_pointer(&root).unwrap(),
            pending_changes_id: pending_changes_id(&pending).unwrap(),
            pending_changes: pending,
            message: "interrupted".into(),
            seam_kind: "record".into(),
            stitch_runs: Vec::new(),
            resolution_provenance: Vec::new(),
        };
        atomic_write(
            &root.join("pending-record.json"),
            &serde_json::to_vec(&pending).unwrap(),
        )
        .unwrap();
        if advance_revision {
            atomic_write(&root.join("threads/weft"), id.as_bytes()).unwrap();
        }
        id
    }
    #[test]
    fn normal_recovery_check_does_not_take_lifecycle_locks_without_journals() {
        let dir = tempfile::tempdir().unwrap();
        init(dir.path()).unwrap();
        let root = repo(dir.path()).unwrap();
        assert!(!recovery_journal_present(&root).unwrap());
        assert_eq!(
            recover_repo(&root).unwrap(),
            "No interrupted Patchwork operation to recover"
        );
        assert!(!root.join("locks/trial-loom-lifecycle.lock").exists());
        assert!(!root.join("locks/workloom-lifecycle.lock").exists());
    }
    #[test]
    fn recovery_before_record_point_preserves_pending_changes() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("file.txt"), "pending").unwrap();
        init(dir.path()).unwrap();
        include(dir.path(), &["file.txt".into()]).unwrap();
        write_pending_for_test(dir.path(), false);
        assert!(recover_repo(&repo(dir.path()).unwrap())
            .unwrap()
            .contains("rolled back"));
        assert!(revision_pointer(&repo(dir.path()).unwrap())
            .unwrap()
            .is_none());
        assert!(read_pending_changes(&repo(dir.path()).unwrap())
            .unwrap()
            .entries
            .contains_key("file.txt"));
    }
    #[test]
    fn recovery_after_record_point_finishes_metadata_updates() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("file.txt"), "pending").unwrap();
        init(dir.path()).unwrap();
        include(dir.path(), &["file.txt".into()]).unwrap();
        let id = write_pending_for_test(dir.path(), true);
        assert!(recover_repo(&repo(dir.path()).unwrap())
            .unwrap()
            .contains("completed"));
        assert_eq!(
            revision_pointer(&repo(dir.path()).unwrap())
                .unwrap()
                .as_deref(),
            Some(id.as_str())
        );
        assert!(read_pending_changes(&repo(dir.path()).unwrap())
            .unwrap()
            .entries
            .is_empty());
        assert!(repo(dir.path())
            .unwrap()
            .join("seams")
            .join(format!("{id}.json"))
            .exists());
        verify(dir.path()).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn include_rejects_symlink_escape() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret"), "outside").unwrap();
        init(dir.path()).unwrap();
        symlink(outside.path(), dir.path().join("external")).unwrap();
        assert!(include(dir.path(), &["external/secret".into()])
            .unwrap_err()
            .contains("outside"));
    }
    #[cfg(unix)]
    #[test]
    fn symlinks_are_stored_as_target_bytes_without_following_them() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        symlink("../outside", dir.path().join("pointer")).unwrap();
        init(dir.path()).unwrap();
        include(dir.path(), &["pointer".into()]).unwrap();
        record(dir.path(), "store symlink").unwrap();
        let entry = thread_pattern(&repo(dir.path()).unwrap())
            .unwrap()
            .remove("pointer")
            .unwrap();
        assert_eq!(entry.kind, "symlink");
        assert_eq!(
            get_swatch(&repo(dir.path()).unwrap(), &entry.file_id).unwrap(),
            b"../outside"
        );
        verify(dir.path()).unwrap();
        let (current_bytes, current_kind, _) = read_loom_entry(&dir.path().join("pointer"))
            .unwrap()
            .unwrap();
        assert_eq!(current_kind, entry.kind);
        assert_eq!(swatch_id(&current_kind, &current_bytes), entry.file_id);
    }
    #[test]
    fn status_and_diff_respect_root_patchworkignore_patterns_and_negation() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(".patchworkignore"),
            "/target/\n*.tmp\n!important.tmp\n",
        )
        .unwrap();
        fs::create_dir(dir.path().join("target")).unwrap();
        fs::write(dir.path().join("target/build.bin"), "ignored").unwrap();
        fs::write(dir.path().join("scratch.tmp"), "ignored").unwrap();
        fs::write(dir.path().join("important.tmp"), "included by negation").unwrap();
        init(dir.path()).unwrap();
        let mut files = BTreeSet::new();
        collect_files(dir.path(), dir.path(), &mut files).unwrap();
        files.retain(|path| !is_ignored(dir.path(), path));
        assert!(!files.contains("target/build.bin"));
        assert!(!files.contains("scratch.tmp"));
        assert!(files.contains("important.tmp"));
        assert!(files.contains(".patchworkignore"));
    }
    #[test]
    fn ignore_rules_do_not_hide_already_tracked_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("tracked.txt"), "before").unwrap();
        init(dir.path()).unwrap();
        include(dir.path(), &["tracked.txt".into()]).unwrap();
        record(dir.path(), "track file").unwrap();
        fs::write(dir.path().join(".patchworkignore"), "tracked.txt\n").unwrap();
        fs::write(dir.path().join("tracked.txt"), "after").unwrap();
        let changes = diff_files(dir.path(), false).unwrap();
        assert!(changes.iter().any(|change| change.path == "tracked.txt"));
    }
    #[test]
    fn patchworkignore_is_the_only_native_ignore_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".gitignore"), "artifact.bin\n").unwrap();
        assert!(!is_ignored(dir.path(), "artifact.bin"));
        fs::write(dir.path().join(".patchworkignore"), "!artifact.bin\n").unwrap();
        assert!(!is_ignored(dir.path(), "artifact.bin"));
        fs::write(dir.path().join(".patchworkignore"), "artifact.bin\n").unwrap();
        assert!(is_ignored(dir.path(), "artifact.bin"));
    }

    #[test]
    fn project_patchworkignore_rules_override_global_rules() {
        let dir = tempfile::tempdir().unwrap();
        let global = dir.path().join("global.patchworkignore");
        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();
        fs::write(&global, "*.tmp\nallowed.tmp\nlocal-only.log\n").unwrap();
        fs::write(
            project.join(".patchworkignore"),
            "!allowed.tmp\nlocal-only.log\n!project-only.tmp\n",
        )
        .unwrap();
        fs::write(project.join("blocked.tmp"), "ignored").unwrap();
        fs::write(project.join("allowed.tmp"), "included by project rule").unwrap();
        fs::write(project.join("local-only.log"), "ignored by project rule").unwrap();
        fs::write(project.join("project-only.tmp"), "included by project rule").unwrap();

        let mut matcher = IgnoreMatcher::with_global_ignore(&project, Some(&global)).unwrap();
        assert!(matcher.is_ignored("blocked.tmp").unwrap());
        assert!(!matcher.is_ignored("allowed.tmp").unwrap());
        assert!(matcher.is_ignored("local-only.log").unwrap());
        assert!(!matcher.is_ignored("project-only.tmp").unwrap());
    }

    #[test]
    fn patchworkignore_supports_nested_globs_escapes_and_character_classes() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".gitignore"), "legacy.bin\n").unwrap();
        fs::write(
            dir.path().join(".patchworkignore"),
            "**/cache/**\n/root-only.tmp\n*.log\n!keep.log\n\\#literal\nspace\\ \n[ab].tmp\nblocked/\n!blocked/keep.txt\n",
        )
        .unwrap();
        fs::create_dir_all(dir.path().join("src/nested")).unwrap();
        fs::create_dir_all(dir.path().join("cache")).unwrap();
        fs::create_dir(dir.path().join("blocked")).unwrap();
        fs::write(
            dir.path().join("src/nested/.patchworkignore"),
            "*.generated\n!keep.generated\n",
        )
        .unwrap();

        let mut matcher = IgnoreMatcher::new(dir.path()).unwrap();
        for ignored in [
            "cache/item.bin",
            "src/cache/item.bin",
            "root-only.tmp",
            "src/error.log",
            "#literal",
            "space ",
            "a.tmp",
            "src/nested/drop.generated",
            "blocked/keep.txt",
        ] {
            assert!(
                matcher.is_ignored(ignored).unwrap(),
                "expected ignored: {ignored:?}"
            );
        }
        for included in [
            "src/root-only.tmp",
            "src/keep.log",
            "legacy.bin",
            "src/c.tmp",
            "src/nested/keep.generated",
        ] {
            assert!(
                !matcher.is_ignored(included).unwrap(),
                "expected included: {included:?}"
            );
        }
    }

    #[test]
    fn patchworkignore_loading_bounds_file_bytes_and_rule_count() {
        let dir = tempfile::tempdir().unwrap();
        let ignore = dir.path().join(".patchworkignore");
        fs::write(&ignore, vec![b'#'; MAX_PATCHWORKIGNORE_FILE_BYTES + 1]).unwrap();
        let error = IgnoreMatcher::new(dir.path()).unwrap_err();
        assert!(error.contains("exceeds the 1048576-byte limit"));

        fs::write(&ignore, "x\n".repeat(MAX_PATCHWORKIGNORE_TOTAL_RULES + 1)).unwrap();
        let error = IgnoreMatcher::new(dir.path()).unwrap_err();
        assert!(error.contains("rule total limit"));
    }

    #[test]
    fn patchworkignore_loading_bounds_nested_aggregate_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let mut parent = dir.path().to_path_buf();
        for name in ["a", "b", "c", "d", "e"] {
            parent.push(name);
            fs::create_dir(&parent).unwrap();
            fs::write(parent.join(".patchworkignore"), vec![b'#'; 900 * 1024]).unwrap();
        }
        let target = parent.join("file.txt");
        fs::write(&target, "contents").unwrap();
        let mut matcher = IgnoreMatcher::new(dir.path()).unwrap();
        let relative = target
            .strip_prefix(dir.path())
            .unwrap()
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/");
        let error = matcher.is_ignored(&relative).unwrap_err();
        assert!(error.contains("exceed the 4194304-byte total limit"));
    }

    #[test]
    fn ignore_glob_matching_rejects_over_budget_work_before_allocating() {
        let pattern = "a".repeat(2048);
        let value = "a".repeat(2048);
        let error = glob_match(&pattern, &value).unwrap_err();
        assert!(error.contains("4194304-cell matching limit"));

        let pattern = "a".repeat(MAX_IGNORE_GLOB_INPUT_BYTES);
        let error = glob_match(&pattern, "x").unwrap_err();
        assert!(error.contains("8192-byte matching limit"));
    }

    #[test]
    fn stitch_execution_allows_inspection_and_rejects_mutations() {
        for (command, args) in [
            ("status", vec![]),
            ("piece", vec!["show".into(), "piece-id".into()]),
            ("thread", vec!["list".into()]),
            (
                "loom",
                vec!["trial".into(), "compare".into(), "trial-id".into()],
            ),
            ("stitch", vec!["check".into(), "history".into()]),
        ] {
            assert!(
                stitch_command_is_read_only(command, &args),
                "expected read-only command: {command} {args:?}"
            );
        }
        for (command, args) in [
            ("include", vec!["src/lib.rs".into()]),
            ("record", vec!["-m".into(), "nested".into()]),
            ("weave", vec!["--from-thread".into(), "peer".into()]),
            ("thread", vec!["activate".into(), "peer".into()]),
            ("stitch", vec!["check".into(), "run".into(), "unit".into()]),
            ("api", vec!["dispatch".into()]),
        ] {
            assert!(
                !stitch_command_is_read_only(command, &args),
                "expected mutation to be blocked: {command} {args:?}"
            );
        }
    }

    #[test]
    fn stitch_recursion_guard_only_blocks_its_own_repository() {
        let checked = tempfile::tempdir().unwrap();
        let separate = tempfile::tempdir().unwrap();
        fs::create_dir(checked.path().join(".patchwork")).unwrap();
        fs::create_dir(separate.path().join(".patchwork")).unwrap();
        assert!(patchwork_stitch_repository_matches(
            &checked.path().join(".patchwork"),
            checked.path(),
        ));
        assert!(!patchwork_stitch_repository_matches(
            &separate.path().join(".patchwork"),
            checked.path(),
        ));
    }
}
#[cfg(feature = "observability")]
mod observability;
