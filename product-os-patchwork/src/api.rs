use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const REQUEST_LIMIT: usize = 1024 * 1024;
const RESPONSE_STREAM_LIMIT: usize = 8 * 1024 * 1024;
const DEFAULT_TIMEOUT_MS: u64 = 300_000;
const MAX_TIMEOUT_MS: u64 = 3_600_000;
const API_REQUEST_HEARTBEAT: Duration = Duration::from_secs(5);
const API_REQUEST_STALE_AFTER: Duration = Duration::from_secs(30);
const API_STREAM_WORKERS: usize = 8;
const API_STREAM_QUEUE_CAPACITY: usize = 32;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApiRequest {
    schema_version: u32,
    request_id: String,
    working_directory: PathBuf,
    command: String,
    #[serde(default)]
    arguments: Vec<String>,
    #[serde(default)]
    idempotency_key: Option<String>,
    #[serde(default)]
    loom_session_id: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
    #[serde(default)]
    capability_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ci_cd_guard: Option<super::stitch_checks::CiCdGuard>,
    #[serde(skip)]
    authorization: Option<super::agent_capabilities::Authorization>,
}

#[derive(Serialize, Deserialize)]
struct IdempotencyRecord {
    schema_version: u32,
    request_fingerprint: String,
    state: String,
    #[serde(default)]
    created_at: u64,
    #[serde(default)]
    completed_at: Option<u64>,
    #[serde(default)]
    response: Option<Value>,
}

#[derive(Serialize, Deserialize)]
struct ActiveRequestRecord {
    request_id: String,
    token: String,
    owner_pid: u32,
    heartbeat_at: u64,
}

struct ActiveRequest {
    root: PathBuf,
    request_hash: String,
    record: ActiveRequestRecord,
}

struct BoundedStream {
    bytes: Vec<u8>,
    truncated: bool,
}

pub(super) fn run(args: &[String]) {
    if args.len() == 1 && args[0] == "stream" {
        serve_stream();
        return;
    }
    let result = if args.is_empty() {
        handle_request()
    } else {
        handle_admin_command(args)
    };
    println!("{}", result);
}

fn api_schema() -> Value {
    let request = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "urn:patchwork:api:request:v1",
        "title": "Patchwork API request",
        "type": "object",
        "additionalProperties": false,
        "required": ["schema_version", "request_id", "working_directory", "command"],
        "properties": {
            "schema_version": {"const": 1},
            "request_id": {"type": "string", "minLength": 1, "maxLength": 128},
            "working_directory": {"type": "string", "minLength": 1, "description": "Absolute path to an existing directory."},
            "command": {"type": "string", "minLength": 1, "description": "Allowlisted native Patchwork command; inspect capabilities for the current command inventory. API schema v1 also accepts the former `check` command as a compatibility input and translates it to `stitch check` or `weave workflow`, and the former `operation` command as an input for `seam` with its version-1 response shape; new callers should use the native names."},
            "arguments": {"type": "array", "items": {"type": "string", "description": "Must not contain NUL bytes."}},
            "idempotency_key": {"type": "string", "minLength": 1, "maxLength": 128, "pattern": "^[A-Za-z0-9._-]+$"},
            "loom_session_id": {"type": "string", "minLength": 1, "maxLength": 128, "pattern": "^[A-Za-z0-9._-]+$", "description": "For authorized activity writes, binds the request to an active Loom coordination session owned by the grant actor and Workloom."},
            "timeout_ms": {"type": "integer", "minimum": 1, "maximum": MAX_TIMEOUT_MS},
            "capability_token": {"type": "string", "minLength": 1},
            "ci_cd_guard": {
                "type": "object", "additionalProperties": false,
                "required": ["event", "parent_revision", "target", "source_revision", "protected_paths", "checks"],
                "properties": {
                    "event": {"type": "string"},
                    "parent_revision": {"type": ["string", "null"]},
                    "candidate_pattern_id": {"type": ["string", "null"]},
                    "target": {"type": "string"},
                    "source_revision": {"type": ["string", "null"]},
                    "protected_paths": {"type": "array", "items": {"type": "string"}},
                    "inspect_only": {"type": "boolean"},
                    "checks": {"type": "object", "minProperties": 1, "additionalProperties": {
                        "type": "object", "additionalProperties": false,
                        "required": ["definition_id", "command", "timeout_seconds"],
                        "properties": {
                            "definition_id": {"type": "string"},
                            "command": {"type": "array", "items": {"type": "string"}},
                            "timeout_seconds": {"type": "integer", "minimum": 1},
                            "max_age_seconds": {"type": ["integer", "null"], "minimum": 1}
                        }
                    }}
                }
            }
        }
    });
    let response = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "urn:patchwork:api:response:v1",
        "title": "Patchwork API response",
        "type": "object",
        "additionalProperties": false,
        "required": ["schema_version", "request_id", "ok", "data", "authorization", "diagnostics", "truncated", "idempotency_replayed", "error"],
        "properties": {
            "schema_version": {"const": 1},
            "request_id": {"type": ["string", "null"]},
            "ok": {"type": "boolean"},
            "data": {},
            "authorization": {
                "oneOf": [
                    {"type": "null"},
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["grant_id", "actor_id", "workloom_id"],
                        "properties": {
                            "grant_id": {"type": "string"},
                            "actor_id": {"type": "string"},
                            "workloom_id": {"type": "string"}
                        }
                    }
                ]
            },
            "diagnostics": {"type": "string"},
            "truncated": {"type": "boolean"},
            "idempotency_replayed": {"type": "boolean"},
            "error": {
                "oneOf": [
                    {"type": "null"},
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["code", "message", "exit_code", "recovery_hint"],
                        "properties": {
                            "code": {"type": "string"},
                            "message": {"type": "string"},
                            "exit_code": {"type": "integer"},
                            "recovery_hint": {"type": ["string", "null"]}
                        }
                    }
                ]
            }
        }
    });
    json!({
        "schema_version": 1,
        "transport": "Patchwork agent API",
        "direct_command_option": "--response=json",
        "limits": {
            "maximum_request_bytes": REQUEST_LIMIT,
            "maximum_command_output_bytes": RESPONSE_STREAM_LIMIT,
            "default_timeout_ms": DEFAULT_TIMEOUT_MS,
            "maximum_timeout_ms": MAX_TIMEOUT_MS
        },
        "request_schema": request,
        "response_schema": response
    })
}

