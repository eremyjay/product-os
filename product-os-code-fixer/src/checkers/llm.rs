//! LLM checker: send code context to OpenAI/Anthropic/Ollama/vLLM, parse findings.
//! Requires feature "llm". API key loaded from env (config.api_key_env); do not store in config.

use crate::checkers::{Checker, RunContext};
use crate::config::LlmConfig;
use crate::finding::{Finding, Severity};
use crate::runner::CommandRunner;
use std::fs;
use std::path::Path;

pub struct LlmChecker {
    config: LlmConfig,
}

impl LlmChecker {
    pub fn new(config: LlmConfig) -> Self {
        Self { config }
    }
}

impl Checker for LlmChecker {
    fn name(&self) -> &'static str {
        "llm"
    }

    fn run(
        &self,
        ctx: &RunContext<'_>,
        _runner: &mut dyn CommandRunner,
    ) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
        let files = gather_rs_files(ctx.crate_root, ctx.config)?;
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let prompt = build_prompt(&files);
        let response = call_llm(&self.config, &prompt, Some(ctx.crate_root))?;
        parse_findings(&response, ctx.crate_root)
    }
}

/// Collect path (relative) and content of .rs files under crate_root, respecting exclude.
fn gather_rs_files(
    crate_root: &Path,
    config: &crate::config::Config,
) -> Result<Vec<(String, String)>, Box<dyn std::error::Error + Send + Sync>> {
    let mut out = Vec::new();
    walk_rs(crate_root, crate_root, config, &mut out)?;
    Ok(out)
}

fn walk_rs(
    base: &Path,
    dir: &Path,
    config: &crate::config::Config,
    out: &mut Vec<(String, String)>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let entries = fs::read_dir(dir).map_err(|e| format!("read_dir {:?}: {}", dir, e))?;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();

        if path.is_dir() {
            if name_str == "target" || name_str == "out" || name_str.starts_with('.') {
                continue;
            }
            if config.is_excluded(&path) {
                continue;
            }
            walk_rs(base, &path, config, out)?;
            continue;
        }

        if !name_str.ends_with(".rs") {
            continue;
        }
        if config.is_excluded(&path) {
            continue;
        }

        let content = fs::read_to_string(&path).map_err(|e| format!("read {:?}: {}", path, e))?;
        let rel = path.strip_prefix(base).unwrap_or(&path);
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        out.push((rel_str, content));
    }
    Ok(())
}

fn build_prompt(files: &[(String, String)]) -> String {
    let mut s = String::from(
        "Analyze the following Rust code. List potential bugs, code smells, logic errors, or stubs. \
         Reply with one finding per line in the format: path:line: message \
         (use the exact path as shown, line number 1-based). If no issues, reply with a single line: OK\n\n",
    );
    for (path, content) in files {
        s.push_str("--- ");
        s.push_str(path);
        s.push_str("\n");
        s.push_str(content);
        s.push_str("\n\n");
    }
    s
}

fn call_llm(
    config: &LlmConfig,
    prompt: &str,
    crate_root: Option<&Path>,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let provider = config.provider.to_lowercase();
    match provider.as_str() {
        "posagent" => call_posagent(config, prompt, crate_root),
        "openai" | "ollama" | "vllm" => call_openai_compatible(config, prompt),
        "anthropic" => call_anthropic(config, prompt),
        _ => call_openai_compatible(config, prompt),
    }
}

type LlmError = Box<dyn std::error::Error + Send + Sync>;

fn llm_failure(
    stage: &'static str,
    reason: &'static str,
    explanation: &'static str,
    cause: Option<&'static str>,
) -> LlmError {
    crate::logging::observe(
        &crate::logging::OPERATION_FAILED,
        crate::logging::Observation {
            reason,
            explanation,
            stage,
            outcome: "failed",
            cause,
            checker: Some("llm"),
            findings: None,
            duration_ms: None,
        },
    );
    std::io::Error::other(explanation).into()
}

fn request_cause(error: &product_os_request::http_client::HttpError) -> &'static str {
    if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connection_failed"
    } else if error.is_decode() {
        "decode_failed"
    } else if error.is_builder() {
        "invalid_configuration"
    } else if error.is_body() {
        "body_failed"
    } else if error.is_request() {
        "request_failed"
    } else {
        "http_error"
    }
}

