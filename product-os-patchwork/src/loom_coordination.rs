use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
};

const SCHEMA_VERSION: u32 = 1;
const MAX_SESSION_BYTES: usize = 4 * 1024 * 1024;
const MAX_EVENTS_PER_SESSION: usize = 512;
const MAX_EVENT_BYTES: usize = 16 * 1024;
const MAX_HANDOFF_BYTES: usize = 64 * 1024;
const MAX_HANDOFFS_PER_SESSION: usize = 32;
const MAX_PROFILE_BYTES: usize = 64 * 1024;
const MAX_EXPORT_RECORDS: usize = 4096;
const MAX_EXPORT_BYTES: usize = 16 * 1024 * 1024;
const MAX_CONTEXT_SESSIONS: usize = 20;
const MAX_RECOMMENDATIONS: usize = 32;

fn default_visibility() -> String {
    "local".into()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ActorRecord {
    schema_version: u32,
    actor_id: String,
    kind: String,
    display_name: String,
    created_at: u64,
    updated_at: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct AgentProfile {
    schema_version: u32,
    actor_id: String,
    display_name: String,
    version: u64,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    model_family: Option<String>,
    skills: Vec<String>,
    task_types: Vec<String>,
    tools: Vec<String>,
    expertise_paths: Vec<String>,
    #[serde(default)]
    constraints: Vec<String>,
    updated_at: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct AvailabilityLease {
    schema_version: u32,
    actor_id: String,
    available_until: u64,
    offered_tools: Vec<String>,
    updated_at: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ConversationReference {
    provider: String,
    thread_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Session {
    schema_version: u32,
    id: String,
    task_id: String,
    actor_id: String,
    actor_kind: String,
    profile_id: Option<String>,
    profile_version: Option<u64>,
    workloom_id: Option<String>,
    workloom_name: Option<String>,
    thread: String,
    base_revision: Option<String>,
    observed_tip: Option<String>,
    parent_session_id: Option<String>,
    conversation_ref: Option<ConversationReference>,
    status: String,
    started_at: u64,
    updated_at: u64,
    events: Vec<ActivityEvent>,
    handoffs: Vec<HandoffSnapshot>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct EventInput {
    kind: String,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    revision_ids: Vec<String>,
    #[serde(default)]
    stitch_run_ids: Vec<String>,
    #[serde(default = "default_visibility")]
    visibility: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ActivityEvent {
    id: String,
    digest: String,
    sequence: u64,
    kind: String,
    actor_id: String,
    created_at: u64,
    summary: Option<String>,
    paths: Vec<String>,
    revision_ids: Vec<String>,
    stitch_run_ids: Vec<String>,
    visibility: String,
    idempotency_digest: Option<String>,
    redacted: bool,
}

#[derive(Serialize)]
struct EventIdentity<'a> {
    schema_version: u32,
    session_id: &'a str,
    sequence: u64,
    kind: &'a str,
    actor_id: &'a str,
    created_at: u64,
    summary: &'a Option<String>,
    paths: &'a [String],
    revision_ids: &'a [String],
    stitch_run_ids: &'a [String],
    visibility: &'a str,
    idempotency_digest: &'a Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct HandoffBody {
    goal: String,
    #[serde(default)]
    completed: Vec<String>,
    #[serde(default)]
    decisions: Vec<String>,
    #[serde(default)]
    open_items: Vec<String>,
    #[serde(default)]
    blockers: Vec<String>,
    #[serde(default)]
    validation: Vec<String>,
    #[serde(default)]
    risks: Vec<String>,
    #[serde(default)]
    next_actions: Vec<String>,
    #[serde(default)]
    evidence_ids: Vec<String>,
    #[serde(default = "default_visibility")]
    visibility: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct HandoffSnapshot {
    id: String,
    digest: String,
    version: u64,
    created_by: String,
    created_at: u64,
    through_event_sequence: u64,
    thread_tip: Option<String>,
    visibility: String,
    body: Option<HandoffBody>,
    redacted: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CoordinationExportRecord {
    schema_version: u32,
    id: String,
    source_session_id: String,
    task_id: String,
    actor_id: String,
    thread: String,
    base_revision: Option<String>,
    observed_tip: Option<String>,
    record_kind: String,
    source_record_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    import_origins: Vec<String>,
    created_at: u64,
    body: Value,
}

#[derive(Serialize)]
struct ExportIdentity<'a> {
    schema_version: u32,
    source_session_id: &'a str,
    task_id: &'a str,
    actor_id: &'a str,
    thread: &'a str,
    base_revision: &'a Option<String>,
    observed_tip: &'a Option<String>,
    record_kind: &'a str,
    source_record_id: &'a str,
    import_origins: &'a [String],
    created_at: u64,
    body: &'a Value,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CoordinationSessionExport {
    id: String,
    task_id: String,
    actor_id: String,
    actor_kind: String,
    workloom_id: Option<String>,
    workloom_name: Option<String>,
    thread: String,
    base_revision: Option<String>,
    observed_tip: Option<String>,
    parent_session_id: Option<String>,
    status: String,
    started_at: u64,
    updated_at: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ImportedBatch {
    schema_version: u32,
    origin: String,
    imported_at: u64,
    records: Vec<CoordinationExportRecord>,
}

pub(super) fn command(cwd: &Path, args: &[String]) -> Result<(), String> {
    let root = super::repo(cwd)?;
    let control = super::workloom_control_root(&root)?;
    let read_only = is_read_only(args);
    if !read_only {
        ensure_store(&control)?;
    } else {
        validate_read_store(&control)?;
    }
    let _lock = if !read_only && control.join("loom-coordination").exists() {
        Some(super::acquire_thread_lock(&control, "loom-coordination")?)
    } else {
        None
    };
    match args.first().map(String::as_str) {
        Some("session") => session_command(cwd, &control, &args[1..]),
        Some("event") => event_command(cwd, &control, &args[1..]),
        Some("handoff") => handoff_command(cwd, &control, &args[1..]),
        Some("context") => context_command(cwd, &control, &args[1..]),
        Some("profile") => profile_command(cwd, &control, &args[1..]),
        Some("availability") => availability_command(cwd, &control, &args[1..]),
        Some("recommend") => recommend_command(cwd, &control, &args[1..]),
        _ => Err("loom coordination requires session, event, handoff, context, profile, availability, or recommend".into()),
    }
}

pub(super) fn is_read_only(args: &[String]) -> bool {
    matches!(
        args.first().map(String::as_str),
        Some("context" | "recommend")
    ) || (args.first().is_some_and(|value| value == "session")
        && matches!(args.get(1).map(String::as_str), Some("list" | "show")))
        || (args.first().is_some_and(|value| value == "handoff")
            && args.get(1).is_some_and(|value| value == "show"))
        || (args.first().is_some_and(|value| value == "profile")
            && matches!(args.get(1).map(String::as_str), Some("list" | "show")))
}

pub(super) fn ensure_store(root: &Path) -> Result<PathBuf, String> {
    let store = root.join("loom-coordination");
    ensure_real_directory(&store)?;
    for name in [
        "actors",
        "profiles",
        "profile-versions",
        "sessions",
        "availability",
        "imported",
    ] {
        ensure_real_directory(&store.join(name))?;
    }
    let marker = store.join("format.json");
    if marker.exists() {
        let value: Value = read_json_regular(&marker)?;
        if value["schema_version"].as_u64() != Some(u64::from(SCHEMA_VERSION)) {
            return Err("unsupported loom coordination storage schema".into());
        }
    } else {
        super::atomic_write(
            &marker,
            &serde_json::to_vec(&json!({"schema_version":SCHEMA_VERSION}))
                .map_err(super::display)?,
        )?;
    }
    Ok(store)
}

fn validate_read_store(root: &Path) -> Result<(), String> {
    let store = root.join("loom-coordination");
    let metadata = match fs::symlink_metadata(&store) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(super::display(error)),
    };
    if !metadata.file_type().is_dir() || metadata.file_type().is_symlink() {
        return Err("loom coordination store must be a real directory".into());
    }
    let marker = store.join("format.json");
    if !marker.exists() {
        if fs::read_dir(&store)
            .map_err(super::display)?
            .next()
            .is_none()
        {
            return Ok(());
        }
        return Err("loom coordination store has records but no format marker".into());
    }
    let value = read_json_regular(&marker)?;
    if value["schema_version"].as_u64() != Some(u64::from(SCHEMA_VERSION)) {
        return Err("unsupported loom coordination storage schema".into());
    }
    Ok(())
}

fn ensure_real_directory(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() && !metadata.file_type().is_symlink() => {
            Ok(())
        }
        Ok(_) => Err(format!(
            "loom coordination path '{}' must be a real directory",
            path.display()
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(path).map_err(super::display)?;
            Ok(())
        }
        Err(error) => Err(super::display(error)),
    }
}

fn read_json_regular(path: &Path) -> Result<Value, String> {
    let metadata = fs::symlink_metadata(path).map_err(super::display)?;
    if !metadata.file_type().is_file() || metadata.file_type().is_symlink() {
        return Err(format!(
            "loom coordination record '{}' is not a regular file",
            path.display()
        ));
    }
    serde_json::from_slice(&fs::read(path).map_err(super::display)?).map_err(super::display)
}

fn store_path(root: &Path, collection: &str, id: &str) -> Result<PathBuf, String> {
    validate_record_id(id)?;
    Ok(root
        .join("loom-coordination")
        .join(collection)
        .join(format!("{id}.json")))
}

fn profile_version_path(root: &Path, actor_id: &str, version: u64) -> Result<PathBuf, String> {
    validate_actor_id(actor_id)?;
    if version == 0 {
        return Err("agent profile version must be positive".into());
    }
    Ok(root
        .join("loom-coordination/profile-versions")
        .join(actor_id)
        .join(format!("{version}.json")))
}

fn validate_record_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(
            "loom coordination ID must contain 1 to 128 ASCII letters, digits, '.', '_' or '-'"
                .into(),
        );
    }
    Ok(())
}

fn validate_actor_id(id: &str) -> Result<(), String> {
    validate_record_id(id)?;
    if id == "." || id == ".." {
        return Err("actor ID cannot be '.' or '..'".into());
    }
    Ok(())
}

fn validate_revision_id(id: &str) -> Result<(), String> {
    if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("invalid Patchwork revision ID '{id}'"));
    }
    Ok(())
}

fn validate_label(value: &str, label: &str) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
        return Err(format!(
            "{label} must contain 1 to 256 printable characters"
        ));
    }
    Ok(())
}

fn current_actor_id(args: &[String]) -> Result<String, String> {
    let supplied = option_value(args, "--actor-id")?;
    let authorized = env::var("PATCHWORK_AGENT_ACTOR_ID").ok();
    if let (Some(authorized), Some(supplied)) = (authorized.as_deref(), supplied.as_deref()) {
        if authorized != supplied {
            return Err("actor ID does not match the authorized Patchwork capability".into());
        }
    }
    let actor = authorized
        .or(supplied)
        .or_else(|| env::var("PATCHWORK_ACTOR_ID").ok())
        .or_else(|| env::var("USER").ok())
        .or_else(|| env::var("USERNAME").ok())
        .ok_or("loom coordination requires an actor ID")?;
    validate_actor_id(&actor)?;
    Ok(actor)
}

fn current_actor_kind() -> &'static str {
    if env::var_os("PATCHWORK_AGENT_ACTOR_ID").is_some() {
        "agent"
    } else {
        "human"
    }
}

fn requested_actor_kind(flags: &BTreeMap<String, Vec<String>>) -> Result<String, String> {
    let requested = one(flags, "--kind")?.unwrap_or(current_actor_kind());
    if env::var_os("PATCHWORK_AGENT_ACTOR_ID").is_some() && requested != "agent" {
        return Err("an authorized agent capability cannot record a different actor kind".into());
    }
    if !matches!(requested, "human" | "agent" | "service") {
        return Err("actor kind must be human, agent, or service".into());
    }
    Ok(requested.to_owned())
}

fn record_actor(root: &Path, actor_id: &str, kind: &str, display: &str) -> Result<(), String> {
    validate_actor_id(actor_id)?;
    if !matches!(kind, "human" | "agent" | "service") {
        return Err("actor kind must be human, agent, or service".into());
    }
    validate_label(display, "actor display name")?;
    let path = store_path(root, "actors", actor_id)?;
    let now = super::unix_time()?;
    let record = if path.exists() {
        let previous: ActorRecord =
            serde_json::from_value(read_json_regular(&path)?).map_err(super::display)?;
        if previous.kind != kind {
            return Err(format!("actor '{actor_id}' is already recorded as {}; refusing to change its identity kind", previous.kind));
        }
        ActorRecord {
            schema_version: SCHEMA_VERSION,
            actor_id: actor_id.into(),
            kind: previous.kind,
            display_name: if display == actor_id {
                previous.display_name
            } else {
                display.into()
            },
            created_at: previous.created_at,
            updated_at: now,
        }
    } else {
        ActorRecord {
            schema_version: SCHEMA_VERSION,
            actor_id: actor_id.into(),
            kind: kind.into(),
            display_name: display.into(),
            created_at: now,
            updated_at: now,
        }
    };
    write_bounded(&path, &record, MAX_PROFILE_BYTES)
}

