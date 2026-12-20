use crate::llm::ModelError as Error;
use serde_json::Value;

use crate::llm::cli::{
    append_cli_runtime_flags, cli_env_from_params, spawn_cli_process, CliInvocationMode,
    CliProvider, CliSpawnConfig, CliStdoutStream,
};
use crate::llm::execute_chat_extras::ExecuteChatExtras;
use crate::llm::model::{chat_messages_to_prompt, ChatMessage, Model};
use crate::llm::model_response::ModelResponse;
use crate::llm::parameters::Parameters;
#[cfg(any(feature = "llm-claude-cli", feature = "llm-codex-cli"))]
use crate::llm::parameters::StructuredOutputMode;

/// Build argv for a CLI invocation (provider-specific flags).
pub trait CliArgBuilder {
    fn provider(&self) -> CliProvider;
    fn build_exec_args(
        &self,
        params: &Parameters,
        messages: &[ChatMessage],
        tools: Option<&[Value]>,
        extras: &ExecuteChatExtras,
    ) -> Result<(Vec<String>, Option<String>, Option<String>), String>;
}

/// Execute a CLI request with the caller's payload-free diagnostic hook.
pub(crate) async fn execute_chat_with_cli<B: CliArgBuilder>(
    builder: &B,
    params: &Parameters,
    messages: &[ChatMessage],
    tools: Option<&[Value]>,
    _model: &mut Box<dyn Model>,
    _silent: bool,
    extras: &ExecuteChatExtras,
    log_trace: &product_os_log_trace::LogTrace,
) -> Result<ModelResponse, Error> {
    use crate::llm::response_events::emit_cli_setup_failure;
    let (args, stdin_payload, prompt_summary) = builder
        .build_exec_args(params, messages, tools, extras)
        .map_err(|e| {
            emit_cli_setup_failure(log_trace, "cli_arguments_failed");
            Error::msg(e)
        })?;

    let binary = crate::llm::cli::resolve_binary(builder.provider(), params.cli_binary.as_deref())
        .map_err(|e| {
            emit_cli_setup_failure(log_trace, "cli_binary_unavailable");
            Error::msg(e)
        })?;

    let config = CliSpawnConfig {
        binary,
        args,
        cwd: params.cli_working_dir.clone(),
        env: cli_env_from_params(params),
        stdin_payload,
        provider: builder.provider(),
        timeout_secs: params.cli_timeout_secs,
    };

    let (line_rx, child, stderr) = spawn_cli_process(config).await.map_err(|e| {
        emit_cli_setup_failure(log_trace, "cli_spawn_failed");
        Error::msg(e)
    })?;

    let prompt = prompt_summary.unwrap_or_else(|| chat_messages_to_prompt(messages));
    let stream = CliStdoutStream::new(
        line_rx,
        child,
        builder.provider(),
        params.verbose_trace_stream,
        params.cli_timeout_secs,
        params.cli_first_response_timeout_secs,
        stderr,
    );
    Ok(ModelResponse::from_cli_stream(prompt, stream).with_log_trace(log_trace.clone()))
}

#[cfg(any(feature = "llm-claude-cli", feature = "llm-codex-cli"))]
pub fn write_structured_schema_temp(
    params: &Parameters,
    extras: &ExecuteChatExtras,
) -> Result<Option<std::path::PathBuf>, String> {
    let spec = extras
        .structured_output
        .as_ref()
        .or(params.structured_output.as_ref());
    let Some(spec) = spec else {
        return Ok(None);
    };
    if spec.mode != StructuredOutputMode::JsonSchema {
        return Ok(None);
    }
    let schema = spec
        .schema
        .as_ref()
        .ok_or_else(|| "structured output JsonSchema requires a schema payload".to_string())?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "pos-cli-schema-{}-{nanos}.json",
        std::process::id()
    ));
    let bytes = serde_json::to_vec_pretty(schema).map_err(|e| e.to_string())?;
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(Some(path))
}

pub fn last_user_message(messages: &[ChatMessage]) -> Option<String> {
    messages
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .map(|m| m.content.clone())
}

/// Fold `system` / `developer` messages into the first user turn for Claude `--input-format stream-json`.
///
/// Claude Code rejects `role: system` in stream-json stdin (`Expected message role 'user', got 'system'`).
#[cfg(feature = "llm-claude-cli")]
pub fn prepare_claude_cli_messages(messages: &[ChatMessage]) -> Vec<ChatMessage> {
    let mut system_parts: Vec<String> = Vec::new();
    let mut out: Vec<ChatMessage> = Vec::new();
    for msg in messages {
        if msg.role == "system" || msg.role == "developer" {
            let trimmed = msg.content.trim();
            if !trimmed.is_empty() {
                system_parts.push(trimmed.to_string());
            }
            continue;
        }
        out.push(msg.clone());
    }
    if system_parts.is_empty() {
        return out;
    }
    let preamble = system_parts.join("\n\n");
    if let Some(first_user) = out.iter_mut().find(|m| m.role == "user") {
        if first_user.content.trim().is_empty() {
            first_user.content = preamble;
        } else {
            first_user.content = format!("{preamble}\n\n{}", first_user.content);
        }
    } else {
        out.insert(0, ChatMessage::user(preamble));
    }
    out
}