enum StreamFrame {
    Request(Vec<u8>),
    TooLarge,
}

fn serve_stream() {
    let (sender, receiver) = mpsc::sync_channel::<StreamFrame>(API_STREAM_QUEUE_CAPACITY);
    let receiver = Arc::new(Mutex::new(receiver));
    let output = Arc::new(Mutex::new(io::stdout()));
    let mut workers = Vec::with_capacity(API_STREAM_WORKERS);
    for _ in 0..API_STREAM_WORKERS {
        let receiver = Arc::clone(&receiver);
        let output = Arc::clone(&output);
        workers.push(thread::spawn(move || loop {
            let frame = {
                let Ok(receiver) = receiver.lock() else {
                    return;
                };
                receiver.recv()
            };
            let Ok(frame) = frame else {
                return;
            };
            let response = match frame {
                StreamFrame::Request(bytes) => handle_request_bytes(&bytes),
                StreamFrame::TooLarge => error_response(
                    None,
                    "invalid_request",
                    format!("API stream request exceeds {REQUEST_LIMIT} bytes"),
                ),
            };
            if let Ok(mut output) = output.lock() {
                let _ = serde_json::to_writer(&mut *output, &response);
                let _ = output.write_all(b"\n");
                let _ = output.flush();
            }
        }));
    }

    let stdin = io::stdin();
    let mut input = BufReader::new(stdin.lock());
    loop {
        match read_stream_frame(&mut input) {
            Ok(Some(frame)) => {
                if matches!(&frame, StreamFrame::Request(bytes) if bytes.iter().all(u8::is_ascii_whitespace))
                {
                    continue;
                }
                if sender.send(frame).is_err() {
                    break;
                }
            }
            Ok(None) => break,
            Err(error) => {
                eprintln!("Patchwork API stream read failed: {error}");
                break;
            }
        }
    }
    drop(sender);
    for worker in workers {
        let _ = worker.join();
    }
}

fn read_stream_frame(reader: &mut impl BufRead) -> io::Result<Option<StreamFrame>> {
    let mut bytes = Vec::with_capacity(4096);
    let mut too_large = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if too_large {
                return Ok(Some(StreamFrame::TooLarge));
            }
            return Ok((!bytes.is_empty()).then_some(StreamFrame::Request(bytes)));
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let frame_length = newline.unwrap_or(available.len());
        if !too_large {
            if bytes.len().saturating_add(frame_length) > REQUEST_LIMIT {
                too_large = true;
                bytes.clear();
            } else {
                bytes.extend_from_slice(&available[..frame_length]);
            }
        }
        let consumed = newline.map_or(available.len(), |index| index + 1);
        reader.consume(consumed);
        if newline.is_some() {
            return Ok(Some(if too_large {
                StreamFrame::TooLarge
            } else {
                StreamFrame::Request(bytes)
            }));
        }
    }
}

fn handle_admin_command(args: &[String]) -> Value {
    if args.len() == 1 && args[0] == "schema" {
        return api_schema();
    }
    let cwd = match env::current_dir() {
        Ok(cwd) => cwd,
        Err(error) => return error_response(None, "working_directory_error", error.to_string()),
    };
    let root = match super::repo(&cwd) {
        Ok(root) => root,
        Err(message) => return error_response(None, "repository_required", message),
    };
    let root = match super::workloom_control_root(&root) {
        Ok(root) => root,
        Err(message) => return error_response(None, "repository_required", message),
    };
    match args.first().map(String::as_str) {
        Some("requests") if args.len() == 2 && args[1] == "--json" => {
            list_requests(&root)
        }
        Some("requests") if args.len() == 1 => list_requests(&root),
        Some("resolve") if args.len() == 3 => resolve_request(&root, &args[1], &args[2]),
        Some("cancel") if args.len() == 2 => cancel_request(&root, &args[1]),
        _ => error_response(
            None,
            "invalid_api_command",
            "use 'patchwork api schema', 'patchwork api' with a JSON request, 'patchwork api stream' with newline-delimited requests, 'patchwork api requests [--json]', 'patchwork api cancel <request-id>', or 'patchwork api resolve <idempotency-key> --acknowledge-applied|--allow-retry-after-review'".into(),
        ),
    }
}

fn cancel_request(root: &Path, request_id: &str) -> Value {
    if request_id.is_empty() || request_id.len() > 128 {
        return error_response(
            None,
            "invalid_request_id",
            "request_id must contain 1 to 128 bytes".into(),
        );
    }
    let request_hash = super::swatch_id("api-request-id", request_id.as_bytes());
    let _request_lock =
        match super::acquire_thread_lock(root, &format!("api-request-{request_hash}")) {
            Ok(lock) => lock,
            Err(message) => return error_response(None, "request_lock_failed", message),
        };
    let (active_path, cancel_path) = request_control_paths(root, &request_hash);
    let active: ActiveRequestRecord = match read_json(&active_path) {
        Ok(active) => active,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return error_response(
                None,
                "request_not_running",
                "no active API request has this request_id".into(),
            )
        }
        Err(error) => return error_response(None, "request_state_invalid", error.to_string()),
    };
    if active.request_id != request_id || !active_request_is_live(&active) {
        return error_response(
            None,
            "request_not_running",
            "no active API request has this request_id".into(),
        );
    }
    let marker = json!({ "request_id": request_id, "token": active.token, "requested_at": super::unix_time().unwrap_or_default() });
    let bytes = match serde_json::to_vec(&marker) {
        Ok(bytes) => bytes,
        Err(error) => return error_response(None, "request_cancel_failed", error.to_string()),
    };
    match super::atomic_write(&cancel_path, &bytes) {
        Ok(()) => admin_success(json!({"request_id":request_id,"cancellation":"requested"})),
        Err(message) => error_response(None, "request_cancel_failed", message),
    }
}