fn read_session(root: &Path, id: &str) -> Result<Session, String> {
    validate_record_id(id)?;
    let path = store_path(root, "sessions", id)?;
    let metadata = fs::metadata(&path).map_err(super::display)?;
    if metadata.len() as usize > MAX_SESSION_BYTES {
        return Err("loom session exceeds the 4 MiB record limit".into());
    }
    let session: Session =
        serde_json::from_value(read_json_regular(&path)?).map_err(super::display)?;
    validate_session(root, &session)?;
    Ok(session)
}

fn write_session(root: &Path, session: &Session) -> Result<(), String> {
    validate_session(root, session)?;
    write_bounded(
        &store_path(root, "sessions", &session.id)?,
        session,
        MAX_SESSION_BYTES,
    )
}

fn write_bounded(path: &Path, value: &impl Serialize, limit: usize) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(super::display)?;
    if bytes.len() > limit {
        return Err(format!(
            "loom coordination record exceeds the {limit}-byte limit"
        ));
    }
    super::atomic_write(path, &bytes)
}

fn validate_session(root: &Path, session: &Session) -> Result<(), String> {
    if session.schema_version != SCHEMA_VERSION {
        return Err("unsupported loom session schema".into());
    }
    validate_record_id(&session.id)?;
    validate_label(&session.task_id, "task ID")?;
    validate_actor_id(&session.actor_id)?;
    if !matches!(session.actor_kind.as_str(), "human" | "agent" | "service") {
        return Err("loom session has an invalid actor kind".into());
    }
    if let Some(parent) = session.parent_session_id.as_deref() {
        validate_record_id(parent)?;
    }
    if let Some(profile_id) = session.profile_id.as_deref() {
        validate_actor_id(profile_id)?;
        let version = session
            .profile_version
            .ok_or("loom session profile reference has no version")?;
        read_profile_version(root, profile_id, version)?;
    } else if session.profile_version.is_some() {
        return Err("loom session profile version has no profile reference".into());
    }
    super::validate_thread_name(&session.thread)?;
    if !matches!(
        session.status.as_str(),
        "active" | "handed_off" | "completed"
    ) {
        return Err("loom session has an invalid status".into());
    }
    for revision in session
        .base_revision
        .iter()
        .chain(session.observed_tip.iter())
    {
        validate_revision_id(revision)?;
        super::verify_revision_pattern(root, revision)?;
    }
    if session.status == "handed_off" && session.handoffs.is_empty() {
        return Err("handed-off loom session has no handoff snapshot".into());
    }
    if session.events.len() > MAX_EVENTS_PER_SESSION
        || session.handoffs.len() > MAX_HANDOFFS_PER_SESSION
    {
        return Err("loom session exceeds its event or handoff limit".into());
    }
    for (index, event) in session.events.iter().enumerate() {
        validate_event(&session.id, event)?;
        if event.sequence != index as u64 + 1 {
            return Err("loom session event sequence is not contiguous".into());
        }
    }
    for (index, handoff) in session.handoffs.iter().enumerate() {
        validate_handoff(session, handoff)?;
        if handoff.version != index as u64 + 1 {
            return Err("loom handoff versions are not contiguous".into());
        }
        if handoff.through_event_sequence > session.events.len() as u64 {
            return Err(
                "loom handoff references an event sequence beyond the session history".into(),
            );
        }
    }
    Ok(())
}

fn event_identity<'a>(session_id: &'a str, event: &'a ActivityEvent) -> EventIdentity<'a> {
    EventIdentity {
        schema_version: SCHEMA_VERSION,
        session_id,
        sequence: event.sequence,
        kind: &event.kind,
        actor_id: &event.actor_id,
        created_at: event.created_at,
        summary: &event.summary,
        paths: &event.paths,
        revision_ids: &event.revision_ids,
        stitch_run_ids: &event.stitch_run_ids,
        visibility: &event.visibility,
        idempotency_digest: &event.idempotency_digest,
    }
}

fn event_digest(session_id: &str, event: &ActivityEvent) -> Result<String, String> {
    let bytes = serde_json::to_vec(&event_identity(session_id, event)).map_err(super::display)?;
    Ok(super::swatch_id("loom-coordination-event", &bytes))
}

fn validate_event(session_id: &str, event: &ActivityEvent) -> Result<(), String> {
    validate_revision_id(&event.digest)?;
    validate_revision_id(&event.id)?;
    validate_actor_id(&event.actor_id)?;
    if !matches!(
        event.kind.as_str(),
        "started"
            | "checkpoint"
            | "decision"
            | "validation"
            | "revision_recorded"
            | "handoff"
            | "resumed"
            | "completed"
            | "redacted"
    ) {
        return Err("loom activity event has an unsupported kind".into());
    }
    if !matches!(event.visibility.as_str(), "local" | "exportable") {
        return Err("loom activity visibility must be local or exportable".into());
    }
    if let Some(summary) = event.summary.as_deref() {
        if summary.len() > MAX_EVENT_BYTES || summary.chars().any(char::is_control) {
            return Err("loom activity summary is too large or contains control characters".into());
        }
    }
    for path in &event.paths {
        super::validate_repo_path(path)?;
    }
    for revision in &event.revision_ids {
        validate_revision_id(revision)?;
    }
    if !event.redacted && event.digest != event_digest(session_id, event)? {
        return Err(format!("loom activity event digest mismatch: {}", event.id));
    }
    if event.redacted && event.summary.is_some() {
        return Err("redacted loom activity event still contains its summary".into());
    }
    Ok(())
}

fn validate_handoff(session: &Session, handoff: &HandoffSnapshot) -> Result<(), String> {
    validate_revision_id(&handoff.id)?;
    validate_revision_id(&handoff.digest)?;
    validate_actor_id(&handoff.created_by)?;
    if !matches!(handoff.visibility.as_str(), "local" | "exportable") {
        return Err("loom handoff visibility must be local or exportable".into());
    }
    if let Some(tip) = handoff.thread_tip.as_deref() {
        validate_revision_id(tip)?;
    }
    if !handoff.redacted {
        let body = handoff
            .body
            .as_ref()
            .ok_or("loom handoff body is missing")?;
        validate_handoff_body(body)?;
        if body.visibility != handoff.visibility {
            return Err("loom handoff visibility does not match its snapshot body".into());
        }
        let identity = serde_json::to_vec(&(
            session.id.as_str(),
            handoff.version,
            handoff.created_by.as_str(),
            handoff.created_at,
            handoff.through_event_sequence,
            &handoff.thread_tip,
            handoff.visibility.as_str(),
            body,
        ))
        .map_err(super::display)?;
        if super::swatch_id("loom-coordination-handoff", &identity) != handoff.digest
            || handoff.id != handoff.digest
        {
            return Err(format!("loom handoff digest mismatch: {}", handoff.id));
        }
    } else if handoff.body.is_some() {
        return Err("redacted loom handoff still contains its summary".into());
    }
    Ok(())
}

fn validate_handoff_body(body: &HandoffBody) -> Result<(), String> {
    validate_label(&body.goal, "handoff goal")?;
    if !matches!(body.visibility.as_str(), "local" | "exportable") {
        return Err("handoff visibility must be local or exportable".into());
    }
    for list in [
        &body.completed,
        &body.decisions,
        &body.open_items,
        &body.blockers,
        &body.validation,
        &body.risks,
        &body.next_actions,
        &body.evidence_ids,
    ] {
        if list.len() > 64 {
            return Err("handoff list exceeds 64 entries".into());
        }
        for value in list {
            validate_label(value, "handoff entry")?;
        }
    }
    for evidence in &body.evidence_ids {
        if evidence.len() == 64 && evidence.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        validate_record_id(evidence)?;
    }
    let bytes = serde_json::to_vec(body).map_err(super::display)?;
    if bytes.len() > MAX_HANDOFF_BYTES {
        return Err("handoff summary exceeds the 64 KiB limit".into());
    }
    Ok(())
}

fn append_event(
    root: &Path,
    session: &mut Session,
    actor_id: &str,
    mut input: EventInput,
    idempotency_key: Option<&str>,
) -> Result<ActivityEvent, String> {
    validate_actor_id(actor_id)?;
    if !matches!(
        input.kind.as_str(),
        "started"
            | "context_attached"
            | "checkpoint"
            | "decision"
            | "validation"
            | "revision_recorded"
            | "handoff"
            | "resumed"
            | "completed"
            | "redacted"
    ) {
        return Err("unsupported loom activity event kind".into());
    }
    if !matches!(input.visibility.as_str(), "local" | "exportable") {
        return Err("event visibility must be local or exportable".into());
    }
    if let Some(summary) = input.summary.as_deref() {
        if summary.len() > MAX_EVENT_BYTES || summary.chars().any(char::is_control) {
            return Err("event summary is too large or contains control characters".into());
        }
    }
    if input.paths.len() > 128 || input.revision_ids.len() > 64 || input.stitch_run_ids.len() > 64 {
        return Err("event exceeds its path or evidence-reference limit".into());
    }
    for path in &input.paths {
        super::validate_repo_path(path)?;
    }
    for revision in &input.revision_ids {
        validate_revision_id(revision)?;
    }
    input.paths = normalize_strings(input.paths, "event path")?;
    input.revision_ids = normalize_strings(input.revision_ids, "revision ID")?;
    input.stitch_run_ids = normalize_strings(input.stitch_run_ids, "stitch run ID")?;
    let idempotency_digest = idempotency_key
        .map(|key| super::swatch_id("loom-coordination-idempotency", key.as_bytes()));
    if let Some(digest) = idempotency_digest.as_deref() {
        if let Some(previous) = session
            .events
            .iter()
            .find(|event| event.idempotency_digest.as_deref() == Some(digest))
        {
            if previous.kind == input.kind
                && previous.summary == input.summary
                && previous.paths == input.paths
                && previous.revision_ids == input.revision_ids
                && previous.stitch_run_ids == input.stitch_run_ids
                && previous.visibility == input.visibility
            {
                return Ok(previous.clone());
            }
            return Err("loom event idempotency key was already used for different content".into());
        }
    }
    if session.events.len() >= MAX_EVENTS_PER_SESSION {
        return Err("loom session reached its 512-event limit".into());
    }
    let mut event = ActivityEvent {
        id: String::new(),
        digest: String::new(),
        sequence: session.events.len() as u64 + 1,
        kind: input.kind,
        actor_id: actor_id.into(),
        created_at: super::unix_time()?,
        summary: input.summary,
        paths: input.paths,
        revision_ids: input.revision_ids,
        stitch_run_ids: input.stitch_run_ids,
        visibility: input.visibility,
        idempotency_digest,
        redacted: false,
    };
    event.digest = event_digest(&session.id, &event)?;
    event.id = event.digest.clone();
    let encoded = serde_json::to_vec(&event).map_err(super::display)?;
    if encoded.len() > MAX_EVENT_BYTES {
        return Err("activity event exceeds the 16 KiB limit".into());
    }
    session.events.push(event.clone());
    session.updated_at = super::unix_time()?;
    write_session(root, session)?;
    Ok(event)
}

fn normalize_strings(mut values: Vec<String>, label: &str) -> Result<Vec<String>, String> {
    for value in &values {
        validate_label(value, label)?;
    }
    values.sort();
    values.dedup();
    Ok(values)
}

fn parse_flags(
    args: &[String],
    value_flags: &[&str],
    boolean_flags: &[&str],
) -> Result<BTreeMap<String, Vec<String>>, String> {
    let mut parsed = BTreeMap::<String, Vec<String>>::new();
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        if boolean_flags.contains(&flag) {
            parsed
                .entry(flag.to_owned())
                .or_default()
                .push("true".into());
            index += 1;
        } else if value_flags.contains(&flag) {
            let value = args
                .get(index + 1)
                .filter(|value| !value.starts_with("--"))
                .ok_or_else(|| format!("{flag} requires a value"))?;
            parsed
                .entry(flag.to_owned())
                .or_default()
                .push(value.clone());
            index += 2;
        } else {
            return Err(format!("unsupported loom coordination option '{flag}'"));
        }
    }
    Ok(parsed)
}

fn one<'a>(
    flags: &'a BTreeMap<String, Vec<String>>,
    name: &str,
) -> Result<Option<&'a str>, String> {
    match flags.get(name).map(Vec::as_slice).unwrap_or_default() {
        [] => Ok(None),
        [value] => Ok(Some(value)),
        _ => Err(format!("{name} may be provided only once")),
    }
}

fn many(flags: &BTreeMap<String, Vec<String>>, name: &str) -> Vec<String> {
    flags.get(name).cloned().unwrap_or_default()
}

fn option_value(args: &[String], name: &str) -> Result<Option<String>, String> {
    let values: Vec<_> = args
        .windows(2)
        .filter(|pair| pair[0] == name)
        .map(|pair| pair[1].clone())
        .collect();
    match values.as_slice() {
        [] => Ok(None),
        [value] => Ok(Some(value.clone())),
        _ => Err(format!("{name} may be provided only once")),
    }
}