#[cfg(feature = "llm-claude-cli")]
fn claude_stream_json_outer_type(role: &str) -> &'static str {
    match role {
        "assistant" => "assistant",
        _ => "user",
    }
}

#[cfg(feature = "llm-claude-cli")]
pub fn claude_stream_json_stdin(messages: &[ChatMessage]) -> String {
    let messages = prepare_claude_cli_messages(messages);
    let mut lines = Vec::new();
    for msg in &messages {
        let outer = claude_stream_json_outer_type(&msg.role);
        let line = serde_json::json!({
            "type": outer,
            "message": {
                "role": outer,
                "content": msg.content,
            },
            "session_id": "",
        });
        lines.push(line.to_string());
    }
    lines.join("\n")
}

pub fn inference_only_tool_flags(provider: CliProvider, mode: CliInvocationMode) -> Vec<String> {
    if mode != CliInvocationMode::InferenceOnly {
        return Vec::new();
    }
    match provider {
        // `--tools=` (combined) disables tools without consuming the trailing prompt argv.
        // Do not pass `--bare` here: it skips OAuth/keychain auth (`claude login`).
        // Add `--bare` via `cli_extra_args` when using ANTHROPIC_API_KEY headlessly.
        CliProvider::Claude => vec!["--tools=".into()],
        CliProvider::Codex => {
            // Codex CLI is an agent by default, even when Product OS is using it as a
            // text-only model. Ignore user MCP/plugin configuration and disable native
            // tool surfaces so the Product OS host remains the only tool dispatcher.
            let mut flags = vec![
                "--skip-git-repo-check".into(),
                "--ignore-user-config".into(),
            ];
            for feature in [
                "apps",
                "browser_use",
                "browser_use_external",
                "browser_use_full_cdp_access",
                "code_mode_host",
                "computer_use",
                "multi_agent",
                "plugins",
                "shell_tool",
                "sleep_tool",
                "tool_call_mcp_elicitation",
                "view_image",
            ] {
                flags.push("--disable".into());
                flags.push(feature.into());
            }
            flags
        }
        CliProvider::Cursor => vec![
            "--force".into(),
            "--trust".into(),
            "--mode".into(),
            "ask".into(),
        ],
    }
}

/// Provider-specific model, reasoning, sandbox, and permission argv (before `cli_extra_args`).
pub fn append_runtime_flags(
    provider: CliProvider,
    params: &Parameters,
    extras: &ExecuteChatExtras,
    args: &mut Vec<String>,
) {
    append_cli_runtime_flags(provider, params, extras, args);
}

#[cfg(feature = "llm-codex-cli")]
pub fn append_working_dir(args: &mut Vec<String>, params: &Parameters, flag: &str) {
    if let Some(dir) = params.cli_working_dir.as_ref() {
        args.push(flag.into());
        args.push(dir.display().to_string());
    }
}

#[cfg(feature = "llm-claude-cli")]
pub fn tools_to_claude_allowed(tools: Option<&[Value]>) -> Vec<String> {
    let mut out = vec!["--allowed-tools".into()];
    let mut names = Vec::new();
    if let Some(tools) = tools {
        for t in tools {
            if let Some(name) = t
                .get("function")
                .and_then(|f| f.get("name"))
                .and_then(|n| n.as_str())
            {
                names.push(name.to_string());
            } else if let Some(name) = t.get("name").and_then(|n| n.as_str()) {
                names.push(name.to_string());
            }
        }
    }
    if names.is_empty() {
        out.push("".into());
    } else {
        out.push(names.join(","));
    }
    out
}

#[cfg(all(test, feature = "llm-claude-cli"))]
mod tests {
    use super::*;
    use crate::llm::model::ChatMessage;

    #[test]
    fn prepare_claude_cli_messages_folds_system_into_first_user() {
        let messages = vec![
            ChatMessage::system("System preamble."),
            ChatMessage::user("User goal."),
        ];
        let prepared = prepare_claude_cli_messages(&messages);
        assert_eq!(prepared.len(), 1);
        assert_eq!(prepared[0].role, "user");
        assert!(prepared[0].content.contains("System preamble."));
        assert!(prepared[0].content.contains("User goal."));
    }

    #[test]
    fn claude_stream_json_stdin_uses_user_and_assistant_types_only() {
        let stdin = claude_stream_json_stdin(&[
            ChatMessage::system("ignored after fold"),
            ChatMessage::user("hello"),
            ChatMessage::assistant("hi"),
            ChatMessage::user("again"),
        ]);
        assert!(!stdin.contains("system"));
        assert!(stdin.contains("\"type\":\"user\""));
        assert!(stdin.contains("\"type\":\"assistant\""));
    }
}