fn request_control_paths(root: &Path, request_hash: &str) -> (PathBuf, PathBuf) {
    let control = root.join("api-control");
    (
        control.join("active").join(format!("{request_hash}.json")),
        control.join("cancel").join(format!("{request_hash}.json")),
    )
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> io::Result<T> {
    let bytes = fs::read(path)?;
    serde_json::from_slice(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn active_request_is_live(record: &ActiveRequestRecord) -> bool {
    let now = super::unix_time().unwrap_or_default();
    if now.saturating_sub(record.heartbeat_at) > API_REQUEST_STALE_AFTER.as_secs() {
        return false;
    }
    #[cfg(unix)]
    {
        let result = unsafe { libc::kill(record.owner_pid as i32, 0) };
        result == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        // A fresh heartbeat is sufficient on Windows; cancellation never signals this PID.
        true
    }
}

impl ActiveRequest {
    fn register(root: &Path, request_id: &str) -> Result<Self, ApiError> {
        let request_hash = super::swatch_id("api-request-id", request_id.as_bytes());
        let _request_lock =
            super::acquire_thread_lock(root, &format!("api-request-{request_hash}"))
                .map_err(|message| ApiError::new("request_lock_failed", message, 2))?;
        let (active_path, cancel_path) = request_control_paths(root, &request_hash);
        if let Ok(existing) = read_json::<ActiveRequestRecord>(&active_path) {
            if active_request_is_live(&existing) {
                return Err(ApiError::new(
                    "request_id_in_use",
                    "another active API request is already using this request_id".into(),
                    2,
                ));
            }
            let _ = fs::remove_file(&active_path);
        }
        if cancel_path.exists() {
            fs::remove_file(&cancel_path).map_err(|error| {
                ApiError::new("request_state_cleanup_failed", error.to_string(), 2)
            })?;
        }
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let unique = format!("{}:{}:{nonce}", request_id, std::process::id());
        let record = ActiveRequestRecord {
            request_id: request_id.to_owned(),
            token: super::swatch_id("api-request-token", unique.as_bytes()),
            owner_pid: std::process::id(),
            heartbeat_at: super::unix_time().unwrap_or_default(),
        };
        let bytes = serde_json::to_vec(&record)
            .map_err(|error| ApiError::new("request_state_write_failed", error.to_string(), 2))?;
        if let Some(parent) = active_path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                ApiError::new("request_state_write_failed", error.to_string(), 2)
            })?;
        }
        super::atomic_write(&active_path, &bytes)
            .map_err(|message| ApiError::new("request_state_write_failed", message, 2))?;
        Ok(Self {
            root: root.to_owned(),
            request_hash,
            record,
        })
    }

    fn refresh(&mut self) {
        self.record.heartbeat_at = super::unix_time().unwrap_or_default();
        let (active_path, _) = request_control_paths(&self.root, &self.request_hash);
        if let Ok(bytes) = serde_json::to_vec(&self.record) {
            let _ = super::atomic_write(&active_path, &bytes);
        }
    }

    fn is_cancelled(&self) -> bool {
        let (_, cancel_path) = request_control_paths(&self.root, &self.request_hash);
        read_json::<Value>(&cancel_path)
            .ok()
            .is_some_and(|marker| marker["token"].as_str() == Some(&self.record.token))
    }
}

impl Drop for ActiveRequest {
    fn drop(&mut self) {
        let Ok(_request_lock) =
            super::acquire_thread_lock(&self.root, &format!("api-request-{}", self.request_hash))
        else {
            return;
        };
        let (active_path, cancel_path) = request_control_paths(&self.root, &self.request_hash);
        if read_json::<ActiveRequestRecord>(&active_path)
            .ok()
            .is_some_and(|active| active.token == self.record.token)
        {
            let _ = fs::remove_file(active_path);
            let _ = fs::remove_file(cancel_path);
        }
    }
}

impl ApiError {
    fn new(code: &'static str, message: String, exit_code: i32) -> Self {
        Self {
            code,
            message,
            exit_code,
            diagnostics: String::new(),
            truncated: false,
            recovery_hint: None,
        }
    }
}

fn list_requests(root: &Path) -> Value {
    let directory = root.join("requests");
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return admin_success(json!({"requests":[]}))
        }
        Err(error) => return error_response(None, "request_list_failed", error.to_string()),
    };
    let mut requests = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => return error_response(None, "request_list_failed", error.to_string()),
        };
        if !entry
            .file_type()
            .map(|kind| kind.is_file())
            .unwrap_or(false)
        {
            continue;
        }
        let key_id = entry
            .path()
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_owned();
        let _key_lock = match super::acquire_thread_lock(root, &format!("api-{key_id}")) {
            Ok(lock) => lock,
            Err(message) => return error_response(None, "request_list_failed", message),
        };
        let record: IdempotencyRecord = match fs::read(entry.path())
            .map_err(|error| error.to_string())
            .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|error| error.to_string()))
        {
            Ok(record) => record,
            Err(message) => {
                return error_response(
                    None,
                    "idempotency_record_invalid",
                    format!("could not read request record {key_id}: {message}"),
                )
            }
        };
        requests.push(json!({
            "key_id": key_id,
            "state": record.state,
            "request_fingerprint": record.request_fingerprint,
            "created_at": record.created_at,
            "completed_at": record.completed_at,
            "outcome_uncertain": record.state == "in_progress"
                || record.response.as_ref().and_then(|response| response["error"]["code"].as_str()).is_some_and(|code| matches!(code, "command_timed_out" | "command_cancelled"))
        }));
    }
    requests.sort_by(|left, right| left["key_id"].as_str().cmp(&right["key_id"].as_str()));
    admin_success(json!({"requests":requests}))
}