fn bool_flag(args: &[String], name: &str) -> Result<bool, String> {
    if args.iter().filter(|arg| arg.as_str() == name).count() > 1 {
        return Err(format!("{name} may be provided only once"));
    }
    Ok(args.iter().any(|arg| arg == name))
}

fn json_output(args: &[String]) -> Result<bool, String> {
    bool_flag(args, "--json")
}

fn read_input_file<T: for<'de> Deserialize<'de>>(path: &str, limit: usize) -> Result<T, String> {
    let metadata = fs::symlink_metadata(path).map_err(super::display)?;
    if !metadata.file_type().is_file() || metadata.file_type().is_symlink() {
        return Err("loom coordination input must be a regular file".into());
    }
    if metadata.len() as usize > limit {
        return Err(format!(
            "loom coordination input exceeds the {limit}-byte limit"
        ));
    }
    serde_json::from_slice(&fs::read(path).map_err(super::display)?).map_err(super::display)
}

fn session_command(cwd: &Path, root: &Path, args: &[String]) -> Result<(), String> {
    let action = args
        .first()
        .map(String::as_str)
        .ok_or("session requires start, list, show, finish, or resume")?;
    match action {
        "start" => start_session(cwd, root, &args[1..]),
        "list" => list_sessions(root, &args[1..]),
        "show" => show_session(root, &args[1..]),
        "finish" => finish_session(root, &args[1..]),
        "resume" => resume_session(cwd, root, &args[1..]),
        _ => Err("session requires start, list, show, finish, or resume".into()),
    }
}

fn start_session(cwd: &Path, root: &Path, args: &[String]) -> Result<(), String> {
    let values = [
        "--task-id",
        "--actor-id",
        "--kind",
        "--display-name",
        "--thread",
        "--from-revision",
        "--profile-id",
        "--conversation-provider",
        "--conversation-thread",
    ];
    let flags = parse_flags(args, &values, &["--json"])?;
    let actor_id = current_actor_id(args)?;
    let kind = requested_actor_kind(&flags)?;
    let display = one(&flags, "--display-name")?.unwrap_or(&actor_id);
    let workloom = super::read_workloom_context(&super::repo(cwd)?)?;
    let task_id = one(&flags, "--task-id")?
        .or(workloom
            .as_ref()
            .and_then(|record| record.task_id.as_deref()))
        .ok_or("session start requires --task-id outside a task Workloom")?;
    if workloom
        .as_ref()
        .and_then(|record| record.task_id.as_deref())
        .is_some_and(|workloom_task| workloom_task != task_id)
    {
        return Err("session task ID does not match the active Workloom".into());
    }
    validate_label(task_id, "task ID")?;
    let repo_root = super::repo(cwd)?;
    let thread = match one(&flags, "--thread")? {
        Some(value) => value.to_owned(),
        None => super::active_thread(&repo_root)?,
    };
    super::validate_thread_name(&thread)?;
    let current_tip = super::revision_for_thread(&repo_root, &thread)?;
    let base_revision = one(&flags, "--from-revision")?
        .map(str::to_owned)
        .or_else(|| current_tip.clone());
    if let Some(revision) = base_revision.as_deref() {
        validate_revision_id(revision)?;
    }
    let profile_id = one(&flags, "--profile-id")?.map(str::to_owned);
    let profile = if let Some(profile_id) = profile_id.as_deref() {
        if profile_id != actor_id {
            return Err("agent profile ID must match the session actor ID".into());
        }
        Some(read_profile(root, profile_id)?)
    } else {
        None
    };
    let conversation_provider = one(&flags, "--conversation-provider")?;
    let conversation_thread = one(&flags, "--conversation-thread")?;
    let conversation_ref = match (conversation_provider, conversation_thread) {
        (None, None) => None,
        (Some(provider), Some(thread_id)) => {
            validate_label(provider, "conversation provider")?;
            validate_label(thread_id, "conversation thread ID")?;
            Some(ConversationReference {
                provider: provider.into(),
                thread_id: thread_id.into(),
            })
        }
        _ => {
            return Err(
                "conversation provider and conversation thread must be supplied together".into(),
            )
        }
    };
    let actor_kind = kind;
    record_actor(root, &actor_id, &actor_kind, display)?;
    let timestamp = super::unix_time()?;
    let id_material = format!(
        "{}:{}:{}",
        timestamp,
        std::process::id(),
        super::temporary_file_nonce()
    );
    let id = super::swatch_id("loom-coordination-session", id_material.as_bytes());
    let mut session = Session {
        schema_version: SCHEMA_VERSION,
        id,
        task_id: task_id.into(),
        actor_id: actor_id.clone(),
        actor_kind,
        profile_id: profile.as_ref().map(|_| actor_id.clone()),
        profile_version: profile.as_ref().map(|value| value.version),
        workloom_id: workloom.as_ref().map(|record| record.id.clone()),
        workloom_name: workloom.as_ref().map(|record| record.name.clone()),
        thread,
        base_revision,
        observed_tip: current_tip,
        parent_session_id: None,
        conversation_ref,
        status: "active".into(),
        started_at: timestamp,
        updated_at: timestamp,
        events: Vec::new(),
        handoffs: Vec::new(),
    };
    let event = EventInput {
        kind: "started".into(),
        summary: Some("Session started".into()),
        paths: Vec::new(),
        revision_ids: session.base_revision.iter().cloned().collect(),
        stitch_run_ids: Vec::new(),
        visibility: "local".into(),
    };
    append_event(root, &mut session, &actor_id, event, None)?;
    let json_output = json_output(args)?;
    if json_output {
        println!(
            "{}",
            serde_json::to_string(&json!({"schema_version":1,"session":session}))
                .map_err(super::display)?
        );
    } else {
        println!(
            "Started loom session {} for '{}' on thread '{}'",
            session.id, session.task_id, session.thread
        );
    }
    Ok(())
}

fn list_sessions(root: &Path, args: &[String]) -> Result<(), String> {
    let flags = parse_flags(
        args,
        &["--task-id", "--thread", "--actor-id", "--status", "--limit"],
        &["--json"],
    )?;
    let task = one(&flags, "--task-id")?;
    let thread = one(&flags, "--thread")?;
    let actor = one(&flags, "--actor-id")?;
    let status = one(&flags, "--status")?;
    let limit = one(&flags, "--limit")?
        .map(|value| {
            value
                .parse::<usize>()
                .map_err(|_| "--limit requires a positive integer")
        })
        .transpose()?
        .unwrap_or(50);
    if limit == 0 || limit > 500 {
        return Err("--limit must be from 1 to 500".into());
    }
    if let Some(actor) = actor {
        validate_actor_id(actor)?;
    }
    if let Some(thread) = thread {
        super::validate_thread_name(thread)?;
    }
    if let Some(status) = status {
        if !matches!(status, "active" | "handed_off" | "completed") {
            return Err("invalid session status filter".into());
        }
    }
    let mut sessions = read_all_sessions(root)?;
    sessions.retain(|session| {
        task.map_or(true, |task| session.task_id == task)
            && thread.map_or(true, |thread| session.thread == thread)
            && actor.map_or(true, |actor| session.actor_id == actor)
            && status.map_or(true, |status| session.status == status)
    });
    sessions.sort_by(|left, right| {
        right
            .updated_at
            .cmp(&left.updated_at)
            .then_with(|| left.id.cmp(&right.id))
    });
    sessions.truncate(limit);
    if json_output(args)? {
        println!(
            "{}",
            serde_json::to_string(&json!({"schema_version":1,"sessions":sessions}))
                .map_err(super::display)?
        );
    } else if sessions.is_empty() {
        println!("No loom sessions");
    } else {
        for session in sessions {
            println!(
                "{}  {}  {}  {}  {}",
                session.id, session.status, session.actor_id, session.thread, session.task_id
            );
        }
    }
    Ok(())
}

fn show_session(root: &Path, args: &[String]) -> Result<(), String> {
    let id = args.first().ok_or("session show requires a session ID")?;
    let _ = parse_flags(&args[1..], &[], &["--json"])?;
    let session = read_session(root, id)?;
    if json_output(&args[1..])? {
        println!(
            "{}",
            serde_json::to_string(&json!({"schema_version":1,"session":session}))
                .map_err(super::display)?
        );
    } else {
        println!("Session {} [{}]", session.id, session.status);
        println!(
            "Task: {} | Actor: {} | Thread: {} | Tip: {}",
            session.task_id,
            session.actor_id,
            session.thread,
            session.observed_tip.as_deref().unwrap_or("empty")
        );
        println!(
            "Events: {} | Handoffs: {}",
            session.events.len(),
            session.handoffs.len()
        );
    }
    Ok(())
}

fn finish_session(root: &Path, args: &[String]) -> Result<(), String> {
    let id = args.first().ok_or("session finish requires a session ID")?;
    let flags = parse_flags(&args[1..], &["--actor-id", "--summary"], &["--json"])?;
    let actor = current_actor_id(&args[1..])?;
    let mut session = read_session(root, id)?;
    if session.status != "active" {
        return Err("only an active loom session can be finished".into());
    }
    session.status = "completed".into();
    session.observed_tip = super::revision_for_thread(root, &session.thread)?;
    let event = EventInput {
        kind: "completed".into(),
        summary: one(&flags, "--summary")?.map(str::to_owned),
        paths: Vec::new(),
        revision_ids: session.observed_tip.iter().cloned().collect(),
        stitch_run_ids: Vec::new(),
        visibility: "local".into(),
    };
    append_event(root, &mut session, &actor, event, None)?;
    if json_output(&args[1..])? {
        println!(
            "{}",
            serde_json::to_string(&json!({"schema_version":1,"session":session}))
                .map_err(super::display)?
        );
    } else {
        println!("Finished loom session {}", session.id);
    }
    Ok(())
}

fn resume_session(cwd: &Path, root: &Path, args: &[String]) -> Result<(), String> {
    let source_id = args
        .first()
        .ok_or("session resume requires a source session ID")?;
    let flags = parse_flags(
        &args[1..],
        &[
            "--actor-id",
            "--kind",
            "--display-name",
            "--profile-id",
            "--conversation-provider",
            "--conversation-thread",
        ],
        &["--json"],
    )?;
    let actor_id = current_actor_id(&args[1..])?;
    let kind = requested_actor_kind(&flags)?;
    let source = read_session(root, source_id)?;
    if source.status == "active" {
        return Err("source session must be handed off or completed before takeover".into());
    }
    let current_root = super::repo(cwd)?;
    let workloom = super::read_workloom_context(&current_root)?;
    if source.workloom_id.as_deref() != workloom.as_ref().map(|record| record.id.as_str()) {
        return Err("takeover Workloom does not match the source session".into());
    }
    let now = super::unix_time()?;
    let id = super::swatch_id(
        "loom-coordination-session",
        format!(
            "{}:{}:{}",
            now,
            std::process::id(),
            super::temporary_file_nonce()
        )
        .as_bytes(),
    );
    record_actor(
        root,
        &actor_id,
        &kind,
        one(&flags, "--display-name")?.unwrap_or(&actor_id),
    )?;
    let profile = one(&flags, "--profile-id")?
        .map(|value| {
            if value != actor_id {
                return Err("agent profile ID must match the session actor ID".into());
            }
            read_profile(root, value)
        })
        .transpose()?;
    let conversation_ref = match (
        one(&flags, "--conversation-provider")?,
        one(&flags, "--conversation-thread")?,
    ) {
        (None, None) => None,
        (Some(provider), Some(thread_id)) => Some(ConversationReference {
            provider: provider.into(),
            thread_id: thread_id.into(),
        }),
        _ => {
            return Err(
                "conversation provider and conversation thread must be supplied together".into(),
            )
        }
    };
    let mut session = Session {
        schema_version: SCHEMA_VERSION,
        id,
        task_id: source.task_id.clone(),
        actor_id: actor_id.clone(),
        actor_kind: kind.clone(),
        profile_id: profile.as_ref().map(|_| actor_id.clone()),
        profile_version: profile.map(|value| value.version),
        workloom_id: workloom
            .as_ref()
            .map(|record| record.id.clone())
            .or(source.workloom_id.clone()),
        workloom_name: workloom
            .as_ref()
            .map(|record| record.name.clone())
            .or(source.workloom_name.clone()),
        thread: source.thread.clone(),
        base_revision: source.observed_tip.clone().or(source.base_revision.clone()),
        observed_tip: super::revision_for_thread(&current_root, &source.thread)?,
        parent_session_id: Some(source.id.clone()),
        conversation_ref,
        status: "active".into(),
        started_at: now,
        updated_at: now,
        events: Vec::new(),
        handoffs: Vec::new(),
    };
    let resumed_revisions = session.base_revision.iter().cloned().collect();
    append_event(
        root,
        &mut session,
        &actor_id,
        EventInput {
            kind: "resumed".into(),
            summary: Some(format!("Took over from session {}", source.id)),
            paths: Vec::new(),
            revision_ids: resumed_revisions,
            stitch_run_ids: Vec::new(),
            visibility: "local".into(),
        },
        None,
    )?;
    if json_output(&args[1..])? {
        println!(
            "{}",
            serde_json::to_string(&json!({"schema_version":1,"session":session}))
                .map_err(super::display)?
        );
    } else {
        println!(
            "Resumed task '{}' in session {}",
            session.task_id, session.id
        );
    }
    Ok(())
}