fn model_client(url: &str) -> Result<product_os_request::blocking_client::Client, LlmError> {
    use base64::Engine;
    use product_os_request::http_client::Url;
    use product_os_request::{Protocol, RedirectPolicy};

    let invalid = || llm_failure(
        "provider_client", "client_build_failed",
        "The model HTTP client configuration is invalid.", Some("invalid_configuration"),
    );
    let destination: Url = url.parse().map_err(|_| invalid())?;
    let uri = destination.as_str().parse().map_err(|_| invalid())?;
    let mut builder = product_os_request::blocking_client::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        // A redirect may have a different system proxy or bypass rule.
        .redirect(RedirectPolicy::None);
    if let Some(proxy) = hyper_util::client::proxy::matcher::Matcher::from_system().intercept(&uri) {
        let mut address: Url = proxy.uri().to_string().parse().map_err(|_| invalid())?;
        let protocol = match address.scheme() {
            "http" => Protocol::HTTP,
            "https" => Protocol::HTTPS,
            "socks5" | "socks5h" => Protocol::SOCKS5,
            _ => return Err(invalid()),
        };
        let credentials = if let Some((user, password)) = proxy.raw_auth() {
            Some((user.to_owned(), password.to_owned()))
        } else if let Some(auth) = proxy.basic_auth() {
            let encoded = auth.to_str().map_err(|_| invalid())?.strip_prefix("Basic ").ok_or_else(invalid)?;
            let decoded = base64::engine::general_purpose::STANDARD.decode(encoded).map_err(|_| invalid())?;
            let decoded = String::from_utf8(decoded).map_err(|_| invalid())?;
            let (user, password) = decoded.split_once(':').ok_or_else(invalid)?;
            Some((user.to_owned(), password.to_owned()))
        } else { None };
        if let Some((user, password)) = credentials {
            address.set_username(&user).map_err(|_| invalid())?;
            address.set_password(Some(&password)).map_err(|_| invalid())?;
        }
        builder = builder.proxy(protocol, address.into());
    }
    builder.build().map_err(|error| llm_failure(
        "provider_client", "client_build_failed",
        "The model HTTP client could not be constructed. Check transport configuration.",
        Some(request_cause(&error)),
    ))
}

fn read_json_response(
    response: product_os_request::blocking_client::Response,
) -> Result<serde_json::Value, LlmError> {
    let status = response.status();
    if !status.is_success() {
        let cause = if status.as_u16() == 429 {
            "rate_limited"
        } else if status.is_client_error() {
            "http_client_error"
        } else if status.is_server_error() {
            "http_server_error"
        } else {
            "http_other_status"
        };
        return Err(llm_failure("provider_status", "provider_rejected",
            "The model provider returned an unsuccessful HTTP status. Check provider configuration and availability; response content is excluded.", Some(cause)));
    }
    let body = response.text().map_err(|error| {
        llm_failure(
            "provider_body",
            "response_read_failed",
            "The model response body could not be read. Check transport health.",
            Some(request_cause(&error)),
        )
    })?;
    serde_json::from_str(&body).map_err(|error| {
        let cause = match error.classify() {
            serde_json::error::Category::Io => "json_io",
            serde_json::error::Category::Syntax => "json_syntax",
            serde_json::error::Category::Data => "json_data",
            serde_json::error::Category::Eof => "json_eof",
        };
        llm_failure("provider_decode", "invalid_provider_json",
            "The model response could not be decoded as JSON. Check provider protocol compatibility.", Some(cause))
    })
}

fn response_text(value: &serde_json::Value, anthropic: bool) -> Result<String, LlmError> {
    let text = if anthropic {
        value
            .get("content")
            .and_then(|v| v.as_array())
            .and_then(|v| v.first())
            .and_then(|v| v.get("text"))
            .and_then(|v| v.as_str())
    } else {
        value
            .get("choices")
            .and_then(|v| v.get(0))
            .and_then(|v| v.get("message"))
            .and_then(|v| v.get("content"))
            .and_then(|v| v.as_str())
    };
    text.map(str::to_owned).ok_or_else(|| llm_failure("provider_decode", "missing_response_content",
        "The model response did not contain the expected text field. Check the provider response format.", Some("json_shape")))
}