fn resolve_request(root: &Path, key: &str, resolution: &str) -> Value {
    if !valid_idempotency_key(key) {
        return error_response(
            None,
            "invalid_idempotency_key",
            "idempotency key has an invalid format".into(),
        );
    }
    if !matches!(
        resolution,
        "--acknowledge-applied" | "--allow-retry-after-review"
    ) {
        return error_response(
            None,
            "invalid_resolution",
            "choose --acknowledge-applied or --allow-retry-after-review".into(),
        );
    }
    let key_id = super::swatch_id("api-idempotency-key", key.as_bytes());
    let _key_lock = match super::acquire_thread_lock(root, &format!("api-{key_id}")) {
        Ok(lock) => lock,
        Err(message) => return error_response(None, "idempotency_lock_failed", message),
    };
    let path = root.join("requests").join(format!("{key_id}.json"));
    let mut record: IdempotencyRecord = match fs::read(&path)
        .map_err(|error| error.to_string())
        .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|error| error.to_string()))
    {
        Ok(record) => record,
        Err(message) => {
            return error_response(
                None,
                "request_record_unavailable",
                format!("could not read the request record: {message}"),
            )
        }
    };
    let outcome_uncertain = record.state == "in_progress"
        || record
            .response
            .as_ref()
            .and_then(|response| response["error"]["code"].as_str())
            .is_some_and(|code| matches!(code, "command_timed_out" | "command_cancelled"));
    if !outcome_uncertain {
        return error_response(
            None,
            "request_already_resolved",
            format!("request record is already in state '{}'", record.state),
        );
    }
    if resolution == "--allow-retry-after-review" {
        if let Err(error) = fs::remove_file(&path) {
            return error_response(None, "request_resolution_failed", error.to_string());
        }
        if let Err(error) = super::sync_directory(path.parent().unwrap_or(root)) {
            return error_response(None, "request_resolution_failed", error);
        }
        return admin_success(
            json!({"resolution":"retry-enabled","key_id":key_id,"warning":"a later retry may repeat a mutation if the prior request had already applied"}),
        );
    }
    record.state = "completed".into();
    record.completed_at = super::unix_time().ok();
    record.response = Some(json!({
        "schema_version":1,
        "request_id":Value::Null,
        "ok":false,
        "data":Value::Null,
        "diagnostics":"",
        "truncated":false,
        "idempotency_replayed":false,
        "error":{
            "code":"outcome_acknowledged",
            "message":"the prior outcome was manually acknowledged; the original response is unavailable",
            "exit_code":2,
            "recovery_hint":"inspect seam history and repository status before continuing"
        }
    }));
    match serde_json::to_vec(&record)
        .map_err(|error| error.to_string())
        .and_then(|bytes| super::atomic_write(&path, &bytes))
    {
        Ok(()) => admin_success(json!({"resolution":"outcome-acknowledged","key_id":key_id})),
        Err(message) => error_response(None, "request_resolution_failed", message),
    }
}

fn admin_success(data: Value) -> Value {
    json!({
        "schema_version": 1,
        "request_id": Value::Null,
        "ok": true,
        "data": data,
        "authorization": Value::Null,
        "diagnostics": "",
        "truncated": false,
        "idempotency_replayed": false,
        "error": Value::Null
    })
}

fn handle_request() -> Value {
    let request_bytes = match read_request() {
        Ok(bytes) => bytes,
        Err(message) => return error_response(None, "invalid_request", message),
    };
    handle_request_bytes(&request_bytes)
}

fn handle_request_bytes(request_bytes: &[u8]) -> Value {
    let mut request: ApiRequest = match serde_json::from_slice(request_bytes) {
        Ok(request) => request,
        Err(error) => {
            return error_response(
                None,
                "invalid_request",
                format!("request must be a valid Patchwork API JSON object: {error}"),
            )
        }
    };
    let request_id = request.request_id.clone();
    if request.schema_version != 1 {
        return error_response(
            Some(request_id),
            "unsupported_schema_version",
            "supported API request schema_version is 1".into(),
        );
    }
    if request.request_id.is_empty() || request.request_id.len() > 128 {
        return error_response(
            Some(request_id),
            "invalid_request_id",
            "request_id must contain 1 to 128 bytes".into(),
        );
    }
    if !is_supported_command(&request.command) {
        return error_response(
            Some(request_id),
            "unsupported_command",
            format!(
                "'{}' is not an exposed Patchwork API command",
                request.command
            ),
        );
    }
    if request.command == "api" || request.command.starts_with("__") {
        return error_response(
            Some(request_id),
            "unsupported_command",
            "nested API dispatch and internal worker commands are not exposed".into(),
        );
    }
    if request
        .arguments
        .iter()
        .any(|argument| argument.contains('\0'))
    {
        return error_response(
            Some(request_id),
            "invalid_arguments",
            "arguments cannot contain NUL bytes".into(),
        );
    }
    if request
        .timeout_ms
        .is_some_and(|timeout| timeout == 0 || timeout > MAX_TIMEOUT_MS)
    {
        return error_response(
            Some(request_id),
            "invalid_timeout",
            format!("timeout_ms must be between 1 and {MAX_TIMEOUT_MS}"),
        );
    }
    if !request.working_directory.is_absolute() {
        return error_response(
            Some(request_id),
            "invalid_working_directory",
            "working_directory must be an absolute path".into(),
        );
    }
    if !request.working_directory.is_dir() {
        return error_response(
            Some(request_id),
            "invalid_working_directory",
            "working_directory must exist and be a directory".into(),
        );
    }

    if let Ok(overlay_root) = super::repo(&request.working_directory) {
        if let Ok(repository_root) = super::workloom_control_root(&overlay_root) {
            match super::agent_capabilities::authorize_request(
                &repository_root,
                &request.working_directory,
                request.capability_token.as_deref(),
                &request.command,
                &request.arguments,
            ) {
                Ok(authorization) => request.authorization = authorization,
                Err(message) => {
                    return error_response(Some(request_id), "capability_denied", message)
                }
            }
        }
    }

    if let Err(message) = validate_loom_session_association(&request) {
        return error_response(Some(request_id), "invalid_loom_session", message);
    }
    if let Some(guard) = request.ci_cd_guard.as_ref() {
        let authorized = request
            .authorization
            .as_ref()
            .is_some_and(|grant| grant.path_prefixes.is_none());
        if !authorized || request.idempotency_key.is_none() {
            return error_response(Some(request_id), "ci_cd_guard_denied",
                "CI/CD publication requires an authenticated all-paths grant and an idempotency key".into());
        }
        if let Err(message) = guard.validate_operation(&request.command, &request.arguments) {
            return error_response(Some(request_id), "ci_cd_guard_denied", message);
        }
    }

    if let Some(key) = request.idempotency_key.as_deref() {
        if !valid_idempotency_key(key) {
            return error_response(
                Some(request_id),
                "invalid_idempotency_key",
                "idempotency_key must contain 1 to 128 ASCII letters, digits, '.', '_' or '-'"
                    .into(),
            );
        }
        return execute_idempotent(&request, key);
    }
    execute_request(&request)
}