fn event_command(cwd: &Path, root: &Path, args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("append") => append_event_command(cwd, root, &args[1..]),
        Some("redact") => redact_event_command(root, &args[1..]),
        _ => Err("event requires append or redact".into()),
    }
}

fn append_event_command(_cwd: &Path, root: &Path, args: &[String]) -> Result<(), String> {
    let session_id = args.first().ok_or("event append requires a session ID")?;
    let flags = parse_flags(
        &args[1..],
        &["--from-json", "--actor-id", "--idempotency-key"],
        &["--json"],
    )?;
    let input: EventInput = read_input_file(
        one(&flags, "--from-json")?.ok_or("event append requires --from-json <file>")?,
        MAX_EVENT_BYTES,
    )?;
    if !matches!(
        input.kind.as_str(),
        "checkpoint" | "decision" | "validation" | "revision_recorded" | "context_attached"
    ) {
        return Err("event append kind must be checkpoint, context_attached, decision, validation, or revision_recorded".into());
    }
    let actor = current_actor_id(&args[1..])?;
    let mut session = read_session(root, session_id)?;
    if session.status != "active" {
        return Err("activity can only be appended to an active loom session".into());
    }
    let event = append_event(
        root,
        &mut session,
        &actor,
        input,
        one(&flags, "--idempotency-key")?,
    )?;
    if json_output(&args[1..])? {
        println!(
            "{}",
            serde_json::to_string(
                &json!({"schema_version":1,"event":event,"session_id":session.id})
            )
            .map_err(super::display)?
        );
    } else {
        println!("Recorded {} event {}", event.kind, event.id);
    }
    Ok(())
}

fn redact_event_command(root: &Path, args: &[String]) -> Result<(), String> {
    let session_id = args
        .first()
        .ok_or("event redact requires a session ID and event ID")?;
    let event_id = args.get(1).ok_or("event redact requires an event ID")?;
    let _ = parse_flags(&args[2..], &["--actor-id"], &["--json"])?;
    let actor = current_actor_id(&args[2..])?;
    let mut session = read_session(root, session_id)?;
    {
        let event = session
            .events
            .iter_mut()
            .find(|event| event.id == *event_id)
            .ok_or("unknown loom activity event")?;
        if event.redacted {
            return Err("loom activity event is already redacted".into());
        }
        event.summary = None;
        event.redacted = true;
    }
    session.updated_at = super::unix_time()?;
    let redaction = EventInput {
        kind: "redacted".into(),
        summary: Some(format!("Redacted event {} by {}", event_id, actor)),
        paths: Vec::new(),
        revision_ids: Vec::new(),
        stitch_run_ids: Vec::new(),
        visibility: "local".into(),
    };
    append_event(root, &mut session, &actor, redaction, None)?;
    if json_output(&args[2..])? {
        println!(
            "{}",
            serde_json::to_string(&json!({"schema_version":1,"redacted":true,"event_id":event_id}))
                .map_err(super::display)?
        );
    } else {
        println!("Redacted event {event_id}");
    }
    Ok(())
}

fn handoff_command(cwd: &Path, root: &Path, args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("set") => set_handoff(cwd, root, &args[1..]),
        Some("show") => show_handoff(root, &args[1..]),
        Some("redact") => redact_handoff(root, &args[1..]),
        _ => Err("handoff requires set, show, or redact".into()),
    }
}

fn set_handoff(cwd: &Path, root: &Path, args: &[String]) -> Result<(), String> {
    let id = args.first().ok_or("handoff set requires a session ID")?;
    let flags = parse_flags(&args[1..], &["--from-json", "--actor-id"], &["--json"])?;
    let body: HandoffBody = read_input_file(
        one(&flags, "--from-json")?.ok_or("handoff set requires --from-json <file>")?,
        MAX_HANDOFF_BYTES,
    )?;
    validate_handoff_body(&body)?;
    let actor = current_actor_id(&args[1..])?;
    let mut session = read_session(root, id)?;
    let source_root = super::repo(cwd)?;
    session.observed_tip = super::revision_for_thread(&source_root, &session.thread)?;
    if session.handoffs.len() >= MAX_HANDOFFS_PER_SESSION {
        return Err("loom session reached its 32-handoff limit".into());
    }
    let version = session.handoffs.len() as u64 + 1;
    let created_at = super::unix_time()?;
    let through_event_sequence = session.events.len() as u64;
    let identity = serde_json::to_vec(&(
        session.id.as_str(),
        version,
        actor.as_str(),
        created_at,
        through_event_sequence,
        &session.observed_tip,
        body.visibility.as_str(),
        &body,
    ))
    .map_err(super::display)?;
    let digest = super::swatch_id("loom-coordination-handoff", &identity);
    let handoff = HandoffSnapshot {
        id: digest.clone(),
        digest,
        version,
        created_by: actor.clone(),
        created_at,
        through_event_sequence,
        thread_tip: session.observed_tip.clone(),
        visibility: body.visibility.clone(),
        body: Some(body),
        redacted: false,
    };
    session.handoffs.push(handoff.clone());
    session.status = "handed_off".into();
    append_event(
        root,
        &mut session,
        &actor,
        EventInput {
            kind: "handoff".into(),
            summary: Some(format!("Handoff {} created", handoff.id)),
            paths: Vec::new(),
            revision_ids: handoff.thread_tip.iter().cloned().collect(),
            stitch_run_ids: Vec::new(),
            visibility: handoff.visibility.clone(),
        },
        None,
    )?;
    if json_output(&args[1..])? {
        println!(
            "{}",
            serde_json::to_string(
                &json!({"schema_version":1,"session_id":session.id,"handoff":handoff})
            )
            .map_err(super::display)?
        );
    } else {
        println!("Created handoff {} for session {}", handoff.id, session.id);
    }
    Ok(())
}

fn show_handoff(root: &Path, args: &[String]) -> Result<(), String> {
    let id = args.first().ok_or("handoff show requires a session ID")?;
    let flags = parse_flags(&args[1..], &[], &["--json"])?;
    let session = read_session(root, id)?;
    let handoff = session
        .handoffs
        .last()
        .ok_or("session has no handoff summary")?;
    if bool_flag(&args[1..], "--json")? {
        println!(
            "{}",
            serde_json::to_string(
                &json!({"schema_version":1,"session_id":session.id,"handoff":handoff})
            )
            .map_err(super::display)?
        );
    } else if handoff.redacted {
        println!("Handoff {} was redacted", handoff.id);
    } else if let Some(body) = &handoff.body {
        println!("Goal: {}", body.goal);
        println!("Completed: {}", body.completed.join("; "));
        println!("Decisions: {}", body.decisions.join("; "));
        println!("Open: {}", body.open_items.join("; "));
        println!("Blockers: {}", body.blockers.join("; "));
        println!("Validation: {}", body.validation.join("; "));
        println!("Risks: {}", body.risks.join("; "));
        println!("Next: {}", body.next_actions.join("; "));
        println!("Evidence IDs: {}", body.evidence_ids.join(", "));
    }
    let _ = flags;
    Ok(())
}

fn redact_handoff(root: &Path, args: &[String]) -> Result<(), String> {
    let session_id = args
        .first()
        .ok_or("handoff redact requires a session ID and handoff ID")?;
    let handoff_id = args.get(1).ok_or("handoff redact requires a handoff ID")?;
    let actor = current_actor_id(&args[2..])?;
    let json = bool_flag(&args[2..], "--json")?;
    let mut session = read_session(root, session_id)?;
    {
        let handoff = session
            .handoffs
            .iter_mut()
            .find(|handoff| handoff.id == *handoff_id)
            .ok_or("unknown loom handoff")?;
        if handoff.redacted {
            return Err("loom handoff is already redacted".into());
        }
        handoff.body = None;
        handoff.redacted = true;
    }
    session.updated_at = super::unix_time()?;
    append_event(
        root,
        &mut session,
        &actor,
        EventInput {
            kind: "redacted".into(),
            summary: Some(format!("Redacted handoff {}", handoff_id)),
            paths: Vec::new(),
            revision_ids: Vec::new(),
            stitch_run_ids: Vec::new(),
            visibility: "local".into(),
        },
        None,
    )?;
    if json {
        println!("{}", serde_json::to_string(&json!({"schema_version":1,"redacted":true,"handoff_id":handoff_id,"actor_id":actor})).map_err(super::display)?);
    } else {
        println!("Redacted handoff {handoff_id}");
    }
    Ok(())
}

fn context_command(cwd: &Path, root: &Path, args: &[String]) -> Result<(), String> {
    let flags = parse_flags(
        args,
        &[
            "--task-id",
            "--thread",
            "--workloom-id",
            "--path",
            "--limit",
        ],
        &["--json"],
    )?;
    let task = one(&flags, "--task-id")?;
    let thread = one(&flags, "--thread")?;
    let workloom_id = one(&flags, "--workloom-id")?;
    let paths = many(&flags, "--path");
    for path in &paths {
        super::validate_repo_path(path)?;
    }
    let limit = one(&flags, "--limit")?
        .map(|value| {
            value
                .parse::<usize>()
                .map_err(|_| "--limit requires a positive integer")
        })
        .transpose()?
        .unwrap_or(10);
    if limit == 0 || limit > MAX_CONTEXT_SESSIONS {
        return Err("context --limit must be from 1 to 20".into());
    }
    let current_root = super::repo(cwd)?;
    let current_thread = Some(match thread {
        Some(thread) => thread.to_owned(),
        None => super::active_thread(&current_root)?,
    });
    let current_tip = current_thread
        .as_deref()
        .map(|value| super::revision_for_thread(&current_root, value))
        .transpose()?
        .flatten();
    let mut sessions = read_all_sessions(root)?;
    sessions.retain(|session| {
        task.map_or(true, |task| session.task_id == task)
            && current_thread
                .as_deref()
                .map_or(true, |thread| session.thread == thread)
            && workloom_id.map_or(true, |id| session.workloom_id.as_deref() == Some(id))
            && (paths.is_empty()
                || session.events.iter().any(|event| {
                    event.paths.iter().any(|path| {
                        paths.iter().any(|requested| {
                            path == requested
                                || path.starts_with(&format!("{requested}/"))
                                || requested.starts_with(&format!("{path}/"))
                        })
                    })
                }))
    });
    sessions.sort_by(|left, right| {
        right
            .updated_at
            .cmp(&left.updated_at)
            .then_with(|| left.id.cmp(&right.id))
    });
    sessions.truncate(limit);
    let mut session_views = Vec::new();
    let mut handoffs = Vec::new();
    for session in &sessions {
        let latest_handoff = session.handoffs.last();
        let recent_events: Vec<_> = session
            .events
            .iter()
            .rev()
            .take(12)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        session_views.push(json!({
            "id":session.id,"task_id":session.task_id,"actor_id":session.actor_id,"actor_kind":session.actor_kind,
            "workloom_id":session.workloom_id,"workloom_name":session.workloom_name,"thread":session.thread,
            "base_revision":session.base_revision,"observed_tip":session.observed_tip,"parent_session_id":session.parent_session_id,
            "status":session.status,"started_at":session.started_at,"updated_at":session.updated_at,
            "stale":session.observed_tip != current_tip,
            "recent_events":recent_events,"latest_handoff":latest_handoff,
        }));
        if let Some(handoff) = latest_handoff {
            handoffs.push(json!({"session_id":session.id,"actor_id":session.actor_id,"task_id":session.task_id,"thread":session.thread,"source_tip":handoff.thread_tip,"stale":handoff.thread_tip != current_tip,"handoff_id":handoff.id,"goal":handoff.body.as_ref().map(|body| body.goal.as_str()).unwrap_or("redacted")}));
        }
    }
    let mut imported_sessions = Vec::new();
    let mut imported_events = Vec::new();
    let mut imported_handoffs = Vec::new();
    for mut item in imported_context(root, current_thread.as_deref(), task)? {
        let record = &item["record"];
        let tip = if record["record_kind"] == "handoff" {
            record["body"]["thread_tip"].as_str()
        } else {
            record["observed_tip"].as_str()
        };
        item["stale"] = json!(tip != current_tip.as_deref());
        match item["record"]["record_kind"].as_str() {
            Some("session") if imported_sessions.len() < 32 => imported_sessions.push(item),
            Some("event") if imported_events.len() < 64 => imported_events.push(item),
            Some("handoff") if imported_handoffs.len() < 32 => imported_handoffs.push(item),
            _ => {}
        }
    }
    let report = json!({"schema_version":1,"thread":current_thread,"current_tip":current_tip,"sessions":session_views,"handoffs":handoffs,"imported_sessions":imported_sessions,"imported_events":imported_events,"imported_handoffs":imported_handoffs});
    if bool_flag(args, "--json")? {
        println!(
            "{}",
            serde_json::to_string(&report).map_err(super::display)?
        );
    } else {
        println!(
            "Context for thread '{}' at {}",
            report["thread"].as_str().unwrap_or("unknown"),
            current_tip.as_deref().unwrap_or("empty")
        );
        for item in report["handoffs"].as_array().into_iter().flatten() {
            println!(
                "{} | {} | stale={} | {}",
                item["session_id"].as_str().unwrap_or(""),
                item["actor_id"].as_str().unwrap_or(""),
                item["stale"],
                item["goal"].as_str().unwrap_or("handoff")
            );
        }
    }
    Ok(())
}

