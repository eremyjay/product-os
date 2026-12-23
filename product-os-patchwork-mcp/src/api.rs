use super::config::Config;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    process::Stdio,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};
use tokio_util::sync::CancellationToken;

const API_RESPONSE_LIMIT: usize = 8 * 1024 * 1024;
const DIAGNOSTICS_LIMIT: usize = 4 * 1024;
const API_TIMEOUT_MS: u64 = 300_000;
const API_PROCESS_GRACE: Duration = Duration::from_secs(10);
static REQUEST_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone)]
pub struct PatchworkApi {
    config: Config,
    #[cfg(feature = "observability")]
    trace: Option<product_os_log_trace::LogTrace>,
}

impl PatchworkApi {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            #[cfg(feature = "observability")]
            trace: None,
        }
    }

    /// Install a consumer-owned hook for tool operations.
    #[cfg(feature = "observability")]
    pub fn with_log_trace(mut self, trace: product_os_log_trace::LogTrace) -> Self {
        self.trace = Some(trace);
        self
    }

    pub fn workloom_path(&self) -> &std::path::Path {
        &self.config.workloom
    }

    pub(crate) fn config(&self) -> &Config {
        &self.config
    }

    pub fn operation_key(&self, method: &str, request_id: &Value) -> String {
        let mut digest = Sha256::new();
        digest.update(
            self.config
                .workloom
                .as_os_str()
                .to_string_lossy()
                .as_bytes(),
        );
        digest.update([0]);
        digest.update(method.as_bytes());
        digest.update([0]);
        digest.update(serde_json::to_vec(request_id).unwrap_or_default());
        let encoded = digest
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        format!("mcp-{encoded}")
    }

    pub async fn call(
        &self,
        command: &str,
        arguments: Vec<String>,
        operation_key: Option<&str>,
        cancellation: &CancellationToken,
    ) -> Value {
        #[cfg(feature = "observability")]
        if let Some(trace) = &self.trace {
            let observation = crate::observability::Observation::new(trace, command);
            let result = self
                .call_inner(command, arguments, operation_key, cancellation)
                .await;
            observation.finish(&result);
            return result;
        }
        self.call_inner(command, arguments, operation_key, cancellation)
            .await
    }

    async fn call_inner(
        &self,
        command: &str,
        arguments: Vec<String>,
        operation_key: Option<&str>,
        cancellation: &CancellationToken,
    ) -> Value {
        let request_id = next_request_id();
        let mut request = json!({
            "schema_version": 1,
            "request_id": request_id,
            "working_directory": self.config.workloom,
            "command": command,
            "arguments": arguments,
            "timeout_ms": API_TIMEOUT_MS,
        });
        if let Some(operation_key) = operation_key {
            request["idempotency_key"] = json!(operation_key);
        }
        if let Some(token) = self.config.capability_token.as_ref() {
            request["capability_token"] = json!(token);
        }

        let response = self
            .run_api_request(&request_id, &request, cancellation)
            .await;
        let mut result = match response {
            Ok(response) => response,
            Err((code, message, uncertain)) => json!({
                "schema_version": 1,
                "request_id": request_id,
                "ok": false,
                "data": Value::Null,
                "authorization": Value::Null,
                "diagnostics": "",
                "truncated": false,
                "idempotency_replayed": false,
                "error": {
                    "code": code,
                    "message": message,
                    "exit_code": 2,
                    "recovery_hint": if uncertain {
                        "inspect Patchwork status and seam history before retrying; reuse operation_key only after reviewing the outcome"
                    } else {
                        "check the configured Patchwork executable and Workloom"
                    }
                },
                "outcome_uncertain": uncertain
            }),
        };

        redact_value(&mut result, self.config.capability_token.as_deref());
        bound_diagnostics(&mut result);
        if let Some(operation_key) = operation_key {
            result["operation_key"] = json!(operation_key);
        }
        let uncertain_code = result
            .pointer("/error/code")
            .and_then(Value::as_str)
            .is_some_and(|code| {
                matches!(
                    code,
                    "command_timed_out"
                        | "command_cancelled"
                        | "request_outcome_unknown"
                        | "dispatch_failed"
                        | "mcp_process_interrupted"
                )
            });
        if uncertain_code {
            result["outcome_uncertain"] = json!(true);
        }
        result
    }

    async fn run_api_request(
        &self,
        request_id: &str,
        request: &Value,
        cancellation: &CancellationToken,
    ) -> Result<Value, (&'static str, String, bool)> {
        let mut child = Command::new(&self.config.patchwork_binary)
            .arg("api")
            .current_dir(&self.config.workloom)
            .env_remove("PATCHWORK_CAPABILITY_TOKEN")
            .env_remove("PATCHWORK_ACTOR_ID")
            .env_remove("PATCHWORK_RUN_ID")
            .env_remove("PATCHWORK_AGENT_ACTOR_ID")
            .env_remove("PATCHWORK_AGENT_CAPABILITY_ID")
            .env_remove("PATCHWORK_AGENT_PATH_PREFIXES")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| {
                (
                    "patchwork_unavailable",
                    format!("could not start Patchwork API: {error}"),
                    false,
                )
            })?;

        let stdout = child.stdout.take().expect("captured API stdout");
        let stderr = child.stderr.take().expect("captured API stderr");
        let stdout_reader = tokio::spawn(read_bounded(stdout, API_RESPONSE_LIMIT));
        let stderr_reader = tokio::spawn(read_bounded(stderr, API_RESPONSE_LIMIT));
        let request_bytes = serde_json::to_vec(request).map_err(|error| {
            (
                "request_serialization_failed",
                format!("could not serialize Patchwork API request: {error}"),
                false,
            )
        })?;
        if let Some(mut stdin) = child.stdin.take() {
            if let Err(error) = stdin.write_all(&request_bytes).await {
                let _ = child.kill().await;
                return Err((
                    "patchwork_api_write_failed",
                    format!("could not write Patchwork API request: {error}"),
                    true,
                ));
            }
            drop(stdin);
        }

        let wait_result = tokio::select! {
            result = child.wait() => result.map_err(|error| (
                "patchwork_api_wait_failed",
                format!("could not wait for Patchwork API: {error}"),
                true,
            ))?,
            _ = cancellation.cancelled() => {
                self.cancel_api_request(request_id).await;
                match timeout(API_PROCESS_GRACE, child.wait()).await {
                    Ok(Ok(status)) => status,
                    Ok(Err(error)) => {
                        let _ = child.kill().await;
                        return Err((
                            "patchwork_api_wait_failed",
                            format!("Patchwork API did not finish cleanly after cancellation: {error}"),
                            true,
                        ));
                    }
                    Err(_) => {
                        let _ = child.kill().await;
                        return Err((
                            "mcp_process_interrupted",
                            "Patchwork API did not acknowledge cancellation before the shutdown deadline".into(),
                            true,
                        ));
                    }
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(API_TIMEOUT_MS + 10_000)) => {
                self.cancel_api_request(request_id).await;
                let _ = timeout(API_PROCESS_GRACE, child.wait()).await;
                let _ = child.kill().await;
                return Err((
                    "mcp_process_interrupted",
                    "Patchwork API exceeded the MCP process deadline".into(),
                    true,
                ));
            }
        };

        let (stdout, stdout_truncated) = stdout_reader.await.unwrap_or_else(|error| {
            (
                format!("Patchwork API output reader failed: {error}").into_bytes(),
                true,
            )
        });
        let (stderr, stderr_truncated) = stderr_reader.await.unwrap_or_else(|error| {
            (
                format!("Patchwork API diagnostics reader failed: {error}").into_bytes(),
                true,
            )
        });
        let stdout_text = String::from_utf8_lossy(&stdout);
        let mut response: Value = serde_json::from_str(&stdout_text).map_err(|error| {
            let detail = String::from_utf8_lossy(&stderr);
            (
                "invalid_patchwork_api_response",
                format!(
                    "Patchwork API returned invalid JSON ({}; exit {}; diagnostics: {})",
                    error,
                    wait_result.code().unwrap_or(-1),
                    clipped(&detail, 1024)
                ),
                !wait_result.success() || stdout_truncated || stderr_truncated,
            )
        })?;
        if stdout_truncated || stderr_truncated {
            response["truncated"] = json!(true);
        }
        if response["request_id"].as_str() != Some(request_id) {
            return Err((
                "patchwork_api_request_mismatch",
                "Patchwork API response did not match the active request ID".into(),
                true,
            ));
        }
        if !wait_result.success() && response["ok"] != true {
            return Ok(response);
        }
        Ok(response)
    }

    async fn cancel_api_request(&self, request_id: &str) {
        let _ = Command::new(&self.config.patchwork_binary)
            .args(["api", "cancel", request_id])
            .current_dir(&self.config.workloom)
            .env_remove("PATCHWORK_CAPABILITY_TOKEN")
            .env_remove("PATCHWORK_ACTOR_ID")
            .env_remove("PATCHWORK_RUN_ID")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status()
            .await;
    }
}