fn validate_loom_session_association(request: &ApiRequest) -> Result<(), String> {
    let coordination = request.command == "loom"
        && request
            .arguments
            .first()
            .is_some_and(|argument| argument == "coordination");
    if !coordination {
        return if request.loom_session_id.is_some() {
            Err("loom_session_id is valid only for loom coordination requests".into())
        } else {
            Ok(())
        };
    }

    let domain = request
        .arguments
        .get(1)
        .map(String::as_str)
        .unwrap_or_default();
    let action = request
        .arguments
        .get(2)
        .map(String::as_str)
        .unwrap_or_default();
    let needs_existing_session = matches!(
        (domain, action),
        ("session", "finish") | ("event", "append" | "redact") | ("handoff", "set" | "redact")
    );
    let target = needs_existing_session
        .then(|| request.arguments.get(3).map(String::as_str))
        .flatten();

    if request.authorization.is_some()
        && needs_existing_session
        && request.loom_session_id.is_none()
    {
        return Err("authorized Loom activity writes require loom_session_id for actor and Workloom binding".into());
    }
    let Some(session_id) = request.loom_session_id.as_deref() else {
        return Ok(());
    };
    if target != Some(session_id) {
        return Err(
            "loom_session_id must match the session targeted by this activity write".into(),
        );
    }
    let authorization = request
        .authorization
        .as_ref()
        .ok_or("loom_session_id requires a Patchwork capability authorization")?;
    let overlay_root = super::repo(&request.working_directory)?;
    let repository_root = super::workloom_control_root(&overlay_root)?;
    super::loom_coordination::validate_api_session(
        &repository_root,
        session_id,
        &authorization.actor_id,
        &authorization.workloom_id,
    )
}

fn execute_request(request: &ApiRequest) -> Value {
    let request_id = request.request_id.clone();
    let authorization = request.authorization.as_ref().map(|authorization| {
        json!({
            "grant_id": authorization.grant_id,
            "actor_id": authorization.actor_id,
            "workloom_id": authorization.workloom_id
        })
    });
    match dispatch(request) {
        Ok((data, diagnostics, truncated)) => json!({
            "schema_version": 1,
            "request_id": request_id,
            "ok": true,
            "data": data,
            "authorization": authorization,
            "diagnostics": diagnostics,
            "truncated": truncated,
            "idempotency_replayed": false,
            "error": Value::Null
        }),
        Err(error) => json!({
            "schema_version": 1,
            "request_id": request_id,
            "ok": false,
            "data": Value::Null,
            "authorization": authorization,
            "diagnostics": error.diagnostics,
            "truncated": error.truncated,
            "idempotency_replayed": false,
            "error": {
                "code": error.code,
                "message": error.message,
                "exit_code": error.exit_code,
                "recovery_hint": error.recovery_hint
            }
        }),
    }
}

fn execute_idempotent(request: &ApiRequest, key: &str) -> Value {
    let overlay_root = match super::repo(&request.working_directory) {
        Ok(root) => root,
        Err(message) => {
            return error_response(
                Some(request.request_id.clone()),
                "repository_required",
                format!("idempotency keys require an initialized Patchwork repository: {message}"),
            )
        }
    };
    let repository_root = match super::workloom_control_root(&overlay_root) {
        Ok(root) => root,
        Err(message) => {
            return error_response(
                Some(request.request_id.clone()),
                "repository_required",
                message,
            )
        }
    };
    let key_id = super::swatch_id("api-idempotency-key", key.as_bytes());
    let _key_lock = match super::acquire_thread_lock(&repository_root, &format!("api-{key_id}")) {
        Ok(lock) => lock,
        Err(message) => {
            return error_response(
                Some(request.request_id.clone()),
                "idempotency_lock_failed",
                message,
            )
        }
    };
    let working_directory = match request.working_directory.canonicalize() {
        Ok(path) => path,
        Err(error) => {
            return error_response(
                Some(request.request_id.clone()),
                "invalid_working_directory",
                format!("could not resolve working_directory: {error}"),
            )
        }
    };
    let fingerprint_value = json!({
        "command": request.command,
        "arguments": request.arguments,
        "loom_session_id": request.loom_session_id,
        "working_directory": working_directory,
        "timeout_ms": effective_timeout_ms(request),
        "grant_id": request.authorization.as_ref().map(|grant| grant.grant_id.as_str()),
        "ci_cd_guard": request.ci_cd_guard,
    });
    let fingerprint_bytes = match serde_json::to_vec(&fingerprint_value) {
        Ok(bytes) => bytes,
        Err(error) => {
            return error_response(
                Some(request.request_id.clone()),
                "invalid_request",
                error.to_string(),
            )
        }
    };
    let fingerprint = super::swatch_id("api-request", &fingerprint_bytes);
    let ledger_dir = repository_root.join("requests");
    let record_path = ledger_dir.join(format!("{key_id}.json"));
    if record_path.exists() {
        let record: IdempotencyRecord = match fs::read(&record_path)
            .map_err(|error| error.to_string())
            .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|error| error.to_string()))
        {
            Ok(record) => record,
            Err(message) => {
                return error_response(
                    Some(request.request_id.clone()),
                    "idempotency_record_invalid",
                    format!("could not read the stored request record: {message}"),
                )
            }
        };
        if record.request_fingerprint != fingerprint {
            return error_response(
                Some(request.request_id.clone()),
                "idempotency_key_reused",
                "this idempotency_key is already bound to a different command, argument list, or working directory".into(),
            );
        }
        if record.state == "completed" {
            if let Some(mut response) = record.response {
                response["request_id"] = json!(request.request_id);
                response["idempotency_replayed"] = json!(true);
                return response;
            }
            return error_response(
                Some(request.request_id.clone()),
                "idempotency_record_invalid",
                "completed request record has no response".into(),
            );
        }
        return json!({
            "schema_version": 1,
            "request_id": request.request_id,
            "ok": false,
            "data": Value::Null,
            "diagnostics": "",
            "truncated": false,
            "idempotency_replayed": false,
            "error": {
                "code": "request_outcome_unknown",
                "message": "a previous request with this key began dispatch but did not publish its response; inspect seam history and repository status before retrying with a new idempotency key",
                "exit_code": 2,
                "recovery_hint": "inspect seam history, run recovery if needed, and only then choose whether to issue a new request"
            }
        });
    }
    let mut record = IdempotencyRecord {
        schema_version: 1,
        request_fingerprint: fingerprint,
        state: "in_progress".into(),
        created_at: super::unix_time().unwrap_or_default(),
        completed_at: None,
        response: None,
    };
    let bytes = match serde_json::to_vec(&record) {
        Ok(bytes) => bytes,
        Err(error) => {
            return error_response(
                Some(request.request_id.clone()),
                "idempotency_store_failed",
                error.to_string(),
            )
        }
    };
    if let Err(message) = super::atomic_write(&record_path, &bytes) {
        return error_response(
            Some(request.request_id.clone()),
            "idempotency_store_failed",
            message,
        );
    }
    super::crashpoint("api-after-intent");
    let response = execute_request(request);
    super::crashpoint("api-after-dispatch");
    record.state = "completed".into();
    record.completed_at = super::unix_time().ok();
    record.response = Some(response.clone());
    match serde_json::to_vec(&record)
        .map_err(|error| error.to_string())
        .and_then(|bytes| super::atomic_write(&record_path, &bytes))
    {
        Ok(()) => response,
        Err(message) => error_response(
            Some(request.request_id.clone()),
            "request_outcome_unknown",
            format!("command finished, but its idempotent response could not be stored: {message}"),
        ),
    }
}