fn profile_command(_cwd: &Path, root: &Path, args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("set") => set_profile(root, &args[1..]),
        Some("list") => list_profiles(root, &args[1..]),
        Some("show") => show_profile(root, &args[1..]),
        _ => Err("profile requires set, list, or show".into()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileInput {
    actor_id: String,
    display_name: String,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    model_family: Option<String>,
    #[serde(default)]
    skills: Vec<String>,
    #[serde(default)]
    task_types: Vec<String>,
    #[serde(default)]
    tools: Vec<String>,
    #[serde(default)]
    expertise_paths: Vec<String>,
    #[serde(default)]
    constraints: Vec<String>,
}

fn set_profile(root: &Path, args: &[String]) -> Result<(), String> {
    let flags = parse_flags(args, &["--from-json", "--actor-id"], &["--json"])?;
    let input: ProfileInput = read_input_file(
        one(&flags, "--from-json")?.ok_or("profile set requires --from-json <file>")?,
        MAX_PROFILE_BYTES,
    )?;
    let authorized = env::var("PATCHWORK_AGENT_ACTOR_ID").ok();
    if authorized
        .as_deref()
        .is_some_and(|actor| actor != input.actor_id)
    {
        return Err("profile actor does not match the authorized Patchwork capability".into());
    }
    let actor_id = one(&flags, "--actor-id")?.unwrap_or(&input.actor_id);
    if actor_id != input.actor_id {
        return Err("profile actor IDs do not match".into());
    }
    let skills = normalize_strings(input.skills, "skill")?;
    let task_types = normalize_strings(input.task_types, "task type")?;
    let tools = normalize_strings(input.tools, "tool")?;
    let constraints = normalize_strings(input.constraints, "constraint")?;
    let mut expertise_paths = input.expertise_paths;
    for path in &expertise_paths {
        super::validate_repo_path(path)?;
    }
    expertise_paths.sort();
    expertise_paths.dedup();
    let path = store_path(root, "profiles", &input.actor_id)?;
    let prior = if path.exists() {
        Some(read_profile(root, &input.actor_id)?)
    } else {
        None
    };
    let now = super::unix_time()?;
    let profile = AgentProfile {
        schema_version: SCHEMA_VERSION,
        actor_id: input.actor_id.clone(),
        display_name: input.display_name.clone(),
        version: next_profile_version(root, &input.actor_id, prior.as_ref())?,
        provider: input.provider,
        model_family: input.model_family,
        skills,
        task_types,
        tools,
        expertise_paths,
        constraints,
        updated_at: now,
    };
    validate_profile(&profile)?;
    record_actor(root, &profile.actor_id, "agent", &profile.display_name)?;
    let version_path = profile_version_path(root, &profile.actor_id, profile.version)?;
    ensure_real_directory(
        version_path
            .parent()
            .ok_or("invalid profile version path")?,
    )?;
    write_bounded(&version_path, &profile, MAX_PROFILE_BYTES)?;
    write_bounded(&path, &profile, MAX_PROFILE_BYTES)?;
    let availability_path = store_path(root, "availability", &profile.actor_id)?;
    if availability_path.exists() {
        fs::remove_file(&availability_path).map_err(super::display)?;
        super::sync_directory(
            availability_path
                .parent()
                .ok_or("invalid availability path")?,
        )?;
    }
    if json_output(args)? {
        println!(
            "{}",
            serde_json::to_string(&json!({"schema_version":1,"profile":profile}))
                .map_err(super::display)?
        );
    } else {
        println!(
            "Saved profile {} version {}",
            profile.actor_id, profile.version
        );
    }
    Ok(())
}

fn validate_profile(profile: &AgentProfile) -> Result<(), String> {
    if profile.schema_version != SCHEMA_VERSION {
        return Err("unsupported agent profile schema".into());
    }
    validate_actor_id(&profile.actor_id)?;
    validate_label(&profile.display_name, "agent display name")?;
    if let Some(provider) = profile.provider.as_deref() {
        validate_label(provider, "provider")?;
    }
    if let Some(model_family) = profile.model_family.as_deref() {
        validate_label(model_family, "model family")?;
    }
    for item in profile
        .skills
        .iter()
        .chain(profile.task_types.iter())
        .chain(profile.tools.iter())
    {
        validate_label(item, "profile value")?;
    }
    for item in &profile.constraints {
        validate_label(item, "profile constraint")?;
    }
    for path in &profile.expertise_paths {
        super::validate_repo_path(path)?;
    }
    Ok(())
}

fn read_profile(root: &Path, actor_id: &str) -> Result<AgentProfile, String> {
    let path = store_path(root, "profiles", actor_id)?;
    let metadata = fs::metadata(&path).map_err(super::display)?;
    if metadata.len() as usize > MAX_PROFILE_BYTES {
        return Err("agent profile exceeds the 64 KiB limit".into());
    }
    let profile: AgentProfile =
        serde_json::from_value(read_json_regular(&path)?).map_err(super::display)?;
    validate_profile(&profile)?;
    Ok(profile)
}

fn read_profile_version(root: &Path, actor_id: &str, version: u64) -> Result<AgentProfile, String> {
    let path = profile_version_path(root, actor_id, version)?;
    let metadata = fs::metadata(&path).map_err(super::display)?;
    if metadata.len() as usize > MAX_PROFILE_BYTES {
        return Err("agent profile exceeds the 64 KiB limit".into());
    }
    let profile: AgentProfile =
        serde_json::from_value(read_json_regular(&path)?).map_err(super::display)?;
    validate_profile(&profile)?;
    if profile.actor_id != actor_id || profile.version != version {
        return Err("agent profile version identity mismatch".into());
    }
    Ok(profile)
}

fn next_profile_version(
    root: &Path,
    actor_id: &str,
    current: Option<&AgentProfile>,
) -> Result<u64, String> {
    let mut maximum = current.map_or(0, |profile| profile.version);
    let directory = root
        .join("loom-coordination/profile-versions")
        .join(actor_id);
    match fs::read_dir(&directory) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(super::display)?;
                if !entry.file_type().map_err(super::display)?.is_file() {
                    continue;
                }
                if entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "json")
                {
                    let version = entry
                        .path()
                        .file_stem()
                        .and_then(|value| value.to_str())
                        .ok_or("invalid profile version filename")?
                        .parse::<u64>()
                        .map_err(|_| "invalid profile version filename")?;
                    maximum = maximum.max(version);
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(super::display(error)),
    }
    maximum
        .checked_add(1)
        .ok_or_else(|| "agent profile version limit reached".into())
}

fn list_profiles(root: &Path, args: &[String]) -> Result<(), String> {
    let _ = parse_flags(args, &[], &["--json"])?;
    let mut profiles = Vec::new();
    let entries = match fs::read_dir(root.join("loom-coordination/profiles")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if json_output(args)? {
                println!("{{\"schema_version\":1,\"profiles\":[]}}");
            } else {
                println!("No agent profiles recorded");
            }
            return Ok(());
        }
        Err(error) => return Err(super::display(error)),
    };
    for entry in entries {
        let path = entry.map_err(super::display)?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            let id = path
                .file_stem()
                .and_then(|value| value.to_str())
                .ok_or("invalid agent profile filename")?;
            profiles.push(read_profile(root, id)?);
        }
    }
    profiles.sort_by(|left, right| left.actor_id.cmp(&right.actor_id));
    if json_output(args)? {
        println!(
            "{}",
            serde_json::to_string(&json!({"schema_version":1,"profiles":profiles}))
                .map_err(super::display)?
        );
    } else {
        for profile in profiles {
            println!(
                "{} v{} | {} | {} skills",
                profile.actor_id,
                profile.version,
                profile.display_name,
                profile.skills.len()
            );
        }
    }
    Ok(())
}

fn show_profile(root: &Path, args: &[String]) -> Result<(), String> {
    let id = args.first().ok_or("profile show requires an actor ID")?;
    let flags = parse_flags(&args[1..], &["--version"], &["--json"])?;
    let profile = match one(&flags, "--version")? {
        Some(version) => read_profile_version(
            root,
            id,
            version
                .parse::<u64>()
                .map_err(|_| "profile version must be a positive integer")?,
        )?,
        None => read_profile(root, id)?,
    };
    if json_output(&args[1..])? {
        println!(
            "{}",
            serde_json::to_string(&json!({"schema_version":1,"profile":profile}))
                .map_err(super::display)?
        );
    } else {
        println!("{} v{} | {}\nProvider: {} | Model: {}\nSkills: {}\nTools: {}\nAreas: {}\nConstraints: {}", profile.actor_id, profile.version, profile.display_name, profile.provider.as_deref().unwrap_or("unspecified"), profile.model_family.as_deref().unwrap_or("unspecified"), profile.skills.join(", "), profile.tools.join(", "), profile.expertise_paths.join(", "), profile.constraints.join(", "));
    }
    Ok(())
}

fn availability_command(_cwd: &Path, root: &Path, args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("set") => set_availability(root, &args[1..]),
        Some("clear") => clear_availability(root, &args[1..]),
        _ => Err("availability requires set or clear".into()),
    }
}

fn set_availability(root: &Path, args: &[String]) -> Result<(), String> {
    let flags = parse_flags(
        args,
        &["--actor-id", "--ttl-seconds", "--tool"],
        &["--json"],
    )?;
    let actor_id = current_actor_id(args)?;
    let profile = read_profile(root, &actor_id)?;
    let ttl = one(&flags, "--ttl-seconds")?
        .unwrap_or("900")
        .parse::<u64>()
        .map_err(|_| "--ttl-seconds must be between 1 and 86400")?;
    if ttl == 0 || ttl > 86400 {
        return Err("--ttl-seconds must be between 1 and 86400".into());
    }
    let offered_tools = normalize_strings(many(&flags, "--tool"), "tool")?;
    if offered_tools
        .iter()
        .any(|tool| !profile.tools.contains(tool))
    {
        return Err("availability lease offers a tool missing from the agent profile".into());
    }
    let now = super::unix_time()?;
    let lease = AvailabilityLease {
        schema_version: SCHEMA_VERSION,
        actor_id: actor_id.clone(),
        available_until: now + ttl,
        offered_tools,
        updated_at: now,
    };
    write_bounded(
        &store_path(root, "availability", &actor_id)?,
        &lease,
        MAX_PROFILE_BYTES,
    )?;
    if json_output(args)? {
        println!(
            "{}",
            serde_json::to_string(&json!({"schema_version":1,"availability":lease}))
                .map_err(super::display)?
        );
    } else {
        println!("Marked {} available for {} seconds", actor_id, ttl);
    }
    Ok(())
}

fn clear_availability(root: &Path, args: &[String]) -> Result<(), String> {
    let flags = parse_flags(args, &["--actor-id"], &["--json"])?;
    let actor_id = current_actor_id(args)?;
    let path = store_path(root, "availability", &actor_id)?;
    if path.exists() {
        fs::remove_file(&path).map_err(super::display)?;
        super::sync_directory(path.parent().ok_or("invalid availability path")?)?;
    }
    if json_output(args)? {
        println!(
            "{}",
            serde_json::to_string(
                &json!({"schema_version":1,"actor_id":actor_id,"available":false})
            )
            .map_err(super::display)?
        );
    } else {
        println!("Cleared availability for {actor_id}");
    }
    let _ = flags;
    Ok(())
}

fn read_availability(root: &Path, actor_id: &str) -> Result<Option<AvailabilityLease>, String> {
    let path = store_path(root, "availability", actor_id)?;
    if !path.exists() {
        return Ok(None);
    }
    let metadata = fs::metadata(&path).map_err(super::display)?;
    if metadata.len() as usize > MAX_PROFILE_BYTES {
        return Err("availability lease exceeds the 64 KiB limit".into());
    }
    let lease: AvailabilityLease =
        serde_json::from_value(read_json_regular(&path)?).map_err(super::display)?;
    if lease.schema_version != SCHEMA_VERSION || lease.actor_id != actor_id {
        return Err("availability lease identity or schema is invalid".into());
    }
    validate_actor_id(&lease.actor_id)?;
    for tool in &lease.offered_tools {
        validate_label(tool, "offered tool")?;
    }
    if lease.offered_tools.len() > 64 {
        return Err("availability lease has too many offered tools".into());
    }
    let profile = read_profile(root, actor_id)?;
    if lease
        .offered_tools
        .iter()
        .any(|tool| !profile.tools.contains(tool))
    {
        return Err(
            "availability lease offers a tool missing from the current agent profile".into(),
        );
    }
    Ok(Some(lease))
}

