//! Opt-in, repository-bound coordinator tools. Receipts prevent replay after
//! disconnects or process interruption.
use crate::config::Config;
use product_os_vcs_client::{Coordinator, CoordinatorOperation};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(crate) struct CoordinatorService {
    client: Coordinator,
    local_writes: bool,
    remote_writes: bool,
    recovery: bool,
    capability_token: Option<String>,
}

fn redact(value: &mut Value, secret: Option<&str>) {
    match value {
        Value::String(text) => {
            if let Some(secret) = secret.filter(|s| !s.is_empty()) {
                *text = text.replace(secret, "[REDACTED]");
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| redact(v, secret)),
        Value::Object(items) => items.values_mut().for_each(|v| redact(v, secret)),
        _ => (),
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u32,
    request_hash: String,
    result: Option<Value>,
}

fn failure(code: &str, message: &str, uncertain: bool) -> Value {
    json!({"ok": false, "error": {"code": code, "message": message},
        "outcome_uncertain": uncertain})
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn open_file(path: &Path, create: bool) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create(create)
        .truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path)
}

fn receipt_directory(root: &Path) -> Result<PathBuf, String> {
    let mut path = root.to_path_buf();
    for part in [".patchwork", "adapters", "git", "mcp-operations"] {
        path.push(part);
        if !path.exists() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                let _ = fs::DirBuilder::new().mode(0o700).create(&path);
            }
            #[cfg(not(unix))]
            let _ = fs::create_dir(&path);
        }
        if !fs::symlink_metadata(&path)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_dir()
            || path.canonicalize().map_err(|e| e.to_string())? != path
        {
            return Err("unsafe receipt directory".into());
        }
    }
    Ok(path)
}

fn save(path: &Path, receipt: &Receipt) -> Result<(), String> {
    let temp = path.with_extension("tmp");
    let mut file = open_file(&temp, true).map_err(|e| e.to_string())?;
    file.set_len(0).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut file, receipt).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    fs::rename(&temp, path).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    File::open(path.parent().ok_or("invalid receipt path")?)
        .and_then(|file| file.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(())
}

impl CoordinatorService {
    pub(crate) fn from_config(config: &Config) -> Result<Option<Self>, String> {
        if !config.coordinator_enabled {
            return Ok(None);
        }
        let client = Coordinator::open(&config.workloom, config.capability_token.as_deref())?;
        Ok(Some(Self {
            client,
            local_writes: config.coordinator_local_writes,
            remote_writes: config.coordinator_remote_writes,
            recovery: config.coordinator_recovery,
            capability_token: config.capability_token.clone(),
        }))
    }

    pub(crate) async fn inspect(&self, reconcile: bool, cancel: CancellationToken) -> Value {
        let client = self.client.clone();
        let secret = self.capability_token.clone();
        tokio::task::spawn_blocking(move || {
            if cancel.is_cancelled() {
                return failure("cancelled", "Cancelled before starting.", false);
            }
            let result = if reconcile {
                client.reconcile_preview()
            } else {
                client.status()
            };
            match result {
                Ok(data) => {
                    let mut result = json!({"ok": true, "data": data});
                    redact(&mut result, secret.as_deref());
                    result
                }
                Err(_) => failure(
                    "coordinator_unavailable",
                    "Check repository configuration and capability grants.",
                    false,
                ),
            }
        })
        .await
        .unwrap_or_else(|_| failure("coordinator_failed", "Inspection failed.", false))
    }