fn valid_idempotency_key(key: &str) -> bool {
    (1..=128).contains(&key.len())
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn read_request() -> Result<Vec<u8>, String> {
    let mut request = Vec::new();
    io::stdin()
        .take((REQUEST_LIMIT + 1) as u64)
        .read_to_end(&mut request)
        .map_err(|error| format!("could not read API request: {error}"))?;
    if request.len() > REQUEST_LIMIT {
        return Err(format!("API request exceeds {REQUEST_LIMIT} bytes"));
    }
    Ok(request)
}

struct ApiError {
    code: &'static str,
    message: String,
    exit_code: i32,
    diagnostics: String,
    truncated: bool,
    recovery_hint: Option<&'static str>,
}

fn dispatch(request: &ApiRequest) -> Result<(Value, String, bool), ApiError> {
    let overlay_root = super::repo(&request.working_directory)
        .map_err(|message| ApiError::new("command_failed", message, 2))?;
    let repository_root = super::workloom_control_root(&overlay_root)
        .map_err(|message| ApiError::new("command_failed", message, 2))?;
    let mut active_request = ActiveRequest::register(&repository_root, &request.request_id)?;
    let executable = env::current_exe().map_err(|error| ApiError {
        code: "dispatch_failed",
        message: format!("could not locate the Patchwork executable: {error}"),
        exit_code: 2,
        diagnostics: String::new(),
        truncated: false,
        recovery_hint: None,
    })?;
    let mut command = Command::new(executable);
    let command_name = if request.command == "change" {
        "piece"
    } else {
        request.command.as_str()
    };
    command
        .arg(command_name)
        .args(&request.arguments)
        .current_dir(&request.working_directory)
        .env("PATCHWORK_API_CHILD", "1")
        .env("PATCHWORK_API_REQUEST_ID", &request.request_id)
        .env_remove("PATCHWORK_ACTOR_ID")
        .env_remove("PATCHWORK_RUN_ID")
        .env_remove("PATCHWORK_CI_CD_GUARD")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(guard) = request.ci_cd_guard.as_ref() {
        command.env(
            "PATCHWORK_CI_CD_GUARD",
            serde_json::to_string(guard)
                .map_err(|error| ApiError::new("invalid_request", error.to_string(), 2))?,
        );
    }
    if request.command == "operation" {
        command.env("PATCHWORK_API_LEGACY_OPERATION_OUTPUT", "1");
    }
    if let Some(authorization) = request.authorization.as_ref() {
        command.env("PATCHWORK_AGENT_ACTOR_ID", &authorization.actor_id);
        command.env("PATCHWORK_ACTOR_ID", &authorization.actor_id);
        command.env("PATCHWORK_AGENT_CAPABILITY_ID", &authorization.grant_id);
        if let Some(prefixes) = authorization.path_prefixes.as_ref() {
            command.env(
                "PATCHWORK_AGENT_PATH_PREFIXES",
                serde_json::to_string(prefixes).expect("path prefixes serialize"),
            );
        }
    }
    if let Some(session_id) = request.loom_session_id.as_deref() {
        command.env("PATCHWORK_RUN_ID", session_id);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(|error| ApiError {
        code: "dispatch_failed",
        message: format!("could not start Patchwork command: {error}"),
        exit_code: 2,
        diagnostics: String::new(),
        truncated: false,
        recovery_hint: None,
    })?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let stdout_reader = thread::spawn(move || read_bounded(stdout));
    let stderr_reader = thread::spawn(move || read_bounded(stderr));
    let started = Instant::now();
    let timeout = Duration::from_millis(effective_timeout_ms(request));
    let mut timed_out = false;
    let mut cancelled = false;
    let mut heartbeat = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => {
                let wait_error = terminate_dispatched_process(&mut child).err();
                return Err(ApiError {
                    code: "dispatch_failed",
                    message: format!(
                        "could not wait for Patchwork command after {error}{}",
                        wait_error
                            .map(|error| format!("; stopping it also failed: {error}"))
                            .unwrap_or_default()
                    ),
                    exit_code: 2,
                    diagnostics: String::new(),
                    truncated: false,
                    recovery_hint: None,
                });
            }
        }
        if started.elapsed() >= timeout {
            timed_out = true;
            break terminate_dispatched_process(&mut child).map_err(|message| ApiError {
                code: "dispatch_failed",
                message,
                exit_code: 2,
                diagnostics: String::new(),
                truncated: false,
                recovery_hint: Some("inspect repository state before retrying"),
            })?;
        }
        if active_request.is_cancelled() {
            cancelled = true;
            let check_cancellation = super::stitch_checks::request_api_check_cancellation(
                &overlay_root,
                &request.request_id,
            )
            .unwrap_or(false);
            let graceful_exit = if check_cancellation {
                wait_for_dispatched_exit(&mut child, Duration::from_secs(2))
                    .ok()
                    .flatten()
            } else {
                None
            };
            break match graceful_exit {
                Some(status) => Ok(status),
                None => terminate_dispatched_process(&mut child),
            }
            .map_err(|message| ApiError {
                code: "dispatch_failed",
                message,
                exit_code: 2,
                diagnostics: String::new(),
                truncated: false,
                recovery_hint: Some("inspect repository state before retrying"),
            })?;
        }
        if heartbeat.elapsed() >= API_REQUEST_HEARTBEAT {
            active_request.refresh();
            heartbeat = Instant::now();
        }
        thread::sleep(Duration::from_millis(10));
    };
    let stdout = stdout_reader.join().unwrap_or_else(|_| BoundedStream {
        bytes: Vec::new(),
        truncated: true,
    });
    let stderr = stderr_reader.join().unwrap_or_else(|_| BoundedStream {
        bytes: Vec::new(),
        truncated: true,
    });
    let was_truncated = stdout.truncated || stderr.truncated;
    let stdout_text = String::from_utf8_lossy(&stdout.bytes).into_owned();
    let stderr_text = String::from_utf8_lossy(&stderr.bytes).into_owned();
    let data = match serde_json::from_slice::<Value>(&stdout.bytes) {
        Ok(value) => value,
        Err(_) => json!({"text": stdout_text}),
    };
    if timed_out || cancelled {
        if let Err(recovery_error) =
            recover_interrupted_checks(&request.working_directory, child.id(), &request.request_id)
        {
            return Err(ApiError {
                code: "recovery_failed",
                message: format!(
                    "the dispatched command stopped, but its active stitch run could not be recovered: {recovery_error}"
                ),
                exit_code: 2,
                diagnostics: stderr_text,
                truncated: was_truncated,
                recovery_hint: Some("run stitch check recover <run-id>, then inspect stitch check status"),
            });
        }
    }
    if timed_out {
        Err(ApiError {
            code: "command_timed_out",
            message: format!("Patchwork command exceeded the {} ms deadline", timeout.as_millis()),
            exit_code: 124,
            diagnostics: stderr_text,
            truncated: was_truncated,
            recovery_hint: Some("inspect seam history and status; run recover if the command left an interrupted seam"),
        })
    } else if cancelled {
        Err(ApiError {
            code: "command_cancelled",
            message: "Patchwork command was cancelled by the client".into(),
            exit_code: 130,
            diagnostics: stderr_text,
            truncated: was_truncated,
            recovery_hint: Some("inspect seam history and status; run recover if the command left an interrupted seam"),
        })
    } else if status.success() {
        Ok((data, stderr_text, was_truncated))
    } else {
        let message = stderr_text
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("Patchwork command failed")
            .trim_start_matches("patchwork: ")
            .to_string();
        let recovery_hint =
            if message.contains("interrupted seam") || message.contains("recovery stopped") {
                Some("run the recover command, then inspect status")
            } else if message.contains("revision changed") || message.contains("stale") {
                Some("inspect thread and Workloom status before retrying")
            } else {
                None
            };
        Err(ApiError {
            code: "command_failed",
            message,
            exit_code: status.code().unwrap_or(1),
            diagnostics: stderr_text,
            truncated: was_truncated,
            recovery_hint,
        })
    }
}