/// Run posagent with the prompt on stdin.
fn call_posagent(
    config: &LlmConfig,
    prompt: &str,
    crate_root: Option<&Path>,
) -> Result<String, LlmError> {
    let mut cmd = std::process::Command::new("posagent");
    cmd.arg("prompt")
        .arg("run")
        .arg("-")
        .arg("--model")
        .arg(&config.model);
    if let Some(root) = crate_root {
        cmd.arg("--root").arg(root);
    }
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().map_err(|error| {
        llm_failure("provider_spawn", "process_spawn_failed",
        "The posagent process could not be started. Check executable availability and permissions.",
        Some(crate::logging::io_reason(&error)))
    })?;
    let write_result = match child.stdin.take() {
        Some(mut stdin) => {
            use std::io::Write;
            stdin.write_all(prompt.as_bytes())
        }
        None => Err(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "stdin unavailable",
        )),
    };
    if let Err(error) = write_result {
        let _ = child.kill();
        let _ = child.wait();
        return Err(llm_failure(
            "provider_stdin",
            "process_input_failed",
            "The posagent input pipe failed. Process termination was requested.",
            Some(crate::logging::io_reason(&error)),
        ));
    }
    let output = child.wait_with_output().map_err(|error| {
        llm_failure(
            "provider_wait",
            "process_wait_failed",
            "The posagent process result could not be collected.",
            Some(crate::logging::io_reason(&error)),
        )
    })?;
    if !output.status.success() {
        return Err(llm_failure(
            "provider_exit",
            "process_exit_unsuccessful",
            "The posagent process exited unsuccessfully. Check its protected diagnostics.",
            None,
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn call_openai_compatible(config: &LlmConfig, prompt: &str) -> Result<String, LlmError> {
    let base = config
        .base_url
        .as_deref()
        .unwrap_or("https://api.openai.com")
        .trim_end_matches('/');
    let url = format!("{}/v1/chat/completions", base);
    let mut req = model_client(&url)?
        .post(&url).json(&serde_json::json!({
            "model": config.model, "messages": [{"role": "user", "content": prompt}], "max_tokens": 4096u32
        }));
    if config.provider.to_lowercase() != "ollama" {
        if let Some(ref env_var) = config.api_key_env {
            if let Ok(key) = std::env::var(env_var) {
                req = req.header("Authorization", format!("Bearer {}", key));
            }
        }
    }
    let response = req.send().map_err(|error| llm_failure("provider_request", "request_failed",
        "The model request failed. Check transport and provider availability; request content is excluded.", Some(request_cause(&error))))?;
    response_text(&read_json_response(response)?, false)
}

fn call_anthropic(config: &LlmConfig, prompt: &str) -> Result<String, LlmError> {
    let api_key = config.api_key_env.as_deref().and_then(|name| std::env::var(name).ok())
        .ok_or_else(|| llm_failure("provider_configuration", "credential_unavailable",
            "The Anthropic credential environment setting is unavailable. Check the configured credential source.", None))?;
    let body = serde_json::json!({"model": config.model, "max_tokens": 4096u32,
        "messages": [{"role": "user", "content": prompt}]});
    let response = model_client("https://api.anthropic.com/v1/messages")?
        .post("https://api.anthropic.com/v1/messages").header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01").header("content-type", "application/json")
        .body(body.to_string()).send()
        .map_err(|error| llm_failure("provider_request", "request_failed",
            "The model request failed. Check transport and provider availability; request content is excluded.", Some(request_cause(&error))))?;
    response_text(&read_json_response(response)?, true)
}

/// Parse LLM response into findings. Expects lines like "path:line: message" or "OK".
fn parse_findings(
    response: &str,
    _crate_root: &Path,
) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
    let mut findings = Vec::new();
    for line in response.lines() {
        let line = line.trim();
        if line.is_empty() || line.eq_ignore_ascii_case("OK") || line.starts_with('#') {
            continue;
        }
        // Format: path:line: message — find ": N: " (N digits), then path is before :N, message after
        let mut path = String::new();
        let mut line_num: Option<u32> = None;
        let mut message = String::new();
        for (i, _) in line.match_indices(": ") {
            let before = line.get(..i).unwrap_or("").trim_end();
            if let Some(last_colon) = before.rfind(':') {
                let num_str = before[last_colon + 1..].trim();
                if num_str.chars().all(|c| c.is_ascii_digit()) && !num_str.is_empty() {
                    path = before[..last_colon].trim().replace('\\', "/");
                    line_num = num_str.parse().ok();
                    message = line[i + 2..].to_string();
                    break;
                }
            }
        }
        if let Some(num) = line_num {
            if !path.is_empty() && !message.is_empty() {
                findings.push(Finding {
                    path,
                    line: Some(num),
                    span: None,
                    severity: Severity::Warning,
                    category: "llm".to_string(),
                    message,
                    suggestion: None,
                    remediation_url: None,
                    output: None,
                });
            }
        }
    }
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_shapes_preserve_text_and_sanitize_missing_content() {
        let openai = serde_json::json!({"choices": [{"message": {"content": "result"}}]});
        let anthropic = serde_json::json!({"content": [{"text": "result"}]});
        assert_eq!(response_text(&openai, false).unwrap(), "result");
        assert_eq!(response_text(&anthropic, true).unwrap(), "result");
        let malformed = serde_json::json!({"error": "PRIVATE_PAYLOAD"});
        let error = response_text(&malformed, false).unwrap_err();
        assert!(!error.to_string().contains("PRIVATE_PAYLOAD"));
    }
}