fn next_request_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = REQUEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("mcp-{nanos:x}-{sequence:x}")
}

async fn read_bounded(mut reader: impl AsyncRead + Unpin, limit: usize) -> (Vec<u8>, bool) {
    let mut output = Vec::with_capacity(8192);
    let mut buffer = [0u8; 8192];
    let mut truncated = false;
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) => break,
            Ok(read) => {
                let available = limit.saturating_sub(output.len());
                let retained = read.min(available);
                output.extend_from_slice(&buffer[..retained]);
                truncated |= retained < read;
            }
            Err(_) => {
                truncated = true;
                break;
            }
        }
    }
    (output, truncated)
}

fn redact_value(value: &mut Value, secret: Option<&str>) {
    let Some(secret) = secret.filter(|value| !value.is_empty()) else {
        return;
    };
    match value {
        Value::String(text) => *text = text.replace(secret, "[redacted]"),
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| redact_value(item, Some(secret))),
        Value::Object(object) => object
            .values_mut()
            .for_each(|item| redact_value(item, Some(secret))),
        _ => {}
    }
}

fn bound_diagnostics(response: &mut Value) {
    let Some(diagnostics) = response
        .get_mut("diagnostics")
        .and_then(|value| value.as_str())
        .map(str::to_owned)
    else {
        return;
    };
    if diagnostics.len() > DIAGNOSTICS_LIMIT {
        response["diagnostics"] = json!(clipped(&diagnostics, DIAGNOSTICS_LIMIT));
        response["diagnostics_truncated"] = json!(true);
    }
}

fn clipped(value: &str, byte_limit: usize) -> String {
    if value.len() <= byte_limit {
        return value.to_owned();
    }
    let mut end = byte_limit.min(value.len());
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… [truncated]", &value[..end])
}