fn effective_timeout_ms(request: &ApiRequest) -> u64 {
    request.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS)
}

fn terminate_dispatched_process(child: &mut Child) -> Result<ExitStatus, String> {
    let pid = child.id();
    #[cfg(unix)]
    {
        let result = unsafe { libc::kill(-(pid as i32), libc::SIGKILL) };
        if result != 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                let _ = child.kill();
            }
        }
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill.exe")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    child
        .wait()
        .map_err(|error| format!("could not stop timed-out Patchwork command: {error}"))
}

fn wait_for_dispatched_exit(
    child: &mut Child,
    timeout: Duration,
) -> Result<Option<ExitStatus>, String> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(Some(status)),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => return Ok(None),
            Err(error) => {
                return Err(format!(
                    "could not wait for cancelled Patchwork command: {error}"
                ))
            }
        }
    }
}

fn recover_interrupted_checks(
    working_directory: &Path,
    worker_pid: u32,
    request_id: &str,
) -> Result<(), String> {
    let root = super::repo(working_directory)
        .map_err(|error| format!("could not locate the Patchwork check records: {error}"))?;
    let run_dir = root.join("stitch-runs");
    let entries = match fs::read_dir(&run_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "could not inspect interrupted stitch runs: {error}"
            ))
        }
    };
    let mut run_ids = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("could not inspect stitch run entry: {error}"))?;
        if entry
            .path()
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("json")
        {
            continue;
        }
        if !entry
            .file_type()
            .map_err(|error| format!("could not inspect stitch run entry: {error}"))?
            .is_file()
        {
            continue;
        }
        let bytes = fs::read(entry.path())
            .map_err(|error| format!("could not read stitch run record: {error}"))?;
        let run: Value = serde_json::from_slice(&bytes)
            .map_err(|error| format!("could not parse stitch run record: {error}"))?;
        let belongs_to_request = run["api_request_id"].as_str() == Some(request_id)
            || run["worker_pid"].as_u64() == Some(u64::from(worker_pid));
        if belongs_to_request
            && matches!(
                run["status"].as_str(),
                Some("queued" | "running" | "cancelling")
            )
        {
            if let Some(id) = run
                .get("stitch_run_id")
                .or_else(|| run.get("id"))
                .and_then(Value::as_str)
            {
                run_ids.push(id.to_owned());
            }
        }
    }
    for id in run_ids {
        let mut last_error = String::new();
        let mut recovered = false;
        for _ in 0..100 {
            if let Err(error) = super::stitch_checks::recover_check_after_api_exit(&root, &id) {
                last_error = error;
            }
            let run_path = run_dir.join(format!("{id}.json"));
            let status = fs::read(&run_path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|run| run["status"].as_str().map(str::to_owned));
            if status.as_deref().is_some_and(|status| {
                matches!(
                    status,
                    "passed" | "failed" | "cancelled" | "timed-out" | "skipped" | "interrupted"
                )
            }) {
                recovered = true;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if !recovered {
            let run_path = run_dir.join(format!("{id}.json"));
            let status = fs::read(&run_path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|run| run["status"].as_str().map(str::to_owned))
                .unwrap_or_else(|| "unavailable".into());
            return Err(format!(
                "stitch run {id} remained {status} after cancellation recovery{}",
                if last_error.is_empty() {
                    String::new()
                } else {
                    format!(": {last_error}")
                }
            ));
        }
    }
    Ok(())
}

fn read_bounded(mut reader: impl Read) -> BoundedStream {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    let mut truncated = false;
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                let remaining = RESPONSE_STREAM_LIMIT.saturating_sub(bytes.len());
                let retained = read.min(remaining);
                bytes.extend_from_slice(&buffer[..retained]);
                truncated |= retained < read;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => {
                truncated = true;
                break;
            }
        }
    }
    BoundedStream { bytes, truncated }
}