#[derive(Default)]
struct RecommendationQuery {
    task_type: Option<String>,
    skills: Vec<String>,
    tools: Vec<String>,
    paths: Vec<String>,
}

fn recommend_command(cwd: &Path, root: &Path, args: &[String]) -> Result<(), String> {
    let flags = parse_flags(
        args,
        &["--task-type", "--skill", "--tool", "--path", "--limit"],
        &["--json"],
    )?;
    let query = RecommendationQuery {
        task_type: one(&flags, "--task-type")?.map(str::to_owned),
        skills: many(&flags, "--skill"),
        tools: many(&flags, "--tool"),
        paths: many(&flags, "--path"),
    };
    for path in &query.paths {
        super::validate_repo_path(path)?;
    }
    let limit = one(&flags, "--limit")?
        .map(|value| {
            value
                .parse::<usize>()
                .map_err(|_| "--limit requires an integer")
        })
        .transpose()?
        .unwrap_or(10);
    if limit == 0 || limit > MAX_RECOMMENDATIONS {
        return Err("recommend --limit must be from 1 to 32".into());
    }
    let current_root = super::repo(cwd)?;
    let candidates = recommend(root, &current_root, &query, limit)?;
    if bool_flag(args, "--json")? {
        println!(
            "{}",
            serde_json::to_string(&json!({"schema_version":1,"recommendations":candidates}))
                .map_err(super::display)?
        );
    } else if candidates.is_empty() {
        println!("No agent profiles match the requested capabilities");
    } else {
        for candidate in candidates {
            println!(
                "{} | score {} | available={} | {}",
                candidate.actor_id,
                candidate.score,
                candidate.available,
                candidate.reasons.join("; ")
            );
        }
    }
    Ok(())
}

#[derive(Serialize)]
struct Recommendation {
    actor_id: String,
    display_name: String,
    profile_version: u64,
    available: bool,
    available_until: Option<u64>,
    score: i64,
    retained_revisions: usize,
    measured_paths: Vec<String>,
    reasons: Vec<String>,
}

fn recommend(
    root: &Path,
    repository: &Path,
    query: &RecommendationQuery,
    limit: usize,
) -> Result<Vec<Recommendation>, String> {
    let now = super::unix_time()?;
    let mut results = Vec::new();
    let entries = match fs::read_dir(root.join("loom-coordination/profiles")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(results),
        Err(error) => return Err(super::display(error)),
    };
    for entry in entries {
        let path = entry.map_err(super::display)?.path();
        if !path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            continue;
        }
        let actor_id = path
            .file_stem()
            .and_then(|value| value.to_str())
            .ok_or("invalid agent profile filename")?;
        let profile = read_profile(root, actor_id)?;
        let missing_skills: Vec<_> = query
            .skills
            .iter()
            .filter(|skill| !profile.skills.contains(skill))
            .cloned()
            .collect();
        let missing_tools: Vec<_> = query
            .tools
            .iter()
            .filter(|tool| !profile.tools.contains(tool))
            .cloned()
            .collect();
        if !missing_skills.is_empty()
            || !missing_tools.is_empty()
            || query
                .task_type
                .as_ref()
                .is_some_and(|task_type| !profile.task_types.contains(task_type))
        {
            continue;
        }
        let lease = read_availability(root, actor_id)?;
        let available_until = lease
            .as_ref()
            .filter(|lease| lease.available_until > now)
            .map(|lease| lease.available_until);
        let offered_tools = lease
            .as_ref()
            .filter(|lease| lease.available_until > now)
            .map(|lease| lease.offered_tools.as_slice())
            .unwrap_or(&[]);
        let requested_tools_offered = query.tools.iter().all(|tool| offered_tools.contains(tool));
        let available = available_until.is_some() && requested_tools_offered;
        let mut score = 0i64;
        let mut reasons = Vec::new();
        if let Some(task_type) = query.task_type.as_deref() {
            if profile.task_types.contains(&task_type.to_owned()) {
                score += 20;
                reasons.push(format!("declares task type '{task_type}'"));
            }
        }
        for skill in &query.skills {
            score += 15;
            reasons.push(format!("declares skill '{skill}'"));
        }
        for tool in &query.tools {
            score += 10;
            reasons.push(format!("supports tool '{tool}'"));
        }
        let matching_paths = query
            .paths
            .iter()
            .filter(|path| {
                profile
                    .expertise_paths
                    .iter()
                    .any(|prefix| path == &prefix || path.starts_with(&format!("{prefix}/")))
            })
            .count();
        if matching_paths > 0 {
            score += (25 * matching_paths) as i64;
            reasons.push(format!(
                "declares familiarity with {matching_paths} requested path(s)"
            ));
        }
        if available {
            score += 5;
            reasons.push("availability lease is current and offers the requested tools".into());
        } else {
            reasons.push("no current availability lease".into());
        }
        if available_until.is_some() && !requested_tools_offered {
            reasons.push("current availability lease does not offer every requested tool".into());
        }
        let evidence = revision_evidence(root, repository, actor_id)?;
        let measured_paths: BTreeSet<_> = evidence
            .modified_paths
            .iter()
            .filter(|changed| {
                query.paths.iter().any(|requested| {
                    *changed == requested || changed.starts_with(&format!("{requested}/"))
                })
            })
            .cloned()
            .collect();
        if !measured_paths.is_empty() {
            score += (10 * measured_paths.len().min(5)) as i64;
            reasons.push(format!(
                "completed sessions reference {} retained revision(s) changing {} requested path(s)",
                evidence.retained_revisions,
                measured_paths.len()
            ));
            reasons.push(
                "measured path evidence comes from revision snapshots and current thread ancestry"
                    .into(),
            );
        } else if evidence.retained_revisions > 0 {
            reasons.push(format!(
                "{} completed-session revision(s) remain in their thread histories; no requested-path overlap was found",
                evidence.retained_revisions
            ));
        }
        if evidence.retained_revisions > 0 {
            score += (evidence.retained_revisions.min(4) * 3) as i64;
        }
        results.push(Recommendation {
            actor_id: actor_id.into(),
            display_name: profile.display_name,
            profile_version: profile.version,
            available,
            available_until,
            score,
            retained_revisions: evidence.retained_revisions,
            measured_paths: measured_paths.into_iter().collect(),
            reasons,
        });
    }
    results.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| right.available.cmp(&left.available))
            .then_with(|| left.actor_id.cmp(&right.actor_id))
    });
    results.truncate(limit);
    Ok(results)
}

struct RevisionEvidence {
    retained_revisions: usize,
    modified_paths: BTreeSet<String>,
}

fn revision_evidence(
    root: &Path,
    repository: &Path,
    actor_id: &str,
) -> Result<RevisionEvidence, String> {
    let sessions = read_all_sessions(root)?;
    let mut unique = BTreeSet::new();
    let mut modified_paths = BTreeSet::new();
    for session in sessions
        .iter()
        .filter(|session| session.actor_id == actor_id && session.status == "completed")
    {
        let tip = match super::revision_for_thread(repository, &session.thread) {
            Ok(value) => value,
            Err(_) => continue,
        };
        let Some(tip) = tip else { continue };
        for revision_id in session
            .events
            .iter()
            .flat_map(|event| event.revision_ids.iter())
        {
            let Ok((revision, pattern)) = super::revision_and_pattern(repository, revision_id)
            else {
                continue;
            };
            let attributed_to_session = revision.credit.as_ref().is_some_and(|credit| {
                credit.actor_id.as_deref() == Some(actor_id)
                    && credit.run_id.as_deref() == Some(session.id.as_str())
            });
            if !attributed_to_session
                || !super::is_ancestor(repository, revision_id, &tip).unwrap_or(false)
            {
                continue;
            }
            unique.insert(revision_id.clone());
            let baseline = if let Some(parent) = revision.parents.first() {
                super::pattern_for_revision(repository, parent)?
            } else {
                BTreeMap::new()
            };
            modified_paths.extend(
                baseline
                    .keys()
                    .chain(pattern.keys())
                    .filter(|path| baseline.get(*path) != pattern.get(*path))
                    .cloned(),
            );
        }
    }
    Ok(RevisionEvidence {
        retained_revisions: unique.len(),
        modified_paths,
    })
}

fn read_all_sessions(root: &Path) -> Result<Vec<Session>, String> {
    let mut sessions = Vec::new();
    let entries = match fs::read_dir(root.join("loom-coordination/sessions")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(sessions),
        Err(error) => return Err(super::display(error)),
    };
    for entry in entries {
        let entry = entry.map_err(super::display)?;
        if entry.file_type().map_err(super::display)?.is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "json")
        {
            let id = entry
                .path()
                .file_stem()
                .and_then(|value| value.to_str())
                .ok_or("invalid loom session filename")?
                .to_owned();
            sessions.push(read_session(root, &id)?);
        }
    }
    Ok(sessions)
}

pub(super) fn export_inventory(
    root: &Path,
    thread: Option<&str>,
) -> Result<(Vec<CoordinationExportRecord>, usize), String> {
    if !root.join("loom-coordination/format.json").is_file() {
        return Ok((Vec::new(), 0));
    }
    let sessions = read_all_sessions(root)?;
    let imported_batches = read_imported_batches(root)?;
    let mut total_records = sessions.len()
        + imported_batches
            .iter()
            .map(|(_, _, batch)| batch.records.len())
            .sum::<usize>();
    total_records += count_json_records(&root.join("loom-coordination/actors"))?;
    total_records += count_json_records(&root.join("loom-coordination/profiles"))?;
    total_records +=
        count_json_records_recursive(&root.join("loom-coordination/profile-versions"))?;
    total_records += count_json_records(&root.join("loom-coordination/availability"))?;
    let mut records = Vec::new();
    for session in sessions {
        total_records += session.events.len() + session.handoffs.len();
        if thread.is_some_and(|thread| thread != session.thread) {
            continue;
        }
        let session_projection = CoordinationSessionExport {
            id: session.id.clone(),
            task_id: session.task_id.clone(),
            actor_id: session.actor_id.clone(),
            actor_kind: session.actor_kind.clone(),
            workloom_id: session.workloom_id.clone(),
            workloom_name: session.workloom_name.clone(),
            thread: session.thread.clone(),
            base_revision: session.base_revision.clone(),
            observed_tip: session.observed_tip.clone(),
            parent_session_id: session.parent_session_id.clone(),
            status: session.status.clone(),
            started_at: session.started_at,
            updated_at: session.updated_at,
        };
        records.push(make_export_record(
            &session,
            &session.actor_id,
            "session",
            &session.id,
            session.updated_at,
            serde_json::to_value(session_projection).map_err(super::display)?,
        )?);
        for event in &session.events {
            if event.visibility != "exportable" || event.redacted {
                continue;
            }
            let body = serde_json::to_value(event).map_err(super::display)?;
            records.push(make_export_record(
                &session,
                &event.actor_id,
                "event",
                &event.id,
                event.created_at,
                body,
            )?);
        }
        for handoff in &session.handoffs {
            if handoff.visibility != "exportable" || handoff.redacted {
                continue;
            }
            let body = serde_json::to_value(handoff).map_err(super::display)?;
            records.push(make_export_record(
                &session,
                &handoff.created_by,
                "handoff",
                &handoff.id,
                handoff.created_at,
                body,
            )?);
        }
    }
    for (origin, _, batch) in imported_batches {
        for mut record in batch.records {
            total_records += 0;
            if thread.is_some_and(|thread| thread != record.thread) {
                continue;
            }
            if record.import_origins.last() != Some(&origin) {
                record.import_origins.push(origin.clone());
                record.id = export_digest(&record)?;
            }
            records.push(record);
        }
    }
    let mut unique = BTreeMap::new();
    for record in records {
        unique.entry(record.id.clone()).or_insert(record);
    }
    let mut records: Vec<_> = unique.into_values().collect();
    records.sort_by(|left, right| {
        left.created_at
            .cmp(&right.created_at)
            .then_with(|| left.id.cmp(&right.id))
    });
    if records.len() > MAX_EXPORT_RECORDS {
        return Err("loom coordination export exceeds 4096 records".into());
    }
    validate_export_records(&records)?;
    let bytes = serde_json::to_vec(&records).map_err(super::display)?;
    if bytes.len() > MAX_EXPORT_BYTES {
        return Err("loom coordination export exceeds 16 MiB".into());
    }
    let omitted_records = total_records.saturating_sub(records.len());
    Ok((records, omitted_records))
}

fn count_json_records(directory: &Path) -> Result<usize, String> {
    match fs::read_dir(directory) {
        Ok(entries) => {
            let mut count = 0usize;
            for entry in entries {
                let entry = entry.map_err(super::display)?;
                if entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "json")
                {
                    count += 1;
                }
            }
            Ok(count)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(super::display(error)),
    }
}

fn count_json_records_recursive(directory: &Path) -> Result<usize, String> {
    match fs::read_dir(directory) {
        Ok(entries) => {
            let mut count = 0usize;
            for entry in entries {
                let entry = entry.map_err(super::display)?;
                if entry.file_type().map_err(super::display)?.is_dir() {
                    count += count_json_records_recursive(&entry.path())?;
                } else if entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "json")
                {
                    count += 1;
                }
            }
            Ok(count)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(super::display(error)),
    }
}