    pub(crate) async fn execute(
        &self,
        operation: CoordinatorOperation,
        key: String,
        cancel: CancellationToken,
    ) -> Value {
        let remote = matches!(
            operation,
            CoordinatorOperation::Push
                | CoordinatorOperation::Fetch
                | CoordinatorOperation::Pull
                | CoordinatorOperation::Retry { .. }
                | CoordinatorOperation::Reconcile { .. }
        );
        let local = !matches!(operation, CoordinatorOperation::Push);
        let recovery = matches!(
            operation,
            CoordinatorOperation::Recover { .. }
                | CoordinatorOperation::Retry { .. }
                | CoordinatorOperation::Reconcile { .. }
        );
        if (remote && !self.remote_writes)
            || (local && !self.local_writes)
            || (recovery && !self.recovery)
        {
            return failure(
                "permission_denied",
                "The server has not enabled this write permission.",
                false,
            );
        }
        if key.is_empty()
            || key.len() > 128
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return failure(
                "invalid_key",
                "Use 1 to 128 ASCII letters, digits, dots, underscores or hyphens.",
                false,
            );
        }
        let client = self.client.clone();
        tokio::task::spawn_blocking(move || {
            if cancel.is_cancelled() {
                return failure("cancelled", "Cancelled before starting.", false);
            }
            if client.validate_operation(&operation).is_err() {
                return failure("invalid_input", "Check the operation's paths or message.", false);
            }
            if client.authorize(&operation).is_err() {
                return failure("permission_denied", "The repository or native capability does not permit this operation.", false);
            }
            let directory = match receipt_directory(client.root()) {
                Ok(directory) => directory,
                Err(_) => return failure("receipt_unavailable", "Cannot safely store operation receipts.", false),
            };
            let stem = hash(key.as_bytes());
            let lock = match open_file(&directory.join(format!("{stem}.lock")), true) {
                Ok(lock) => lock,
                Err(_) => return failure("receipt_unavailable", "Cannot lock operation receipt.", false),
            };
            if lock.try_lock().is_err() {
                return failure("operation_in_progress", "This key is already in use. Inspect status before retrying.", true);
            }
            let path = directory.join(format!("{stem}.json"));
            let request_hash = hash(&serde_json::to_vec(&operation).unwrap_or_default());
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.file_type().is_file() => {
                    let receipt = fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Receipt>(&b).ok());
                    return match receipt {
                        Some(r) if r.version == 1 && r.request_hash == request_hash => match r.result {
                            Some(mut result) => { result["replayed"] = json!(true); result }
                            None => failure("outcome_unknown", "Inspect coordination status before using a new key.", true),
                        },
                        Some(_) => failure("key_conflict", "This key belongs to a different request.", false),
                        None => failure("receipt_unavailable", "The stored receipt is invalid.", true),
                    };
                }
                Ok(_) => return failure("receipt_unavailable", "The stored receipt is unsafe.", true),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(_) => return failure("receipt_unavailable", "Cannot inspect operation receipt.", false),
            }
            if cancel.is_cancelled() {
                return failure("cancelled", "Cancelled before starting.", false);
            }
            let mut receipt = Receipt { version: 1, request_hash, result: None };
            if save(&path, &receipt).is_err() {
                return failure("receipt_unavailable", "Cannot persist the operation before starting.", false);
            }
            if cancel.is_cancelled() {
                if fs::remove_file(&path).is_err() {
                    return failure("outcome_unknown", "Inspect the pending receipt before retrying.", true);
                }
                #[cfg(unix)]
                if File::open(&directory).and_then(|file| file.sync_all()).is_err() {
                    return failure("receipt_unavailable", "Cancelled before starting. Inspect the receipt directory.", false);
                }
                return failure("cancelled", "Cancelled before starting.", false);
            }
            // Once started, finish and persist the outcome even if the MCP
            // request is cancelled or the connection closes.
            let result = match client.execute(operation) {
                Ok(outcome) if outcome.exit_code == 0 => json!({"ok": true, "data": outcome, "replayed": false}),
                Ok(outcome) => json!({"ok": false, "data": outcome, "replayed": false,
                    "error": {"code": "git_failed", "message": "Git failed. Inspect coordination status."}}),
                Err(_) => failure("outcome_unknown", "Inspect coordination status and recover before retrying.", true),
            };
            if result["outcome_uncertain"] == true {
                return result;
            }
            receipt.result = Some(result.clone());
            if save(&path, &receipt).is_err() {
                return failure("outcome_unknown", "The operation finished but its receipt could not be saved. Inspect status.", true);
            }
            result
        }).await.unwrap_or_else(|_| failure("outcome_unknown", "Coordinator worker stopped. Inspect status.", true))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::process::Command;

    #[tokio::test]
    async fn cancellation_and_interrupted_receipts_fail_closed() {
        let root = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .arg("-C")
                .arg(root.path())
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.test"]);
        fs::write(root.path().join("file"), "initial").unwrap();
        git(&["add", "file"]);
        git(&["commit", "-qm", "initial"]);
        let preview = product_os_vcs_client::bootstrap_dual(root.path(), None).unwrap();
        product_os_vcs_client::bootstrap_dual(
            root.path(),
            preview["preview"]["source_state_id"].as_str(),
        )
        .unwrap();
        fs::write(
            root.path().join(".patchwork-client.toml"),
            "schema_version = 1\nmode = \"dual\"\n",
        )
        .unwrap();
        let config = Config {
            workloom: root.path().into(),
            patchwork_binary: "patchwork".into(),
            capability_token: None,
            coordinator_enabled: true,
            coordinator_local_writes: true,
            coordinator_remote_writes: false,
            coordinator_recovery: false,
        };
        let service = CoordinatorService::from_config(&config).unwrap().unwrap();
        let operation = CoordinatorOperation::Stage {
            paths: vec!["file".into()],
        };
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let result = service
            .execute(operation.clone(), "cancelled".into(), cancelled)
            .await;
        assert_eq!(result["error"]["code"], "cancelled");
        let directory = receipt_directory(&root.path().canonicalize().unwrap()).unwrap();
        assert!(!directory
            .join(format!("{}.json", hash(b"cancelled")))
            .exists());
        let pending = Receipt {
            version: 1,
            request_hash: hash(&serde_json::to_vec(&operation).unwrap()),
            result: None,
        };
        save(
            &directory.join(format!("{}.json", hash(b"interrupted"))),
            &pending,
        )
        .unwrap();
        let restarted = CoordinatorService::from_config(&config).unwrap().unwrap();
        let result = restarted
            .execute(operation, "interrupted".into(), CancellationToken::new())
            .await;
        assert_eq!(result["error"]["code"], "outcome_unknown");
        assert_eq!(result["outcome_uncertain"], true);
        let capabilities = root.path().join(".patchwork/capabilities");
        fs::create_dir_all(&capabilities).unwrap();
        fs::write(capabilities.join("api-scopes-enabled"), "1\n").unwrap();
        let denied = restarted
            .execute(
                CoordinatorOperation::Commit {
                    message: "denied".into(),
                },
                "denied".into(),
                CancellationToken::new(),
            )
            .await;
        assert_eq!(denied["error"]["code"], "permission_denied");
        assert!(restarted.client.status().is_err());

        // Exercise native full-repository grants and reject scoped grants.
        let control = root.path().canonicalize().unwrap().join(".patchwork");
        let child = tempfile::tempdir().unwrap();
        let canonical = child.path().canonicalize().unwrap();
        product_os_patchwork::workloom::Workloom::initialize(&canonical).unwrap();
        let store = canonical.join(".patchwork");
        let registry = store.join("worklooms");
        if registry.exists() {
            fs::remove_dir_all(&registry).unwrap();
        }
        std::os::unix::fs::symlink(control.join("worklooms"), &registry).unwrap();
        let record = json!({"schema_version":1, "id":"test-id", "name":"test",
            "path":canonical, "thread":"weft", "created_at":0});
        fs::write(
            store.join("workloom.json"),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
        fs::create_dir_all(control.join("worklooms")).unwrap();
        fs::write(
            control.join("worklooms/test.json"),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
        let grants = control.join("capabilities/grants");
        fs::create_dir_all(&grants).unwrap();
        for (token, all_paths) in [("full-token", true), ("scoped-token", false)] {
            let mut digest_input = b"patchwork-object\0v1\0agent-capability-token\0".to_vec();
            digest_input.extend_from_slice(token.as_bytes());
            let grant = json!({"schema_version":1, "id":token,
                "token_digest":hash(&digest_input), "workloom_id":"test-id",
                "workloom":"test", "actor_id":"test", "role":"contributor",
                "all_paths":all_paths, "path_prefixes":["src"], "actions":["status","include","record"],
                "created_at":0});
            fs::write(
                grants.join(format!("{token}.json")),
                serde_json::to_vec(&grant).unwrap(),
            )
            .unwrap();
        }
        use product_os_patchwork::workloom::{CoordinatorAction, Workloom};
        let full = Workloom::open_with_capability(&canonical, "full-token").unwrap();
        assert!(full
            .authorize_coordinator(CoordinatorAction::Inspect)
            .is_ok());
        assert!(full.authorize_coordinator(CoordinatorAction::Stage).is_ok());
        let scoped = Workloom::open_with_capability(&canonical, "scoped-token").unwrap();
        assert!(scoped
            .authorize_coordinator(CoordinatorAction::Commit)
            .is_err());
        assert!(scoped
            .authorize_coordinator(CoordinatorAction::Stage)
            .is_err());
        fs::remove_file(grants.join("full-token.json")).unwrap();
        assert!(full
            .authorize_coordinator(CoordinatorAction::Inspect)
            .is_err());
    }

    #[test]
    fn inspection_redacts_capability_tokens() {
        let mut value = json!({"nested": ["prefix-secret-suffix", {"value": "secret"}]});
        redact(&mut value, Some("secret"));
        assert_eq!(
            value,
            json!({"nested": ["prefix-[REDACTED]-suffix", {"value": "[REDACTED]"}]})
        );
    }
}