fn error_response(request_id: Option<String>, code: &str, message: String) -> Value {
    json!({
        "schema_version": 1,
        "request_id": request_id,
        "ok": false,
        "data": Value::Null,
        "authorization": Value::Null,
        "diagnostics": "",
        "truncated": false,
        "idempotency_replayed": false,
        "error": {"code": code, "message": message, "exit_code": 2, "recovery_hint": Value::Null}
    })
}

fn is_supported_command(command: &str) -> bool {
    // Request schema v1 preserves the former generic command as an input alias;
    // the child process translates it to `stitch check` or `weave workflow`.
    matches!(
        command,
        "init"
            | "status"
            | "diff"
            | "include"
            | "exclude"
            | "record"
            | "piece"
            // Request schema v1 accepts the former prototype spelling only at
            // this adapter boundary and dispatches it as `piece`.
            | "change"
            // Legacy API v1 input only; not part of native command discovery.
            | "check"
            | "stitch"
            | "weave"
            | "thread"
            | "seam"
            // Legacy API v1 input only; the child translates it to `seam`.
            | "operation"
            | "recover"
            | "loom"
            | "history"
            | "verify"
            | "migrate"
            | "capabilities"
            | "help"
    )
}

#[cfg(test)]
mod tests {
    use super::{
        api_schema, read_bounded, read_stream_frame, validate_loom_session_association, ApiRequest,
        StreamFrame, REQUEST_LIMIT, RESPONSE_STREAM_LIMIT,
    };
    use std::io::Cursor;

    fn contains_git_domain_term(name: &str) -> bool {
        const RESERVED: &[&str] = &[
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
        let tokens = name
            .split(|character: char| !character.is_ascii_alphanumeric())
            .map(str::to_ascii_lowercase)
            .collect::<Vec<_>>();
        RESERVED.iter().any(|reserved| {
            if reserved.contains('-') {
                tokens
                    .windows(2)
                    .any(|pair| format!("{}-{}", pair[0], pair[1]) == *reserved)
            } else {
                tokens.iter().any(|token| token == reserved)
            }
        })
    }

    fn assert_native_schema_property_names(value: &serde_json::Value) {
        match value {
            serde_json::Value::Object(object) => {
                if let Some(properties) =
                    object.get("properties").and_then(|value| value.as_object())
                {
                    for name in properties.keys() {
                        assert!(
                            !contains_git_domain_term(name),
                            "Git-derived native API property: {name}"
                        );
                    }
                }
                if let Some(required) = object.get("required").and_then(|value| value.as_array()) {
                    for name in required.iter().filter_map(serde_json::Value::as_str) {
                        assert!(
                            !contains_git_domain_term(name),
                            "Git-derived required API field: {name}"
                        );
                    }
                }
                for nested in object.values() {
                    assert_native_schema_property_names(nested);
                }
            }
            serde_json::Value::Array(values) => {
                for nested in values {
                    assert_native_schema_property_names(nested);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn agent_api_schema_uses_patchwork_native_field_names() {
        assert_native_schema_property_names(&api_schema());
    }

    #[test]
    fn response_stream_retains_only_the_limit_and_marks_overflow() {
        let input = vec![b'x'; RESPONSE_STREAM_LIMIT + 1];
        let output = read_bounded(Cursor::new(input));
        assert_eq!(output.bytes.len(), RESPONSE_STREAM_LIMIT);
        assert!(output.truncated);
    }

    #[test]
    fn response_stream_keeps_small_output_intact() {
        let output = read_bounded(Cursor::new(b"Patchwork response"));
        assert_eq!(output.bytes, b"Patchwork response");
        assert!(!output.truncated);
    }

    #[test]
    fn request_stream_bounds_frames_and_resumes_after_an_oversized_line() {
        let mut input = Cursor::new([vec![b'x'; REQUEST_LIMIT + 1], b"\n{}\n".to_vec()].concat());
        assert!(matches!(
            read_stream_frame(&mut input).unwrap(),
            Some(StreamFrame::TooLarge)
        ));
        assert!(matches!(
            read_stream_frame(&mut input).unwrap(),
            Some(StreamFrame::Request(bytes)) if bytes == b"{}"
        ));
        assert!(read_stream_frame(&mut input).unwrap().is_none());
    }

    #[test]
    fn authorized_activity_writes_require_the_same_bound_session() {
        let mut request = ApiRequest {
            schema_version: 1,
            request_id: "request-1".into(),
            working_directory: std::path::PathBuf::from("/tmp/project"),
            command: "loom".into(),
            arguments: vec![
                "coordination".into(),
                "event".into(),
                "append".into(),
                "session-1".into(),
            ],
            idempotency_key: None,
            loom_session_id: None,
            timeout_ms: None,
            capability_token: None,
            ci_cd_guard: None,
            authorization: Some(super::super::agent_capabilities::Authorization {
                grant_id: "grant-1".into(),
                actor_id: "agent-1".into(),
                workloom_id: "workloom-1".into(),
                path_prefixes: None,
            }),
        };
        assert!(validate_loom_session_association(&request)
            .unwrap_err()
            .contains("require loom_session_id"));
        request.loom_session_id = Some("another-session".into());
        assert!(validate_loom_session_association(&request)
            .unwrap_err()
            .contains("must match the session targeted"));
        request.loom_session_id = Some("session-1".into());
        assert!(validate_loom_session_association(&request).is_err());
    }
}