fn make_export_record(
    session: &Session,
    actor_id: &str,
    record_kind: &str,
    source_record_id: &str,
    created_at: u64,
    body: Value,
) -> Result<CoordinationExportRecord, String> {
    let mut record = CoordinationExportRecord {
        schema_version: SCHEMA_VERSION,
        id: String::new(),
        source_session_id: session.id.clone(),
        task_id: session.task_id.clone(),
        actor_id: actor_id.into(),
        thread: session.thread.clone(),
        base_revision: session.base_revision.clone(),
        observed_tip: session.observed_tip.clone(),
        record_kind: record_kind.into(),
        source_record_id: source_record_id.into(),
        import_origins: Vec::new(),
        created_at,
        body,
    };
    record.id = export_digest(&record)?;
    Ok(record)
}

fn export_digest(record: &CoordinationExportRecord) -> Result<String, String> {
    let identity = ExportIdentity {
        schema_version: record.schema_version,
        source_session_id: &record.source_session_id,
        task_id: &record.task_id,
        actor_id: &record.actor_id,
        thread: &record.thread,
        base_revision: &record.base_revision,
        observed_tip: &record.observed_tip,
        record_kind: &record.record_kind,
        source_record_id: &record.source_record_id,
        import_origins: &record.import_origins,
        created_at: record.created_at,
        body: &record.body,
    };
    Ok(super::swatch_id(
        "loom-coordination-export",
        &serde_json::to_vec(&identity).map_err(super::display)?,
    ))
}

pub(super) fn validate_export_records(records: &[CoordinationExportRecord]) -> Result<(), String> {
    if records.len() > MAX_EXPORT_RECORDS {
        return Err("loom coordination export exceeds 4096 records".into());
    }
    let mut ids = BTreeSet::new();
    for record in records {
        if record.schema_version != SCHEMA_VERSION {
            return Err("unsupported loom coordination export schema".into());
        }
        validate_revision_id(&record.id)?;
        validate_record_id(&record.source_session_id)?;
        validate_actor_id(&record.actor_id)?;
        validate_label(&record.task_id, "task ID")?;
        super::validate_thread_name(&record.thread)?;
        for revision in record
            .base_revision
            .iter()
            .chain(record.observed_tip.iter())
        {
            validate_revision_id(revision)?;
        }
        if !matches!(record.record_kind.as_str(), "session" | "event" | "handoff") {
            return Err("unsupported loom coordination export record kind".into());
        }
        if record.import_origins.len() > 16 {
            return Err("coordination import provenance exceeds 16 origins".into());
        }
        for origin in &record.import_origins {
            validate_label(origin, "coordination import origin")?;
        }
        match record.record_kind.as_str() {
            "session" => {
                let session: CoordinationSessionExport =
                    serde_json::from_value(record.body.clone()).map_err(super::display)?;
                if session.id != record.source_session_id
                    || session.id != record.source_record_id
                    || session.task_id != record.task_id
                    || session.actor_id != record.actor_id
                    || session.thread != record.thread
                    || session.base_revision != record.base_revision
                    || session.observed_tip != record.observed_tip
                {
                    return Err("coordination session export identity mismatch".into());
                }
                validate_actor_id(&session.actor_id)?;
                if let Some(parent) = session.parent_session_id.as_deref() {
                    validate_record_id(parent)?;
                }
                if !matches!(
                    session.status.as_str(),
                    "active" | "handed_off" | "completed"
                ) {
                    return Err("invalid exported coordination session status".into());
                }
            }
            "event" => {
                let event: ActivityEvent =
                    serde_json::from_value(record.body.clone()).map_err(super::display)?;
                validate_event(&record.source_session_id, &event)?;
                if event.visibility != "exportable"
                    || event.redacted
                    || event.id != record.source_record_id
                    || event.actor_id != record.actor_id
                {
                    return Err("coordination event export identity or visibility mismatch".into());
                }
            }
            "handoff" => {
                let handoff: HandoffSnapshot =
                    serde_json::from_value(record.body.clone()).map_err(super::display)?;
                let session = Session {
                    schema_version: SCHEMA_VERSION,
                    id: record.source_session_id.clone(),
                    task_id: record.task_id.clone(),
                    actor_id: record.actor_id.clone(),
                    actor_kind: "agent".into(),
                    profile_id: None,
                    profile_version: None,
                    workloom_id: None,
                    workloom_name: None,
                    thread: record.thread.clone(),
                    base_revision: record.base_revision.clone(),
                    observed_tip: record.observed_tip.clone(),
                    parent_session_id: None,
                    conversation_ref: None,
                    status: "handed_off".into(),
                    started_at: 0,
                    updated_at: 0,
                    events: Vec::new(),
                    handoffs: Vec::new(),
                };
                validate_handoff(&session, &handoff)?;
                if handoff.visibility != "exportable"
                    || handoff.redacted
                    || handoff.id != record.source_record_id
                    || handoff.created_by != record.actor_id
                {
                    return Err(
                        "coordination handoff export identity or visibility mismatch".into(),
                    );
                }
            }
            _ => unreachable!(),
        }
        if export_digest(record)? != record.id {
            return Err(format!(
                "loom coordination export digest mismatch: {}",
                record.id
            ));
        }
        if !ids.insert(record.id.clone()) {
            return Err("duplicate loom coordination export record".into());
        }
    }
    if serde_json::to_vec(records).map_err(super::display)?.len() > MAX_EXPORT_BYTES {
        return Err("loom coordination export exceeds 16 MiB".into());
    }
    Ok(())
}

pub(super) fn validate_export_records_for_thread(
    records: &[CoordinationExportRecord],
    thread: &str,
) -> Result<(), String> {
    validate_export_records(records)?;
    if records.iter().any(|record| record.thread != thread) {
        return Err("loom coordination segment contains a record for another thread".into());
    }
    Ok(())
}

pub(super) fn import_records(
    root: &Path,
    records: &[CoordinationExportRecord],
    origin: &str,
) -> Result<Option<String>, String> {
    validate_export_records(records)?;
    if records.is_empty() {
        return Ok(None);
    }
    validate_label(origin, "coordination import origin")?;
    let _lock = super::acquire_thread_lock(root, "loom-coordination")?;
    let now = super::unix_time()?;
    ensure_store(root)?;
    let mut imported_records = records.to_vec();
    for record in &mut imported_records {
        if !record.import_origins.contains(&origin.to_owned()) {
            if record.import_origins.len() >= 16 {
                return Err("coordination import provenance exceeds 16 origins".into());
            }
            record.import_origins.push(origin.to_owned());
            record.id = export_digest(record)?;
        }
    }
    imported_records.sort_by(|left, right| left.id.cmp(&right.id));
    validate_export_records(&imported_records)?;
    let batch = ImportedBatch {
        schema_version: SCHEMA_VERSION,
        origin: origin.into(),
        imported_at: now,
        records: imported_records,
    };
    let id = import_batch_id(&batch)?;
    let bytes = serde_json::to_vec(&batch).map_err(super::display)?;
    let path = root
        .join("loom-coordination/imported")
        .join(format!("{id}.json"));
    if !path.exists() {
        super::atomic_write(&path, &bytes)?;
    }
    Ok(Some(id))
}

fn import_batch_id(batch: &ImportedBatch) -> Result<String, String> {
    Ok(super::swatch_id(
        "loom-coordination-import",
        &serde_json::to_vec(&(&batch.origin, &batch.records)).map_err(super::display)?,
    ))
}

fn read_imported_batches(root: &Path) -> Result<Vec<(String, String, ImportedBatch)>, String> {
    let mut batches = Vec::new();
    let entries = match fs::read_dir(root.join("loom-coordination/imported")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(batches),
        Err(error) => return Err(super::display(error)),
    };
    for entry in entries {
        let entry = entry.map_err(super::display)?;
        if entry.file_type().map_err(super::display)?.is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "json")
        {
            let batch: ImportedBatch = serde_json::from_value(read_json_regular(&entry.path())?)
                .map_err(super::display)?;
            if batch.schema_version != SCHEMA_VERSION {
                return Err("unsupported imported loom coordination schema".into());
            }
            validate_export_records(&batch.records)?;
            validate_label(&batch.origin, "coordination import origin")?;
            if batch
                .records
                .iter()
                .any(|record| !record.import_origins.contains(&batch.origin))
            {
                return Err(
                    "imported coordination records are missing their batch provenance".into(),
                );
            }
            let id = entry
                .path()
                .file_stem()
                .and_then(|value| value.to_str())
                .ok_or("invalid coordination import filename")?
                .to_owned();
            if import_batch_id(&batch)? != id {
                return Err(format!("coordination import digest mismatch: {id}"));
            }
            batches.push((batch.origin.clone(), id, batch));
        }
    }
    Ok(batches)
}

fn read_imported(root: &Path) -> Result<Vec<CoordinationExportRecord>, String> {
    Ok(read_imported_batches(root)?
        .into_iter()
        .flat_map(|(_, _, batch)| batch.records)
        .collect())
}

fn imported_context(
    root: &Path,
    thread: Option<&str>,
    task: Option<&str>,
) -> Result<Vec<Value>, String> {
    let mut records = Vec::new();
    for (origin, batch_id, batch) in read_imported_batches(root)? {
        for record in batch.records.into_iter().filter(|record| {
            thread.map_or(true, |thread| record.thread == thread)
                && task.map_or(true, |task| record.task_id == task)
        }) {
            records.push(json!({"origin":origin,"batch_id":batch_id,"provenance":"unverified","record":record}));
        }
    }
    Ok(records)
}

pub(super) fn verify(root: &Path) -> Result<usize, String> {
    let store = root.join("loom-coordination");
    match fs::symlink_metadata(&store) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(super::display(error)),
        Ok(metadata) if !metadata.file_type().is_dir() || metadata.file_type().is_symlink() => {
            return Err("loom coordination store must be a real directory".into())
        }
        Ok(_) => {}
    }
    let marker_path = store.join("format.json");
    if !marker_path.exists() {
        let mut entries = fs::read_dir(&store).map_err(super::display)?;
        if entries.next().is_none() {
            return Ok(0);
        }
        return Err("loom coordination store has records but no format marker".into());
    }
    let marker: Value = read_json_regular(&marker_path)?;
    if marker["schema_version"].as_u64() != Some(u64::from(SCHEMA_VERSION)) {
        return Err("unsupported loom coordination storage schema".into());
    }
    let sessions = read_all_sessions(root)?;
    let mut checked = sessions.len();
    for entry in fs::read_dir(store.join("actors")).map_err(super::display)? {
        let path = entry.map_err(super::display)?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            let actor: ActorRecord =
                serde_json::from_value(read_json_regular(&path)?).map_err(super::display)?;
            validate_actor_id(&actor.actor_id)?;
            validate_label(&actor.display_name, "actor display name")?;
            if actor.schema_version != SCHEMA_VERSION
                || !matches!(actor.kind.as_str(), "human" | "agent" | "service")
            {
                return Err("actor record schema or kind is invalid".into());
            }
            let filename = path
                .file_stem()
                .and_then(|value| value.to_str())
                .ok_or("invalid actor filename")?;
            if filename != actor.actor_id {
                return Err("actor filename does not match its identity".into());
            }
            checked += 1;
        }
    }
    for entry in fs::read_dir(store.join("profiles")).map_err(super::display)? {
        let path = entry.map_err(super::display)?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            let id = path
                .file_stem()
                .and_then(|value| value.to_str())
                .ok_or("invalid profile filename")?;
            read_profile(root, id)?;
            checked += 1;
        }
    }
    for entry in fs::read_dir(store.join("profile-versions")).map_err(super::display)? {
        let actor_dir = entry.map_err(super::display)?;
        if !actor_dir.file_type().map_err(super::display)?.is_dir() {
            return Err("profile version collection contains a non-directory entry".into());
        }
        let actor_id = actor_dir
            .file_name()
            .into_string()
            .map_err(|_| "profile version actor ID is not UTF-8")?;
        validate_actor_id(&actor_id)?;
        for version_entry in fs::read_dir(actor_dir.path()).map_err(super::display)? {
            let path = version_entry.map_err(super::display)?.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                let version = path
                    .file_stem()
                    .and_then(|value| value.to_str())
                    .ok_or("invalid profile version filename")?
                    .parse::<u64>()
                    .map_err(|_| "invalid profile version filename")?;
                read_profile_version(root, &actor_id, version)?;
                checked += 1;
            }
        }
    }
    for entry in fs::read_dir(store.join("availability")).map_err(super::display)? {
        let path = entry.map_err(super::display)?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            let actor_id = path
                .file_stem()
                .and_then(|value| value.to_str())
                .ok_or("invalid availability filename")?;
            read_availability(root, actor_id)?
                .ok_or("availability lease disappeared during verification")?;
            checked += 1;
        }
    }
    checked += read_imported(root)?.len();
    Ok(checked)
}

pub(super) fn validate_api_session(
    root: &Path,
    session_id: &str,
    actor_id: &str,
    workloom_id: &str,
) -> Result<(), String> {
    let session = read_session(root, session_id)?;
    if session.actor_id != actor_id || session.workloom_id.as_deref() != Some(workloom_id) {
        return Err("loom session does not match the authorized actor and Workloom".into());
    }
    if session.status != "active" {
        return Err("loom session is not active".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_session() -> Session {
        Session {
            schema_version: SCHEMA_VERSION,
            id: "a".repeat(64),
            task_id: "task-1".into(),
            actor_id: "agent-1".into(),
            actor_kind: "agent".into(),
            profile_id: None,
            profile_version: None,
            workloom_id: None,
            workloom_name: None,
            thread: "weft".into(),
            base_revision: None,
            observed_tip: None,
            parent_session_id: None,
            conversation_ref: Some(ConversationReference {
                provider: "codex".into(),
                thread_id: "private-conversation-id".into(),
            }),
            status: "active".into(),
            started_at: 1,
            updated_at: 1,
            events: Vec::new(),
            handoffs: Vec::new(),
        }
    }

    fn append_test_event(
        root: &Path,
        session: &mut Session,
        summary: &str,
        visibility: &str,
        idempotency_key: Option<&str>,
    ) -> ActivityEvent {
        append_event(
            root,
            session,
            "agent-1",
            EventInput {
                kind: "checkpoint".into(),
                summary: Some(summary.into()),
                paths: vec!["src/lib.rs".into()],
                revision_ids: Vec::new(),
                stitch_run_ids: Vec::new(),
                visibility: visibility.into(),
            },
            idempotency_key,
        )
        .unwrap()
    }

    fn add_test_handoff(session: &mut Session) {
        let body = HandoffBody {
            goal: "continue implementation".into(),
            completed: vec!["saved checkpoint".into()],
            decisions: vec!["keep the public summary concise".into()],
            open_items: vec!["review imports".into()],
            blockers: Vec::new(),
            validation: vec!["unit suite not run".into()],
            risks: Vec::new(),
            next_actions: vec!["inspect the API".into()],
            evidence_ids: Vec::new(),
            visibility: "exportable".into(),
        };
        let version = 1;
        let created_by = session.actor_id.as_str();
        let created_at = 2;
        let through_event_sequence = session.events.len() as u64;
        let thread_tip = None::<String>;
        let identity = serde_json::to_vec(&(
            session.id.as_str(),
            version,
            created_by,
            created_at,
            through_event_sequence,
            &thread_tip,
            body.visibility.as_str(),
            &body,
        ))
        .unwrap();
        let digest = super::super::swatch_id("loom-coordination-handoff", &identity);
        session.handoffs.push(HandoffSnapshot {
            id: digest.clone(),
            digest,
            version,
            created_by: created_by.into(),
            created_at,
            through_event_sequence,
            thread_tip,
            visibility: body.visibility.clone(),
            body: Some(body),
            redacted: false,
        });
        session.status = "handed_off".into();
    }

    #[test]
    fn event_and_handoff_digests_verify_and_redaction_removes_text() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        ensure_store(root).unwrap();
        let mut session = Session {
            schema_version: SCHEMA_VERSION,
            id: "a".repeat(64),
            task_id: "task-1".into(),
            actor_id: "agent-1".into(),
            actor_kind: "agent".into(),
            profile_id: None,
            profile_version: None,
            workloom_id: None,
            workloom_name: None,
            thread: "weft".into(),
            base_revision: None,
            observed_tip: None,
            parent_session_id: None,
            conversation_ref: None,
            status: "active".into(),
            started_at: 1,
            updated_at: 1,
            events: Vec::new(),
            handoffs: Vec::new(),
        };
        let event = append_event(
            root,
            &mut session,
            "agent-1",
            EventInput {
                kind: "checkpoint".into(),
                summary: Some("secret note".into()),
                paths: vec![],
                revision_ids: vec![],
                stitch_run_ids: vec![],
                visibility: "local".into(),
            },
            None,
        )
        .unwrap();
        validate_event(&session.id, &event).unwrap();
        session.events[0].summary = None;
        session.events[0].redacted = true;
        validate_event(&session.id, &session.events[0]).unwrap();
    }

    #[test]
    fn appends_are_idempotent_and_profile_versions_remain_pinned() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        ensure_store(root).unwrap();
        record_actor(root, "agent-1", "agent", "Agent One").unwrap();
        let profile_v1 = AgentProfile {
            schema_version: SCHEMA_VERSION,
            actor_id: "agent-1".into(),
            display_name: "Agent One".into(),
            version: 1,
            provider: None,
            model_family: None,
            skills: vec!["rust".into()],
            task_types: vec!["implementation".into()],
            tools: vec!["cargo".into()],
            expertise_paths: vec!["src".into()],
            constraints: Vec::new(),
            updated_at: 1,
        };
        ensure_real_directory(
            &profile_version_path(root, "agent-1", 1)
                .unwrap()
                .parent()
                .unwrap(),
        )
        .unwrap();
        write_bounded(
            &profile_version_path(root, "agent-1", 1).unwrap(),
            &profile_v1,
            MAX_PROFILE_BYTES,
        )
        .unwrap();
        write_bounded(
            &store_path(root, "profiles", "agent-1").unwrap(),
            &profile_v1,
            MAX_PROFILE_BYTES,
        )
        .unwrap();
        let mut session = test_session();
        session.profile_id = Some("agent-1".into());
        session.profile_version = Some(1);
        append_test_event(root, &mut session, "checkpoint", "local", Some("request-1"));
        let repeated =
            append_test_event(root, &mut session, "checkpoint", "local", Some("request-1"));
        assert_eq!(session.events.len(), 1);
        assert_eq!(session.events[0].id, repeated.id);
        assert!(append_event(
            root,
            &mut session,
            "agent-1",
            EventInput {
                kind: "checkpoint".into(),
                summary: Some("different".into()),
                paths: vec!["src/lib.rs".into()],
                revision_ids: Vec::new(),
                stitch_run_ids: Vec::new(),
                visibility: "local".into(),
            },
            Some("request-1"),
        )
        .is_err());

        let profile_v2 = AgentProfile {
            version: 2,
            display_name: "Agent One Updated".into(),
            updated_at: 2,
            ..profile_v1
        };
        write_bounded(
            &profile_version_path(root, "agent-1", 2).unwrap(),
            &profile_v2,
            MAX_PROFILE_BYTES,
        )
        .unwrap();
        write_bounded(
            &store_path(root, "profiles", "agent-1").unwrap(),
            &profile_v2,
            MAX_PROFILE_BYTES,
        )
        .unwrap();
        validate_session(root, &session).unwrap();
        assert_eq!(read_profile_version(root, "agent-1", 1).unwrap().version, 1);
        assert_eq!(read_profile(root, "agent-1").unwrap().version, 2);
    }

    #[test]
    fn export_filters_private_fields_and_import_is_idempotent_and_unverified() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let source_root = source.path();
        ensure_store(source_root).unwrap();
        record_actor(source_root, "agent-1", "agent", "Agent One").unwrap();
        let mut session = test_session();
        append_test_event(
            source_root,
            &mut session,
            "public checkpoint",
            "exportable",
            None,
        );
        append_test_event(source_root, &mut session, "private note", "local", None);
        add_test_handoff(&mut session);
        write_session(source_root, &session).unwrap();

        let (records, omitted) = export_inventory(source_root, Some("weft")).unwrap();
        assert_eq!(records.len(), 3);
        assert_eq!(omitted, 2);
        let encoded = serde_json::to_string(&records).unwrap();
        assert!(encoded.contains("public checkpoint"));
        assert!(encoded.contains("continue implementation"));
        assert!(!encoded.contains("private note"));
        assert!(!encoded.contains("private-conversation-id"));
        assert!(records.iter().any(|record| {
            record.record_kind == "session" && record.body.get("conversation_ref").is_none()
        }));

        let origin = "swatch-bundle:test-digest";
        let first = import_records(destination.path(), &records, origin).unwrap();
        let second = import_records(destination.path(), &records, origin).unwrap();
        assert_eq!(first, second);
        let batches = read_imported_batches(destination.path()).unwrap();
        assert_eq!(batches.len(), 1);
        assert!(batches[0].2.records.iter().all(|record| {
            record
                .import_origins
                .last()
                .is_some_and(|value| value == origin)
        }));
        assert_eq!(
            imported_context(destination.path(), Some("weft"), Some("task-1"))
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn export_records_reject_changed_payloads_and_duplicates() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        ensure_store(root).unwrap();
        let mut session = test_session();
        append_test_event(root, &mut session, "done", "exportable", None);
        write_session(root, &session).unwrap();
        let (records, _) = export_inventory(root, Some("weft")).unwrap();
        let event = records
            .iter()
            .find(|record| record.record_kind == "event")
            .unwrap()
            .clone();

        validate_export_records(std::slice::from_ref(&event)).unwrap();
        assert!(validate_export_records(&[event.clone(), event.clone()]).is_err());
        let mut changed = event;
        changed.body["summary"] = json!("tampered");
        assert!(validate_export_records(&[changed]).is_err());
    }

    #[test]
    fn old_repositories_and_api_session_binding_are_safe() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        assert_eq!(verify(root).unwrap(), 0);
        assert!(read_all_sessions(root).unwrap().is_empty());
        assert!(read_imported_batches(root).unwrap().is_empty());

        ensure_store(root).unwrap();
        let mut session = test_session();
        session.workloom_id = Some("workloom-1".into());
        write_session(root, &session).unwrap();
        validate_api_session(root, &session.id, "agent-1", "workloom-1").unwrap();
        assert!(validate_api_session(root, &session.id, "another-agent", "workloom-1").is_err());
        assert!(validate_api_session(root, &session.id, "agent-1", "another-workloom").is_err());
        session.status = "completed".into();
        write_session(root, &session).unwrap();
        assert!(validate_api_session(root, &session.id, "agent-1", "workloom-1").is_err());
    }

    #[test]
    fn recommendations_filter_declared_capabilities_and_expired_leases() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        ensure_store(root).unwrap();
        record_actor(root, "agent-1", "agent", "Agent One").unwrap();
        let profile = AgentProfile {
            schema_version: SCHEMA_VERSION,
            actor_id: "agent-1".into(),
            display_name: "Agent One".into(),
            version: 1,
            provider: None,
            model_family: None,
            skills: vec!["rust".into()],
            task_types: vec!["implementation".into()],
            tools: vec!["cargo".into()],
            expertise_paths: vec!["src".into()],
            constraints: Vec::new(),
            updated_at: 1,
        };
        ensure_real_directory(
            profile_version_path(root, "agent-1", 1)
                .unwrap()
                .parent()
                .unwrap(),
        )
        .unwrap();
        write_bounded(
            &profile_version_path(root, "agent-1", 1).unwrap(),
            &profile,
            MAX_PROFILE_BYTES,
        )
        .unwrap();
        write_bounded(
            &store_path(root, "profiles", "agent-1").unwrap(),
            &profile,
            MAX_PROFILE_BYTES,
        )
        .unwrap();
        let now = super::super::unix_time().unwrap();
        let mut lease = AvailabilityLease {
            schema_version: SCHEMA_VERSION,
            actor_id: "agent-1".into(),
            available_until: now + 60,
            offered_tools: vec!["cargo".into()],
            updated_at: now,
        };
        write_bounded(
            &store_path(root, "availability", "agent-1").unwrap(),
            &lease,
            MAX_PROFILE_BYTES,
        )
        .unwrap();
        let query = RecommendationQuery {
            task_type: Some("implementation".into()),
            skills: vec!["rust".into()],
            tools: vec!["cargo".into()],
            paths: vec!["src/lib.rs".into()],
        };
        let candidates = recommend(root, root, &query, 10).unwrap();
        assert_eq!(candidates.len(), 1);
        assert!(candidates[0].available);
        assert!(candidates[0]
            .reasons
            .iter()
            .any(|reason| reason.contains("declares skill 'rust'")));
        assert!(candidates[0]
            .reasons
            .iter()
            .any(|reason| reason.contains("declares familiarity")));

        lease.available_until = now.saturating_sub(1);
        write_bounded(
            &store_path(root, "availability", "agent-1").unwrap(),
            &lease,
            MAX_PROFILE_BYTES,
        )
        .unwrap();
        assert!(!recommend(root, root, &query, 10).unwrap()[0].available);
        let unsupported_task = RecommendationQuery {
            task_type: Some("review".into()),
            ..query
        };
        assert!(recommend(root, root, &unsupported_task, 10)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn session_paths_and_unknown_event_kinds_fail_closed() {
        let event = ActivityEvent {
            id: "a".repeat(64),
            digest: "a".repeat(64),
            sequence: 1,
            kind: "mystery".into(),
            actor_id: "agent".into(),
            created_at: 1,
            summary: None,
            paths: vec![],
            revision_ids: vec![],
            stitch_run_ids: vec![],
            visibility: "local".into(),
            idempotency_digest: None,
            redacted: false,
        };
        assert!(validate_event(&"a".repeat(64), &event).is_err());
    }
}
